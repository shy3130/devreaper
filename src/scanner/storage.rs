//! Read-only visibility into large local AI model stores, browser runtimes,
//! and container/VM disk images.
//!
//! These directories hold user-managed assets or sparse virtual disks and are
//! intentionally excluded from `devreaper cache list` and automated cleanup.
//! Measurements use allocated disk blocks (`st_blocks * 512` on Unix) so
//! sparse VM images never inflate totals, and Docker CLI probing runs only
//! when explicitly requested (`include_docker: true`).

use crate::cleaner::safety::in_quarantine;
use crate::config::{home_dir, shorten_home};
use crate::domain::stable_path_id;
use crate::i18n::tr;
use crate::platform::disk::path_dev_id;
use crate::scanner::dev_cache::parse_docker_size;
use crate::scanner::size::measure_path;
use rayon::prelude::*;
use serde::Serialize;
use serde_json::Value;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

const DEFAULT_MIN_BYTES: u64 = 10 * 1024 * 1024; // 10 MiB
const DOCKER_PROBE_TIMEOUT: Duration = Duration::from_secs(3);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StorageCategory {
    AiModels,
    Containers,
    BrowserRuntimes,
}

impl StorageCategory {
    pub fn label(self) -> &'static str {
        match self {
            Self::AiModels => tr("本地 AI 模型", "AI Models"),
            Self::Containers => tr("容器与虚拟磁盘", "Containers & VMs"),
            Self::BrowserRuntimes => tr("浏览器测试运行时", "Browser Runtimes"),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct StorageSubItem {
    pub name: String,
    pub path: PathBuf,
    pub short_path: String,
    pub size_bytes: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct StorageEntry {
    pub id: String,
    pub category: StorageCategory,
    pub name: String,
    pub path: PathBuf,
    pub short_path: String,
    pub dev_id: u64,
    pub size_bytes: u64,
    pub file_count: u64,
    pub read_only: bool,
    pub manage_hint: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub top_items: Vec<StorageSubItem>,
}

#[derive(Debug, Clone, Serialize)]
pub struct DockerDfItem {
    pub kind: String,
    pub total_count: String,
    pub active_count: String,
    pub size_raw: String,
    pub size_bytes: u64,
    pub reclaimable_raw: String,
    pub reclaimable_bytes: u64,
    pub manage_hint: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct DockerStorageReport {
    pub available: bool,
    pub total_bytes: u64,
    pub reclaimable_bytes: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub items: Vec<DockerDfItem>,
}

#[derive(Debug, Clone, Serialize)]
pub struct StorageReport {
    pub duration_ms: u64,
    pub read_only: bool,
    pub total_bytes: u64,
    pub ai_models_bytes: u64,
    pub containers_bytes: u64,
    pub browser_runtimes_bytes: u64,
    pub entries: Vec<StorageEntry>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub docker: Option<DockerStorageReport>,
}

#[derive(Debug, Clone, Copy)]
pub struct StorageScanOptions {
    pub min_bytes: u64,
    pub include_docker: bool,
    pub top_items_limit: usize,
}

impl Default for StorageScanOptions {
    fn default() -> Self {
        Self {
            min_bytes: DEFAULT_MIN_BYTES,
            include_docker: false,
            top_items_limit: 5,
        }
    }
}

struct StorageCandidate {
    category: StorageCategory,
    name: &'static str,
    path: PathBuf,
    manage_hint: &'static str,
    inspect_children: bool,
}

pub fn scan_heavy_storage(opts: StorageScanOptions) -> StorageReport {
    let start = Instant::now();
    let home = home_dir();
    let candidates = discover_candidates(&home);

    let mut entries: Vec<StorageEntry> = candidates
        .into_par_iter()
        .filter_map(|c| {
            let sz = measure_path(&c.path);
            if sz.bytes < opts.min_bytes || sz.bytes == 0 {
                return None;
            }
            let top_items = if c.inspect_children && opts.top_items_limit > 0 {
                inspect_top_children(&c.path, opts.top_items_limit)
            } else {
                Vec::new()
            };
            Some(StorageEntry {
                id: stable_path_id(&c.path),
                category: c.category,
                name: c.name.to_string(),
                short_path: shorten_home(&c.path),
                dev_id: path_dev_id(&c.path),
                path: c.path,
                size_bytes: sz.bytes,
                file_count: sz.file_count,
                read_only: true,
                manage_hint: c.manage_hint.to_string(),
                top_items,
            })
        })
        .collect();

    entries.sort_by(|a, b| {
        b.size_bytes
            .cmp(&a.size_bytes)
            .then_with(|| a.name.cmp(&b.name))
    });

    let ai_models_bytes = entries
        .iter()
        .filter(|e| e.category == StorageCategory::AiModels)
        .map(|e| e.size_bytes)
        .sum();
    let containers_bytes = entries
        .iter()
        .filter(|e| e.category == StorageCategory::Containers)
        .map(|e| e.size_bytes)
        .sum();
    let browser_runtimes_bytes = entries
        .iter()
        .filter(|e| e.category == StorageCategory::BrowserRuntimes)
        .map(|e| e.size_bytes)
        .sum();
    let total_bytes = entries.iter().map(|e| e.size_bytes).sum();

    let docker = if opts.include_docker {
        Some(probe_docker_df())
    } else {
        None
    };

    StorageReport {
        duration_ms: start.elapsed().as_millis() as u64,
        read_only: true,
        total_bytes,
        ai_models_bytes,
        containers_bytes,
        browser_runtimes_bytes,
        entries,
        docker,
    }
}

fn env_dir(key: &str) -> Option<PathBuf> {
    std::env::var_os(key)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute() && p.parent().is_some())
}

fn discover_candidates(home: &Path) -> Vec<StorageCandidate> {
    let xdg = env_dir("XDG_CACHE_HOME").unwrap_or_else(|| home.join(".cache"));
    let hf = env_dir("HF_HOME").unwrap_or_else(|| xdg.join("huggingface"));
    let mac = home.join("Library/Caches");
    let local = env_dir("LOCALAPPDATA").unwrap_or_else(|| home.join("AppData/Local"));
    let platform_cache = if cfg!(target_os = "macos") {
        &mac
    } else if cfg!(windows) {
        &local
    } else {
        &xdg
    };

    let raw = vec![
        StorageCandidate {
            category: StorageCategory::AiModels,
            name: tr("HuggingFace 模型缓存", "HuggingFace Hub cache"),
            path: env_dir("HF_HUB_CACHE")
                .or_else(|| env_dir("HUGGINGFACE_HUB_CACHE"))
                .unwrap_or_else(|| hf.join("hub")),
            manage_hint: "hf cache ls / huggingface-cli delete-cache",
            inspect_children: true,
        },
        StorageCandidate {
            category: StorageCategory::AiModels,
            name: tr("Ollama 本地模型", "Ollama models"),
            path: env_dir("OLLAMA_MODELS").unwrap_or_else(|| home.join(".ollama/models")),
            manage_hint: "ollama list && ollama rm <model>",
            inspect_children: false,
        },
        StorageCandidate {
            category: StorageCategory::AiModels,
            name: tr("LM Studio 本地模型", "LM Studio models"),
            path: home.join(".lmstudio/models"),
            manage_hint: "lms ls / manage inside LM Studio",
            inspect_children: true,
        },
        StorageCandidate {
            category: StorageCategory::AiModels,
            name: tr("LM Studio 缓存模型", "LM Studio cached models"),
            path: home.join(".cache/lm-studio/models"),
            manage_hint: "lms ls / manage inside LM Studio",
            inspect_children: true,
        },
        StorageCandidate {
            category: StorageCategory::AiModels,
            name: tr("ModelScope 模型缓存", "ModelScope Hub cache"),
            path: env_dir("MODELSCOPE_CACHE").unwrap_or_else(|| xdg.join("modelscope/hub")),
            manage_hint: "Review unused models under MODELSCOPE_CACHE",
            inspect_children: true,
        },
        StorageCandidate {
            category: StorageCategory::AiModels,
            name: tr("PyTorch 权重缓存", "PyTorch cache"),
            path: env_dir("TORCH_HOME").unwrap_or_else(|| xdg.join("torch")),
            manage_hint: "Review weights under TORCH_HOME",
            inspect_children: true,
        },
        StorageCandidate {
            category: StorageCategory::BrowserRuntimes,
            name: tr("Playwright 浏览器运行时", "Playwright browsers"),
            path: env_dir("PLAYWRIGHT_BROWSERS_PATH")
                .unwrap_or_else(|| platform_cache.join("ms-playwright")),
            manage_hint: "npx playwright uninstall --all",
            inspect_children: true,
        },
        StorageCandidate {
            category: StorageCategory::Containers,
            name: tr("OrbStack 容器与虚拟盘", "OrbStack data"),
            path: home.join("Library/Group Containers/HUAQ24HBR6.dev.orbstack/data"),
            manage_hint: "orb list / docker system df",
            inspect_children: false,
        },
        StorageCandidate {
            category: StorageCategory::Containers,
            name: tr("Docker Desktop 虚拟盘", "Docker Desktop VMs"),
            path: if cfg!(target_os = "macos") {
                home.join("Library/Containers/com.docker.docker/Data/vms")
            } else if cfg!(windows) {
                local.join("Docker/wsl")
            } else {
                home.join(".docker/desktop/vms")
            },
            manage_hint: "docker system df && docker builder prune",
            inspect_children: false,
        },
        StorageCandidate {
            category: StorageCategory::Containers,
            name: tr("Colima 虚拟机存储", "Colima VMs"),
            path: env_dir("COLIMA_HOME").unwrap_or_else(|| home.join(".colima")),
            manage_hint: "colima list / docker system df",
            inspect_children: false,
        },
    ];

    let home_canon = fs::canonicalize(home).unwrap_or_else(|_| home.to_path_buf());
    let mut accepted: Vec<(PathBuf, StorageCandidate)> = Vec::new();
    for mut c in raw {
        if !c.path.is_absolute() || !fs::symlink_metadata(&c.path).is_ok_and(|m| m.is_dir()) {
            continue;
        }
        let Ok(real) = fs::canonicalize(&c.path) else {
            continue;
        };
        if real.parent().is_none() || in_quarantine(&real) || home_canon.starts_with(&real) {
            continue;
        }
        if accepted
            .iter()
            .any(|(existing, _)| real == *existing || real.starts_with(existing) || existing.starts_with(&real))
        {
            continue;
        }
        c.path = real.clone();
        accepted.push((real, c));
    }

    accepted.into_iter().map(|(_, c)| c).collect()
}

fn inspect_top_children(dir: &Path, limit: usize) -> Vec<StorageSubItem> {
    let Ok(rd) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let children: Vec<(String, PathBuf)> = rd
        .flatten()
        .filter_map(|entry| {
            let ft = entry.file_type().ok()?;
            if ft.is_symlink() || !ft.is_dir() {
                return None;
            }
            let raw_name = entry.file_name().to_string_lossy().into_owned();
            if raw_name.starts_with('.') {
                return None;
            }
            let display_name = prettify_model_dir_name(&raw_name);
            Some((display_name, entry.path()))
        })
        .collect();

    let mut sized: Vec<StorageSubItem> = children
        .into_par_iter()
        .filter_map(|(name, path)| {
            let sz = measure_path(&path);
            if sz.bytes == 0 {
                return None;
            }
            Some(StorageSubItem {
                name,
                short_path: shorten_home(&path),
                path,
                size_bytes: sz.bytes,
            })
        })
        .collect();

    sized.sort_by(|a, b| {
        b.size_bytes
            .cmp(&a.size_bytes)
            .then_with(|| a.name.cmp(&b.name))
    });
    sized.truncate(limit);
    sized
}

fn prettify_model_dir_name(raw: &str) -> String {
    if let Some(rest) = raw.strip_prefix("models--") {
        return rest.replace("--", "/");
    }
    if let Some(rest) = raw.strip_prefix("datasets--") {
        return format!("dataset:{}", rest.replace("--", "/"));
    }
    raw.to_string()
}

fn probe_docker_df() -> DockerStorageReport {
    let Some(bin) = crate::scanner::runtime_detector::find_executable_in_path("docker") else {
        return DockerStorageReport {
            available: false,
            total_bytes: 0,
            reclaimable_bytes: 0,
            error: Some(tr("未检测到 docker 命令", "docker CLI not found in PATH").into()),
            items: Vec::new(),
        };
    };

    let mut child = match Command::new(bin)
        .args(["system", "df", "--format", "{{json .}}"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
    {
        Ok(c) => c,
        Err(e) => {
            return DockerStorageReport {
                available: false,
                total_bytes: 0,
                reclaimable_bytes: 0,
                error: Some(format!("failed to spawn docker: {e}")),
                items: Vec::new(),
            };
        }
    };

    let stdout_handle = child.stdout.take().map(|mut pipe| {
        thread::spawn(move || {
            let mut buf = String::new();
            let _ = pipe.read_to_string(&mut buf);
            buf
        })
    });
    let stderr_handle = child.stderr.take().map(|mut pipe| {
        thread::spawn(move || {
            let mut buf = String::new();
            let _ = pipe.read_to_string(&mut buf);
            buf
        })
    });

    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break Ok(st),
            Ok(None) => {
                if start.elapsed() >= DOCKER_PROBE_TIMEOUT {
                    let _ = child.kill();
                    let _ = child.wait();
                    break Err(tr(
                        "docker system df 探测超时（守护进程可能未响应）",
                        "docker system df timed out (daemon may be unresponsive)",
                    )
                    .to_string());
                }
                thread::sleep(Duration::from_millis(20));
            }
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                break Err(format!("docker wait failed: {e}"));
            }
        }
    };

    let stdout = stdout_handle
        .and_then(|h| h.join().ok())
        .unwrap_or_default();
    let stderr = stderr_handle
        .and_then(|h| h.join().ok())
        .unwrap_or_default();

    let status = match status {
        Ok(st) if st.success() => st,
        Ok(st) => {
            let msg = stderr.trim();
            return DockerStorageReport {
                available: false,
                total_bytes: 0,
                reclaimable_bytes: 0,
                error: Some(if msg.is_empty() {
                    format!("docker system df exited with {:?}", st.code())
                } else {
                    msg.to_string()
                }),
                items: Vec::new(),
            };
        }
        Err(msg) => {
            return DockerStorageReport {
                available: false,
                total_bytes: 0,
                reclaimable_bytes: 0,
                error: Some(msg),
                items: Vec::new(),
            };
        }
    };
    let _ = status;

    let mut items = Vec::new();
    for line in stdout.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(val) = serde_json::from_str::<Value>(trimmed) else {
            continue;
        };
        let kind = val["Type"].as_str().unwrap_or("").trim().to_string();
        if kind.is_empty() {
            continue;
        }
        let total_count = val["TotalCount"].as_str().unwrap_or("0").to_string();
        let active_count = val["Active"].as_str().unwrap_or("0").to_string();
        let size_raw = val["Size"].as_str().unwrap_or("0B").to_string();
        let reclaimable_raw = val["Reclaimable"].as_str().unwrap_or("0B").to_string();
        let size_bytes = parse_docker_size(&size_raw);
        let reclaimable_bytes = parse_docker_size(&reclaimable_raw);
        let manage_hint = match kind.to_ascii_lowercase().as_str() {
            "build cache" => "docker builder prune",
            "images" => "docker image prune",
            "containers" => "docker container prune",
            "local volumes" => "docker volume ls (review before pruning)",
            _ => "docker system df",
        };
        items.push(DockerDfItem {
            kind,
            total_count,
            active_count,
            size_raw,
            size_bytes,
            reclaimable_raw,
            reclaimable_bytes,
            manage_hint: manage_hint.to_string(),
        });
    }

    let total_bytes = items.iter().map(|i| i.size_bytes).sum();
    let reclaimable_bytes = items.iter().map(|i| i.reclaimable_bytes).sum();
    DockerStorageReport {
        available: true,
        total_bytes,
        reclaimable_bytes,
        error: None,
        items,
    }
}

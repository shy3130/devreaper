use crate::config::{home_dir, shorten_home};
use crate::domain::{CacheCategory, CacheEntry, format_bytes, stable_path_id};
use crate::i18n::{is_zh, tr};
use crate::platform::disk::path_dev_id;
use crate::scanner::size::{DirSize, SizeCache, measure_cache_files};
use rayon::prelude::*;
use std::fs::{self, OpenOptions};
use std::io::Read;
#[cfg(unix)]
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::thread;
use std::time::{Duration, Instant};

const MIN_CACHE_BYTES: u64 = 10 * 1024 * 1024;
type PruneCommand = &'static [&'static str];

struct Candidate {
    name: String,
    path: PathBuf,
    hint: &'static str,
    command: Option<PruneCommand>,
    bin: Option<PathBuf>,
}

/// List local package caches and the explicit shared repository inventory.
pub fn scan_dev_caches() -> Vec<CacheEntry> {
    scan_dev_caches_cached(None)
}

pub fn scan_dev_caches_cached(mut size_cache: Option<&mut SizeCache>) -> Vec<CacheEntry> {
    let home = home_dir();
    let mut candidates = package_caches();
    add_conda_caches(&mut candidates, &home);
    let mut caches = measure_candidates(candidates, size_cache.as_deref_mut());
    caches.extend(shared_inventory(&home, size_cache));
    caches.sort_by_key(|c| std::cmp::Reverse((c.disk_bytes(), c.size_bytes)));
    caches
}

// Run global tools outside project directories. Use the same environment for
// lookup and cleanup, including Corepack shims, without installing other versions.
fn global_tool(bin: &Path) -> Command {
    let mut cmd = Command::new(bin);
    cmd.current_dir(home_dir())
        .env("COREPACK_ENABLE_NETWORK", "0")
        .env("COREPACK_ENABLE_PROJECT_SPEC", "0")
        .env("npm_config_manage_package_manager_versions", "false")
        .env("npm_config_update_notifier", "false")
        .env("npm_config_logs_max", "0")
        .env("HOMEBREW_NO_AUTO_UPDATE", "1")
        .env("GOTOOLCHAIN", "local")
        .stdin(Stdio::null());
    cmd
}

// Bound both runtime and output, including misconfigured tool shims.
fn query_tool(bin: &Path, args: &[&str]) -> Option<String> {
    let mut child = global_tool(bin)
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let stdout = child.stdout.take()?;
    let (tx, rx) = std::sync::mpsc::channel();
    thread::spawn(move || {
        let mut buf = String::new();
        if stdout.take(8193).read_to_string(&mut buf).is_ok() && buf.len() <= 8192 {
            let _ = tx.send(buf);
        }
    });
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => break,
            Ok(Some(_)) => return None,
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(10)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
    rx.recv_timeout(Duration::from_secs(1)).ok()
}

// Never treat warnings or multiple lines as a valid directory.
fn query_directory(bin: &Path, args: &[&str]) -> Option<PathBuf> {
    let out = query_tool(bin, args)?;
    let line = out.trim_end_matches(['\r', '\n']);
    let path = PathBuf::from(line);
    (path.is_absolute()
        && path.parent().is_some()
        && !line.chars().any(char::is_control)
        && !path
            .components()
            .any(|c| c == std::path::Component::ParentDir))
    .then_some(path)
}

fn active_path(bin: &Path, hint: &str) -> Option<PathBuf> {
    let args: &[&str] = match hint {
        "pnpm store prune" => &["store", "path"],
        "npm cache clean --force" => &["config", "get", "cache"],
        "uv cache prune" | "pip cache purge" | "yarn cache clean" => &["cache", "dir"],
        "bun pm cache rm" => &["pm", "cache"],
        "go clean -cache" => &["env", "GOCACHE"],
        "go clean -modcache" => &["env", "GOMODCACHE"],
        "brew cleanup" => &["--cache"],
        _ => return None,
    };
    let path = query_directory(bin, args)?;
    match hint {
        // The parent also contains _npx, logs and other data npm never purges.
        "npm cache clean --force" => Some(path.join("_cacache")),
        "pnpm store prune" => {
            // Never fall back to the parent shared by multiple pnpm versions.
            path.file_name()?
                .to_str()?
                .strip_prefix('v')?
                .parse::<u32>()
                .ok()?;
            Some(path)
        }
        _ => Some(path),
    }
}

fn package_caches() -> Vec<Candidate> {
    let specs: &[(&str, &str, PruneCommand)] = &[
        (
            tr("uv 下载缓存", "uv cache"),
            "uv cache prune",
            &["uv", "cache", "prune"],
        ),
        (
            tr("pip 缓存", "pip cache"),
            "pip cache purge",
            if cfg!(windows) {
                &["pip", "cache", "purge"]
            } else {
                &["pip3", "cache", "purge"]
            },
        ),
        (
            tr("npm 缓存", "npm cache"),
            "npm cache clean --force",
            &["npm", "cache", "clean", "--force"],
        ),
        (
            tr("pnpm 全局存储", "pnpm store"),
            "pnpm store prune",
            &["pnpm", "store", "prune"],
        ),
        (
            tr("Yarn 缓存", "Yarn cache"),
            "yarn cache clean",
            &["yarn", "cache", "clean"],
        ),
        (
            tr("Bun 包缓存", "Bun cache"),
            "bun pm cache rm",
            &["bun", "pm", "cache", "rm"],
        ),
        (
            tr("Go 模块缓存", "Go mod cache"),
            "go clean -modcache",
            &["go", "clean", "-modcache"],
        ),
        (
            tr("Go 编译缓存", "Go build cache"),
            "go clean -cache",
            &["go", "clean", "-cache"],
        ),
        (
            tr("Homebrew 下载缓存", "Homebrew cache"),
            "brew cleanup",
            &["brew", "cleanup"],
        ),
    ];
    thread::scope(|scope| {
        let queries: Vec<_> = specs
            .iter()
            .filter_map(|&(name, hint, command)| {
                let bin = super::runtime_detector::find_executable_in_path(command[0])?;
                if !bin.is_absolute() || bin.components().any(|p| p.as_os_str() == "node_modules") {
                    return None;
                }
                Some(scope.spawn(move || {
                    let path = active_path(&bin, hint)?;
                    Some(Candidate {
                        name: name.into(),
                        path,
                        hint,
                        command: Some(command),
                        bin: Some(bin),
                    })
                }))
            })
            .collect();
        queries
            .into_iter()
            .filter_map(|q| q.join().ok().flatten())
            .collect()
    })
}

fn env_dir(key: &str) -> Option<PathBuf> {
    std::env::var_os(key)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute() && p.parent().is_some())
}

// These repositories can contain unpublished artifacts, edits and offline
// checkouts. Keep their paths out of all command targets, including aliases.
pub(crate) fn shared_roots(home: &Path) -> Vec<(PathBuf, &'static str)> {
    let cargo = env_dir("CARGO_HOME").unwrap_or_else(|| home.join(".cargo"));
    let maven = env_dir("MAVEN_USER_HOME").unwrap_or_else(|| home.join(".m2"));
    let gradle = env_dir("GRADLE_USER_HOME").unwrap_or_else(|| home.join(".gradle"));
    vec![
        (
            cargo.join("registry/cache"),
            tr("Cargo 依赖包", "Cargo archives"),
        ),
        (
            cargo.join("registry/src"),
            tr("Cargo 依赖源码", "Cargo sources"),
        ),
        (
            cargo.join("registry/index"),
            tr("Cargo 仓库索引", "Cargo registry index"),
        ),
        (
            cargo.join("git/db"),
            tr("Cargo Git 仓库", "Cargo Git repositories"),
        ),
        (
            cargo.join("git/checkouts"),
            tr("Cargo Git 依赖源码", "Cargo Git checkouts"),
        ),
        (
            maven.join("repository"),
            tr("Maven 本地仓库", "Maven local repository"),
        ),
        (
            gradle.join("caches"),
            tr("Gradle 全局缓存", "Gradle caches"),
        ),
    ]
}

fn shared_inventory(home: &Path, cache: Option<&mut SizeCache>) -> Vec<CacheEntry> {
    let mut roots = Vec::new();
    for (path, name) in shared_roots(home) {
        if !fs::symlink_metadata(&path).is_ok_and(|meta| meta.is_dir())
            || !fs::read_dir(&path).is_ok_and(|mut rd| {
                rd.any(|entry| entry.is_ok_and(|e| e.file_type().is_ok_and(|ty| ty.is_dir())))
            })
        {
            continue;
        }
        let Ok(real) = fs::canonicalize(&path) else {
            continue;
        };
        if crate::cleaner::safety::in_quarantine(&real)
            || home.starts_with(&real)
            || roots
                .iter()
                .any(|(p, _): &(PathBuf, &str)| p.starts_with(&real) || real.starts_with(p))
        {
            continue;
        }
        roots.push((real, name));
    }
    let paths = roots.iter().map(|(p, _)| p.clone()).collect::<Vec<_>>();
    let mut local = SizeCache::default();
    let sizes = cache.unwrap_or(&mut local).measure_batch_parallel(&paths);
    roots
        .into_iter()
        .filter_map(|(path, name)| {
            let size = sizes.get(&path)?;
            if size.bytes < MIN_CACHE_BYTES {
                return None;
            }
            Some(CacheEntry {
                category: CacheCategory::Shared,
                id: stable_path_id(&path),
                dev_id: path_dev_id(&path),
                name: name.into(),
                path,
                size_bytes: size.bytes,
                file_count: size.file_count,
                cleanable_bytes: 0,
                clean_cmd: None,
                clean_hint: tr(
                    "共享依赖，可能含本地修改或未发布的包",
                    "Shared dependencies may contain edits or unpublished packages",
                )
                .into(),
            })
        })
        .collect()
}

fn add_conda_caches(out: &mut Vec<Candidate>, home: &Path) {
    let mut conda_pkgs: Vec<_> = [
        ".conda",
        "miniconda3",
        "anaconda3",
        "miniforge3",
        "mambaforge",
        "opt/anaconda3",
    ]
    .into_iter()
    .map(|base| home.join(base).join("pkgs"))
    .collect();
    if cfg!(unix) {
        conda_pkgs.extend(
            [
                "/opt/conda/pkgs",
                "/opt/anaconda3/pkgs",
                "/opt/miniconda3/pkgs",
            ]
            .map(PathBuf::from),
        );
    }
    if let Some(exe) = env_dir("CONDA_EXE")
        && let Some(base) = exe.parent().and_then(Path::parent)
    {
        conda_pkgs.push(base.join("pkgs"));
    }
    if let Ok(dirs) = std::env::var("CONDA_PKGS_DIRS") {
        conda_pkgs.extend(
            dirs.split(',')
                .map(str::trim)
                .map(PathBuf::from)
                .filter(|p| p.is_absolute()),
        );
    }
    for path in conda_pkgs {
        out.push(Candidate {
            name: tr("Conda 包缓存", "Conda package cache").into(),
            path,
            hint: "conda clean --tarballs --yes",
            command: Some(&["conda", "clean", "--tarballs", "--yes"]),
            bin: None,
        });
    }
}

/// A custom GOCACHE, UV_CACHE_DIR, etc. must not expose a model, VM or repository.
fn protected_roots(home: &Path) -> Vec<PathBuf> {
    let xdg = env_dir("XDG_CACHE_HOME").unwrap_or_else(|| home.join(".cache"));
    let cargo = env_dir("CARGO_HOME").unwrap_or_else(|| home.join(".cargo"));
    let hf = env_dir("HF_HOME").unwrap_or_else(|| xdg.join("huggingface"));
    let mac = home.join("Library/Caches");
    let local = env_dir("LOCALAPPDATA").unwrap_or_else(|| home.join("AppData/Local"));
    let platform = if cfg!(target_os = "macos") {
        &mac
    } else if cfg!(windows) {
        &local
    } else {
        &xdg
    };
    let mut roots = vec![
        home.join("Downloads"),
        home.join("Documents"),
        home.join(".Trash"),
        cargo.join("registry/cache"),
        cargo.join("registry/src"),
        cargo.join("git"),
        home.join(".m2/repository"),
        home.join(".gradle/caches"),
        env_dir("PLAYWRIGHT_BROWSERS_PATH").unwrap_or_else(|| platform.join("ms-playwright")),
        home.join("Library/Developer/Xcode/DerivedData"),
        mac.join("org.swift.swiftpm"),
        xdg.join("org.swift.swiftpm"),
        env_dir("HF_HUB_CACHE")
            .or_else(|| env_dir("HUGGINGFACE_HUB_CACHE"))
            .unwrap_or_else(|| hf.join("hub")),
        env_dir("OLLAMA_MODELS").unwrap_or_else(|| home.join(".ollama/models")),
        home.join(".lmstudio/models"),
        home.join(".cache/lm-studio/models"),
        env_dir("MODELSCOPE_CACHE").unwrap_or_else(|| home.join(".cache/modelscope/hub")),
        env_dir("TORCH_HOME").unwrap_or_else(|| xdg.join("torch")),
        home.join(".cache/codex-runtimes"),
        home.join("Library/Group Containers/HUAQ24HBR6.dev.orbstack/data"),
        home.join("Library/Containers/com.docker.docker/Data/vms"),
        local.join("Docker/wsl"),
        home.join(".docker/desktop/vms"),
        env_dir("COLIMA_HOME").unwrap_or_else(|| home.join(".colima")),
    ];
    roots.extend(shared_roots(home).into_iter().map(|(path, _)| path));
    for app in [
        "Codex",
        "Claude",
        "Cursor",
        "Antigravity",
        "opencode",
        "com.openai.codex",
        "com.deepseek.dsh",
        "com.google.antigravity",
    ] {
        roots.push(xdg.join(app));
        roots.push(mac.join(app));
    }
    if !cfg!(target_os = "macos") {
        let config = if cfg!(windows) {
            env_dir("APPDATA").unwrap_or_else(|| home.join("AppData/Roaming"))
        } else {
            env_dir("XDG_CONFIG_HOME").unwrap_or_else(|| home.join(".config"))
        };
        for app in ["Codex", "Claude", "Cursor", "Antigravity"] {
            roots.push(config.join(app).join("Cache"));
            roots.push(config.join(app).join("Code Cache"));
        }
    }
    roots
}

// Keep the inventory, the preflight measurement and the post-clean measurement
// on exactly the same scope. Ignore installed packages and unrelated metadata.
struct CacheScope<'a> {
    hint: &'a str,
    pip_http_v2: bool,
}

impl<'a> CacheScope<'a> {
    fn new(path: &Path, hint: &'a str, bin: &Path) -> Self {
        // An older pip can share its root with a newer installation without
        // understanding http-v2. Ask that exact pip before counting it.
        let pip_http_v2 = hint == "pip cache purge"
            && path.join("http-v2").is_dir()
            && query_tool(bin, &["cache", "info"])
                .is_some_and(|s| s.lines().any(|line| line.trim_end().ends_with("http-v2")));
        Self { hint, pip_http_v2 }
    }

    fn measure(&self, path: &Path) -> std::io::Result<DirSize> {
        measure_cache_files(path, |relative, dir| {
            let mut parts = relative.iter();
            let first = parts.next().and_then(|s| s.to_str()).unwrap_or_default();
            match self.hint {
                "conda clean --tarballs --yes" => {
                    !dir && (first.ends_with(".conda") || first.ends_with(".tar.bz2"))
                }
                "go clean -cache" => {
                    (first == "log.txt" && !dir)
                        || (first.len() == 2
                            && first
                                .bytes()
                                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)))
                }
                "pip cache purge" => match first {
                    "http" => true,
                    "http-v2" => self.pip_http_v2,
                    "wheels" => dir || relative.extension().is_some_and(|ext| ext == "whl"),
                    _ => false,
                },
                _ => true,
            }
        })
    }
}

fn measure_candidates(
    candidates: Vec<Candidate>,
    size_cache: Option<&mut SizeCache>,
) -> Vec<CacheEntry> {
    let user_home = home_dir();
    let home = fs::canonicalize(&user_home).unwrap_or_else(|_| user_home.clone());
    let protected = protected_roots(&user_home)
        .into_iter()
        .map(|path| fs::canonicalize(&path).unwrap_or(path))
        .collect::<Vec<_>>();
    let mut roots = Vec::new();
    for c in candidates {
        if !c.path.is_absolute() || !fs::symlink_metadata(&c.path).is_ok_and(|m| m.is_dir()) {
            continue;
        }
        let Ok(real) = fs::canonicalize(&c.path) else {
            continue;
        };
        if real.parent().is_none()
            || crate::cleaner::safety::in_quarantine(&real)
            || home.starts_with(&real)
            || protected
                .iter()
                .any(|path| real.starts_with(path) || path.starts_with(&real))
            || real.components().any(|part| {
                let name = part.as_os_str().to_string_lossy().to_ascii_lowercase();
                name.ends_with("-updater") || name.ends_with(".shipit")
            })
        {
            continue;
        }
        roots.push((real, c));
    }
    // Suppress overlapping targets before measuring or enabling a cleanup.
    roots.sort_by_key(|(path, _)| path.components().count());
    let mut unique: Vec<(PathBuf, Candidate)> = Vec::new();
    for (real, c) in roots {
        if let Some((parent, existing)) = unique.iter_mut().find(|(p, _)| real.starts_with(p)) {
            if real != *parent || existing.command != c.command {
                existing.command = None;
            }
            continue;
        }
        unique.push((real, c));
    }

    let ready: Vec<_> = unique
        .into_iter()
        .filter_map(|(_, c)| {
            let command = c.command?;
            let tool = command[0];
            if tool == "conda" && c.path.to_string_lossy().contains(',')
                || tool == "uv" && is_file_lock_held(&c.path.join(".lock"))
            {
                return None;
            }
            let bin = match &c.bin {
                Some(bin) => bin.clone(),
                None => super::runtime_detector::find_executable_in_path(tool)
                    .or_else(|| env_dir("CONDA_EXE").filter(|p| p.is_file()))?,
            };
            let mut args: Vec<String> = command.iter().map(|s| s.to_string()).collect();
            args[0] = bin.to_string_lossy().into_owned();
            Some((c, args))
        })
        .collect();
    // For selective prunes the directory size is only a listing threshold.
    // Estimates need a fresh traversal of eligible files, even when a nested
    // change has left the top-level directory mtime untouched.
    let paths: Vec<_> = ready
        .iter()
        .filter(|(c, _)| CacheEntry::prune_only(c.hint))
        .map(|(c, _)| c.path.clone())
        .collect();
    let mut local = SizeCache::default();
    let sizes = size_cache
        .unwrap_or(&mut local)
        .measure_batch_parallel(&paths);
    ready
        .into_par_iter()
        .filter_map(|(c, command)| {
            let size = if CacheEntry::prune_only(c.hint) {
                *sizes.get(&c.path)?
            } else {
                let scope = CacheScope::new(&c.path, c.hint, Path::new(&command[0]));
                scope.measure(&c.path).ok()?
            };
            if size.bytes < MIN_CACHE_BYTES {
                return None;
            }
            Some(CacheEntry {
                category: CacheCategory::Development,
                cleanable_bytes: if CacheEntry::prune_only(c.hint) {
                    0
                } else {
                    size.bytes
                },
                id: stable_path_id(&c.path),
                name: c.name,
                dev_id: path_dev_id(&c.path),
                path: c.path,
                size_bytes: size.bytes,
                file_count: size.file_count,
                clean_hint: c.hint.into(),
                clean_cmd: Some(command),
            })
        })
        .collect()
}

/// 解析 `docker system df` 体积字符串（如 `"10.47GB"`、`"3.285GB (11%)"`、`"561.9MB (27%)"`）
pub fn parse_docker_size(raw: &str) -> u64 {
    let token = raw.split_whitespace().next().unwrap_or("").trim();
    if token.is_empty() {
        return 0;
    }
    let split_idx = token
        .find(|c: char| !c.is_ascii_digit() && c != '.')
        .unwrap_or(token.len());
    let Ok(num) = token[..split_idx].parse::<f64>() else {
        return 0;
    };
    let unit = token[split_idx..].trim().to_ascii_lowercase();
    let mult: f64 = match unit.as_str() {
        "b" | "" => 1.0,
        "kb" | "kib" => 1024.0,
        "mb" | "mib" => 1024.0 * 1024.0,
        "gb" | "gib" => 1024.0 * 1024.0 * 1024.0,
        "tb" | "tib" => 1024.0 * 1024.0 * 1024.0 * 1024.0,
        _ => return 0,
    };
    (num * mult) as u64
}

const CACHE_CLEAN_TIMEOUT_SECS: u64 = 45;

pub struct CacheCleanOutcome {
    pub before_bytes: u64,
    pub after_bytes: u64,
    pub freed_bytes: u64,
    pub message: String,
}

impl CacheCleanOutcome {
    fn measured(cache: &CacheEntry, before_bytes: u64, after_bytes: u64) -> Self {
        let freed_bytes = before_bytes.saturating_sub(after_bytes);
        let change = format!(
            "{} → {}",
            format_bytes(before_bytes),
            format_bytes(after_bytes)
        );
        let detail = if freed_bytes > 0 {
            let freed = format_bytes(freed_bytes);
            if is_zh() {
                format!("缓存占用减少 {freed}（{change}）")
            } else {
                format!("Cache usage decreased by {freed} ({change})")
            }
        } else {
            let reason = match cache.clean_hint.as_str() {
                "pnpm store prune" => tr(
                    "pnpm 只清理当前存储中未被引用的包，仍被引用的包会保留。",
                    "pnpm only prunes unreferenced packages in the active store.",
                ),
                "uv cache prune" => tr(
                    "uv 只移除符合清理条件的条目，仍在使用的缓存会保留。",
                    "uv prunes eligible entries and keeps caches in use.",
                ),
                "brew cleanup" => tr(
                    "Homebrew 会保留未过期的下载，统计仅涵盖缓存目录。",
                    "Homebrew retains recent downloads. Only cache usage is measured.",
                ),
                _ => tr(
                    "可能没有符合条件的文件，或清理期间有新文件写入。",
                    "No eligible files may remain, or new files were written during cleanup.",
                ),
            };
            if is_zh() {
                format!("本次释放 0 B（{change}）。{reason}")
            } else {
                format!("Freed 0 B ({change}). {reason}")
            }
        };
        Self {
            before_bytes,
            after_bytes,
            freed_bytes,
            message: format!("{} · {detail}", cache.name),
        }
    }
}

pub fn clean_cache_measured(cache: &CacheEntry) -> Result<CacheCleanOutcome, String> {
    clean_with_timeout(cache, Duration::from_secs(CACHE_CLEAN_TIMEOUT_SECS), None)
}

/// 调用包管理器官方安全清理命令清理对应缓存（内置锁冲突预检与 45 秒超时保护）
pub fn run_cache_clean_cmd(cache: &CacheEntry) -> Result<String, String> {
    clean_cache_measured(cache).map(|result| result.message)
}

/// 可指定超时与活跃子进程 PID 追踪的缓存清理执行器（便于 TUI 退出时即时终止子进程与单元测试）
pub fn run_cache_clean_cmd_with_timeout(
    cache: &CacheEntry,
    timeout: Duration,
    active_pid: Option<&AtomicU32>,
) -> Result<String, String> {
    clean_with_timeout(cache, timeout, active_pid).map(|result| result.message)
}

fn location_changed() -> String {
    tr(
        "缓存路径已变更或无法读取，请重新扫描",
        "Cache location changed or is unreadable. Rescan before cleaning",
    )
    .into()
}

fn clean_with_timeout(
    cache: &CacheEntry,
    timeout: Duration,
    active_pid: Option<&AtomicU32>,
) -> Result<CacheCleanOutcome, String> {
    if cache.category != CacheCategory::Development {
        return Err(tr(
            "仅支持清理本机开发缓存",
            "Only local developer caches can be cleaned",
        )
        .into());
    }
    let Some(parts) = &cache.clean_cmd else {
        return Err(tr(
            "该缓存未绑定自动清理命令，请按需手动清理",
            "No safe automatic CLI command configured for this cache",
        )
        .to_string());
    };
    let (prog, args) = parts
        .split_first()
        .ok_or_else(|| "empty cache clean command".to_string())?;

    // uv cache prune 需要独占 `~/.cache/uv/.lock`，若本机正跑着 `uv run` 等常驻服务会死等锁释放；提前毫秒级探测并立即提示
    if Path::new(prog).file_stem().is_some_and(|s| s == "uv") {
        let lock_path = cache.path.join(".lock");
        if is_file_lock_held(&lock_path) {
            return Err(if is_zh() {
                format!(
                    "检测到 {} 正被运行中的 uv 进程占用（如 uv run 服务），请先停止后再清理 uv 缓存",
                    shorten_home(&lock_path)
                )
            } else {
                format!(
                    "{} is held by a running uv process (e.g. `uv run`); stop it before pruning uv cache",
                    shorten_home(&lock_path)
                )
            });
        }
    }

    let bin = Path::new(prog);
    let mut command = global_tool(bin);
    if !fs::symlink_metadata(&cache.path).is_ok_and(|m| m.is_dir()) {
        return Err(location_changed());
    }
    // Measurements must not reuse a scan cached by the root directory's mtime.
    let scope = CacheScope::new(&cache.path, &cache.clean_hint, bin);
    let before = scope.measure(&cache.path).map_err(|_| location_changed())?;
    let key = match cache.clean_hint.as_str() {
        "go clean -cache" => Some("GOCACHE"),
        "go clean -modcache" => Some("GOMODCACHE"),
        "conda clean --tarballs --yes" => Some("CONDA_PKGS_DIRS"),
        "uv cache prune" => Some("UV_CACHE_DIR"),
        "pip cache purge" => Some("PIP_CACHE_DIR"),
        "bun pm cache rm" => Some("BUN_INSTALL_CACHE_DIR"),
        "brew cleanup" => Some("HOMEBREW_CACHE"),
        "npm cache clean --force" => {
            command.env(
                "npm_config_cache",
                cache.path.parent().ok_or_else(location_changed)?,
            );
            None
        }
        // Manually reconstructing a versioned store from its parent is unsafe.
        "pnpm store prune" | "yarn cache clean" => {
            if active_path(bin, &cache.clean_hint).as_ref() != Some(&cache.path) {
                return Err(location_changed());
            }
            None
        }
        _ => None,
    };
    if let Some(key) = key {
        command.env(key, &cache.path);
    }
    let mut child = command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("无法执行 `{prog}`: {e}"))?;

    if let Some(slot) = active_pid {
        slot.store(child.id(), Ordering::Relaxed);
    }

    // 独立线程异步排空 stderr，防止子进程输出超过管道缓冲导致死锁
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
                if start.elapsed() >= timeout {
                    terminate_child_tree(&mut child);
                    break Err(if is_zh() {
                        format!(
                            "`{}` 执行超时（超过 {} 秒已自动中止，可能被文件锁或网络卡住）",
                            cache.clean_hint,
                            timeout.as_secs()
                        )
                    } else {
                        format!(
                            "`{}` timed out after {}s and was terminated (possibly blocked by a lock or network)",
                            cache.clean_hint,
                            timeout.as_secs()
                        )
                    });
                }
                thread::sleep(Duration::from_millis(80));
            }
            Err(e) => {
                terminate_child_tree(&mut child);
                break Err(format!("等待 `{prog}` 退出失败: {e}"));
            }
        }
    };

    if let Some(slot) = active_pid {
        slot.store(0, Ordering::Relaxed);
    }

    let st = status?;

    let stderr = stderr_handle
        .and_then(|h| h.join().ok())
        .unwrap_or_default()
        .trim()
        .to_string();
    if st.success() {
        let after = match scope.measure(&cache.path) {
            Ok(size) => size.bytes,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound && matches!(cache.path.try_exists(), Ok(false)) => 0,
            Err(_) => return Err(tr(
                "清理命令已完成，但无法复测缓存占用，释放量未知。",
                "Cleanup completed, but cache usage could not be measured again. Space freed is unknown.",
            ).into()),
        };
        Ok(CacheCleanOutcome::measured(cache, before.bytes, after))
    } else if stderr.is_empty() {
        Err(format!(
            "`{}` 失败 (exit {:?})",
            cache.clean_hint,
            st.code()
        ))
    } else {
        Err(format!("`{}` 失败: {stderr}", cache.clean_hint))
    }
}

/// 终止超时的缓存清理进程；Windows 上额外按进程树结束（防止 cmd/.cmd 包装器遗留子进程占用管道）
fn terminate_child_tree(child: &mut std::process::Child) {
    #[cfg(windows)]
    {
        let pid = child.id().to_string();
        let _ = Command::new("taskkill")
            .args(["/F", "/T", "/PID", &pid])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    let _ = child.kill();
    let _ = child.wait();
}

/// 非阻塞探测文件锁是否正被其他进程持有（Unix: flock；Windows: 尝试写入打开检测共享冲突）
fn is_file_lock_held(path: &Path) -> bool {
    #[cfg(unix)]
    {
        let Ok(file) = OpenOptions::new().read(true).open(path) else {
            return false;
        };
        let fd = file.as_raw_fd();
        // SAFETY: `fd` 来自刚打开的 `File` 句柄，在本函数返回前一直有效。
        let rc = unsafe { libc::flock(fd, libc::LOCK_EX | libc::LOCK_NB) };
        if rc == 0 {
            unsafe {
                libc::flock(fd, libc::LOCK_UN);
            }
            false
        } else {
            let err = std::io::Error::last_os_error().raw_os_error();
            err == Some(libc::EWOULDBLOCK) || err == Some(libc::EAGAIN)
        }
    }
    #[cfg(windows)]
    {
        match OpenOptions::new().read(true).write(true).open(path) {
            Ok(_) => false,
            Err(e) => matches!(e.raw_os_error(), Some(32) | Some(33)),
        }
    }
    #[cfg(all(not(unix), not(windows)))]
    {
        let _ = path;
        false
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
pub enum CacheFilter {
    All,
    Cleanable,
    // Old CLI requests for discontinued inventories return no entries.
    #[value(hide = true)]
    AiContainer,
    ReadOnly,
}

impl CacheFilter {
    pub fn matches(self, c: &CacheEntry) -> bool {
        match self {
            Self::All => c.in_inventory(),
            Self::Cleanable => c.is_cleanable(),
            Self::ReadOnly => c.category == CacheCategory::Shared && c.in_inventory(),
            Self::AiContainer => false,
        }
    }
}

/// Share one resolver across CLI and MCP. Never choose the largest entry on ambiguous input.
pub fn resolve_cache<'a>(caches: &'a [CacheEntry], name: &str) -> Result<&'a CacheEntry, String> {
    let key = name.trim().to_ascii_lowercase();
    if let Some(c) = caches.iter().find(|c| c.is_cleanable() && c.id == key) {
        return Ok(c);
    }
    let prefix = format!("{key} ");
    let matched: Vec<_> = caches
        .iter()
        .filter(|c| c.is_cleanable())
        .filter(|c| {
            let hint = c.clean_hint.to_ascii_lowercase();
            let label = c.name.to_ascii_lowercase();
            match key.as_str() {
                "" => false,
                "go-build" | "go build" => hint == "go clean -cache",
                "go-mod" | "go mod" => hint == "go clean -modcache",
                _ => {
                    label == key
                        || label.starts_with(&prefix)
                        || c.clean_cmd.is_some()
                            && (hint == key
                                || hint.starts_with(&prefix)
                                || c.clean_cmd
                                    .as_ref()
                                    .and_then(|cmd| cmd.first())
                                    .is_some_and(|prog| prog.eq_ignore_ascii_case(&key)))
                }
            }
        })
        .collect();
    match matched.as_slice() {
        [] => Err(if is_zh() {
            "未找到匹配的开发缓存，请先用 devreaper cache list 查看名称或 ID".into()
        } else {
            "No matching cache. Check the name or ID with devreaper cache list".into()
        }),
        [cache] => Ok(*cache),
        _ => {
            let names = matched
                .iter()
                .map(|c| format!("{} ({})", c.name, c.id))
                .collect::<Vec<_>>()
                .join(", ");
            Err(if is_zh() {
                format!("匹配到多个缓存，请指定 ID 或完整命令。{names}")
            } else {
                format!("Multiple caches match. Specify an ID or the full command. {names}")
            })
        }
    }
}

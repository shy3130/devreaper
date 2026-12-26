#[cfg(unix)]
use crate::config::home_dir;
use crate::domain::{EnvKind, ProcessHit};
use crate::i18n::tr;
use crate::platform::{path_is_inside, text_references_path};
#[cfg(unix)]
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use sysinfo::{ProcessRefreshKind, ProcessStatus, ProcessesToUpdate, System, UpdateKind};

#[derive(Debug, Clone)]
pub struct ProcInfo {
    pub pid: u32,
    pub name: String,
    pub exe: Option<PathBuf>,
    pub cwd: Option<PathBuf>,
    pub cmd_joined: String,
    pub rss_bytes: u64,
    pub paused: bool,
}

#[derive(Debug, Default, Clone)]
pub struct ProcessSnapshot {
    pub procs: Vec<ProcInfo>,
}

impl ProcessSnapshot {
    pub fn capture() -> Self {
        Self::capture_with_system(false).0
    }

    /// The live monitor also needs process start times. Reuse the guard's
    /// enumeration without retaining command lines between refreshes.
    pub(crate) fn capture_with_system(include_owners: bool) -> (Self, System) {
        let self_pid = std::process::id();
        let mut sys = System::new();
        let mut kind = ProcessRefreshKind::nothing()
            .with_memory()
            .with_exe(UpdateKind::OnlyIfNotSet)
            .with_cwd(UpdateKind::OnlyIfNotSet)
            .with_cmd(UpdateKind::OnlyIfNotSet);
        if include_owners {
            kind = kind.with_user(UpdateKind::Always);
        }
        sys.refresh_processes_specifics(ProcessesToUpdate::All, true, kind);

        let procs = sys
            .processes()
            .iter()
            .filter_map(|(pid, proc_)| {
                let pid_u32 = pid.as_u32();
                if pid_u32 == self_pid {
                    return None;
                }
                let name = proc_.name().to_string_lossy().into_owned();
                let exe = proc_.exe().map(Path::to_path_buf);
                let cwd = proc_.cwd().map(Path::to_path_buf);
                let cmd_joined = proc_
                    .cmd()
                    .iter()
                    .map(|s| s.to_string_lossy())
                    .collect::<Vec<_>>()
                    .join(" ");
                let rss_bytes = proc_.memory();
                let paused = matches!(proc_.status(), ProcessStatus::Stop);
                Some(ProcInfo {
                    pid: pid_u32,
                    name,
                    exe,
                    cwd,
                    cmd_joined,
                    rss_bytes,
                    paused,
                })
            })
            .collect();

        (Self { procs }, sys)
    }

    pub fn matches_dir(&self, dir: &Path) -> Vec<ProcessHit> {
        let mut hits = Vec::new();
        for p in &self.procs {
            let exe_hit = p.exe.as_deref().is_some_and(|e| path_is_inside(e, dir));
            let cwd_hit = p.cwd.as_deref().is_some_and(|c| path_is_inside(c, dir));
            let cmd_hit = text_references_path(&p.cmd_joined, dir);
            if exe_hit || cwd_hit || cmd_hit {
                hits.push(ProcessHit {
                    pid: p.pid,
                    name: p.name.clone(),
                    cmd: if p.cmd_joined.is_empty() {
                        p.name.clone()
                    } else {
                        p.cmd_joined.clone()
                    },
                    rss_bytes: p.rss_bytes,
                    paused: p.paused,
                });
            }
        }
        hits
    }

    /// A build can spend time compiling or serving the project before it opens
    /// any output files. An idle shell or editor with the same cwd is not a build.
    pub(crate) fn build_project_busy(
        &self,
        project: &Path,
        kind: EnvKind,
        project_open_pids: &[u32],
    ) -> bool {
        self.procs.iter().any(|p| {
            if p.exe
                .as_deref()
                .is_some_and(|exe| path_is_inside(exe, project))
            {
                return true;
            }
            let name = p.name.to_ascii_lowercase();
            let name = name.strip_suffix(".exe").unwrap_or(&name);
            let runner = match kind {
                EnvKind::RustTarget => {
                    matches!(name, "cargo" | "rustc" | "rustdoc" | "maturin")
                        || name.starts_with("cargo-")
                }
                EnvKind::JavaBuild => matches!(
                    name,
                    "java"
                        | "javaw"
                        | "javac"
                        | "mvn"
                        | "mvnw"
                        | "mvnd"
                        | "gradle"
                        | "gradlew"
                        | "kotlin"
                ),
                EnvKind::CmakeBuild | EnvKind::MakeBuild => matches!(
                    name,
                    "make"
                        | "gmake"
                        | "nmake"
                        | "cmake"
                        | "ninja"
                        | "gcc"
                        | "g++"
                        | "cc"
                        | "c++"
                        | "clang"
                        | "clang++"
                        | "cl"
                        | "ld"
                        | "msbuild"
                ),
                EnvKind::DotnetBuild => matches!(
                    name,
                    "dotnet" | "msbuild" | "csc" | "vbc" | "fsc" | "devenv"
                ),
                EnvKind::DartBuild => {
                    name.starts_with("dart")
                        || name.starts_with("flutter")
                        || matches!(name, "gradle" | "java" | "xcodebuild")
                }
                EnvKind::XcodeBuild
                    if matches!(
                        name,
                        "xcode" | "xcodebuild" | "xcbuildservice" | "sourcekitservice"
                    ) =>
                {
                    return true;
                }
                EnvKind::XcodeBuild | EnvKind::SwiftBuild => {
                    name.starts_with("swift")
                        || matches!(name, "xcode" | "xcodebuild" | "clang" | "sourcekit-lsp")
                }
                EnvKind::PythonCache => {
                    name.starts_with("python")
                        || name.starts_with("pypy")
                        || matches!(
                            name,
                            "pytest"
                                | "py.test"
                                | "ruff"
                                | "mypy"
                                | "uv"
                                | "poetry"
                                | "tox"
                                | "gunicorn"
                                | "uvicorn"
                        )
                }
                EnvKind::FrontendCache | EnvKind::ViteBuild => {
                    matches!(
                        name,
                        "node"
                            | "npm"
                            | "pnpm"
                            | "yarn"
                            | "bun"
                            | "deno"
                            | "next"
                            | "nuxt"
                            | "vite"
                    ) || name.starts_with("next-server")
                }
                _ => false,
            };
            runner
                && (p
                    .cwd
                    .as_deref()
                    .is_some_and(|cwd| path_is_inside(cwd, project))
                    || text_references_path(&p.cmd_joined, project)
                    || project_open_pids.contains(&p.pid))
        })
    }

    pub fn hit_for_pid(&self, pid: u32) -> ProcessHit {
        if let Some(p) = self.procs.iter().find(|p| p.pid == pid) {
            ProcessHit {
                pid,
                name: p.name.clone(),
                cmd: if p.cmd_joined.is_empty() {
                    p.name.clone()
                } else {
                    p.cmd_joined.clone()
                },
                rss_bytes: p.rss_bytes,
                paused: p.paused,
            }
        } else {
            ProcessHit {
                pid,
                name: "open-handle".to_string(),
                cmd: format!("PID {pid}"),
                rss_bytes: 0,
                paused: false,
            }
        }
    }

    pub fn find_devreaper_guard(&self) -> Option<(u32, u64)> {
        self.procs.iter().find_map(|p| {
            let is_guard = p.cmd_joined.contains("devreaper")
                && p.cmd_joined.contains("guard")
                && p.cmd_joined.contains("run");
            if is_guard {
                Some((p.pid, p.rss_bytes))
            } else {
                None
            }
        })
    }
}

/// 一次性读取用户级定时任务（LaunchAgents + crontab），避免误删后台任务依赖的环境
#[derive(Debug, Default, Clone)]
pub struct ScheduledTaskIndex {
    entries: Vec<(String, String)>, // (source_label, content)
}

impl ScheduledTaskIndex {
    pub fn collect() -> Self {
        #[cfg(unix)]
        {
            let mut entries = Vec::new();

            // 1. macOS ~/Library/LaunchAgents/*.plist
            let agents_dir = home_dir().join("Library").join("LaunchAgents");
            if let Ok(rd) = fs::read_dir(&agents_dir) {
                for item in rd.flatten() {
                    let p = item.path();
                    if p.extension().and_then(|e| e.to_str()) == Some("plist")
                        && let Ok(content) = fs::read_to_string(&p)
                    {
                        let label = p
                            .file_name()
                            .map(|n| format!("LaunchAgent:{}", n.to_string_lossy()))
                            .unwrap_or_else(|| "LaunchAgent".to_string());
                        entries.push((label, content));
                    }
                }
            }

            // 2. crontab -l
            if let Ok(out) = Command::new("crontab").arg("-l").output()
                && out.status.success()
            {
                let content = String::from_utf8_lossy(&out.stdout).into_owned();
                if !content.trim().is_empty() {
                    entries.push(("crontab".to_string(), content));
                }
            }

            Self { entries }
        }
        #[cfg(not(unix))]
        {
            Self::default()
        }
    }

    pub fn references_dir(&self, dir: &Path) -> Vec<String> {
        self.entries
            .iter()
            .filter_map(|(label, body)| {
                if text_references_path(body, dir) {
                    Some(label.clone())
                } else {
                    None
                }
            })
            .collect()
    }
}

/// 安全冻结（SIGSTOP）或恢复（SIGCONT）指定进程，绝不向系统 0/1 或 devreaper 自身发信号
pub fn signal_process(pid: u32, freeze: bool) -> Result<(), String> {
    let self_pid = std::process::id();
    if pid <= 1 || pid == self_pid {
        return Err(
            tr(
                "拒绝向系统核心进程或 devreaper 自身发送暂停信号",
                "Refused to signal system core PID or devreaper itself",
            )
            .to_string(),
        );
    }
    #[cfg(unix)]
    {
        let sig = if freeze { libc::SIGSTOP } else { libc::SIGCONT };
        let rc = unsafe { libc::kill(pid as libc::pid_t, sig) };
        if rc == 0 {
            Ok(())
        } else {
            let err = std::io::Error::last_os_error();
            Err(format!("PID {pid}: {err}"))
        }
    }
    #[cfg(not(unix))]
    {
        let _ = freeze;
        Err(tr(
            "Windows 暂不支持 SIGSTOP 进程冻结，请先停止占用进程后再清理",
            "Process freeze (SIGSTOP) is not supported on Windows; stop the process directly instead",
        )
        .to_string())
    }
}

/// 终止 DevReaper 启动的子进程（用于退出 TUI 时清理遗留的包缓存清理子进程）
pub fn terminate_child_pid(pid: u32) {
    if pid <= 1 || pid == std::process::id() {
        return;
    }
    #[cfg(unix)]
    unsafe {
        libc::kill(pid as libc::pid_t, libc::SIGTERM);
    }
    #[cfg(windows)]
    {
        let _ = Command::new("taskkill")
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            .output();
    }
}

pub fn toggle_freeze_pids(hits: &[ProcessHit]) -> Result<(bool, usize), String> {
    if hits.is_empty() {
        return Err(tr("没有可冻结/恢复的运行中进程", "No active processes to freeze/resume").into());
    }
    // 若全部已暂停则恢复；否则冻结所有未暂停进程
    let should_freeze = hits.iter().any(|h| !h.paused);
    let mut affected = 0usize;
    let mut last_err = None;
    for h in hits {
        if should_freeze == !h.paused {
            match signal_process(h.pid, should_freeze) {
                Ok(()) => affected += 1,
                Err(e) => last_err = Some(e),
            }
        }
    }
    if affected == 0
        && let Some(err) = last_err
    {
        return Err(err);
    }
    Ok((should_freeze, affected))
}

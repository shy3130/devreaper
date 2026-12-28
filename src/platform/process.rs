#[cfg(unix)]
use crate::config::home_dir;
use crate::domain::{EnvKind, ProcessHit};
use crate::i18n::tr;
use crate::platform::{path_is_inside, text_references_path};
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
    /// Pre-resolved paths so matching hundreds of directories never re-canonicalizes
    /// the same process exe/cwd on every iteration (hundreds of thousands of syscalls).
    pub exe_canon: Option<PathBuf>,
    pub cwd_canon: Option<PathBuf>,
}

#[derive(Debug, Default, Clone)]
pub struct ProcessSnapshot {
    pub procs: Vec<ProcInfo>,
}

impl ProcessSnapshot {
    pub fn capture() -> Self {
        Self::capture_with_system().0
    }

    /// The live monitor also needs process start times. Reuse the guard's
    /// enumeration without retaining command lines between refreshes.
    pub(crate) fn capture_with_system() -> (Self, System) {
        let self_pid = std::process::id();
        let mut sys = System::new();
        let kind = ProcessRefreshKind::nothing()
            .with_memory()
            .with_exe(UpdateKind::OnlyIfNotSet)
            .with_cwd(UpdateKind::OnlyIfNotSet)
            .with_cmd(UpdateKind::OnlyIfNotSet);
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
                let exe_canon = exe.as_deref().and_then(|p| fs::canonicalize(p).ok());
                let cwd_canon = cwd.as_deref().and_then(|p| fs::canonicalize(p).ok());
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
                    exe_canon,
                    cwd_canon,
                })
            })
            .collect();

        (Self { procs }, sys)
    }

    pub fn matches_dir(&self, dir: &Path) -> Vec<ProcessHit> {
        let norm_dir = fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
        let dir = norm_dir.as_path();
        let mut hits = Vec::new();
        for p in &self.procs {
            let exe_hit = p.exe.as_deref().is_some_and(|e| path_is_inside(e, dir))
                || match p.exe_canon.as_deref() {
                    Some(ce) => path_is_inside(ce, dir),
                    None => p
                        .exe
                        .as_deref()
                        .is_some_and(|e| fs::canonicalize(e).is_ok_and(|ce| path_is_inside(&ce, dir))),
                };
            let cwd_hit = p.cwd.as_deref().is_some_and(|c| path_is_inside(c, dir))
                || match p.cwd_canon.as_deref() {
                    Some(cc) => path_is_inside(cc, dir),
                    None => p
                        .cwd
                        .as_deref()
                        .is_some_and(|c| fs::canonicalize(c).is_ok_and(|cc| path_is_inside(&cc, dir))),
                };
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

    /// 保守识别「venv 内 bin/python 被调用」的运行态；裸 `python -m ...` 且 cwd 在外部时不判占用
    pub fn matches_venv_runtime(&self, dir: &Path) -> Vec<ProcessHit> {
        let norm_dir = fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
        if !norm_dir.join("pyvenv.cfg").is_file() && !norm_dir.join("bin/python").exists() {
            return Vec::new();
        }
        let bin_dir = norm_dir.join("bin");
        self.procs
            .iter()
            .filter(|p| {
                let exe_real = p
                    .exe_canon
                    .clone()
                    .or_else(|| p.exe.as_deref().and_then(|e| fs::canonicalize(e).ok()));
                let Some(exe_real) = exe_real else {
                    return false;
                };
                let Some(argv0) = p.cmd_joined.split_whitespace().next() else {
                    return false;
                };
                let argv0_path = Path::new(argv0);
                argv0_path.starts_with(&bin_dir)
                    && fs::canonicalize(argv0_path).is_ok_and(|av| av == exe_real)
            })
            .map(|p| self.hit_for_pid(p.pid))
            .collect()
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_dir_canonicalizes_symlinked_root() {
        let tmp = tempfile::TempDir::new().unwrap();
        let real = tmp.path().join("real");
        fs::create_dir_all(&real).unwrap();
        #[cfg(unix)]
        {
            let link = tmp.path().join("link");
            std::os::unix::fs::symlink(&real, &link).unwrap();
            let snap = ProcessSnapshot {
                procs: vec![ProcInfo {
                    pid: 42,
                    name: "python".into(),
                    exe: None,
                    cwd: Some(real.clone()),
                    cmd_joined: "python -m http.server".into(),
                    rss_bytes: 0,
                    paused: false,
                    exe_canon: None,
                    cwd_canon: None,
                }],
            };
            assert_eq!(snap.matches_dir(&link).len(), 1);
        }
    }

    #[test]
    fn venv_runtime_does_not_lock_shared_base_interpreter_process() {
        let tmp = tempfile::TempDir::new().unwrap();
        let venv = tmp.path().join("venv");
        fs::create_dir_all(venv.join("bin")).unwrap();
        fs::write(venv.join("pyvenv.cfg"), "home = /usr/bin\n").unwrap();
        let base = tmp.path().join("python3-base");
        fs::write(&base, b"#!/bin/sh\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&base, std::fs::Permissions::from_mode(0o755)).unwrap();
            std::os::unix::fs::symlink(&base, venv.join("bin/python")).unwrap();
            let snap = ProcessSnapshot {
                procs: vec![ProcInfo {
                    pid: 7,
                    name: "python3".into(),
                    exe: Some(base.clone()),
                    cwd: Some(tmp.path().to_path_buf()),
                    cmd_joined: "python3 -m http.server".into(),
                    rss_bytes: 0,
                    paused: false,
                    exe_canon: Some(base.clone()),
                    cwd_canon: None,
                }],
            };
            assert!(snap.matches_venv_runtime(&venv).is_empty());
            assert!(snap.matches_dir(&venv).is_empty());
        }
    }
}

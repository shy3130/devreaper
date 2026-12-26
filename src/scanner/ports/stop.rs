use super::{Listener, list};
use crate::i18n::tr;
use std::path::Path;
use std::time::{Duration, Instant};
use sysinfo::{Pid, Process, System};

pub(super) fn eligible_start(
    system: &System,
    owner: &Process,
    project: &Path,
    home: &Path,
) -> Option<u64> {
    let me = system.process(Pid::from_u32(std::process::id()))?;
    let pid = owner.pid().as_u32();
    if pid <= 1
        || pid > i32::MAX as u32
        || owner.pid() == me.pid()
        || owner.start_time() == 0
        || owner.user_id()? != me.user_id()?
        || owner.effective_user_id() != me.effective_user_id()
        || !project.is_absolute()
        || project == home
        || project.parent().is_none()
    {
        return None;
    }

    // An application profile can contain a package.json too. Don't offer to
    // close desktop applications, the agent host, or DevReaper itself.
    let exe = owner.exe()?;
    let name = exe.file_stem()?.to_str()?.to_ascii_lowercase();
    if exe
        .components()
        .any(|c| c.as_os_str().to_string_lossy().ends_with(".app"))
        || matches!(
            name.as_str(),
            "devreaper"
                | "codex"
                | "claude"
                | "cursor"
                | "chatgpt"
                | "code"
                | "electron"
                | "sshd"
                | "launchd"
                | "systemd"
        )
        || project.starts_with(home.join("Library/Application Support"))
        || project.starts_with(home.join(".dsh/profiles"))
    {
        return None;
    }
    crate::platform::ports::start_id(pid).filter(|id| *id > 0)
}

pub(crate) fn changed() -> String {
    tr(
        "监听进程或端口已变化，请刷新后重新确认。",
        "The listener or its ports changed. Refresh and review again.",
    )
    .into()
}

#[derive(Clone, Debug)]
pub struct StopPlan {
    created: Instant,
    pub(crate) listener: Listener,
    listeners: Vec<Listener>,
    pub(crate) shared_ports: Vec<u16>,
}

impl StopPlan {
    pub(crate) fn preview(pid: u32, port: u16, started_at: u64) -> Result<Self, String> {
        let rows = list()?;
        let listener = rows
            .iter()
            .find(|r| r.pid == Some(pid) && r.port == port && r.stop_started_at == Some(started_at))
            .ok_or_else(changed)?;
        Self::from_snapshot(listener, &rows)
    }

    pub(crate) fn from_snapshot(row: &Listener, rows: &[Listener]) -> Result<Self, String> {
        if row.stop_started_at.is_none() || row.pid.is_none() || row.project.is_none() {
            return Err(tr(
                "仅可停止当前用户的项目进程。",
                "Only your own project listeners can be stopped.",
            )
            .into());
        }
        let listeners: Vec<_> = rows.iter().filter(|r| r.pid == row.pid).cloned().collect();
        let shared_ports = listeners
            .iter()
            .filter(|r| {
                rows.iter()
                    .any(|other| other.port == r.port && other.pid != r.pid)
            })
            .map(|r| r.port)
            .collect();
        Ok(Self {
            created: Instant::now(),
            listener: row.clone(),
            listeners,
            shared_ports,
        })
    }

    pub(crate) fn ports(&self) -> Vec<u16> {
        self.listeners.iter().map(|l| l.port).collect()
    }

    pub(crate) fn confirm(self) -> Result<String, String> {
        if self.created.elapsed() > Duration::from_secs(60) {
            return Err(tr(
                "确认已过期，请重新选择进程。",
                "Confirmation expired. Select the process again.",
            )
            .into());
        }
        let pid = self.listener.pid.ok_or_else(changed)?;
        let started = self.listener.stop_started_at.ok_or_else(changed)?;
        let fresh = Self::preview(pid, self.listener.port, started)?;
        // Includes executable, project, working directory, start time and
        // every bound address, even those hidden by the current search.
        if self.listeners != fresh.listeners || self.shared_ports != fresh.shared_ports {
            return Err(changed());
        }
        crate::platform::ports::request_stop(pid, started)?;
        Ok(tr(
            &format!("已请求 PID {pid} 退出，端口列表将刷新。"),
            &format!("Requested PID {pid} to exit. Refreshing listeners."),
        )
        .to_owned())
    }
}

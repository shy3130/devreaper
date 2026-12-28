//! A snapshot of TCP listeners grouped by process and port. Project ownership
//! is based on the working directory, never on command lines or agent history.
use crate::config::{home_dir, shorten_home};
use crate::i18n::tr;
use crate::platform::ports::{Binding, bindings};
use crate::session::ledger::find_project_root;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::net::{IpAddr, SocketAddr};
use std::path::{Path, PathBuf};
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};

mod open;
pub(crate) use open::OpenTarget;
mod stop;
pub(crate) use stop::StopPlan;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct Listener {
    pub port: u16,
    pub pid: Option<u32>,
    pub addresses: Vec<IpAddr>,
    pub process: Option<String>,
    pub cwd: Option<String>,
    pub project: Option<String>,
    // Only eligible listeners get a stop control. The time identifies the
    // selection across refreshes; it is never sufficient to authorize a stop.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stop_started_at: Option<u64>,
    // A monitor may open a service even when it cannot stop its owner.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub open_started_at: Option<u64>,
    #[serde(skip)]
    exe: Option<PathBuf>,
}

impl Listener {
    // Process names and paths can contain terminal control characters.
    pub fn process_label(&self) -> String {
        self.process
            .as_deref()
            .unwrap_or("—")
            .replace(char::is_control, "?")
    }

    pub fn directory(&self) -> String {
        self.cwd
            .as_deref()
            .map(|cwd| shorten_home(Path::new(cwd)).replace(char::is_control, "?"))
            .unwrap_or_else(|| "—".into())
    }

    pub fn endpoints(&self) -> String {
        self.addresses
            .iter()
            .map(|addr| SocketAddr::new(*addr, self.port).to_string())
            .collect::<Vec<_>>()
            .join(", ")
    }
}

fn read_bindings() -> Result<Vec<Binding>, String> {
    bindings().map_err(|err| {
        format!(
            "{}: {err}",
            tr(
                "无法读取本机 TCP 监听端口",
                "Could not read local TCP listeners"
            )
        )
    })
}

pub(crate) fn list() -> Result<Vec<Listener>, String> {
    let bindings = read_bindings()?;
    let mut pids: Vec<_> = bindings
        .iter()
        .filter_map(|(_, pid)| pid.map(Pid::from_u32))
        .collect();
    pids.push(Pid::from_u32(std::process::id()));
    pids.sort_unstable();
    pids.dedup();
    let mut system = System::new();
    system.refresh_processes_specifics(
        ProcessesToUpdate::Some(&pids),
        true,
        ProcessRefreshKind::nothing()
            .with_cwd(UpdateKind::Always)
            .with_exe(UpdateKind::Always)
            .with_user(UpdateKind::Always),
    );
    Ok(group(bindings, &system))
}

// The monitor already collected process metadata for the guard. Omit the
// console's own listener so it doesn't look like a server for the current repo.
pub(crate) fn for_monitor(system: &System) -> Result<Vec<Listener>, String> {
    let mut bindings = read_bindings()?;
    bindings.retain(|(_, pid)| *pid != Some(std::process::id()));
    let mut rows = group(bindings, system);
    let mut starts = HashMap::new();
    for row in &mut rows {
        if let Some(pid) = row.pid {
            row.open_started_at = row.stop_started_at.or_else(|| {
                *starts.entry(pid).or_insert_with(|| {
                    #[cfg(any(target_os = "macos", target_os = "linux"))]
                    let start = crate::platform::ports::start_id(pid);
                    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
                    let start = system.process(Pid::from_u32(pid)).map(|p| p.start_time());
                    start.filter(|&id| id > 0)
                })
            });
        }
    }
    Ok(rows)
}

fn group(bindings: Vec<Binding>, system: &System) -> Vec<Listener> {
    let mut groups = BTreeMap::new();
    for (addr, pid) in bindings {
        groups
            .entry((addr.port(), pid))
            .or_insert_with(BTreeSet::new)
            .insert(addr.ip());
    }
    let home = home_dir();
    let mut projects = HashMap::new();
    let mut result = Vec::with_capacity(groups.len());
    for ((port, pid), addresses) in groups {
        let owner = pid.and_then(|p| system.process(Pid::from_u32(p)));
        let cwd = owner.and_then(|p| p.cwd()).filter(|p| p.is_absolute());
        let project = cwd.and_then(|path| {
            projects
                .entry(path)
                .or_insert_with(|| {
                    find_project_root(path, &home).map(|root| root.to_string_lossy().into_owned())
                })
                .clone()
        });
        let stop_started_at = project
            .as_deref()
            .and_then(|root| stop::eligible_start(system, owner?, Path::new(root), &home));
        result.push(Listener {
            port,
            pid,
            addresses: addresses.into_iter().collect(),
            process: owner.map(|p| p.name().to_string_lossy().into_owned()),
            cwd: cwd.map(|path| path.to_string_lossy().into_owned()),
            project,
            stop_started_at,
            open_started_at: None,
            exe: owner.and_then(|p| p.exe()).map(Path::to_owned),
        });
    }
    // Project first, then port and PID from the ordered groups above.
    result.sort_by(|a, b| {
        a.project
            .is_none()
            .cmp(&b.project.is_none())
            .then_with(|| a.project.cmp(&b.project))
    });
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_dual_stack_only_for_the_same_process_and_port() {
        let rows = group(
            vec![
                ("[::1]:5173".parse().unwrap(), Some(10)),
                ("127.0.0.1:5173".parse().unwrap(), Some(10)),
                ("127.0.0.1:5173".parse().unwrap(), Some(10)),
                ("127.0.0.1:5173".parse().unwrap(), Some(11)),
                ("127.0.0.1:9000".parse().unwrap(), None),
            ],
            &System::new(),
        );
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].endpoints(), "127.0.0.1:5173, [::1]:5173");
        assert_eq!(rows[1].pid, Some(11));
        assert_eq!(rows[2].pid, None);
        assert!(rows[2].project.is_none());
    }
}

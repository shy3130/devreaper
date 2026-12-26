//! Local TCP listeners. Never connect to the reported endpoints.
use crate::i18n::tr;
use std::net::SocketAddr;

#[cfg(any(target_os = "linux", test))]
mod linux;
#[cfg(target_os = "linux")]
pub(crate) use linux::bindings;

pub(crate) type Binding = (SocketAddr, Option<u32>);

// Use the kernel's process birth time. Several PIDs may be recycled in one
// second under heavy load, so keep the native precision where available.
#[cfg(target_os = "macos")]
pub(crate) fn start_id(pid: u32) -> Option<u64> {
    let mut info = std::mem::MaybeUninit::<libc::proc_bsdinfo>::uninit();
    let len = size_of::<libc::proc_bsdinfo>() as i32;
    // SAFETY: the kernel writes to the matching structure, read only on a full result.
    let n = unsafe {
        libc::proc_pidinfo(
            pid.try_into().ok()?,
            libc::PROC_PIDTBSDINFO,
            0,
            info.as_mut_ptr().cast(),
            len,
        )
    };
    if n != len {
        return None;
    }
    let info = unsafe { info.assume_init() };
    (info.pbi_pid == pid && info.pbi_start_tvsec > 0)
        .then_some(info.pbi_start_tvsec * 1_000_000 + info.pbi_start_tvusec)
}

#[cfg(target_os = "linux")]
pub(crate) fn start_id(pid: u32) -> Option<u64> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // The command in field 2 can include spaces and parentheses. Field 22
    // is the start time in clock ticks since boot.
    stat.rsplit_once(')')?
        .1
        .split_whitespace()
        .nth(19)?
        .parse()
        .ok()
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub(crate) fn start_id(pid: u32) -> Option<u64> {
    use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};
    let mut sys = System::new();
    let pid = Pid::from_u32(pid);
    sys.refresh_processes_specifics(
        ProcessesToUpdate::Some(&[pid]),
        true,
        ProcessRefreshKind::nothing(),
    );
    Some(sys.process(pid)?.start_time())
}

pub(crate) fn request_stop(pid: u32, started: u64) -> Result<(), String> {
    let stale = || {
        tr(
            "进程已变化，未发送停止请求。",
            "The process changed. Stop request cancelled.",
        )
        .to_owned()
    };
    if pid <= 1 || pid > i32::MAX as u32 || pid == std::process::id() || started == 0 {
        return Err(stale());
    }
    #[cfg(unix)]
    let target = rustix::process::Pid::from_raw(pid as i32).ok_or_else(stale)?;
    #[cfg(target_os = "linux")]
    let handle = rustix::process::pidfd_open(target, rustix::process::PidfdFlags::empty())
        .map_err(|e| e.to_string())?;
    if start_id(pid) != Some(started) {
        return Err(stale());
    }
    #[cfg(target_os = "linux")]
    let result = rustix::process::pidfd_send_signal(handle, rustix::process::Signal::TERM);
    #[cfg(all(unix, not(target_os = "linux")))]
    let result = rustix::process::kill_process(target, rustix::process::Signal::TERM);
    #[cfg(unix)]
    return result.map_err(|e| format!("PID {pid}: {e}"));
    #[cfg(windows)]
    {
        // Deliberately omit /F and /T. A process without a suitable window
        // may decline this request; never escalate to forced termination.
        use std::os::windows::process::CommandExt;
        let out = std::process::Command::new("taskkill.exe")
            .args(["/PID", &pid.to_string()])
            .creation_flags(0x08000000)
            .output()
            .map_err(|e| e.to_string())?;
        if !out.status.success() {
            return Err(tr(
                "进程未接受退出请求，请在启动它的终端中停止。",
                "The process did not accept the request. Stop it from its terminal.",
            )
            .into());
        }
        Ok(())
    }
}

#[cfg(all(unix, not(target_os = "linux")))]
pub(crate) fn bindings() -> std::io::Result<Vec<Binding>> {
    #[cfg(target_os = "macos")]
    let lsof = "/usr/sbin/lsof";
    #[cfg(not(target_os = "macos"))]
    let lsof = "lsof";
    let out = std::process::Command::new(lsof)
        .args(["-nP", "-iTCP", "-sTCP:LISTEN", "-Fptn"])
        .output()?;
    // lsof returns 1 without diagnostics when nothing matches.
    if !out.status.success()
        && !(out.status.code() == Some(1) && out.stdout.is_empty() && out.stderr.is_empty())
    {
        return Err(std::io::Error::other(format!("lsof: {}", out.status)));
    }
    Ok(parse_lsof(&String::from_utf8_lossy(&out.stdout)))
}

#[cfg(any(all(unix, not(target_os = "linux")), test))]
fn parse_lsof(output: &str) -> Vec<Binding> {
    let mut pid = None;
    let mut ipv6 = false;
    let mut result = Vec::new();
    for field in output.lines() {
        if let Some(value) = field.strip_prefix('p') {
            pid = value.parse().ok();
        } else if let Some(value) = field.strip_prefix('t') {
            ipv6 = value == "IPv6";
        } else if let Some(name) = field.strip_prefix('n') {
            let socket = match name.strip_prefix("*:") {
                Some(port) => port.parse().ok().map(|p| {
                    if ipv6 {
                        SocketAddr::from(([0u16; 8], p))
                    } else {
                        SocketAddr::from(([0u8; 4], p))
                    }
                }),
                None => name.parse().ok(),
            };
            if let Some(addr) = socket {
                result.push((addr, pid));
            }
        }
    }
    result
}

#[cfg(windows)]
pub(crate) fn bindings() -> std::io::Result<Vec<Binding>> {
    let out = std::process::Command::new("netstat.exe")
        .arg("-ano")
        .output()?;
    if !out.status.success() {
        return Err(std::io::Error::other(format!("netstat: {}", out.status)));
    }
    Ok(parse_netstat(&String::from_utf8_lossy(&out.stdout)))
}

#[cfg(any(windows, test))]
fn parse_netstat(output: &str) -> Vec<Binding> {
    output
        .lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            if fields.next()? != "TCP" {
                return None;
            }
            let local = fields.next()?.parse::<SocketAddr>().ok()?;
            // A listener has no peer. Avoid relying on a localized state name.
            let peer = fields.next()?.parse::<SocketAddr>().ok()?;
            if peer.port() != 0 || !peer.ip().is_unspecified() {
                return None;
            }
            fields.next()?;
            let pid = fields.next()?.parse().ok()?;
            Some((local, Some(pid)))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn macos_keeps_the_address_family_and_resets_pid() {
        let raw =
            "p22\nf4\ntIPv4\nn*:8000\nf5\ntIPv6\nn*:8000\np38\nf1\ntIPv6\nn[::1]:3333\nninvalid\n";
        assert_eq!(
            parse_lsof(raw),
            [
                ("0.0.0.0:8000".parse().unwrap(), Some(22)),
                ("[::]:8000".parse().unwrap(), Some(22)),
                ("[::1]:3333".parse().unwrap(), Some(38)),
            ]
        );
    }

    #[test]
    fn windows_ignores_clients_and_udp() {
        let raw = "TCP  0.0.0.0:3000 0.0.0.0:0 LISTENING  42\r\n\
                   TCP [::1]:8080 [::]:0 LISTENING  101\r\n\
                   TCP 127.0.0.1:55221 127.0.0.1:3000 ESTABLISHED 132\r\n\
                   UDP 0.0.0.0:9091 *:* 12\r\n";
        assert_eq!(
            parse_netstat(raw),
            [
                ("0.0.0.0:3000".parse().unwrap(), Some(42)),
                ("[::1]:8080".parse().unwrap(), Some(101)),
            ]
        );
    }
}

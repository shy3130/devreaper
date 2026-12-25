use crate::domain::format_bytes;
use crate::i18n::tr;
use crate::scanner::size::measure_path;
use std::path::Path;
use std::process::Command;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};

#[derive(Default)]
pub(super) struct Outcome {
    pub code: i32,
    pub peak: u64,
    pub busy: bool,
    pub stopped: bool,
    pub timed_out: bool,
}

pub(super) fn run(
    mut cmd: Command,
    root: &Path,
    limit: u64,
    stop: bool,
    timeout: Option<Duration>,
) -> Result<Outcome, String> {
    let interrupted = Arc::new(AtomicBool::new(false));
    crate::platform::register_term_signal(interrupted.clone());
    #[cfg(unix)]
    {
        use std::io::IsTerminal;
        use std::os::unix::process::CommandExt;
        // Never signal the caller's process group. Keep the whole foreground job together.
        cmd.process_group(0);
        // A read from the controlling terminal would suspend this separate process group.
        if std::io::stdin().is_terminal() {
            cmd.stdin(std::process::Stdio::null());
        }
    }
    // A disposable interpreter alone can already exceed a small explicit budget.
    if stop {
        let peak = measure_path(root).bytes;
        if peak > limit {
            eprintln!(
                "[DevReaper] {} {} > {}",
                tr(
                    "任务环境已超出预算，未启动程序",
                    "Environment over budget. Program not started"
                ),
                format_bytes(peak),
                format_bytes(limit)
            );
            return Ok(Outcome {
                code: 2,
                peak,
                stopped: true,
                busy: false,
                timed_out: false,
            });
        }
    }
    let spawned_at = Instant::now();
    let mut child = cmd.spawn().map_err(|e| e.to_string())?;
    #[cfg(unix)]
    let pgid = -(child.id() as i32);
    let mut outcome = Outcome::default();
    let mut next = Instant::now();
    let mut warned = false;
    loop {
        let status = child.try_wait().map_err(|e| e.to_string())?;
        if status.is_some() || Instant::now() >= next {
            let started = Instant::now();
            let bytes = measure_path(root).bytes;
            outcome.peak = outcome.peak.max(bytes);
            if bytes > limit && !warned {
                eprintln!(
                    "[DevReaper] {} {} > {}",
                    tr("任务空间超出预算", "Task disk budget exceeded"),
                    format_bytes(bytes),
                    format_bytes(limit)
                );
                warned = true;
            }
            // Avoid continuously walking large dependency trees during long jobs.
            next = Instant::now()
                + (started.elapsed() * 5).clamp(Duration::from_secs(1), Duration::from_secs(30));
        }
        let cancel = interrupted.load(Ordering::Relaxed);
        if let Some(status) = status {
            outcome.code = status.code().unwrap_or(1);
            #[cfg(unix)]
            {
                // A launcher can exit while a worker still owns the scratch directory.
                outcome.busy = unsafe { libc::kill(pgid, 0) } == 0
                    || std::io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH);
            }
            if cancel {
                outcome.code = 130;
            } else if stop && warned && status.success() {
                outcome.code = 2;
            }
            return Ok(outcome);
        }
        let timed_out = timeout.is_some_and(|limit| spawned_at.elapsed() >= limit);
        if cancel || timed_out || (warned && stop) {
            outcome.stopped = true;
            outcome.timed_out = timed_out && !cancel;
            outcome.code = if cancel {
                130
            } else if timed_out {
                124
            } else {
                2
            };
            // The group leader has not been reaped, so its PID cannot have been reused.
            #[cfg(unix)]
            unsafe {
                libc::kill(pgid, libc::SIGTERM);
            }
            #[cfg(not(unix))]
            let _ = child.kill();
            std::thread::sleep(Duration::from_millis(500));
            #[cfg(unix)]
            unsafe {
                libc::kill(pgid, libc::SIGKILL);
            }
            let _ = child.kill();
            child.wait().map_err(|e| e.to_string())?;
            return Ok(outcome);
        }
        std::thread::sleep(Duration::from_millis(80));
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn wall_clock_timeout_kills_process_group() {
        let tmp = tempfile::tempdir().unwrap();
        let mut cmd = Command::new("/bin/sh");
        cmd.args(["-c", "sleep 30"]);
        let start = Instant::now();
        let out = run(
            cmd,
            tmp.path(),
            u64::MAX,
            false,
            Some(Duration::from_millis(200)),
        )
        .unwrap();
        assert!(out.timed_out && out.stopped);
        assert_eq!(out.code, 124);
        assert!(start.elapsed() < Duration::from_secs(5));
    }
}

//! Coordinate CLI consoles only. Embedded web servers have independent lifetimes.
use super::{RunningWebServer, TOKEN_BYTES, console_url};
use crate::config::Config;
use crate::i18n::tr;
use serde::{Deserialize, Serialize};
use std::fs::{self, File, TryLockError};
use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::path::PathBuf;
use std::time::{Duration, Instant};

pub(super) enum Instance {
    Start(Lease),
    Reuse { port: u16, url: String },
}

// Never unlink the lock file: another process may already have opened its inode.
// The OS releases the exclusive lock even after an ungraceful exit.
pub(super) struct Lease {
    _lock: File,
    state: PathBuf,
}

#[derive(Serialize, Deserialize)]
struct Endpoint {
    pid: u32,
    port: u16,
    token: String,
    #[serde(default)]
    instance_id: String,
}

impl Lease {
    pub(super) fn publish(&self, server: &RunningWebServer) -> io::Result<()> {
        let endpoint = Endpoint {
            pid: std::process::id(),
            port: server.addr.port(),
            token: server.token.clone(),
            instance_id: server.instance_id.clone(),
        };
        // Keep the authenticated URL private and publish only a complete record.
        let mut file = tempfile::NamedTempFile::new_in(self.state.parent().unwrap())?;
        serde_json::to_writer(&mut file, &endpoint)?;
        file.persist(&self.state)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&self.state, fs::Permissions::from_mode(0o600))?;
            if let Some(parent) = self.state.parent() {
                let _ = fs::set_permissions(parent, fs::Permissions::from_mode(0o700));
            }
        }
        Ok(())
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.state);
    }
}

impl Endpoint {
    fn live(&self) -> bool {
        if self.port == 0
            || self.token.len() != TOKEN_BYTES * 2
            || !self.token.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return false;
        }
        // Do not send a credential to a stale or reassigned port.
        self.health().is_ok_and(|body| {
            body["ok"] == true
                && body["service"] == "devreaper-web"
                && body["pid"] == self.pid
                && !self.instance_id.is_empty()
                && body["instance_id"] == self.instance_id
        })
    }

    fn health(&self) -> io::Result<serde_json::Value> {
        let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, self.port));
        let timeout = Duration::from_millis(350);
        let mut stream = TcpStream::connect_timeout(&addr, timeout)?;
        stream.set_read_timeout(Some(timeout))?;
        stream.set_write_timeout(Some(timeout))?;
        write!(
            stream,
            "GET /api/health HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n"
        )?;
        let mut response = String::new();
        stream.take(4096).read_to_string(&mut response)?;
        let (headers, body) = response
            .split_once("\r\n\r\n")
            .ok_or(io::ErrorKind::InvalidData)?;
        if !headers.starts_with("HTTP/1.1 200 ") {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(serde_json::from_str(body)?)
    }
}

pub(super) fn claim() -> io::Result<Instance> {
    // A developer's live-reload preview must not take over the installed UI.
    let dev = std::env::var("DEVREAPER_APP_HTML").is_ok_and(|s| !s.trim().is_empty());
    let dir = Config::data_dir().join(if dev { "ui-dev" } else { "ui" });
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.recursive(true).create(&dir)?;
    let state = dir.join("session.json");
    let lock = File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join("console.lock"))?;
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        match lock.try_lock() {
            Ok(()) => {
                let lease = Lease { _lock: lock, state };
                match fs::remove_file(&lease.state) {
                    Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
                    _ => return Ok(Instance::Start(lease)),
                }
            }
            Err(TryLockError::Error(e)) => return Err(e),
            Err(TryLockError::WouldBlock) => {}
        }
        // The winner might still be starting, or exiting between these checks.
        if let Ok(data) = fs::read(&state)
            && let Ok(endpoint) = serde_json::from_slice::<Endpoint>(&data)
            && endpoint.live()
        {
            return Ok(Instance::Reuse {
                port: endpoint.port,
                url: console_url(endpoint.port, &endpoint.token),
            });
        }
        if Instant::now() >= deadline {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                tr(
                    "已有控制台尚未响应，请稍后重试。",
                    "The existing console is not responding. Try again shortly.",
                ),
            ));
        }
        std::thread::sleep(Duration::from_millis(40));
    }
}

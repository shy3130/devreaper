use serde_json::Value;
use std::fs;
use std::io::Read;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};
use tempfile::TempDir;

struct Console(Child);

impl Drop for Console {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn launch(home: &Path, args: &[&str]) -> Console {
    Console(
        Command::new(env!("CARGO_BIN_EXE_devreaper"))
            .env("HOME", home)
            .env("USERPROFILE", home)
            .env_remove("DEVREAPER_APP_HTML")
            .env("PATH", home)
            .args(["ui", "--lang", "en"])
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap(),
    )
}

fn wait_until(mut ready: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(10);
    while !ready() {
        assert!(Instant::now() < end, "console did not reach expected state");
        std::thread::sleep(Duration::from_millis(25));
    }
}

fn endpoint(home: &Path, pid: u32) -> Value {
    let path = home.join(".local/share/devreaper/ui/session.json");
    let mut state = Value::Null;
    wait_until(|| {
        state = fs::read(&path)
            .ok()
            .and_then(|raw| serde_json::from_slice(&raw).ok())
            .unwrap_or_default();
        state["pid"] == pid
    });
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(path.metadata().unwrap().permissions().mode() & 0o077, 0);
    }
    state
}

fn url(state: &Value) -> String {
    format!(
        "http://127.0.0.1:{}/?token={}",
        state["port"],
        state["token"].as_str().unwrap()
    )
}

fn assert_reused(mut cli: Console, expected: &str) {
    wait_until(|| cli.0.try_wait().unwrap().is_some());
    assert!(cli.0.wait().unwrap().success());
    let mut text = String::new();
    cli.0
        .stdout
        .take()
        .unwrap()
        .read_to_string(&mut text)
        .unwrap();
    assert!(text.contains("Reusing") && text.contains(expected));
}

#[test]
fn concurrent_launches_share_one_owner_and_authenticated_url() {
    let home = TempDir::new().unwrap();
    let mut consoles: Vec<_> = (0..6)
        .map(|_| launch(home.path(), &["--no-open"]))
        .collect();
    wait_until(|| {
        consoles
            .iter_mut()
            .filter_map(|p| p.0.try_wait().unwrap())
            .count()
            >= 5
    });
    let i = consoles
        .iter_mut()
        .position(|p| p.0.try_wait().unwrap().is_none())
        .expect("no owner");
    let owner = consoles.swap_remove(i);
    let live = endpoint(home.path(), owner.0.id());
    let expected = url(&live);
    for other in consoles {
        assert_reused(other, &expected);
    }
    let port = live["port"].to_string();
    assert_reused(
        launch(home.path(), &["--no-open", "--port", &port]),
        &expected,
    );
    let other = if port == "8765" { "8766" } else { "8765" };
    assert_reused(
        launch(home.path(), &["--no-open", "--port", other]),
        &expected,
    );
    assert!(endpoint(home.path(), owner.0.id()) == live);
}

#[test]
fn occupied_port_does_not_publish_an_endpoint_or_prevent_a_retry() {
    let home = TempDir::new().unwrap();
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = listener.local_addr().unwrap().port().to_string();
    let mut blocked = launch(home.path(), &["--no-open", "--port", &port]);
    wait_until(|| blocked.0.try_wait().unwrap().is_some());
    assert!(!blocked.0.wait().unwrap().success());
    assert!(
        !home
            .path()
            .join(".local/share/devreaper/ui/session.json")
            .exists()
    );
    let owner = launch(home.path(), &["--no-open"]);
    let live = endpoint(home.path(), owner.0.id());
    assert_ne!(live["port"].to_string(), port);
    assert_reused(launch(home.path(), &["--no-open"]), &url(&live));
}

#[test]
fn crashed_owner_does_not_block_restart_or_reuse_old_credentials() {
    let home = TempDir::new().unwrap();
    let first = launch(home.path(), &["--no-open"]);
    let old = endpoint(home.path(), first.0.id());
    drop(first); // force-kill, so the OS releases the lock but the record remains
    let next = launch(home.path(), &["--no-open"]);
    let live = endpoint(home.path(), next.0.id());
    assert!(old["token"] != live["token"]);
    assert_reused(launch(home.path(), &["--no-open"]), &url(&live));
}

#[test]
fn web_port_links_only_redirect_to_the_selected_live_listener() {
    use std::io::Write;
    use std::net::{TcpListener, TcpStream};

    let home = TempDir::new().unwrap();
    let service = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = service.local_addr().unwrap().port();
    let owner = launch(home.path(), &["--no-open"]);
    let state = endpoint(home.path(), owner.0.id());
    let console = format!("127.0.0.1:{}", state["port"]);
    let token = state["token"].as_str().unwrap();
    let request = |query: String| {
        let mut stream = TcpStream::connect(&console).unwrap();
        stream.write_all(query.as_bytes()).unwrap();
        let mut reply = String::new();
        stream.read_to_string(&mut reply).unwrap();
        reply
    };
    let body =
        r#"{"name":"get_live_state","arguments":{"include_sessions":false,"include_ports":true}}"#;
    let reply = request(format!(
        "POST /api/tool HTTP/1.1\r\nHost: {console}\r\nX-DevReaper-Token: {token}\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    ));
    let live: Value = serde_json::from_str(reply.split_once("\r\n\r\n").unwrap().1).unwrap();
    let pid = std::process::id();
    let row = live["structuredContent"]["ports"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["port"] == port && r["pid"] == pid)
        .unwrap();
    let start = row["open_started_at"].as_u64().unwrap();
    let get = |host, site, cookie, id| {
        request(format!(
            "GET /api/open-port?port={port}&pid={pid}&address=127.0.0.1&started_at={id} HTTP/1.1\r\nHost: {host}\r\nSec-Fetch-Site: {site}\r\nCookie: devreaper_token={cookie}\r\n\r\n"
        ))
    };
    for header in ["Sec-Purpose: prefetch", "Sec-Fetch-Mode: no-cors"] {
        let prefetch = request(format!(
            "GET /api/open-port?port={port}&pid={pid}&address=127.0.0.1&started_at={start} HTTP/1.1\r\nHost: {console}\r\n{header}\r\nCookie: devreaper_token={token}\r\n\r\n"
        ));
        assert!(prefetch.starts_with("HTTP/1.1 403"));
    }
    for (host, site, cookie) in [
        (console.as_str(), "same-origin", "wrong"),
        (console.as_str(), "cross-site", token),
        ("localhost", "same-origin", token),
    ] {
        assert!(get(host, site, cookie, start).starts_with("HTTP/1.1 403"));
    }
    let open = |id| get(&console, "same-origin", token, id);
    let ok = open(start);
    assert!(ok.starts_with("HTTP/1.1 302"));
    assert!(ok.contains(&format!("Location: http://localhost:{port}\r\n")));
    assert!(ok.contains("Referrer-Policy: no-referrer"));
    assert!(!ok.contains(token));
    assert!(open(start + 1).starts_with("HTTP/1.1 409"));
    drop(service);
    let stale = open(start);
    assert!(stale.starts_with("HTTP/1.1 409"));
    assert!(!stale.contains("Location:"));
}

#[cfg(unix)]
#[test]
fn reuse_opens_the_running_console_and_shutdown_removes_credentials() {
    use std::os::unix::fs::PermissionsExt;
    let home = TempDir::new().unwrap();
    let opener = home.path().join(if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    });
    fs::write(
        &opener,
        r#"#!/bin/sh
printf '%s' "$1" > "$HOME/opened"
for i in 1 2 3 4 5 6 7 8 9 10; do
  [ -e "$HOME/release" ] && exit 0
  /bin/sleep 0.1
done
: > "$HOME/blocked"
"#,
    )
    .unwrap();
    fs::set_permissions(&opener, fs::Permissions::from_mode(0o700)).unwrap();
    let mut owner = launch(home.path(), &["--no-open"]);
    let expected = url(&endpoint(home.path(), owner.0.id()));
    let opened = home.path().join("opened");
    assert_reused(launch(home.path(), &["--no-open"]), &expected);
    assert!(!opened.exists());
    assert_reused(launch(home.path(), &[]), &expected);
    wait_until(|| fs::read_to_string(&opened).is_ok_and(|s| s == expected));
    fs::write(home.path().join("release"), "").unwrap();
    assert!(!home.path().join("blocked").exists());
    assert_eq!(unsafe { libc::kill(owner.0.id() as i32, libc::SIGTERM) }, 0);
    wait_until(|| owner.0.try_wait().unwrap().is_some());
    assert!(owner.0.wait().unwrap().success());
    assert!(
        !home
            .path()
            .join(".local/share/devreaper/ui/session.json")
            .exists()
    );
}

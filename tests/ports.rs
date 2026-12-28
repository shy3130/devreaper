use devreaper::platform::normalize_for_match;
use serde_json::{Value, json};
use std::io::Write;
use std::net::TcpListener;
use std::path::Path;
use std::process::{Command, Stdio};

fn query(port: u16, workspace: &Path) -> Vec<Value> {
    let out = Command::new(env!("CARGO_BIN_EXE_devreaper"))
        .args([
            "ports",
            "--json",
            "--port",
            &port.to_string(),
            "--workspace",
        ])
        .arg(workspace)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}

#[test]
fn cli_finds_a_real_listener_in_the_workspace_and_observes_its_exit() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let rows = query(port, Path::new("."));
    let owner = rows
        .iter()
        .find(|r| r["pid"] == std::process::id())
        .unwrap();
    assert_eq!(owner["port"], port);
    assert!(owner.get("open_started_at").is_none());
    assert!(
        owner["addresses"]
            .as_array()
            .unwrap()
            .contains(&json!("127.0.0.1"))
    );
    assert!(owner["process"].is_string());
    let cwd = normalize_for_match(&std::env::current_dir().unwrap());
    for field in ["cwd", "project"] {
        let path = Path::new(owner[field].as_str().unwrap());
        assert_eq!(normalize_for_match(path), cwd);
    }
    let other = tempfile::tempdir().unwrap();
    assert!(query(port, other.path()).is_empty());
    drop(listener);
    assert!(
        !query(port, Path::new("."))
            .iter()
            .any(|row| row["pid"] == std::process::id())
    );
}

#[test]
fn monitor_requests_ports_explicitly_and_never_returns_process_arguments() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let home = tempfile::tempdir().unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_devreaper"))
        .arg("mcp")
        .env("HOME", home.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    for (id, args) in [
        json!({"include_sessions": false}),
        json!({"include_sessions": false, "include_ports": true}),
    ]
    .iter()
    .enumerate()
    {
        writeln!(
            stdin,
            "{}",
            json!({
                "jsonrpc":"2.0", "id":id, "method":"tools/call",
                "params": {"name":"get_live_state", "arguments":args}
            })
        )
        .unwrap();
    }
    drop(stdin);
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success());
    let responses: Vec<Value> = std::str::from_utf8(&out.stdout)
        .unwrap()
        .lines()
        .map(|line| {
            serde_json::from_str::<Value>(line).unwrap()["result"]["structuredContent"].take()
        })
        .collect();
    assert!(responses[0].get("ports").is_none());
    assert!(responses[0].get("ports_error").is_none());
    assert_eq!(responses[1]["sessions"], json!([]));
    let rows = responses[1]["ports"].as_array().unwrap();
    assert!(rows.iter().any(|row| row["port"] == port
        && row["pid"] == std::process::id()
        && row["open_started_at"].as_u64().is_some_and(|id| id > 0)));
    for row in rows {
        assert!(row.as_object().unwrap().keys().all(|key| {
            matches!(
                key.as_str(),
                "port"
                    | "pid"
                    | "process"
                    | "cwd"
                    | "project"
                    | "addresses"
                    | "stop_started_at"
                    | "open_started_at"
            )
        }));
    }
}

#[cfg(unix)]
#[test]
fn only_a_reviewed_unchanged_project_listener_can_be_stopped() {
    use devreaper::mcp::McpServer;
    use std::fs;
    use std::io::{BufRead, BufReader};
    use std::os::unix::process::ExitStatusExt;
    use std::time::{Duration, Instant};

    // The subprocess owns all test listeners. It creates another listener
    // on demand, and exits on stdin EOF even if the parent test panics.
    if std::env::var_os("DEVREAPER_PORT_CHILD").is_some() {
        let mut listeners = vec![];
        loop {
            let sock = TcpListener::bind("127.0.0.1:0").unwrap();
            println!("PORT={}", sock.local_addr().unwrap().port());
            std::io::stdout().flush().unwrap();
            listeners.push(sock);
            if std::io::stdin().read_line(&mut String::new()).unwrap() == 0 {
                return;
            }
        }
    }
    let project = tempfile::tempdir().unwrap();
    fs::create_dir(project.path().join(".git")).unwrap();
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "only_a_reviewed_unchanged_project_listener_can_be_stopped",
            "--nocapture",
        ])
        .current_dir(project.path())
        .env("DEVREAPER_PORT_CHILD", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let pid = child.id();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let mut next_port = || -> u16 {
        lines
            .find_map(|line| line.unwrap().split_once("PORT=")?.1.trim().parse().ok())
            .unwrap()
    };
    let port = next_port();
    let rows = query(port, project.path());
    let started = rows.iter().find(|row| row["pid"] == pid).unwrap()["stop_started_at"]
        .as_u64()
        .unwrap();
    let mut server = McpServer::default_server();
    let mut call = |action: &str, id: &Value, start: u64| {
        server.call_tool("stop_project_port", &json!({
            "action": action, "pid": pid, "port": port, "started_at": start, "confirmation_id": id
        }))
    };
    assert_eq!(call("confirm", &Value::Null, started)["isError"], true);
    assert_eq!(call("preview", &Value::Null, started + 1)["isError"], true);
    let first = call("preview", &Value::Null, started);
    assert_eq!(first["structuredContent"]["ports"], json!([port]));
    assert_eq!(call("confirm", &json!("wrong"), started)["isError"], true);
    let old = call("preview", &Value::Null, started);
    writeln!(child.stdin.as_mut().unwrap(), "one more").unwrap();
    let second = next_port();
    assert_eq!(
        call(
            "confirm",
            &old["structuredContent"]["confirmation_id"],
            started
        )["isError"],
        true
    );
    assert!(child.try_wait().unwrap().is_none());

    let current = call("preview", &Value::Null, started);
    let mut ports = [port, second];
    ports.sort_unstable();
    assert_eq!(current["structuredContent"]["ports"], json!(ports));
    let id = &current["structuredContent"]["confirmation_id"];
    assert_eq!(
        call("confirm", id, started)["structuredContent"]["ok"],
        true
    );
    assert_eq!(call("confirm", id, started)["isError"], true);
    let limit = Instant::now() + Duration::from_secs(3);
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            assert_eq!(status.signal(), Some(libc::SIGTERM));
            break;
        }
        assert!(Instant::now() < limit);
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn open_local_port_rejects_invalid_or_missing_identity_without_launching_a_browser() {
    use devreaper::mcp::McpServer;

    let mut server = McpServer::default_server();
    for args in [
        json!({"port": 0, "locale": "en"}),
        json!({"port": 70000, "locale": "en"}),
        json!({"port": "3000", "locale": "en"}),
    ] {
        let res = server.call_tool("open_local_port", &args);
        assert_eq!(res["isError"], true);
        assert!(
            res["structuredContent"]["message"]
                .as_str()
                .unwrap()
                .contains("Invalid port")
        );
    }

    let missing = server.call_tool("open_local_port", &json!({"port": 5173, "locale": "zh"}));
    assert_eq!(missing["isError"], true);
    assert!(
        missing["structuredContent"]["message"]
            .as_str()
            .unwrap()
            .contains("刷新")
    );
    assert!(missing["structuredContent"].get("fallback_host").is_none());
}

#[test]
fn mcp_list_ports_finds_workspace_listeners_flags_duplicates_and_hides_args() {
    use devreaper::mcp::McpServer;

    let l1 = TcpListener::bind("127.0.0.1:0").unwrap();
    let l2 = TcpListener::bind("127.0.0.1:0").unwrap();
    let p1 = l1.local_addr().unwrap().port();
    let p2 = l2.local_addr().unwrap().port();

    let mut server = McpServer::default_server();

    let invalid = server.call_tool("list_ports", &json!({ "port": 0 }));
    assert_eq!(invalid["isError"], true);

    let single = server.call_tool("list_ports", &json!({ "workspace": ".", "port": p1 }));
    assert!(single.get("isError").is_none());
    let rows = single["structuredContent"]["listeners"].as_array().unwrap();
    let hit = rows
        .iter()
        .find(|r| r["port"] == p1 && r["pid"] == std::process::id())
        .unwrap();
    assert!(hit.as_object().unwrap().keys().all(|k| matches!(
        k.as_str(),
        "port" | "pid" | "addresses" | "process" | "cwd" | "project"
    )));

    let all_ws = server.call_tool("list_ports", &json!({ "workspace": "." }));
    let dups = all_ws["structuredContent"]["duplicate_projects"]
        .as_array()
        .unwrap();
    assert!(dups.iter().any(|d| {
        let ports = d["ports"].as_array().unwrap();
        ports.contains(&json!(p1)) && ports.contains(&json!(p2))
    }));
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn panel_answers_ping_during_launch_and_rechecks_before_host_fallback() {
    use std::fs;
    use std::io::{BufRead, BufReader};
    use std::os::unix::fs::PermissionsExt;
    use std::time::{Duration, Instant};

    let home = tempfile::tempdir().unwrap();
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
  [ -e "$HOME/release" ] && break
  /bin/sleep 0.1
done
exit 7
"#,
    )
    .unwrap();
    fs::set_permissions(&opener, fs::Permissions::from_mode(0o700)).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let mut child = Command::new(env!("CARGO_BIN_EXE_devreaper"))
        .args(["mcp", "--panel"])
        .env("HOME", home.path())
        .env("PATH", home.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let mut read = || serde_json::from_str::<Value>(&lines.next().unwrap().unwrap()).unwrap();
    let mut send = |id, name: &str, args: &Value| {
        let msg = if name == "ping" {
            json!({"jsonrpc": "2.0", "id": id, "method": name})
        } else {
            json!({"jsonrpc": "2.0", "id": id, "method": "tools/call",
                "params": {"name": name, "arguments": args}})
        };
        writeln!(stdin, "{msg}").unwrap();
    };
    send(
        1,
        "get_live_state",
        &json!({"include_ports":true,"include_sessions":false}),
    );
    let live = read();
    let row = live["result"]["structuredContent"]["ports"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["port"] == port && row["pid"] == std::process::id())
        .unwrap();
    let args = json!({"pid": row["pid"], "port": port, "started_at": row["open_started_at"],
        "address": "127.0.0.1", "locale":"en"});
    let url = format!("http://localhost:{port}");
    let opened = home.path().join("opened");
    let release = home.path().join("release");
    let wait_for_opener = || {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !fs::read_to_string(&opened).is_ok_and(|s| s == url) {
            assert!(Instant::now() < deadline, "launcher was never called");
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    send(2, "open_local_port", &args);
    wait_for_opener();
    send(3, "ping", &Value::Null);
    assert_eq!(read()["id"], 3);
    fs::write(&release, "").unwrap();
    let failed = read();
    assert_eq!(failed["id"], 2);
    let data = &failed["result"]["structuredContent"];
    assert_eq!(data["ok"], false);
    assert_eq!(data["url"], url);
    assert_eq!(data["fallback_host"], true);

    fs::remove_file(&opened).unwrap();
    fs::remove_file(&release).unwrap();
    send(4, "open_local_port", &args);
    wait_for_opener();
    drop(listener);
    fs::write(&release, "").unwrap();
    let changed = read();
    assert_eq!(changed["result"]["isError"], true);
    assert!(
        changed["result"]["structuredContent"]
            .get("fallback_host")
            .is_none()
    );
    fs::remove_file(&opened).unwrap();
    send(5, "open_local_port", &args);
    assert_eq!(read()["result"]["isError"], true);
    assert!(!opened.exists());
    drop(stdin);
    assert!(child.wait().unwrap().success());
}

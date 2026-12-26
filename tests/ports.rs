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
    assert!(
        rows.iter()
            .any(|row| row["port"] == port && row["pid"] == std::process::id())
    );
    for row in rows {
        assert!(row.as_object().unwrap().keys().all(|key| {
            matches!(
                key.as_str(),
                "port" | "pid" | "process" | "cwd" | "project" | "addresses" | "stop_started_at"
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

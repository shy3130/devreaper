use devreaper::mcp::{MCP_APP_MIME, MONITOR_URI};
use serde_json::{Value, json};
use std::io::Write;
use std::process::{Command, Stdio};

#[test]
fn codex_panel_opens_without_a_prompt_and_keeps_agent_tools_separate() {
    let home = tempfile::tempdir().unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_devreaper"))
        .args(["mcp", "--panel"])
        .env("HOME", home.path())
        .env("USERPROFILE", home.path())
        .env_remove("DEVREAPER_APP_HTML")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    for (id, (method, params)) in [
        ("initialize", json!({"protocolVersion": "2025-11-25"})),
        ("tools/list", json!({})),
        ("resources/read", json!({"uri": MONITOR_URI})),
        (
            "tools/call",
            json!({"name": "open_monitor", "arguments": {}}),
        ),
        (
            "tools/call",
            json!({"name": "check_budget", "arguments": {}}),
        ),
    ]
    .into_iter()
    .enumerate()
    {
        writeln!(
            input,
            "{}",
            json!({"jsonrpc":"2.0", "id":id, "method":method, "params":params})
        )
        .unwrap();
    }
    drop(input);
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    let results: Vec<Value> = String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap()["result"].take())
        .collect();
    assert_eq!(results.len(), 5);
    assert!(results[0]["instructions"].is_null());
    assert!(results[0]["capabilities"]["prompts"].is_null());
    let tools = results[1]["tools"].as_array().unwrap();
    assert!(
        tools
            .iter()
            .all(|t| t["_meta"]["ui"]["visibility"] == json!(["app"]))
    );
    for name in [
        "get_live_state",
        "open_local_port",
        "stop_project_port",
        "get_host_scan",
        "archive_create",
        "archive_search",
    ] {
        assert!(tools.iter().any(|t| t["name"] == name));
    }
    assert!(!tools.iter().any(|t| t["name"] == "check_budget"));
    let open = tools.iter().find(|t| t["name"] == "open_monitor").unwrap();
    assert_eq!(open["title"], "DevReaper");
    assert_eq!(open["_meta"]["ui"]["resourceUri"], MONITOR_URI);
    assert!(
        open["icons"][0]["src"]
            .as_str()
            .unwrap()
            .starts_with("data:image/")
    );
    let entries = open["_meta"]["openai/ui"]["entrypoints"]
        .as_array()
        .unwrap();
    for kind in ["global", "thread"] {
        assert!(entries.iter().any(|e| e["type"] == kind));
    }
    let page = &results[2]["contents"][0];
    assert_eq!(page["mimeType"], MCP_APP_MIME);
    assert!(page["_meta"]["ui"]["permissions"]["clipboardWrite"].is_object());
    assert!(
        page["text"]
            .as_str()
            .unwrap()
            .contains("data-view=\"ports\"")
    );
    assert!(results[3]["structuredContent"]["sessions"].is_array());
    assert_eq!(results[4]["isError"], true);
}

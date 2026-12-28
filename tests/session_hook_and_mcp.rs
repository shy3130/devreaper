use devreaper::agent_setup::{SetupComponents, run_agent_setup};
use devreaper::cleaner::{ArchiveStore, QuarantineStore};
use devreaper::config::Config;
use devreaper::mcp::{MCP_APP_MIME, MONITOR_URI, McpServer};
use devreaper::scanner::env_advise::advise_workspace_envs;
use devreaper::session::ledger::{SessionAgent, SessionLedger};
use devreaper::session::{
    AttributionConfidence, EnvSource, HookFormat, SessionStore, handle_hook_json,
    handle_hook_json_with_format,
};
use serde_json::{Value, json};
use std::fs;
use tempfile::TempDir;

fn make_fake_venv(dir: &std::path::Path) {
    fs::create_dir_all(dir.join("bin")).unwrap();
    fs::write(dir.join("pyvenv.cfg"), "home = /usr/bin\nuv = 0.6.0\n").unwrap();
    fs::write(dir.join("bin/python"), "#!/bin/sh\n").unwrap();
}

#[test]
fn session_start_detects_project_env_and_skips_parent_workspace_subrepos() {
    let tmp = TempDir::new().unwrap();
    let store = SessionStore::new(tmp.path().join("sessions"));
    let cfg = Config::default();

    // 1. 独立项目（有 pyproject.toml + .venv）-> 应检测到并输出 user_markdown + model 复用提醒
    let proj = tmp.path().join("my-app");
    fs::create_dir_all(&proj).unwrap();
    fs::write(proj.join("pyproject.toml"), "[project]\nname = 'demo'\n").unwrap();
    make_fake_venv(&proj.join(".venv"));

    let input = json!({
        "hookEventName": "SessionStart",
        "conversationId": "conv-start-1",
        "workspacePaths": [proj.display().to_string()],
        "cwd": proj.display().to_string()
    });
    let out = handle_hook_json(&input.to_string(), &cfg, &store);
    let parsed: Value = serde_json::from_str(&out).unwrap();
    let step = &parsed["injectSteps"][0]["systemMessage"];
    assert!(step["metadata"]["user_markdown"].as_str().unwrap().contains(".venv"));
    assert!(step["systemMessage"].as_str().unwrap().contains("Reuse compatible environments"));

    let ledger = store.load("conv-start-1").unwrap();
    assert_eq!(ledger.agent, Some(SessionAgent::Antigravity));
    assert_eq!(ledger.envs.len(), 1);
    assert_eq!(ledger.envs[0].source, EnvSource::PreExisting);

    // 2. 多项目总目录仅传给模型任务规划规则，不深扫子仓库或向用户弹窗。
    let parent_ws = tmp.path().join("all-projects");
    let sub_repo = parent_ws.join("unrelated-repo");
    fs::create_dir_all(&sub_repo).unwrap();
    make_fake_venv(&sub_repo.join(".venv"));

    let parent_input = json!({
        "hookEventName": "SessionStart",
        "conversationId": "conv-parent-1",
        "workspacePaths": [parent_ws.display().to_string()],
        "cwd": parent_ws.display().to_string()
    });
    let parent_out = handle_hook_json(&parent_input.to_string(), &cfg, &store);
    let start: Value = serde_json::from_str(&parent_out).unwrap();
    let message = &start["injectSteps"][0]["systemMessage"];
    assert!(message["systemMessage"].as_str().unwrap().contains("task run --auto"));
    assert!(message["metadata"].is_null());
    assert!(!parent_out.contains("unrelated-repo"));
    assert!(store.load("conv-parent-1").unwrap().envs.is_empty());
}

#[test]
fn pre_tool_use_guards_duplicate_venv_without_false_positives() {
    let tmp = TempDir::new().unwrap();
    let store = SessionStore::new(tmp.path().join("sessions"));
    let cfg = Config::default();

    let proj = tmp.path().join("proj-with-venv");
    fs::create_dir_all(&proj).unwrap();
    fs::write(proj.join("pyproject.toml"), "").unwrap();
    make_fake_venv(&proj.join(".venv"));

    // 已有 .venv，试图新建 .venv2 -> 触发 ask 弹窗确认
    let dup_input = json!({
        "hookEventName": "PreToolUse",
        "conversationId": "conv-dup",
        "workspacePaths": [proj.display().to_string()],
        "cwd": proj.display().to_string(),
        "toolCall": {
            "id": "call_1",
            "name": "run_command",
            "args": { "CommandLine": "python3 -m venv .venv2" }
        }
    });
    let out: Value = serde_json::from_str(&handle_hook_json(&dup_input.to_string(), &cfg, &store)).unwrap();
    assert_eq!(out["decision"], "ask");
    assert!(out["reason"].as_str().unwrap().contains(".venv"));

    // 只读 echo 不应误报
    let echo_input = json!({
        "hookEventName": "PreToolUse",
        "conversationId": "conv-dup",
        "workspacePaths": [proj.display().to_string()],
        "cwd": proj.display().to_string(),
        "toolCall": {
            "id": "call_2",
            "name": "run_command",
            "args": { "CommandLine": "echo 'python3 -m venv .venv2'" }
        }
    });
    let echo_out: Value =
        serde_json::from_str(&handle_hook_json(&echo_input.to_string(), &cfg, &store)).unwrap();
    assert_eq!(echo_out["decision"], "allow");

    // 空项目尚无虚拟环境，首次新建 .venv -> 明确返回 allow 放行
    let clean_proj = tmp.path().join("proj-empty");
    fs::create_dir_all(&clean_proj).unwrap();
    let first_input = json!({
        "hookEventName": "PreToolUse",
        "conversationId": "conv-first",
        "workspacePaths": [clean_proj.display().to_string()],
        "cwd": clean_proj.display().to_string(),
        "toolCall": {
            "id": "call_3",
            "name": "run_command",
            "args": { "CommandLine": "uv venv .venv" }
        }
    });
    let first_out: Value =
        serde_json::from_str(&handle_hook_json(&first_input.to_string(), &cfg, &store)).unwrap();
    assert_eq!(first_out["decision"], "allow");
}

#[test]
fn post_tool_use_dual_channel_attribution_and_zero_token_debounced_hints() {
    let tmp = TempDir::new().unwrap();
    let store = SessionStore::new(tmp.path().join("sessions"));
    let mut cfg = Config::default();
    cfg.session.temp_delta_hint_mb = 1; // 1 MiB 方便测试增量触发

    let proj = tmp.path().join("quant-proj");
    fs::create_dir_all(&proj).unwrap();

    // 使用真实系统 /tmp 下的唯一非隐藏测试目录（.tmp* 隐藏项受系统白名单保护），测试结束自动清理
    let exact_dir = tempfile::Builder::new()
        .prefix("devreaper-test-exact-")
        .tempdir_in(devreaper::platform::system_tmp_path())
        .unwrap();
    let exact_file = exact_dir.path().join("result.csv");
    fs::write(&exact_file, "a,b\n1,2\n").unwrap();

    // 1. write_file 命中精确归因
    let write_hook = json!({
        "hookEventName": "PostToolUse",
        "conversationId": "conv-track",
        "workspacePaths": [proj.display().to_string()],
        "cwd": proj.display().to_string(),
        "toolCall": {
            "id": "call_w1",
            "name": "write_file",
            "args": { "Path": exact_file.display().to_string() }
        }
    });
    assert_eq!(handle_hook_json(&write_hook.to_string(), &cfg, &store), "{}");

    let ledger = store.load("conv-track").unwrap();
    assert_eq!(ledger.temps.len(), 1);
    assert_eq!(ledger.temps[0].confidence, AttributionConfidence::Exact);

    // 2. 下一次 PreInvocation 输出零模型 token 的 user_markdown 提示
    let inv1 = json!({
        "hookEventName": "PreInvocation",
        "conversationId": "conv-track",
        "workspacePaths": [proj.display().to_string()],
        "invocationNum": 1
    });
    let out1: Value = serde_json::from_str(&handle_hook_json(&inv1.to_string(), &cfg, &store)).unwrap();
    let sm1 = &out1["injectSteps"][0]["systemMessage"];
    assert_eq!(sm1["systemMessage"], "");
    assert!(
        sm1["metadata"]["user_markdown"]
            .as_str()
            .unwrap()
            .contains(exact_dir.path().file_name().unwrap().to_str().unwrap())
    );

    // 3. 无变化时再次调用 PreInvocation -> 严格静默不刷屏
    assert_eq!(handle_hook_json(&inv1.to_string(), &cfg, &store), "{}");

    // 4. Before/After 快照 Diff 捕获脚本内部隐式创建的 /tmp 目录
    let pre_cmd = json!({
        "hookEventName": "PreToolUse",
        "conversationId": "conv-track",
        "workspacePaths": [proj.display().to_string()],
        "cwd": proj.display().to_string(),
        "toolCall": {
            "id": "call_r1",
            "name": "run_command",
            "args": { "CommandLine": "python3 run_script.py" }
        }
    });
    let pre_out: Value =
        serde_json::from_str(&handle_hook_json(&pre_cmd.to_string(), &cfg, &store)).unwrap();
    assert_eq!(pre_out["decision"], "allow");

    // 模拟脚本内部静默在 /tmp 创建了目录
    let inferred_dir = tempfile::Builder::new()
        .prefix("devreaper-test-inferred-")
        .tempdir_in(devreaper::platform::system_tmp_path())
        .unwrap();
    fs::write(inferred_dir.path().join("chunk.bin"), vec![42u8; 4096]).unwrap();

    let post_cmd = json!({
        "hookEventName": "PostToolUse",
        "conversationId": "conv-track",
        "workspacePaths": [proj.display().to_string()],
        "cwd": proj.display().to_string(),
        "toolCall": {
            "id": "call_r1",
            "name": "run_command",
            "args": { "CommandLine": "python3 run_script.py" }
        }
    });
    assert_eq!(handle_hook_json(&post_cmd.to_string(), &cfg, &store), "{}");

    let ledger2 = store.load("conv-track").unwrap();
    let inferred_name = inferred_dir.path().file_name().unwrap().to_str().unwrap();
    let inferred_entry = ledger2
        .temps
        .iter()
        .find(|t| t.name == inferred_name)
        .expect("inferred /tmp dir should be captured by before/after snapshot diff");
    assert_eq!(inferred_entry.confidence, AttributionConfidence::Inferred);

    // 5. PostInvocation 刷新本次新增的隐式临时项提示
    let post_inv = json!({
        "hookEventName": "PostInvocation",
        "conversationId": "conv-track",
        "workspacePaths": [proj.display().to_string()],
        "invocationNum": 2
    });
    let out2: Value = serde_json::from_str(&handle_hook_json(&post_inv.to_string(), &cfg, &store)).unwrap();
    assert!(
        out2["injectSteps"][0]["systemMessage"]["metadata"]["user_markdown"]
            .as_str()
            .unwrap()
            .contains(inferred_name)
    );
}

#[test]
fn hook_fails_open_on_malformed_input() {
    let tmp = TempDir::new().unwrap();
    let store = SessionStore::new(tmp.path().join("sessions"));
    let cfg = Config::default();
    assert_eq!(handle_hook_json("not-json{{{", &cfg, &store), "{}");
    assert_eq!(handle_hook_json("", &cfg, &store), "{}");
}

#[test]
fn mcp_server_protocol_and_monitor_app_contract() {
    let tmp = TempDir::new().unwrap();
    let session_store = SessionStore::new(tmp.path().join("sessions"));
    let quarantine_store = QuarantineStore::new(tmp.path().join("quarantine"));
    let mut server = McpServer::new(session_store, quarantine_store);

    // 1. initialize
    let init_resp: Value = serde_json::from_str(
        &server
            .handle_line(r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26"}}"#)
            .unwrap(),
    )
    .unwrap();
    assert_eq!(init_resp["result"]["serverInfo"]["name"], "devreaper");
    assert!(init_resp["result"]["capabilities"]["tools"].is_object());
    assert!(init_resp["result"]["capabilities"]["resources"].is_object());

    // 2. notification returns None
    assert!(
        server
            .handle_line(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#)
            .is_none()
    );

    // 3. resources/list & resources/read
    let res_list: Value = serde_json::from_str(
        &server
            .handle_line(r#"{"jsonrpc":"2.0","id":2,"method":"resources/list"}"#)
            .unwrap(),
    )
    .unwrap();
    assert_eq!(res_list["result"]["resources"][0]["uri"], MONITOR_URI);
    assert_eq!(res_list["result"]["resources"][0]["mimeType"], MCP_APP_MIME);
    assert!(
        res_list["result"]["resources"][0]["_meta"]["ui"]["permissions"]["clipboardWrite"]
            .is_object()
    );

    let res_read: Value = serde_json::from_str(
        &server
            .handle_line(&format!(
                r#"{{"jsonrpc":"2.0","id":3,"method":"resources/read","params":{{"uri":"{MONITOR_URI}"}}}}"#
            ))
            .unwrap(),
    )
    .unwrap();
    let html = res_read["result"]["contents"][0]["text"].as_str().unwrap();
    assert!(
        res_read["result"]["contents"][0]["_meta"]["ui"]["permissions"]["clipboardWrite"]
            .is_object()
    );
    assert!(html.contains("<!doctype html>"));
    assert!(html.contains("DevReaper Monitor"));
    assert!(html.len() < 10 * 1024 * 1024);

    // 4. tools/list verifies aux_pane + global entrypoints and app-only visibility
    let tools_resp: Value = serde_json::from_str(
        &server
            .handle_line(r#"{"jsonrpc":"2.0","id":4,"method":"tools/list"}"#)
            .unwrap(),
    )
    .unwrap();
    let tools = tools_resp["result"]["tools"].as_array().unwrap();
    let open_tool = tools.iter().find(|t| t["name"] == "open_monitor").unwrap();
    assert_eq!(open_tool["_meta"]["ui"]["resourceUri"], MONITOR_URI);
    let entrypoints = open_tool["_meta"]["com.google.antigravity/ui"]["entrypoints"]
        .as_array()
        .unwrap();
    assert!(entrypoints.iter().any(|e| e["type"] == "aux_pane"));
    assert!(entrypoints.iter().any(|e| e["type"] == "global"));

    let poll_tool = tools.iter().find(|t| t["name"] == "get_live_state").unwrap();
    assert_eq!(poll_tool["_meta"]["ui"]["visibility"], json!(["app"]));

    // 5. tools/call open_monitor with empty args {}
    let open_resp: Value = serde_json::from_str(
        &server
            .handle_line(r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"open_monitor","arguments":{}}}"#)
            .unwrap(),
    )
    .unwrap();
    assert!(open_resp["result"]["structuredContent"]["lowest_free_bytes"].is_u64());
    assert!(open_resp["result"]["content"][0]["text"].is_string());

    // 6. quarantine_temp safety lock rejects paths outside temp roots
    let bad_q: Value = serde_json::from_str(
        &server
            .handle_line(r#"{"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"quarantine_temp","arguments":{"path":"/etc/hosts","apply":true}}}"#)
            .unwrap(),
    )
    .unwrap();
    assert_eq!(bad_q["result"]["isError"], true);

    // 7. quarantine_temp dry-run accepts real /tmp test dir without deleting it
    let tmp_target = tempfile::Builder::new()
        .prefix("devreaper-test-mcp-")
        .tempdir_in(devreaper::platform::system_tmp_path())
        .unwrap();
    fs::write(tmp_target.path().join("x.txt"), "hello").unwrap();
    let dry_q_req = json!({
        "jsonrpc": "2.0",
        "id": 7,
        "method": "tools/call",
        "params": {
            "name": "quarantine_temp",
            "arguments": {
                "path": tmp_target.path().display().to_string(),
                "apply": false,
                "locale": "en-US"
            }
        }
    });
    let dry_q: Value = serde_json::from_str(&server.handle_line(&dry_q_req.to_string()).unwrap()).unwrap();
    assert_eq!(dry_q["result"]["structuredContent"]["ok"], true);
    assert_eq!(dry_q["result"]["structuredContent"]["dry_run"], true);
    assert!(
        dry_q["result"]["structuredContent"]["message"]
            .as_str()
            .unwrap()
            .contains("Dry-run")
    );
    assert!(tmp_target.path().exists());

    // 8. LiveState exposes language/disk/guard/archive fields & all app-only tools are registered
    assert!(open_resp["result"]["structuredContent"]["config_language"].is_string());
    assert!(open_resp["result"]["structuredContent"]["detected_language"].is_string());
    assert!(open_resp["result"]["structuredContent"]["disks"].is_array());
    assert!(open_resp["result"]["structuredContent"]["guard"]["manager"].is_string());
    assert!(open_resp["result"]["structuredContent"]["archives"].is_array());
    assert!(open_resp["result"]["structuredContent"]["allowlist"].is_array());
    assert!(open_resp["result"]["structuredContent"]["allowlist_user_count"].is_u64());
    assert!(
        open_resp["result"]["structuredContent"]["settings"]["quarantine_retention_hours"].is_u64()
    );
    assert!(open_resp["result"]["structuredContent"]["settings"]["theme"].is_string());
    assert!(open_resp["result"]["structuredContent"]["settings"]["config_path"].is_string());
    for tool_name in [
        "purge_temp",
        "purge_quarantine",
        "set_language",
        "update_config",
        "pick_project_root",
        "manage_project_root",
        "install_agent_skill",
        "get_host_scan",
        "quarantine_env",
        "purge_env",
        "clean_cache",
        "open_local_port",
        "reveal_path",
        "toggle_guard",
    ] {
        let t = tools.iter().find(|t| t["name"] == tool_name).unwrap();
        assert_eq!(t["_meta"]["ui"]["visibility"], json!(["app"]));
    }

    // 9. set_language rejects invalid values in requested locale (en vs zh)
    let bad_lang_en: Value = serde_json::from_str(
        &server
            .handle_line(r#"{"jsonrpc":"2.0","id":8,"method":"tools/call","params":{"name":"set_language","arguments":{"language":"fr","locale":"en-US"}}}"#)
            .unwrap(),
    )
    .unwrap();
    assert_eq!(bad_lang_en["result"]["isError"], true);
    assert!(bad_lang_en["result"]["structuredContent"]["message"].as_str().unwrap().contains("Invalid language"));

    let bad_lang_zh: Value = serde_json::from_str(
        &server
            .handle_line(r#"{"jsonrpc":"2.0","id":9,"method":"tools/call","params":{"name":"set_language","arguments":{"language":"fr","locale":"zh-CN"}}}"#)
            .unwrap(),
    )
    .unwrap();
    assert_eq!(bad_lang_zh["result"]["isError"], true);
    assert!(bad_lang_zh["result"]["structuredContent"]["message"].as_str().unwrap().contains("仅支持"));

    // 10. update_config enforces bounds and rejects invalid values without mutating config.toml
    let bad_cfg: Value = serde_json::from_str(
        &server
            .handle_line(r#"{"jsonrpc":"2.0","id":10,"method":"tools/call","params":{"name":"update_config","arguments":{"key":"quarantine.retention_hours","value":9999,"locale":"zh-CN"}}}"#)
            .unwrap(),
    )
    .unwrap();
    assert_eq!(bad_cfg["result"]["isError"], true);
    assert!(bad_cfg["result"]["structuredContent"]["message"].as_str().unwrap().contains("1..=168"));

    let bad_theme: Value = serde_json::from_str(
        &server
            .handle_line(r#"{"jsonrpc":"2.0","id":11,"method":"tools/call","params":{"name":"update_config","arguments":{"key":"theme","value":"neon","locale":"zh-CN"}}}"#)
            .unwrap(),
    )
    .unwrap();
    assert_eq!(bad_theme["result"]["isError"], true);
    assert!(bad_theme["result"]["structuredContent"]["message"].as_str().unwrap().contains("theme"));
}

#[test]
fn mcp_purge_temp_and_quarantine_enforce_double_confirmation_and_i18n() {
    use chrono::Utc;
    use devreaper::domain::{CleanItem, CleanTargetKind};

    let tmp = TempDir::new().unwrap();
    let session_store = SessionStore::new(tmp.path().join("sessions"));
    let quarantine_store = QuarantineStore::new(tmp.path().join("quarantine"));
    let mut server = McpServer::new(session_store, quarantine_store.clone());

    // 1. purge_temp refuses paths outside /tmp
    let bad_purge: Value = serde_json::from_str(
        &server
            .handle_line(r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"purge_temp","arguments":{"path":"/etc/hosts","apply":true,"confirm_permanent":true,"locale":"en"}}}"#)
            .unwrap(),
    )
    .unwrap();
    assert_eq!(bad_purge["result"]["isError"], true);
    assert!(
        bad_purge["result"]["structuredContent"]["message"]
            .as_str()
            .unwrap()
            .contains("Safety lock")
    );

    // 2. purge_temp stays dry-run if confirm_permanent is missing/false
    let target_dir = tempfile::Builder::new()
        .prefix("devreaper-test-purge-")
        .tempdir_in(devreaper::platform::system_tmp_path())
        .unwrap();
    let target_path = target_dir.keep();
    fs::write(target_path.join("blob.bin"), vec![7u8; 2048]).unwrap();

    let no_confirm_req = json!({
        "jsonrpc": "2.0",
        "id": 2,
        "method": "tools/call",
        "params": {
            "name": "purge_temp",
            "arguments": {
                "path": target_path.display().to_string(),
                "apply": true,
                "confirm_permanent": false,
                "locale": "en-US"
            }
        }
    });
    let no_confirm: Value =
        serde_json::from_str(&server.handle_line(&no_confirm_req.to_string()).unwrap()).unwrap();
    assert_eq!(no_confirm["result"]["structuredContent"]["dry_run"], true);
    assert!(target_path.exists());

    // 3. purge_temp deletes immediately once apply=true & confirm_permanent=true
    let confirm_req = json!({
        "jsonrpc": "2.0",
        "id": 3,
        "method": "tools/call",
        "params": {
            "name": "purge_temp",
            "arguments": {
                "path": target_path.display().to_string(),
                "apply": true,
                "confirm_permanent": true,
                "locale": "en-US"
            }
        }
    });
    let confirmed: Value =
        serde_json::from_str(&server.handle_line(&confirm_req.to_string()).unwrap()).unwrap();
    assert_eq!(confirmed["result"]["structuredContent"]["ok"], true);
    assert_eq!(confirmed["result"]["structuredContent"]["permanent"], true);
    assert!(
        confirmed["result"]["structuredContent"]["message"]
            .as_str()
            .unwrap()
            .contains("Permanently deleted")
    );
    assert!(!target_path.exists());

    // 4. purge_quarantine refuses without confirm_permanent and purges when confirmed
    let q_src = tmp.path().join("q-sample");
    fs::create_dir_all(&q_src).unwrap();
    fs::write(q_src.join("a.txt"), "hello quarantine").unwrap();
    let rec = quarantine_store
        .quarantine_item(
            &CleanItem {
                id: "abcd1234ef56".to_string(),
                kind: CleanTargetKind::Tmp,
                name: "q-sample".to_string(),
                path: q_src,
                size_bytes: 16,
                reason: "test".to_string(),
                needs_dep_backup: false,
            },
            24,
            Utc::now(),
        )
        .unwrap();

    let reject_q_purge = json!({
        "jsonrpc": "2.0",
        "id": 4,
        "method": "tools/call",
        "params": {
            "name": "purge_quarantine",
            "arguments": {
                "id": rec.id,
                "confirm_permanent": false,
                "locale": "zh-CN"
            }
        }
    });
    let rej: Value =
        serde_json::from_str(&server.handle_line(&reject_q_purge.to_string()).unwrap()).unwrap();
    assert_eq!(rej["result"]["isError"], true);
    assert!(rej["result"]["structuredContent"]["message"].as_str().unwrap().contains("二次确认"));
    assert_eq!(quarantine_store.list_items().len(), 1);

    let ok_q_purge = json!({
        "jsonrpc": "2.0",
        "id": 5,
        "method": "tools/call",
        "params": {
            "name": "purge_quarantine",
            "arguments": {
                "id": rec.id,
                "confirm_permanent": true,
                "locale": "zh-CN"
            }
        }
    });
    let purged: Value =
        serde_json::from_str(&server.handle_line(&ok_q_purge.to_string()).unwrap()).unwrap();
    assert_eq!(purged["result"]["structuredContent"]["ok"], true);
    assert_eq!(purged["result"]["structuredContent"]["purged_count"], 1);
    assert!(purged["result"]["structuredContent"]["message"].as_str().unwrap().contains("已永久释放"));
    assert!(quarantine_store.list_items().is_empty());
}

#[test]
fn hook_delta_hint_respects_english_locale_without_chinese_leak() {
    use devreaper::i18n::{Lang, with_lang_override};

    let tmp = TempDir::new().unwrap();
    let store = SessionStore::new(tmp.path().join("sessions"));
    let mut cfg = Config::default();
    cfg.session.temp_delta_hint_mb = 1;

    let proj = tmp.path().join("en-proj");
    fs::create_dir_all(&proj).unwrap();

    let run_dir = tempfile::Builder::new()
        .prefix("devreaper-test-en-delta-")
        .tempdir_in(devreaper::platform::system_tmp_path())
        .unwrap();
    let f1 = run_dir.path().join("a.bin");
    fs::write(&f1, vec![1u8; 100 * 1024]).unwrap();

    with_lang_override(Lang::En, || {
        let post1 = json!({
            "hookEventName": "PostToolUse",
            "conversationId": "conv-en-delta",
            "workspacePaths": [proj.display().to_string()],
            "cwd": proj.display().to_string(),
            "toolCall": {
                "id": "w1",
                "name": "write_file",
                "args": { "Path": f1.display().to_string() }
            }
        });
        assert_eq!(handle_hook_json(&post1.to_string(), &cfg, &store), "{}");

        let inv = json!({
            "hookEventName": "PreInvocation",
            "conversationId": "conv-en-delta",
            "workspacePaths": [proj.display().to_string()],
            "invocationNum": 1
        });
        let _ = handle_hook_json(&inv.to_string(), &cfg, &store);

        let f2 = run_dir.path().join("b.bin");
        fs::write(&f2, vec![2u8; 1500 * 1024]).unwrap();
        let post2 = json!({
            "hookEventName": "PostToolUse",
            "conversationId": "conv-en-delta",
            "workspacePaths": [proj.display().to_string()],
            "cwd": proj.display().to_string(),
            "toolCall": {
                "id": "w2",
                "name": "write_file",
                "args": { "Path": f2.display().to_string() }
            }
        });
        assert_eq!(handle_hook_json(&post2.to_string(), &cfg, &store), "{}");

        let out2: Value =
            serde_json::from_str(&handle_hook_json(&inv.to_string(), &cfg, &store)).unwrap();
        let md = out2["injectSteps"][0]["systemMessage"]["metadata"]["user_markdown"]
            .as_str()
            .unwrap();
        assert!(md.contains("total"), "expected English delta hint, got: {md}");
        assert!(!md.contains("合计"), "unexpected Chinese leak in English hint: {md}");
    });
}

#[test]
fn web_server_enforces_token_origin_and_serves_unified_tool_api() {
    use devreaper::web::start_web_server;
    use std::io::{Read, Write};
    use std::net::TcpStream;

    fn raw_http(addr: std::net::SocketAddr, req: &str) -> String {
        let mut s = TcpStream::connect(addr).unwrap();
        s.write_all(req.as_bytes()).unwrap();
        s.flush().unwrap();
        let mut out = String::new();
        s.read_to_string(&mut out).unwrap();
        out
    }

    let tmp = TempDir::new().unwrap();
    let mcp = McpServer::new(
        SessionStore::new(tmp.path().join("sessions")),
        QuarantineStore::new(tmp.path().join("quarantine")),
    );
    let mut web = start_web_server(0, mcp).unwrap();
    let addr = web.addr;
    let tok = web.token.clone();

    // 1. Health endpoint works without auth
    let health = raw_http(addr, "GET /api/health HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n");
    assert!(health.starts_with("HTTP/1.1 200 OK"));
    assert!(health.contains("\"ok\":true"));

    // 2. Root without token is rejected (403)
    let unauth = raw_http(addr, "GET / HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n");
    assert!(unauth.starts_with("HTTP/1.1 403 Forbidden"));

    // 3. Root with valid query token returns HTML + bootstrap + HttpOnly cookie
    let authed_html = raw_http(
        addr,
        &format!("GET /?token={tok} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n"),
    );
    assert!(authed_html.starts_with("HTTP/1.1 200 OK"));
    assert!(authed_html.contains("Set-Cookie: devreaper_token="));
    assert!(authed_html.contains("window.__DEVREAPER_WEB__="));

    // 4. Reloading root with cookie works without ?token=
    let cookie_html = raw_http(
        addr,
        &format!("GET / HTTP/1.1\r\nHost: 127.0.0.1\r\nCookie: devreaper_token={tok}\r\n\r\n"),
    );
    assert!(cookie_html.starts_with("HTTP/1.1 200 OK"));

    // 5. POST /api/tool without token header is rejected
    let body = r#"{"name":"get_live_state","arguments":{"locale":"en"}}"#;
    let no_tok = raw_http(
        addr,
        &format!(
            "POST /api/tool HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        ),
    );
    assert!(no_tok.starts_with("HTTP/1.1 403 Forbidden"));

    // 6. POST /api/tool from foreign Origin is rejected even with valid token
    let bad_origin = raw_http(
        addr,
        &format!(
            "POST /api/tool HTTP/1.1\r\nHost: 127.0.0.1\r\nOrigin: https://evil.example\r\nX-DevReaper-Token: {tok}\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        ),
    );
    assert!(bad_origin.starts_with("HTTP/1.1 403 Forbidden"));

    // 7. POST /api/tool with valid token and localhost Origin succeeds
    let ok_api = raw_http(
        addr,
        &format!(
            "POST /api/tool HTTP/1.1\r\nHost: 127.0.0.1\r\nOrigin: http://127.0.0.1:{}\r\nX-DevReaper-Token: {tok}\r\nContent-Length: {}\r\n\r\n{body}",
            addr.port(),
            body.len()
        ),
    );
    assert!(ok_api.starts_with("HTTP/1.1 200 OK"));
    let (_, json_part) = ok_api.split_once("\r\n\r\n").unwrap();
    let parsed: Value = serde_json::from_str(json_part).unwrap();
    assert!(parsed["structuredContent"]["lowest_free_bytes"].is_u64());
    assert!(parsed["structuredContent"]["guard"]["manager"].is_string());

    // The independent summary reader must use the configured stores and
    // enforce the same authentication as the full live-state request.
    let summary = r#"{"name":"get_live_state","arguments":{"include_sessions":false}}"#;
    let request = |token: &str| {
        raw_http(
            addr,
            &format!(
                "POST /api/tool HTTP/1.1\r\nHost: 127.0.0.1\r\nX-DevReaper-Token: {token}\r\nContent-Length: {}\r\n\r\n{summary}",
                summary.len()
            ),
        )
    };
    assert!(request("invalid").starts_with("HTTP/1.1 403 Forbidden"));
    let response = request(&tok);
    assert!(response.starts_with("HTTP/1.1 200 OK"));
    let (_, body) = response.split_once("\r\n\r\n").unwrap();
    let result: Value = serde_json::from_str(body).unwrap();
    assert_eq!(result["structuredContent"]["session_count"], 0);
    assert_eq!(result["structuredContent"]["sessions"], json!([]));
    assert!(result["structuredContent"]["lowest_free_bytes"].is_u64());

    web.stop();
}

#[test]
fn mcp_env_cleanup_enforces_recognition_and_double_confirm() {
    let tmp = TempDir::new().unwrap();
    let mut server = McpServer::new(
        SessionStore::new(tmp.path().join("sessions")),
        QuarantineStore::new(tmp.path().join("quarantine")),
    );

    // 1. Arbitrary user folder (not a venv/build dir) MUST be rejected
    let normal_dir = tmp.path().join("my-source-code");
    fs::create_dir_all(&normal_dir).unwrap();
    fs::write(normal_dir.join("main.py"), "print('keep me')").unwrap();

    let reject_normal = server.call_tool(
        "purge_env",
        &json!({
            "path": normal_dir.display().to_string(),
            "apply": true,
            "confirm_permanent": true,
            "locale": "en"
        }),
    );
    assert_eq!(reject_normal["isError"], true);
    assert!(normal_dir.exists());

    // 2. Recognized .venv stays dry-run without confirm_permanent
    let fake_venv = tmp.path().join("proj-a/.venv");
    make_fake_venv(&fake_venv);
    let dry = server.call_tool(
        "purge_env",
        &json!({
            "path": fake_venv.display().to_string(),
            "apply": true,
            "confirm_permanent": false,
            "locale": "en"
        }),
    );
    assert_eq!(dry["structuredContent"]["dry_run"], true);
    assert!(fake_venv.exists());

    // 3. Recognized .venv deletes once apply=true & confirm_permanent=true
    let done = server.call_tool(
        "purge_env",
        &json!({
            "path": fake_venv.display().to_string(),
            "apply": true,
            "confirm_permanent": true,
            "locale": "en"
        }),
    );
    assert_eq!(done["structuredContent"]["ok"], true);
    assert_eq!(done["structuredContent"]["permanent"], true);
    assert!(!fake_venv.exists());
}

#[test]
fn temp_growth_delta_and_session_warn_threshold_trigger_expected_messages() {
    let tmp = TempDir::new().unwrap();
    let store = SessionStore::new(tmp.path().join("sessions"));
    let mut cfg = Config::default();
    cfg.session.temp_delta_hint_mb = 1; // 1 MiB delta step
    cfg.session.session_tmp_warn_gb = 0.002; // ~2 MiB model-visible warning threshold

    let proj = tmp.path().join("ml-exp");
    fs::create_dir_all(&proj).unwrap();

    let run_dir = tempfile::Builder::new()
        .prefix("devreaper-test-grow-")
        .tempdir_in(devreaper::platform::system_tmp_path())
        .unwrap();
    let file_a = run_dir.path().join("part1.bin");
    fs::write(&file_a, vec![1u8; 256 * 1024]).unwrap(); // 256 KiB

    // 首次写入 256 KiB -> 仅 user_markdown，不发 systemMessage
    let post1 = json!({
        "hookEventName": "PostToolUse",
        "conversationId": "conv-grow",
        "workspacePaths": [proj.display().to_string()],
        "cwd": proj.display().to_string(),
        "toolCall": {
            "id": "w1",
            "name": "write_file",
            "args": { "Path": file_a.display().to_string() }
        }
    });
    assert_eq!(handle_hook_json(&post1.to_string(), &cfg, &store), "{}");

    let inv = json!({
        "hookEventName": "PreInvocation",
        "conversationId": "conv-grow",
        "workspacePaths": [proj.display().to_string()],
        "invocationNum": 1
    });
    let out1: Value = serde_json::from_str(&handle_hook_json(&inv.to_string(), &cfg, &store)).unwrap();
    assert_eq!(out1["injectSteps"][0]["systemMessage"]["systemMessage"], "");
    assert!(out1["injectSteps"][0]["systemMessage"]["metadata"]["user_markdown"].is_string());

    // 追加写入 2.5 MiB -> 同时触发 +delta 用户提示与超阈值模型提醒
    let file_b = run_dir.path().join("part2.bin");
    fs::write(&file_b, vec![2u8; 2600 * 1024]).unwrap();
    let post2 = json!({
        "hookEventName": "PostToolUse",
        "conversationId": "conv-grow",
        "workspacePaths": [proj.display().to_string()],
        "cwd": proj.display().to_string(),
        "toolCall": {
            "id": "w2",
            "name": "write_file",
            "args": { "Path": file_b.display().to_string() }
        }
    });
    assert_eq!(handle_hook_json(&post2.to_string(), &cfg, &store), "{}");

    let out2: Value = serde_json::from_str(&handle_hook_json(&inv.to_string(), &cfg, &store)).unwrap();
    let sm2 = &out2["injectSteps"][0]["systemMessage"];
    assert!(sm2["metadata"]["user_markdown"].as_str().unwrap().contains("+"));
    assert!(
        sm2["systemMessage"]
            .as_str()
            .unwrap()
            .contains("devreaper archive create")
    );

    // 再次无变化调用 -> 严格静默
    assert_eq!(handle_hook_json(&inv.to_string(), &cfg, &store), "{}");
}

#[test]
fn mcp_agent_integrations_and_skill_validation() {
    let tmp = TempDir::new().unwrap();
    let session_store = SessionStore::new(tmp.path().join("sessions"));
    let quarantine_store = QuarantineStore::new(tmp.path().join("quarantine"));
    let mut server = McpServer::new(session_store, quarantine_store);

    let live_resp: Value = serde_json::from_str(
        &server
            .handle_line(r#"{"jsonrpc":"2.0","id":10,"method":"tools/call","params":{"name":"get_live_state","arguments":{}}}"#)
            .unwrap(),
    )
    .unwrap();
    let integrations = &live_resp["result"]["structuredContent"]["agent_integrations"];
    assert!(integrations["binary_path"].as_str().is_some_and(|s| !s.is_empty()));
    let items = integrations["items"].as_array().unwrap();
    assert!(items.len() >= 7);
    assert!(items.iter().any(|i| i["id"] == "antigravity"));
    assert!(items.iter().any(|i| i["id"] == "claude"));
    assert!(items.iter().any(|i| i["id"] == "codex"));
    assert!(items.iter().any(|i| i["id"] == "cursor"));

    // Invalid target must fail safely without writing anything
    let err_resp: Value = serde_json::from_str(
        &server
            .handle_line(r#"{"jsonrpc":"2.0","id":11,"method":"tools/call","params":{"name":"install_agent_skill","arguments":{"target":"../escape"}}}"#)
            .unwrap(),
    )
    .unwrap();
    assert_eq!(err_resp["result"]["structuredContent"]["ok"], false);
}

#[test]
fn mcp_multidisk_dev_id_and_project_root_validation() {
    let tmp = TempDir::new().unwrap();
    let session_store = SessionStore::new(tmp.path().join("sessions"));
    let quarantine_store = QuarantineStore::new(tmp.path().join("quarantine"));
    let mut server = McpServer::new(session_store, quarantine_store);

    let live_resp: Value = serde_json::from_str(
        &server
            .handle_line(r#"{"jsonrpc":"2.0","id":20,"method":"tools/call","params":{"name":"get_live_state","arguments":{}}}"#)
            .unwrap(),
    )
    .unwrap();
    let sc = &live_resp["result"]["structuredContent"];
    let disks = sc["disks"].as_array().unwrap();
    assert!(!disks.is_empty());
    assert!(disks[0]["dev_id"].is_u64());
    assert!(sc["settings"]["scan_project_roots"].is_array());

    // System roots & bad actions must be rejected without touching config.toml
    for bad_req in [
        r#"{"jsonrpc":"2.0","id":21,"method":"tools/call","params":{"name":"manage_project_root","arguments":{"action":"add","path":"/","locale":"zh-CN"}}}"#,
        r#"{"jsonrpc":"2.0","id":22,"method":"tools/call","params":{"name":"manage_project_root","arguments":{"action":"add","path":"/Volumes","locale":"en-US"}}}"#,
        r#"{"jsonrpc":"2.0","id":23,"method":"tools/call","params":{"name":"manage_project_root","arguments":{"action":"drop","path":"/tmp","locale":"en-US"}}}"#,
        r#"{"jsonrpc":"2.0","id":24,"method":"tools/call","params":{"name":"pick_project_root","arguments":{"kind":"unknown","locale":"zh"}}}"#,
    ] {
        let resp: Value = serde_json::from_str(&server.handle_line(bad_req).unwrap()).unwrap();
        assert_eq!(resp["result"]["isError"], true);
        assert_eq!(resp["result"]["structuredContent"]["ok"], false);
    }
}

#[test]
fn mcp_exposes_model_tools_prompts_and_archive_search() {
    let tmp = TempDir::new().unwrap();
    let session_store = SessionStore::new(tmp.path().join("sessions"));
    let quarantine_store = QuarantineStore::new(tmp.path().join("quarantine"));
    let archive_store = ArchiveStore::new(tmp.path().join("archives"));
    let mut server =
        McpServer::new(session_store, quarantine_store).with_archive_store(archive_store);

    // 1. initialize advertises prompts capability
    let init_resp: Value = serde_json::from_str(
        &server
            .handle_line(r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#)
            .unwrap(),
    )
    .unwrap();
    assert!(init_resp["result"]["capabilities"]["prompts"].is_object());

    // 2. tools/list exposes all 13 model-visible tools (no visibility=["app"])
    let tools_resp: Value = serde_json::from_str(
        &server
            .handle_line(r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#)
            .unwrap(),
    )
    .unwrap();
    let tools = tools_resp["result"]["tools"].as_array().unwrap();
    for model_tool in [
        "open_monitor",
        "check_budget",
        "scan_host",
        "env_advise",
        "list_ports",
        "list_worktrees",
        "inspect_storage",
        "preview_clean",
        "quarantine_apply",
        "quarantine_vault",
        "archive_search",
        "archive_create",
        "clean_cache_safe",
    ] {
        let t = tools
            .iter()
            .find(|x| x["name"] == model_tool)
            .unwrap_or_else(|| panic!("missing model tool {model_tool}"));
        assert!(
            t["_meta"]["ui"]["visibility"].is_null(),
            "model tool {model_tool} must NOT be hidden as app-only"
        );
    }

    // 3. prompts/list & prompts/get
    let prompts_resp: Value = serde_json::from_str(
        &server
            .handle_line(r#"{"jsonrpc":"2.0","id":3,"method":"prompts/list"}"#)
            .unwrap(),
    )
    .unwrap();
    let prompts = prompts_resp["result"]["prompts"].as_array().unwrap();
    assert!(prompts.len() >= 3);
    let get_prompt: Value = serde_json::from_str(
        &server
            .handle_line(r#"{"jsonrpc":"2.0","id":4,"method":"prompts/get","params":{"name":"preflight_env_check","arguments":{"workspace":"/tmp"}}}"#)
            .unwrap(),
    )
    .unwrap();
    assert!(
        get_prompt["result"]["messages"][0]["content"]["text"]
            .as_str()
            .unwrap()
            .contains("env_advise")
    );

    // 4. check_budget(fast=true) & quarantine_vault(list)
    let budget: Value = serde_json::from_str(
        &server
            .handle_line(r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"check_budget","arguments":{"fast":true}}}"#)
            .unwrap(),
    )
    .unwrap();
    assert!(budget["result"]["structuredContent"]["disks"].is_array());
    assert!(
        budget["result"]["structuredContent"]["storage"]["total_bytes"]
            .as_u64()
            .unwrap_or(0)
            > 0
    );
    assert!(matches!(
        budget["result"]["structuredContent"]["status"].as_str(),
        Some("ok") | Some("warn")
    ));

    let vault: Value = serde_json::from_str(
        &server
            .handle_line(r#"{"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"quarantine_vault","arguments":{"action":"list"}}}"#)
            .unwrap(),
    )
    .unwrap();
    assert_eq!(vault["result"]["structuredContent"]["count"], 0);

    // 5. quarantine_apply must reject unknown/missing token
    let bad_apply: Value = serde_json::from_str(
        &server
            .handle_line(r#"{"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"quarantine_apply","arguments":{"confirm_token":"bogus"}}}"#)
            .unwrap(),
    )
    .unwrap();
    assert_eq!(bad_apply["result"]["isError"], true);

    // 6. archive_create -> archive_search (keyword + full read by id)
    let src_dir = tmp.path().join("exp-run-01");
    fs::create_dir_all(&src_dir).unwrap();
    fs::write(src_dir.join("metrics.json"), r#"{"sharpe": 2.41}"#).unwrap();
    let create_req = json!({
        "jsonrpc": "2.0",
        "id": 8,
        "method": "tools/call",
        "params": {
            "name": "archive_create",
            "arguments": {
                "name": "momentum-alpha",
                "from": [src_dir.display().to_string()],
                "summary_markdown": "## 1. Conclusion\nSharpe ratio reached 2.41 after removing lookahead bias.",
                "note": "alpha factor v3",
                "preview_reap": false
            }
        }
    });
    let created: Value =
        serde_json::from_str(&server.handle_line(&create_req.to_string()).unwrap()).unwrap();
    assert_eq!(created["result"]["structuredContent"]["ok"], true);
    let archive_id = created["result"]["structuredContent"]["id"]
        .as_str()
        .unwrap()
        .to_string();

    let search_req = json!({
        "jsonrpc": "2.0",
        "id": 9,
        "method": "tools/call",
        "params": {
            "name": "archive_search",
            "arguments": { "query": "lookahead sharpe" }
        }
    });
    let searched: Value =
        serde_json::from_str(&server.handle_line(&search_req.to_string()).unwrap()).unwrap();
    assert_eq!(searched["result"]["structuredContent"]["count"], 1);
    assert_eq!(
        searched["result"]["structuredContent"]["items"][0]["id"],
        archive_id
    );
    assert!(
        searched["result"]["structuredContent"]["items"][0]["snippet"]
            .as_str()
            .unwrap()
            .contains("2.41")
    );

    let read_req = json!({
        "jsonrpc": "2.0",
        "id": 10,
        "method": "tools/call",
        "params": {
            "name": "archive_search",
            "arguments": { "id": archive_id }
        }
    });
    let full_read: Value =
        serde_json::from_str(&server.handle_line(&read_req.to_string()).unwrap()).unwrap();
    assert!(
        full_read["result"]["structuredContent"]["archive_md"]
            .as_str()
            .unwrap()
            .contains("momentum-alpha")
    );
}

#[test]
fn claude_and_cursor_hook_protocols_work_end_to_end() {
    let tmp = TempDir::new().unwrap();
    let store = SessionStore::new(tmp.path().join("sessions"));
    let cfg = Config::default();

    let proj = tmp.path().join("ml-project");
    let venv = proj.join(".venv");
    fs::create_dir_all(venv.join("bin")).unwrap();
    fs::write(
        venv.join("pyvenv.cfg"),
        "home = /usr/bin\nversion = 3.12.4\n",
    )
    .unwrap();

    // 1. Claude Code SessionStart -> hookSpecificOutput.additionalContext
    let claude_start = json!({
        "hook_event_name": "SessionStart",
        "session_id": "claude-sess-1",
        "cwd": proj.display().to_string()
    });
    let out_start: Value =
        serde_json::from_str(&handle_hook_json(&claude_start.to_string(), &cfg, &store)).unwrap();
    assert_eq!(
        store.load("claude-sess-1").unwrap().agent,
        Some(SessionAgent::Claude)
    );
    assert_eq!(
        out_start["hookSpecificOutput"]["hookEventName"],
        "SessionStart"
    );
    assert!(
        out_start["hookSpecificOutput"]["additionalContext"]
            .as_str()
            .unwrap()
            .contains(".venv")
    );

    // 2. Claude Code PreToolUse duplicate venv -> permissionDecision: "ask"
    let claude_pre = json!({
        "hook_event_name": "PreToolUse",
        "session_id": "claude-sess-1",
        "cwd": proj.display().to_string(),
        "tool_name": "Bash",
        "tool_use_id": "tu-1",
        "tool_input": { "command": "python3 -m venv .venv2" }
    });
    let out_pre: Value =
        serde_json::from_str(&handle_hook_json(&claude_pre.to_string(), &cfg, &store)).unwrap();
    assert_eq!(out_pre["hookSpecificOutput"]["permissionDecision"], "ask");
    assert!(
        out_pre["hookSpecificOutput"]["permissionDecisionReason"]
            .as_str()
            .unwrap()
            .contains(".venv")
    );

    // 3. Cursor beforeShellExecution duplicate venv -> permission: "ask"
    let cursor_pre = json!({
        "hook_event_name": "beforeShellExecution",
        "conversation_id": "cursor-sess-1",
        "workspace_roots": [proj.display().to_string()],
        "command": "uv venv .venv-alt"
    });
    let out_cursor: Value = serde_json::from_str(&handle_hook_json_with_format(
        &cursor_pre.to_string(),
        HookFormat::Auto,
        &cfg,
        &store,
    ))
    .unwrap();
    assert_eq!(out_cursor["permission"], "ask");
    assert!(out_cursor["user_message"].as_str().unwrap().contains(".venv"));

    // 4. Cursor benign shell command -> permission: "allow"
    let cursor_ok = json!({
        "hook_event_name": "beforeShellExecution",
        "conversation_id": "cursor-sess-1",
        "workspace_roots": [proj.display().to_string()],
        "command": "pytest -q"
    });
    let out_cursor_ok: Value =
        serde_json::from_str(&handle_hook_json(&cursor_ok.to_string(), &cfg, &store)).unwrap();
    assert_eq!(out_cursor_ok["permission"], "allow");
    assert_eq!(
        store.load("cursor-sess-1").unwrap().agent,
        Some(SessionAgent::Cursor)
    );
}

#[test]
fn session_sources_are_backward_compatible_and_all_projects_are_visible() {
    let dir = TempDir::new().unwrap();
    let home = dir.path();
    let store = SessionStore::new(home.join("sessions"));
    let id = "01234567-89ab-cdef-0123-456789abcdef";
    let original = SessionLedger::new(id, vec![], None, chrono::Utc::now());
    let data = serde_json::to_value(&original).unwrap();
    assert!(data.get("agent").is_none());
    let mut old: SessionLedger = serde_json::from_value(data).unwrap();
    assert_eq!(old.resolved_agent(home), None);
    fs::create_dir_all(home.join(".gemini/antigravity/brain").join(id)).unwrap();
    assert_eq!(old.resolved_agent(home), Some(SessionAgent::Antigravity));
    old.agent = Some(SessionAgent::Cursor);
    assert_eq!(old.resolved_agent(home), Some(SessionAgent::Cursor));

    for n in 0..23 {
        let mut s = SessionLedger::new(
            format!("chat-{n}"),
            vec![],
            Some(home.join(format!("project-{n}"))),
            chrono::Utc::now(),
        );
        s.agent = Some(SessionAgent::Claude);
        store.save(&s).unwrap();
    }
    let mut server = McpServer::new(store, QuarantineStore::new(home.join("vault")));
    let lite = server.call_tool("get_live_state", &json!({"include_sessions": false}));
    assert_eq!(lite["structuredContent"]["recorded_agents"], json!(["claude"]));
    assert_eq!(lite["structuredContent"]["session_count"], 23);
    assert_eq!(lite["structuredContent"]["sessions"], json!([]));
    let full = server.call_tool("get_live_state", &json!({}));
    let sessions = full["structuredContent"]["sessions"].as_array().unwrap();
    assert_eq!(sessions.len(), 23);
    for session in sessions {
        assert_eq!(session["agent"], "claude");
        assert_eq!(session["agent_inferred"], false);
        assert_eq!(session["workspace_paths"].as_array().unwrap().len(), 1);
    }
}

#[test]
fn env_advise_detects_workspace_envs_and_git_worktree_duplicates() {
    let tmp = TempDir::new().unwrap();
    let cfg = Config::default();

    // Simulate main repo with .git/worktrees/wt-b and Rust target + Python .venv
    let main_repo = tmp.path().join("repo-main");
    let wt_b = tmp.path().join("repo-wt-b");
    let wt_git_meta = main_repo.join(".git/worktrees/wt-b");
    fs::create_dir_all(&wt_git_meta).unwrap();
    fs::create_dir_all(&wt_b).unwrap();

    fs::write(
        wt_b.join(".git"),
        format!("gitdir: {}\n", wt_git_meta.display()),
    )
    .unwrap();
    fs::write(
        wt_git_meta.join("gitdir"),
        format!("{}\n", wt_b.join(".git").display()),
    )
    .unwrap();

    // Both main_repo and wt_b are Rust + Python projects
    fs::write(main_repo.join("Cargo.toml"), "[package]\nname=\"demo\"\n").unwrap();
    fs::create_dir_all(main_repo.join("target/debug")).unwrap();
    fs::write(main_repo.join("target/debug/bin"), vec![1u8; 4096]).unwrap();

    fs::write(wt_b.join("Cargo.toml"), "[package]\nname=\"demo\"\n").unwrap();
    fs::write(wt_b.join("pyproject.toml"), "[project]\nname=\"demo\"\n").unwrap();
    fs::create_dir_all(wt_b.join(".venv/bin")).unwrap();
    fs::write(
        wt_b.join(".venv/pyvenv.cfg"),
        "home = /usr/bin\nversion = 3.11.8\n",
    )
    .unwrap();

    let report = advise_workspace_envs(&wt_b, &cfg);
    assert!(report.is_git_worktree);
    assert_eq!(report.sibling_worktree_count, 1);
    assert!(
        report
            .workspace_envs
            .iter()
            .any(|e| e.kind == "venv" && e.python_version.as_deref() == Some("3.11.8"))
    );
    assert!(report.sibling_envs.iter().any(|e| e.kind == "rust"));
    assert!(
        report
            .recommendations
            .iter()
            .any(|r| r.contains("CARGO_TARGET_DIR"))
    );
}

#[test]
fn agent_setup_safely_merges_preserves_user_configs_and_uninstalls() {
    let tmp = TempDir::new().unwrap();
    let home = tmp.path();

    // Seed pre-existing user configs for Claude Code, Cursor, Codex, and OpenCode
    fs::create_dir_all(home.join(".claude")).unwrap();
    fs::write(
        home.join(".claude.json"),
        r#"{"theme":"dark","mcpServers":{"existing":{"command":"foo"}}}"#,
    )
    .unwrap();
    fs::write(
        home.join(".claude/settings.json"),
        r#"{"permissions":{"allow":["Read"]},"hooks":{"PreToolUse":[{"matcher":"Bash","hooks":[{"type":"command","command":"echo user-hook"}]}]}}"#,
    )
    .unwrap();

    fs::create_dir_all(home.join(".cursor")).unwrap();
    fs::write(
        home.join(".cursor/mcp.json"),
        r#"{"mcpServers":{"other":{"command":"bar"}}}"#,
    )
    .unwrap();

    fs::create_dir_all(home.join(".codex")).unwrap();
    fs::write(
        home.join(".codex/config.toml"),
        "# user comment\nmodel = \"o3\"\n\n[mcp_servers.other]\ncommand = \"other\"\n",
    )
    .unwrap();

    fs::create_dir_all(home.join(".config/opencode")).unwrap();
    fs::write(
        home.join(".config/opencode/opencode.json"),
        r#"{"model":"claude"}"#,
    )
    .unwrap();

    let bin = "/Users/test/.local/bin/devreaper";

    // 1. Dry-run must NOT modify any file
    let dry = run_agent_setup(home, bin, "all", SetupComponents::ALL, true, false).unwrap();
    assert!(!dry.has_errors());
    assert!(dry.changed_count() >= 7);
    assert!(!home.join(".claude/skills/devreaper/SKILL.md").exists());

    // 2. Real install merges safely and backs up modified files
    let applied = run_agent_setup(home, bin, "all", SetupComponents::ALL, false, false).unwrap();
    assert!(!applied.has_errors());
    assert!(home.join(".claude.json.devreaper.bak").is_file());
    assert!(home.join(".codex/config.toml.devreaper.bak").is_file());

    let claude_json: Value =
        serde_json::from_str(&fs::read_to_string(home.join(".claude.json")).unwrap()).unwrap();
    assert_eq!(claude_json["theme"], "dark");
    assert_eq!(claude_json["mcpServers"]["existing"]["command"], "foo");
    assert_eq!(claude_json["mcpServers"]["devreaper"]["command"], bin);

    let claude_settings: Value =
        serde_json::from_str(&fs::read_to_string(home.join(".claude/settings.json")).unwrap())
            .unwrap();
    assert_eq!(claude_settings["permissions"]["allow"][0], "Read");
    let pre_hooks = claude_settings["hooks"]["PreToolUse"].as_array().unwrap();
    assert_eq!(pre_hooks.len(), 2); // kept user-hook + added devreaper

    let codex_toml = fs::read_to_string(home.join(".codex/config.toml")).unwrap();
    assert!(codex_toml.contains("# user comment"));
    assert!(codex_toml.contains("[mcp_servers.other]"));
    assert!(codex_toml.contains("[mcp_servers.devreaper]"));
    assert!(toml::from_str::<toml::Value>(&codex_toml).is_ok());

    let opencode_json: Value = serde_json::from_str(
        &fs::read_to_string(home.join(".config/opencode/opencode.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(opencode_json["model"], "claude");
    assert_eq!(opencode_json["mcp"]["devreaper"]["type"], "local");

    // 3. Re-running is strictly idempotent
    let second = run_agent_setup(home, bin, "all", SetupComponents::ALL, false, false).unwrap();
    assert_eq!(second.changed_count(), 0);

    // 4. Uninstall removes ONLY DevReaper entries and preserves all user configs
    let removed = run_agent_setup(home, bin, "all", SetupComponents::ALL, false, true).unwrap();
    assert!(!removed.has_errors());
    assert!(removed.changed_count() >= 7);

    let claude_after: Value =
        serde_json::from_str(&fs::read_to_string(home.join(".claude.json")).unwrap()).unwrap();
    assert_eq!(claude_after["mcpServers"]["existing"]["command"], "foo");
    assert!(claude_after["mcpServers"]["devreaper"].is_null());

    let claude_hooks_after: Value =
        serde_json::from_str(&fs::read_to_string(home.join(".claude/settings.json")).unwrap())
            .unwrap();
    assert_eq!(
        claude_hooks_after["hooks"]["PreToolUse"]
            .as_array()
            .unwrap()
            .len(),
        1
    );

    let codex_after = fs::read_to_string(home.join(".codex/config.toml")).unwrap();
    assert!(codex_after.contains("[mcp_servers.other]"));
    assert!(!codex_after.contains("[mcp_servers.devreaper]"));
    assert!(toml::from_str::<toml::Value>(&codex_after).is_ok());
}

#[test]
fn antigravity_plugin_skill_is_protected_on_uninstall_and_skill_markdown_rpc_works() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let plugin_skill = home.join(".gemini/config/plugins/devreaper/skills/devreaper/SKILL.md");
    fs::create_dir_all(plugin_skill.parent().unwrap()).unwrap();
    fs::write(&plugin_skill, "# plugin managed skill").unwrap();

    let report = run_agent_setup(
        home,
        "/usr/local/bin/devreaper",
        "antigravity",
        SetupComponents::ALL,
        false,
        true,
    )
    .unwrap();
    assert!(!report.has_errors());
    assert!(plugin_skill.is_file(), "plugin-managed SKILL.md must not be deleted");
    assert!(
        report
            .changes
            .iter()
            .any(|c| c.component == "skill" && c.status == "unchanged")
    );

    let mut server = McpServer::default_server();
    let res = server.call_tool("get_skill_markdown", &json!({}));
    assert_ne!(res.get("isError").and_then(|v| v.as_bool()), Some(true));
    let md = res["structuredContent"]["markdown"].as_str().unwrap_or("");
    assert!(md.contains("devreaper"));
}

#[cfg(unix)]
#[test]
fn grouped_environments_count_shared_files_once_and_keep_individual_sizes() {
    use devreaper::domain::format_bytes;
    use devreaper::i18n::{Lang, with_lang_override};
    use std::os::unix::fs::MetadataExt;

    let tmp = TempDir::new().unwrap();
    let store = SessionStore::new(tmp.path().join("sessions"));
    let repo = tmp.path().join("shared");
    fs::create_dir_all(&repo).unwrap();
    fs::write(repo.join("package.json"), "{}").unwrap();
    let shared = repo.join("dep.bin");
    fs::write(&shared, vec![1; 1024 * 1024]).unwrap();
    for package in ["alpha", "beta", "gamma"] {
        let dir = repo.join(package).join("node_modules");
        fs::create_dir_all(&dir).unwrap();
        fs::hard_link(&shared, dir.join("dep.bin")).unwrap();
    }
    let bytes = shared.metadata().unwrap().blocks() * 512;
    assert!(bytes > 0);
    let input = json!({
        "hookEventName": "SessionStart", "conversationId": "shared",
        "workspacePaths": [repo], "cwd": repo
    });
    with_lang_override(Lang::En, || {
        let out: Value = serde_json::from_str(&handle_hook_json(
            &input.to_string(),
            &Config::default(),
            &store,
        ))
        .unwrap();
        let md = out["injectSteps"][0]["systemMessage"]["metadata"]["user_markdown"]
            .as_str()
            .unwrap();
        assert!(
            md.contains(&format!("(3 · {}): node ×3", format_bytes(bytes))),
            "{md}"
        );
        let mut ledger = store.load("shared").unwrap();
        assert_eq!(ledger.envs.len(), 3);
        assert!(ledger.envs.iter().all(|env| env.size_bytes == bytes));

        // A fourth directory is known only from the ledger. Its links cannot
        // be reconstructed from its cached byte count.
        let cached = tmp.path().join("cached");
        fs::create_dir(&cached).unwrap();
        ledger.upsert_env(
            cached,
            "cached".into(),
            ledger.envs[0].kind,
            Some(bytes),
            EnvSource::PreExisting,
            chrono::Utc::now(),
        );
        store.save(&ledger).unwrap();
        let resumed: Value = serde_json::from_str(&handle_hook_json(
            &input.to_string(),
            &Config::default(),
            &store,
        ))
        .unwrap();
        let md = resumed["injectSteps"][0]["systemMessage"]["metadata"]["user_markdown"]
            .as_str()
            .unwrap();
        assert!(md.contains("(4): node ×4"), "{md}");
    });
}

#[test]
fn session_start_user_markdown_uses_card_layout_and_groups_monorepo_envs() {
    use chrono::Utc;
    use devreaper::i18n::{Lang, with_lang_override};

    let tmp = TempDir::new().unwrap();
    let store = SessionStore::new(tmp.path().join("sessions"));
    let cfg = Config::default();

    // Monorepo with 3 node_modules + 1 vite build output (> 2 envs -> grouped by kind)
    let repo = tmp.path().join("tovkor");
    fs::create_dir_all(repo.join("node_modules/pkg")).unwrap();
    fs::write(repo.join("package.json"), r#"{"name":"tovkor"}"#).unwrap();
    fs::write(repo.join("node_modules/pkg/index.js"), "module.exports = 1;\n").unwrap();

    for sub in ["packages/core", "packages/plugins"] {
        let dir = repo.join(sub);
        fs::create_dir_all(dir.join("node_modules/pkg")).unwrap();
        fs::write(dir.join("package.json"), r#"{"name":"sub"}"#).unwrap();
        fs::write(dir.join("node_modules/pkg/index.js"), "module.exports = 1;\n").unwrap();
    }
    let web = repo.join("packages/web");
    fs::create_dir_all(web.join("dist")).unwrap();
    fs::write(web.join("package.json"), r#"{"name":"web"}"#).unwrap();
    fs::write(web.join("vite.config.ts"), "export default {};\n").unwrap();
    fs::write(web.join("dist/app.js"), "console.log('ok');\n").unwrap();

    // Seed a prior session with 3 live inherited temp dirs for the same workspace
    let temp_dirs: Vec<_> = ["tovkor-qa-req1-", "tovkor-m2-tts-", "tovkor-extra-"]
        .into_iter()
        .map(|prefix| {
            let td = tempfile::Builder::new()
                .prefix(prefix)
                .tempdir_in(devreaper::platform::system_tmp_path())
                .unwrap();
            fs::write(td.path().join("out.bin"), vec![1u8; 4096]).unwrap();
            td
        })
        .collect();

    let now = Utc::now();
    let mut prev = SessionLedger::new("prev-session", vec![repo.clone()], Some(repo.clone()), now);
    for td in &temp_dirs {
        let name = td.path().file_name().unwrap().to_string_lossy().into_owned();
        prev.upsert_temp(
            td.path().to_path_buf(),
            name,
            Some(4096),
            AttributionConfidence::Exact,
            "run_command",
            now,
        );
    }
    store.save(&prev).unwrap();

    let input = json!({
        "hookEventName": "SessionStart",
        "conversationId": "conv-monorepo-zh",
        "workspacePaths": [repo.display().to_string()],
        "cwd": repo.display().to_string()
    });

    with_lang_override(Lang::ZhCn, || {
        let out: Value = serde_json::from_str(&handle_hook_json(&input.to_string(), &cfg, &store)).unwrap();
        let md = out["injectSteps"][0]["systemMessage"]["metadata"]["user_markdown"]
            .as_str()
            .unwrap();
        let lines: Vec<&str> = md.lines().collect();
        assert_eq!(lines.len(), 3, "expected header + env bullet + temp bullet, got:\n{md}");
        assert_eq!(lines[0], "> **DevReaper** · `tovkor`");
        assert!(lines[1].starts_with("> - **已有环境**（4"), "got: {}", lines[1]);
        assert!(lines[1].contains("node ×3"), "got: {}", lines[1]);
        assert!(lines[1].contains("vite ×1"), "got: {}", lines[1]);
        assert!(!lines[1].contains("packages/core/node_modules"), "monorepo paths should be grouped, got: {}", lines[1]);
        assert!(lines[2].starts_with("> - **遗留临时项**（3 项 · "), "got: {}", lines[2]);
        assert!(lines[2].ends_with(" 等"), "got: {}", lines[2]);
    });

    let input_en = json!({
        "hookEventName": "SessionStart",
        "conversationId": "conv-monorepo-en",
        "workspacePaths": [repo.display().to_string()],
        "cwd": repo.display().to_string()
    });

    with_lang_override(Lang::En, || {
        let out: Value = serde_json::from_str(&handle_hook_json(&input_en.to_string(), &cfg, &store)).unwrap();
        let md = out["injectSteps"][0]["systemMessage"]["metadata"]["user_markdown"]
            .as_str()
            .unwrap();
        let lines: Vec<&str> = md.lines().collect();
        assert_eq!(lines.len(), 3, "got:\n{md}");
        assert_eq!(lines[0], "> **DevReaper** · `tovkor`");
        assert!(lines[1].starts_with("> - **Existing envs** (4"), "got: {}", lines[1]);
        assert!(lines[1].contains("node ×3"), "got: {}", lines[1]);
        assert!(lines[1].contains("vite ×1"), "got: {}", lines[1]);
        assert!(lines[2].starts_with("> - **Prior temps** (3 items · "), "got: {}", lines[2]);
        assert!(lines[2].contains("+1 more"), "got: {}", lines[2]);
    });
}

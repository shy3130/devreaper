use devreaper::agent_setup::{SetupComponents, run_agent_setup};
use devreaper::session::ledger::SessionAgent;
use devreaper::session::{AttributionConfidence, EnvSource, SessionStore};
use serde_json::{Value, json};
use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use tempfile::TempDir;

const HOOKS: SetupComponents = SetupComponents {
    skill: false,
    mcp: false,
    hooks: true,
};

#[test]
fn codex_setup_is_repeatable_and_preserves_unrelated_handlers() {
    let tmp = TempDir::new().unwrap();
    let home = tmp.path();
    let bin = "/Program Files/DevReaper/devreaper";
    let path = home.join(".codex/hooks.json");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let existing = json!({"type": "command", "command": "echo devreaper hook --format codex"});
    let original = json!({
        "description":"custom",
        "hooks":{
            "PreToolUse":[{"matcher":"Bash", "hooks":[existing]}],
            "Stop":[{"hooks":[{"type":"command","command":"echo done"}]}]
        }
    });
    let before = original.to_string();
    fs::write(&path, &before).unwrap();
    let setup =
        |preview, remove| run_agent_setup(home, bin, "codex", HOOKS, preview, remove).unwrap();
    assert_eq!(setup(true, false).changed_count(), 1);
    assert_eq!(fs::read_to_string(&path).unwrap(), before);
    assert_eq!(setup(false, false).changed_count(), 1);
    assert_eq!(
        fs::read_to_string(path.with_file_name("hooks.json.devreaper.bak")).unwrap(),
        before
    );
    let load = || serde_json::from_str::<Value>(&fs::read_to_string(&path).unwrap()).unwrap();
    let mut applied = load();
    assert_eq!(
        applied["hooks"]["PreToolUse"][0],
        original["hooks"]["PreToolUse"][0]
    );
    for event in ["SessionStart", "PreToolUse", "PostToolUse"] {
        let group = applied["hooks"][event].as_array().unwrap().last().unwrap();
        assert_eq!(
            group["hooks"][0]["command"],
            format!("\"{bin}\" hook --format codex")
        );
        assert_eq!(group["hooks"][0]["timeout"], 5);
    }
    assert_eq!(
        applied["hooks"]["PreToolUse"][1]["matcher"],
        "^(Bash|exec_command|shell)$"
    );
    assert_eq!(
        applied["hooks"]["PostToolUse"][0]["matcher"],
        "^(Bash|exec_command|shell|apply_patch)$"
    );
    assert_eq!(setup(false, false).changed_count(), 0);
    applied["hooks"]["PreToolUse"][1]["hooks"]
        .as_array_mut()
        .unwrap()
        .push(existing.clone());
    fs::write(&path, applied.to_string()).unwrap();
    assert_eq!(setup(true, true).changed_count(), 1);
    assert_eq!(load(), applied);
    assert_eq!(setup(false, true).changed_count(), 1);
    let removed = load();
    assert_eq!(
        removed["hooks"]["PreToolUse"][1]["hooks"],
        json!([existing])
    );
    assert_eq!(removed["description"], original["description"]);
    assert_eq!(removed["hooks"]["Stop"], original["hooks"]["Stop"]);
    assert!(!removed.to_string().contains(bin));
    assert_eq!(setup(false, true).changed_count(), 0);
    for invalid in ["{", r#"{"hooks":{"PostToolUse":"keep"}}"#] {
        fs::write(&path, invalid).unwrap();
        assert!(setup(false, false).has_errors());
        assert_eq!(fs::read_to_string(&path).unwrap(), invalid);
    }
}

fn run(home: &Path, event: &Value) -> Value {
    let tmp = home.join("tmp");
    let mut child = Command::new(env!("CARGO_BIN_EXE_devreaper"))
        .args(["hook", "--format", "codex"])
        .env("HOME", home)
        .env("USERPROFILE", home)
        .env("TMPDIR", &tmp)
        .env("TEMP", &tmp)
        .env("TMP", &tmp)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(event.to_string().as_bytes())
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    serde_json::from_slice(&output.stdout).unwrap()
}

#[test]
fn codex_warns_once_per_temp_budget_step() {
    let home = TempDir::new().unwrap();
    let cwd = home.path().join("project");
    let tmp = home.path().join("tmp");
    let settings = home.path().join(".config/devreaper");
    for path in [&cwd, &tmp, &settings] {
        fs::create_dir_all(path).unwrap();
    }
    fs::write(
        settings.join("config.toml"),
        "[session]\nsession_tmp_warn_gb=0.001\n[tmp]\nwatch_private_tmp=false\n",
    )
    .unwrap();
    let mut event = json!({"hook_event_name":"SessionStart","session_id":"budget-job","cwd":cwd});
    let start = run(home.path(), &event);
    assert_eq!(start["hookSpecificOutput"]["hookEventName"], "SessionStart");
    assert!(start.get("systemMessage").is_none());
    event["tool_name"] = json!("Bash");
    event["tool_input"] = json!({"command":"python3 experiment.py"});
    for (step, size) in [2, 2, 3].into_iter().enumerate() {
        event["tool_use_id"] = json!(format!("call-{step}"));
        event["hook_event_name"] = json!("PreToolUse");
        assert_eq!(run(home.path(), &event), json!({}));
        fs::write(tmp.join("intermediate.bin"), vec![7; size * 1024 * 1024]).unwrap();
        event["hook_event_name"] = json!("PostToolUse");
        let out = run(home.path(), &event);
        if step == 1 {
            assert_eq!(out, json!({}));
        } else {
            assert!(out.get("systemMessage").is_none());
            let ctx = &out["hookSpecificOutput"];
            assert_eq!(ctx["hookEventName"], "PostToolUse");
            assert!(
                ctx["additionalContext"]
                    .as_str()
                    .unwrap()
                    .contains("devreaper archive create")
            );
        }
    }
}

#[test]
fn codex_cli_pairs_shell_events_and_records_only_patch_destinations() {
    let tmp = TempDir::new().unwrap();
    let home = tmp.path();
    let cwd = home.join("project");
    let temp = home.join("tmp");
    fs::create_dir_all(&cwd).unwrap();
    fs::create_dir_all(&temp).unwrap();
    let store = SessionStore::new(home.join(".local/share/devreaper/sessions"));
    let id = "codex-chat-1";
    let start = json!({"hook_event_name":"SessionStart","source":"startup","session_id":id,"cwd":cwd,"model":"test","transcript_path":"private-conversation.json"});
    let startup = run(home, &start);
    let guidance = startup["hookSpecificOutput"]["additionalContext"]
        .as_str()
        .unwrap();
    assert!(guidance.contains("devreaper task run --auto --"));
    assert!(!guidance.contains("private-conversation"));
    assert!(startup.get("systemMessage").is_none());
    let ledger = store.load(id).unwrap();
    assert_eq!(ledger.agent, Some(SessionAgent::Codex));
    assert_eq!(ledger.workspace_paths, vec![cwd.clone()]);
    let mut shell = json!({"hook_event_name":"PreToolUse","session_id":id,"turn_id":"t",
      "cwd":cwd,"tool_name":"Bash","tool_use_id":"a","tool_input":{"command":"python -m venv .venv && echo PRIVATE_COMMAND"}});
    assert_eq!(run(home, &shell), json!({}));
    fs::create_dir_all(cwd.join(".venv/bin")).unwrap();
    fs::write(cwd.join(".venv/bin/python"), "").unwrap();
    fs::write(cwd.join(".venv/pyvenv.cfg"), "home = /usr/bin").unwrap();
    fs::write(temp.join("run.log"), "log").unwrap();
    shell["hook_event_name"] = json!("PostToolUse");
    shell["tool_response"] = json!({"output":"PRIVATE_OUTPUT"});
    assert_eq!(run(home, &shell), json!({}));
    let ledger = store.load(id).unwrap();
    assert!(ledger.pending_snapshots.is_empty());
    assert!(
        ledger
            .envs
            .iter()
            .any(|e| e.path.ends_with(".venv") && e.source == EnvSource::CreatedInSession)
    );
    assert!(ledger.temps.iter().any(|e| e.name == "run.log"));
    // exec_command and shell tool names also match the configured Codex hooks
    for tool in ["exec_command", "shell"] {
        let mut exec_ev = json!({"hook_event_name":"PreToolUse","session_id":id,"turn_id":"t",
          "cwd":cwd,"tool_name":tool,"tool_use_id":format!("{tool}-1"),"tool_input":{"command":"echo hi"}});
        assert_eq!(run(home, &exec_ev), json!({}));
        exec_ev["hook_event_name"] = json!("PostToolUse");
        assert_eq!(run(home, &exec_ev), json!({}));
    }
    let file = temp.join("patched.txt");
    let other = temp.join("unrelated");
    fs::write(&file, "ok").unwrap();
    fs::write(&other, "untouched").unwrap();
    let patch = format!(
        "*** Begin Patch\n*** Add File: {}\n+PRIVATE_PATCH\n+*** Update File: {}\n*** End Patch",
        file.display(),
        other.display()
    );
    shell["tool_name"] = json!("apply_patch");
    shell["tool_input"] = json!({"command":patch});
    assert_eq!(run(home, &shell), json!({}));
    let ledger = store.load(id).unwrap();
    assert!(ledger.temps.iter().any(|e| e.name == "patched.txt"
        && e.origin_tool == "apply_patch"
        && e.confidence == AttributionConfidence::Exact));
    assert!(!ledger.temps.iter().any(|e| e.name == "unrelated"));
    let bytes = fs::read_to_string(store.session_path(id)).unwrap();
    assert!(!bytes.contains("PRIVATE_") && !bytes.contains("private-conversation"));
    assert_eq!(
        run(home, &json!({"hook_event_name":"SessionStart","cwd":cwd})),
        json!({})
    );
    let cfg = home.join(".config/devreaper");
    fs::create_dir_all(&cfg).unwrap();
    fs::write(cfg.join("config.toml"), "[session]\nenabled=false\n").unwrap();
    let mut disabled = start;
    disabled["session_id"] = json!("disabled");
    assert_eq!(run(home, &disabled), json!({}));
    assert_eq!(store.list_all().len(), 1);
}

#[test]
fn resumed_codex_gets_planning_context_once_without_authorizing_the_command() {
    let home = TempDir::new().unwrap();
    let dir = home.path();
    fs::create_dir(dir.join("tmp")).unwrap();
    let mut event = json!({
        "session_id":"resumed","hook_event_name":"PreToolUse","cwd":dir,
        "tool_use_id":"first","tool_name":"Bash",
        "tool_input":{"command":"python3 train.py --epochs 100 --tag PRIVATE"}
    });
    assert_eq!(run(dir, &event), json!({}));
    event["hook_event_name"] = json!("PostToolUse");
    let out = run(dir, &event);
    assert_eq!(out["hookSpecificOutput"]["hookEventName"], "PostToolUse");
    let msg = out["hookSpecificOutput"]["additionalContext"]
        .as_str()
        .unwrap();
    assert!(msg.contains("task run --auto"));
    assert!(!out.to_string().contains("PRIVATE"));
    assert!(out.get("systemMessage").is_none());
    assert_eq!(run(dir, &event), json!({}));

    let config = dir.join(".config/devreaper");
    fs::create_dir_all(&config).unwrap();
    fs::write(
        config.join("config.toml"),
        "[session]\nauto_manage_tasks=false\n",
    )
    .unwrap();
    event["session_id"] = json!("tracking-only");
    event["hook_event_name"] = json!("SessionStart");
    assert_eq!(run(dir, &event), json!({}));
    event["hook_event_name"] = json!("PostToolUse");
    assert_eq!(run(dir, &event), json!({}));
    assert!(
        SessionStore::new(dir.join(".local/share/devreaper/sessions"))
            .load("tracking-only")
            .is_some()
    );
}

#[test]
fn codex_parallel_pre_hooks_retain_distinct_snapshots() {
    let tmp = TempDir::new().unwrap();
    let home = tmp.path();
    fs::create_dir_all(home.join("tmp")).unwrap();
    std::thread::scope(|scope| {
        for n in 0..4 {
            scope.spawn(move || {
                let event = json!({"hook_event_name":"PreToolUse","session_id":"shared",
                  "cwd":home,"tool_name":"Bash","tool_use_id":format!("tool-{n}"),
                  "tool_input":{"command":"echo test"}});
                assert_eq!(run(home, &event), json!({}));
            });
        }
    });
    let store = SessionStore::new(home.join(".local/share/devreaper/sessions"));
    assert_eq!(store.load("shared").unwrap().pending_snapshots.len(), 4);
}

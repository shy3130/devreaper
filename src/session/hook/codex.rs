//! Codex hooks. Provide planning context without reading transcripts, rewriting
//! commands or making approval decisions. The session id is shared across turns.
use super::*;

fn context(event: &str, message: &str) -> String {
    json!({"hookSpecificOutput":{"hookEventName":event,"additionalContext":message}}).to_string()
}

pub(super) fn handle(event: &Value, config: &Config, store: &SessionStore) -> String {
    if !config.session.enabled {
        return "{}".into();
    }
    record(event, config, store).unwrap_or_else(|| "{}".into())
}

fn record(event: &Value, config: &Config, store: &SessionStore) -> Option<String> {
    let id = event["session_id"].as_str()?.trim();
    let cwd = event["cwd"].as_str()?;
    let name = event["hook_event_name"].as_str()?;
    if id.is_empty() || !Path::new(cwd).is_absolute() {
        return None;
    }
    let mut input = HookInput {
        agent: Some(SessionAgent::Codex),
        conversation_id: id.into(),
        hook_event_name: name.into(),
        cwd: Some(cwd.into()),
        workspace_paths: vec![cwd.into()],
        ..Default::default()
    };

    match (name, event["tool_name"].as_str()) {
        ("SessionStart", _) => {
            handle_session_start(&input, config, store);
            return crate::task::agent_guidance(config).map(|msg| context(name, msg));
        }
        ("PreToolUse" | "PostToolUse", Some("Bash" | "exec_command" | "shell")) => {
            let tool_id = event["tool_use_id"].as_str()?.trim();
            if tool_id.is_empty() {
                return None;
            }
            if let Some(dir) = event["tool_input"]["workdir"]
                .as_str()
                .filter(|p| Path::new(p).is_absolute())
            {
                input.cwd = Some(dir.into());
            }
            let command = extract_command_line(&event["tool_input"])?;
            input.tool_call = Some(HookToolCall {
                id: tool_id.into(),
                name: "run_command".into(),
                args: json!({ "command": command }),
            });
            if name == "PreToolUse" {
                let result = handle_pre_tool_use(&input, config, store);
                let decision: Value = serde_json::from_str(&result).ok()?;
                if decision["decision"] == "ask" {
                    return Some(
                        json!({"systemMessage": decision["reason"].as_str()?}).to_string(),
                    );
                }
            } else {
                handle_post_tool_use(&input, config, store);
            }
        }
        ("PostToolUse", Some("apply_patch")) => {
            let patch = event["tool_input"]["command"].as_str()?;
            record_patch(&input, patch, config, store);
        }
        _ => return None,
    }
    if name == "PostToolUse"
        && let Some(message) = check_session_temp_threshold_notice(&input, config, store)
    {
        return Some(context(name, &message));
    }
    None
}

fn record_patch(input: &HookInput, patch: &str, config: &Config, store: &SessionStore) {
    let cwd = Path::new(input.cwd.as_deref().unwrap_or_default());
    let workspace = normalize_for_match(cwd);
    let mut ledger = load_or_create_ledger(input, store);
    let mut seen = HashSet::new();
    let deadline = Instant::now() + Duration::from_millis(60);
    // Only file headers carry destinations. Patch bodies may contain commands
    // or unrelated paths and must never be treated as executed shell input.
    for line in patch.lines() {
        let Some(file) = ["*** Add File: ", "*** Update File: ", "*** Move to: "]
            .iter()
            .find_map(|prefix| line.strip_prefix(prefix))
        else {
            continue;
        };
        let path = cwd.join(file);
        if !path.is_file() || is_devreaper_internal_path(&path) {
            continue;
        }
        let Some((top, name)) = collapse_to_tmp_top_entry(&path, config) else {
            continue;
        };
        if workspace.starts_with(&top) || !seen.insert(top.clone()) {
            continue;
        }
        let bytes = measure_path_with_budget(&top, deadline).map(|s| s.bytes);
        ledger.upsert_temp(
            top,
            name,
            bytes,
            AttributionConfidence::Exact,
            "apply_patch",
            Utc::now(),
        );
    }
    if !seen.is_empty() {
        let _ = store.save(&ledger);
    }
}

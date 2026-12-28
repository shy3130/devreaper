mod codex;
mod native;

use crate::config::{Config, shorten_home};
use crate::domain::format_bytes;
use crate::i18n::is_zh;
use crate::platform::disk::list_disks;
use crate::platform::normalize_for_match;
use crate::scanner::size::{SizeUnion, measure_path_with_budget};
use crate::session::ledger::{
    AttributionConfidence, EnvSource, PreToolSnapshot, SessionAgent, SessionLedger, SessionStore,
    capture_tmp_top_snapshot, classify_env_path, collapse_to_tmp_top_entry,
    find_existing_python_venvs, scan_workspace_envs_shallow,
};
use crate::session::parser::parse_shell_command;
use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HookFormat {
    Auto,
    Antigravity,
    Claude,
    Codex,
    Cursor,
    Grok,
    Muse,
    Opencode,
    Pi,
    Dsh,
}

impl HookFormat {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "auto" => Some(Self::Auto),
            "antigravity" | "agy" => Some(Self::Antigravity),
            "claude" | "claude-code" | "claudecode" => Some(Self::Claude),
            "codex" => Some(Self::Codex),
            "cursor" => Some(Self::Cursor),
            "grok" | "grok-build" => Some(Self::Grok),
            "muse" | "muse-code" => Some(Self::Muse),
            "opencode" => Some(Self::Opencode),
            "pi" => Some(Self::Pi),
            "dsh" => Some(Self::Dsh),
            _ => None,
        }
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct HookInput {
    #[serde(skip)]
    pub agent: Option<SessionAgent>,
    pub hook_event_name: String,
    pub conversation_id: String,
    pub workspace_paths: Vec<String>,
    pub cwd: Option<String>,
    pub artifact_directory_path: Option<String>,
    pub invocation_num: Option<u64>,
    pub tool_call: Option<HookToolCall>,
    pub error: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct HookToolCall {
    pub id: String,
    pub name: String,
    pub args: serde_json::Value,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct InjectStepsOutput {
    inject_steps: Vec<InjectStep>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct InjectStep {
    system_message: SystemMessagePayload,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct SystemMessagePayload {
    system_message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    metadata: Option<SystemMessageMetadata>,
}

#[derive(Debug, Serialize)]
struct SystemMessageMetadata {
    user_markdown: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct PreToolDecisionOutput {
    decision: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<String>,
}

/// Antigravity `PreToolUse` 契约要求必填 `decision` 字段；返回空 `{}` 会被部分版本按无原因拒绝
const PRE_TOOL_ALLOW_JSON: &str = r#"{"decision":"allow"}"#;

/// Parse lifecycle events. Setup always specifies the client for overlapping schemas.
pub fn handle_hook_json(raw_stdin: &str, config: &Config, store: &SessionStore) -> String {
    handle_hook_json_with_format(raw_stdin, HookFormat::Auto, config, store)
}

pub fn handle_hook_json_with_format(
    raw_stdin: &str,
    format: HookFormat,
    config: &Config,
    store: &SessionStore,
) -> String {
    let Ok(val) = serde_json::from_str::<Value>(raw_stdin) else {
        return "{}".to_string();
    };
    let effective = match format {
        HookFormat::Auto => detect_hook_format(&val),
        explicit => explicit,
    };
    // Grok may run compatible hooks from ~/.cursor and ~/.claude in addition
    // to its native ones. A foreign handler must not record or authorize them.
    if native::is_grok(&val) && effective != HookFormat::Grok {
        return "{}".into();
    }
    // Serialize just the ledger transactions across all agent formats.
    // Commands run outside this lock. A hook must never block a tool on I/O failure.
    let _lock = if config.session.enabled {
        let lock = std::fs::create_dir_all(store.root()).and_then(|_| {
            let file = std::fs::OpenOptions::new().create(true).truncate(false)
                .write(true).open(store.root().join(".events.lock"))?;
            file.lock()?;
            Ok(file)
        });
        match lock {
            Ok(file) => Some(file),
            Err(_) => return if matches!(effective, HookFormat::Antigravity)
                && val["hookEventName"] == "PreToolUse" {
                PRE_TOOL_ALLOW_JSON.into()
            } else { "{}".into() },
        }
    } else { None };
    match effective {
        HookFormat::Antigravity | HookFormat::Auto => {
            let Ok(mut input) = serde_json::from_value::<HookInput>(val) else {
                return "{}".to_string();
            };
            input.agent = Some(SessionAgent::Antigravity);
            handle_hook_event(&input, config, store)
        }
        HookFormat::Claude => handle_claude_hook(&val, config, store),
        HookFormat::Codex => codex::handle(&val, config, store),
        HookFormat::Cursor => handle_cursor_hook(&val, config, store),
        HookFormat::Grok => native::handle(&val, SessionAgent::Grok, config, store),
        HookFormat::Muse => native::handle(&val, SessionAgent::Muse, config, store),
        HookFormat::Opencode => native::handle(&val, SessionAgent::Opencode, config, store),
        HookFormat::Pi => native::handle(&val, SessionAgent::Pi, config, store),
        HookFormat::Dsh => native::handle(&val, SessionAgent::Dsh, config, store),
    }
}

fn detect_hook_format(val: &Value) -> HookFormat {
    if native::is_grok(val) {
        return HookFormat::Grok;
    }
    // Muse's snake_case schema overlaps Claude and Codex. Prefer a positive
    // signal from the hook environment, never infer it just from a turn id.
    if native::is_muse(val) {
        return HookFormat::Muse;
    }
    if val.get("hookEventName").is_some()
        || val.get("conversationId").is_some()
        || val.get("toolCall").is_some()
    {
        return HookFormat::Antigravity;
    }
    if let Some(ev) = val.get("hook_event_name").and_then(|v| v.as_str())
        && matches!(
            ev,
            "beforeShellExecution"
                | "afterShellExecution"
                | "afterFileEdit"
                | "sessionStart"
                | "preToolUse"
                | "postToolUse"
                | "postToolUseFailure"
                | "beforeSubmitPrompt"
        )
    {
        return HookFormat::Cursor;
    }
    if val.get("workspace_roots").is_some()
        || (val.get("command").is_some() && val.get("tool_name").is_none())
    {
        return HookFormat::Cursor;
    }
    // Codex and Claude Code share the same SessionStart fields. Setup always
    // supplies --format codex. A Codex turn id also identifies tool events.
    if val.get("turn_id").is_some_and(Value::is_string) && val.get("session_id").is_some() {
        return HookFormat::Codex;
    }
    if val.get("session_id").is_some()
        || val.get("tool_name").is_some()
        || val.get("tool_input").is_some()
        || val.get("hook_event_name").is_some()
    {
        return HookFormat::Claude;
    }
    HookFormat::Antigravity
}

fn handle_claude_hook(val: &Value, config: &Config, store: &SessionStore) -> String {
    let event = val
        .get("hook_event_name")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let session_id = val
        .get("session_id")
        .and_then(|v| v.as_str())
        .unwrap_or("claude-default")
        .to_string();
    let cwd = val
        .get("cwd")
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty())
        .map(str::to_string);
    let workspace_paths = cwd.clone().into_iter().collect();

    let tool_name = val.get("tool_name").and_then(|v| v.as_str()).unwrap_or("");
    let tool_input = val
        .get("tool_input")
        .cloned()
        .unwrap_or_else(|| Value::Object(Default::default()));
    let tool_id = val
        .get("tool_use_id")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();

    let norm_tool = match tool_name {
        "Bash" | "run_command" => Some("run_command"),
        "Write" | "Edit" | "MultiEdit" | "NotebookEdit" | "write_file" | "edit_file" => {
            Some("write_file")
        }
        _ => None,
    };

    let input = HookInput {
        agent: Some(SessionAgent::Claude),
        hook_event_name: event.to_string(),
        conversation_id: session_id,
        workspace_paths,
        cwd,
        artifact_directory_path: None,
        invocation_num: Some(0),
        tool_call: norm_tool.map(|n| HookToolCall {
            id: tool_id,
            name: n.to_string(),
            args: tool_input,
        }),
        error: None,
    };

    match event {
        "SessionStart" => {
            if !config.session.enabled {
                return "{}".to_string();
            }
            let raw = handle_session_start(&input, config, store);
            let mut ctx_parts = Vec::new();
            if let Ok(parsed) = serde_json::from_str::<Value>(&raw)
                && let Some(sm) = parsed
                    .get("injectSteps")
                    .and_then(|v| v.as_array())
                    .and_then(|a| a.first())
                    .and_then(|s| s.get("systemMessage"))
                    .and_then(|m| m.get("systemMessage"))
                    .and_then(|s| s.as_str())
                && !sm.trim().is_empty()
            {
                ctx_parts.push(sm.to_string());
            }
            if let Some(low_msg) = check_low_disk_notice_for_session(&input, config, store) {
                ctx_parts.push(low_msg);
            }
            if ctx_parts.is_empty() {
                "{}".to_string()
            } else {
                json!({
                    "hookSpecificOutput": {
                        "hookEventName": "SessionStart",
                        "additionalContext": ctx_parts.join("\n")
                    }
                })
                .to_string()
            }
        }
        "PreToolUse" => {
            if !config.session.enabled || input.tool_call.is_none() {
                return "{}".to_string();
            }
            let raw = handle_pre_tool_use(&input, config, store);
            if let Ok(parsed) = serde_json::from_str::<Value>(&raw)
                && parsed.get("decision").and_then(|v| v.as_str()) == Some("ask")
            {
                let reason = parsed
                    .get("reason")
                    .and_then(|v| v.as_str())
                    .unwrap_or("Duplicate virtual environment detected by devreaper");
                return json!({
                    "hookSpecificOutput": {
                        "hookEventName": "PreToolUse",
                        "permissionDecision": "ask",
                        "permissionDecisionReason": reason
                    }
                })
                .to_string();
            }
            "{}".to_string()
        }
        "PostToolUse" => {
            if !config.session.enabled || input.tool_call.is_none() {
                return "{}".to_string();
            }
            let _ = handle_post_tool_use(&input, config, store);
            if let Some(warn_msg) = check_session_temp_threshold_notice(&input, config, store) {
                return json!({
                    "hookSpecificOutput": {
                        "hookEventName": "PostToolUse",
                        "additionalContext": warn_msg
                    }
                })
                .to_string();
            }
            "{}".to_string()
        }
        _ => "{}".to_string(),
    }
}

fn handle_cursor_hook(val: &Value, config: &Config, store: &SessionStore) -> String {
    let event = val
        .get("hook_event_name")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    if matches!(event, "preToolUse" | "postToolUse" | "postToolUseFailure") {
        return native::handle(val, SessionAgent::Cursor, config, store);
    }
    let Some(conv_id) = native::session_id(val, SessionAgent::Cursor) else {
        return if event == "beforeShellExecution" {
            json!({"permission": "allow"}).to_string()
        } else {
            "{}".to_string()
        };
    };
    let workspace_paths: Vec<String> = val
        .get("workspace_roots")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|x| x.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    let cwd = val
        .get("cwd")
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty())
        .map(str::to_string)
        .or_else(|| workspace_paths.first().cloned());

    let cmd = val.get("command").and_then(|v| v.as_str()).unwrap_or("");
    let file_path = val.get("file_path").and_then(|v| v.as_str()).unwrap_or("");

    // Cursor's dedicated shell events may omit tool_use_id. A single
    // constant key would mix two concurrent commands from the same turn.
    let shell_id = || {
        [val["tool_use_id"].as_str(), val["call_id"].as_str()].into_iter()
            .flatten().find(|s| !s.is_empty()).map(str::to_owned).unwrap_or_else(|| {
                let generation = val["generation_id"].as_str().unwrap_or("");
                let key = crate::domain::stable_path_id(Path::new(cmd));
                format!("cursor-{generation}-{key}")
            })
    };
    let make_input = |tool_call: Option<HookToolCall>| HookInput {
        agent: Some(SessionAgent::Cursor),
        hook_event_name: event.to_string(),
        conversation_id: conv_id.to_string(),
        workspace_paths: workspace_paths.clone(),
        cwd: cwd.clone(),
        artifact_directory_path: None,
        invocation_num: Some(0),
        tool_call,
        error: None,
    };

    match event {
        "sessionStart" | "SessionStart" => {
            if !config.session.enabled {
                return "{}".to_string();
            }
            let input = make_input(None);
            let raw = handle_session_start(&input, config, store);
            if let Ok(parsed) = serde_json::from_str::<Value>(&raw)
                && let Some(sm) = parsed
                    .get("injectSteps")
                    .and_then(|v| v.as_array())
                    .and_then(|a| a.first())
                    .and_then(|s| s.get("systemMessage"))
                    .and_then(|m| m.get("systemMessage"))
                    .and_then(|s| s.as_str())
                && !sm.trim().is_empty()
            {
                return json!({ "additional_context": sm }).to_string();
            }
            "{}".to_string()
        }
        "beforeShellExecution" => {
            if !config.session.enabled || cmd.trim().is_empty() {
                return json!({ "permission": "allow" }).to_string();
            }
            let input = make_input(Some(HookToolCall {
                id: shell_id(),
                name: "run_command".to_string(),
                args: json!({ "command": cmd }),
            }));
            let raw = handle_pre_tool_use(&input, config, store);
            if let Ok(parsed) = serde_json::from_str::<Value>(&raw)
                && parsed.get("decision").and_then(|v| v.as_str()) == Some("ask")
            {
                let reason = parsed
                    .get("reason")
                    .and_then(|v| v.as_str())
                    .unwrap_or("Duplicate virtual environment detected by devreaper");
                return json!({
                    "permission": "ask",
                    "user_message": reason,
                    "agent_message": reason
                })
                .to_string();
            }
            json!({ "permission": "allow" }).to_string()
        }
        "afterShellExecution" => {
            if !config.session.enabled {
                return "{}".to_string();
            }
            let input = make_input(Some(HookToolCall {
                id: shell_id(),
                name: "run_command".to_string(),
                args: json!({ "command": cmd }),
            }));
            let _ = handle_post_tool_use(&input, config, store);
            "{}".to_string()
        }
        "afterFileEdit" => {
            if !config.session.enabled || file_path.trim().is_empty() {
                return "{}".to_string();
            }
            let input = make_input(Some(HookToolCall {
                id: "cursor-edit".to_string(),
                name: "write_file".to_string(),
                args: json!({ "file_path": file_path }),
            }));
            let _ = handle_post_tool_use(&input, config, store);
            "{}".to_string()
        }
        _ => "{}".to_string(),
    }
}

fn check_low_disk_notice_for_session(
    input: &HookInput,
    config: &Config,
    store: &SessionStore,
) -> Option<String> {
    let disks = list_disks();
    let min_free_bytes = (config.guard.low_disk_alert_gb * 1024.0 * 1024.0 * 1024.0) as u64;
    let low_disks: Vec<_> = disks
        .iter()
        .filter(|d| d.available_bytes < min_free_bytes)
        .collect();
    if low_disks.is_empty() {
        return None;
    }
    let mut ledger = load_or_create_ledger(input, store);
    let bucket = "low".to_string();
    if ledger.notice_state.last_disk_alert_bucket.as_deref() == Some(bucket.as_str()) {
        return None;
    }
    ledger.notice_state.last_disk_alert_bucket = Some(bucket);
    let _ = store.save(&ledger);
    let summary: Vec<String> = low_disks
        .iter()
        .map(|d| format!("{} ({})", d.name, format_bytes(d.available_bytes)))
        .collect();
    Some(format!(
        "[devreaper Disk Guard] Low disk space on {} (< {:.0} GiB threshold). Run `check_budget` / `scan_host` and archive before reaping temp outputs.",
        summary.join(", "),
        config.guard.low_disk_alert_gb
    ))
}

fn check_session_temp_threshold_notice(
    input: &HookInput,
    config: &Config,
    store: &SessionStore,
) -> Option<String> {
    let mut ledger = load_or_create_ledger(input, store);
    let mut messages = Vec::new();
    // A window opened before the upgrade may never send SessionStart again.
    if !ledger.notice_state.task_guidance_sent
        && let Some(guidance) = crate::task::agent_guidance(config)
    {
        ledger.notice_state.task_guidance_sent = true;
        messages.push(guidance.to_owned());
    }
    if let Some(message) = temp_notice(&mut ledger, config) {
        messages.push(message);
    }
    if messages.is_empty() {
        return None;
    }
    let _ = store.save(&ledger);
    Some(messages.join("\n"))
}

fn temp_notice(ledger: &mut SessionLedger, config: &Config) -> Option<String> {
    let cur_tmp_bytes = ledger.total_live_temp_bytes();
    let warn_bytes = (config.session.session_tmp_warn_gb * 1024.0 * 1024.0 * 1024.0) as u64;
    let step = cur_tmp_bytes.checked_div(warn_bytes)?;
    if step <= ledger.notice_state.last_session_tmp_warned_step {
        return None;
    }
    ledger.notice_state.last_session_tmp_warned_step = step;
    let size = format_bytes(cur_tmp_bytes);
    let count = ledger.live_temp_count();
    let inferred = ledger.temps.iter()
        .filter(|t| t.exists && t.confidence == AttributionConfidence::Inferred)
        .count();
    Some(if is_zh() {
        format!(
            "[DevReaper] 本会话关联的 {count} 个临时项约占 {size}，其中 {inferred} 项为推测关联。请核对归属，勿据此重跑任务或自动清理。经用户同意清理前，用 `devreaper archive create` 保存重要结果。"
        )
    } else {
        format!(
            "[DevReaper] Session-linked temporary space is about {size} across {count} items ({inferred} inferred). Check attribution. Do not restart jobs or clean files based on this estimate. Preserve valuable results with `devreaper archive create` before user-approved cleanup."
        )
    })
}

pub fn handle_hook_event(input: &HookInput, config: &Config, store: &SessionStore) -> String {
    match input.hook_event_name.as_str() {
        "SessionStart" => handle_session_start(input, config, store),
        "PreToolUse" => handle_pre_tool_use(input, config, store),
        "PostToolUse" => handle_post_tool_use(input, config, store),
        "PreInvocation" => handle_invocation(input, config, store, true),
        "PostInvocation" => handle_invocation(input, config, store, false),
        _ => "{}".to_string(),
    }
}

fn effective_workspaces(input: &HookInput) -> (Vec<PathBuf>, Option<PathBuf>) {
    let ws: Vec<PathBuf> = input
        .workspace_paths
        .iter()
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from)
        .collect();
    let cwd = input
        .cwd
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from)
        .or_else(|| ws.first().cloned());
    (ws, cwd)
}

fn conv_id_or_default(input: &HookInput) -> String {
    let trimmed = input.conversation_id.trim();
    if trimmed.is_empty() {
        "default".to_string()
    } else {
        trimmed.to_string()
    }
}

fn load_or_create_ledger(input: &HookInput, store: &SessionStore) -> SessionLedger {
    let now = Utc::now();
    let mut conv_id = conv_id_or_default(input);
    let (ws, cwd) = effective_workspaces(input);
    let mut existing = store.load(&conv_id);
    // Some integrations provide their own short ids. Never relabel another
    // agent's ledger or inherit its pending measurements.
    if let (Some(agent), Some(previous)) = (input.agent, existing.as_ref().and_then(|s| s.agent))
        && previous != agent
    {
        conv_id = format!("{agent:?}-{conv_id}");
        existing = store.load(&conv_id);
    }
    let mut ledger = existing
        .unwrap_or_else(|| SessionLedger::new(conv_id, ws.clone(), cwd.clone(), now));
    ledger.agent = input.agent.or(ledger.agent);
    ledger.update_context(&ws, cwd.as_deref(), now);
    ledger
}

fn handle_session_start(input: &HookInput, config: &Config, store: &SessionStore) -> String {
    if !config.session.enabled {
        return "{}".to_string();
    }
    let now = Utc::now();
    let deadline = Instant::now() + Duration::from_millis(50);

    // 顺手清理过期会话账本
    let _ = store.prune_older_than(config.session.retention_days, now);

    let mut ledger = load_or_create_ledger(input, store);
    let (ws_list, cwd) = effective_workspaces(input);
    let scan_roots: Vec<PathBuf> = if !ws_list.is_empty() {
        ws_list.clone()
    } else {
        cwd.into_iter().collect()
    };

    let mut env_sizes = SizeUnion::default();
    for root in &scan_roots {
        let envs = scan_workspace_envs_shallow(root, config);
        // Inline entries need only their usual per-directory measurements.
        let grouped = cfg!(unix) && (scan_roots.len() > 1 || envs.len() > ENV_INLINE_LIMIT);
        for (kind, name, path, _proj) in envs {
            let size = if grouped {
                env_sizes.measure(&path, deadline)
            } else {
                measure_path_with_budget(&path, deadline)
            };
            ledger.upsert_env(
                path,
                name,
                kind,
                size.map(|d| d.bytes),
                EnvSource::PreExisting,
                now,
            );
        }
    }

    // 检查同一工作区历史会话遗留的仍在磁盘上的临时目录
    let mut inherited_temps: Vec<(PathBuf, String, u64)> = Vec::new();
    let mut seen_temp = HashSet::new();
    if let Some(primary_ws) = scan_roots.first() {
        for prev in store.list_all().into_iter().take(12) {
            if prev.conversation_id == ledger.conversation_id || !prev.matches_workspace(primary_ws)
            {
                continue;
            }
            for t in prev.temps {
                if !t.path.exists() {
                    continue;
                }
                let norm = normalize_for_match(&t.path);
                if seen_temp.insert(norm) {
                    let sz = measure_path_with_budget(&t.path, deadline)
                        .map(|d| d.bytes)
                        .unwrap_or(t.size_bytes);
                    inherited_temps.push((t.path, t.name, sz));
                }
            }
        }
    }

    let guidance = crate::task::agent_guidance(config);
    ledger.notice_state.session_start_notified = true;
    ledger.notice_state.task_guidance_sent = guidance.is_some();
    ledger.notice_state.last_notified_env_paths = ledger
        .envs
        .iter()
        .filter(|e| e.exists)
        .map(|e| normalize_for_match(&e.path))
        .collect();
    let _ = store.save(&ledger);

    if ledger.envs.is_empty() && inherited_temps.is_empty() {
        return guidance.map(|s| emit_inject_step(s.into(), None))
            .unwrap_or_else(|| "{}".into());
    }

    let ws_label = ledger.primary_workspace_label();
    let live_envs: Vec<_> = ledger.envs.iter().filter(|e| e.exists).collect();
    let mut user_items = Vec::new();
    if !live_envs.is_empty() {
        let label = if is_zh() { "已有环境" } else { "Existing envs" };
        let total = env_sizes.total_for(live_envs.iter().map(|e| e.path.as_path()));
        user_items.push(format_envs_bullet(label, &live_envs, total));
    }
    if !inherited_temps.is_empty() {
        user_items.push(format_inherited_temps_bullet(&inherited_temps));
    }

    let user_md = (!user_items.is_empty()).then(|| format_notice_card(&ws_label, &user_items));

    // 给模型一条极简私密提醒，促使其优先复用已有环境（不重复建 .venv）
    let mut model_msg = if !live_envs.is_empty() {
        let paths: Vec<String> = live_envs
            .iter()
            .take(5)
            .map(|e| format!("{} ({})", shorten_home(&e.path), e.kind.short_label()))
            .collect();
        format!(
            "[devreaper Session Context] Workspace `{ws_label}` already has environments: {}. Reuse compatible environments instead of creating duplicate virtualenvs.",
            paths.join(", ")
        )
    } else {
        String::new()
    };

    if let Some(msg) = guidance {
        if !model_msg.is_empty() {
            model_msg.push('\n');
        }
        model_msg.push_str(msg);
    }
    if user_md.is_none() && model_msg.is_empty() {
        return "{}".to_string();
    }
    emit_inject_step(model_msg, user_md)
}

fn write_paths(tool: &HookToolCall) -> Vec<PathBuf> {
    if tool.name == "apply_patch" {
        return tool.args["paths"].as_array().into_iter().flatten()
            .filter_map(Value::as_str).filter(|s| !s.trim().is_empty())
            .map(PathBuf::from).collect();
    }
    extract_file_path(&tool.args).map(PathBuf::from).into_iter().collect()
}

fn handle_pre_tool_use(input: &HookInput, config: &Config, store: &SessionStore) -> String {
    if !config.session.enabled {
        return PRE_TOOL_ALLOW_JSON.to_string();
    }
    let Some(tool_call) = &input.tool_call else {
        return PRE_TOOL_ALLOW_JSON.to_string();
    };
    if matches!(tool_call.name.as_str(), "write_file" | "edit_file" | "apply_patch")
        && let (_, Some(cwd)) = effective_workspaces(input)
    {
        let mut ledger = load_or_create_ledger(input, store);
        let parsed = super::parser::ParsedCommand {
            temp_origins: write_paths(tool_call).into_iter()
                .map(|file| (cwd.join(file), cwd.clone())).collect(),
            ..Default::default()
        };
        let before = super::growth::capture(&ledger, &parsed, config);
        if !before.is_empty() {
            let now = Utc::now();
            ledger.insert_snapshot(tool_call.id.clone(), PreToolSnapshot {
                captured_at: now, before, tmp_entries: Default::default(),
                env_paths: Vec::new(), target_dirs: Vec::new(),
            }, now);
            let _ = store.save(&ledger);
        }
    }
    if tool_call.name != "run_command" {
        return PRE_TOOL_ALLOW_JSON.to_string();
    }
    let Some(cmd) = extract_command_line(&tool_call.args) else {
        return PRE_TOOL_ALLOW_JSON.to_string();
    };

    let now = Utc::now();
    let mut ledger = load_or_create_ledger(input, store);
    let (_ws, cwd_opt) = effective_workspaces(input);
    let initial_cwd = cwd_opt.unwrap_or_else(|| PathBuf::from("."));

    let parsed = parse_shell_command(&cmd, &initial_cwd);

    // 1. 毫秒级拍摄执行前 /tmp 顶层快照与工作目录环境快照
    let tmp_entries = capture_tmp_top_snapshot(config);
    let mut env_paths = Vec::new();
    let mut seen_env = HashSet::new();
    for dir in &parsed.working_dirs {
        for (_kind, _name, path, _proj) in scan_workspace_envs_shallow(dir, config) {
            let norm = normalize_for_match(&path);
            if seen_env.insert(norm.clone()) {
                env_paths.push(norm);
            }
        }
    }

    let snap_key = if tool_call.id.is_empty() {
        "latest".to_string()
    } else {
        tool_call.id.clone()
    };
    let mut before = super::growth::capture(&ledger, &parsed, config);
    // Some clients only send a fallback id. Do not trust a second baseline
    // that would overwrite an in-flight command using the same id.
    if ledger.pending_snapshots.get(&snap_key).is_some_and(|s|
        now - s.captured_at < chrono::Duration::minutes(10)) {
        for b in &mut before { b.bytes = None; }
    }
    for env in &parsed.used_envs {
        let norm = normalize_for_match(&env.path);
        if env.path.is_dir() && seen_env.insert(norm.clone()) {
            env_paths.push(norm);
        }
    }
    ledger.insert_snapshot(
        snap_key,
        PreToolSnapshot {
            captured_at: now,
            before,
            tmp_entries,
            env_paths,
            target_dirs: parsed.working_dirs.clone(),
        },
        now,
    );
    let _ = store.save(&ledger);

    // 2. 防重复新建 Python 虚拟环境护栏
    if config.session.guard_duplicate_venv {
        for intent in &parsed.venv_creations {
            let existing = find_existing_python_venvs(&intent.project_dir, config);
            if !existing.is_empty() {
                let existing_list: Vec<String> = existing.iter().map(|p| shorten_home(p)).collect();
                let target_display = intent
                    .target_path
                    .as_deref()
                    .map(shorten_home)
                    .unwrap_or_else(|| intent.target_label.clone());
                let reason = if is_zh() {
                    format!(
                        "devreaper 提醒：当前项目已存在 Python 虚拟环境（{}），检测到准备通过 `{}` 新建 `{}`。是否确认需要新建？如无必要建议直接复用已有环境。",
                        existing_list.join(", "),
                        intent.tool,
                        target_display
                    )
                } else {
                    format!(
                        "devreaper guard: project already has Python virtualenv(s) ({}), and this command runs `{}` targeting `{}`. Confirm if you really want to create another environment instead of reusing the existing one.",
                        existing_list.join(", "),
                        intent.tool,
                        target_display
                    )
                };
                return serde_json::to_string(&PreToolDecisionOutput {
                    decision: "ask",
                    reason: Some(reason),
                })
                .unwrap_or_else(|_| PRE_TOOL_ALLOW_JSON.to_string());
            }
        }
    }

    PRE_TOOL_ALLOW_JSON.to_string()
}

fn handle_post_tool_use(input: &HookInput, config: &Config, store: &SessionStore) -> String {
    if !config.session.enabled {
        return "{}".to_string();
    }
    let Some(tool_call) = &input.tool_call else {
        return "{}".to_string();
    };

    let now = Utc::now();
    let deadline = Instant::now() + Duration::from_millis(60);
    let mut ledger = load_or_create_ledger(input, store);
    let mut dirty = false;
    let workspaces: Vec<_> = ledger.workspace_paths.iter().chain(ledger.cwd.iter())
        .map(|p| normalize_for_match(p)).collect();
    let contains_project = |path: &Path| workspaces.iter().any(|ws| ws.starts_with(path));

    match tool_call.name.as_str() {
        "write_file" | "edit_file" | "apply_patch" => {
            let cwd = effective_workspaces(input).1.unwrap_or_default();
            let mut seen = HashSet::new();
            for raw_path in write_paths(tool_call) {
                let path = cwd.join(raw_path);
                if !is_devreaper_internal_path(&path)
                    && let Some((top_path, name)) = collapse_to_tmp_top_entry(&path, config)
                    && top_path.exists()
                    && !contains_project(&top_path)
                    && seen.insert(top_path.clone())
                {
                    let sz = measure_path_with_budget(&top_path, deadline).map(|d| d.bytes);
                    ledger.upsert_temp(
                        top_path,
                        name,
                        sz,
                        AttributionConfidence::Exact,
                        &tool_call.name,
                        now,
                    );
                    dirty = true;
                }
            }
            if let Some(snap) = ledger.pending_snapshots.remove(&tool_call.id) {
                super::growth::finish(&mut ledger, store, &snap);
                dirty = true;
            }
        }
        "run_command" => {
            let (_ws, cwd_opt) = effective_workspaces(input);
            let initial_cwd = cwd_opt.unwrap_or_else(|| PathBuf::from("."));
            let cmd = extract_command_line(&tool_call.args).unwrap_or_default();
            let parsed = parse_shell_command(&cmd, &initial_cwd);

            let snap_key = if tool_call.id.is_empty() {
                "latest"
            } else {
                tool_call.id.as_str()
            };
            let snap = ledger.pending_snapshots.remove(snap_key);
            if snap.is_some() {
                dirty = true;
            }

            // 1. 通道 A：命令中显式提到的临时路径（精确归因）
            let mut exact_tmp_norms = HashSet::new();
            for raw_tmp in &parsed.temp_paths {
                if is_devreaper_internal_path(raw_tmp) {
                    continue;
                }
                if let Some((top_path, name)) = collapse_to_tmp_top_entry(raw_tmp, config)
                    && top_path.exists()
                    && !contains_project(&top_path)
                {
                    let norm = normalize_for_match(&top_path);
                    exact_tmp_norms.insert(norm);
                    let sz = measure_path_with_budget(&top_path, deadline).map(|d| d.bytes);
                    ledger.upsert_temp(
                        top_path,
                        name,
                        sz,
                        AttributionConfidence::Exact,
                        "run_command",
                        now,
                    );
                    dirty = true;
                }
            }

            // 2. 通道 B：对比执行前后 /tmp 与 $TMPDIR 顶层快照增量（捕捉脚本内部隐式创建的临时目录）
            if let Some(ref pre) = snap {
                let after = capture_tmp_top_snapshot(config);
                for (path, after_stamp) in after {
                    if exact_tmp_norms.contains(&path) || is_devreaper_internal_path(&path) || contains_project(&path) {
                        continue;
                    }
                    let changed = match pre.tmp_entries.get(&path) {
                        None => true,
                        Some(before_stamp) => after_stamp > *before_stamp,
                    };
                    if changed && path.exists() {
                        let name = path
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_else(|| path.display().to_string());
                        let sz = measure_path_with_budget(&path, deadline).map(|d| d.bytes);
                        ledger.upsert_temp(
                            path,
                            name,
                            sz,
                            AttributionConfidence::Inferred,
                            "run_command",
                            now,
                        );
                        dirty = true;
                    }
                }
            }

            // 3. 记录命令显式使用到的环境
            let pre_env_set: HashSet<PathBuf> = snap
                .as_ref()
                .map(|s| s.env_paths.iter().cloned().collect())
                .unwrap_or_default();

            for env_ref in &parsed.used_envs {
                if !env_ref.path.is_dir() {
                    continue;
                }
                if crate::scanner::env_detector::is_build_output_name(&env_ref.path)
                    && crate::scanner::env_detector::build_output_kind(&env_ref.path).is_none()
                {
                    continue;
                }
                let norm = normalize_for_match(&env_ref.path);
                let source = if snap.is_some() && !pre_env_set.contains(&norm) {
                    EnvSource::CreatedInSession
                } else {
                    EnvSource::ActiveInCmd
                };
                let kind = classify_env_path(&env_ref.path).unwrap_or(env_ref.kind);
                let sz = measure_path_with_budget(&env_ref.path, deadline).map(|d| d.bytes);
                ledger.upsert_env(
                    env_ref.path.clone(),
                    env_ref.label.clone(),
                    kind,
                    sz,
                    source,
                    now,
                );
                dirty = true;
            }

            // 4. 补扫目标工作目录新出现的虚拟环境 / 重型构建目录
            let mut scan_dirs = parsed.working_dirs;
            if let Some(ref pre) = snap {
                for d in &pre.target_dirs {
                    if !scan_dirs.contains(d) {
                        scan_dirs.push(d.clone());
                    }
                }
            }
            for dir in &scan_dirs {
                for (kind, name, path, _proj) in scan_workspace_envs_shallow(dir, config) {
                    let norm = normalize_for_match(&path);
                    let is_newly_created = snap.is_some() && !pre_env_set.contains(&norm);
                    let already_tracked = ledger
                        .envs
                        .iter()
                        .any(|e| normalize_for_match(&e.path) == norm);
                    if is_newly_created || !already_tracked {
                        let source = if is_newly_created {
                            EnvSource::CreatedInSession
                        } else {
                            EnvSource::PreExisting
                        };
                        let sz = measure_path_with_budget(&path, deadline).map(|d| d.bytes);
                        ledger.upsert_env(path, name, kind, sz, source, now);
                        dirty = true;
                    }
                }
            }

            if let Some(pre) = &snap {
                super::growth::finish(&mut ledger, store, pre);
            }

            // 5. 在剩余时间预算内刷新已追踪临时项的大小，捕获存量目录内文件暴涨
            for t in &mut ledger.temps {
                if Instant::now() >= deadline {
                    break;
                }
                if !t.path.exists() {
                    if t.exists {
                        t.exists = false;
                        t.size_bytes = 0;
                        dirty = true;
                    }
                    continue;
                }
                if let Some(sz) = measure_path_with_budget(&t.path, deadline)
                    && sz.bytes != t.size_bytes
                {
                    t.size_bytes = sz.bytes;
                    t.exists = true;
                    dirty = true;
                }
            }
        }
        _ => {}
    }

    if dirty {
        let _ = store.save(&ledger);
    }

    "{}".to_string()
}

fn handle_invocation(
    input: &HookInput,
    config: &Config,
    store: &SessionStore,
    is_pre: bool,
) -> String {
    let mut ledger = load_or_create_ledger(input, store);
    let mut ledger_changed = false;
    let mut user_lines: Vec<String> = Vec::new();
    let mut model_msgs: Vec<String> = Vec::new();

    // 1. 极速低盘告警（兼容原 disk_guard.sh，在 PreInvocation invocationNum == 0 时触发）
    if is_pre && input.invocation_num.unwrap_or(0) == 0 {
        let disks = list_disks();
        let min_free_bytes = (config.guard.low_disk_alert_gb * 1024.0 * 1024.0 * 1024.0) as u64;
        let emergency_bytes = (config.quarantine.emergency_free_gb * 1024.0 * 1024.0 * 1024.0) as u64;

        let low_disks: Vec<_> = disks
            .iter()
            .filter(|d| d.available_bytes < min_free_bytes)
            .collect();

        if low_disks.is_empty() {
            if ledger.notice_state.last_disk_alert_bucket.is_some() {
                ledger.notice_state.last_disk_alert_bucket = None;
                ledger_changed = true;
            }
        } else {
            let lowest = low_disks
                .iter()
                .map(|d| d.available_bytes)
                .min()
                .unwrap_or(0);
            let bucket = if lowest < emergency_bytes {
                "emergency".to_string()
            } else {
                "low".to_string()
            };
            if ledger.notice_state.last_disk_alert_bucket.as_deref() != Some(bucket.as_str()) {
                ledger.notice_state.last_disk_alert_bucket = Some(bucket);
                ledger_changed = true;
                let summary: Vec<String> = low_disks
                    .iter()
                    .map(|d| format!("{} ({})", d.name, format_bytes(d.available_bytes)))
                    .collect();
                user_lines.push(if is_zh() {
                    format!(
                        "> ⚠️ **DevReaper 磁盘警戒**：{} 可用空间低于 {:.0} GiB，建议先归档再释放临时目录",
                        summary.join("、"),
                        config.guard.low_disk_alert_gb
                    )
                } else {
                    format!(
                        "> ⚠️ **DevReaper Disk Guard**: {} below {:.0} GiB threshold — archive then reclaim temp runs",
                        summary.join(", "),
                        config.guard.low_disk_alert_gb
                    )
                });
                model_msgs.push(format!(
                    "[devreaper Disk Guard] Low disk space on {} (< {:.0} GiB threshold). Before starting heavy compute/backtest jobs, activate the devreaper skill, run `devreaper scan --json --compact`, and follow the Archive-Before-Reap protocol (`devreaper archive create` -> user confirmation -> {}h Quarantine).",
                    summary.join(", "),
                    config.guard.low_disk_alert_gb,
                    config.quarantine.retention_hours
                ));
            }
        }
    }

    // 2. 会话级实时项目环境与临时文件增量提示（零模型 token 消耗）
    if config.session.enabled {
        let live_env_norms: Vec<PathBuf> = ledger
            .envs
            .iter()
            .filter(|e| e.exists)
            .map(|e| normalize_for_match(&e.path))
            .collect();
        let active_env_norms: Vec<PathBuf> = ledger
            .envs
            .iter()
            .filter(|e| e.exists && e.source != EnvSource::PreExisting)
            .map(|e| normalize_for_match(&e.path))
            .collect();
        let live_temp_norms: Vec<PathBuf> = ledger
            .temps
            .iter()
            .filter(|t| t.exists)
            .map(|t| normalize_for_match(&t.path))
            .collect();

        let prev_envs: HashSet<&PathBuf> = ledger
            .notice_state
            .last_notified_env_paths
            .iter()
            .collect();
        let prev_active: HashSet<&PathBuf> = ledger
            .notice_state
            .last_notified_active_envs
            .iter()
            .collect();
        let prev_temps: HashSet<&PathBuf> = ledger
            .notice_state
            .last_notified_temp_paths
            .iter()
            .collect();

        let has_new_env = live_env_norms.iter().any(|p| !prev_envs.contains(p));
        let has_new_active_env = active_env_norms.iter().any(|p| !prev_active.contains(p));
        let has_new_temp = live_temp_norms.iter().any(|p| !prev_temps.contains(p));

        let cur_tmp_bytes = ledger.total_live_temp_bytes();
        let tmp_delta = cur_tmp_bytes.saturating_sub(ledger.notice_state.last_notified_temp_bytes);
        let delta_threshold = config.session.temp_delta_hint_mb * 1024 * 1024;
        let temp_grew_enough = tmp_delta >= delta_threshold && cur_tmp_bytes > 0;

        if has_new_env || has_new_active_env || has_new_temp || temp_grew_enough {
            let ws_label = ledger.primary_workspace_label();
            let mut parts: Vec<String> = Vec::new();

            let active_envs: Vec<_> = ledger
                .envs
                .iter()
                .filter(|e| e.exists && e.source != EnvSource::PreExisting)
                .collect();
            let display_envs: Vec<_> = if !active_envs.is_empty() {
                active_envs
            } else {
                ledger.envs.iter().filter(|e| e.exists).collect()
            };

            if !display_envs.is_empty() {
                let label = if is_zh() {
                    if display_envs
                        .iter()
                        .any(|e| e.source == EnvSource::CreatedInSession)
                    {
                        "新建/活跃环境"
                    } else if display_envs
                        .iter()
                        .any(|e| e.source == EnvSource::ActiveInCmd)
                    {
                        "活跃环境"
                    } else {
                        "项目环境"
                    }
                } else if display_envs
                    .iter()
                    .any(|e| e.source == EnvSource::CreatedInSession)
                {
                    "New/active envs"
                } else if display_envs
                    .iter()
                    .any(|e| e.source == EnvSource::ActiveInCmd)
                {
                    "Active envs"
                } else {
                    "Envs"
                };
                parts.push(format_envs_bullet(label, &display_envs, None));
            }

            let live_temps: Vec<_> = ledger.temps.iter().filter(|t| t.exists).collect();
            if !live_temps.is_empty() {
                let mut sorted_temps = live_temps;
                sorted_temps.sort_by(|a, b| {
                    b.last_seen_at
                        .cmp(&a.last_seen_at)
                        .then_with(|| b.size_bytes.cmp(&a.size_bytes))
                });
                let show_delta =
                    temp_grew_enough && ledger.notice_state.last_notified_temp_bytes > 0;
                parts.push(format_session_temps_bullet(
                    &sorted_temps,
                    cur_tmp_bytes,
                    tmp_delta,
                    show_delta,
                ));
            }

            if !parts.is_empty() {
                user_lines.push(format_notice_card(&ws_label, &parts));
            }

            ledger.notice_state.last_notified_env_paths = live_env_norms;
            ledger.notice_state.last_notified_active_envs = active_env_norms;
            ledger.notice_state.last_notified_temp_paths = live_temp_norms;
            ledger.notice_state.last_notified_temp_bytes = cur_tmp_bytes;
            ledger_changed = true;
        }

        // 单会话临时文件总计跨过告警步长（默认 1 GiB、2 GiB...）时，顺带提醒模型做归档再清理
        if let Some(message) = temp_notice(&mut ledger, config) {
            ledger_changed = true;
            model_msgs.push(message);
        }
    }

    if ledger_changed {
        let _ = store.save(&ledger);
    }

    if user_lines.is_empty() && model_msgs.is_empty() {
        return "{}".to_string();
    }

    let user_md = if user_lines.is_empty() {
        None
    } else {
        Some(user_lines.join("\n\n"))
    };
    emit_inject_step(model_msgs.join("\n"), user_md)
}

fn emit_inject_step(system_message: String, user_markdown: Option<String>) -> String {
    let payload = InjectStepsOutput {
        inject_steps: vec![InjectStep {
            system_message: SystemMessagePayload {
                system_message,
                metadata: user_markdown.map(|md| SystemMessageMetadata { user_markdown: md }),
            },
        }],
    };
    serde_json::to_string(&payload).unwrap_or_else(|_| "{}".to_string())
}

const ENV_INLINE_LIMIT: usize = 2;
const ENV_GROUP_DISPLAY_LIMIT: usize = 4;

fn md_code(raw: &str) -> String {
    let clean: String = raw
        .chars()
        .map(|c| if matches!(c, '\r' | '\n') { ' ' } else { c })
        .collect();
    let mut max_run = 0usize;
    let mut cur_run = 0usize;
    for ch in clean.chars() {
        if ch == '`' {
            cur_run += 1;
            max_run = max_run.max(cur_run);
        } else {
            cur_run = 0;
        }
    }
    let fence = "`".repeat(max_run + 1);
    let pad = clean.starts_with('`')
        || clean.ends_with('`')
        || (clean.starts_with(' ') && clean.ends_with(' ') && !clean.trim().is_empty());
    if pad {
        format!("{fence} {clean} {fence}")
    } else {
        format!("{fence}{clean}{fence}")
    }
}

fn format_notice_card(ws_label: &str, bullets: &[String]) -> String {
    let mut lines = Vec::with_capacity(bullets.len() + 1);
    lines.push(format!("> **DevReaper** · {}", md_code(ws_label)));
    for bullet in bullets {
        lines.push(format!("> - {bullet}"));
    }
    lines.join("\n")
}

fn format_envs_bullet(
    label: &str,
    envs: &[&crate::session::ledger::TrackedEnv],
    unique_bytes: Option<u64>,
) -> String {
    if envs.len() <= ENV_INLINE_LIMIT {
        let items: Vec<String> = envs
            .iter()
            .map(|e| {
                let new_tag = if e.source == EnvSource::CreatedInSession {
                    if is_zh() { "·新建" } else { "·new" }
                } else {
                    ""
                };
                if e.size_bytes > 0 {
                    format!(
                        "{} ({}, {}{})",
                        md_code(&e.name),
                        e.kind.short_label(),
                        format_bytes(e.size_bytes),
                        new_tag
                    )
                } else {
                    format!("{} ({}{})", md_code(&e.name), e.kind.short_label(), new_tag)
                }
            })
            .collect();
        return if is_zh() {
            format!("**{label}**：{}", items.join("、"))
        } else {
            format!("**{label}**: {}", items.join(", "))
        };
    }

    let mut counts: std::collections::HashMap<&'static str, (usize, u64)> =
        std::collections::HashMap::new();
    for e in envs {
        let entry = counts.entry(e.kind.short_label()).or_insert((0, 0));
        entry.0 += 1;
        entry.1 = entry.1.saturating_add(e.size_bytes);
    }

    let mut groups: Vec<(&'static str, usize, u64)> = counts
        .into_iter()
        .map(|(kind, (count, bytes))| (kind, count, bytes))
        .collect();
    groups.sort_by(|a, b| {
        b.1.cmp(&a.1)
            .then_with(|| b.2.cmp(&a.2))
            .then_with(|| a.0.cmp(b.0))
    });

    let shown: Vec<String> = groups
        .iter()
        .take(ENV_GROUP_DISPLAY_LIMIT)
        .map(|(kind, count, _)| format!("{kind} ×{count}"))
        .collect();
    let more_kinds = groups.len().saturating_sub(ENV_GROUP_DISPLAY_LIMIT);

    let count_meta = if let Some(total_bytes) = unique_bytes {
        format!("{} · {}", envs.len(), format_bytes(total_bytes))
    } else {
        envs.len().to_string()
    };

    if is_zh() {
        let suffix = if more_kinds > 0 { " 等" } else { "" };
        format!("**{label}**（{count_meta}）：{}{suffix}", shown.join("、"))
    } else {
        let suffix = if more_kinds > 0 {
            format!(", +{more_kinds} more")
        } else {
            String::new()
        };
        format!("**{label}** ({count_meta}): {}{suffix}", shown.join(", "))
    }
}

fn format_inherited_temps_bullet(inherited_temps: &[(PathBuf, String, u64)]) -> String {
    let count = inherited_temps.len();
    let total_b: u64 = inherited_temps.iter().map(|(_, _, b)| *b).sum();
    let names: Vec<String> = inherited_temps
        .iter()
        .take(2)
        .map(|(_, n, _)| md_code(n))
        .collect();
    if is_zh() {
        let suffix = if count > 2 { " 等" } else { "" };
        format!(
            "**遗留临时项**（{count} 项 · {}）：{}{suffix}",
            format_bytes(total_b),
            names.join("、")
        )
    } else {
        let suffix = if count > 2 {
            format!(", +{} more", count - 2)
        } else {
            String::new()
        };
        let item_word = if count == 1 { "item" } else { "items" };
        format!(
            "**Prior temps** ({count} {item_word} · {}): {}{suffix}",
            format_bytes(total_b),
            names.join(", ")
        )
    }
}

fn format_session_temps_bullet(
    sorted_temps: &[&crate::session::ledger::TrackedTemp],
    cur_tmp_bytes: u64,
    tmp_delta: u64,
    show_delta: bool,
) -> String {
    let count = sorted_temps.len();
    let delta_zh = if show_delta {
        format!("，+{}", format_bytes(tmp_delta))
    } else {
        String::new()
    };
    let delta_en = if show_delta {
        format!(", +{}", format_bytes(tmp_delta))
    } else {
        String::new()
    };

    if count == 1 {
        let t = sorted_temps[0];
        let tag = if t.confidence == AttributionConfidence::Inferred {
            if is_zh() { "新增" } else { "inferred" }
        } else {
            ""
        };
        if show_delta {
            let tag_suffix = if tag.is_empty() {
                String::new()
            } else {
                format!(" ({tag})")
            };
            return if is_zh() {
                format!(
                    "**本会话临时项**（合计 {}{delta_zh}）：{}{tag_suffix}",
                    format_bytes(cur_tmp_bytes),
                    md_code(&t.name)
                )
            } else {
                format!(
                    "**Session temp** (total {}{delta_en}): {}{tag_suffix}",
                    format_bytes(cur_tmp_bytes),
                    md_code(&t.name)
                )
            };
        }
        let meta = if tag.is_empty() {
            format_bytes(t.size_bytes)
        } else {
            format!("{}·{tag}", format_bytes(t.size_bytes))
        };
        return if is_zh() {
            format!("**本会话临时项**：{} ({meta})", md_code(&t.name))
        } else {
            format!("**Session temp**: {} ({meta})", md_code(&t.name))
        };
    }

    let top_items: Vec<String> = sorted_temps
        .iter()
        .take(2)
        .map(|t| {
            let tag = if t.confidence == AttributionConfidence::Inferred {
                if is_zh() { "·新增" } else { "·inferred" }
            } else {
                ""
            };
            format!("{} ({}{})", md_code(&t.name), format_bytes(t.size_bytes), tag)
        })
        .collect();

    if is_zh() {
        let suffix = if count > 2 { " 等" } else { "" };
        format!(
            "**本会话临时项**（{count} 项 · 合计 {}{delta_zh}）：{}{suffix}",
            format_bytes(cur_tmp_bytes),
            top_items.join("、")
        )
    } else {
        let suffix = if count > 2 {
            format!(", +{} more", count - 2)
        } else {
            String::new()
        };
        format!(
            "**Session temp** ({count} items · total {}{delta_en}): {}{suffix}",
            format_bytes(cur_tmp_bytes),
            top_items.join(", ")
        )
    }
}

fn extract_command_line(args: &serde_json::Value) -> Option<String> {
    for key in ["CommandLine", "commandLine", "command", "cmd"] {
        if let Some(s) = args.get(key).and_then(|v| v.as_str()) {
            let trimmed = s.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
    }
    None
}

fn extract_file_path(args: &serde_json::Value) -> Option<String> {
    for key in ["Path", "path", "TargetFile", "targetFile", "file_path", "filePath", "target_file"] {
        if let Some(s) = args.get(key).and_then(|v| v.as_str()) {
            let trimmed = s.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
    }
    None
}

pub(super) fn is_devreaper_internal_path(path: &Path) -> bool {
    let data_dir = normalize_for_match(&Config::data_dir());
    let norm = normalize_for_match(path);
    if norm.starts_with(&data_dir) {
        return true;
    }
    if let Some(name) = path.file_name().and_then(|n| n.to_str())
        && (name.starts_with(".devreaper_") || name.starts_with("devreaper-summary"))
    {
        return true;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn md_code_escapes_backticks_and_newlines() {
        assert_eq!(md_code("tovkor"), "`tovkor`");
        assert_eq!(md_code("a`b"), "``a`b``");
        assert_eq!(md_code("`leading`"), "`` `leading` ``");
        assert_eq!(md_code("line1\nline2\r\nline3"), "`line1 line2  line3`");
    }

    #[test]
    fn format_notice_card_uses_blockquote_and_bullets() {
        let card = format_notice_card(
            "tovkor",
            &[
                "**已有环境**（7）：node ×4、vite ×2、web ×1".to_string(),
                "**遗留临时项**（15 项 · 6.9 MiB）：`tovkor-qa-req1-1Ff7YS`、`tovkor-m2-tts-IUSoXl` 等".to_string(),
            ],
        );
        let lines: Vec<&str> = card.lines().collect();
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[0], "> **DevReaper** · `tovkor`");
        assert!(lines[1].starts_with("> - **已有环境**"));
        assert!(lines[2].starts_with("> - **遗留临时项**"));
    }
}

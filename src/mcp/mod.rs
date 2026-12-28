mod agents;
mod catalog;
mod cleanup;
mod host_scan;
mod live;
mod model_actions;
mod model_scan;
mod ports;
mod quarantine;
mod settings;
mod worktrees;

use catalog::{build_prompt_response, prompt_definitions, tool_definitions};
use host_scan::MonitorScan;
pub(crate) use live::LiveStateReader;
use live::format_live_text_summary;
pub(crate) use ports::open_local_port;
pub(crate) use settings::pick_project_root;

use crate::cleaner::{ArchiveStore, QuarantineStore};
use crate::config::Config;
use crate::domain::CleanPlan;
use crate::i18n::{Lang, resolve_lang, tr, with_lang_override};
use crate::platform::disk::volume_matches;
use crate::platform::resources::ResourceMonitor;
use crate::scanner::SharedCaches;
use crate::scanner::size::SizeCache;
use crate::session::ledger::SessionStore;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::fs;
use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{SyncSender, sync_channel};
use std::sync::{Arc, Mutex};

pub const MONITOR_URI: &str = "ui://devreaper/monitor.html";
pub const MCP_APP_MIME: &str = "text/html;profile=mcp-app";
const EMBEDDED_MONITOR_HTML: &str = include_str!("monitor.html");

fn volume_error() -> Value {
    app_err(tr(
        "磁盘或清理范围已变化，请重新扫描后再确认。",
        "The volume or cleanup scope changed. Rescan and review again.",
    ))
}

fn wrong_volume(args: &Value, path: &Path) -> bool {
    args.get("volume_key")
        .is_some_and(|key| key.as_str().is_none_or(|key| !volume_matches(path, key)))
}

pub struct McpServer {
    session_store: SessionStore,
    quarantine_store: QuarantineStore,
    archive_store: ArchiveStore,
    size_cache: SizeCache,
    shared_caches: Arc<SharedCaches>,
    resources: Arc<Mutex<ResourceMonitor>>,
    monitor_scan: Option<MonitorScan>,
    panel_tools: Option<Vec<Value>>,
    pending_plans: HashMap<String, CleanPlan>,
    pending_stop: Option<(String, crate::scanner::ports::StopPlan)>,
    pending_worktree_clean: Option<worktrees::PendingWorktreeClean>,
    plan_seq: u64,
}

impl McpServer {
    pub fn new(session_store: SessionStore, quarantine_store: QuarantineStore) -> Self {
        Self {
            session_store,
            quarantine_store,
            archive_store: ArchiveStore::default_store(),
            size_cache: SizeCache::default(),
            shared_caches: Arc::new(SharedCaches::default()),
            resources: Arc::default(),
            monitor_scan: None,
            panel_tools: None,
            pending_plans: HashMap::new(),
            pending_stop: None,
            pending_worktree_clean: None,
            plan_seq: 0,
        }
    }

    pub fn with_archive_store(mut self, archive_store: ArchiveStore) -> Self {
        self.archive_store = archive_store;
        self
    }

    pub fn default_server() -> Self {
        Self::new(
            SessionStore::default_store(),
            QuarantineStore::default_store(),
        )
    }

    /// 处理单条 JSON-RPC 2.0 请求行；通知（无 id）返回 None
    pub fn handle_line(&mut self, line: &str) -> Option<String> {
        self.dispatch_line(line, None)
    }

    fn dispatch_line(
        &mut self,
        line: &str,
        opener: Option<&SyncSender<(Value, Value)>>,
    ) -> Option<String> {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            return None;
        }
        let msg: Value = match serde_json::from_str(trimmed) {
            Ok(v) => v,
            Err(e) => {
                return Some(
                    json!({
                        "jsonrpc": "2.0",
                        "id": Value::Null,
                        "error": { "code": -32700, "message": format!("Parse error: {e}") }
                    })
                    .to_string(),
                );
            }
        };

        let id = msg.get("id").cloned();
        let method = msg.get("method").and_then(|v| v.as_str()).unwrap_or("");
        let params = msg.get("params").cloned().unwrap_or_else(|| json!({}));

        // JSON-RPC 通知不返回响应
        let id = id?;

        let response = match method {
            "initialize" => {
                let proto = params
                    .get("protocolVersion")
                    .and_then(|v| v.as_str())
                    .unwrap_or("2025-03-26");
                let mut response = json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "protocolVersion": proto,
                        "capabilities": {
                            "tools": {},
                            "resources": {},
                            "prompts": {}
                        },
                        "serverInfo": {
                            "name": "devreaper",
                            "version": env!("CARGO_PKG_VERSION")
                        }
                    }
                });
                if self.panel_tools.is_some() {
                    response["result"]["capabilities"] = json!({ "tools": {}, "resources": {} });
                    response["result"]["serverInfo"]["name"] = json!("devreaper-panel");
                    response["result"]["serverInfo"]["title"] = json!("DevReaper");
                } else if let Some(msg) = crate::task::agent_guidance(&Config::load()) {
                    response["result"]["instructions"] = msg.into();
                }
                response
            }
            "ping" => json!({ "jsonrpc": "2.0", "id": id, "result": {} }),
            "resources/templates/list" => json!({
                "jsonrpc": "2.0", "id": id, "result": { "resourceTemplates": [] }
            }),
            "resources/list" => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "resources": [
                        {
                            "uri": MONITOR_URI,
                            "name": "DevReaper Monitor",
                            "description": "Real-time per-project environment and temporary directory monitor",
                            "mimeType": MCP_APP_MIME,
                            "_meta": monitor_ui_meta()
                        }
                    ]
                }
            }),
            "resources/read" => {
                let uri = params.get("uri").and_then(|v| v.as_str()).unwrap_or("");
                if uri == MONITOR_URI {
                    let html = load_monitor_html();
                    json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "contents": [
                                {
                                    "uri": MONITOR_URI,
                                    "mimeType": MCP_APP_MIME,
                                    "text": html,
                                    "_meta": monitor_ui_meta()
                                }
                            ]
                        }
                    })
                } else {
                    json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "error": { "code": -32002, "message": format!("Resource not found: {uri}") }
                    })
                }
            }
            "tools/list" => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": { "tools": match &self.panel_tools {
                    Some(tools) => json!(tools),
                    None => tool_definitions(),
                } }
            }),
            "tools/call" => {
                let name = params.get("name").and_then(|v| v.as_str()).unwrap_or("");
                let args = params
                    .get("arguments")
                    .cloned()
                    .unwrap_or_else(|| json!({}));
                let result = if self.panel_tools.as_ref().is_some_and(|tools| {
                    !tools.iter().any(|tool| tool["name"] == name)
                }) {
                    app_err("Unknown panel tool")
                } else if name == "open_local_port"
                    && let Some(opener) = opener
                {
                    if opener.try_send((id.clone(), args)).is_ok() {
                        return None;
                    }
                    app_err(tr(
                        "浏览器正在启动，请稍后再试。",
                        "Browser launch in progress. Try again shortly.",
                    ))
                } else {
                    self.call_tool(name, &args)
                };
                json!({ "jsonrpc": "2.0", "id": id, "result": result })
            }
            "prompts/list" if self.panel_tools.is_none() => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": { "prompts": prompt_definitions() }
            }),
            "prompts/get" if self.panel_tools.is_none() => {
                let name = params.get("name").and_then(|v| v.as_str()).unwrap_or("");
                let args = params
                    .get("arguments")
                    .cloned()
                    .unwrap_or_else(|| json!({}));
                match build_prompt_response(name, &args) {
                    Ok(res) => json!({ "jsonrpc": "2.0", "id": id, "result": res }),
                    Err(msg) => json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "error": { "code": -32602, "message": msg }
                    }),
                }
            }
            _ => json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": { "code": -32601, "message": format!("Method not found: {method}") }
            }),
        };

        Some(response.to_string())
    }

    pub fn call_tool(&mut self, name: &str, args: &Value) -> Value {
        if name == "get_live_state" {
            return self.live_reader().get_live_state(args);
        }
        if name == "pick_project_root" {
            return pick_project_root(args);
        }
        if name == "open_local_port" {
            return open_local_port(args);
        }
        let cfg = Config::load();
        let req_lang = resolve_request_lang(args, &cfg);
        if args.get("volume_key").is_some_and(|k| !k.is_string()) {
            return volume_error();
        }
        // Invalidate before writes, including partially successful batches.
        if matches!(
            name,
            "quarantine_apply"
                | "quarantine_vault"
                | "archive_create"
                | "clean_cache_safe"
                | "quarantine_temp"
                | "purge_temp"
                | "quarantine_env"
                | "purge_env"
                | "clean_cache"
                | "restore_quarantine"
                | "purge_quarantine"
                | "toggle_protect"
                | "set_language"
                | "update_config"
                | "manage_project_root"
                | "clean_worktrees"
        ) {
            self.monitor_scan = None;
        }
        with_lang_override(req_lang, || match name {
            "open_monitor" => {
                let ws_filter = args
                    .get("workspace")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.trim().is_empty())
                    .map(PathBuf::from);
                let options = live::LiveOptions {
                    include_sessions: true,
                    fresh: true,
                    ..Default::default()
                };
                let live = self.live_reader().build(cfg, ws_filter.as_deref(), options);
                let summary = format_live_text_summary(&live);
                json!({
                    "content": [{ "type": "text", "text": summary }],
                    "structuredContent": live
                })
            }
            // Model-visible MCP tools (usable directly by Claude Code, Cursor, Codex, OpenCode, Antigravity)
            "check_budget" => self.tool_model_check_budget(args),
            "scan_host" => self.tool_model_scan_host(args),
            "env_advise" => self.tool_model_env_advise(args),
            "preview_clean" => self.tool_model_preview_clean(args),
            "quarantine_apply" => self.tool_model_quarantine_apply(args),
            "quarantine_vault" => self.tool_model_quarantine_vault(args),
            "archive_search" => self.tool_model_archive_search(args),
            "archive_create" => self.tool_model_archive_create(args),
            "clean_cache_safe" => self.tool_model_clean_cache_safe(args),
            "list_ports" => self.tool_model_list_ports(args),
            "list_worktrees" => self.tool_model_list_worktrees(args),
            "inspect_storage" => self.tool_model_inspect_storage(args),
            // App-only UI RPCs
            "stop_project_port" => self.tool_stop_project_port(args).unwrap_or_else(|e| app_err(&e)),
            "get_host_scan" => {
                if args.get("prefer_snapshot") == Some(&Value::Bool(true))
                    && let Some(previous) = &self.monitor_scan
                    && let Some(response) = previous.preview(&cfg, req_lang)
                {
                    return response;
                }
                self.tool_get_host_scan(cfg, req_lang)
            }
            "quarantine_temp" => self.tool_quarantine_temp(args),
            "purge_temp" => self.tool_purge_temp(args),
            "quarantine_env" => self.tool_quarantine_env(args),
            "purge_env" => self.tool_purge_env(args),
            "clean_cache" => self.tool_clean_cache(args),
            "restore_quarantine" => self.tool_restore_quarantine(args),
            "purge_quarantine" => self.tool_purge_quarantine(args),
            "toggle_protect" => self.tool_toggle_protect(args),
            "reveal_path" => self.tool_reveal_path(args),
            "toggle_guard" => self.tool_toggle_guard(args),
            "set_language" => self.tool_set_language(args),
            "update_config" => self.tool_update_config(args),
            "manage_project_root" => self.tool_manage_project_root(args),
            "install_agent_skill" => self.tool_install_agent_skill(args),
            "setup_agent" => self.tool_setup_agent(args),
            "get_skill_markdown" => self.tool_get_skill_markdown(),
            "get_worktrees" => self.tool_get_worktrees(args),
            "clean_worktrees" => self.tool_clean_worktrees(args),
            "get_heavy_storage" => self.tool_get_heavy_storage(args),
            _ => json!({
                "isError": true,
                "content": [{ "type": "text", "text": format!("Unknown tool: {name}") }]
            }),
        })
    }
}

fn resolve_request_lang(args: &Value, cfg: &Config) -> Lang {
    if let Some(raw) = args.get("locale").and_then(|v| v.as_str()) {
        let trimmed = raw.trim();
        if !trimmed.is_empty() && !trimmed.eq_ignore_ascii_case("auto") {
            return Lang::parse(trimmed).unwrap_or(Lang::En);
        }
    }
    resolve_lang(None, &cfg.language)
}

fn monitor_ui_meta() -> Value {
    json!({
        "ui": {
            "prefersBorder": false,
            "permissions": {
                "clipboardWrite": {}
            }
        }
    })
}

fn app_err(msg: &str) -> Value {
    json!({
        "isError": true,
        "content": [{ "type": "text", "text": msg }],
        "structuredContent": { "ok": false, "message": msg }
    })
}

pub fn load_monitor_html() -> String {
    if let Ok(override_path) = std::env::var("DEVREAPER_APP_HTML")
        && let Ok(raw) = fs::read_to_string(override_path)
    {
        return raw;
    }
    EMBEDDED_MONITOR_HTML.to_string()
}

/// 运行 stdio JSON-RPC 2.0 MCP 服务器（直到 stdin EOF）
pub fn run_stdio_server() -> Result<(), String> {
    serve_stdio(McpServer::default_server())
}

pub(crate) fn run_panel_server() -> Result<(), String> {
    let mut server = McpServer::default_server();
    server.panel_tools = Some(catalog::panel_tools());
    serve_stdio(server)
}

fn write_stdio(response: &str) -> Result<(), String> {
    let mut out = io::stdout().lock();
    writeln!(out, "{response}").map_err(|e| format!("MCP stdout write error: {e}"))?;
    out.flush()
        .map_err(|e| format!("MCP stdout flush error: {e}"))
}

fn serve_stdio(mut server: McpServer) -> Result<(), String> {
    // A desktop opener can block. Only this stateless action may reply out of order.
    let (tx, rx) = sync_channel::<(Value, Value)>(1);
    let worker = std::thread::spawn(move || -> Result<(), String> {
        for (id, args) in rx {
            let result = open_local_port(&args);
            write_stdio(&json!({"jsonrpc":"2.0","id":id,"result":result}).to_string())?;
        }
        Ok(())
    });
    for line in io::stdin().lock().lines().map_while(Result::ok) {
        if let Some(resp) = server.dispatch_line(&line, Some(&tx)) {
            write_stdio(&resp)?;
        }
    }
    drop(tx);
    worker
        .join()
        .map_err(|_| "Browser worker failed".to_owned())?
}

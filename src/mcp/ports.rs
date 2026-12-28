use super::{McpServer, app_err, resolve_request_lang};
use crate::config::Config;
use crate::i18n::{is_zh, tr, with_lang_override};
use crate::scanner::ports::{OpenTarget, StopPlan};
use serde_json::{Value, json};

pub(crate) fn open_local_port(args: &Value) -> Value {
    with_lang_override(resolve_request_lang(args, &Config::load()), || {
        if !args["port"]
            .as_u64()
            .is_some_and(|p| (1..=65535).contains(&p))
        {
            return app_err(tr("端口参数无效。", "Invalid port number."));
        }
        let Ok(target) = serde_json::from_value::<OpenTarget>(args.clone()) else {
            return app_err(tr(
                "无法确认监听进程，请刷新后重试。",
                "Cannot verify the listener. Refresh and try again.",
            ));
        };
        let url = match target.verified_url() {
            Ok(url) => url,
            Err(err) => return app_err(&err),
        };
        match crate::platform::open_url_in_browser(&url) {
            Ok(()) => {
                let msg = if is_zh() {
                    format!("已请求浏览器打开 {url}")
                } else {
                    format!("Requested browser launch for {url}")
                };
                json!({
                    "content": [{ "type": "text", "text": msg }],
                    "structuredContent": { "ok": true, "url": url, "message": msg }
                })
            }
            Err(err) if err.kind() == std::io::ErrorKind::TimedOut => app_err(&err.to_string()),
            Err(err) => {
                // A service can disappear while the OS tries to open it.
                if let Err(changed) = target.verified_url() {
                    return app_err(&changed);
                }
                let msg = if is_zh() {
                    format!("无法自动打开浏览器：{err}")
                } else {
                    format!("Could not open browser: {err}")
                };
                json!({
                    "content": [{ "type": "text", "text": msg }],
                    "structuredContent": {
                        "ok": false,
                        "url": url,
                        "fallback_host": true,
                        "message": msg
                    }
                })
            }
        }
    })
}

impl McpServer {
    pub(super) fn tool_model_list_ports(&mut self, args: &Value) -> Value {
        let workspace = match args
            .get("workspace")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(raw) => {
                let path = crate::config::expand_tilde(raw);
                if !path.is_dir() {
                    return app_err(&format!("Invalid workspace directory: {raw}"));
                }
                match path.canonicalize() {
                    Ok(canon) => Some(canon),
                    Err(err) => return app_err(&format!("{raw}: {err}")),
                }
            }
            None => None,
        };
        let port_filter = match args.get("port") {
            None | Some(Value::Null) => None,
            Some(v) => match v.as_u64().and_then(|p| u16::try_from(p).ok()).filter(|&p| p > 0) {
                Some(p) => Some(p),
                None => return app_err("Invalid port number (expected integer 1..=65535)."),
            },
        };
        let limit = args
            .get("limit")
            .and_then(|v| v.as_u64())
            .unwrap_or(50)
            .clamp(1, 100) as usize;

        let mut rows = match crate::scanner::ports::list() {
            Ok(rows) => rows,
            Err(err) => return app_err(&err),
        };
        rows.retain(|row| {
            port_filter.is_none_or(|p| p == row.port)
                && workspace.as_ref().is_none_or(|root| {
                    row.cwd.as_deref().is_some_and(|path| {
                        crate::platform::path_is_inside(std::path::Path::new(path), root)
                    })
                })
        });

        let mut per_project_ports: std::collections::BTreeMap<String, Vec<u16>> =
            std::collections::BTreeMap::new();
        for row in &rows {
            if let Some(proj) = &row.project {
                let entry = per_project_ports.entry(proj.clone()).or_default();
                if !entry.contains(&row.port) {
                    entry.push(row.port);
                }
            }
        }
        let duplicate_projects: Vec<Value> = per_project_ports
            .iter()
            .filter(|(_, ports)| ports.len() > 1)
            .map(|(proj, ports)| {
                json!({
                    "project": crate::config::shorten_home(std::path::Path::new(proj)),
                    "ports": ports,
                    "count": ports.len()
                })
            })
            .collect();

        let total_count = rows.len();
        let listeners: Vec<Value> = rows
            .iter()
            .take(limit)
            .map(|r| {
                json!({
                    "port": r.port,
                    "pid": r.pid,
                    "addresses": r.addresses,
                    "process": r.process,
                    "cwd": r.cwd.as_deref().map(|p| crate::config::shorten_home(std::path::Path::new(p))),
                    "project": r.project.as_deref().map(|p| crate::config::shorten_home(std::path::Path::new(p)))
                })
            })
            .collect();

        let text = if rows.is_empty() {
            "No matching local TCP listeners found.".to_string()
        } else {
            let lines: Vec<String> = rows
                .iter()
                .take(15)
                .map(|r| {
                    let pid = r.pid.map(|p| p.to_string()).unwrap_or_else(|| "?".into());
                    format!("- {} (PID {pid}, {}) in {}", r.endpoints(), r.process_label(), r.directory())
                })
                .collect();
            let dup_note = if duplicate_projects.is_empty() {
                String::new()
            } else {
                format!(
                    "\nProjects with multiple listening ports: {}",
                    duplicate_projects.len()
                )
            };
            format!(
                "Found {total_count} local TCP listener(s):\n{}{dup_note}",
                lines.join("\n")
            )
        };

        json!({
            "content": [{ "type": "text", "text": text }],
            "structuredContent": {
                "total_count": total_count,
                "truncated": total_count > limit,
                "duplicate_projects": duplicate_projects,
                "listeners": listeners
            }
        })
    }

    pub(super) fn tool_stop_project_port(&mut self, args: &Value) -> Result<Value, String> {
        let invalid = || {
            tr(
                "停止请求无效或已过期，请重新选择进程。",
                "Invalid or expired stop request. Select the process again.",
            )
            .to_owned()
        };
        let pid = args["pid"]
            .as_u64()
            .and_then(|v| u32::try_from(v).ok())
            .filter(|v| (2..=i32::MAX as u32).contains(v))
            .ok_or_else(invalid)?;
        let port = args["port"]
            .as_u64()
            .and_then(|v| u16::try_from(v).ok())
            .filter(|v| *v > 0)
            .ok_or_else(invalid)?;
        let started_at = args["started_at"]
            .as_u64()
            .filter(|v| *v > 0)
            .ok_or_else(invalid)?;
        let data = match args["action"].as_str() {
            Some("preview") => {
                self.pending_stop = None;
                let plan = StopPlan::preview(pid, port, started_at)?;
                self.plan_seq = self.plan_seq.wrapping_add(1);
                let id = format!(
                    "stop-{}-{}",
                    chrono::Utc::now().timestamp_micros(),
                    self.plan_seq
                );
                let preview = json!({
                    "confirmation_id": id, "listener": plan.listener,
                    "ports": plan.ports(), "shared_ports": plan.shared_ports
                });
                self.pending_stop = Some((id, plan));
                preview
            }
            Some("confirm") => {
                // One outstanding confirmation per server. Consume it before
                // revalidation so double-clicks and stale tabs cannot replay it.
                let (id, plan) = self.pending_stop.take().ok_or_else(invalid)?;
                if args["confirmation_id"] != id
                    || plan.listener.pid != Some(pid)
                    || plan.listener.port != port
                    || plan.listener.stop_started_at != Some(started_at)
                {
                    return Err(invalid());
                }
                json!({"ok": true, "message": plan.confirm()?})
            }
            _ => return Err(invalid()),
        };
        Ok(json!({"content": [], "structuredContent": data}))
    }
}

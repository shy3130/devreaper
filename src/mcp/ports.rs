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

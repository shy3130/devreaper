use super::McpServer;
use crate::i18n::tr;
use crate::scanner::ports::StopPlan;
use serde_json::{Value, json};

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

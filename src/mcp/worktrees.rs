use super::{McpServer, app_err};
use crate::config::Config;
use crate::domain::format_bytes;
use crate::i18n::{is_zh, tr};
use crate::scanner::storage::{StorageScanOptions, scan_heavy_storage};
use crate::scanner::worktrees::{
    WorktreeCleanPlan, WorktreeScanOptions, execute_worktree_clean, plan_worktree_clean,
    scan_worktrees,
};
use serde_json::{Value, json};
use std::time::{Duration, Instant};

pub(super) struct PendingWorktreeClean {
    pub(super) id: String,
    pub(super) created: Instant,
    pub(super) plan: WorktreeCleanPlan,
}

impl McpServer {
    pub(super) fn tool_get_worktrees(&mut self, args: &Value) -> Value {
        let cfg = Config::load();
        let stale_days = args
            .get("stale_days")
            .and_then(|v| v.as_u64())
            .unwrap_or(14)
            .clamp(1, 365);
        let report = scan_worktrees(
            &cfg,
            &WorktreeScanOptions {
                workspace: None,
                extra_roots: Vec::new(),
                scan_home_wide: true,
                stale_days,
                check_open_files: true,
            },
        );
        json!({
            "content": [],
            "structuredContent": report
        })
    }

    pub(super) fn tool_clean_worktrees(&mut self, args: &Value) -> Value {
        let cfg = Config::load();
        match args.get("action").and_then(|v| v.as_str()) {
            Some("preview") => {
                self.pending_worktree_clean = None;
                let only: Vec<String> = args
                    .get("only")
                    .and_then(|v| v.as_array())
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|x| x.as_str().map(str::to_string))
                            .collect()
                    })
                    .unwrap_or_default();
                let report = scan_worktrees(&cfg, &WorktreeScanOptions::default());
                let plan = plan_worktree_clean(&report, &only, 0);
                self.plan_seq = self.plan_seq.wrapping_add(1);
                let id = format!(
                    "wtclean-{}-{}",
                    chrono::Utc::now().timestamp_micros(),
                    self.plan_seq
                );
                let payload = json!({
                    "confirmation_id": id,
                    "plan": plan
                });
                self.pending_worktree_clean = Some(PendingWorktreeClean {
                    id,
                    created: Instant::now(),
                    plan,
                });
                json!({
                    "content": [],
                    "structuredContent": payload
                })
            }
            Some("confirm") => {
                let Some(pending) = self.pending_worktree_clean.take() else {
                    return app_err(tr(
                        "清理预览已失效，请重新预览。",
                        "Cleanup preview expired. Preview again.",
                    ));
                };
                if pending.created.elapsed() > Duration::from_secs(60)
                    || args.get("confirmation_id").and_then(|v| v.as_str()) != Some(&pending.id)
                {
                    return app_err(tr(
                        "清理确认已过期或不匹配，请重新预览。",
                        "Confirmation expired or did not match. Preview again.",
                    ));
                }
                let outcome = execute_worktree_clean(&pending.plan, &cfg);
                let msg = if is_zh() {
                    format!(
                        "已完成 Worktree 清理：移除 {} 个 · 修剪元数据 {} 个 · 跳过 {} 个 · 释放 {}",
                        outcome.removed_count,
                        outcome.pruned_count,
                        outcome.skipped_runtime,
                        format_bytes(outcome.reclaimed_bytes)
                    )
                } else {
                    format!(
                        "Worktree cleanup done: {} removed, {} pruned, {} skipped, {} reclaimed",
                        outcome.removed_count,
                        outcome.pruned_count,
                        outcome.skipped_runtime,
                        format_bytes(outcome.reclaimed_bytes)
                    )
                };
                let mut structured = serde_json::to_value(&outcome).unwrap_or_else(|_| json!({}));
                if let Some(obj) = structured.as_object_mut() {
                    obj.insert("message".to_string(), json!(msg));
                }
                json!({
                    "content": [{ "type": "text", "text": msg }],
                    "structuredContent": structured
                })
            }
            _ => app_err(tr("无效的 Worktree 清理操作。", "Invalid worktree cleanup action.")),
        }
    }

    pub(super) fn tool_get_heavy_storage(&mut self, args: &Value) -> Value {
        let min_mb = args
            .get("min_mb")
            .and_then(|v| v.as_u64())
            .unwrap_or(10)
            .min(102_400);
        let include_docker = args
            .get("include_docker")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let report = scan_heavy_storage(StorageScanOptions {
            min_bytes: min_mb.saturating_mul(1024 * 1024),
            include_docker,
            top_items_limit: 5,
        });
        json!({
            "content": [],
            "structuredContent": report
        })
    }
}

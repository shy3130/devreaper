use super::{McpServer, app_err, volume_error, wrong_volume};
use crate::domain::format_bytes;
use crate::i18n::{is_zh, tr};
use serde_json::{Value, json};
use std::collections::HashMap;

impl McpServer {
    pub(super) fn tool_restore_quarantine(&mut self, args: &Value) -> Value {
        if let Some(items) = args.get("items") {
            let invalid = || {
                app_err(tr(
                    "请选择要还原的隔离项并确认所在磁盘。",
                    "Select the items to restore and confirm their volumes.",
                ))
            };
            let Some(items) = items.as_array() else {
                return invalid();
            };
            if items.is_empty() || args.get("id").is_some() || args.get("volume_key").is_some() {
                return invalid();
            }
            let rename_on_conflict = args
                .get("rename_on_conflict")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let mut selected = HashMap::new();
            for item in items {
                let (Some(id), Some(volume)) = (item["id"].as_str(), item["volume_key"].as_str())
                else {
                    return invalid();
                };
                if id.is_empty() || volume.is_empty() || selected.insert(id, volume).is_some() {
                    return invalid();
                }
            }
            let sum = match self
                .quarantine_store
                .restore_selected_with_options(&selected, true, rename_on_conflict)
            {
                Ok(sum) => sum,
                Err(e) => return app_err(&e),
            };
            let count = sum.restored_count;
            let size = format_bytes(sum.restored_bytes);
            let skipped = sum.errors.len();
            let mut msg = if is_zh() {
                format!("已还原 {count} 项（{size}）")
            } else {
                format!("Restored {count} item(s) ({size})")
            };
            if skipped > 0 {
                msg.push_str(&if is_zh() {
                    format!("，{skipped} 项未还原，请检查原路径和磁盘连接。")
                } else {
                    format!(". {skipped} not restored. Check the paths and drives.")
                });
            }
            return json!({
                "content": [{ "type": "text", "text": msg }],
                "structuredContent": {
                    "ok": skipped == 0, "message": msg, "restored_count": count,
                    "restored_bytes": sum.restored_bytes, "errors": sum.errors,
                }
            });
        }
        let Some(id_prefix) = args.get("id").and_then(|v| v.as_str()) else {
            return app_err(tr("缺少 id 参数", "Missing required parameter: id"));
        };
        let item = match self.quarantine_store.resolve_item(id_prefix) {
            Ok(item) => item,
            Err(e) => return app_err(&e),
        };
        if wrong_volume(args, &item.payload_path) {
            return volume_error();
        }
        let rename_on_conflict = args
            .get("rename_on_conflict")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        match self.quarantine_store.restore_item_with_options(
            &item.id,
            true,
            args["volume_key"].as_str(),
            rename_on_conflict,
        ) {
            Ok(restored) => {
                let same_place = restored.original_path == item.original_path;
                let msg = if is_zh() {
                    if same_place {
                        format!("已原路还原 {} ({})", restored.name, format_bytes(restored.size_bytes))
                    } else {
                        format!(
                            "原路径已占用，已改名还原到 {} ({})",
                            restored.original_path.display(),
                            format_bytes(restored.size_bytes)
                        )
                    }
                } else if same_place {
                    format!("Restored {} ({}) to original path", restored.name, format_bytes(restored.size_bytes))
                } else {
                    format!(
                        "Original path occupied; restored as {} ({})",
                        restored.original_path.display(),
                        format_bytes(restored.size_bytes)
                    )
                };
                json!({
                    "content": [{ "type": "text", "text": msg }],
                    "structuredContent": { "ok": true, "message": msg }
                })
            }
            Err(e) => app_err(&e),
        }
    }

    pub(super) fn tool_purge_quarantine(&mut self, args: &Value) -> Value {
        let confirm_permanent = args
            .get("confirm_permanent")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        if !confirm_permanent {
            return app_err(tr(
                "需要二次确认后才能永久释放隔离仓内容",
                "Double confirmation is required before permanently purging quarantined items",
            ));
        }

        let purge_all = args.get("all").and_then(|v| v.as_bool()).unwrap_or(false);
        if purge_all {
            let Ok(ids) = serde_json::from_value::<Vec<String>>(args["expected_ids"].clone())
            else {
                return app_err(tr(
                    "请刷新隔离仓，核对清单后再清空。",
                    "Refresh quarantine and confirm the item list before purging.",
                ));
            };
            if args.get("id").is_some() || ids.is_empty() {
                return app_err(tr("请确认要清空的隔离项", "Confirm the items to purge"));
            }
            let summary = self.quarantine_store.purge_confirmed_on_volume(
                &ids,
                true,
                args["volume_key"].as_str(),
            );
            if summary.purged_count == 0 && !summary.errors.is_empty() {
                return app_err(&summary.errors.join("; "));
            }
            let mut msg = if is_zh() {
                format!(
                    "已永久删除 {} 项（释放 {}）",
                    summary.purged_count,
                    format_bytes(summary.freed_bytes)
                )
            } else {
                format!(
                    "Permanently purged {} quarantined item(s) (freed {})",
                    summary.purged_count,
                    format_bytes(summary.freed_bytes)
                )
            };
            if !summary.errors.is_empty() {
                msg.push_str(&format!(
                    " · {} {}",
                    tr("未删除", "Failed"),
                    summary.errors.len()
                ));
            }
            return json!({
                "content": [{ "type": "text", "text": msg }],
                "structuredContent": {
                    "ok": summary.errors.is_empty(),
                    "purged_count": summary.purged_count,
                    "freed_bytes": summary.freed_bytes,
                    "errors": summary.errors,
                    "message": msg
                }
            });
        }

        let Some(id_prefix) = args.get("id").and_then(|v| v.as_str()) else {
            return app_err(tr("缺少 id 参数", "Missing required parameter: id"));
        };
        let item = match self.quarantine_store.resolve_item(id_prefix) {
            Ok(item) => item,
            Err(e) => return app_err(&e),
        };
        if wrong_volume(args, &item.payload_path) {
            return volume_error();
        }

        let reason = tr(
            "监控面板二次确认后立即永久释放",
            "Permanently purged from Monitor after double confirmation",
        );
        match self.quarantine_store.purge_one(&item.id, reason, true) {
            Ok(bytes) => {
                let msg = if is_zh() {
                    format!(
                        "已永久释放隔离项 {}（释放 {}）",
                        item.name,
                        format_bytes(bytes)
                    )
                } else {
                    format!(
                        "Permanently purged {} (freed {})",
                        item.name,
                        format_bytes(bytes)
                    )
                };
                json!({
                    "content": [{ "type": "text", "text": msg }],
                    "structuredContent": {
                        "ok": true,
                        "purged_count": 1,
                        "freed_bytes": bytes,
                        "message": msg
                    }
                })
            }
            Err(e) => app_err(&e),
        }
    }
}

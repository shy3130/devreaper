use super::{McpServer, app_err};
use crate::cleaner::{
    ArchiveCreateOptions, plan_from_archived_sources, plan_from_envs,
    plan_from_tmp_entries,
};
use crate::config::{Config, expand_tilde, shorten_home};
use crate::domain::{AuditAction, CleanMode, CleanPlan, format_bytes};
use crate::scanner::dev_cache::{resolve_cache, scan_dev_caches_cached};
use crate::scanner::{ScanOptions, run_full_scan_cached};
use chrono::Utc;
use serde_json::{Value, json};
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;

impl McpServer {
    fn stash_preview_plan(&mut self, mut plan: CleanPlan) -> String {
        plan.mode = CleanMode::Quarantine;
        self.plan_seq = self.plan_seq.wrapping_add(1);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let stack_mark = 0u8;
        let mix = |salt: u64| -> u64 {
            let mut h = DefaultHasher::new();
            nanos.hash(&mut h);
            std::process::id().hash(&mut h);
            self.plan_seq.hash(&mut h);
            (&stack_mark as *const u8 as usize).hash(&mut h);
            salt.hash(&mut h);
            h.finish()
        };
        let token = format!("{:016x}{:016x}", mix(0xa5a5_5a5a), mix(0x5a5a_a5a5));
        while self.pending_plans.len() >= 16 {
            let Some(oldest) = self.plan_order.pop_front() else {
                self.pending_plans.clear();
                break;
            };
            self.pending_plans.remove(&oldest);
        }
        self.plan_order.push_back(token.clone());
        self.pending_plans.insert(token.clone(), plan);
        token
    }

    pub(super) fn tool_model_preview_clean(&mut self, args: &Value) -> Value {
        let cfg = Config::load();
        let target = args
            .get("target")
            .and_then(|v| v.as_str())
            .unwrap_or("tmp")
            .trim()
            .to_ascii_lowercase();
        let only: Vec<String> = args
            .get("only")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|x| x.as_str().map(|s| s.trim().to_ascii_lowercase()))
                    .filter(|s| !s.is_empty())
                    .collect()
            })
            .unwrap_or_default();
        let status_raw = args
            .get("status")
            .and_then(|v| v.as_str())
            .unwrap_or("orphan,stale,rebuildable");

        let plan = match target.as_str() {
            "tmp" => {
                let report = run_full_scan_cached(
                    &cfg,
                    ScanOptions {
                        scan_runtimes: false,
                        scan_envs: false,
                        scan_tmp: true,
                        scan_caches: false,
                        check_open_files: true,
                    },
                    Some(&self.shared_caches),
                    |_| {},
                );
                let entries: Vec<_> = report
                    .tmp_groups
                    .iter()
                    .flat_map(|g| g.entries.iter())
                    .filter(|e| {
                        if only.is_empty() {
                            return true;
                        }
                        let name_l = e.name.to_ascii_lowercase();
                        let gk_l = e.group_key.to_ascii_lowercase();
                        let path_l = e.path.to_string_lossy().to_ascii_lowercase();
                        only.iter().any(|pat| {
                            name_l.contains(pat) || gk_l.contains(pat) || path_l.contains(pat)
                        })
                    })
                    .collect();
                plan_from_tmp_entries(&entries, CleanMode::Quarantine, !only.is_empty(), &cfg)
            }
            "envs" => {
                let report = run_full_scan_cached(
                    &cfg,
                    ScanOptions {
                        scan_runtimes: false,
                        scan_envs: true,
                        scan_tmp: false,
                        scan_caches: false,
                        check_open_files: true,
                    },
                    Some(&self.shared_caches),
                    |_| {},
                );
                let envs: Vec<_> = report
                    .envs
                    .iter()
                    .filter(|e| {
                        if !e.status.selected_by(status_raw) {
                            return false;
                        }
                        if only.is_empty() {
                            return true;
                        }
                        let name_l = e.name.to_ascii_lowercase();
                        let path_l = e.path.to_string_lossy().to_ascii_lowercase();
                        only.iter()
                            .any(|pat| name_l.contains(pat) || path_l.contains(pat))
                    })
                    .collect();
                plan_from_envs(&envs, CleanMode::Quarantine, true, &cfg)
            }
            other => {
                return app_err(&format!(
                    "Unsupported target `{other}`; expected `tmp` or `envs`"
                ));
            }
        };

        let total_bytes = plan.total_reclaim_bytes();
        let item_count = plan.items.len();
        let skipped_count = plan.skipped.len();
        let top_items: Vec<Value> = plan
            .items
            .iter()
            .take(20)
            .map(|i| {
                json!({
                    "name": i.name,
                    "path": shorten_home(&i.path),
                    "size_bytes": i.size_bytes,
                    "reason": i.reason
                })
            })
            .collect();

        if item_count == 0 {
            return json!({
                "content": [{
                    "type": "text",
                    "text": format!("Dry-run preview ({target}): 0 cleanable items ({skipped_count} skipped by safety rules).")
                }],
                "structuredContent": {
                    "ok": true,
                    "dry_run": true,
                    "item_count": 0,
                    "total_bytes": 0,
                    "skipped_count": skipped_count,
                    "confirm_token": Value::Null,
                    "items": []
                }
            });
        }

        let token = self.stash_preview_plan(plan);
        let rh = cfg.quarantine.retention_hours;
        let text = format!(
            "Dry-run preview ({target}): {item_count} item(s), {} total -> {rh}h reversible Quarantine ({skipped_count} skipped). Present this summary to the user, and ONLY after explicit confirmation call `quarantine_apply` with confirm_token=\"{token}\".",
            format_bytes(total_bytes)
        );
        json!({
            "content": [{ "type": "text", "text": text }],
            "structuredContent": {
                "ok": true,
                "dry_run": true,
                "mode": "quarantine",
                "retention_hours": rh,
                "item_count": item_count,
                "total_bytes": total_bytes,
                "skipped_count": skipped_count,
                "confirm_token": token,
                "items": top_items
            }
        })
    }

    pub(super) fn tool_model_quarantine_apply(&mut self, args: &Value) -> Value {
        let Some(token) = args
            .get("confirm_token")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            return app_err(
                "Missing confirm_token. Run `preview_clean` or `archive_create(preview_reap=true)` first and obtain user confirmation.",
            );
        };
        let Some(mut plan) = self.pending_plans.remove(token) else {
            return app_err(
                "Invalid or already-consumed confirm_token. Run `preview_clean` again to inspect fresh targets.",
            );
        };
        // 安全硬约束：模型通过 MCP 只能移入可撤回隔离仓，绝不允许永久删除
        plan.mode = CleanMode::Quarantine;
        let cfg = Config::load();
        let outcome = crate::cleaner::executor::execute_on_volume_in_store(
            &plan,
            AuditAction::ManualClean,
            &cfg,
            60,
            true,
            None,
            Some(self.quarantine_store.clone()),
            false,
        );
        let rh = cfg.quarantine.retention_hours;
        let skip_reasons: Vec<String> = outcome
            .skipped_details
            .iter()
            .map(|s| format!("{}: {}", s.path.display(), s.reason))
            .collect();
        let mut text = format!(
            "Quarantined {} item(s) ({}) into {rh}h reversible Quarantine (skipped: {}, failed: {}). Undo anytime via `quarantine_vault(action=\"restore\")`.",
            outcome.succeeded,
            format_bytes(outcome.quarantined_bytes),
            outcome.skipped_runtime,
            outcome.failed
        );
        if outcome.succeeded == 0 && !skip_reasons.is_empty() {
            text.push_str(&format!(
                " None cleaned; skipped/not moved: {}. Retry after recently written files settle.",
                skip_reasons.join("; ")
            ));
        }
        json!({
            "content": [{ "type": "text", "text": text }],
            "structuredContent": {
                "ok": outcome.failed == 0 && outcome.succeeded > 0,
                "succeeded": outcome.succeeded,
                "failed": outcome.failed,
                "skipped_runtime": outcome.skipped_runtime,
                "skipped_details": outcome.skipped_details.iter().map(|s| json!({"path": s.path.display().to_string(), "reason": s.reason})).collect::<Vec<_>>(),
                "quarantined_bytes": outcome.quarantined_bytes,
                "errors": outcome.errors
            }
        })
    }

    pub(super) fn tool_model_quarantine_vault(&mut self, args: &Value) -> Value {
        let action = args
            .get("action")
            .and_then(|v| v.as_str())
            .unwrap_or("list")
            .trim()
            .to_ascii_lowercase();
        match action.as_str() {
            "list" => {
                let items = self.quarantine_store.list_items();
                let total_bytes: u64 = items.iter().map(|i| i.size_bytes).sum();
                let list: Vec<Value> = items
                    .iter()
                    .take(30)
                    .map(|i| {
                        json!({
                            "id": i.id,
                            "name": i.name,
                            "original_path": shorten_home(&i.original_path),
                            "size_bytes": i.size_bytes,
                            "expires_at": i.expires_at.to_rfc3339()
                        })
                    })
                    .collect();
                let text = format!(
                    "Quarantine vault: {} item(s), {} total (all restorable).",
                    items.len(),
                    format_bytes(total_bytes)
                );
                json!({
                    "content": [{ "type": "text", "text": text }],
                    "structuredContent": {
                        "count": items.len(),
                        "total_bytes": total_bytes,
                        "items": list
                    }
                })
            }
            "restore" => {
                let restore_all = args.get("all").and_then(|v| v.as_bool()).unwrap_or(false);
                if restore_all {
                    let sum = self.quarantine_store.restore_all(true);
                    let text = format!(
                        "Restored {} item(s) ({}), failed: {}.",
                        sum.restored_count,
                        format_bytes(sum.restored_bytes),
                        sum.errors.len()
                    );
                    json!({
                        "content": [{ "type": "text", "text": text }],
                        "structuredContent": {
                            "ok": sum.errors.is_empty(),
                            "restored_count": sum.restored_count,
                            "restored_bytes": sum.restored_bytes,
                            "errors": sum.errors
                        }
                    })
                } else if let Some(id) = args
                    .get("id")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    let resolved_id = match self.quarantine_store.resolve_item(id) {
                        Ok(item) => item.id,
                        Err(e) => return app_err(&e),
                    };
                    match self.quarantine_store.restore_item(&resolved_id, true) {
                        Ok(item) => {
                            let text = format!(
                                "Restored `{}` ({}) back to {}.",
                                item.name,
                                format_bytes(item.size_bytes),
                                item.original_path.display()
                            );
                            json!({
                                "content": [{ "type": "text", "text": text }],
                                "structuredContent": {
                                    "ok": true,
                                    "id": item.id,
                                    "original_path": item.original_path.display().to_string(),
                                    "size_bytes": item.size_bytes
                                }
                            })
                        }
                        Err(e) => app_err(&e),
                    }
                } else {
                    app_err("Provide `id` or set `all: true` when action is `restore`.")
                }
            }
            other => app_err(&format!(
                "Invalid action `{other}`; expected `list` or `restore`."
            )),
        }
    }

    pub(super) fn tool_model_archive_search(&mut self, args: &Value) -> Value {
        if let Some(id) = args
            .get("id")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return match self.archive_store.load_archive(id) {
                Ok((manifest, md)) => {
                    let clipped_md: String = md.chars().take(12_000).collect();
                    json!({
                        "content": [{ "type": "text", "text": clipped_md }],
                        "structuredContent": {
                            "manifest": manifest,
                            "archive_md": clipped_md
                        }
                    })
                }
                Err(e) => app_err(&e),
            };
        }

        let query = args.get("query").and_then(|v| v.as_str()).unwrap_or("");
        let limit = args
            .get("limit")
            .and_then(|v| v.as_u64())
            .unwrap_or(10)
            .clamp(1, 30) as usize;
        let hits = self.archive_store.search_archives(query, limit);
        let items: Vec<Value> = hits
            .iter()
            .map(|h| {
                json!({
                    "id": h.manifest.id,
                    "name": h.manifest.name,
                    "created_at": h.manifest.created_at.to_rfc3339(),
                    "archive_dir": shorten_home(&h.manifest.archive_dir),
                    "note": h.manifest.note,
                    "total_source_bytes": h.manifest.total_source_bytes,
                    "total_preserved_bytes": h.manifest.total_preserved_bytes,
                    "preserved_count": h.manifest.preserved_files.len(),
                    "matched_in": h.matched_in,
                    "snippet": h.snippet
                })
            })
            .collect();
        let text = if hits.is_empty() {
            if query.trim().is_empty() {
                "No experiment archives found yet.".to_string()
            } else {
                format!("No archives matched query `{query}`.")
            }
        } else {
            let lines: Vec<String> = hits
                .iter()
                .map(|h| {
                    let snip = h
                        .snippet
                        .as_deref()
                        .map(|s| format!(" — {s}"))
                        .unwrap_or_default();
                    format!(
                        "- {} [{}] ({} preserved){}",
                        h.manifest.id,
                        h.manifest.name,
                        format_bytes(h.manifest.total_preserved_bytes),
                        snip
                    )
                })
                .collect();
            format!("Found {} archive(s):\n{}", hits.len(), lines.join("\n"))
        };

        json!({
            "content": [{ "type": "text", "text": text }],
            "structuredContent": {
                "query": query,
                "count": hits.len(),
                "items": items
            }
        })
    }

    pub(super) fn tool_model_archive_create(&mut self, args: &Value) -> Value {
        let Some(name) = args
            .get("name")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            return app_err("Missing required parameter: name");
        };
        let sources: Vec<PathBuf> = args
            .get("from")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|x| x.as_str().map(str::trim).filter(|s| !s.is_empty()))
                    .map(expand_tilde)
                    .collect()
            })
            .unwrap_or_default();
        if sources.is_empty() {
            return app_err("Missing required parameter: from (array of existing source paths)");
        }
        let summary_markdown = args
            .get("summary_markdown")
            .and_then(|v| v.as_str())
            .map(str::to_string);
        let note = args
            .get("note")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let out_dir = args
            .get("out_dir")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(expand_tilde);
        let max_copy_mb = args
            .get("max_copy_mb")
            .and_then(|v| v.as_u64())
            .unwrap_or(5)
            .clamp(1, 50);
        let preview_reap = args
            .get("preview_reap")
            .and_then(|v| v.as_bool())
            .unwrap_or(true);

        let opts = ArchiveCreateOptions {
            name: name.to_string(),
            sources,
            out_dir,
            summary_markdown,
            note,
            max_copy_bytes: max_copy_mb * 1024 * 1024,
            max_total_copy_bytes: 50 * 1024 * 1024,
            extra_extensions: Vec::new(),
        };

        let manifest = match self.archive_store.create_archive(opts, Utc::now()) {
            Ok(m) => m,
            Err(e) => return app_err(&e),
        };

        let mut confirm_token: Option<String> = None;
        let mut reap_bytes = 0u64;
        let mut reap_count = 0usize;
        let cfg = Config::load();
        let retention_h = cfg.quarantine.retention_hours;
        if preview_reap {
            let plan = plan_from_archived_sources(&manifest.sources, &manifest.id, &cfg);
            reap_bytes = plan.total_reclaim_bytes();
            reap_count = plan.items.len();
            if reap_count > 0 {
                confirm_token = Some(self.stash_preview_plan(plan));
            }
        }

        let reap_hint = if let Some(ref tok) = confirm_token {
            format!(
                " Reap preview ready: {reap_count} source(s) ({}) -> {retention_h}h Quarantine. Ask user to confirm, then call `quarantine_apply` with confirm_token=\"{tok}\".",
                format_bytes(reap_bytes)
            )
        } else {
            String::new()
        };

        let text = format!(
            "Archive `{}` created at {} (preserved {} file(s), {}, from {} source).{}",
            manifest.id,
            shorten_home(&manifest.archive_dir),
            manifest.preserved_files.len(),
            format_bytes(manifest.total_preserved_bytes),
            format_bytes(manifest.total_source_bytes),
            reap_hint
        );

        json!({
            "content": [{ "type": "text", "text": text }],
            "structuredContent": {
                "ok": true,
                "id": manifest.id,
                "archive_dir": manifest.archive_dir.display().to_string(),
                "source_file_count": manifest.sources.iter().map(|s| s.file_count).sum::<u64>(),
                "preserved_count": manifest.preserved_files.len(),
                "total_preserved_bytes": manifest.total_preserved_bytes,
                "total_source_bytes": manifest.total_source_bytes,
                "reap_preview_count": reap_count,
                "reap_preview_bytes": reap_bytes,
                "confirm_token": confirm_token
            }
        })
    }

    pub(super) fn tool_model_clean_cache_safe(&mut self, args: &Value) -> Value {
        let Some(needle) = args
            .get("name")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            return app_err("Missing required parameter: name (e.g. pnpm, uv, pip, npm)");
        };
        let caches = {
            let mut guard = self
                .shared_caches
                .envs_and_caches
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            scan_dev_caches_cached(Some(&mut guard))
        };
        let cache = match resolve_cache(&caches, needle) {
            Ok(cache) => cache,
            Err(msg) => return app_err(&msg),
        };
        self.clean_cache_result(cache)
    }
}

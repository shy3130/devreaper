use super::{McpServer, app_err, volume_error, wrong_volume};
use crate::cleaner::executor::execute_on_volume_in_store;
use crate::cleaner::validate_safe_target;
use crate::config::Config;
use crate::domain::{
    AuditAction, CleanItem, CleanMode, CleanPlan, CleanTargetKind, EnvKind, format_bytes,
    stable_path_id,
};
use crate::i18n::{is_zh, tr};
use crate::platform::normalize_for_match;
use crate::scanner::dev_cache::{clean_cache_measured, scan_dev_caches_cached};
use crate::session::ledger::{classify_env_path, collapse_to_tmp_top_entry};
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};

impl McpServer {
    fn validate_env_action_target(
        &self,
        args: &Value,
        cfg: &Config,
    ) -> Result<(PathBuf, String, EnvKind), Value> {
        let Some(raw_path) = args.get("path").and_then(|v| v.as_str()) else {
            return Err(app_err(tr(
                "缺少 path 参数",
                "Missing required parameter: path",
            )));
        };
        let path = PathBuf::from(raw_path);
        if !path.exists() {
            return Err(app_err(tr(
                "目标环境已不存在，无需清理",
                "Target environment no longer exists",
            )));
        }
        if wrong_volume(args, &path) {
            return Err(volume_error());
        }
        if let Err(reason) = validate_safe_target(&path, cfg) {
            return Err(app_err(&reason));
        }
        let Some(kind) = classify_cleanable_env_or_build(&path) else {
            return Err(app_err(tr(
                "安全锁拒绝：目标不是受识别的虚拟环境或可重建构建目录",
                "Safety lock: target is not a recognized virtual environment or rebuildable artifact directory",
            )));
        };
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.display().to_string());
        Ok((path, name, kind))
    }

    pub(super) fn tool_quarantine_env(&mut self, args: &Value) -> Value {
        let cfg = Config::load();
        if args.get("paths").is_some() {
            return self.quarantine_builds(args, &cfg);
        }
        let (path, name, kind) = match self.validate_env_action_target(args, &cfg) {
            Ok(v) => v,
            Err(err_val) => return err_val,
        };
        let apply = args.get("apply").and_then(|v| v.as_bool()).unwrap_or(false);
        let sz = self.size_cache.measure(&path).bytes;

        let retention_h = cfg.quarantine.retention_hours;
        if !apply {
            let preview_msg = if is_zh() {
                format!(
                    "预览：将把环境 {} ({}) 移入 {}h 可撤回隔离仓",
                    name,
                    format_bytes(sz),
                    retention_h
                )
            } else {
                format!(
                    "Dry-run: will move environment {} ({}) into {}h reversible Quarantine",
                    name,
                    format_bytes(sz),
                    retention_h
                )
            };
            return json!({
                "content": [{ "type": "text", "text": preview_msg }],
                "structuredContent": {
                    "ok": true,
                    "dry_run": true,
                    "path": path.display().to_string(),
                    "size_bytes": sz,
                    "message": preview_msg
                }
            });
        }

        let plan = CleanPlan {
            mode: CleanMode::Quarantine,
            backup_deps: kind.is_python(),
            items: vec![CleanItem {
                id: stable_path_id(&path),
                kind: CleanTargetKind::Env,
                name: name.clone(),
                path: path.clone(),
                size_bytes: sz,
                reason: "ui_env_quarantine".to_string(),
                needs_dep_backup: kind.is_python(),
            }],
            skipped: Vec::new(),
        };

        let outcome = execute_on_volume_in_store(
            &plan,
            AuditAction::ManualClean,
            &cfg,
            0,
            true,
            args["volume_key"].as_str(),
            Some(self.quarantine_store.clone()),
            false,
        );
        if outcome.succeeded == 0 {
            let reason = outcome
                .skipped_details
                .first()
                .map(|s| s.reason.clone())
                .or_else(|| outcome.errors.first().cloned())
                .unwrap_or_else(|| {
                    tr(
                        "目标正被进程占用或被安全锁拦截",
                        "Target is held by a running process or blocked by safety lock",
                    )
                    .to_string()
                });
            return app_err(&reason);
        }

        let target_norm = normalize_for_match(&path);
        let q_id = self
            .quarantine_store
            .list_items()
            .into_iter()
            .find(|i| normalize_for_match(&i.original_path) == target_norm)
            .map(|i| i.id);

        let msg = if is_zh() {
            format!(
                "已将环境 {} ({}) 移入 {}h 隔离仓（可随时一键还原）",
                name,
                format_bytes(sz),
                retention_h
            )
        } else {
            format!(
                "Moved environment {} ({}) into {}h reversible Quarantine",
                name,
                format_bytes(sz),
                retention_h
            )
        };

        json!({
            "content": [{ "type": "text", "text": msg }],
            "structuredContent": {
                "ok": true,
                "quarantine_id": q_id,
                "size_bytes": sz,
                "message": msg
            }
        })
    }

    /// Use one process snapshot per small group of generated outputs. Each
    /// exact target must pass the same validation as the single-item action.
    fn quarantine_builds(&mut self, args: &Value, cfg: &Config) -> Value {
        let Some(paths) = args.get("paths").and_then(Value::as_array) else {
            return app_err("Expected an array of build paths");
        };
        if args.get("path").is_some() || !(1..=32).contains(&paths.len()) {
            return app_err("Supply either one path or up to 32 build paths");
        }
        let mut plan = CleanPlan {
            mode: CleanMode::Quarantine,
            backup_deps: false,
            items: Vec::new(),
            skipped: Vec::new(),
        };
        let mut seen = Vec::<PathBuf>::new();
        let mut skipped_details: Vec<Value> = Vec::new();
        for requested in paths {
            if requested
                .as_str()
                .is_some_and(|path| wrong_volume(args, Path::new(path)))
            {
                return volume_error();
            }
            let path_str = requested.as_str().unwrap_or("").to_string();
            let (path, name, kind) = match self.validate_env_action_target(&json!({"path":requested}), cfg)
            {
                Ok(v) => v,
                Err(e) => {
                    let reason = e["structuredContent"]["message"]
                        .as_str()
                        .or_else(|| e["content"][0]["text"].as_str())
                        .unwrap_or("validation failed")
                        .to_string();
                    skipped_details.push(json!({"path": path_str, "reason": reason}));
                    continue;
                }
            };
            if !kind.is_build_artifact() || !cfg.scan.include_build_artifacts {
                skipped_details.push(json!({"path": path_str, "reason": "not a recognized build artifact directory or build artifacts disabled"}));
                continue;
            }
            let Ok(real) = fs::canonicalize(&path) else {
                skipped_details.push(json!({"path": path_str, "reason": "cannot canonicalize path"}));
                continue;
            };
            if seen
                .iter()
                .any(|p| p.starts_with(&real) || real.starts_with(p))
            {
                return app_err("Duplicate or overlapping build paths");
            }
            seen.push(real);
            plan.items.push(CleanItem {
                id: stable_path_id(&path),
                kind: CleanTargetKind::Env,
                size_bytes: crate::scanner::size::measure_path(&path).bytes,
                path,
                name,
                reason: "ui_build_quarantine".into(),
                needs_dep_backup: false,
            });
        }
        if args.get("apply") != Some(&Value::Bool(true)) {
            let ok = !plan.items.is_empty() || paths.is_empty();
            let text = if ok {
                "Preview".to_string()
            } else {
                format!("Preview: 0 items valid, {} skipped", skipped_details.len())
            };
            return json!({"content":[{"type":"text","text":text}],"structuredContent":{
                "ok":ok,"dry_run":true,"item_count":plan.items.len(),"size_bytes":plan.total_reclaim_bytes(),
                "skipped_details": skipped_details
            }});
        }
        let outcome = execute_on_volume_in_store(
            &plan,
            AuditAction::ManualClean,
            cfg,
            0,
            true,
            args["volume_key"].as_str(),
            Some(self.quarantine_store.clone()),
            false,
        );
        let mut all_skipped: Vec<Value> = skipped_details;
        all_skipped.extend(outcome.skipped_details.iter().map(|s| {
            json!({"path": s.path.display().to_string(), "reason": s.reason})
        }));
        let ok = outcome.failed == 0 && (outcome.succeeded > 0 || paths.is_empty());
        let mut text = format!("{} / {}", outcome.succeeded, paths.len());
        if !all_skipped.is_empty() {
            let reasons: Vec<String> = all_skipped.iter().map(|s| {
                format!("{} ({})", s["path"].as_str().unwrap_or("?"), s["reason"].as_str().unwrap_or(""))
            }).collect();
            text.push_str(&format!(" — skipped: {}", reasons.join("; ")));
        }
        json!({"content":[{"type":"text","text":text}],
            "structuredContent":{"ok":ok,"moved":outcome.succeeded_paths,
                "size_bytes":outcome.quarantined_bytes,"skipped":paths.len()-outcome.succeeded,
                "skipped_details":all_skipped}})
    }

    pub(super) fn tool_purge_env(&mut self, args: &Value) -> Value {
        let cfg = Config::load();
        let (path, name, kind) = match self.validate_env_action_target(args, &cfg) {
            Ok(v) => v,
            Err(err_val) => return err_val,
        };
        let apply = args.get("apply").and_then(|v| v.as_bool()).unwrap_or(false);
        let confirm_permanent = args
            .get("confirm_permanent")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let sz = self.size_cache.measure(&path).bytes;

        if !apply || !confirm_permanent {
            let preview_msg = if is_zh() {
                format!(
                    "需要二次确认：将永久删除环境 {} ({}) 并立即释放空间（不可恢复）",
                    name,
                    format_bytes(sz)
                )
            } else {
                format!(
                    "Double confirmation required: will permanently delete {} ({}) and free space immediately (irreversible)",
                    name,
                    format_bytes(sz)
                )
            };
            return json!({
                "content": [{ "type": "text", "text": preview_msg }],
                "structuredContent": {
                    "ok": true,
                    "dry_run": true,
                    "permanent": true,
                    "path": path.display().to_string(),
                    "size_bytes": sz,
                    "message": preview_msg
                }
            });
        }

        let plan = CleanPlan {
            mode: CleanMode::Permanent,
            backup_deps: kind.is_python(),
            items: vec![CleanItem {
                id: stable_path_id(&path),
                kind: CleanTargetKind::Env,
                name: name.clone(),
                path: path.clone(),
                size_bytes: sz,
                reason: "ui_env_permanent_purge".to_string(),
                needs_dep_backup: kind.is_python(),
            }],
            skipped: Vec::new(),
        };

        let outcome = execute_on_volume_in_store(
            &plan,
            AuditAction::ManualClean,
            &cfg,
            0,
            true,
            args["volume_key"].as_str(),
            Some(self.quarantine_store.clone()),
            false,
        );
        if outcome.succeeded == 0 {
            let reason = outcome
                .skipped_details
                .first()
                .map(|s| s.reason.clone())
                .or_else(|| outcome.errors.first().cloned())
                .unwrap_or_else(|| {
                    tr(
                        "目标正被进程占用或被安全锁拦截",
                        "Target is held by a running process or blocked by safety lock",
                    )
                    .to_string()
                });
            return app_err(&reason);
        }

        let freed = if outcome.succeeded > 0 { outcome.freed_bytes } else { 0 };
        let skipped_reasons: Vec<String> = outcome
            .skipped_details
            .iter()
            .map(|s| format!("{}: {}", s.name, s.reason))
            .collect();
        let mut msg = if is_zh() {
            format!(
                "已永久释放环境 {}（释放 {}，不可撤回）",
                name,
                format_bytes(freed)
            )
        } else {
            format!(
                "Permanently deleted {} (freed {}, irreversible)",
                name,
                format_bytes(freed)
            )
        };
        if !skipped_reasons.is_empty() {
            msg.push_str(&format!(
                " [skipped: {}]",
                skipped_reasons.join("; ")
            ));
        }

        json!({
            "content": [{ "type": "text", "text": msg }],
            "structuredContent": {
                "ok": outcome.succeeded > 0 && outcome.failed == 0,
                "permanent": true,
                "freed_bytes": freed,
                "size_bytes": sz,
                "skipped_details": outcome.skipped_details.iter().map(|s| json!({"path": s.path.display().to_string(), "name": s.name, "reason": s.reason})).collect::<Vec<_>>(),
                "message": msg
            }
        })
    }

    pub(super) fn tool_clean_cache(&mut self, args: &Value) -> Value {
        let Some(id) = args
            .get("id")
            .and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty())
        else {
            return app_err(tr("缺少 id 参数", "Missing required parameter: id"));
        };
        let caches = {
            let mut guard = self
                .shared_caches
                .envs_and_caches
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            scan_dev_caches_cached(Some(&mut guard))
        };
        let Some(cache) = caches.into_iter().find(|c| c.id == id) else {
            return app_err(tr(
                "未找到对应的开发缓存项",
                "Matching developer cache not found",
            ));
        };
        if !cache.is_cleanable() {
            return app_err(tr(
                "该缓存仅支持只读盘点，不支持自动清理",
                "This cache is audit-only and does not support automated cleanup",
            ));
        }
        if wrong_volume(args, &cache.path) {
            return volume_error();
        }
        self.clean_cache_result(&cache)
    }

    pub(super) fn clean_cache_result(&mut self, cache: &crate::domain::CacheEntry) -> Value {
        let outcome = clean_cache_measured(cache);
        // A failed command can still have removed some files.
        self.shared_caches.invalidate_cache(&cache.path);
        match outcome {
            Ok(result) => json!({
                "content": [{ "type": "text", "text": result.message }],
                "structuredContent": {
                    "ok": true,
                    "name": cache.name,
                    "before_bytes": result.before_bytes,
                    "after_bytes": result.after_bytes,
                    "freed_bytes": result.freed_bytes,
                    "message": result.message,
                    "output": result.message
                }
            }),
            Err(e) => app_err(&e),
        }
    }

    fn validate_temp_action_target(
        &self,
        args: &Value,
        cfg: &Config,
    ) -> Result<(PathBuf, String), Value> {
        let Some(raw_path) = args.get("path").and_then(|v| v.as_str()) else {
            return Err(app_err(tr(
                "缺少 path 参数",
                "Missing required parameter: path",
            )));
        };
        let target_raw = PathBuf::from(raw_path);

        // 安全校验：只允许操作临时根目录下的非保护顶层条目，绝不允许越界
        let Some((top_path, name)) = collapse_to_tmp_top_entry(&target_raw, cfg) else {
            return Err(app_err(tr(
                "安全锁拒绝：仅允许清理系统临时目录或 $TMPDIR 下的非保护条目",
                "Safety lock: only unprotected items under /tmp or $TMPDIR are allowed",
            )));
        };
        if normalize_for_match(&top_path) != normalize_for_match(&target_raw) {
            return Err(app_err(tr(
                "安全锁拒绝：请直接选择临时根目录顶层条目",
                "Safety lock: please select a top-level entry under the temp root directly",
            )));
        }
        if !top_path.exists() {
            return Err(app_err(tr(
                "目标已不存在，无需清理",
                "Target no longer exists",
            )));
        }
        if wrong_volume(args, &top_path) {
            return Err(volume_error());
        }
        if let Err(reason) = validate_safe_target(&top_path, cfg) {
            return Err(app_err(&reason));
        }
        Ok((top_path, name))
    }

    pub(super) fn tool_quarantine_temp(&mut self, args: &Value) -> Value {
        let cfg = Config::load();
        let (top_path, name) = match self.validate_temp_action_target(args, &cfg) {
            Ok(v) => v,
            Err(err_val) => return err_val,
        };
        let apply = args.get("apply").and_then(|v| v.as_bool()).unwrap_or(false);

        let sz = self.size_cache.measure(&top_path).bytes;
        let retention_h = cfg.quarantine.retention_hours;
        if !apply {
            let preview_msg = if is_zh() {
                format!(
                    "预览：将把 {} ({}) 移入 {}h 可撤回隔离仓",
                    name,
                    format_bytes(sz),
                    retention_h
                )
            } else {
                format!(
                    "Dry-run: will move {} ({}) into {}h reversible Quarantine",
                    name,
                    format_bytes(sz),
                    retention_h
                )
            };
            return json!({
                "content": [{ "type": "text", "text": format!("Dry-Run: {} ({})", name, format_bytes(sz)) }],
                "structuredContent": {
                    "ok": true,
                    "dry_run": true,
                    "path": top_path.display().to_string(),
                    "size_bytes": sz,
                    "message": preview_msg
                }
            });
        }

        let plan = CleanPlan {
            mode: CleanMode::Quarantine,
            backup_deps: false,
            items: vec![CleanItem {
                id: stable_path_id(&top_path),
                kind: CleanTargetKind::Tmp,
                name: name.clone(),
                path: top_path.clone(),
                size_bytes: sz,
                reason: "mcp_monitor_quarantine".to_string(),
                needs_dep_backup: false,
            }],
            skipped: Vec::new(),
        };

        let outcome = execute_on_volume_in_store(
            &plan,
            AuditAction::ManualClean,
            &cfg,
            0,
            true,
            args["volume_key"].as_str(),
            Some(self.quarantine_store.clone()),
            false,
        );
        if outcome.succeeded == 0 {
            let reason = outcome
                .skipped_details
                .first()
                .map(|s| s.reason.clone())
                .or_else(|| outcome.errors.first().cloned())
                .unwrap_or_else(|| {
                    tr(
                        "目标正被进程占用或被安全锁拦截",
                        "Target is held by a running process or blocked by safety lock",
                    )
                    .to_string()
                });
            return app_err(&reason);
        }

        let target_norm = normalize_for_match(&top_path);
        let q_id = self
            .quarantine_store
            .list_items()
            .into_iter()
            .find(|i| normalize_for_match(&i.original_path) == target_norm)
            .map(|i| i.id);

        let msg = if is_zh() {
            format!(
                "已将 {} ({}) 移入 {}h 隔离仓（可随时一键还原）",
                name,
                format_bytes(sz),
                retention_h
            )
        } else {
            format!(
                "Moved {} ({}) into {}h reversible Quarantine",
                name,
                format_bytes(sz),
                retention_h
            )
        };

        json!({
            "content": [{ "type": "text", "text": msg }],
            "structuredContent": {
                "ok": true,
                "quarantine_id": q_id,
                "size_bytes": sz,
                "message": msg
            }
        })
    }

    pub(super) fn tool_purge_temp(&mut self, args: &Value) -> Value {
        let cfg = Config::load();
        let (top_path, name) = match self.validate_temp_action_target(args, &cfg) {
            Ok(v) => v,
            Err(err_val) => return err_val,
        };
        let apply = args.get("apply").and_then(|v| v.as_bool()).unwrap_or(false);
        let confirm_permanent = args
            .get("confirm_permanent")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);

        let sz = self.size_cache.measure(&top_path).bytes;
        if !apply || !confirm_permanent {
            let preview_msg = if is_zh() {
                format!(
                    "需要二次确认：将永久删除 {} ({}) 并立即释放空间（不可恢复）",
                    name,
                    format_bytes(sz)
                )
            } else {
                format!(
                    "Double confirmation required: will permanently delete {} ({}) and free disk space immediately (irreversible)",
                    name,
                    format_bytes(sz)
                )
            };
            return json!({
                "content": [{ "type": "text", "text": preview_msg }],
                "structuredContent": {
                    "ok": true,
                    "dry_run": true,
                    "permanent": true,
                    "path": top_path.display().to_string(),
                    "size_bytes": sz,
                    "message": preview_msg
                }
            });
        }

        let plan = CleanPlan {
            mode: CleanMode::Permanent,
            backup_deps: false,
            items: vec![CleanItem {
                id: stable_path_id(&top_path),
                kind: CleanTargetKind::Tmp,
                name: name.clone(),
                path: top_path.clone(),
                size_bytes: sz,
                reason: "mcp_monitor_permanent_purge".to_string(),
                needs_dep_backup: false,
            }],
            skipped: Vec::new(),
        };

        let outcome = execute_on_volume_in_store(
            &plan,
            AuditAction::ManualClean,
            &cfg,
            0,
            true,
            args["volume_key"].as_str(),
            Some(self.quarantine_store.clone()),
            false,
        );
        if outcome.succeeded == 0 {
            let reason = outcome
                .skipped_details
                .first()
                .map(|s| s.reason.clone())
                .or_else(|| outcome.errors.first().cloned())
                .unwrap_or_else(|| {
                    tr(
                        "目标正被进程占用或被安全锁拦截",
                        "Target is held by a running process or blocked by safety lock",
                    )
                    .to_string()
                });
            return app_err(&reason);
        }

        let freed = outcome.freed_bytes.max(sz);
        let msg = if is_zh() {
            format!(
                "已永久释放 {}（释放 {}，不可撤回）",
                name,
                format_bytes(freed)
            )
        } else {
            format!(
                "Permanently deleted {} (freed {}, irreversible)",
                name,
                format_bytes(freed)
            )
        };

        json!({
            "content": [{ "type": "text", "text": msg }],
            "structuredContent": {
                "ok": true,
                "permanent": true,
                "freed_bytes": freed,
                "size_bytes": sz,
                "message": msg
            }
        })
    }
}

fn classify_cleanable_env_or_build(path: &Path) -> Option<EnvKind> {
    if !path.is_dir() {
        return None;
    }
    if crate::scanner::env_detector::is_build_output_name(path) {
        return crate::scanner::outputs::verified(path).map(|o| o.kind);
    }
    if let Some(kind) = classify_env_path(path) {
        return Some(kind);
    }
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    let parent = path.parent()?;
    match name {
        "Pods" if parent.join("Podfile").is_file() => Some(EnvKind::CocoaPods),
        "vendor" if parent.join("composer.json").is_file() => Some(EnvKind::PhpVendor),
        "bundle"
            if parent.file_name().and_then(|n| n.to_str()) == Some("vendor")
                && parent
                    .parent()
                    .is_some_and(|gp| gp.join("Gemfile").is_file()) =>
        {
            Some(EnvKind::RubyBundle)
        }
        _ => None,
    }
}

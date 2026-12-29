use super::{McpServer, app_err};
use crate::config::{Config, expand_tilde, home_dir, shorten_home};
use crate::domain::format_bytes;
use crate::platform::disk::list_disks;
use crate::scanner::dev_cache::CacheFilter;
use crate::scanner::env_advise::advise_workspace_envs;
use crate::scanner::{ScanOptions, run_full_scan_cached};
use serde_json::{Value, json};

impl McpServer {
    pub(super) fn tool_model_check_budget(&mut self, args: &Value) -> Value {
        let cfg = Config::load();
        let fast = args.get("fast").and_then(|v| v.as_bool()).unwrap_or(false);
        let with_envs = args
            .get("with_envs")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let min_free_gb = args
            .get("min_free_gb")
            .and_then(|v| v.as_f64())
            .unwrap_or(cfg.guard.low_disk_alert_gb);
        let max_tmp_gb = args
            .get("max_tmp_gb")
            .and_then(|v| v.as_f64())
            .unwrap_or(cfg.guard.tmp_max_gb);

        let disks = list_disks();
        let min_free_bytes = (min_free_gb * 1024.0 * 1024.0 * 1024.0) as u64;
        let max_tmp_bytes = (max_tmp_gb * 1024.0 * 1024.0 * 1024.0) as u64;

        let mut warnings: Vec<String> = Vec::new();
        for d in &disks {
            if d.available_bytes < min_free_bytes {
                warnings.push(format!(
                    "Low disk space on {}: {} free (< {:.0} GiB)",
                    d.name,
                    format_bytes(d.available_bytes),
                    min_free_gb
                ));
            }
        }

        let q_items = self.quarantine_store.list_items();
        let q_bytes: u64 = q_items.iter().map(|i| i.size_bytes).sum();

        let (tmp_total_bytes, tmp_reclaimable_bytes, total_envs, cleanable_envs) = if fast {
            (None, None, None, None)
        } else {
            let report = run_full_scan_cached(
                &cfg,
                ScanOptions {
                    scan_runtimes: false,
                    scan_envs: with_envs,
                    scan_tmp: true,
                    scan_caches: false,
                    check_open_files: true,
                },
                Some(&self.shared_caches),
                |_| {},
            );
            let tmp_t = report.total_tmp_bytes();
            let tmp_r = report.reclaimable_tmp_bytes();
            if tmp_t > max_tmp_bytes {
                warnings.push(format!(
                    "Temp dirs {} exceed budget {:.0} GiB ({} reclaimable)",
                    format_bytes(tmp_t),
                    max_tmp_gb,
                    format_bytes(tmp_r)
                ));
            }
            let (t_envs, c_envs) = if with_envs {
                let total = report.envs.len();
                let cleanable = report
                    .envs
                    .iter()
                    .filter(|e| e.status.is_cleanable_by_default())
                    .count();
                if total > cfg.scan.max_total_envs {
                    warnings.push(format!(
                        "Total envs {} exceed soft cap {}",
                        total, cfg.scan.max_total_envs
                    ));
                }
                if cleanable > cfg.scan.max_cleanable_envs {
                    warnings.push(format!(
                        "Cleanable environments and builds {} exceed soft cap {}",
                        cleanable, cfg.scan.max_cleanable_envs
                    ));
                }
                (Some(total), Some(cleanable))
            } else {
                (None, None)
            };
            (Some(tmp_t), Some(tmp_r), t_envs, c_envs)
        };

        let status = if warnings.is_empty() { "ok" } else { "warn" };
        #[cfg(target_os = "macos")]
        let (storage, mut capacities) = {
            let caps = crate::platform::disk::apfs::capacities(&disks);
            let sum = crate::platform::disk::apfs::summarize(&disks, &caps);
            (sum, caps)
        };
        #[cfg(not(target_os = "macos"))]
        let storage = crate::platform::disk::combined_space(&disks);

        let disk_list: Vec<Value> = disks
            .iter()
            .map(|d| {
                let mut obj = json!({
                    "name": d.name,
                    "mount_point": d.mount_point.display().to_string(),
                    "available_bytes": d.available_bytes,
                    "total_bytes": d.total_bytes,
                    "is_primary": d.is_primary,
                    "low": d.available_bytes < min_free_bytes
                });
                #[cfg(target_os = "macos")]
                if let Some(cap) = capacities.remove(&d.dev_id)
                    && let Some(map) = obj.as_object_mut()
                {
                    map.insert("capacity".to_string(), json!(cap));
                }
                obj
            })
            .collect();

        let text = if warnings.is_empty() {
            let lowest = disks.iter().map(|d| d.available_bytes).min().unwrap_or(0);
            format!(
                "Budget OK: lowest disk free {} | quarantine {} item(s) ({})",
                format_bytes(lowest),
                q_items.len(),
                format_bytes(q_bytes)
            )
        } else {
            format!("Budget WARN: {}", warnings.join("; "))
        };

        let mut storage_json = json!({
            "total_bytes": storage.total_bytes,
            "available_bytes": storage.available_bytes,
            "volume_count": disks.len(),
        });
        if let Some(drives) = storage.drive_count
            && let Some(map) = storage_json.as_object_mut()
        {
            map.insert("drive_count".to_string(), json!(drives));
        }

        json!({
            "content": [{ "type": "text", "text": text }],
            "structuredContent": {
                "status": status,
                "warnings": warnings,
                "storage": storage_json,
                "disks": disk_list,
                "quarantine_count": q_items.len(),
                "quarantine_bytes": q_bytes,
                "tmp_total_bytes": tmp_total_bytes,
                "tmp_reclaimable_bytes": tmp_reclaimable_bytes,
                "total_envs": total_envs,
                "cleanable_envs": cleanable_envs
            }
        })
    }

    pub(super) fn tool_model_scan_host(&mut self, args: &Value) -> Value {
        let mut cfg = Config::load();
        let scope = args
            .get("scope")
            .and_then(|v| v.as_str())
            .unwrap_or("all")
            .trim()
            .to_ascii_lowercase();
        let filter = args
            .get("cache_filter")
            .and_then(Value::as_str)
            .unwrap_or("all");
        let Ok(cache_filter) = <CacheFilter as clap::ValueEnum>::from_str(filter, true) else {
            return app_err("Unknown cache_filter. Use all, cleanable or read-only.");
        };
        let limit = args
            .get("limit")
            .and_then(|v| v.as_u64())
            .unwrap_or(15)
            .clamp(1, 50) as usize;
        if let Some(ws) = args
            .get("workspace")
            .and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty())
        {
            cfg.scan.project_roots = vec![ws.trim().to_string()];
            cfg.scan.scan_home_wide = false;
        }

        let opts = match scope.as_str() {
            "tmp" => ScanOptions {
                scan_runtimes: false,
                scan_envs: false,
                scan_tmp: true,
                scan_caches: false,
                check_open_files: true,
            },
            "envs" | "workspace" => ScanOptions {
                scan_runtimes: false,
                scan_envs: true,
                scan_tmp: false,
                scan_caches: false,
                check_open_files: true,
            },
            "caches" => ScanOptions {
                scan_runtimes: false,
                scan_envs: false,
                scan_tmp: false,
                scan_caches: cache_filter != CacheFilter::AiContainer,
                check_open_files: false,
            },
            _ => ScanOptions {
                scan_runtimes: false,
                scan_envs: true,
                scan_tmp: true,
                scan_caches: cache_filter != CacheFilter::AiContainer,
                check_open_files: true,
            },
        };

        let mut report = run_full_scan_cached(&cfg, opts, Some(&self.shared_caches), |_| {});
        report.caches.retain(|c| cache_filter.matches(c));

        let mut tmp_groups: Vec<Value> = report
            .tmp_groups
            .iter()
            .take(limit)
            .map(|g| {
                json!({
                    "group_key": g.group_key,
                    "root": g.root.label(),
                    "item_count": g.item_count,
                    "reclaimable_count": g.reclaimable_count,
                    "locked_count": g.locked_count,
                    "total_bytes": g.total_bytes,
                    "reclaimable_bytes": g.reclaimable_bytes
                })
            })
            .collect();
        tmp_groups.truncate(limit);

        let mut sorted_envs = report.envs.clone();
        sorted_envs.sort_by_key(|item| std::cmp::Reverse(item.size_bytes));
        let envs: Vec<Value> = sorted_envs
            .iter()
            .take(limit)
            .map(|e| {
                json!({
                    "name": e.name,
                    "kind": e.kind.short_label(),
                    "path": shorten_home(&e.path),
                    "status": e.status,
                    "cleanable": e.status.is_cleanable_by_default(),
                    "size_bytes": e.size_bytes,
                    "has_manifest": e.reconstruct.has_manifest,
                    "protected": cfg.is_protected_env(&e.path)
                })
            })
            .collect();

        let caches: Vec<Value> = report
            .visible_caches()
            .take(limit)
            .map(|c| {
                json!({
                    "id": c.id,
                    "name": c.name,
                    "size_bytes": c.size_bytes,
                    "category": c.category,
                    "path": shorten_home(&c.path),
                    "cleanable_bytes": c.cleanable_bytes,
                    "cleanable": c.is_cleanable(),
                    "on_demand": c.is_cleanable() && c.disk_bytes() == 0,
                    "clean_hint": c.clean_hint
                })
            })
            .collect();

        let text = format!(
            "Scan ({scope}, {}ms): tmp {} (reclaimable {}) | envs {} (reclaimable {}) | caches {} on disk (estimated savings {})",
            report.duration_ms,
            format_bytes(report.total_tmp_bytes()),
            format_bytes(report.reclaimable_tmp_bytes()),
            format_bytes(report.total_env_bytes()),
            format_bytes(report.reclaimable_env_bytes()),
            format_bytes(report.occupied_cache_bytes()),
            if report.cleanable_cache_bytes() == 0 && report.cleanable_caches().next().is_some() {
                "unknown".to_string()
            } else {
                format_bytes(report.cleanable_cache_bytes())
            },
        );

        json!({
            "content": [{ "type": "text", "text": text }],
            "structuredContent": {
                "scope": scope,
                "duration_ms": report.duration_ms,
                "tmp_total_bytes": report.total_tmp_bytes(),
                "tmp_reclaimable_bytes": report.reclaimable_tmp_bytes(),
                "tmp_groups": tmp_groups,
                "env_total_bytes": report.total_env_bytes(),
                "env_reclaimable_bytes": report.reclaimable_env_bytes(),
                "env_count": report.envs.len(),
                "envs": envs,
                "cache_total_bytes": report.total_cache_bytes(),
                "cache_occupied_bytes": report.occupied_cache_bytes(),
                "cache_cleanable_bytes": report.cleanable_cache_bytes(),
                "caches": caches
            }
        })
    }

    pub(super) fn tool_model_env_advise(&mut self, args: &Value) -> Value {
        let cfg = Config::load();
        let raw_ws = args
            .get("workspace")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let ws = match raw_ws {
            Some(p) => expand_tilde(p),
            None => std::env::current_dir().unwrap_or_else(|_| home_dir()),
        };
        if !ws.exists() {
            return app_err(&format!("Workspace path does not exist: {}", ws.display()));
        }
        let report = advise_workspace_envs(&ws, &cfg);
        let policy = if report.managed_run.auto_manage {
            "Skip routine builds, tests, lint and installs. For suitable long foreground jobs use `devreaper task run --auto -- <program> [args...]` once. Keep disposable files in TMPDIR and small reusable results in DEVREAPER_RESULTS_DIR."
        } else {
            "Automatic management is disabled. Use managed runs only on explicit request."
        };
        let archive_policy = report.managed_run.archive_policy;
        let text = format!(
            "Workspace {} ({} free on {}): {} env(s), {} sibling worktree(s). {} {policy} {archive_policy} Recent task archive IDs: {:?}",
            report.workspace_short,
            format_bytes(report.disk_available_bytes),
            report.disk_name,
            report.workspace_envs.len(),
            report.sibling_worktree_count,
            report.recommendations.join(" "),
            report.managed_run.recent_archives
        );
        json!({
            "content": [{ "type": "text", "text": text }],
            "structuredContent": report
        })
    }

    pub(super) fn tool_model_list_worktrees(&mut self, args: &Value) -> Value {
        use crate::scanner::worktrees::{WorktreeScanOptions, scan_worktrees};

        let cfg = Config::load();
        let workspace = match args
            .get("workspace")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(raw) => {
                let p = expand_tilde(raw);
                if !p.exists() {
                    return app_err(&format!("Workspace path does not exist: {raw}"));
                }
                Some(p)
            }
            None => None,
        };
        let stale_days = args
            .get("stale_days")
            .and_then(|v| v.as_u64())
            .unwrap_or(14)
            .clamp(1, 365);
        let limit = args
            .get("limit")
            .and_then(|v| v.as_u64())
            .unwrap_or(30)
            .clamp(1, 100) as usize;

        let report = scan_worktrees(
            &cfg,
            &WorktreeScanOptions {
                workspace,
                extra_roots: Vec::new(),
                scan_home_wide: true,
                stale_days,
                check_open_files: true,
            },
        );

        let items: Vec<Value> = report
            .worktrees
            .iter()
            .take(limit)
            .map(|w| {
                json!({
                    "repo": w.repo_name,
                    "main_repo": w.main_repo_short,
                    "name": w.name,
                    "path": w.short_path,
                    "branch": w.branch,
                    "detached": w.detached,
                    "status": w.status,
                    "cleanable": w.cleanable,
                    "merged": w.merged,
                    "ahead_count": w.ahead_count,
                    "dirty": w.dirty,
                    "locked": w.locked,
                    "in_use": w.in_use,
                    "local_env_files": w.local_env_files,
                    "ignored_local_count": w.ignored_local_count,
                    "idle_days": w.idle_days,
                    "total_bytes": w.total_bytes,
                    "env_bytes": w.env_bytes,
                    "reason": w.reason
                })
            })
            .collect();

        let text = if report.worktree_count == 0 {
            "No linked Git worktrees found.".to_string()
        } else {
            format!(
                "Found {} linked worktree(s) across {} repo(s): {} total ({} embedded envs/builds); {} cleanable ({}). Run `devreaper worktree clean` in a terminal to preview removal.",
                report.worktree_count,
                report.repo_count,
                format_bytes(report.total_bytes),
                format_bytes(report.env_bytes),
                report.cleanable_count,
                format_bytes(report.cleanable_bytes),
            )
        };

        json!({
            "content": [{ "type": "text", "text": text }],
            "structuredContent": {
                "duration_ms": report.duration_ms,
                "repo_count": report.repo_count,
                "worktree_count": report.worktree_count,
                "total_bytes": report.total_bytes,
                "env_bytes": report.env_bytes,
                "cleanable_count": report.cleanable_count,
                "cleanable_bytes": report.cleanable_bytes,
                "prunable_count": report.prunable_count,
                "merged_count": report.merged_count,
                "protected_count": report.protected_count,
                "truncated": report.worktree_count > limit,
                "worktrees": items
            }
        })
    }

    pub(super) fn tool_model_inspect_storage(&mut self, args: &Value) -> Value {
        use crate::scanner::storage::{StorageScanOptions, scan_heavy_storage};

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

        let text = format!(
            "Heavy local storage (read-only, {}ms): {} total | AI models {} | containers/VMs {} | browser runtimes {} ({} store(s)). Use each store's official CLI to manage.",
            report.duration_ms,
            format_bytes(report.total_bytes),
            format_bytes(report.ai_models_bytes),
            format_bytes(report.containers_bytes),
            format_bytes(report.browser_runtimes_bytes),
            report.entries.len()
        );

        json!({
            "content": [{ "type": "text", "text": text }],
            "structuredContent": report
        })
    }
}

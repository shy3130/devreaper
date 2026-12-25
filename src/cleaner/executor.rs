use crate::cleaner::audit::append_audit_with;
use crate::cleaner::backup::backup_python_deps;
use crate::cleaner::quarantine::QuarantineStore;
use crate::cleaner::safety::validate_safe_target;
use crate::config::Config;
use crate::domain::{
    AuditAction, AuditRecord, CleanMode, CleanOutcome, CleanPlan, CleanTargetKind, SkipEntry,
};
use crate::i18n::is_zh;
use crate::platform::open_files::OpenFileSnapshot;
use crate::platform::process::{ProcessSnapshot, ScheduledTaskIndex};
use crate::platform::trash::{move_to_trash, remove_permanent};
use crate::scanner::outputs::{self, is_build_output_name};
use chrono::Utc;
use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime};

/// 轻量检查目录树（不跟随软链）在 window_secs 内是否有写入；返回写入、静默或超时/不可读三种状态
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RecentWrite {
    Modified,
    Quiet,
    TimedOut,
}

fn recent_write_within(path: &std::path::Path, window_secs: u64, budget: Duration) -> RecentWrite {
    let deadline = Instant::now() + budget;
    let window = Duration::from_secs(window_secs);
    let now = SystemTime::now();
    let is_recent = |meta: &fs::Metadata| {
        meta.modified()
            .ok()
            .and_then(|mt| now.duration_since(mt).ok())
            .is_none_or(|elapsed| elapsed < window)
    };

    let Ok(root_meta) = fs::symlink_metadata(path) else {
        return RecentWrite::Modified;
    };
    if root_meta.file_type().is_symlink() || !root_meta.is_dir() {
        return if is_recent(&root_meta) { RecentWrite::Modified } else { RecentWrite::Quiet };
    }
    if is_recent(&root_meta) {
        return RecentWrite::Modified;
    }

    let mut stack = vec![path.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(rd) = fs::read_dir(&dir) else {
            return RecentWrite::TimedOut;
        };
        for entry in rd {
            if Instant::now() >= deadline {
                return RecentWrite::TimedOut;
            }
            let Ok(entry) = entry else {
                return RecentWrite::TimedOut;
            };
            match entry.file_type() {
                Ok(ft) if ft.is_symlink() => continue,
                Ok(_) => {}
                Err(_) => return RecentWrite::TimedOut,
            }
            let meta = fs::symlink_metadata(entry.path()).map_err(|_| ()).ok();
            let Some(meta) = meta else {
                return RecentWrite::TimedOut;
            };
            if is_recent(&meta) {
                return RecentWrite::Modified;
            }
            if meta.is_dir() {
                stack.push(entry.path());
            }
        }
    }
    RecentWrite::Quiet
}

/// 5 道防误删管道的最终执行器：执行前毫秒级二次验锁 -> 可选备份 -> 回收 -> 审计落盘
pub fn execute_plan(
    plan: &CleanPlan,
    action: AuditAction,
    config: &Config,
    skip_recent_write_secs: u64,
) -> CleanOutcome {
    execute_plan_with_audit(plan, action, config, skip_recent_write_secs, true)
}

pub fn execute_plan_with_audit(
    plan: &CleanPlan,
    action: AuditAction,
    config: &Config,
    skip_recent_write_secs: u64,
    write_audit: bool,
) -> CleanOutcome {
    execute_on_volume_in_store(plan, action, config, skip_recent_write_secs, write_audit, None, None, false)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn execute_on_volume_in_store(
    plan: &CleanPlan,
    action: AuditAction,
    config: &Config,
    skip_recent_write_secs: u64,
    write_audit: bool,
    volume: Option<&str>,
    store: Option<QuarantineStore>,
    fail_closed_on_unconfirmed: bool,
) -> CleanOutcome {
    execute_with_volume_check_inner(
        plan,
        action,
        config,
        skip_recent_write_secs,
        write_audit,
        |path| volume.is_none_or(|key| crate::platform::disk::volume_matches(path, key)),
        store,
        fail_closed_on_unconfirmed,
    )
}

/// Reuse one fresh process/file snapshot for a reviewed multi-volume plan.
pub(crate) fn execute_with_volume_check(
    plan: &CleanPlan,
    action: AuditAction,
    config: &Config,
    skip_recent_write_secs: u64,
    write_audit: bool,
    volume_ok: impl Fn(&std::path::Path) -> bool,
) -> CleanOutcome {
    execute_with_volume_check_inner(
        plan,
        action,
        config,
        skip_recent_write_secs,
        write_audit,
        volume_ok,
        None,
        false,
    )
}

fn execute_with_volume_check_inner(
    plan: &CleanPlan,
    action: AuditAction,
    config: &Config,
    skip_recent_write_secs: u64,
    write_audit: bool,
    volume_ok: impl Fn(&std::path::Path) -> bool,
    store: Option<QuarantineStore>,
    fail_closed_on_unconfirmed: bool,
) -> CleanOutcome {
    let mut outcome = CleanOutcome {
        succeeded: 0,
        succeeded_paths: Vec::new(),
        quarantine_ids: Vec::new(),
        failed: 0,
        skipped_runtime: 0,
        freed_bytes: 0,
        quarantined_bytes: 0,
        backups_created: Vec::new(),
        errors: Vec::new(),
        skipped_details: Vec::new(),
    };

    if plan.items.is_empty() {
        return outcome;
    }

    // 第 3 道安全锁：执行前一次性抓取最新进程 + 打开文件句柄快照
    let fresh_procs = ProcessSnapshot::capture();
    let mut target_paths: Vec<PathBuf> = plan.items.iter().map(|i| i.path.clone()).collect();
    let is_build = |item: &crate::domain::CleanItem| {
        item.kind == CleanTargetKind::Env && is_build_output_name(&item.path)
    };
    let mut projects = std::collections::HashMap::new();
    for item in plan
        .items
        .iter()
        .filter(|item| item.kind == CleanTargetKind::Env)
    {
        if is_build(item) {
            if let Some(output) = outputs::inspect(&item.path) {
                projects.insert(item.path.clone(), (output.project, output.kind));
            }
            if let Some(parent) = item
                .path
                .parent()
                .filter(|dir| dir.ends_with("node_modules"))
            {
                target_paths.push(parent.to_owned());
            }
        } else if item.path.ends_with("node_modules")
            && let Some(parent) = item.path.parent()
        {
            projects.insert(
                item.path.clone(),
                (parent.to_owned(), crate::domain::EnvKind::ViteBuild),
            );
        }
    }
    target_paths.extend(projects.values().map(|(path, _)| path.clone()));
    let scheduled = (!projects.is_empty()).then(ScheduledTaskIndex::collect);
    let quarantine_store = store.unwrap_or_else(QuarantineStore::default_store);
    let fresh_open = OpenFileSnapshot::capture_current_user();
    if fresh_open.degraded {
        let reason = crate::i18n::tr(
            "无法确认文件句柄占用（句柄检测不可用），已跳过保护",
            "Cannot verify open file handles (handle detection unavailable); skipped for safety",
        )
        .to_string();
        for item in &plan.items {
            outcome.skipped_runtime += 1;
            outcome.skipped_details.push(SkipEntry {
                path: item.path.clone(),
                name: item.name.clone(),
                reason: reason.clone(),
            });
            if write_audit {
                let _ = append_audit_with(&AuditRecord {
                    timestamp: Utc::now(),
                    action,
                    mode: Some(plan.mode),
                    target_path: Some(item.path.clone()),
                    target_name: item.name.clone(),
                    bytes: item.size_bytes,
                    backup_path: None,
                    status: "skipped_unavailable".to_string(),
                    message: reason.clone(),
                }, quarantine_store.audit_log_path());
            }
        }
        return outcome;
    }
    let open_map = fresh_open.pids_holding_targets(&target_paths);

    let backup_dir = quarantine_store
        .root_dir_for_backup()
        .parent()
        .map(|p| p.join("backups"))
        .unwrap_or_else(Config::backups_dir);
    for item in &plan.items {
        // 再次校验路径合法性
        if let Err(reason) = validate_safe_target(&item.path, config) {
            outcome.skipped_runtime += 1;
            outcome.skipped_details.push(SkipEntry {
                path: item.path.clone(),
                name: item.name.clone(),
                reason,
            });
            continue;
        }

        // A preview may have been open while the user started a build or
        // removed its manifest. Recheck the project as well as the output.
        if is_build(item) || projects.contains_key(&item.path) {
            let ready = projects.get(&item.path).is_some_and(|(project, kind)| {
                if is_build(item)
                    && !outputs::verified(&item.path)
                        .is_some_and(|o| &o.project == project && o.kind == *kind)
                {
                    return false;
                }
                if let Some(parent) = item.path.parent().filter(|p| p.ends_with("node_modules"))
                    && (!fresh_procs.matches_dir(parent).is_empty()
                        || open_map.get(parent).is_some_and(|pids| !pids.is_empty())
                        || scheduled
                            .as_ref()
                            .is_some_and(|idx| !idx.references_dir(parent).is_empty()))
                {
                    return false;
                }
                !fresh_procs.build_project_busy(
                    project,
                    *kind,
                    open_map.get(project).map_or(&[], Vec::as_slice),
                )
            }) && scheduled
                .as_ref()
                .is_some_and(|index| index.references_dir(&item.path).is_empty());
            if !ready {
                outcome.skipped_runtime += 1;
                outcome.skipped_details.push(SkipEntry {
                    path: item.path.clone(),
                    name: item.name.clone(),
                    reason: crate::i18n::tr(
                        "构建清单已变更，或项目正被进程或定时任务占用，请重新扫描",
                        "Build manifest changed or project is in use by a process or scheduled task. Rescan first",
                    ).into(),
                });
                continue;
            }
        }

        // 复核运行中进程与文件句柄（含 venv argv0 指向本环境解释器的保守检测）
        let mut proc_hits = fresh_procs.matches_dir(&item.path);
        for hit in fresh_procs.matches_venv_runtime(&item.path) {
            if !proc_hits.iter().any(|p| p.pid == hit.pid) {
                proc_hits.push(hit);
            }
        }
        let open_hits = open_map.get(&item.path).cloned().unwrap_or_default();
        if !proc_hits.is_empty() || !open_hits.is_empty() {
            let reason = if is_zh() {
                format!(
                    "执行前二次验锁命中占用（进程: {}, 句柄: {}）",
                    proc_hits.len(),
                    open_hits.len()
                )
            } else {
                format!(
                    "Pre-flight lock check detected activity (procs: {}, open files: {})",
                    proc_hits.len(),
                    open_hits.len()
                )
            };
            outcome.skipped_runtime += 1;
            outcome.skipped_details.push(SkipEntry {
                path: item.path.clone(),
                name: item.name.clone(),
                reason: reason.clone(),
            });
            if write_audit {
                let _ = append_audit_with(&AuditRecord {
                    timestamp: Utc::now(),
                    action,
                    mode: Some(plan.mode),
                    target_path: Some(item.path.clone()),
                    target_name: item.name.clone(),
                    bytes: item.size_bytes,
                    backup_path: None,
                    status: "skipped_busy".to_string(),
                    message: reason,
                }, quarantine_store.audit_log_path());
            }
            continue;
        }

        // 防止误删刚刚被新任务写入的目录（默认 60 秒竞态保护窗，含子目录最近写入）。
        // 自动 guard 清理对「扫描超时/不可读未确认静默」fail-closed；用户已确认的手动 apply 放行超时以免误拦大目录。
        if skip_recent_write_secs > 0 {
            let rw = recent_write_within(
                &item.path,
                skip_recent_write_secs,
                Duration::from_millis(200),
            );
            let block = match rw {
                RecentWrite::Modified => true,
                RecentWrite::Quiet => false,
                RecentWrite::TimedOut => fail_closed_on_unconfirmed,
            };
            if block {
                let reason = if is_zh() {
                    match rw {
                        RecentWrite::TimedOut => format!("扫描超时或目录不可读，无法确认 {skip_recent_write_secs} 秒静默，自动清理已跳过"),
                        _ => format!("{skip_recent_write_secs} 秒内刚有写入变动，已跳过防竞态"),
                    }
                } else {
                    match rw {
                        RecentWrite::TimedOut => format!("Walk timed out or directory unreadable; {skip_recent_write_secs}s quietness unconfirmed, auto-clean skipped"),
                        _ => format!("Modified within {skip_recent_write_secs}s; skipped to prevent write race"),
                    }
                };
                outcome.skipped_runtime += 1;
                outcome.skipped_details.push(SkipEntry {
                    path: item.path.clone(),
                    name: item.name.clone(),
                    reason,
                });
                continue;
            }
        }

        let on_original_volume = |outcome: &mut CleanOutcome| {
            if volume_ok(&item.path) {
                return true;
            }
            outcome.skipped_runtime += 1;
            outcome.skipped_details.push(SkipEntry {
                path: item.path.clone(),
                name: item.name.clone(),
                reason: crate::i18n::tr("磁盘已变化，请重新扫描", "Volume changed. Rescan first.")
                    .into(),
            });
            false
        };
        // 第 4 道安全锁：无依赖清单的 Python 环境自动导出冻结清单
        let mut backup_path = None;
        if plan.backup_deps && item.needs_dep_backup {
            if !on_original_volume(&mut outcome) {
                continue;
            }
            match backup_python_deps(&item.path, &backup_dir, &item.name) {
                Ok(Some(bp)) => {
                    outcome.backups_created.push(bp.clone());
                    backup_path = Some(bp);
                }
                Ok(None) => {}
                Err(e) => {
                    outcome
                        .errors
                        .push(format!("{}: 依赖备份失败({e})，已跳过删除", item.name));
                    outcome.failed += 1;
                    continue;
                }
            }
        }

        // 第 5 道安全锁：执行回收（延迟隔离 / 系统废纸篓 / 彻底释放）并落盘审计
        if !on_original_volume(&mut outcome) {
            continue;
        }
        let res = match plan.mode {
            CleanMode::Quarantine => quarantine_store
                .quarantine_item(item, config.quarantine.retention_hours, Utc::now())
                .map(|record| outcome.quarantine_ids.push(record.id)),
            CleanMode::Trash => move_to_trash(&item.path),
            CleanMode::Permanent => remove_permanent(&item.path),
        };

        match res {
            Ok(()) => {
                outcome.succeeded += 1;
                outcome.succeeded_paths.push(item.path.clone());
                if plan.mode == CleanMode::Quarantine {
                    outcome.quarantined_bytes =
                        outcome.quarantined_bytes.saturating_add(item.size_bytes);
                } else {
                    outcome.freed_bytes = outcome.freed_bytes.saturating_add(item.size_bytes);
                }
                if write_audit {
                    let status = if plan.mode == CleanMode::Quarantine {
                        "quarantined"
                    } else {
                        "ok"
                    };
                    let _ = append_audit_with(&AuditRecord {
                        timestamp: Utc::now(),
                        action,
                        mode: Some(plan.mode),
                        target_path: Some(item.path.clone()),
                        target_name: item.name.clone(),
                        bytes: item.size_bytes,
                        backup_path,
                        status: status.to_string(),
                        message: item.reason.clone(),
                    }, quarantine_store.audit_log_path());
                }
            }
            Err(err) => {
                outcome.failed += 1;
                outcome.errors.push(format!("{}: {err}", item.name));
                if write_audit {
                    let _ = append_audit_with(&AuditRecord {
                        timestamp: Utc::now(),
                        action,
                        mode: Some(plan.mode),
                        target_path: Some(item.path.clone()),
                        target_name: item.name.clone(),
                        bytes: item.size_bytes,
                        backup_path,
                        status: "error".to_string(),
                        message: err,
                    }, quarantine_store.audit_log_path());
                }
            }
        }
    }

    outcome
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recent_write_detects_nested_file_when_root_mtime_old() {
        let tmp = tempfile::TempDir::new().unwrap();
        let root = tmp.path().join("target");
        let sub = root.join("debug");
        fs::create_dir_all(&sub).unwrap();
        fs::write(sub.join("out.o"), b"obj").unwrap();

        let old = SystemTime::now() - Duration::from_secs(3600);
        for dir in [&root, &sub] {
            let times = fs::FileTimes::new().set_modified(old);
            fs::File::open(dir).unwrap().set_times(times).unwrap();
        }

        assert_eq!(recent_write_within(&root, 60, Duration::from_millis(200)), RecentWrite::Modified);
        assert_eq!(recent_write_within(&root, 60, Duration::ZERO), RecentWrite::TimedOut);

        let times = fs::FileTimes::new().set_modified(old);
        fs::File::open(sub.join("out.o"))
            .unwrap()
            .set_times(times)
            .unwrap();
        assert_eq!(recent_write_within(&root, 60, Duration::from_millis(200)), RecentWrite::Quiet);
    }
}

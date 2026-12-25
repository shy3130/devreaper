use crate::config::Config;
use crate::domain::tmp::TmpVolumeStats;
use crate::domain::{TmpDisposition, TmpEntry, TmpGroup, TmpRoot, stable_path_id};
use crate::i18n::is_zh;
use crate::platform::disk::path_dev_id;
use crate::platform::open_files::OpenFileSnapshot;
use crate::platform::process::ProcessSnapshot;
use crate::scanner::tmp_scanner::RawTmpEntry;
use chrono::{DateTime, Duration, Utc};
use std::collections::HashMap;
use std::path::PathBuf;

/// 将原始临时目录条目按 (Root, GroupKey) 聚合，并应用保留最新 N 批 + 冷却期 + 进程锁规则
pub fn build_tmp_groups(
    raw_entries: Vec<RawTmpEntry>,
    config: &Config,
    procs: &ProcessSnapshot,
    open_files: &OpenFileSnapshot,
    now: DateTime<Utc>,
) -> (Vec<TmpGroup>, u64) {
    build_tmp_groups_with_stats(
        raw_entries,
        config,
        procs,
        open_files,
        now,
        &mut HashMap::new(),
    )
}

pub(crate) fn build_tmp_groups_with_stats(
    raw_entries: Vec<RawTmpEntry>,
    config: &Config,
    procs: &ProcessSnapshot,
    open_files: &OpenFileSnapshot,
    now: DateTime<Utc>,
    by_device: &mut HashMap<u64, TmpVolumeStats>,
) -> (Vec<TmpGroup>, u64) {
    let targets: Vec<PathBuf> = raw_entries.iter().map(|e| e.path.clone()).collect();
    let open_map = open_files.pids_holding_targets(&targets);

    let cutoff_24h = now - Duration::hours(24);
    let mut last_24h_bytes: u64 = 0;

    let mut grouped: HashMap<(TmpRoot, String), Vec<TmpEntry>> = HashMap::new();

    for raw in raw_entries {
        let dev_id = path_dev_id(&raw.path);
        if raw.modified_at.is_some_and(|t| t >= cutoff_24h) {
            let stats = by_device.entry(dev_id).or_default();
            stats.last_24h_bytes = stats.last_24h_bytes.saturating_add(raw.size.bytes);
            last_24h_bytes = last_24h_bytes.saturating_add(raw.size.bytes);
        }

        let mut active_procs = procs.matches_dir(&raw.path);
        if let Some(open_pids) = open_map.get(&raw.path) {
            for pid in open_pids {
                if !active_procs.iter().any(|p| p.pid == *pid) {
                    active_procs.push(procs.hit_for_pid(*pid));
                }
            }
        }
        active_procs.sort_by_key(|p| p.pid);
        let pids: Vec<u32> = active_procs.iter().map(|p| p.pid).collect();

        let entry = TmpEntry {
            id: stable_path_id(&raw.path),
            name: raw.name,
            dev_id,
            path: raw.path,
            root: raw.root,
            group_key: raw.group_key.clone(),
            size_bytes: raw.size.bytes,
            file_count: raw.size.file_count,
            modified_at: raw.modified_at,
            disposition: TmpDisposition::Reclaimable, // 下面分组后精确赋值
            reason: String::new(),
            active_pids: pids,
            active_procs,
        };

        grouped.entry((raw.root, raw.group_key)).or_default().push(entry);
    }

    let keep_latest = config.tmp.keep_latest_per_group;
    let min_idle_secs = (config.tmp.min_idle_minutes * 60) as i64;
    let max_keep_age_secs = (config.tmp.max_keep_age_hours * 3600) as i64;

    let mut groups: Vec<TmpGroup> = grouped
        .into_iter()
        .map(|((root, group_key), mut entries)| {
            // 按修改时间倒序（最新在前）
            entries.sort_by_key(|item| std::cmp::Reverse(item.modified_at));
            let is_pattern_group = group_key.ends_with('*');

            let mut kept_slots = 0usize;
            for entry in &mut entries {
                if !entry.active_pids.is_empty() {
                    entry.disposition = TmpDisposition::LockedByProcess;
                    entry.reason = if is_zh() {
                        format!("正被 {} 个进程占用", entry.active_pids.len())
                    } else {
                        format!("Held by {} active process(es)", entry.active_pids.len())
                    };
                    continue;
                }

                let Some(modified_at) = entry.modified_at else {
                    entry.disposition = TmpDisposition::CoolingDown;
                    entry.reason = if is_zh() {
                        "无法确认修改时间，保守保留".to_string()
                    } else {
                        "Modification time unknown; kept conservatively".to_string()
                    };
                    kept_slots += 1;
                    continue;
                };
                let age_secs = (now - modified_at).num_seconds().max(0);

                if age_secs < min_idle_secs {
                    entry.disposition = TmpDisposition::CoolingDown;
                    entry.reason = if is_zh() {
                        format!(
                            "{} 分钟前刚修改（冷却期 {} 分钟）",
                            age_secs / 60,
                            config.tmp.min_idle_minutes
                        )
                    } else {
                        format!(
                            "Modified {}m ago (cooldown {}m)",
                            age_secs / 60,
                            config.tmp.min_idle_minutes
                        )
                    };
                    kept_slots += 1;
                    continue;
                }

                // 即使在“保留最新 N 批”窗口内，若超过 max_keep_age_hours（默认 24h）未变动且属于任务临时目录，也视为已完结历史批次可回收
                let expired_keep = age_secs >= max_keep_age_secs
                    && (root == TmpRoot::PrivateTmp || is_pattern_group);

                if kept_slots < keep_latest && !expired_keep {
                    entry.disposition = TmpDisposition::KeepLatest;
                    entry.reason = if is_zh() {
                        format!("保留最新 {keep_latest} 批保护窗口")
                    } else {
                        format!("Protected in latest-{keep_latest} window")
                    };
                    kept_slots += 1;
                    continue;
                }

                entry.disposition = TmpDisposition::Reclaimable;
                entry.reason = if expired_keep {
                    if is_zh() {
                        format!(
                            "超过 {} 小时未变动且无进程占用（已静默 {} 小时）",
                            config.tmp.max_keep_age_hours,
                            age_secs / 3600
                        )
                    } else {
                        format!(
                            "Idle > {}h with no active process ({}h idle)",
                            config.tmp.max_keep_age_hours,
                            age_secs / 3600
                        )
                    }
                } else if age_secs < 3600 {
                    if is_zh() {
                        format!("已静默 {} 分钟且无进程占用", age_secs / 60)
                    } else {
                        format!("Idle {}m with no active process", age_secs / 60)
                    }
                } else if is_zh() {
                    format!("已静默 {} 小时且无进程占用", age_secs / 3600)
                } else {
                    format!("Idle {}h with no active process", age_secs / 3600)
                };
            }

            TmpGroup::from_entries(root, group_key, entries)
        })
        // 过滤零碎噪音小组（< 1 MiB 且少于 10 项），保持界面清爽聚焦真正的大头
        .filter(|g| g.total_bytes >= 1024 * 1024 || g.item_count >= 10 || g.locked_count > 0)
        .collect();

    groups.sort_by_key(|item| std::cmp::Reverse(item.total_bytes));
    (groups, last_24h_bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scanner::size::DirSize;

    #[test]
    fn keeps_latest_n_and_marks_older_reclaimable() {
        let now = Utc::now();
        let cfg = Config::default(); // keep_latest = 3, min_idle = 30m
        let mut raw = Vec::new();
        for i in 0..5 {
            raw.push(RawTmpEntry {
                name: format!("longteng{i}.ABC12345"),
                path: PathBuf::from(format!("/private/tmp/longteng{i}.ABC12345")),
                root: TmpRoot::PrivateTmp,
                group_key: "longteng*".into(),
                size: DirSize {
                    bytes: 1_000_000,
                    file_count: 10,
                    latest_mtime: None,
                },
                modified_at: Some(now - Duration::hours(i + 2)),
            });
        }

        let (groups, _) = build_tmp_groups(
            raw,
            &cfg,
            &ProcessSnapshot::default(),
            &OpenFileSnapshot::default(),
            now,
        );
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].item_count, 5);
        assert_eq!(groups[0].reclaimable_count, 2);
        assert_eq!(groups[0].reclaimable_bytes, 2_000_000);
    }

    #[test]
    fn unknown_mtime_is_never_reclaimable() {
        let now = Utc::now();
        let mut cfg = Config::default();
        cfg.tmp.keep_latest_per_group = 0;
        cfg.tmp.min_idle_minutes = 0;
        let raw = vec![RawTmpEntry {
            name: "unknownmtime.ABC12345".into(),
            path: PathBuf::from("/private/tmp/unknownmtime.ABC12345"),
            root: TmpRoot::PrivateTmp,
            group_key: "unknownmtime*".into(),
            size: DirSize {
                bytes: 2_000_000,
                file_count: 1,
                latest_mtime: None,
            },
            modified_at: None,
        }];
        let (groups, _) = build_tmp_groups(
            raw,
            &cfg,
            &ProcessSnapshot::default(),
            &OpenFileSnapshot::default(),
            now,
        );
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].reclaimable_count, 0);
        assert_eq!(groups[0].entries[0].disposition, TmpDisposition::CoolingDown);
    }
}

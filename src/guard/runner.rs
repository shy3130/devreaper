use crate::analyzer::build_tmp_groups;
use crate::cleaner::audit::truncate_text_log_if_large;
use crate::cleaner::{QuarantineStore, append_audit, plan_from_tmp_entries};
use crate::config::Config;
use crate::domain::{AuditAction, AuditRecord, CleanMode, TmpDisposition, TmpEntry, format_bytes};
use crate::guard::history::ActivityLedger;
use crate::i18n::{is_zh, tr};
use crate::platform::disk::{monitored_disks_for_paths, volume_key, volume_matches};
use crate::platform::notify::send_notification;
use crate::platform::open_files::OpenFileSnapshot;
use crate::platform::process::ProcessSnapshot;
use crate::scanner::size::SizeCache;
use crate::scanner::tmp_scanner::{configured_tmp_roots, scan_tmp_roots};
use chrono::Utc;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

#[derive(Debug, Clone)]
pub struct GuardCycleReport {
    pub disk_available_bytes: u64,
    pub tmp_total_bytes: u64,
    pub reaped_items: usize,
    pub freed_bytes: u64,
    pub quarantined_bytes: u64,
    pub purged_quarantine_items: usize,
    pub purged_quarantine_bytes: u64,
    pub low_disk_alerted: bool,
}

fn reap_mode(configured: &str, available: u64, emergency_threshold: u64) -> CleanMode {
    if available < emergency_threshold {
        return CleanMode::Permanent;
    }
    match configured {
        "trash" => CleanMode::Trash,
        "permanent" => CleanMode::Permanent,
        _ => CleanMode::Quarantine,
    }
}

pub struct GuardEngine {
    config: Config,
    config_mtime: Option<SystemTime>,
    size_cache: SizeCache,
    ledger: ActivityLedger,
    last_low_disk_notify: HashMap<PathBuf, Instant>,
    last_reap_notify: Option<Instant>,
}

impl GuardEngine {
    pub fn new(config: Config) -> Self {
        let config_mtime = fs::metadata(Config::config_path())
            .ok()
            .and_then(|m| m.modified().ok());
        Self {
            config,
            config_mtime,
            size_cache: SizeCache::default(),
            ledger: ActivityLedger::load(),
            last_low_disk_notify: HashMap::new(),
            last_reap_notify: None,
        }
    }

    /// 检查 `config.toml` 修改时间，若用户通过 TUI 或手动更新了配置则自动热重载，无需重启守护进程
    pub fn reload_config_if_changed(&mut self) -> bool {
        let current_mtime = fs::metadata(Config::config_path())
            .ok()
            .and_then(|m| m.modified().ok());
        if current_mtime != self.config_mtime {
            if let Ok(config) = Config::read_checked() {
                self.config = config;
                self.config_mtime = current_mtime;
                return true;
            }
        }
        false
    }

    /// 执行单次轻量巡检（不遍历全盘，未改动目录零 I/O，支持多卷分别预警）
    pub fn run_once(&mut self, dry_run: bool) -> GuardCycleReport {
        if !dry_run && let Err(e) = Config::read_checked() {
            eprintln!(
                "[{}] config.toml 读取/解析失败，本轮跳过自动回收与清除: {e}",
                Utc::now().format("%Y-%m-%d %H:%M:%S")
            );
            let watch_paths = self.config.resolved_project_roots();
            let disk_available_bytes = monitored_disks_for_paths(&watch_paths)
                .iter()
                .map(|d| d.available_bytes)
                .min()
                .unwrap_or(u64::MAX);
            return GuardCycleReport {
                disk_available_bytes,
                tmp_total_bytes: 0,
                reaped_items: 0,
                freed_bytes: 0,
                quarantined_bytes: 0,
                purged_quarantine_items: 0,
                purged_quarantine_bytes: 0,
                low_disk_alerted: false,
            };
        }
        let now = Utc::now();
        let procs = ProcessSnapshot::capture();

        // 1. 轻记录正在运行的虚拟环境到活跃账本（零磁盘扫描，仅扫进程 exe/cmd 路径）
        if !dry_run {
            self.record_active_envs_from_procs(&procs, now);
            self.ledger.flush_if_needed(false);
        }

        // 1.5 先清理已到期的延迟隔离仓项目；若某卷已跌破急救红线，优先穿透清空该卷隔离仓保底不爆盘
        let q_store = QuarantineStore::default_store();
        let mut purged_quarantine_items = 0usize;
        let mut purged_quarantine_bytes = 0u64;
        if !dry_run {
            let exp = q_store.purge_expired(now, true);
            purged_quarantine_items += exp.purged_count;
            purged_quarantine_bytes = purged_quarantine_bytes.saturating_add(exp.freed_bytes);
        } else {
            for item in q_store.list_items() {
                if item.is_expired(now) {
                    purged_quarantine_items += 1;
                    purged_quarantine_bytes =
                        purged_quarantine_bytes.saturating_add(item.size_bytes);
                }
            }
        }

        // 2. 多卷低磁盘水位预警（监控主盘 + 配置的 project_roots + /tmp/$TMPDIR 所在的所有卷）
        let mut watch_paths = self.config.resolved_project_roots();
        for (_, p) in configured_tmp_roots(&self.config) {
            watch_paths.push(p);
        }
        let disks = monitored_disks_for_paths(&watch_paths);
        let disk_available_bytes = disks
            .iter()
            .map(|d| d.available_bytes)
            .min()
            .unwrap_or(u64::MAX);

        let mut low_disk_alerted = false;
        let low_threshold = (self.config.guard.low_disk_alert_gb * 1024.0 * 1024.0 * 1024.0) as u64;
        let emergency_threshold =
            (self.config.quarantine.emergency_free_gb * 1024.0 * 1024.0 * 1024.0) as u64;
        let volumes: HashMap<_, _> = disks
            .iter()
            .filter(|d| {
                d.dev_id != 0 && crate::platform::disk::path_dev_id(&d.mount_point) == d.dev_id
            })
            .map(|d| (d.dev_id, (volume_key(&d.mount_point), d.available_bytes)))
            .collect();
        let cooldown = Duration::from_secs(self.config.guard.notify_cooldown_minutes * 60);

        for disk in &disks {
            if disk.available_bytes < emergency_threshold
                && !dry_run
                && volumes
                    .get(&disk.dev_id)
                    .is_some_and(|(key, _)| volume_matches(&disk.mount_point, key))
            {
                let need = emergency_threshold.saturating_sub(disk.available_bytes)
                    + (5 * 1024 * 1024 * 1024);
                let emg = q_store.purge_emergency(Some(disk.dev_id), need, true);
                purged_quarantine_items += emg.purged_count;
                purged_quarantine_bytes = purged_quarantine_bytes.saturating_add(emg.freed_bytes);
            }
            if disk.available_bytes < low_threshold {
                let can_notify = self
                    .last_low_disk_notify
                    .get(&disk.mount_point)
                    .is_none_or(|t| t.elapsed() >= cooldown);
                if can_notify {
                    low_disk_alerted = true;
                    if !dry_run {
                        self.last_low_disk_notify
                            .insert(disk.mount_point.clone(), Instant::now());
                    }
                    let msg = if is_zh() {
                        format!(
                            "磁盘 {} ({}) 可用空间仅剩 {}（警戒线 {:.0} GiB），建议运行 devreaper 排查",
                            disk.name,
                            disk.mount_point.display(),
                            format_bytes(disk.available_bytes),
                            self.config.guard.low_disk_alert_gb
                        )
                    } else {
                        format!(
                            "Low disk on {} ({}): {} free (threshold {:.0} GiB). Run `devreaper`.",
                            disk.name,
                            disk.mount_point.display(),
                            format_bytes(disk.available_bytes),
                            self.config.guard.low_disk_alert_gb
                        )
                    };
                    if !dry_run {
                        send_notification(
                            tr("devreaper 磁盘空间预警", "devreaper Low Disk Alert"),
                            &msg,
                        );
                        let _ = append_audit(&AuditRecord {
                            timestamp: now,
                            action: AuditAction::LowDiskAlert,
                            mode: None,
                            target_path: Some(disk.mount_point.clone()),
                            target_name: format!("disk:{}", disk.name),
                            bytes: disk.available_bytes,
                            backup_path: None,
                            status: "alert".to_string(),
                            message: msg,
                        });
                    }
                }
            }
        }

        // 3. 用 mtime 体积缓存轻量统计 /private/tmp 与 $TMPDIR
        let tmp_raw = scan_tmp_roots(&self.config, Some(&mut self.size_cache));
        let tmp_total_bytes: u64 = tmp_raw.entries.iter().map(|e| e.size.bytes).sum();
        let tmp_limit_bytes = (self.config.guard.tmp_max_gb * 1024.0 * 1024.0 * 1024.0) as u64;

        let mut reaped_items = 0usize;
        let mut freed_bytes = 0u64;
        let mut quarantined_bytes = 0u64;

        // 4. 仅当超过上限水位时才做 open_files 检查并按最旧优先滚删至上限的 75%（防震荡滞回）
        if tmp_total_bytes > tmp_limit_bytes {
            let open_files = OpenFileSnapshot::capture_current_user();
            if open_files.degraded && !dry_run {
                return GuardCycleReport {
                    disk_available_bytes,
                    tmp_total_bytes,
                    reaped_items: 0,
                    freed_bytes: 0,
                    quarantined_bytes: 0,
                    purged_quarantine_items,
                    purged_quarantine_bytes,
                    low_disk_alerted,
                };
            }
            let (groups, _) =
                build_tmp_groups(tmp_raw.entries, &self.config, &procs, &open_files, now);

            let mut reclaimable: Vec<&TmpEntry> = groups
                .iter()
                .flat_map(|g| g.entries.iter())
                .filter(|e| {
                    e.disposition == TmpDisposition::Reclaimable && volumes.contains_key(&e.dev_id)
                })
                .collect();
            // 最旧优先回收
            reclaimable.sort_by_key(|a| a.modified_at);

            let target_after = (tmp_limit_bytes as f64 * 0.75) as u64;
            let need_to_free = tmp_total_bytes.saturating_sub(target_after);

            let mut picked = Vec::new();
            let mut planned_free = 0u64;
            for entry in reclaimable {
                picked.push(entry);
                planned_free = planned_free.saturating_add(entry.size_bytes);
                if planned_free >= need_to_free {
                    break;
                }
            }

            // Keep the configured global temp budget and oldest-first order.
            // Only a file on the low volume itself may bypass quarantine.
            let mut by_device: HashMap<u64, Vec<&TmpEntry>> = HashMap::new();
            for entry in picked {
                by_device.entry(entry.dev_id).or_default().push(entry);
            }
            for (dev, entries) in by_device {
                let Some((key, available)) = volumes.get(&dev) else {
                    continue;
                };
                let mode = reap_mode(
                    &self.config.guard.auto_reap_mode,
                    *available,
                    emergency_threshold,
                );
                let plan = plan_from_tmp_entries(&entries, mode, false, &self.config);
                if dry_run {
                    reaped_items += plan.items.len();
                    if mode == CleanMode::Quarantine {
                        quarantined_bytes += plan.total_reclaim_bytes();
                    } else {
                        freed_bytes += plan.total_reclaim_bytes();
                    }
                } else if !plan.items.is_empty() {
                    let outcome = crate::cleaner::executor::execute_on_volume_in_store(
                        &plan,
                        AuditAction::GuardAutoReap,
                        &self.config,
                        60,
                        true,
                        Some(key),
                        None,
                        true,
                    );
                    reaped_items += outcome.succeeded;
                    freed_bytes += outcome.freed_bytes;
                    quarantined_bytes += outcome.quarantined_bytes;
                }
            }

            if !dry_run
                && reaped_items > 0
                && self
                    .last_reap_notify
                    .is_none_or(|t| t.elapsed() >= cooldown)
            {
                self.last_reap_notify = Some(Instant::now());
                let quarantined = format_bytes(quarantined_bytes);
                let freed = format_bytes(freed_bytes);
                let msg = if is_zh() {
                    format!(
                        "临时目录超限，处理 {reaped_items} 项，隔离 {quarantined}，回收 {freed}"
                    )
                } else {
                    format!(
                        "Temp limit exceeded. {reaped_items} items processed, {quarantined} quarantined, {freed} reclaimed"
                    )
                };
                send_notification(tr("devreaper 自动清理", "devreaper Auto Temp Reap"), &msg);
            }
        }

        GuardCycleReport {
            disk_available_bytes,
            tmp_total_bytes,
            reaped_items,
            freed_bytes,
            quarantined_bytes,
            purged_quarantine_items,
            purged_quarantine_bytes,
            low_disk_alerted,
        }
    }

    pub fn run_loop(&mut self, stop: Arc<AtomicBool>) {
        let data_dir = Config::data_dir();
        if let Err(e) = fs::create_dir_all(&data_dir) {
            eprintln!("无法创建 guard 数据目录: {e}");
            return;
        }
        let Some(_lock) = try_acquire_guard_lock(&data_dir.join("guard.lock")) else {
            eprintln!("已有另一个 guard run 实例在运行，本实例退出");
            return;
        };
        let guard_log = Config::guard_log_path();
        while !stop.load(Ordering::Relaxed) {
            if self.reload_config_if_changed() {
                eprintln!(
                    "[{}] config.toml changed; hot-reloaded guard rules (tmp_max={} GiB, interval={}s)",
                    Utc::now().format("%Y-%m-%d %H:%M:%S"),
                    self.config.guard.tmp_max_gb,
                    self.config.guard.interval_seconds,
                );
            }
            truncate_text_log_if_large(&guard_log, 2 * 1024 * 1024, 256 * 1024);

            let report = self.run_once(false);
            eprintln!(
                "[{}] guard tick: free={}, tmp={}, reaped={} ({})",
                Utc::now().format("%Y-%m-%d %H:%M:%S"),
                format_bytes(report.disk_available_bytes),
                format_bytes(report.tmp_total_bytes),
                report.reaped_items,
                format_bytes(report.freed_bytes + report.quarantined_bytes),
            );

            let interval_secs = self.config.guard.interval_seconds.max(15);
            for _ in 0..interval_secs {
                if stop.load(Ordering::Relaxed) {
                    break;
                }
                thread::sleep(Duration::from_secs(1));
            }
        }
        self.ledger.flush_if_needed(true);
    }

    fn record_active_envs_from_procs(
        &mut self,
        procs: &ProcessSnapshot,
        now: chrono::DateTime<Utc>,
    ) {
        for p in &procs.procs {
            if let Some(exe) = &p.exe
                && let Some(env_root) = extract_venv_root(exe)
            {
                self.ledger.record_seen(&env_root, now);
            }
        }
    }
}

fn try_acquire_guard_lock(path: &Path) -> Option<fs::File> {
    let file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)
        .ok()?;
    file.try_lock().ok()?;
    Some(file)
}

/// 从可执行文件路径（如 `.../project/.venv/bin/python3`）反推虚拟环境根目录
fn extract_venv_root(exe: &Path) -> Option<PathBuf> {
    let mut cur = exe.parent()?;
    while let Some(name) = cur.file_name().and_then(|n| n.to_str()) {
        if name == ".venv" || name == "venv" || cur.join("pyvenv.cfg").is_file() {
            return Some(cur.to_path_buf());
        }
        cur = cur.parent()?;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn emergency_applies_only_to_the_affected_volume() {
        assert_eq!(reap_mode("quarantine", 14, 15), CleanMode::Permanent);
        assert_eq!(reap_mode("quarantine", 15, 15), CleanMode::Quarantine);
        assert_eq!(reap_mode("trash", 120, 15), CleanMode::Trash);
        assert_eq!(reap_mode("permanent", 120, 15), CleanMode::Permanent);
    }

    #[test]
    fn guard_lock_excludes_second_holder_until_released() {
        let dir = tempfile::tempdir().unwrap();
        let lock_path = dir.path().join("guard.lock");
        let first = try_acquire_guard_lock(&lock_path).expect("first lock");
        assert!(try_acquire_guard_lock(&lock_path).is_none());
        drop(first);
        assert!(try_acquire_guard_lock(&lock_path).is_some());
    }
}

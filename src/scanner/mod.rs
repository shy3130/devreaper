pub mod dev_cache;
pub mod env_advise;
pub mod env_detector;
pub(crate) mod outputs;
pub(crate) mod ports;
pub mod runtime_detector;
pub mod size;
pub mod storage;
pub mod tmp_scanner;
pub mod worktrees;

use crate::analyzer::{analyze_envs, tmp_policy::build_tmp_groups_with_stats};
use crate::config::Config;
use crate::domain::ScanReport;
use crate::domain::tmp::TmpVolumeStats;
use crate::guard::history::ActivityLedger;
use crate::i18n::tr;
use crate::platform::disk::list_disks;
use crate::platform::open_files::OpenFileSnapshot;
use crate::platform::process::{ProcessSnapshot, ScheduledTaskIndex};
use crate::scanner::size::SizeCache;
use chrono::Utc;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Instant;

#[derive(Debug, Clone)]
pub enum ScanProgress {
    Stage(&'static str),
    Done(ScanReport, HashMap<u64, TmpVolumeStats>),
    Error(String),
}

#[derive(Debug, Clone, Copy)]
pub struct ScanOptions {
    pub scan_runtimes: bool,
    pub scan_envs: bool,
    pub scan_tmp: bool,
    pub scan_caches: bool,
    pub check_open_files: bool,
}

impl Default for ScanOptions {
    fn default() -> Self {
        Self {
            scan_runtimes: true,
            scan_envs: true,
            scan_tmp: true,
            scan_caches: true,
            check_open_files: true,
        }
    }
}

#[derive(Debug, Default)]
pub struct SharedCaches {
    volumes: Mutex<std::collections::BTreeMap<std::path::PathBuf, String>>,
    pub envs_and_caches: Mutex<SizeCache>,
    pub tmp: Mutex<SizeCache>,
}

impl SharedCaches {
    pub(crate) fn sync_volumes(&self, current: &std::collections::BTreeMap<std::path::PathBuf, String>) {
        let mut previous = self.volumes.lock().unwrap_or_else(|e| e.into_inner());
        if *previous != *current {
            // A different volume may reuse both the path and the directory mtime.
            *self.envs_and_caches.lock().unwrap_or_else(|e| e.into_inner()) = SizeCache::default();
            *self.tmp.lock().unwrap_or_else(|e| e.into_inner()) = SizeCache::default();
            previous.clone_from(current);
        }
    }

    pub fn invalidate_cache(&self, path: &std::path::Path) {
        self.envs_and_caches.lock().unwrap_or_else(|e| e.into_inner()).invalidate(path);
    }
}

pub fn run_full_scan(
    config: &Config,
    opts: ScanOptions,
    on_progress: impl FnMut(&'static str),
) -> ScanReport {
    run_full_scan_cached(config, opts, None, on_progress)
}

pub fn run_full_scan_cached(
    config: &Config,
    opts: ScanOptions,
    shared_cache: Option<&Arc<SharedCaches>>,
    on_progress: impl FnMut(&'static str),
) -> ScanReport {
    run_full_scan_cached_with_stats(config, opts, shared_cache, on_progress).0
}

pub(crate) fn run_full_scan_cached_with_stats(
    config: &Config,
    opts: ScanOptions,
    shared_cache: Option<&Arc<SharedCaches>>,
    mut on_progress: impl FnMut(&'static str),
) -> (ScanReport, HashMap<u64, TmpVolumeStats>) {
    let start = Instant::now();
    let now = Utc::now();

    on_progress(tr("正在读取磁盘与进程快照...", "Reading disk & process snapshot..."));
    let disks = list_disks();
    let procs = ProcessSnapshot::capture();
    let open_files = if opts.check_open_files {
        OpenFileSnapshot::capture_current_user()
    } else {
        OpenFileSnapshot::default()
    };

    let envs = if opts.scan_envs {
        on_progress(tr("正在扫描虚拟环境与依赖目录...", "Scanning virtual environments..."));
        let raw_envs = if let Some(caches) = shared_cache {
            let mut guard = caches.envs_and_caches.lock().unwrap_or_else(|e| e.into_inner());
            env_detector::discover_all_envs_cached(config, Some(&mut guard))
        } else {
            env_detector::discover_all_envs(config)
        };
        on_progress(tr("正在进行 5 维健康度判定...", "Scoring environment health..."));
        let scheduled = ScheduledTaskIndex::collect();
        let ledger = ActivityLedger::load();
        analyze_envs(raw_envs, config, &procs, &open_files, &scheduled, &ledger, now)
    } else {
        Vec::new()
    };

    let runtimes = if opts.scan_runtimes {
        on_progress(tr(
            "正在盘点本机正式基础环境与工具链...",
            "Auditing system & official runtimes...",
        ));
        if let Some(caches) = shared_cache {
            let mut guard = caches.envs_and_caches.lock().unwrap_or_else(|e| e.into_inner());
            runtime_detector::scan_system_runtimes(&envs, Some(&mut guard))
        } else {
            runtime_detector::scan_system_runtimes(&envs, None)
        }
    } else {
        Vec::new()
    };

    let caches = if opts.scan_caches {
        on_progress(tr("正在统计可清理的开发缓存...", "Measuring cleanable developer caches..."));
        if let Some(caches) = shared_cache {
            let mut guard = caches.envs_and_caches.lock().unwrap_or_else(|e| e.into_inner());
            dev_cache::scan_dev_caches_cached(Some(&mut guard))
        } else {
            dev_cache::scan_dev_caches()
        }
    } else {
        Vec::new()
    };

    let (tmp_groups, tmp_protected_count, tmp_last_24h_bytes, by_device) = if opts.scan_tmp {
        on_progress(tr(
            "正在扫描系统临时目录与 $TMPDIR...",
            "Scanning system temp dir & $TMPDIR...",
        ));
        let mut raw_tmp = if let Some(caches) = shared_cache {
            let mut guard = caches.tmp.lock().unwrap_or_else(|e| e.into_inner());
            tmp_scanner::scan_tmp_roots(config, Some(&mut guard))
        } else {
            tmp_scanner::scan_tmp_roots(config, None)
        };
        let (groups, last_24h) = build_tmp_groups_with_stats(
            raw_tmp.entries,
            config,
            &procs,
            &open_files,
            now,
            &mut raw_tmp.by_device,
        );
        (groups, raw_tmp.protected_count, last_24h, raw_tmp.by_device)
    } else {
        (Vec::new(), 0, 0, HashMap::new())
    };

    let report = ScanReport {
        generated_at: now,
        duration_ms: start.elapsed().as_millis() as u64,
        disks,
        runtimes,
        envs,
        caches,
        tmp_groups,
        tmp_protected_count,
        tmp_last_24h_bytes,
    };
    (report, by_device)
}

use super::volumes::{combined_report, split_report, volume_keys};
use crate::cleaner::{QuarantineStore, plan_mixed, read_recent_audit};
use crate::config::Config;
use crate::domain::tmp::TmpVolumeStats;
use crate::domain::{
    AuditRecord, CacheEntry, CleanMode, CleanPlan, DiskUsage, EnvStatus, GuardStatus,
    QuarantineItem, ScanReport, TmpDisposition,
};
use crate::guard::GuardCycleReport;
use crate::i18n::{is_zh, tr};
use crate::platform::disk::{
    StorageSummary, combined_space, list_disks, path_dev_id, volume_matches,
};
use crate::platform::service::guard_status;
use chrono::{DateTime, Utc};
use ratatui::layout::Rect;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Overview,
    Envs,
    Temp,
    Caches,
    Guard,
}

impl Tab {
    pub const ALL: [Tab; 5] = [Tab::Overview, Tab::Envs, Tab::Temp, Tab::Caches, Tab::Guard];

    pub fn title(self) -> &'static str {
        match self {
            Self::Overview => tr("概览", "Overview"),
            Self::Envs => tr("虚拟环境", "Envs"),
            Self::Temp => tr("临时盘", "Temp"),
            Self::Caches => tr("开发缓存", "Caches"),
            Self::Guard => tr("防爆守卫", "Guard"),
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            Self::Overview => "◈",
            Self::Envs => "◉",
            Self::Temp => "◫",
            Self::Caches => "✦",
            Self::Guard => "❖",
        }
    }

    fn index(self) -> usize {
        Self::ALL.iter().position(|&tab| tab == self).unwrap()
    }

    pub fn key_hint(self) -> &'static str {
        const DIGITS: [&str; Tab::ALL.len()] = ["1", "2", "3", "4", "5"];
        DIGITS[self.index()]
    }

    pub fn from_key(key: char) -> Option<Self> {
        let index = key.to_digit(10)?.checked_sub(1)? as usize;
        Self::ALL.get(index).copied()
    }

    pub fn next(self) -> Self {
        Self::ALL[(self.index() + 1) % Self::ALL.len()]
    }

    pub fn prev(self) -> Self {
        Self::ALL[(self.index() + Self::ALL.len() - 1) % Self::ALL.len()]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EnvFilter {
    All,
    Cleanable,
    Running,
    Active,
    Official,
}

impl EnvFilter {
    pub const ALL: [EnvFilter; 5] = [
        EnvFilter::All,
        EnvFilter::Cleanable,
        EnvFilter::Running,
        EnvFilter::Active,
        EnvFilter::Official,
    ];

    pub fn next(self) -> Self {
        match self {
            Self::All => Self::Cleanable,
            Self::Cleanable => Self::Running,
            Self::Running => Self::Active,
            Self::Active => Self::Official,
            Self::Official => Self::All,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::All => tr("全部", "All"),
            Self::Cleanable => tr("待清理", "Cleanable"),
            Self::Running => tr("运行中", "Running"),
            Self::Active => tr("活跃", "Active"),
            Self::Official => tr("🛡 正式", "🛡 Official"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EnvListRow {
    Env(usize),
    Runtime(usize),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TmpRow {
    Group(usize),
    Entry(usize, usize),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModalAction {
    Confirm,
    Cancel,
    ToggleMode,
    ToggleBackup,
    SaveRules,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuardAction {
    RestoreOne,
    RestoreAll,
    PurgeOne,
    PurgeAll,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuardServiceAction {
    ToggleService,
    DryRun,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverviewTarget {
    GoTab(Tab),
    OpenClean,
    OpenCaches,
    CycleDisk,
    SelectDisk(usize),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DetailAction {
    ToggleSelect,
    ToggleExpand,
    ToggleDrawer,
    Reveal,
    ToggleWhitelist,
    ToggleFreeze,
    BackupDeps,
    OpenClean,
    CleanCache,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SidebarAction {
    OpenClean,
    Rescan,
    ClearSelection,
    CycleDisk,
}

#[derive(Debug, Clone)]
pub enum ModalState {
    ConfirmClean {
        plan: CleanPlan,
        devices: HashMap<PathBuf, u64>,
    },
    ConfirmPurgeAll {
        ids: Vec<String>,
        total_bytes: u64,
        expired_only: bool,
    },
    ConfirmPurgeOne {
        id: String,
        name: String,
        original_path: String,
        size_bytes: u64,
    },
    ConfirmRestoreAll {
        ids: Vec<String>,
        total_bytes: u64,
    },
    CacheClean {
        caches: Vec<CacheEntry>,
        cursor: usize,
    },
    EditRules {
        cursor: usize,
        draft: Box<Config>,
    },
    Help,
}

/// 每次渲染自动记录的精确热区，确保鼠标点击在中英文和任意窗口宽度下 100% 精准
#[derive(Debug, Default, Clone)]
pub struct UiHits {
    pub tab_rects: Vec<(Tab, Rect)>,
    pub sidebar_actions: Vec<(SidebarAction, Rect)>,
    pub lang_rect: Option<Rect>,
    pub help_rect: Option<Rect>,
    pub search_rect: Option<Rect>,
    pub env_filter_rects: Vec<(EnvFilter, Rect)>,
    pub list_rect: Option<Rect>,
    pub list_offset: usize,
    pub detail_rect: Option<Rect>,
    pub detail_action_rects: Vec<(DetailAction, Rect)>,
    pub cache_card_rect: Option<Rect>,
    pub overview_targets: Vec<(OverviewTarget, Rect)>,
    pub rules_card_rect: Option<Rect>,
    pub guard_service_rects: Vec<(GuardServiceAction, Rect)>,
    pub guard_action_rects: Vec<(GuardAction, Rect)>,
    pub modal_buttons: Vec<(ModalAction, Rect)>,
    pub modal_list_rect: Option<Rect>,
}

impl UiHits {
    pub fn clear(&mut self) {
        self.tab_rects.clear();
        self.sidebar_actions.clear();
        self.lang_rect = None;
        self.help_rect = None;
        self.search_rect = None;
        self.env_filter_rects.clear();
        self.list_rect = None;
        self.list_offset = 0;
        self.detail_rect = None;
        self.detail_action_rects.clear();
        self.cache_card_rect = None;
        self.overview_targets.clear();
        self.rules_card_rect = None;
        self.guard_service_rects.clear();
        self.guard_action_rects.clear();
        self.modal_buttons.clear();
        self.modal_list_rect = None;
    }
}

pub fn rect_contains(r: Rect, x: u16, y: u16) -> bool {
    x >= r.x && x < r.x.saturating_add(r.width) && y >= r.y && y < r.y.saturating_add(r.height)
}

/// A menu choice can represent several mounted volumes. It cannot be used as
/// a filesystem identity for cleanup.
pub struct DiskDisplay {
    pub name: String,
    pub available_bytes: u64,
    pub total_bytes: u64,
    pub used_bytes: u64,
}

pub struct AppState {
    pub config: Config,
    pub tab: Tab,
    /// All views and selection/cleanup paths use this same disk-scoped snapshot.
    pub report: Option<Arc<ScanReport>>,
    reports: HashMap<u64, Arc<ScanReport>>,
    pub(super) volume_keys: BTreeMap<PathBuf, String>,
    pub(super) rescan_pending: bool,
    pub scanning: bool,
    pub scan_stage: String,
    pub spinner_tick: usize,
    /// 全局微动效帧计数器（~15 FPS，驱动呼吸灯、流光进度条与平滑缓动）
    pub ui_tick: usize,
    /// 磁盘与小进度条展开缓动系数（0.0 -> 1.0）
    pub bar_anim: f64,
    /// 切页微高亮倒计时帧
    pub tab_flash: u8,

    // Real-time lightweight multi-disk monitoring (statvfs every 2s, zero directory walk)
    pub live_disks: Vec<DiskUsage>,
    space: StorageSummary,
    // All uses index live_disks.len() and appears first in the picker.
    pub active_disk_idx: usize,
    pub hovered_disk: Option<usize>,
    pub disk_delta_bytes: i64,
    pub last_disk_poll: Instant,

    // Optional periodic full rescan (60s)
    pub auto_rescan: bool,
    pub last_full_scan_done: Instant,

    // Envs tab state
    pub env_filter: EnvFilter,
    pub env_cursor: usize,
    pub selected_env_ids: HashSet<String>,

    // Temp tab state
    pub tmp_cursor: usize,
    pub expanded_tmp_groups: HashSet<usize>,
    pub selected_tmp_ids: HashSet<String>,

    // Caches tab state
    pub cache_cursor: usize,

    // Search & detail pane scrolling
    pub search_active: bool,
    pub search_query: String,
    pub detail_scroll: u16,
    pub detail_max_scroll: u16,
    /// 底部检查器抽屉折叠开关（按 `v` 或点抽屉右上角按钮切换，方便小屏全屏看表格）
    pub drawer_collapsed: bool,

    // Guard & Quarantine tab state
    pub guard_status: GuardStatus,
    pub guard_checking: bool,
    pub last_guard_check: Option<(DateTime<Utc>, GuardCycleReport)>,
    pub quarantine_items: Vec<QuarantineItem>,
    pub quarantine_unavailable: Vec<QuarantineItem>,
    quarantine_by_device: HashMap<u64, Vec<QuarantineItem>>,
    pub quarantine_cursor: usize,
    pub audit_logs: Vec<AuditRecord>,
    pub audit_cursor: usize,

    // Async operation indicators
    pub cleaning: bool,
    pub purging: bool,
    pub restoring: bool,
    pub cache_cleaning: bool,

    // Modal, layout hitboxes & feedback toast
    pub modal: Option<ModalState>,
    pub hits: UiHits,
    pub toast: Option<(String, bool, Instant)>,
    pub should_quit: bool,
}

impl AppState {
    pub fn new(config: Config) -> Self {
        Self::with_disks(config, list_disks())
    }

    fn with_disks(config: Config, initial_disks: Vec<DiskUsage>) -> Self {
        let volume_keys = volume_keys(&initial_disks);
        let count = initial_disks.len();
        let mut state = Self {
            config,
            tab: Tab::Overview,
            report: None,
            reports: HashMap::new(),
            volume_keys,
            rescan_pending: false,
            scanning: true,
            scan_stage: tr("正在初始化扫描引擎...", "Initializing scanner...").to_string(),
            spinner_tick: 0,
            ui_tick: 0,
            bar_anim: 0.0,
            tab_flash: 0,
            space: combined_space(&initial_disks),
            live_disks: initial_disks,
            active_disk_idx: if count > 1 { count } else { 0 },
            hovered_disk: None,
            disk_delta_bytes: 0,
            last_disk_poll: Instant::now(),
            auto_rescan: false,
            last_full_scan_done: Instant::now(),
            env_filter: EnvFilter::All,
            env_cursor: 0,
            selected_env_ids: HashSet::new(),
            tmp_cursor: 0,
            expanded_tmp_groups: HashSet::new(),
            selected_tmp_ids: HashSet::new(),
            cache_cursor: 0,
            search_active: false,
            search_query: String::new(),
            detail_scroll: 0,
            detail_max_scroll: 0,
            drawer_collapsed: false,
            guard_status: guard_status(),
            guard_checking: false,
            last_guard_check: None,
            quarantine_items: Vec::new(),
            quarantine_unavailable: Vec::new(),
            quarantine_by_device: HashMap::new(),
            quarantine_cursor: 0,
            audit_logs: read_recent_audit(30),
            audit_cursor: 0,
            cleaning: false,
            purging: false,
            restoring: false,
            cache_cleaning: false,
            modal: None,
            hits: UiHits::default(),
            toast: None,
            should_quit: false,
        };
        state.refresh_quarantine();
        state
    }

    pub fn set_toast(&mut self, msg: impl Into<String>, is_error: bool) {
        self.toast = Some((msg.into(), is_error, Instant::now()));
    }

    pub fn scroll_detail(&mut self, delta: i16) {
        if delta >= 0 {
            let next = self.detail_scroll.saturating_add(delta as u16);
            self.detail_scroll = next.min(self.detail_max_scroll);
        } else {
            self.detail_scroll = self.detail_scroll.saturating_sub(delta.unsigned_abs());
        }
    }

    pub fn reset_detail_scroll(&mut self) {
        self.detail_scroll = 0;
    }

    pub fn tick_animations(&mut self) {
        self.ui_tick = self.ui_tick.wrapping_add(1);
        if self.bar_anim < 0.999 {
            self.bar_anim += (1.0 - self.bar_anim) * 0.24;
            if self.bar_anim > 0.995 {
                self.bar_anim = 1.0;
            }
        }
        if self.tab_flash > 0 {
            self.tab_flash -= 1;
        }
    }

    pub fn on_tab_switched(&mut self) {
        self.search_active = false;
        self.hovered_disk = None;
        self.reset_detail_scroll();
        self.tab_flash = 6;
        if self.tab == Tab::Overview && self.report.is_some() {
            self.bar_anim = 0.25;
        }
    }

    pub fn toast_remaining_ratio(&self) -> f64 {
        self.toast
            .as_ref()
            .map(|(_, _, ts)| (1.0 - ts.elapsed().as_secs_f64() / 5.0).clamp(0.0, 1.0))
            .unwrap_or(0.0)
    }

    pub fn active_toast(&self) -> Option<(&str, bool)> {
        self.toast.as_ref().and_then(|(msg, is_err, ts)| {
            if ts.elapsed().as_secs() < 5 {
                Some((msg.as_str(), *is_err))
            } else {
                None
            }
        })
    }

    pub fn refresh_guard_info(&mut self) {
        self.guard_status = guard_status();
        self.refresh_quarantine();
        self.audit_logs = read_recent_audit(30);
        self.clamp_cursors();
    }

    pub fn quarantine_total_bytes(&self) -> u64 {
        self.quarantine_items.iter().map(|i| i.size_bytes).sum()
    }

    fn refresh_quarantine(&mut self) {
        let store = QuarantineStore::default_store();
        self.quarantine_unavailable = store.list_unavailable();
        self.quarantine_by_device.clear();
        for item in store.list_items() {
            self.quarantine_by_device
                .entry(item.dev_id)
                .or_default()
                .push(item);
        }
        self.show_active_quarantine();
    }

    fn show_active_quarantine(&mut self) {
        self.quarantine_items = self
            .scope_disks()
            .iter()
            .filter_map(|disk| self.quarantine_by_device.get(&disk.dev_id))
            .flatten()
            .cloned()
            .collect();
        self.quarantine_items
            .sort_by_key(|item| std::cmp::Reverse(item.quarantined_at));
        self.quarantine_cursor = self
            .quarantine_cursor
            .min(self.quarantine_items.len().saturating_sub(1));
    }

    pub fn apply_scan_report(&mut self, report: ScanReport) {
        self.update_disks(report.disks.clone());
        self.rescan_pending = false;
        self.apply_scan_with_stats(report, HashMap::new());
    }

    pub(super) fn apply_scan_with_stats(
        &mut self,
        report: ScanReport,
        stats: HashMap<u64, TmpVolumeStats>,
    ) {
        self.reports = split_report(report, &stats);
        self.report = self.active_report();
        self.scanning = false;
        self.scan_stage.clear();
        self.bar_anim = 0.08;
        self.last_full_scan_done = Instant::now();
        self.refresh_guard_info();
    }

    pub fn effective_disks(&self) -> &[DiskUsage] {
        &self.live_disks
    }

    pub fn effective_disk(&self) -> Option<&DiskUsage> {
        self.live_disks.get(self.active_disk_idx)
    }

    pub fn all_disks_selected(&self) -> bool {
        self.live_disks.len() > 1 && self.active_disk_idx == self.live_disks.len()
    }

    pub(super) fn scope_disks(&self) -> &[DiskUsage] {
        if self.all_disks_selected() {
            &self.live_disks
        } else {
            self.effective_disk().map_or(&[], std::slice::from_ref)
        }
    }

    pub(super) fn scoped_name(&self, dev: u64, name: &str) -> String {
        if self.all_disks_selected()
            && let Some(disk) = self.live_disks.iter().find(|d| d.dev_id == dev)
        {
            return format!("[{}] {name}", disk.name);
        }
        name.to_owned()
    }

    pub(super) fn drive_count(&self) -> Option<usize> {
        self.space.drive_count
    }

    pub(super) fn disk_option(&self, idx: usize) -> Option<DiskDisplay> {
        if self.live_disks.len() > 1 && idx == self.live_disks.len() {
            return Some(DiskDisplay {
                name: tr("全部磁盘", "All volumes").into(),
                total_bytes: self.space.total_bytes,
                available_bytes: self.space.available_bytes,
                used_bytes: self
                    .space
                    .total_bytes
                    .saturating_sub(self.space.available_bytes),
            });
        }
        self.live_disks.get(idx).map(|disk| DiskDisplay {
            name: disk.name.clone(),
            total_bytes: disk.total_bytes,
            available_bytes: disk.available_bytes,
            used_bytes: disk.used_bytes,
        })
    }

    pub fn disk_display(&self) -> Option<DiskDisplay> {
        self.disk_option(self.active_disk_idx)
    }

    fn active_report(&self) -> Option<Arc<ScanReport>> {
        if self.all_disks_selected() {
            return combined_report(&self.live_disks, &self.reports);
        }
        self.reports.get(&self.effective_disk()?.dev_id).cloned()
    }

    pub(super) fn checked_volume_key(&mut self, dev_id: u64) -> Option<String> {
        if let Some(disk) = self.scope_disks().iter().find(|d| d.dev_id == dev_id)
            && let Some(key) = self.volume_keys.get(&disk.mount_point)
            && path_dev_id(&disk.mount_point) == dev_id
            && volume_matches(&disk.mount_point, key)
        {
            return Some(key.clone());
        }
        self.volume_changed();
        None
    }

    pub(super) fn volume_changed(&mut self) {
        self.modal = None;
        self.rescan_pending = true;
        self.set_toast(
            tr(
                "磁盘已变化，请重新扫描后确认",
                "Volume changed. Rescan and review.",
            ),
            true,
        );
    }

    /// Bind each previewed path to the original scanned volume. A missing or
    /// replaced target invalidates the preview before the worker is started.
    pub(super) fn checked_clean_volumes(
        &mut self,
        plan: &CleanPlan,
        devices: &HashMap<PathBuf, u64>,
    ) -> Option<HashMap<PathBuf, String>> {
        let mut keys = HashMap::new();
        let mut paths = HashMap::new();
        for item in &plan.items {
            let Some(&dev) = devices.get(&item.path) else {
                self.volume_changed();
                return None;
            };
            if let std::collections::hash_map::Entry::Vacant(entry) = keys.entry(dev) {
                entry.insert(self.checked_volume_key(dev)?);
            }
            let key = &keys[&dev];
            if !volume_matches(&item.path, key) {
                self.volume_changed();
                return None;
            }
            paths.insert(item.path.clone(), key.clone());
        }
        Some(paths)
    }

    pub(super) fn checked_vault_batches(
        &mut self,
        ids: &[String],
        expired_only: bool,
    ) -> Option<Vec<(String, Vec<String>)>> {
        // Re-read every participating vault before starting the first batch.
        // Each worker also rechecks its volume at the point of use.
        self.refresh_quarantine();
        let mut expected: HashSet<_> = ids.iter().collect();
        let mut batches = BTreeMap::<u64, Vec<String>>::new();
        let now = Utc::now();
        let mut unchanged = !ids.is_empty() && expected.len() == ids.len();
        for item in &self.quarantine_items {
            if expired_only && !item.is_expired(now) {
                continue;
            }
            unchanged &= expected.remove(&item.id);
            batches
                .entry(item.dev_id)
                .or_default()
                .push(item.id.clone());
        }
        if !unchanged || !expected.is_empty() {
            self.modal = None;
            self.set_toast(
                tr(
                    "隔离仓内容已变化，请重新确认",
                    "Quarantine changed. Review again.",
                ),
                true,
            );
            return None;
        }
        batches
            .into_iter()
            .map(|(dev, ids)| Some((self.checked_volume_key(dev)?, ids)))
            .collect()
    }

    fn reset_disk_view(&mut self) {
        self.selected_env_ids.clear();
        self.selected_tmp_ids.clear();
        self.expanded_tmp_groups.clear();
        self.env_cursor = 0;
        self.tmp_cursor = 0;
        self.cache_cursor = 0;
        self.quarantine_cursor = 0;
        self.detail_scroll = 0;
        self.detail_max_scroll = 0;
        self.hovered_disk = None;
        self.disk_delta_bytes = 0;
        self.bar_anim = 0.10;
        self.hits.clear();
        let modal_devs_present = |ids: &[String]| {
            self.quarantine_by_device.iter().any(|(dev, items)| {
                self.live_disks.iter().any(|d| d.dev_id == *dev)
                    && items.iter().any(|item| ids.contains(&item.id))
            }) || ids.is_empty()
        };
        let keep_modal = match &self.modal {
            None | Some(ModalState::Help | ModalState::EditRules { .. }) => true,
            Some(ModalState::ConfirmClean { devices, .. }) => devices
                .values()
                .all(|dev| self.live_disks.iter().any(|d| d.dev_id == *dev)),
            Some(ModalState::CacheClean { caches, .. }) => caches
                .iter()
                .all(|c| self.live_disks.iter().any(|d| d.dev_id == c.dev_id)),
            Some(ModalState::ConfirmPurgeOne { id, .. }) => {
                modal_devs_present(std::slice::from_ref(id))
            }
            Some(ModalState::ConfirmPurgeAll { ids, .. })
            | Some(ModalState::ConfirmRestoreAll { ids, .. }) => modal_devs_present(ids),
        };
        if !keep_modal {
            self.modal = None;
            self.set_toast(
                tr(
                    "相关磁盘已断开，已关闭失效的确认窗口",
                    "Volume disconnected; closed stale confirmation dialog",
                ),
                true,
            );
        }
    }

    pub fn select_disk(&mut self, idx: usize) -> Option<DiskDisplay> {
        let count = self.live_disks.len();
        if idx != self.active_disk_idx && (idx < count || (idx == count && count > 1)) {
            self.active_disk_idx = idx;
            self.reset_disk_view();
            self.report = self.active_report();
            self.show_active_quarantine();
        }
        self.disk_display()
    }

    pub fn cycle_active_disk(&mut self) -> Option<DiskDisplay> {
        let len = self.live_disks.len();
        if len < 2 {
            return self.disk_display();
        }
        self.select_disk((self.active_disk_idx + 1) % (len + 1))
    }

    pub fn poll_live_disk_if_due(&mut self) {
        if self.last_disk_poll.elapsed().as_secs() >= 2 {
            self.refresh_live_disks();
        }
    }

    pub fn refresh_live_disks(&mut self) {
        self.last_disk_poll = Instant::now();
        self.update_disks(list_disks());
    }

    fn update_disks(&mut self, fresh: Vec<DiskUsage>) {
        let keys = volume_keys(&fresh);
        let space = combined_space(&fresh);
        let keep_all = fresh.len() > 1 && (self.live_disks.is_empty() || self.all_disks_selected());
        let changed = keys != self.volume_keys;
        let previous = self.effective_disk();
        // A different drive can reuse a mount point, a device number, or both.
        let same = previous.and_then(|old| {
            fresh.iter().position(|disk| {
                disk.dev_id == old.dev_id
                    && disk.mount_point == old.mount_point
                    && keys.get(&disk.mount_point) == self.volume_keys.get(&old.mount_point)
            })
        });
        let delta = if keep_all {
            space.available_bytes as i128 - self.space.available_bytes as i128
        } else {
            same.zip(previous).map_or(0, |(idx, old)| {
                fresh[idx].available_bytes as i128 - old.available_bytes as i128
            })
        };
        if changed {
            self.rescan_pending = true;
            let unchanged = |id: &u64| {
                fresh.iter().any(|disk| {
                    disk.dev_id == *id
                        && keys.get(&disk.mount_point) == self.volume_keys.get(&disk.mount_point)
                })
            };
            self.quarantine_by_device.retain(|id, _| unchanged(id));
            self.reports.retain(|id, _| unchanged(id));
        }
        self.volume_keys = keys;
        self.space = space;
        self.live_disks = fresh;
        self.active_disk_idx = if keep_all {
            self.live_disks.len()
        } else {
            same.unwrap_or(0)
        };
        self.disk_delta_bytes = if delta.abs() >= 1024 * 1024 {
            delta.clamp(i64::MIN as i128, i64::MAX as i128) as i64
        } else {
            0
        };
        if same.is_none() && (!keep_all || changed) {
            self.reset_disk_view();
            self.report = self.active_report();
            self.show_active_quarantine();
        }
    }

    pub fn visible_caches(&self) -> impl Iterator<Item = &CacheEntry> {
        self.report.iter().flat_map(|r| r.visible_caches())
    }

    pub fn selected_cache(&self) -> Option<&CacheEntry> {
        self.visible_caches().nth(self.cache_cursor)
    }

    pub fn overview_cleanup_target(&self) -> Option<OverviewTarget> {
        let report = self.report.as_ref()?;
        if self.selected_count() > 0
            || report
                .envs
                .iter()
                .any(|e| e.status.is_cleanable_by_default())
            || report.tmp_groups.iter().any(|g| g.reclaimable_count > 0)
        {
            Some(OverviewTarget::OpenClean)
        } else if report.cleanable_caches().next().is_some() {
            Some(OverviewTarget::OpenCaches)
        } else {
            None
        }
    }

    pub fn filtered_env_indices(&self) -> Vec<usize> {
        let Some(report) = &self.report else {
            return Vec::new();
        };
        if self.env_filter == EnvFilter::Official {
            return Vec::new();
        }
        let q = self.search_query.to_ascii_lowercase();
        report
            .envs
            .iter()
            .enumerate()
            .filter(|(_, e)| {
                let status_ok = match self.env_filter {
                    EnvFilter::All => true,
                    EnvFilter::Cleanable => e.status.is_cleanable_by_default(),
                    EnvFilter::Running => e.status == EnvStatus::Running,
                    EnvFilter::Active => e.status == EnvStatus::Active,
                    EnvFilter::Official => false,
                };
                if !status_ok {
                    return false;
                }
                if q.is_empty() {
                    return true;
                }
                e.name.to_ascii_lowercase().contains(&q)
                    || e.path.to_string_lossy().to_ascii_lowercase().contains(&q)
            })
            .map(|(idx, _)| idx)
            .collect()
    }

    /// `[2] 虚拟环境` 页面统一行模型：支持同时展示虚拟环境与“🛡 正式基础环境（受保护·无需清理）”
    pub fn visible_env_rows(&self) -> Vec<EnvListRow> {
        let Some(report) = &self.report else {
            return Vec::new();
        };
        let q = self.search_query.to_ascii_lowercase();
        let mut rows: Vec<EnvListRow> = self
            .filtered_env_indices()
            .into_iter()
            .map(EnvListRow::Env)
            .collect();

        if matches!(self.env_filter, EnvFilter::All | EnvFilter::Official) {
            for (ri, rt) in report.runtimes.iter().enumerate() {
                let matches_q = q.is_empty()
                    || rt.name.to_ascii_lowercase().contains(&q)
                    || rt.manager.to_ascii_lowercase().contains(&q)
                    || rt.path.to_string_lossy().to_ascii_lowercase().contains(&q);
                if matches_q {
                    rows.push(EnvListRow::Runtime(ri));
                }
            }
        }
        rows
    }

    pub fn visible_tmp_rows(&self) -> Vec<TmpRow> {
        let Some(report) = &self.report else {
            return Vec::new();
        };
        let q = self.search_query.to_ascii_lowercase();
        let mut rows = Vec::new();

        for (gi, g) in report.tmp_groups.iter().enumerate() {
            let group_matches = q.is_empty()
                || g.group_key.to_ascii_lowercase().contains(&q)
                || g.entries
                    .iter()
                    .any(|e| e.name.to_ascii_lowercase().contains(&q));
            if !group_matches {
                continue;
            }
            rows.push(TmpRow::Group(gi));
            if self.expanded_tmp_groups.contains(&gi) {
                for (ei, entry) in g.entries.iter().enumerate() {
                    if q.is_empty() || entry.name.to_ascii_lowercase().contains(&q) {
                        rows.push(TmpRow::Entry(gi, ei));
                    }
                }
            }
        }
        rows
    }

    pub fn clamp_cursors(&mut self) {
        let env_len = self.visible_env_rows().len();
        if env_len == 0 {
            self.env_cursor = 0;
        } else if self.env_cursor >= env_len {
            self.env_cursor = env_len - 1;
        }

        let tmp_len = self.visible_tmp_rows().len();
        if tmp_len == 0 {
            self.tmp_cursor = 0;
        } else if self.tmp_cursor >= tmp_len {
            self.tmp_cursor = tmp_len - 1;
        }

        if self.quarantine_items.is_empty() {
            self.quarantine_cursor = 0;
        } else if self.quarantine_cursor >= self.quarantine_items.len() {
            self.quarantine_cursor = self.quarantine_items.len() - 1;
        }

        if self.audit_logs.is_empty() {
            self.audit_cursor = 0;
        } else if self.audit_cursor >= self.audit_logs.len() {
            self.audit_cursor = self.audit_logs.len() - 1;
        }

        let cache_len = self.visible_caches().count();
        if cache_len == 0 {
            self.cache_cursor = 0;
        } else if self.cache_cursor >= cache_len {
            self.cache_cursor = cache_len - 1;
        }
    }

    pub fn selected_count(&self) -> usize {
        self.selected_env_ids.len() + self.selected_tmp_ids.len()
    }

    pub fn selected_total_bytes(&self) -> u64 {
        let Some(report) = &self.report else {
            return 0;
        };
        let env_sum: u64 = report
            .envs
            .iter()
            .filter(|e| self.selected_env_ids.contains(&e.id))
            .map(|e| e.size_bytes)
            .sum();
        let tmp_sum: u64 = report
            .tmp_groups
            .iter()
            .flat_map(|g| g.entries.iter())
            .filter(|e| self.selected_tmp_ids.contains(&e.id))
            .map(|e| e.size_bytes)
            .sum();
        env_sum + tmp_sum
    }

    pub fn toggle_current_selection(&mut self) {
        let Some(report) = &self.report else {
            return;
        };
        match self.tab {
            Tab::Envs => {
                let rows = self.visible_env_rows();
                let Some(&row) = rows.get(self.env_cursor) else {
                    return;
                };
                let EnvListRow::Env(idx) = row else {
                    self.set_toast(
                        tr(
                            "这是本机正式基础环境（受保护·无需清理），不可勾选删除",
                            "Official base runtime (protected / do not clean) cannot be selected",
                        ),
                        false,
                    );
                    return;
                };
                let env = &report.envs[idx];
                if env.is_locked() {
                    self.set_toast(
                        tr(
                            "该环境正被运行中进程或定时任务锁定，禁止选中",
                            "Environment is locked by a running process or scheduled task",
                        ),
                        true,
                    );
                    return;
                }
                let id = env.id.clone();
                if !self.selected_env_ids.remove(&id) {
                    self.selected_env_ids.insert(id);
                }
            }
            Tab::Temp => {
                let rows = self.visible_tmp_rows();
                let Some(&row) = rows.get(self.tmp_cursor) else {
                    return;
                };
                match row {
                    TmpRow::Group(gi) => {
                        let group = &report.tmp_groups[gi];
                        let reclaimable_ids: Vec<String> = group
                            .entries
                            .iter()
                            .filter(|e| e.disposition == TmpDisposition::Reclaimable)
                            .map(|e| e.id.clone())
                            .collect();
                        if reclaimable_ids.is_empty() {
                            self.set_toast(
                                tr(
                                    "本组暂无可自动勾选的临时项",
                                    "No eligible items to select in this group",
                                ),
                                false,
                            );
                            return;
                        }
                        let all_selected = reclaimable_ids
                            .iter()
                            .all(|id| self.selected_tmp_ids.contains(id));
                        if all_selected {
                            for id in reclaimable_ids {
                                self.selected_tmp_ids.remove(&id);
                            }
                        } else {
                            for id in reclaimable_ids {
                                self.selected_tmp_ids.insert(id);
                            }
                        }
                    }
                    TmpRow::Entry(gi, ei) => {
                        let entry = &report.tmp_groups[gi].entries[ei];
                        if !entry.disposition.is_deletable_manually() {
                            let msg = if is_zh() {
                                format!("无法选中：{}", entry.reason)
                            } else {
                                format!("Cannot select: {}", entry.reason)
                            };
                            self.set_toast(msg, true);
                            return;
                        }
                        let id = entry.id.clone();
                        if !self.selected_tmp_ids.remove(&id) {
                            self.selected_tmp_ids.insert(id);
                        }
                    }
                }
            }
            _ => {}
        }
    }

    pub fn select_all_safe_reclaimable(&mut self) {
        let Some(report) = &self.report else {
            return;
        };
        match self.tab {
            Tab::Overview => {
                self.selected_env_ids.clear();
                self.selected_tmp_ids.clear();
                for e in &report.envs {
                    if e.status.is_cleanable_by_default() {
                        self.selected_env_ids.insert(e.id.clone());
                    }
                }
                for g in &report.tmp_groups {
                    for e in &g.entries {
                        if e.disposition == TmpDisposition::Reclaimable {
                            self.selected_tmp_ids.insert(e.id.clone());
                        }
                    }
                }
            }
            Tab::Envs => {
                for idx in self.filtered_env_indices() {
                    let e = &report.envs[idx];
                    if e.status.is_cleanable_by_default() {
                        self.selected_env_ids.insert(e.id.clone());
                    }
                }
            }
            Tab::Temp => {
                for g in &report.tmp_groups {
                    for e in &g.entries {
                        if e.disposition == TmpDisposition::Reclaimable {
                            self.selected_tmp_ids.insert(e.id.clone());
                        }
                    }
                }
            }
            Tab::Guard | Tab::Caches => {}
        }
    }

    pub fn build_clean_plan_from_selection(
        &self,
        mode: CleanMode,
        backup_deps: bool,
    ) -> Option<CleanPlan> {
        self.review_selection(mode, backup_deps)
            .map(|(plan, _)| plan)
    }

    pub(super) fn review_selection(
        &self,
        mode: CleanMode,
        backup_deps: bool,
    ) -> Option<(CleanPlan, HashMap<PathBuf, u64>)> {
        let report = self.report.as_ref()?;
        let envs: Vec<_> = report
            .envs
            .iter()
            .filter(|e| self.selected_env_ids.contains(&e.id))
            .collect();
        let tmps: Vec<_> = report
            .tmp_groups
            .iter()
            .flat_map(|g| g.entries.iter())
            .filter(|e| self.selected_tmp_ids.contains(&e.id))
            .collect();
        let plan = plan_mixed(&envs, &tmps, mode, backup_deps, true, &self.config);
        if plan.items.is_empty() {
            None
        } else {
            let devices = envs
                .iter()
                .map(|e| (e.path.clone(), e.dev_id))
                .chain(tmps.iter().map(|e| (e.path.clone(), e.dev_id)))
                .collect();
            Some((plan, devices))
        }
    }
}

#[cfg(test)]
mod volume_tests {
    use super::*;
    use crate::domain::{TmpEntry, TmpGroup, TmpRoot};
    use chrono::Duration;

    #[test]
    fn mixed_temp_groups_and_plans_follow_disk_across_refresh_and_disconnect() {
        let dir = tempfile::tempdir().unwrap();
        let disk = |id| DiskUsage {
            name: format!("Disk{id}"),
            mount_point: dir.path().join(format!("disk{id}")),
            dev_id: id,
            total_bytes: 1000,
            used_bytes: 100,
            available_bytes: 900,
            is_primary: id == 1,
        };
        let now = Utc::now();
        let entry = |dev_id, id: &str, size_bytes, disposition| {
            let path = dir.path().join(id);
            std::fs::write(&path, "test").unwrap();
            TmpEntry {
                id: id.into(),
                name: id.into(),
                path,
                dev_id,
                root: TmpRoot::UserTmpDir,
                group_key: "build*".into(),
                size_bytes,
                file_count: 1,
                modified_at: Some(now - Duration::minutes(dev_id as i64)),
                disposition,
                reason: String::new(),
                active_pids: vec![],
                active_procs: vec![],
            }
        };
        let entries = vec![
            entry(1, "one", 12, TmpDisposition::Reclaimable),
            entry(1, "busy", 9, TmpDisposition::LockedByProcess),
            entry(2, "two", 64, TmpDisposition::Reclaimable),
        ];
        let mut report = ScanReport {
            generated_at: now,
            duration_ms: 0,
            disks: vec![disk(1), disk(2)],
            runtimes: vec![],
            envs: vec![],
            caches: vec![],
            tmp_groups: vec![TmpGroup::from_entries(
                TmpRoot::UserTmpDir,
                "build*".into(),
                entries,
            )],
            tmp_protected_count: 3,
            tmp_last_24h_bytes: 86,
        };
        let stats = HashMap::from([
            (
                1,
                TmpVolumeStats {
                    protected_count: 2,
                    last_24h_bytes: 22,
                },
            ),
            (
                2,
                TmpVolumeStats {
                    protected_count: 1,
                    last_24h_bytes: 64,
                },
            ),
        ]);
        let mut state = AppState::with_disks(Config::default(), report.disks.clone());
        assert!(state.all_disks_selected());
        state.apply_scan_with_stats(report.clone(), stats.clone());
        assert_eq!(state.report.as_ref().unwrap().total_tmp_bytes(), 85);
        state.select_all_safe_reclaimable();
        assert_eq!(state.selected_total_bytes(), 76);
        assert_eq!(state.cycle_active_disk().unwrap().name, "Disk1");
        assert_eq!(state.selected_count(), 0);
        let local = state.report.as_ref().unwrap();
        assert_eq!(
            (local.total_tmp_bytes(), local.reclaimable_tmp_bytes()),
            (21, 12)
        );
        assert_eq!(local.tmp_groups[0].locked_count, 1);
        assert_eq!(local.tmp_last_24h_bytes, 22); // includes a small group hidden by the scan
        state.select_all_safe_reclaimable();
        assert_eq!(state.selected_total_bytes(), 12);
        state.select_disk(1);
        let external = state.report.as_ref().unwrap();
        let g = &external.tmp_groups[0];
        assert_eq!((g.item_count, g.locked_count, g.dev_id), (1, 0, 2));
        assert_eq!(g.latest_modified_at, Some(now - Duration::minutes(2)));
        assert_eq!(
            (external.tmp_protected_count, external.tmp_last_24h_bytes),
            (1, 64)
        );
        assert_eq!(state.selected_count(), 0);
        state.select_all_safe_reclaimable();
        assert_eq!(state.selected_total_bytes(), 64);
        let plan = state
            .build_clean_plan_from_selection(CleanMode::Quarantine, false)
            .unwrap();
        assert_eq!(plan.items.len(), 1);
        assert_eq!(plan.items[0].id, "two");
        report.disks.reverse();
        state.update_disks(report.disks.clone());
        assert!(!state.rescan_pending);
        state.apply_scan_with_stats(report.clone(), stats.clone());
        assert_eq!(state.effective_disk().unwrap().dev_id, 2);
        assert_eq!(state.selected_total_bytes(), 64);
        state.select_disk(2);
        assert!(state.all_disks_selected());
        assert!(state.effective_disk().is_none());
        assert_eq!(state.scope_disks().len(), 2);
        assert_eq!(state.disk_display().unwrap().available_bytes, 1800);
        assert_eq!(state.selected_count(), 0);
        let all = state.report.as_ref().unwrap();
        assert_eq!(all.tmp_groups.len(), 2);
        assert_eq!(
            (all.total_tmp_bytes(), all.reclaimable_tmp_bytes()),
            (85, 76)
        );
        assert_eq!((all.tmp_protected_count, all.tmp_last_24h_bytes), (3, 86));
        state.select_all_safe_reclaimable();
        assert_eq!(state.selected_total_bytes(), 76);
        state.update_disks(vec![disk(1), disk(2)]);
        assert!(state.all_disks_selected());
        assert_eq!(state.selected_total_bytes(), 76);
        state.apply_scan_with_stats(report, stats);
        let (plan, devices) = state.review_selection(CleanMode::Quarantine, true).unwrap();
        assert_eq!(plan.items.len(), 2);
        assert_eq!(devices[&dir.path().join("one")], 1);
        assert_eq!(devices[&dir.path().join("two")], 2);
        assert!(state.checked_clean_volumes(&plan, &devices).is_none());
        assert!(state.rescan_pending); // nonexistent fixture mounts fail closed
        state.rescan_pending = false;
        state.modal = Some(ModalState::ConfirmClean { plan, devices });
        state.update_disks(vec![disk(1), disk(3)]);
        assert!(state.all_disks_selected());
        assert!(state.report.is_none());
        assert!(state.modal.is_none());
        assert_eq!(state.selected_count(), 0);
        state.update_disks(vec![disk(1)]);
        assert!(state.rescan_pending);
        assert!(state.modal.is_none());
        assert_eq!(state.selected_count(), 0);
        assert_eq!(state.report.as_ref().unwrap().total_tmp_bytes(), 21);
        assert_eq!(state.effective_disk().unwrap().dev_id, 1);
        // Adding a volume must not broaden an existing single-volume view.
        state.update_disks(vec![disk(1), disk(2)]);
        assert_eq!(state.effective_disk().unwrap().dev_id, 1);
        state.select_disk(1);
        state.update_disks(vec![disk(1), disk(3)]);
        assert_eq!(state.effective_disk().unwrap().dev_id, 1);
    }
}

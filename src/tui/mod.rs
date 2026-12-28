mod ports;
pub mod state;
pub mod theme;
pub mod views;
mod volumes;
mod worktrees;

use crate::cleaner::{
    PurgeSummary, QuarantineStore, RestoreSummary, backup_python_deps,
    executor::execute_with_volume_check,
};
use crate::config::{Config, shorten_home};
use crate::domain::{AuditAction, CacheEntry, CleanMode, CleanOutcome, CleanPlan, format_bytes};
use crate::guard::{GuardCycleReport, GuardEngine};
use crate::i18n::{is_zh, toggle_lang, tr};
use crate::platform::disk::volume_matches;
use crate::platform::process::toggle_freeze_pids;
use crate::platform::reveal_in_file_manager;
use crate::platform::service::{install_guard_service, uninstall_guard_service};
use crate::scanner::dev_cache::run_cache_clean_cmd_with_timeout;
use crate::scanner::{ScanOptions, ScanProgress, SharedCaches, run_full_scan_cached_with_stats};
use crate::tui::state::{
    AppState, DetailAction, EnvListRow, GuardAction, GuardServiceAction, ModalAction, ModalState,
    OverviewTarget, SidebarAction, Tab, TmpRow, rect_contains,
};
use chrono::Utc;
use crossterm::event::{
    self, DisableMouseCapture, EnableMouseCapture, Event, KeyCode, KeyEvent, KeyEventKind,
    KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use crossterm::execute;
use crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use std::collections::HashMap;
use std::io;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::Duration;

struct AsyncWorkers {
    shared_caches: Arc<SharedCaches>,
    scan_rx: Option<Receiver<ScanProgress>>,
    guard_rx: Option<Receiver<GuardCycleReport>>,
    clean_rx: Option<Receiver<CleanOutcome>>,
    purge_rx: Option<Receiver<PurgeSummary>>,
    restore_rx: Option<Receiver<RestoreSummary>>,
    cache_rx: Option<Receiver<Result<String, String>>>,
    active_cache_pid: Arc<AtomicU32>,
}

pub fn run_tui(config: Config) -> Result<(), String> {
    let orig_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let _ = disable_raw_mode();
        let _ = execute!(io::stdout(), LeaveAlternateScreen, DisableMouseCapture);
        orig_hook(info);
    }));

    enable_raw_mode().map_err(|e| format!("启用终端原始模式失败: {e}"))?;
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen, EnableMouseCapture)
        .map_err(|e| format!("进入全屏模式失败: {e}"))?;

    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend).map_err(|e| format!("初始化终端失败: {e}"))?;

    let res = run_event_loop(&mut terminal, config);

    let _ = disable_raw_mode();
    let _ = execute!(
        terminal.backend_mut(),
        LeaveAlternateScreen,
        DisableMouseCapture
    );
    let _ = terminal.show_cursor();

    res
}

fn spawn_scan(state: &AppState, shared_caches: Arc<SharedCaches>) -> Receiver<ScanProgress> {
    let config = state.config.clone();
    let volumes = state.volume_keys.clone();
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        shared_caches.sync_volumes(&volumes);
        let (report, stats) = run_full_scan_cached_with_stats(
            &config,
            ScanOptions::default(),
            Some(&shared_caches),
            |stage| {
                let _ = tx.send(ScanProgress::Stage(stage));
            });
        let _ = tx.send(ScanProgress::Done(report, stats));
    });
    rx
}

fn spawn_guard_dry_run(config: Config) -> Receiver<GuardCycleReport> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let mut engine = GuardEngine::new(config);
        let rep = engine.run_once(true);
        let _ = tx.send(rep);
    });
    rx
}

fn spawn_clean(
    plan: CleanPlan,
    config: Config,
    volumes: HashMap<PathBuf, String>,
) -> Receiver<CleanOutcome> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let outcome =
            execute_with_volume_check(&plan, AuditAction::ManualClean, &config, 60, true, |path| {
                volumes
                    .get(path)
                    .is_some_and(|key| volume_matches(path, key))
            });
        let _ = tx.send(outcome);
    });
    rx
}

fn spawn_purge_all(
    batches: Vec<(String, Vec<String>)>,
    expired_only: bool,
) -> Receiver<PurgeSummary> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let store = QuarantineStore::default_store();
        let mut sum = PurgeSummary::default();
        for (volume, ids) in batches {
            let part = if expired_only {
                store.purge_confirmed_expired_on_volume(Utc::now(), &ids, &volume)
            } else {
                store.purge_confirmed_on_volume(&ids, true, Some(&volume))
            };
            sum.purged_count += part.purged_count;
            sum.freed_bytes = sum.freed_bytes.saturating_add(part.freed_bytes);
            sum.errors.extend(part.errors);
        }
        let _ = tx.send(sum);
    });
    rx
}

fn spawn_restore_all(batches: Vec<(String, Vec<String>)>) -> Receiver<RestoreSummary> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let store = QuarantineStore::default_store();
        let mut sum = RestoreSummary::default();
        for (volume, ids) in batches {
            let part = store.restore_confirmed_on_volume(&ids, true, &volume);
            sum.restored_count += part.restored_count;
            sum.restored_bytes = sum.restored_bytes.saturating_add(part.restored_bytes);
            sum.errors.extend(part.errors);
        }
        let _ = tx.send(sum);
    });
    rx
}

fn spawn_purge_one(id: String, dev_id: u64) -> Receiver<PurgeSummary> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let reason = tr(
            "用户在 TUI 手动永久清除单条隔离项",
            "Manually purged single quarantine item from TUI",
        );
        let mut sum = PurgeSummary::default();
        match QuarantineStore::default_store().purge_on_device(&id, reason, true, Some(dev_id)) {
            Ok(bytes) => {
                sum.purged_count = 1;
                sum.freed_bytes = bytes;
            }
            Err(e) => sum.errors.push(e),
        }
        let _ = tx.send(sum);
    });
    rx
}

fn spawn_cache_clean(
    cache: CacheEntry,
    volume: String,
    shared: Arc<SharedCaches>,
    active_pid: Arc<AtomicU32>,
) -> Receiver<Result<String, String>> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        if !volume_matches(&cache.path, &volume) {
            let _ = tx.send(Err(tr(
                "缓存所在磁盘已变化，请重新扫描",
                "Cache volume changed. Rescan first.",
            )
            .into()));
            return;
        }
        let res = run_cache_clean_cmd_with_timeout(
            &cache,
            Duration::from_secs(45),
            Some(active_pid.as_ref()),
        );
        shared.invalidate_cache(&cache.path);
        let _ = tx.send(res);
    });
    rx
}

fn run_event_loop(
    terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    config: Config,
) -> Result<(), String> {
    let mut state = AppState::new(config);
    let shared_caches = Arc::new(SharedCaches::default());
    let mut workers = AsyncWorkers {
        scan_rx: Some(spawn_scan(&state, shared_caches.clone())),
        shared_caches,
        guard_rx: None,
        clean_rx: None,
        purge_rx: None,
        restore_rx: None,
        cache_rx: None,
        active_cache_pid: Arc::new(AtomicU32::new(0)),
    };

    while !state.should_quit {
        poll_async_workers(&mut state, &mut workers);

        // 每 2 秒极轻实时刷新所有挂载卷水位（单次 statvfs，零目录 I/O）
        state.poll_live_disk_if_due();

        // Refresh after hot-plug even when periodic rescans are disabled.
        if (state.rescan_pending
            || (state.auto_rescan && state.last_full_scan_done.elapsed().as_secs() >= 60))
            && !state.scanning
            && !state.cleaning
            && !state.purging
            && !state.restoring
            && !state.cache_cleaning
            && state.modal.is_none()
        {
            trigger_rescan(&mut state, &mut workers);
        }

        state.tick_animations();
        if state.scanning
            || state.guard_checking
            || state.cleaning
            || state.purging
            || state.restoring
            || state.cache_cleaning
        {
            state.spinner_tick = state.spinner_tick.wrapping_add(1);
        }

        terminal
            .draw(|f| views::render_app(f, &mut state))
            .map_err(|e| format!("界面渲染失败: {e}"))?;

        if event::poll(Duration::from_millis(65)).map_err(|e| e.to_string())? {
            match event::read().map_err(|e| e.to_string())? {
                Event::Key(key) if key.kind == KeyEventKind::Press => {
                    handle_key(&mut state, key, &mut workers);
                }
                Event::Mouse(mouse) => {
                    handle_mouse(&mut state, mouse, &mut workers);
                }
                _ => {}
            }
        }
    }

    // 退出 TUI 时顺手终止尚未结束的包缓存清理子进程，避免残留孤儿进程（如等锁的 `uv cache prune`）
    let dangling_pid = workers.active_cache_pid.load(Ordering::Relaxed);
    if dangling_pid > 1 {
        crate::platform::process::terminate_child_pid(dangling_pid);
    }

    Ok(())
}

fn quarantine_notice(count: usize, bytes: u64) -> String {
    let guard = Tab::Guard.key_hint();
    let size = format_bytes(bytes);
    if is_zh() {
        format!("已隔离 {count} 项（{size}） · [{guard} 守卫] 按 u 还原选中项")
    } else {
        format!("Quarantined {count} ({size}) · [{guard} Guard] Press u to restore selected item")
    }
}

fn poll_async_workers(state: &mut AppState, workers: &mut AsyncWorkers) {
    if state.tab == Tab::Ports {
        state.ports.poll();
    } else if state.tab == Tab::Worktrees {
        state.worktrees.poll(&state.config);
    } else if state.tab == Tab::Storage {
        state.storage.poll();
    }
    if let Some(rx) = &workers.scan_rx {
        let mut finished = false;
        while let Ok(msg) = rx.try_recv() {
            match msg {
                ScanProgress::Stage(s) => state.scan_stage = s.to_string(),
                ScanProgress::Done(mut report, stats) => {
                    // A mount change during a scan invalidates its paths and cached sizes.
                    state.refresh_live_disks();
                    if state.rescan_pending {
                        state.scanning = false;
                    } else {
                        report.disks.clone_from(&state.live_disks);
                        state.apply_scan_with_stats(report, stats);
                    }
                    finished = true;
                }
                ScanProgress::Error(e) => {
                    state.scanning = false;
                    state.set_toast(e, true);
                    finished = true;
                }
            }
        }
        if finished {
            workers.scan_rx = None;
        }
    }

    if let Some(rx) = &workers.guard_rx
        && let Ok(rep) = rx.try_recv()
    {
        state.guard_checking = false;
        let handled = rep.freed_bytes + rep.quarantined_bytes;
        let msg = if is_zh() {
            format!(
                "试跑完成(未真删): 临时盘 {} · 触发处理 {} 项 ({})",
                format_bytes(rep.tmp_total_bytes),
                rep.reaped_items,
                format_bytes(handled)
            )
        } else {
            format!(
                "Dry-run done: temp {} · would handle {} items ({})",
                format_bytes(rep.tmp_total_bytes),
                rep.reaped_items,
                format_bytes(handled)
            )
        };
        state.last_guard_check = Some((Utc::now(), rep));
        state.set_toast(msg, false);
        state.refresh_guard_info();
        workers.guard_rx = None;
    }

    if let Some(rx) = &workers.clean_rx
        && let Ok(outcome) = rx.try_recv()
    {
        state.cleaning = false;
        let summary = if !outcome.quarantine_ids.is_empty() {
            let notice = quarantine_notice(outcome.quarantine_ids.len(), outcome.quarantined_bytes);
            if outcome.skipped_runtime + outcome.failed == 0 {
                notice
            } else if is_zh() {
                format!(
                    "跳过 {} 项，失败 {} 项 · {notice}",
                    outcome.skipped_runtime, outcome.failed
                )
            } else {
                format!(
                    "{} skipped, {} failed · {notice}",
                    outcome.skipped_runtime, outcome.failed
                )
            }
        } else if is_zh() {
            format!(
                "清理完成：成功 {} 项，释放 {}，二次验锁跳过 {} 项，失败 {} 项",
                outcome.succeeded,
                format_bytes(outcome.freed_bytes),
                outcome.skipped_runtime,
                outcome.failed
            )
        } else {
            format!(
                "Cleaned {} items, freed {} ({} skipped, {} failed)",
                outcome.succeeded,
                format_bytes(outcome.freed_bytes),
                outcome.skipped_runtime,
                outcome.failed
            )
        };
        state.set_toast(summary, outcome.failed > 0);
        workers.clean_rx = None;
        trigger_rescan(state, workers);
    }

    if let Some(rx) = &workers.purge_rx
        && let Ok(sum) = rx.try_recv()
    {
        state.purging = false;
        let msg = if !sum.errors.is_empty() && sum.purged_count == 0 {
            sum.errors.join("; ")
        } else if !sum.errors.is_empty() {
            if is_zh() {
                format!(
                    "已清除 {} 项，部分操作失败 · {}",
                    sum.purged_count, sum.errors[0]
                )
            } else {
                format!(
                    "Purged {} items with errors · {}",
                    sum.purged_count, sum.errors[0]
                )
            }
        } else if is_zh() {
            format!(
                "已永久清除隔离项: 释放 {} 项 ({})",
                sum.purged_count,
                format_bytes(sum.freed_bytes)
            )
        } else {
            format!(
                "Purged from quarantine: freed {} item(s) ({})",
                sum.purged_count,
                format_bytes(sum.freed_bytes)
            )
        };
        state.set_toast(msg, !sum.errors.is_empty());
        state.refresh_guard_info();
        state.refresh_live_disks();
        workers.purge_rx = None;
    }

    if let Some(rx) = &workers.restore_rx
        && let Ok(sum) = rx.try_recv()
    {
        state.restoring = false;
        let msg = if !sum.errors.is_empty() && sum.restored_count == 0 {
            sum.errors.join("; ")
        } else if is_zh() {
            if sum.errors.is_empty() {
                format!(
                    "已全部原路还原: {} 项 ({})",
                    sum.restored_count,
                    format_bytes(sum.restored_bytes)
                )
            } else {
                format!(
                    "已还原 {} 项 ({})，跳过或失败 {} 项",
                    sum.restored_count,
                    format_bytes(sum.restored_bytes),
                    sum.errors.len()
                )
            }
        } else if sum.errors.is_empty() {
            format!(
                "Restored all: {} item(s) ({})",
                sum.restored_count,
                format_bytes(sum.restored_bytes)
            )
        } else {
            format!(
                "Restored {} item(s) ({}), skipped or failed {}",
                sum.restored_count,
                format_bytes(sum.restored_bytes),
                sum.errors.len()
            )
        };
        state.set_toast(msg, !sum.errors.is_empty());
        state.refresh_guard_info();
        state.refresh_live_disks();
        workers.restore_rx = None;
        trigger_rescan(state, workers);
    }

    if let Some(rx) = &workers.cache_rx
        && let Ok(res) = rx.try_recv()
    {
        state.cache_cleaning = false;
        match res {
            Ok(msg) => state.set_toast(msg, false),
            Err(err) => state.set_toast(err, true),
        }
        workers.cache_rx = None;
        trigger_rescan(state, workers);
    }
}

fn switch_disk(state: &mut AppState, idx: Option<usize>) {
    if state.effective_disks().len() < 2 || idx == Some(state.active_disk_idx) {
        return;
    }
    let selected = match idx {
        Some(idx) => state.select_disk(idx),
        None => state.cycle_active_disk(),
    };
    if let Some(disk) = selected {
        let msg = format!(
            "{} · {} {}",
            disk.name,
            format_bytes(disk.available_bytes),
            tr("可用", "free")
        );
        state.set_toast(msg, false);
    }
}

fn handle_mouse(state: &mut AppState, mouse: MouseEvent, workers: &mut AsyncWorkers) {
    let (x, y) = (mouse.column, mouse.row);
    if mouse.kind == MouseEventKind::Moved {
        state.hovered_disk = state
            .hits
            .overview_targets
            .iter()
            .find_map(|(target, rect)| match *target {
                OverviewTarget::SelectDisk(idx)
                    if state.modal.is_none() && rect_contains(*rect, x, y) =>
                {
                    Some(idx)
                }
                _ => None,
            });
        return;
    }

    // 1. 滚轮上下滚动（光标在右侧详情区时滚详情面板，否则滚左侧列表）
    let over_detail = state.modal.is_none()
        && state
            .hits
            .detail_rect
            .is_some_and(|r| rect_contains(r, x, y));
    match mouse.kind {
        MouseEventKind::ScrollDown => {
            if over_detail {
                state.scroll_detail(2);
            } else {
                move_cursor_down(state);
            }
            return;
        }
        MouseEventKind::ScrollUp => {
            if over_detail {
                state.scroll_detail(-2);
            } else {
                move_cursor_up(state);
            }
            return;
        }
        _ => {}
    }

    let is_left = matches!(mouse.kind, MouseEventKind::Down(MouseButton::Left));
    let is_right = matches!(mouse.kind, MouseEventKind::Down(MouseButton::Right));
    if !is_left && !is_right {
        return;
    }

    // 2. 弹窗打开时优先响应弹窗按钮和弹窗列表点击
    if state.modal.is_some() {
        if is_left {
            for (action, rect) in state.hits.modal_buttons.clone() {
                if rect_contains(rect, x, y) {
                    apply_modal_action(state, action, workers);
                    return;
                }
            }
            if let Some(list_rect) = state.hits.modal_list_rect
                && rect_contains(list_rect, x, y)
            {
                let row = (y - list_rect.y) as usize;
                match state.modal.as_mut() {
                    Some(ModalState::CacheClean { caches, cursor }) if row < caches.len() => {
                        *cursor = row;
                    }
                    Some(ModalState::EditRules { cursor, .. }) if row < 7 => {
                        *cursor = row;
                    }
                    _ => {}
                }
            }
        }
        return;
    }

    // 3. 点击顶栏标签页与语言徽章
    if is_left {
        for (tab, rect) in state.hits.tab_rects.clone() {
            if rect_contains(rect, x, y) {
                state.tab = tab;
                state.on_tab_switched();
                if tab == Tab::Guard {
                    state.refresh_guard_info();
                }
                return;
            }
        }
        for (action, rect) in state.hits.sidebar_actions.clone() {
            if rect_contains(rect, x, y) {
                match action {
                    SidebarAction::OpenClean => {
                        if state.selected_count() == 0 {
                            state.select_all_safe_reclaimable();
                        }
                        open_confirm_modal(state);
                    }
                    SidebarAction::Rescan => trigger_rescan(state, workers),
                    SidebarAction::ClearSelection => {
                        state.selected_env_ids.clear();
                        state.selected_tmp_ids.clear();
                        state.set_toast(tr("已清空全部勾选", "Cleared all selections"), false);
                    }
                    SidebarAction::CycleDisk => switch_disk(state, None),
                }
                return;
            }
        }
        if let Some(help_rect) = state.hits.help_rect
            && rect_contains(help_rect, x, y)
        {
            state.modal = Some(ModalState::Help);
            return;
        }
        if let Some(lang_rect) = state.hits.lang_rect
            && rect_contains(lang_rect, x, y)
        {
            flip_language_with_toast(state);
            return;
        }
    }

    // 4. 页面专属点击区域
    if is_left
        && let Some(search_rect) = state.hits.search_rect
        && rect_contains(search_rect, x, y)
    {
        state.search_active = !state.search_active;
        return;
    }

    if is_left && state.tab == Tab::Envs {
        for (flt, rect) in state.hits.env_filter_rects.clone() {
            if rect_contains(rect, x, y) {
                state.env_filter = flt;
                state.clamp_cursors();
                return;
            }
        }
    }

    if is_left && matches!(state.tab, Tab::Envs | Tab::Temp | Tab::Caches) {
        for (action, rect) in state.hits.detail_action_rects.clone() {
            if rect_contains(rect, x, y) {
                match action {
                    DetailAction::ToggleSelect => state.toggle_current_selection(),
                    DetailAction::ToggleExpand => {
                        let rows = state.visible_tmp_rows();
                        if let Some(&TmpRow::Group(gi)) = rows.get(state.tmp_cursor) {
                            if !state.expanded_tmp_groups.remove(&gi) {
                                state.expanded_tmp_groups.insert(gi);
                            }
                            state.clamp_cursors();
                        }
                    }
                    DetailAction::ToggleDrawer => {
                        state.drawer_collapsed = !state.drawer_collapsed;
                    }
                    DetailAction::Reveal => trigger_open_selected_in_fm(state),
                    DetailAction::ToggleWhitelist => trigger_toggle_whitelist(state, workers),
                    DetailAction::ToggleFreeze => toggle_freeze_selected(state, workers),
                    DetailAction::BackupDeps => trigger_backup_selected_env(state),
                    DetailAction::OpenClean => {
                        if state.selected_count() == 0 {
                            state.toggle_current_selection();
                        }
                        open_confirm_modal(state);
                    }
                    DetailAction::CleanCache => trigger_clean_selected_cache(state, workers),
                }
                return;
            }
        }
    }

    if is_left && state.tab == Tab::Overview {
        // 逆序匹配，确保卡片内的精致按钮（如 [c 清理]）优先于外层整卡跳转
        for (target, rect) in state.hits.overview_targets.clone().into_iter().rev() {
            if rect_contains(rect, x, y) {
                match target {
                    OverviewTarget::GoTab(tab) => {
                        state.tab = tab;
                        state.on_tab_switched();
                        if tab == Tab::Guard {
                            state.refresh_guard_info();
                        }
                    }
                    OverviewTarget::OpenClean => {
                        if state.selected_count() == 0 {
                            state.select_all_safe_reclaimable();
                        }
                        open_confirm_modal(state);
                    }
                    OverviewTarget::OpenCaches => {
                        state.tab = Tab::Caches;
                        state.on_tab_switched();
                    }
                    OverviewTarget::CycleDisk => switch_disk(state, None),
                    OverviewTarget::SelectDisk(idx) => switch_disk(state, Some(idx)),
                }
                return;
            }
        }
        if let Some(r) = state.hits.cache_card_rect
            && rect_contains(r, x, y)
        {
            open_cache_clean_modal(state);
            return;
        }
    }

    if is_left && state.tab == Tab::Guard {
        for (action, rect) in state.hits.guard_service_rects.clone() {
            if rect_contains(rect, x, y) {
                match action {
                    GuardServiceAction::ToggleService => trigger_guard_toggle_service(state),
                    GuardServiceAction::DryRun => trigger_guard_dry_run(state, workers),
                }
                return;
            }
        }
        if let Some(r) = state.hits.rules_card_rect
            && rect_contains(r, x, y)
        {
            open_edit_rules_modal(state);
            return;
        }
        for (action, rect) in state.hits.guard_action_rects.clone() {
            if rect_contains(rect, x, y) {
                match action {
                    GuardAction::RestoreOne => trigger_guard_restore_one(state, workers),
                    GuardAction::RestoreAll => trigger_guard_restore_all(state),
                    GuardAction::PurgeOne => trigger_guard_purge_one(state),
                    GuardAction::PurgeAll => trigger_guard_purge_all(state, false),
                }
                return;
            }
        }
    }

    // 5. 列表行点击（左键选中，再次点击 Temp 组展开/收起；右键选中并勾选）
    if let Some(list_rect) = state.hits.list_rect
        && rect_contains(list_rect, x, y)
    {
        let idx = state.hits.list_offset + (y - list_rect.y) as usize;
        match state.tab {
            Tab::Envs => {
                let len = state.visible_env_rows().len();
                if idx < len {
                    if state.env_cursor != idx {
                        state.env_cursor = idx;
                        state.reset_detail_scroll();
                    }
                    if is_right {
                        state.toggle_current_selection();
                    }
                }
            }
            Tab::Temp => {
                let rows = state.visible_tmp_rows();
                if idx < rows.len() {
                    let was_same = state.tmp_cursor == idx;
                    if !was_same {
                        state.tmp_cursor = idx;
                        state.reset_detail_scroll();
                    }
                    if is_right {
                        state.toggle_current_selection();
                    } else if was_same
                        && let TmpRow::Group(gi) = rows[idx]
                    {
                        if !state.expanded_tmp_groups.remove(&gi) {
                            state.expanded_tmp_groups.insert(gi);
                        }
                        state.clamp_cursors();
                    }
                }
            }
            Tab::Caches => {
                let len = state.visible_caches().count();
                if idx < len {
                    state.cache_cursor = idx;
                }
            }
            Tab::Ports => {
                if idx < state.ports.visible().count() {
                    state.ports.cursor = idx;
                }
            }
            Tab::Worktrees => {
                if idx < state.worktrees.visible().count() {
                    state.worktrees.cursor = idx;
                }
            }
            Tab::Storage => {
                if idx < state.storage.visible().count() {
                    state.storage.cursor = idx;
                }
            }
            Tab::Guard => {
                if idx < state.quarantine_items.len() {
                    state.quarantine_cursor = idx;
                }
            }
            Tab::Overview => {}
        }
    }
}

fn apply_modal_action(state: &mut AppState, action: ModalAction, workers: &mut AsyncWorkers) {
    let Some(modal) = state.modal.clone() else {
        return;
    };
    match (modal, action) {
        (_, ModalAction::Cancel) => {
            state.modal = None;
        }
        (ModalState::ConfirmStopPort(plan), ModalAction::Confirm) => {
            state.modal = None;
            match plan.confirm() {
                Ok(msg) => state.set_toast(msg, false),
                Err(err) => state.set_toast(err, true),
            }
            state.ports.request_refresh();
        }
        (ModalState::ConfirmClean { mut plan, devices }, ModalAction::ToggleMode) => {
            plan.mode = plan.mode.next();
            state.modal = Some(ModalState::ConfirmClean { plan, devices });
        }
        (ModalState::ConfirmClean { mut plan, devices }, ModalAction::ToggleBackup) => {
            plan.backup_deps = !plan.backup_deps;
            state.modal = Some(ModalState::ConfirmClean { plan, devices });
        }
        (ModalState::ConfirmClean { plan, devices }, ModalAction::Confirm) => {
            if state.cleaning {
                return;
            }
            let Some(volumes) = state.checked_clean_volumes(&plan, &devices) else {
                return;
            };
            state.modal = None;
            state.selected_env_ids.clear();
            state.selected_tmp_ids.clear();
            state.cleaning = true;
            state.set_toast(
                tr("正在后台执行安全清理，请稍候...", "Running safe cleanup in background..."),
                false,
            );
            workers.clean_rx = Some(spawn_clean(plan, state.config.clone(), volumes));
        }
        (
            ModalState::ConfirmPurgeAll {
                ids, expired_only, ..
            },
            ModalAction::Confirm,
        ) => {
            if state.purging {
                return;
            }
            let Some(batches) = state.checked_vault_batches(&ids, expired_only) else {
                return;
            };
            state.modal = None;
            state.purging = true;
            state.set_toast(
                tr("正在删除已确认的隔离项…", "Purging confirmed items…"),
                false,
            );
            workers.purge_rx = Some(spawn_purge_all(batches, expired_only));
        }
        (ModalState::ConfirmPurgeOne { id, name, .. }, ModalAction::Confirm) => {
            if state.purging {
                return;
            }
            let Some(item) = state.quarantine_items.iter().find(|i| i.id == id).cloned() else {
                return state.volume_changed();
            };
            let dev = item.dev_id;
            let Some(volume) = state.checked_volume_key(dev) else {
                return;
            };
            if !volume_matches(&item.payload_path, &volume) {
                return state.volume_changed();
            }
            state.modal = None;
            state.purging = true;
            let msg = if is_zh() {
                format!("正在后台永久清除隔离项: {name}...")
            } else {
                format!("Purging quarantined item in background: {name}...")
            };
            state.set_toast(msg, false);
            workers.purge_rx = Some(spawn_purge_one(id, dev));
        }
        (ModalState::ConfirmRestoreAll { ids, .. }, ModalAction::Confirm) => {
            if state.restoring {
                return;
            }
            let Some(batches) = state.checked_vault_batches(&ids, false) else {
                return;
            };
            state.modal = None;
            state.restoring = true;
            state.set_toast(
                tr("正在后台全部原路还原隔离仓...", "Restoring all quarantined items in background..."),
                false,
            );
            workers.restore_rx = Some(spawn_restore_all(batches));
        }
        (ModalState::CacheClean { caches, cursor }, ModalAction::Confirm) => {
            if state.cache_cleaning {
                return;
            }
            if let Some(cache) = caches.get(cursor).cloned() {
                state.modal = None;
                start_cache_clean(state, workers, cache);
            }
        }
        (ModalState::EditRules { draft, .. }, ModalAction::SaveRules) => {
            match draft.save() {
                Ok(()) => {
                    state.config = *draft;
                    state.modal = None;
                    state.set_toast(
                        tr(
                            "规则已保存到 ~/.config/devreaper/config.toml 并立即生效",
                            "Policy saved to ~/.config/devreaper/config.toml and applied",
                        ),
                        false,
                    );
                    trigger_rescan(state, workers);
                }
                Err(e) => state.set_toast(e, true),
            }
        }
        _ => {}
    }
}

fn handle_key(state: &mut AppState, key: KeyEvent, workers: &mut AsyncWorkers) {
    if key.modifiers.contains(KeyModifiers::CONTROL) && matches!(key.code, KeyCode::Char('c' | 'C')) {
        state.should_quit = true;
        return;
    }

    // 1. 弹窗优先拦截按键
    if let Some(modal) = state.modal.clone() {
        match modal {
            ModalState::Help => {
                if matches!(key.code, KeyCode::Esc | KeyCode::Char('?' | 'q' | 'Q')) {
                    state.modal = None;
                }
            }
            ModalState::ConfirmClean { .. } => match key.code {
                KeyCode::Esc | KeyCode::Char('n' | 'N') => {
                    apply_modal_action(state, ModalAction::Cancel, workers)
                }
                KeyCode::Char('m' | 'M') => {
                    apply_modal_action(state, ModalAction::ToggleMode, workers)
                }
                KeyCode::Char('b' | 'B') => {
                    apply_modal_action(state, ModalAction::ToggleBackup, workers)
                }
                KeyCode::Char('y' | 'Y') => {
                    apply_modal_action(state, ModalAction::Confirm, workers)
                }
                _ => {}
            },
            ModalState::ConfirmStopPort(_)
            | ModalState::ConfirmPurgeAll { .. }
            | ModalState::ConfirmPurgeOne { .. }
            | ModalState::ConfirmRestoreAll { .. } => {
                match key.code {
                    KeyCode::Esc | KeyCode::Char('n' | 'N') => {
                        apply_modal_action(state, ModalAction::Cancel, workers)
                    }
                    KeyCode::Char('y' | 'Y') => {
                        apply_modal_action(state, ModalAction::Confirm, workers)
                    }
                    _ => {}
                }
            }
            ModalState::CacheClean { caches, mut cursor } => match key.code {
                KeyCode::Esc | KeyCode::Char('q' | 'Q') => state.modal = None,
                KeyCode::Down | KeyCode::Char('j' | 'J') => {
                    if !caches.is_empty() && cursor + 1 < caches.len() {
                        cursor += 1;
                    }
                    state.modal = Some(ModalState::CacheClean { caches, cursor });
                }
                KeyCode::Up | KeyCode::Char('k' | 'K') => {
                    cursor = cursor.saturating_sub(1);
                    state.modal = Some(ModalState::CacheClean { caches, cursor });
                }
                KeyCode::Char('y' | 'Y') | KeyCode::Enter => {
                    apply_modal_action(state, ModalAction::Confirm, workers);
                }
                _ => {}
            },
            ModalState::EditRules {
                mut cursor,
                mut draft,
            } => match key.code {
                KeyCode::Esc | KeyCode::Char('q' | 'Q') => state.modal = None,
                KeyCode::Down | KeyCode::Char('j' | 'J') => {
                    if cursor < 6 {
                        cursor += 1;
                    }
                    state.modal = Some(ModalState::EditRules { cursor, draft });
                }
                KeyCode::Up | KeyCode::Char('k' | 'K') => {
                    cursor = cursor.saturating_sub(1);
                    state.modal = Some(ModalState::EditRules { cursor, draft });
                }
                KeyCode::Left | KeyCode::Char('-') => {
                    adjust_rule(&mut draft, cursor, -1);
                    state.modal = Some(ModalState::EditRules { cursor, draft });
                }
                KeyCode::Right | KeyCode::Char('+' | '=') => {
                    adjust_rule(&mut draft, cursor, 1);
                    state.modal = Some(ModalState::EditRules { cursor, draft });
                }
                KeyCode::Char('s' | 'S') | KeyCode::Enter => {
                    state.modal = Some(ModalState::EditRules { cursor, draft });
                    apply_modal_action(state, ModalAction::SaveRules, workers);
                }
                _ => {}
            },
        }
        return;
    }

    // 2. 搜索输入模式
    if state.search_active {
        let query = match state.tab {
            Tab::Ports => &mut state.ports.query,
            Tab::Worktrees => &mut state.worktrees.query,
            Tab::Storage => &mut state.storage.query,
            _ => &mut state.search_query,
        };
        match key.code {
            KeyCode::Enter => {
                state.search_active = false;
                return;
            }
            KeyCode::Esc => {
                state.search_active = false;
                query.clear();
            }
            KeyCode::Backspace => {
                query.pop();
            }
            KeyCode::Char(ch) => query.push(ch),
            _ => return,
        }
        match state.tab {
            Tab::Ports => state.ports.cursor = 0,
            Tab::Worktrees => state.worktrees.cursor = 0,
            Tab::Storage => state.storage.cursor = 0,
            _ => state.clamp_cursors(),
        }
        return;
    }

    // 3. 全局通用快捷键
    let tab = match key.code {
        KeyCode::Char(ch) => Tab::from_key(ch),
        KeyCode::Tab => Some(state.tab.next()),
        KeyCode::BackTab => Some(state.tab.prev()),
        _ => None,
    };
    if let Some(tab) = tab {
        state.tab = tab;
        state.on_tab_switched();
        if tab == Tab::Guard {
            state.refresh_guard_info();
        }
        return;
    }
    match key.code {
        KeyCode::Char('q' | 'Q') => {
            state.should_quit = true;
            return;
        }
        KeyCode::Char('?') => {
            state.modal = Some(ModalState::Help);
            return;
        }
        KeyCode::PageDown | KeyCode::Char(']') => {
            state.scroll_detail(3);
            return;
        }
        KeyCode::PageUp | KeyCode::Char('[') => {
            state.scroll_detail(-3);
            return;
        }
        KeyCode::Char('r' | 'R') => {
            if state.tab == Tab::Ports {
                state.ports.request_refresh();
            } else if state.tab == Tab::Worktrees {
                state.worktrees.request_refresh();
            } else if state.tab == Tab::Storage {
                state.storage.request_refresh();
            } else {
                trigger_rescan(state, workers);
            }
            return;
        }
        KeyCode::Char('d' | 'D') => {
            switch_disk(state, None);
            return;
        }
        KeyCode::Char('t' | 'T') => {
            state.auto_rescan = !state.auto_rescan;
            state.last_full_scan_done = std::time::Instant::now();
            state.set_toast(
                if state.auto_rescan {
                    tr(
                        "已开启每 60 秒自动重扫（顶部磁盘水位始终每 2 秒实时刷新）",
                        "Auto full-rescan ON (every 60s; disk free always updates live every 2s)",
                    )
                } else {
                    tr(
                        "已关闭定时重扫（顶部磁盘水位仍保持每 2 秒实时刷新）",
                        "Auto full-rescan OFF (disk free still updates live every 2s)",
                    )
                },
                false,
            );
            return;
        }
        KeyCode::Char('l' | 'L') => {
            flip_language_with_toast(state);
            return;
        }
        KeyCode::Char('x' | 'X') => {
            state.selected_env_ids.clear();
            state.selected_tmp_ids.clear();
            state.set_toast(tr("已清空全部勾选", "Cleared all selections"), false);
            return;
        }
        KeyCode::Char('/')
            if matches!(
                state.tab,
                Tab::Envs | Tab::Temp | Tab::Ports | Tab::Worktrees | Tab::Storage
            ) =>
        {
            state.search_active = true;
            return;
        }
        KeyCode::Char('v' | 'V') if matches!(state.tab, Tab::Envs | Tab::Temp) => {
            state.drawer_collapsed = !state.drawer_collapsed;
            return;
        }
        _ => {}
    }

    // 4. 分页面专属交互
    match state.tab {
        Tab::Overview => match key.code {
            KeyCode::Char('c' | 'C') => match state.overview_cleanup_target() {
                Some(OverviewTarget::OpenClean) => {
                    if state.selected_count() == 0 {
                        state.select_all_safe_reclaimable();
                    }
                    open_confirm_modal(state);
                }
                Some(OverviewTarget::OpenCaches) => {
                    state.tab = Tab::Caches;
                    state.on_tab_switched();
                }
                _ => state.set_toast(tr("暂无可清理项", "Nothing to clean"), false),
            },
            KeyCode::Char('k' | 'K') => {
                state.tab = Tab::Caches;
                state.on_tab_switched();
            }
            _ => {}
        },
        Tab::Ports => match key.code {
            KeyCode::Down | KeyCode::Char('j' | 'J') => move_cursor_down(state),
            KeyCode::Up | KeyCode::Char('k' | 'K') => move_cursor_up(state),
            KeyCode::Char('s' | 'S') => {
                if let (Some(row), Some(Ok(rows))) = (state.ports.selected(), &state.ports.data) {
                    match crate::scanner::ports::StopPlan::from_snapshot(row, rows) {
                        Ok(plan) => state.modal = Some(ModalState::ConfirmStopPort(Box::new(plan))),
                        Err(err) => state.set_toast(err, true),
                    }
                }
            }
            KeyCode::Esc => {
                state.ports.query.clear();
                state.ports.cursor = 0;
            }
            KeyCode::Char('o' | 'O') => trigger_open_selected_in_fm(state),
            _ => {}
        },
        Tab::Worktrees => match key.code {
            KeyCode::Down | KeyCode::Char('j' | 'J') => move_cursor_down(state),
            KeyCode::Up | KeyCode::Char('k' | 'K') => move_cursor_up(state),
            KeyCode::Esc => {
                state.worktrees.query.clear();
                state.worktrees.cursor = 0;
            }
            KeyCode::Char('o' | 'O') => trigger_open_selected_in_fm(state),
            _ => {}
        },
        Tab::Storage => match key.code {
            KeyCode::Down | KeyCode::Char('j' | 'J') => move_cursor_down(state),
            KeyCode::Up | KeyCode::Char('k' | 'K') => move_cursor_up(state),
            KeyCode::Char('g' | 'G') => {
                state.storage.toggle_docker_probe();
                state.set_toast(
                    if state.storage.include_docker {
                        tr(
                            "正在只读探测 Docker 镜像与构建缓存明细…",
                            "Probing read-only Docker df breakdown…",
                        )
                    } else {
                        tr("已关闭 Docker 实时探测", "Disabled Docker df probe")
                    },
                    false,
                );
            }
            KeyCode::Esc => {
                state.storage.query.clear();
                state.storage.cursor = 0;
            }
            KeyCode::Char('o' | 'O') => trigger_open_selected_in_fm(state),
            _ => {}
        },
        Tab::Caches => match key.code {
            KeyCode::Down | KeyCode::Char('j' | 'J') => move_cursor_down(state),
            KeyCode::Up | KeyCode::Char('k' | 'K') => move_cursor_up(state),
            KeyCode::Enter | KeyCode::Char('y' | 'Y' | 'c' | 'C') => {
                trigger_clean_selected_cache(state, workers);
            }
            KeyCode::Char('o' | 'O') => trigger_open_selected_in_fm(state),
            _ => {}
        },
        Tab::Envs => match key.code {
            KeyCode::Down | KeyCode::Char('j' | 'J') => move_cursor_down(state),
            KeyCode::Up | KeyCode::Char('k' | 'K') => move_cursor_up(state),
            KeyCode::Char('f' | 'F') => {
                state.env_filter = state.env_filter.next();
                state.clamp_cursors();
            }
            KeyCode::Char(' ') => state.toggle_current_selection(),
            KeyCode::Char('a' | 'A') => {
                state.select_all_safe_reclaimable();
                let msg = if is_zh() {
                    format!("已勾选 {} 个待清理环境", state.selected_env_ids.len())
                } else {
                    format!("Selected {} cleanable env(s)", state.selected_env_ids.len())
                };
                state.set_toast(msg, false);
            }
            KeyCode::Char('b' | 'B') => trigger_backup_selected_env(state),
            KeyCode::Char('z' | 'Z') => toggle_freeze_selected(state, workers),
            KeyCode::Char('o' | 'O') => trigger_open_selected_in_fm(state),
            KeyCode::Char('i' | 'I') => trigger_toggle_whitelist(state, workers),
            KeyCode::Enter | KeyCode::Char('c' | 'C') => open_confirm_modal(state),
            _ => {}
        },
        Tab::Temp => match key.code {
            KeyCode::Down | KeyCode::Char('j' | 'J') => move_cursor_down(state),
            KeyCode::Up | KeyCode::Char('k' | 'K') => move_cursor_up(state),
            KeyCode::Right | KeyCode::Enter => {
                let rows = state.visible_tmp_rows();
                if let Some(&TmpRow::Group(gi)) = rows.get(state.tmp_cursor) {
                    if !state.expanded_tmp_groups.remove(&gi) {
                        state.expanded_tmp_groups.insert(gi);
                    }
                    state.clamp_cursors();
                } else {
                    open_confirm_modal(state);
                }
            }
            KeyCode::Left => {
                let rows = state.visible_tmp_rows();
                if let Some(&row) = rows.get(state.tmp_cursor) {
                    let gi = match row {
                        TmpRow::Group(g) | TmpRow::Entry(g, _) => g,
                    };
                    state.expanded_tmp_groups.remove(&gi);
                    state.clamp_cursors();
                }
            }
            KeyCode::Char(' ') => state.toggle_current_selection(),
            KeyCode::Char('a' | 'A') => {
                state.select_all_safe_reclaimable();
                let msg = if is_zh() {
                    format!("已勾选 {} 个临时项", state.selected_tmp_ids.len())
                } else {
                    format!("Selected {} temp items", state.selected_tmp_ids.len())
                };
                state.set_toast(msg, false);
            }
            KeyCode::Char('z' | 'Z') => toggle_freeze_selected(state, workers),
            KeyCode::Char('o' | 'O') => trigger_open_selected_in_fm(state),
            KeyCode::Char('i' | 'I') => trigger_toggle_whitelist(state, workers),
            KeyCode::Char('c' | 'C') => open_confirm_modal(state),
            _ => {}
        },
        Tab::Guard => match key.code {
            KeyCode::Down | KeyCode::Char('j' | 'J') => move_cursor_down(state),
            KeyCode::Up | KeyCode::Char('k' | 'K') => move_cursor_up(state),
            KeyCode::Char('e' | 'E') => open_edit_rules_modal(state),
            KeyCode::Char('o' | 'O') => trigger_open_selected_in_fm(state),
            KeyCode::Char('u') => trigger_guard_restore_one(state, workers),
            KeyCode::Char('U') => trigger_guard_restore_all(state),
            KeyCode::Backspace | KeyCode::Delete | KeyCode::Char('c' | 'C') => {
                trigger_guard_purge_one(state);
            }
            KeyCode::Char('p') if state.all_disks_selected() => {
                trigger_guard_purge_all(state, true)
            }
            KeyCode::Char('p') => {
                let Some(dev) = state.effective_disk().map(|disk| disk.dev_id) else {
                    return;
                };
                let store = QuarantineStore::default_store();
                let Some(volume) = state.checked_volume_key(dev) else {
                    return;
                };
                let sum = store.purge_expired_on_volume(Utc::now(), &volume);
                let msg = if is_zh() {
                    format!(
                        "已永久删除本盘到期隔离项 {} 项（{}）",
                        sum.purged_count,
                        format_bytes(sum.freed_bytes)
                    )
                } else {
                    format!(
                        "Purged {} expired items on this disk ({})",
                        sum.purged_count,
                        format_bytes(sum.freed_bytes)
                    )
                };
                state.set_toast(msg, !sum.errors.is_empty());
                state.refresh_guard_info();
                state.refresh_live_disks();
            }
            KeyCode::Char('P') => trigger_guard_purge_all(state, false),
            KeyCode::Char('s' | 'S') => trigger_guard_toggle_service(state),
            KeyCode::Char('g' | 'G') => trigger_guard_dry_run(state, workers),
            _ => {}
        },
    }
}

fn trigger_backup_selected_env(state: &mut AppState) {
    if let Some(report) = &state.report {
        let rows = state.visible_env_rows();
        if let Some(&EnvListRow::Env(idx)) = rows.get(state.env_cursor) {
            let env = &report.envs[idx];
            if env.kind.is_python() {
                match backup_python_deps(&env.path, &Config::backups_dir(), &env.name) {
                    Ok(Some(p)) => {
                        let msg = if is_zh() {
                            format!("依赖清单已备份至 {}", shorten_home(&p))
                        } else {
                            format!("Requirements backed up to {}", shorten_home(&p))
                        };
                        state.set_toast(msg, false);
                    }
                    Ok(None) => state.set_toast(
                        tr(
                            "未在该环境中发现可导出的 Python 包",
                            "No exportable Python packages found in this environment",
                        ),
                        false,
                    ),
                    Err(e) => state.set_toast(e, true),
                }
            } else {
                state.set_toast(
                    tr(
                        "仅 Python 环境支持自动导出依赖清单",
                        "Dependency export is only supported for Python environments",
                    ),
                    false,
                );
            }
        } else {
            state.set_toast(
                tr("正式基础环境无需导出备份", "Official base runtimes do not need backup"),
                false,
            );
        }
    }
}

fn trigger_guard_toggle_service(state: &mut AppState) {
    if state.guard_status.running || state.guard_status.installed {
        match uninstall_guard_service() {
            Ok(()) => state.set_toast(
                tr("后台防爆守卫已停止并卸载", "Guard daemon stopped and uninstalled"),
                false,
            ),
            Err(e) => state.set_toast(e, true),
        }
    } else {
        match install_guard_service() {
            Ok(p) => {
                let msg = if is_zh() {
                    format!("后台守护已安装启动: {}", shorten_home(&p))
                } else {
                    format!("Guard daemon installed & started: {}", shorten_home(&p))
                };
                state.set_toast(msg, false);
            }
            Err(e) => state.set_toast(e, true),
        }
    }
    state.refresh_guard_info();
}

fn trigger_guard_dry_run(state: &mut AppState, workers: &mut AsyncWorkers) {
    if state.guard_checking {
        state.set_toast(
            tr("试跑巡检正在进行中，请稍候...", "Guard dry-run already in progress..."),
            false,
        );
        return;
    }
    state.guard_checking = true;
    state.set_toast(
        tr("已启动后台试跑巡检（不会真删）...", "Started background dry-run tick..."),
        false,
    );
    workers.guard_rx = Some(spawn_guard_dry_run(state.config.clone()));
}

fn adjust_rule(cfg: &mut Config, cursor: usize, delta: i64) {
    match cursor {
        0 => {
            cfg.guard.tmp_max_gb = (cfg.guard.tmp_max_gb + (delta * 5) as f64).clamp(5.0, 500.0);
        }
        1 => {
            let v = (cfg.tmp.keep_latest_per_group as i64 + delta).clamp(1, 30);
            cfg.tmp.keep_latest_per_group = v as usize;
        }
        2 => {
            let v = (cfg.tmp.min_idle_minutes as i64 + delta * 10).clamp(5, 1440);
            cfg.tmp.min_idle_minutes = v as u64;
        }
        3 => {
            let v = (cfg.tmp.max_keep_age_hours as i64 + delta * 6).clamp(6, 720);
            cfg.tmp.max_keep_age_hours = v as u64;
        }
        4 => {
            let v = (cfg.quarantine.retention_hours as i64 + delta * 12).clamp(1, 168);
            cfg.quarantine.retention_hours = v as u64;
        }
        5 => {
            cfg.guard.low_disk_alert_gb =
                (cfg.guard.low_disk_alert_gb + (delta * 5) as f64).clamp(5.0, 500.0);
        }
        6 => {
            cfg.quarantine.emergency_free_gb =
                (cfg.quarantine.emergency_free_gb + (delta * 5) as f64).clamp(5.0, 200.0);
        }
        _ => {}
    }
}

fn toggle_freeze_selected(state: &mut AppState, workers: &mut AsyncWorkers) {
    let Some(report) = &state.report else {
        return;
    };
    let hits = match state.tab {
        Tab::Envs => {
            let rows = state.visible_env_rows();
            match rows.get(state.env_cursor) {
                Some(&EnvListRow::Env(idx)) => report.envs[idx].active_pids.clone(),
                _ => Vec::new(),
            }
        }
        Tab::Temp => {
            let rows = state.visible_tmp_rows();
            match rows.get(state.tmp_cursor) {
                Some(&TmpRow::Entry(gi, ei)) => report.tmp_groups[gi].entries[ei]
                    .active_procs
                    .clone(),
                _ => Vec::new(),
            }
        }
        _ => Vec::new(),
    };

    if hits.is_empty() {
        state.set_toast(
            tr(
                "当前选中项没有运行中的占用进程（临时盘请先展开组再选中单个批次）",
                "No running process holding the selected item",
            ),
            false,
        );
        return;
    }

    match toggle_freeze_pids(&hits) {
        Ok((frozen, count)) => {
            let msg = if is_zh() {
                if frozen {
                    format!("已安全冻结 {count} 个进程 (SIGSTOP)，再按 z 可无损恢复继续运行")
                } else {
                    format!("已恢复 {count} 个进程继续运行 (SIGCONT)")
                }
            } else if frozen {
                format!("Frozen {count} process(es) (SIGSTOP). Press z again to resume")
            } else {
                format!("Resumed {count} process(es) (SIGCONT)")
            };
            state.set_toast(msg, false);
            trigger_rescan(state, workers);
        }
        Err(e) => state.set_toast(e, true),
    }
}

fn move_cursor_down(state: &mut AppState) {
    if let Some(modal) = state.modal.as_mut() {
        match modal {
            ModalState::CacheClean { caches, cursor } => {
                if !caches.is_empty() && *cursor + 1 < caches.len() {
                    *cursor += 1;
                }
            }
            ModalState::EditRules { cursor, .. }
                if *cursor < 6 => {
                    *cursor += 1;
                }
            _ => {}
        }
        return;
    }
    match state.tab {
        Tab::Envs => {
            let len = state.visible_env_rows().len();
            if len > 0 && state.env_cursor + 1 < len {
                state.env_cursor += 1;
                state.reset_detail_scroll();
            }
        }
        Tab::Temp => {
            let len = state.visible_tmp_rows().len();
            if len > 0 && state.tmp_cursor + 1 < len {
                state.tmp_cursor += 1;
                state.reset_detail_scroll();
            }
        }
        Tab::Caches => {
            let len = state.visible_caches().count();
            if len > 0 && state.cache_cursor + 1 < len {
                state.cache_cursor += 1;
            }
        }
        Tab::Ports => {
            if state.ports.cursor + 1 < state.ports.visible().count() {
                state.ports.cursor += 1;
            }
        }
        Tab::Worktrees => {
            if state.worktrees.cursor + 1 < state.worktrees.visible().count() {
                state.worktrees.cursor += 1;
            }
        }
        Tab::Storage => {
            if state.storage.cursor + 1 < state.storage.visible().count() {
                state.storage.cursor += 1;
            }
        }
        Tab::Guard => {
            let len = state.quarantine_items.len();
            if len > 0 && state.quarantine_cursor + 1 < len {
                state.quarantine_cursor += 1;
            }
        }
        Tab::Overview => {}
    }
}

fn move_cursor_up(state: &mut AppState) {
    if let Some(modal) = state.modal.as_mut() {
        match modal {
            ModalState::CacheClean { cursor, .. } | ModalState::EditRules { cursor, .. } => {
                *cursor = cursor.saturating_sub(1);
            }
            _ => {}
        }
        return;
    }
    match state.tab {
        Tab::Envs => {
            if state.env_cursor > 0 {
                state.env_cursor -= 1;
                state.reset_detail_scroll();
            }
        }
        Tab::Temp => {
            if state.tmp_cursor > 0 {
                state.tmp_cursor -= 1;
                state.reset_detail_scroll();
            }
        }
        Tab::Ports => state.ports.cursor = state.ports.cursor.saturating_sub(1),
        Tab::Worktrees => state.worktrees.cursor = state.worktrees.cursor.saturating_sub(1),
        Tab::Storage => state.storage.cursor = state.storage.cursor.saturating_sub(1),
        Tab::Caches => state.cache_cursor = state.cache_cursor.saturating_sub(1),
        Tab::Guard => state.quarantine_cursor = state.quarantine_cursor.saturating_sub(1),
        Tab::Overview => {}
    }
}

fn flip_language_with_toast(state: &mut AppState) {
    let next = toggle_lang();
    let msg = if is_zh() {
        format!("已切换为 {}（按 r 可极速同步刷新扫描详情文案）", next.display_name())
    } else {
        format!(
            "Switched to {} (press r to refresh scan reason details)",
            next.display_name()
        )
    };
    state.set_toast(msg, false);
}

fn trigger_clean_selected_cache(state: &mut AppState, workers: &mut AsyncWorkers) {
    if state.cache_cleaning {
        state.set_toast(
            tr("正在清理其他缓存，请稍候...", "Another cache cleanup is in progress..."),
            false,
        );
        return;
    }
    let Some(cache) = state.selected_cache().cloned()
    else {
        state.set_toast(
            tr("未选中可清理的开发缓存", "No cache selected"),
            false,
        );
        return;
    };
    start_cache_clean(state, workers, cache);
}

fn start_cache_clean(state: &mut AppState, workers: &mut AsyncWorkers, cache: CacheEntry) {
    let Some(volume) = state.checked_volume_key(cache.dev_id) else {
        return;
    };
    if !cache.is_cleanable() {
        state.set_toast(
            if is_zh() {
                format!("只读 · {}", cache.clean_hint)
            } else {
                format!("Read only · {}", cache.clean_hint)
            },
            true,
        );
        return;
    }
    state.cache_cleaning = true;
    let msg = if is_zh() {
        format!("正在后台执行 `{}`...", cache.clean_hint)
    } else {
        format!("Running `{}` in background...", cache.clean_hint)
    };
    state.set_toast(msg, false);
    workers.cache_rx = Some(spawn_cache_clean(
        cache,
        volume,
        workers.shared_caches.clone(),
        workers.active_cache_pid.clone(),
    ));
}

fn open_cache_clean_modal(state: &mut AppState) {
    let caches: Vec<_> = state.visible_caches().filter(|c| c.is_cleanable()).cloned().collect();
    if caches.is_empty() {
        state.set_toast(
            tr("没有可一键清理的缓存", "No cleanable caches"),
            false,
        );
        return;
    }
    state.modal = Some(ModalState::CacheClean { caches, cursor: 0 });
}

fn open_edit_rules_modal(state: &mut AppState) {
    state.modal = Some(ModalState::EditRules {
        cursor: 0,
        draft: Box::new(state.config.clone()),
    });
}

fn open_confirm_modal(state: &mut AppState) {
    let default_mode = CleanMode::Quarantine;
    if let Some((plan, devices)) = state.review_selection(default_mode, true) {
        state.modal = Some(ModalState::ConfirmClean { plan, devices });
    } else if state.selected_count() > 0 || state.tab == Tab::Overview {
        state.set_toast(
            tr(
                "勾选项中暂无可清理项",
                "No eligible items in this selection",
            ),
            false,
        );
    } else {
        state.set_toast(
            tr(
                "请先按 Space 勾选，或按 a 选择可清理项",
                "Press Space to select an item or a to select eligible items",
            ),
            false,
        );
    }
}

fn trigger_rescan(state: &mut AppState, workers: &mut AsyncWorkers) {
    if state.scanning {
        return;
    }
    state.scanning = true;
    state.scan_stage = tr("正在极速缓存重扫...", "Fast cached rescan...").to_string();
    state.rescan_pending = false;
    workers.scan_rx = Some(spawn_scan(state, workers.shared_caches.clone()));
}

fn trigger_guard_restore_one(state: &mut AppState, workers: &mut AsyncWorkers) {
    if let Some(item) = state.quarantine_items.get(state.quarantine_cursor).cloned() {
        let store = QuarantineStore::default_store();
        let Some(volume) = state.checked_volume_key(item.dev_id) else {
            return;
        };
        match store.restore_item_on_volume(&item.id, true, Some(&volume)) {
            Ok(restored) => {
                let msg = if is_zh() {
                    format!(
                        "已原路还原: {} ({})",
                        shorten_home(&restored.original_path),
                        format_bytes(restored.size_bytes)
                    )
                } else {
                    format!(
                        "Restored: {} ({})",
                        shorten_home(&restored.original_path),
                        format_bytes(restored.size_bytes)
                    )
                };
                state.set_toast(msg, false);
                state.refresh_guard_info();
                state.refresh_live_disks();
                trigger_rescan(state, workers);
            }
            Err(e) => state.set_toast(e, true),
        }
    } else {
        state.set_toast(
            tr("隔离仓当前为空，无需还原", "Quarantine vault is empty"),
            false,
        );
    }
}

fn trigger_guard_restore_all(state: &mut AppState) {
    if state.quarantine_items.is_empty() {
        state.set_toast(
            tr("隔离仓当前为空，无需还原", "Quarantine vault is empty"),
            false,
        );
    } else {
        state.modal = Some(ModalState::ConfirmRestoreAll {
            ids: state
                .quarantine_items
                .iter()
                .map(|i| i.id.clone())
                .collect(),
            total_bytes: state.quarantine_total_bytes(),
        });
    }
}

fn trigger_guard_purge_one(state: &mut AppState) {
    if let Some(item) = state.quarantine_items.get(state.quarantine_cursor).cloned() {
        state.modal = Some(ModalState::ConfirmPurgeOne {
            id: item.id,
            name: item.name,
            original_path: shorten_home(&item.original_path),
            size_bytes: item.size_bytes,
        });
    } else {
        state.set_toast(
            tr("隔离仓当前为空", "Quarantine vault is already empty"),
            false,
        );
    }
}

fn trigger_guard_purge_all(state: &mut AppState, expired_only: bool) {
    let now = Utc::now();
    let items: Vec<_> = state
        .quarantine_items
        .iter()
        .filter(|item| !expired_only || item.is_expired(now))
        .collect();
    if items.is_empty() {
        let msg = if expired_only {
            tr("没有已到期的隔离项", "No expired items")
        } else {
            tr("隔离仓当前为空", "Quarantine vault is already empty")
        };
        state.set_toast(msg, false);
    } else {
        state.modal = Some(ModalState::ConfirmPurgeAll {
            ids: items.iter().map(|i| i.id.clone()).collect(),
            total_bytes: items.iter().map(|i| i.size_bytes).sum(),
            expired_only,
        });
    }
}

fn trigger_open_selected_in_fm(state: &mut AppState) {
    let target = match state.tab {
        Tab::Envs => state.report.as_ref().and_then(|report| {
            let rows = state.visible_env_rows();
            match rows.get(state.env_cursor) {
                Some(&EnvListRow::Env(idx)) => report.envs.get(idx).map(|e| e.path.clone()),
                Some(&EnvListRow::Runtime(idx)) => report.runtimes.get(idx).map(|r| r.path.clone()),
                None => None,
            }
        }),
        Tab::Temp => state.report.as_ref().and_then(|report| {
            let rows = state.visible_tmp_rows();
            match rows.get(state.tmp_cursor) {
                Some(&TmpRow::Entry(gi, ei)) => report
                    .tmp_groups
                    .get(gi)
                    .and_then(|g| g.entries.get(ei))
                    .map(|e| e.path.clone()),
                Some(&TmpRow::Group(gi)) => report
                    .tmp_groups
                    .get(gi)
                    .and_then(|g| g.entries.first())
                    .map(|e| e.path.clone()),
                None => None,
            }
        }),
        Tab::Ports => state
            .ports
            .selected()
            .and_then(|p| p.cwd.as_ref().map(PathBuf::from)),
        Tab::Worktrees => state
            .worktrees
            .selected()
            .filter(|w| w.exists)
            .map(|w| w.path.clone()),
        Tab::Storage => state.storage.selected().map(|s| s.path.clone()),
        Tab::Caches => state.selected_cache().map(|c| c.path.clone()),
        Tab::Guard => state
            .quarantine_items
            .get(state.quarantine_cursor)
            .map(|item| {
                if item.payload_path.exists() {
                    item.payload_path.clone()
                } else {
                    item.original_path.clone()
                }
            }),
        Tab::Overview => None,
    };

    let Some(path) = target else {
        state.set_toast(tr("当前没有可定位的路径", "No path selected to reveal"), false);
        return;
    };
    match reveal_in_file_manager(&path) {
        Ok(()) => {
            let msg = if is_zh() {
                format!("已在文件管理器中定位: {}", shorten_home(&path))
            } else {
                format!("Revealed in file manager: {}", shorten_home(&path))
            };
            state.set_toast(msg, false);
        }
        Err(e) => state.set_toast(e, true),
    }
}

fn trigger_toggle_whitelist(state: &mut AppState, workers: &mut AsyncWorkers) {
    match state.tab {
        Tab::Envs => {
            let selected_env = state.report.as_ref().and_then(|report| {
                let rows = state.visible_env_rows();
                if let Some(&EnvListRow::Env(idx)) = rows.get(state.env_cursor) {
                    report.envs.get(idx).map(|e| (e.id.clone(), e.name.clone(), e.path.clone()))
                } else {
                    None
                }
            });
            let Some((id, name, path)) = selected_env else {
                state.set_toast(
                    tr(
                        "正式基础环境已永久受保护，无需手动加白名单",
                        "Official base runtimes are permanently protected",
                    ),
                    false,
                );
                return;
            };
            let added = state.config.toggle_protected_env(&path);
            if added {
                state.selected_env_ids.remove(&id);
            }
            match state.config.save() {
                Ok(()) => {
                    let msg = if is_zh() {
                        if added {
                            format!("已将 {name} 加入保护白名单（已保存 config.toml，后续不会清理）")
                        } else {
                            format!("已将 {name} 移出保护白名单（已保存 config.toml）")
                        }
                    } else if added {
                        format!("Protected {name} in whitelist (saved to config.toml)")
                    } else {
                        format!("Removed {name} from whitelist (saved to config.toml)")
                    };
                    state.set_toast(msg, false);
                    trigger_rescan(state, workers);
                }
                Err(e) => state.set_toast(e, true),
            }
        }
        Tab::Temp => {
            let target = state.report.as_ref().and_then(|report| {
                let rows = state.visible_tmp_rows();
                match rows.get(state.tmp_cursor) {
                    Some(&TmpRow::Group(gi)) => report.tmp_groups.get(gi).map(|g| {
                        let pat = if g.group_key.contains('*') || g.group_key.contains('?') {
                            g.group_key.clone()
                        } else {
                            format!("{}*", g.group_key)
                        };
                        let ids: Vec<String> = g.entries.iter().map(|e| e.id.clone()).collect();
                        (pat, ids)
                    }),
                    Some(&TmpRow::Entry(gi, ei)) => report
                        .tmp_groups
                        .get(gi)
                        .and_then(|g| g.entries.get(ei))
                        .map(|e| (e.name.clone(), vec![e.id.clone()])),
                    None => None,
                }
            });
            let Some((pattern, ids)) = target else {
                return;
            };
            let added = state.config.toggle_protected_tmp_pattern(&pattern);
            if added {
                for id in ids {
                    state.selected_tmp_ids.remove(&id);
                }
            }
            match state.config.save() {
                Ok(()) => {
                    let msg = if is_zh() {
                        if added {
                            format!("已将临时规则 `{pattern}` 加入保护白名单（已保存 config.toml）")
                        } else {
                            format!("已将临时规则 `{pattern}` 移出保护白名单（已保存 config.toml）")
                        }
                    } else if added {
                        format!("Protected temp pattern `{pattern}` (saved to config.toml)")
                    } else {
                        format!("Removed temp pattern `{pattern}` (saved to config.toml)")
                    };
                    state.set_toast(msg, false);
                    trigger_rescan(state, workers);
                }
                Err(e) => state.set_toast(e, true),
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod shortcut_tests {
    use super::*;
    use crate::i18n::{Lang, with_lang_override};

    #[test]
    fn tab_shortcuts_agree_with_navigation_and_restore_notice() {
        for (i, tab) in Tab::ALL.into_iter().enumerate() {
            let key = tab.key_hint().parse::<char>().unwrap();
            assert_eq!(Tab::from_key(key), Some(tab));
            assert_eq!(tab.next(), Tab::ALL[(i + 1) % Tab::ALL.len()]);
            assert_eq!(tab.next().prev(), tab);
        }
        for key in ['0', '9', 'c', 'u', '?'] {
            assert_eq!(Tab::from_key(key), None);
        }
        assert_eq!(Tab::from_key('4'), Some(Tab::Caches));
        assert_eq!(Tab::from_key('5'), Some(Tab::Guard));
        assert_eq!(Tab::from_key('6'), Some(Tab::Ports));
        assert_eq!(Tab::from_key('7'), Some(Tab::Worktrees));
        assert_eq!(Tab::from_key('8'), Some(Tab::Storage));
        for (lang, hint) in [
            (Lang::ZhCn, "[5 守卫] 按 u"),
            (Lang::En, "[5 Guard] Press u"),
        ] {
            let msg = with_lang_override(lang, || quarantine_notice(2, 1024));
            assert!(msg.contains(hint), "{msg}");
        }
    }
}

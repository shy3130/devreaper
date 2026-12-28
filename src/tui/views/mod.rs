pub mod caches;
pub mod envs;
pub mod guard;
pub mod modals;
pub mod overview;
mod ports;
pub mod temp;
mod worktrees;

use crate::domain::format_bytes;
use crate::i18n::{is_zh, tr};
use crate::tui::state::{
    AppState, DetailAction, ModalState, OverviewTarget, SidebarAction, Tab, UiHits,
};
use crate::tui::theme::{
    Theme, animated_wave_bar, mini_bar, pulse_accent, pulse_dot, pulse_green, pulse_rgb,
};
use ratatui::Frame;
use ratatui::layout::{Alignment, Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Padding, Paragraph, Wrap};
use unicode_width::UnicodeWidthStr;

/// 渲染底部抽屉右侧支持鼠标滚轮与 `[` `]` 滚动的内容区（自带右侧精致竖向滚动条）
pub fn render_scrollable_pane<'a>(
    f: &mut Frame,
    area: Rect,
    lines: Vec<Line<'a>>,
    state: &mut AppState,
) {
    state.hits.detail_rect = Some(area);
    if area.width == 0 || area.height == 0 {
        state.detail_max_scroll = 0;
        return;
    }

    let initial_lines = estimate_wrapped_lines(&lines, area.width);
    let show_scrollbar = initial_lines > area.height && area.width >= 10 && area.height >= 2;
    let text_width = if show_scrollbar {
        area.width.saturating_sub(2)
    } else {
        area.width
    };
    let total_lines = if show_scrollbar {
        estimate_wrapped_lines(&lines, text_width)
    } else {
        initial_lines
    };
    let max_scroll = total_lines.saturating_sub(area.height);
    state.detail_max_scroll = max_scroll;
    if state.detail_scroll > max_scroll {
        state.detail_scroll = max_scroll;
    }

    let para = Paragraph::new(lines)
        .wrap(Wrap { trim: false })
        .scroll((state.detail_scroll, 0));

    if show_scrollbar && max_scroll > 0 {
        let text_area = Rect::new(area.x, area.y, text_width, area.height);
        f.render_widget(para, text_area);

        let bar_area = Rect::new(area.x + area.width.saturating_sub(1), area.y, 1, area.height);
        let h = area.height as usize;
        let thumb_h = ((h * h) / (total_lines.max(1) as usize)).clamp(1, h);
        let max_top = h.saturating_sub(thumb_h);
        let thumb_top = (state.detail_scroll as usize * max_top) / (max_scroll.max(1) as usize);
        let sb_lines: Vec<Line<'static>> = (0..h)
            .map(|row| {
                if row >= thumb_top && row < thumb_top + thumb_h {
                    Line::styled("┃", Style::default().fg(Theme::ACCENT))
                } else {
                    Line::styled("│", Style::default().fg(Theme::TRACK))
                }
            })
            .collect();
        f.render_widget(Paragraph::new(sb_lines), bar_area);
    } else {
        f.render_widget(para, area);
    }
}

// 点击可先勾选当前行，键盘 c 只会预览已有勾选。
fn preview_label(state: &AppState) -> String {
    if state.selected_count() == 0 {
        tr(" 预览清理 ", " Preview ").to_owned()
    } else if state.search_active {
        tr(" 预览勾选项 ", " Preview picks ").to_owned()
    } else {
        tr(" [c] 预览勾选项 ", " [c] Preview picks ").to_owned()
    }
}

/// 渲染右对齐的可点击操作胶囊组，自动记录 `hits.detail_action_rects`
pub fn render_action_pills(
    f: &mut Frame,
    area: Rect,
    actions: &[(DetailAction, String, Style)],
    hits: &mut UiHits,
) {
    if area.width == 0 || actions.is_empty() {
        return;
    }
    let mut visible: Vec<(DetailAction, &str, Style, u16)> = Vec::new();
    let mut total_w = 0u16;
    for (act, label, style) in actions {
        let w = UnicodeWidthStr::width(label.as_str()) as u16;
        let gap = if visible.is_empty() { 0 } else { 1 };
        if total_w.saturating_add(gap).saturating_add(w) > area.width {
            break;
        }
        total_w = total_w.saturating_add(gap).saturating_add(w);
        visible.push((*act, label.as_str(), *style, w));
    }

    let start_x = area.x + area.width.saturating_sub(total_w);
    let mut x = start_x;
    let mut spans: Vec<Span<'_>> = Vec::new();
    if start_x > area.x {
        spans.push(Span::raw(" ".repeat((start_x - area.x) as usize)));
    }
    for (idx, (act, label, style, w)) in visible.into_iter().enumerate() {
        if idx > 0 {
            spans.push(Span::raw(" "));
            x = x.saturating_add(1);
        }
        hits.detail_action_rects
            .push((act, Rect::new(x, area.y, w, 1)));
        spans.push(Span::styled(label.to_string(), style));
        x = x.saturating_add(w);
    }
    f.render_widget(Paragraph::new(Line::from(spans)), area);
}

fn estimate_wrapped_lines(lines: &[Line<'_>], width: u16) -> u16 {
    if width == 0 {
        return 0;
    }
    let w = width as usize;
    lines
        .iter()
        .map(|l| {
            let lw = l.width();
            if lw <= w {
                1
            } else {
                lw.div_ceil(w) + 1
            }
        })
        .sum::<usize>()
        .min(u16::MAX as usize) as u16
}

pub fn render_app(f: &mut Frame, state: &mut AppState) {
    state.hits.clear();
    let area = f.area();

    // 黑曜石深空底色作为所有无框浮起卡片的清晰沟槽
    f.render_widget(
        Block::default().style(Style::default().bg(Theme::BG_BASE).fg(Theme::TEXT)),
        area,
    );

    // 极简 1 行无框顶栏 + 100% 全宽主画布 + 1 行精简底栏（不偷走哪怕 1 列横向宽度）
    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1), // 1 行无框顶栏
            Constraint::Length(1), // 1 行呼吸分隔（切页时微光闪烁）
            Constraint::Min(10),   // 100% 全宽主画布
            Constraint::Length(1), // 1 行底部停靠条
        ])
        .split(area);

    render_top_bar(f, rows[0], state);

    // 顶栏下方极细微的动态过渡分隔线（平时隐藏为纯深空留白，切页瞬间轻闪天青光带）
    if state.tab_flash > 0 {
        f.render_widget(
            Paragraph::new(Line::styled(
                "─".repeat(rows[1].width as usize),
                Style::default().fg(Theme::BORDER_FOCUS),
            )),
            rows[1],
        );
    }

    let canvas = Block::default()
        .style(Style::default().bg(Theme::BG_BASE))
        .padding(Padding::horizontal(1))
        .inner(rows[2]);

    match state.tab {
        Tab::Overview => overview::render(f, canvas, state),
        Tab::Envs => envs::render(f, canvas, state),
        Tab::Temp => temp::render(f, canvas, state),
        Tab::Caches => caches::render(f, canvas, state),
        Tab::Guard => guard::render(f, canvas, state),
        Tab::Ports => ports::render(f, canvas, state),
        Tab::Worktrees => worktrees::render_worktrees(f, canvas, state),
        Tab::Storage => worktrees::render_storage(f, canvas, state),
    }

    render_slim_dock(f, rows[3], state);

    if let Some(modal) = &state.modal {
        let all = state.all_disks_selected();
        match modal {
            ModalState::ConfirmStopPort(plan) => {
                modals::render_confirm_stop_port(f, area, plan, &mut state.hits)
            }
            ModalState::ConfirmClean { plan, devices } => {
                let volumes = if all {
                    state.live_disks.as_slice()
                } else {
                    &[]
                };
                modals::render_confirm_clean(f, area, plan, devices, volumes, &mut state.hits)
            }
            ModalState::ConfirmPurgeAll {
                ids,
                total_bytes,
                expired_only,
            } => modals::render_confirm_purge_all(
                f,
                area,
                ids.len(),
                *total_bytes,
                all,
                *expired_only,
                &mut state.hits,
            ),
            ModalState::ConfirmPurgeOne {
                name,
                original_path,
                size_bytes,
                ..
            } => modals::render_confirm_purge_one(
                f,
                area,
                name,
                original_path,
                *size_bytes,
                &mut state.hits,
            ),
            ModalState::ConfirmRestoreAll { ids, total_bytes } => {
                modals::render_confirm_restore_all(
                    f,
                    area,
                    ids.len(),
                    *total_bytes,
                    all,
                    &mut state.hits,
                )
            }
            ModalState::CacheClean { caches, cursor } => {
                modals::render_cache_clean(f, area, caches, *cursor, &mut state.hits)
            }
            ModalState::EditRules { cursor, draft } => {
                modals::render_edit_rules(f, area, *cursor, draft, &mut state.hits)
            }
            ModalState::Help => modals::render_help(f, area, &mut state.hits),
        }
    }
}

/// 1 行无框现代顶栏：零边框冗余，兼顾工作区切换、实时磁盘状态与语言/帮助微按钮
fn render_top_bar(f: &mut Frame, area: Rect, state: &mut AppState) {
    f.render_widget(
        Block::default().style(Style::default().bg(Theme::BG_SIDEBAR)),
        area,
    );

    let is_busy = state.restoring
        || state.purging
        || state.cache_cleaning
        || state.cleaning
        || state.guard_checking
        || state.scanning;
    let logo_color = if is_busy {
        pulse_accent(state.ui_tick)
    } else {
        Theme::PURPLE
    };

    let compact_tabs = area.width < 136;
    let tight_tabs = area.width < 114;
    let mut left_spans = vec![
        Span::raw(" "),
        Span::styled(
            "❖",
            Style::default()
                .fg(logo_color)
                .add_modifier(Modifier::BOLD),
        ),
        Span::raw(" "),
        Span::styled(
            "Dev",
            Style::default()
                .fg(Theme::ACCENT)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            "Reaper",
            Style::default()
                .fg(Theme::GREEN)
                .add_modifier(Modifier::BOLD),
        ),
        Span::raw("  "),
    ];

    if tight_tabs {
        left_spans.truncate(3);
    }
    let mut x = area.x + left_spans.iter().map(Span::width).sum::<usize>() as u16;
    for tab in Tab::ALL {
        let short_name = if compact_tabs && is_zh() {
            match tab {
                Tab::Overview => "概览",
                Tab::Envs => "环境",
                Tab::Temp => "临时",
                Tab::Caches => "缓存",
                Tab::Guard => "守卫",
                Tab::Ports => "端口",
                Tab::Worktrees => "工作树",
                Tab::Storage => "资产",
            }
        } else if compact_tabs {
            match tab {
                Tab::Overview => "Home",
                Tab::Envs => "Envs",
                Tab::Temp => "Temp",
                Tab::Caches => "Cache",
                Tab::Guard => "Guard",
                Tab::Ports => "Ports",
                Tab::Worktrees => "Trees",
                Tab::Storage => "Disk",
            }
        } else {
            tab.title()
        };
        let label = if tab == Tab::Guard && state.guard_status.running && !compact_tabs {
            format!(" {} {} ● ", tab.key_hint(), short_name)
        } else if tight_tabs {
            format!(" {}{} ", tab.key_hint(), short_name)
        } else {
            format!(" {} {} ", tab.key_hint(), short_name)
        };
        let w = UnicodeWidthStr::width(label.as_str()) as u16;
        state.hits.tab_rects.push((tab, Rect::new(x, area.y, w, 1)));
        x = x.saturating_add(w).saturating_add(1);

        if tab == state.tab {
            left_spans.push(Span::styled(
                label,
                Style::default()
                    .fg(Theme::BG_BASE)
                    .bg(Theme::ACCENT)
                    .add_modifier(Modifier::BOLD),
            ));
        } else {
            left_spans.push(Span::styled(
                label,
                Style::default()
                    .fg(Theme::SUBTEXT)
                    .bg(Theme::BG_SIDEBAR),
            ));
        }
        left_spans.push(Span::raw(" "));
    }

    let left_needed = x.saturating_sub(area.x);
    let min_right = if !is_busy && state.live_disks.len() > 1 {
        22
    } else {
        16
    };
    let left_w = left_needed.min(area.width.saturating_sub(min_right).max(20));
    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Length(left_w), Constraint::Min(10)])
        .split(area);

    let lang_badge = if is_zh() { " 中 " } else { " EN " };
    let help_badge = " ? ";
    let lw = UnicodeWidthStr::width(lang_badge) as u16;
    let hw = UnicodeWidthStr::width(help_badge) as u16;
    let right_end = cols[1].x + cols[1].width;
    if cols[1].width > hw {
        state.hits.help_rect = Some(Rect::new(right_end - hw - 1, cols[1].y, hw, 1));
    }
    if cols[1].width >= hw + lw + 2 {
        state.hits.lang_rect = Some(Rect::new(right_end - hw - lw - 2, cols[1].y, lw, 1));
    }

    let mut right_spans: Vec<Span<'_>> = Vec::new();
    let busy_info: Option<(String, Color)> = if state.restoring {
        Some((tr("还原隔离仓", "Restoring").to_string(), Theme::GREEN))
    } else if state.purging {
        Some((tr("清空隔离仓", "Purging").to_string(), Theme::AMBER))
    } else if state.cache_cleaning {
        Some((tr("清理包缓存", "Pruning cache").to_string(), Theme::PURPLE))
    } else if state.cleaning {
        Some((tr("安全清理中", "Cleaning").to_string(), Theme::AMBER))
    } else if state.guard_checking {
        Some((tr("试跑巡检中", "Dry-run").to_string(), Theme::AMBER))
    } else if state.scanning {
        Some((state.scan_stage.clone(), Theme::ACCENT))
    } else {
        None
    };

    if let Some((msg, col)) = busy_info {
        right_spans.extend(animated_wave_bar(5, state.ui_tick, col));
        right_spans.push(Span::styled(
            format!(" {msg}  "),
            Style::default().fg(col).add_modifier(Modifier::BOLD),
        ));
    } else if let Some(disk) = state.disk_display() {
        let low_threshold =
            (state.config.guard.low_disk_alert_gb * 1024.0 * 1024.0 * 1024.0) as u64;
        let is_low = disk.available_bytes < low_threshold;
        let dot_color = if is_low {
            pulse_rgb((255, 114, 144), state.ui_tick)
        } else {
            pulse_green(state.ui_tick)
        };
        right_spans.push(Span::styled(
            format!("{} ", pulse_dot(state.ui_tick)),
            Style::default().fg(dot_color),
        ));
        right_spans.push(Span::styled(
            format_bytes(disk.available_bytes),
            Style::default()
                .fg(if is_low { Theme::RED } else { Theme::GREEN })
                .add_modifier(Modifier::BOLD),
        ));
        right_spans.push(Span::styled(
            tr(" 可用", " free"),
            Style::default().fg(Theme::SUBTEXT),
        ));
        if state.disk_delta_bytes < 0 {
            right_spans.push(Span::styled(
                format!(" ▼{}", format_bytes(state.disk_delta_bytes.unsigned_abs())),
                Style::default().fg(Theme::RED),
            ));
        } else if state.disk_delta_bytes > 0 {
            right_spans.push(Span::styled(
                format!(" ▲{}", format_bytes(state.disk_delta_bytes as u64)),
                Style::default().fg(Theme::GREEN),
            ));
        }
        if state.auto_rescan {
            right_spans.push(Span::styled(" 60s", Style::default().fg(Theme::PURPLE)));
        }
        right_spans.push(Span::raw("  "));
    }

    // Keep the active disk visible on the detail tabs. Give it priority over
    // the free-space readout when the terminal is narrow.
    if !is_busy
        && state.live_disks.len() > 1
        && let Some(disk) = state.disk_display()
    {
        let space = cols[1].width.saturating_sub(lw + hw + 2) as usize;
        let mut used = right_spans.iter().map(Span::width).sum::<usize>();
        if used + disk.name.width() + 2 > space {
            right_spans.clear();
            used = 0;
        }
        let name = super::theme::truncate_middle(&disk.name, space.saturating_sub(used + 2));
        if !name.is_empty() {
            let label = Span::styled(format!("{name}  "), Style::default().fg(Theme::ACCENT));
            let width = label.width() as u16;
            let x = right_end.saturating_sub(lw + hw + 2 + used as u16 + width);
            state
                .hits
                .sidebar_actions
                .push((SidebarAction::CycleDisk, Rect::new(x, cols[1].y, width, 1)));
            right_spans.insert(0, label);
        }
    }
    right_spans.push(Span::styled(
        lang_badge,
        Style::default()
            .fg(Theme::ACCENT)
            .bg(Theme::CHIP_BG)
            .add_modifier(Modifier::BOLD),
    ));
    right_spans.push(Span::raw(" "));
    right_spans.push(Span::styled(
        help_badge,
        Style::default()
            .fg(Theme::SUBTEXT)
            .bg(Theme::CHIP_BG)
            .add_modifier(Modifier::BOLD),
    ));
    right_spans.push(Span::raw(" "));

    f.render_widget(Paragraph::new(Line::from(left_spans)), cols[0]);
    f.render_widget(
        Paragraph::new(Line::from(right_spans)).alignment(Alignment::Right),
        cols[1],
    );
}

/// 底部 1 行智能停靠栏：优先显示带倒计时条的 Toast，其次已勾选快捷清理条，空闲时自适应展示键帽
fn render_slim_dock(f: &mut Frame, area: Rect, state: &mut AppState) {
    f.render_widget(
        Block::default().style(Style::default().bg(Theme::BG_FOOTER)),
        area,
    );

    if !state.search_active
        && let Some((msg, is_err)) = state.active_toast()
    {
        let color = if is_err { Theme::RED } else { Theme::GREEN };
        let badge = if is_err { " ! " } else { " ✓ " };
        let mut spans = vec![
            Span::raw(" "),
            Span::styled(
                badge,
                Style::default()
                    .fg(Theme::BG_BASE)
                    .bg(color)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(format!("  {msg}  "), Style::default().fg(Theme::TEXT)),
        ];
        let ratio = state.toast_remaining_ratio();
        if ratio > 0.0 {
            let val = (ratio * 100.0).round() as u64;
            spans.extend(mini_bar(8, val, 100, color));
        }
        f.render_widget(Paragraph::new(Line::from(spans)), area);
        return;
    }

    // 勾选项会跨页保留。缓存和守卫页的 c 操作当前行，搜索中则是输入字符。
    if !state.search_active
        && matches!(state.tab, Tab::Overview | Tab::Envs | Tab::Temp)
        && state.selected_count() > 0
    {
        let summary = if is_zh() {
            format!(
                " ✦ 已勾选 {} 项 · 共 {} ",
                state.selected_count(),
                format_bytes(state.selected_total_bytes())
            )
        } else {
            format!(
                " ✦ Selected {} · Total {} ",
                state.selected_count(),
                format_bytes(state.selected_total_bytes())
            )
        };
        let clean_btn = tr(" [c] 预览勾选项 ", " [c] Preview selection ");
        let clear_btn = tr(" [x] 清空 ", " [x] Clear ");
        let sw = UnicodeWidthStr::width(summary.as_str()) as u16;
        let cw = UnicodeWidthStr::width(clean_btn) as u16;
        let xw = UnicodeWidthStr::width(clear_btn) as u16;
        let cx = area.x + 1 + sw + 2;
        if cx < area.x + area.width {
            state.hits.sidebar_actions.push((
                SidebarAction::OpenClean,
                Rect::new(cx, area.y, cw.min(area.x + area.width - cx), 1),
            ));
        }
        let xx = cx.saturating_add(cw).saturating_add(1);
        if xx < area.x + area.width {
            state.hits.sidebar_actions.push((
                SidebarAction::ClearSelection,
                Rect::new(xx, area.y, xw.min(area.x + area.width - xx), 1),
            ));
        }
        f.render_widget(
            Paragraph::new(Line::from(vec![
                Span::raw(" "),
                Span::styled(
                    summary,
                    Style::default()
                        .fg(Theme::BG_BASE)
                        .bg(Theme::AMBER)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::raw("  "),
                Span::styled(
                    clean_btn,
                    Style::default()
                        .fg(Theme::BG_BASE)
                        .bg(Theme::GREEN)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::raw(" "),
                Span::styled(
                    clear_btn,
                    Style::default().fg(Theme::SUBTEXT).bg(Theme::CHIP_BG),
                ),
            ])),
            area,
        );
        return;
    }

    let hints: Vec<(&str, &str)> = if state.search_active {
        vec![
            (tr("输入字符", "Type"), tr("实时过滤", "Filter")),
            ("Enter", tr("完成", "Apply")),
            ("Esc", tr("清除", "Clear")),
        ]
    } else {
        match state.tab {
            Tab::Overview => {
                let mut hints = Vec::new();
                match state.overview_cleanup_target() {
                    Some(OverviewTarget::OpenClean) => hints.push(("c", tr("预览清理", "Preview"))),
                    Some(OverviewTarget::OpenCaches) => {
                        hints.push((Tab::Caches.key_hint(), tr("查看缓存", "Review caches")));
                    }
                    _ => {}
                }
                hints.extend([
                    (tr("1-6/点击", "1-6/Click"), tr("切页", "Tabs")),
                    ("r", tr("刷新", "Rescan")),
                    ("t", tr("60s重扫", "Auto 60s")),
                    ("L", tr("中/En", "Lang")),
                    ("?", tr("帮助", "Help")),
                    ("q", tr("退出", "Quit")),
                ]);
                hints
            }
            Tab::Envs => vec![
                ("Space", tr("勾选", "Pick")),
                ("a", tr("全选可清项", "Pick eligible")),
                ("/", tr("搜索", "Search")),
                ("f", tr("筛选", "Filter")),
                ("v", tr("收展详情", "Drawer")),
                ("[ ]", tr("滚进程", "Scroll")),
                ("z", tr("冻结", "Freeze")),
                ("o", tr("定位", "Reveal")),
                ("q", tr("退出", "Quit")),
            ],
            Tab::Temp => {
                let mut hints = Vec::new();
                if state
                    .hits
                    .detail_action_rects
                    .iter()
                    .any(|(a, _)| *a == DetailAction::ToggleExpand)
                {
                    hints.push(("Enter", tr("收展分组", "Toggle group")));
                }
                hints.extend([
                    ("Space", tr("勾选", "Pick")),
                    ("a", tr("全选可清项", "Pick eligible")),
                    ("/", tr("搜索", "Search")),
                    ("v", tr("收展详情", "Drawer")),
                    ("q", tr("退出", "Quit")),
                ]);
                hints
            }
            Tab::Caches => {
                let mut hints = Vec::new();
                if let Some(cache) = state.selected_cache() {
                    hints.push(("↑↓", tr("选择", "Select")));
                    if cache.is_cleanable() && !state.cache_cleaning {
                        hints.push(("Enter/c", tr("直接清理当前缓存", "Clean this cache now")));
                    }
                    hints.push(("o", tr("定位", "Reveal")));
                }
                hints.extend([("r", tr("刷新", "Rescan")), ("q", tr("退出", "Quit"))]);
                hints
            }
            Tab::Ports => {
                let mut hints = vec![("↑↓", tr("选择", "Select")), ("/", tr("搜索", "Search"))];
                if state.ports.selected().is_some_and(|row| row.stop_started_at.is_some()) {
                    hints.push(("s", tr("停止进程", "Stop process")));
                }
                hints.extend([
                    ("r", tr("刷新端口", "Refresh ports")),
                    ("o", tr("定位目录", "Reveal folder")),
                    ("q", tr("退出", "Quit")),
                ]);
                hints
            }
            Tab::Worktrees => vec![
                ("↑↓", tr("选择", "Select")),
                ("/", tr("搜索", "Search")),
                ("r", tr("重新审计", "Rescan")),
                ("o", tr("定位目录", "Reveal")),
                ("q", tr("退出", "Quit")),
            ],
            Tab::Storage => vec![
                ("↑↓", tr("选择", "Select")),
                ("/", tr("搜索", "Search")),
                ("g", tr("探测 Docker", "Docker df")),
                ("r", tr("刷新", "Rescan")),
                ("o", tr("定位目录", "Reveal")),
                ("q", tr("退出", "Quit")),
            ],
            Tab::Guard => {
                let mut hints = Vec::new();
                if !state.quarantine_items.is_empty() {
                    hints.push(("u/U", tr("还原单项/全部", "Restore one/all")));
                    hints.push(("c/P", tr("永久删除单项/全部", "Purge one/all")));
                }
                hints.extend([
                    ("s", tr("启停守护", "Guard")),
                    ("g", tr("试跑", "Dry-run")),
                    ("e", tr("改规则", "Rules")),
                    ("q", tr("退出", "Quit")),
                ]);
                hints
            }
        }
    };

    let max_w = area.width as usize;
    let mut used_w = 1usize;
    let mut spans = vec![Span::raw(" ")];
    for (key, desc) in hints {
        let k_text = format!(" {key} ");
        let d_text = format!(" {desc}  ");
        let item_w =
            UnicodeWidthStr::width(k_text.as_str()) + UnicodeWidthStr::width(d_text.as_str());
        if used_w + item_w > max_w {
            break;
        }
        spans.push(Span::styled(
            k_text,
            Style::default()
                .fg(Theme::ACCENT)
                .bg(Theme::CHIP_BG)
                .add_modifier(Modifier::BOLD),
        ));
        spans.push(Span::styled(d_text, Style::default().fg(Theme::SUBTEXT)));
        used_w += item_w;
    }

    f.render_widget(Paragraph::new(Line::from(spans)), area);
}

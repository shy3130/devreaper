use crate::config::{Config, shorten_home};
use crate::domain::format_bytes;
use crate::i18n::{is_zh, tr};
use crate::platform::service::service_manager_label;
use crate::tui::state::{AppState, GuardAction, GuardServiceAction};
use crate::tui::theme::{
    Theme, animated_wave_bar, pulse_dot, pulse_green, truncate_middle, truncate_width,
};
use chrono::Utc;
use ratatui::Frame;
use ratatui::layout::{Alignment, Constraint, Direction, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{List, ListItem, ListState, Paragraph};
use unicode_width::UnicodeWidthStr;

pub fn render(f: &mut Frame, area: Rect, state: &mut AppState) {
    // 无框 2×2 浮起工作区：上方并排状态与策略仅占 6 行，下方宽敞展示隔离仓与审计时间线
    let rows = Layout::default()
        .direction(Direction::Vertical)
        .spacing(1)
        .constraints([Constraint::Length(6), Constraint::Min(10)])
        .split(area);

    let top = Layout::default()
        .direction(Direction::Horizontal)
        .spacing(1)
        .constraints([Constraint::Percentage(48), Constraint::Percentage(52)])
        .split(rows[0]);

    render_status(f, top[0], state);
    state.hits.rules_card_rect = Some(top[1]);
    render_rules(f, top[1], state);

    let bottom = Layout::default()
        .direction(Direction::Horizontal)
        .spacing(1)
        .constraints([Constraint::Percentage(58), Constraint::Percentage(42)])
        .split(rows[1]);

    render_quarantine(f, bottom[0], state);
    render_audit(f, bottom[1], state);
}

fn render_status(f: &mut Frame, area: Rect, state: &mut AppState) {
    let gs = &state.guard_status;
    let svc = service_manager_label();
    let block = if gs.running {
        Theme::surface_accent(Theme::GREEN)
    } else {
        Theme::surface(false)
    };
    let inner = block.inner(area);
    f.render_widget(block, area);

    let sections = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Length(1),
        ])
        .split(inner);

    // 标题 + 运行态
    let hdr_cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Min(14), Constraint::Length(18)])
        .split(sections[0]);
    f.render_widget(
        Paragraph::new(Theme::panel_title(
            if is_zh() {
                format!("整机守卫 ({svc})")
            } else {
                format!("System Guard ({svc})")
            },
            if gs.running {
                Theme::GREEN
            } else {
                Theme::AMBER
            },
        )),
        hdr_cols[0],
    );
    let badge = if gs.running {
        Line::from(vec![
            Span::styled(
                format!("{} ", pulse_dot(state.ui_tick)),
                Style::default().fg(pulse_green(state.ui_tick)),
            ),
            Span::styled(
                tr("运行中", "ACTIVE"),
                Style::default()
                    .fg(Theme::GREEN)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                format!(
                    " · {}",
                    gs.rss_bytes.map(format_bytes).unwrap_or_else(|| "-".into())
                ),
                Style::default().fg(Theme::MUTED),
            ),
        ])
    } else {
        Line::styled(
            tr("○ 未启动", "○ STOPPED"),
            Style::default()
                .fg(Theme::AMBER)
                .add_modifier(Modifier::BOLD),
        )
    };
    f.render_widget(
        Paragraph::new(badge).alignment(Alignment::Right),
        hdr_cols[1],
    );

    // 行 2：可点击服务控制按钮（[s] 启停守护 + [g] 立即试跑）
    let toggle_label = if gs.running || gs.installed {
        tr(" [s] 停止守护 ", " [s] Stop Guard ")
    } else {
        tr(" [s] 启动守护 ", " [s] Start Guard ")
    };
    let toggle_style = if gs.running || gs.installed {
        Style::default()
            .fg(Theme::AMBER)
            .bg(Theme::CHIP_BG)
            .add_modifier(Modifier::BOLD)
    } else {
        Style::default()
            .fg(Theme::BG_BASE)
            .bg(Theme::GREEN)
            .add_modifier(Modifier::BOLD)
    };
    let dry_label = tr(" [g] 立即试跑巡检 ", " [g] Dry-Run Tick ");
    let dry_style = Style::default()
        .fg(Theme::ACCENT)
        .bg(Theme::CHIP_BG)
        .add_modifier(Modifier::BOLD);

    let btn_row = sections[2];
    let mut x = btn_row.x;
    let w1 = UnicodeWidthStr::width(toggle_label) as u16;
    state.hits.guard_service_rects.push((
        GuardServiceAction::ToggleService,
        Rect::new(x, btn_row.y, w1.min(btn_row.width), 1),
    ));
    x = x.saturating_add(w1).saturating_add(1);
    let w2 = UnicodeWidthStr::width(dry_label) as u16;
    if x < btn_row.x.saturating_add(btn_row.width) {
        state.hits.guard_service_rects.push((
            GuardServiceAction::DryRun,
            Rect::new(x, btn_row.y, w2.min(btn_row.x + btn_row.width - x), 1),
        ));
    }
    f.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled(toggle_label, toggle_style),
            Span::raw(" "),
            Span::styled(dry_label, dry_style),
        ])),
        btn_row,
    );

    // 行 3：试跑进度波或最近结果
    let max_line_w = sections[3].width as usize;
    let check_line = if state.guard_checking {
        let mut s = animated_wave_bar(6, state.ui_tick, Theme::AMBER);
        s.push(Span::styled(
            format!(
                " {}",
                tr("正在试跑巡检(不删文件)...", "Running dry-run tick...")
            ),
            Style::default().fg(Theme::AMBER),
        ));
        Line::from(s)
    } else if let Some((ts, rep)) = &state.last_guard_check {
        let local_time = ts.with_timezone(&chrono::Local).format("%H:%M:%S");
        let handled = rep.freed_bytes + rep.quarantined_bytes;
        let summary = if is_zh() {
            format!(
                "✓ 试跑 {local_time}: 临时盘 {} · 可处理 {} 项 ({})",
                format_bytes(rep.tmp_total_bytes),
                rep.reaped_items,
                format_bytes(handled),
            )
        } else {
            format!(
                "✓ Dry-Run {local_time}: temp {} · {} items ({})",
                format_bytes(rep.tmp_total_bytes),
                rep.reaped_items,
                format_bytes(handled),
            )
        };
        Line::styled(
            truncate_width(&summary, max_line_w),
            Style::default()
                .fg(Theme::GREEN)
                .add_modifier(Modifier::BOLD),
        )
    } else {
        Line::styled(
            if let Some(pid) = gs.pid {
                format!(
                    "PID {pid} · {}",
                    tr(
                        "每分钟低开销巡检，未变目录零扫描",
                        "Low-overhead 60s check with mtime cache"
                    )
                )
            } else {
                tr(
                    "开启后按配置自动看守 /tmp，防长任务撑爆硬盘",
                    "Watches /tmp automatically to prevent disk exhaustion",
                )
                .to_string()
            },
            Style::default().fg(Theme::MUTED),
        )
    };
    f.render_widget(Paragraph::new(check_line), sections[3]);

    let path_budget = max_line_w.saturating_sub(8).max(12);
    f.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled(tr("服务  ", "Svc   "), Style::default().fg(Theme::MUTED)),
            Span::styled(
                truncate_middle(&shorten_home(&gs.plist_path), path_budget),
                Style::default().fg(Theme::SUBTEXT),
            ),
        ])),
        sections[4],
    );
    f.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled(tr("配置  ", "Cfg   "), Style::default().fg(Theme::MUTED)),
            Span::styled(
                truncate_middle(&shorten_home(&Config::config_path()), path_budget),
                Style::default().fg(Theme::SUBTEXT),
            ),
        ])),
        sections[5],
    );
}

fn render_rules(f: &mut Frame, area: Rect, state: &AppState) {
    let g = &state.config.guard;
    let t = &state.config.tmp;
    let q = &state.config.quarantine;
    let block = Theme::surface(false);
    let inner = block.inner(area);
    f.render_widget(block, area);

    let sections = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(1), Constraint::Min(1)])
        .split(inner);

    let hdr_cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Min(14), Constraint::Length(14)])
        .split(sections[0]);
    f.render_widget(
        Paragraph::new(Theme::panel_title(
            tr("生效策略", "Active Policy"),
            Theme::ACCENT,
        )),
        hdr_cols[0],
    );
    f.render_widget(
        Paragraph::new(Line::styled(
            tr(" [e] 调整规则 ", " [e] Edit "),
            Style::default()
                .fg(Theme::ACCENT)
                .bg(Theme::CHIP_BG)
                .add_modifier(Modifier::BOLD),
        ))
        .alignment(Alignment::Right),
        hdr_cols[1],
    );

    let val_w = (sections[1].width as usize).saturating_sub(12).max(12);
    let rows: Vec<(&str, String, ratatui::style::Color)> = if is_zh() {
        vec![
            (
                "巡检周期  ",
                format!("每 {}s（未变目录命中缓存，零磁盘遍历）", g.interval_seconds),
                Theme::TEXT,
            ),
            (
                "临时盘线  ",
                format!(
                    "> {:.0}G→{:.0}G · 留{}批 · 冷{}m · >{}h",
                    g.tmp_max_gb,
                    g.tmp_max_gb * 0.75,
                    t.keep_latest_per_group,
                    t.min_idle_minutes,
                    t.max_keep_age_hours
                ),
                Theme::AMBER,
            ),
            (
                "隔离兜底  ",
                format!("保留 {}h 可随时原路还原 · 到期自动释放", q.retention_hours),
                Theme::GREEN,
            ),
            (
                "急救红线  ",
                format!(
                    "可用 < {:.0}G 穿透释放隔离仓 · < {:.0}G 发通知",
                    q.emergency_free_gb, g.low_disk_alert_gb
                ),
                Theme::TEXT,
            ),
            (
                "回收方式  ",
                match g.auto_reap_mode.as_str() {
                    "trash" => "移入系统废纸篓".to_string(),
                    "permanent" => "直接释放磁盘空间".to_string(),
                    _ => "延迟隔离仓（跌破急救线自动穿透直释）".to_string(),
                },
                Theme::BLUE,
            ),
        ]
    } else {
        vec![
            (
                "Interval  ",
                format!(
                    "Every {}s (mtime-cached, zero idle walk)",
                    g.interval_seconds
                ),
                Theme::TEXT,
            ),
            (
                "Temp Cap  ",
                format!(
                    "> {:.0}G -> {:.0}G · keep {} · {}m cool · >{}h",
                    g.tmp_max_gb,
                    g.tmp_max_gb * 0.75,
                    t.keep_latest_per_group,
                    t.min_idle_minutes,
                    t.max_keep_age_hours
                ),
                Theme::AMBER,
            ),
            (
                "Vault     ",
                format!("Retain {}h reversible before auto-purge", q.retention_hours),
                Theme::GREEN,
            ),
            (
                "Emergency ",
                format!(
                    "Free < {:.0}G auto-purge · < {:.0}G notify",
                    q.emergency_free_gb, g.low_disk_alert_gb
                ),
                Theme::TEXT,
            ),
            (
                "Reap Mode ",
                match g.auto_reap_mode.as_str() {
                    "trash" => "OS Trash".to_string(),
                    "permanent" => "Permanent delete".to_string(),
                    _ => "Quarantine (auto-escalates under emergency)".to_string(),
                },
                Theme::BLUE,
            ),
        ]
    };

    let lines: Vec<Line<'_>> = rows
        .into_iter()
        .map(|(k, v, c)| {
            Line::from(vec![
                Span::styled(k, Style::default().fg(Theme::MUTED)),
                Span::styled(truncate_width(&v, val_w), Style::default().fg(c)),
            ])
        })
        .collect();

    f.render_widget(Paragraph::new(lines), sections[1]);
}

fn render_quarantine(f: &mut Frame, area: Rect, state: &mut AppState) {
    let total = state.quarantine_total_bytes();
    let title = if is_zh() {
        format!(
            "{} · {} 项 · {}",
            if state.all_disks_selected() {
                "全部磁盘隔离仓"
            } else {
                "本盘隔离仓"
            },
            state.quarantine_items.len(),
            format_bytes(total)
        )
    } else {
        format!(
            "{} · {} items · {}",
            if state.all_disks_selected() {
                "All volumes"
            } else {
                "Disk Vault"
            },
            state.quarantine_items.len(),
            format_bytes(total)
        )
    };

    let block = Theme::surface(true);
    let inner = block.inner(area);
    f.render_widget(block, area);

    if state.quarantine_items.is_empty() {
        f.render_widget(
            Paragraph::new(vec![
                Theme::panel_title(title, Theme::ACCENT),
                Line::raw(""),
                Line::styled(
                    tr("✓ 隔离仓为空。", "✓ No quarantined items."),
                    Style::default()
                        .fg(Theme::GREEN)
                        .add_modifier(Modifier::BOLD),
                ),
                Line::raw(""),
                Line::styled(
                    tr(
                        "默认「延迟隔离」清理的文件会暂存于此，缓冲期内可随时单条或批量原路还原。",
                        "Items cleaned in default Quarantine mode stay here for instant single or bulk restore.",
                    ),
                    Style::default().fg(Theme::SUBTEXT),
                ),
                Line::raw(""),
                Line::styled(
                    if state.quarantine_unavailable.is_empty() {
                        String::new()
                    } else if is_zh() {
                        format!(
                            "⚠ 另有 {} 项位于未挂载磁盘/暂不可读（元数据已保留）",
                            state.quarantine_unavailable.len()
                        )
                    } else {
                        format!(
                            "⚠ {} more item(s) on unmounted/unreadable volumes (records kept)",
                            state.quarantine_unavailable.len()
                        )
                    },
                    Style::default().fg(Theme::AMBER),
                ),
            ]),
            inner,
        );
        return;
    }

    let has_unavailable = !state.quarantine_unavailable.is_empty();
    let sections = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1),                                   // 抬头
            Constraint::Length(2),                                   // 4 按钮 + 分隔线
            Constraint::Length(if has_unavailable { 1 } else { 0 }), // 离线隔离项提示
            Constraint::Min(2),                                      // 隔离列表
            Constraint::Length(2),                                   // 底部原路径托盘
        ])
        .split(inner);

    f.render_widget(
        Paragraph::new(Theme::panel_title(title, Theme::ACCENT)),
        sections[0],
    );

    let compact = sections[1].width < 59;
    let btns: [(GuardAction, &str, Style); 4] = [
        (
            GuardAction::RestoreOne,
            if compact {
                tr("[u]还原", "[u]Restore")
            } else {
                tr(" [u] 还原 ", " [u] Restore ")
            },
            Style::default()
                .fg(Theme::BG_BASE)
                .bg(Theme::GREEN)
                .add_modifier(Modifier::BOLD),
        ),
        (
            GuardAction::RestoreAll,
            if compact {
                tr("[U]全部还原", "[U]Restore all")
            } else {
                tr(" [U] 全部还原 ", " [U] Restore All ")
            },
            Style::default()
                .fg(Theme::BG_BASE)
                .bg(Theme::BLUE)
                .add_modifier(Modifier::BOLD),
        ),
        (
            GuardAction::PurgeOne,
            if compact {
                tr("[c]删除", "[c]Del")
            } else {
                tr(" [c] 删除 ", " [c] Purge ")
            },
            Style::default()
                .fg(Theme::BG_BASE)
                .bg(Theme::AMBER)
                .add_modifier(Modifier::BOLD),
        ),
        (
            GuardAction::PurgeAll,
            if compact {
                tr("[P]清空", "[P]Del all")
            } else {
                tr(" [P] 清空 ", " [P] Purge All ")
            },
            Style::default()
                .fg(Theme::BG_BASE)
                .bg(Theme::RED)
                .add_modifier(Modifier::BOLD),
        ),
    ];

    let mut x = sections[1].x;
    let mut bar_spans = Vec::new();
    for (idx, (action, label, style)) in btns.into_iter().enumerate() {
        if idx > 0 {
            bar_spans.push(Span::raw(" "));
            x = x.saturating_add(1);
        }
        let w = UnicodeWidthStr::width(label) as u16;
        if x.saturating_add(w) > sections[1].right() {
            break;
        }
        state
            .hits
            .guard_action_rects
            .push((action, Rect::new(x, sections[1].y, w, 1)));
        x = x.saturating_add(w);
        bar_spans.push(Span::styled(label, style));
    }
    let sep = Line::styled(
        "─".repeat(sections[1].width as usize),
        Style::default().fg(Theme::BORDER),
    );
    f.render_widget(
        Paragraph::new(vec![Line::from(bar_spans), sep]),
        sections[1],
    );

    if has_unavailable {
        let n = state.quarantine_unavailable.len();
        let notice = if is_zh() {
            format!("⚠ 另有 {n} 项位于未挂载磁盘/暂不可读（还原元数据已保留，接回磁盘后可还原）")
        } else {
            format!(
                "⚠ {n} more item(s) on unmounted/unreadable volumes (records kept; reconnect to restore)"
            )
        };
        f.render_widget(
            Paragraph::new(Line::styled(
                truncate_width(&notice, sections[2].width as usize),
                Style::default().fg(Theme::AMBER),
            )),
            sections[2],
        );
    }

    let now = Utc::now();
    let list_area = sections[3];
    let name_w = (list_area.width as usize).saturating_sub(22).max(12);
    let items: Vec<ListItem> = state
        .quarantine_items
        .iter()
        .map(|item| {
            let left_mins = (item.expires_at - now).num_minutes();
            let (exp_text, exp_color) = if left_mins <= 0 {
                (tr("已到期", "expired").to_string(), Theme::RED)
            } else if left_mins < 60 {
                (
                    if is_zh() {
                        format!("剩{left_mins}m")
                    } else {
                        format!("{left_mins}m")
                    },
                    Theme::AMBER,
                )
            } else {
                let h = left_mins / 60;
                (
                    if is_zh() {
                        format!("剩{h}h")
                    } else {
                        format!("{h}h")
                    },
                    Theme::GREEN,
                )
            };

            ListItem::new(Line::from(vec![
                Span::styled(
                    format!("{:>9}  ", format_bytes(item.size_bytes)),
                    Theme::size_style(item.size_bytes),
                ),
                Span::styled(format!("{:<7} ", exp_text), Style::default().fg(exp_color)),
                Span::styled(
                    truncate_middle(&state.scoped_name(item.dev_id, &item.name), name_w),
                    Style::default().fg(Theme::TEXT),
                ),
            ]))
        })
        .collect();

    state.hits.list_rect = Some(list_area);

    let mut list_state = ListState::default();
    list_state.select(Some(state.quarantine_cursor));

    let list = List::new(items)
        .highlight_style(Theme::row_selected())
        .highlight_symbol("▌ ");

    f.render_stateful_widget(list, list_area, &mut list_state);
    state.hits.list_offset = list_state.offset();

    if let Some(sel) = state.quarantine_items.get(state.quarantine_cursor) {
        let q_time = sel
            .quarantined_at
            .with_timezone(&chrono::Local)
            .format("%m-%d %H:%M");
        let path_w = (sections[3].width as usize).saturating_sub(10).max(16);
        let detail = vec![
            Line::from(vec![
                Span::styled(tr(" 原路径 ", " From "), Style::default().fg(Theme::MUTED)),
                Span::styled(
                    truncate_middle(&shorten_home(&sel.original_path), path_w),
                    Style::default().fg(Theme::ACCENT),
                ),
            ]),
            Line::from(vec![
                Span::styled(tr(" 原因   ", " Why  "), Style::default().fg(Theme::MUTED)),
                Span::styled(sel.reason.clone(), Style::default().fg(Theme::SUBTEXT)),
                Span::styled(
                    if is_zh() {
                        format!("  · 隔离于 {q_time} · [o]定位")
                    } else {
                        format!("  · {q_time} · [o] reveal")
                    },
                    Style::default().fg(Theme::MUTED),
                ),
            ]),
        ];
        f.render_widget(
            Paragraph::new(detail).style(Style::default().bg(Theme::BG_TABLE_HEAD)),
            sections[4],
        );
    }
}

fn render_audit(f: &mut Frame, area: Rect, state: &AppState) {
    let title = if is_zh() {
        format!("整机审计 · {} 条", state.audit_logs.len())
    } else {
        format!("System Audit · {}", state.audit_logs.len())
    };
    let block = Theme::surface(false);
    let inner = block.inner(area);
    f.render_widget(block, area);

    let sections = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(2), Constraint::Min(1)])
        .split(inner);

    f.render_widget(
        Paragraph::new(vec![
            Theme::panel_title(title, Theme::PURPLE),
            Line::styled(
                "─".repeat(sections[0].width as usize),
                Style::default().fg(Theme::BORDER),
            ),
        ]),
        sections[0],
    );

    if state.audit_logs.is_empty() {
        f.render_widget(
            Paragraph::new(tr(
                "暂无操作记录。所有清理、还原和自动释放都会记录在这里。",
                "No audit records yet. Cleanups, restores, and purges are logged here.",
            )),
            sections[1],
        );
        return;
    }

    let target_w = (sections[1].width as usize).saturating_sub(29).max(10);
    let items: Vec<ListItem> = state
        .audit_logs
        .iter()
        .rev()
        .map(|rec| {
            let (status_label, status_color) = match rec.status.as_str() {
                "ok" => (tr("完成", "ok  "), Theme::GREEN),
                "restored" => (tr("还原", "undo"), Theme::GREEN),
                "quarantined" => (tr("隔离", "hold"), Theme::BLUE),
                "purged" => (tr("清除", "del "), Theme::BLUE),
                "alert" => (tr("预警", "warn"), Theme::AMBER),
                "skipped_busy" => (tr("占用", "busy"), Theme::PURPLE),
                _ => (tr("失败", "err "), Theme::RED),
            };
            ListItem::new(Line::from(vec![
                Span::styled("● ", Style::default().fg(status_color)),
                Span::styled(
                    format!("{} ", rec.timestamp.format("%m-%d %H:%M")),
                    Style::default().fg(Theme::MUTED),
                ),
                Span::styled(
                    format!("{status_label} "),
                    Style::default()
                        .fg(status_color)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    format!("{:>8} ", format_bytes(rec.bytes)),
                    Theme::size_style(rec.bytes),
                ),
                Span::styled(
                    truncate_width(&rec.target_name, target_w),
                    Style::default().fg(Theme::TEXT),
                ),
            ]))
        })
        .collect();

    f.render_widget(List::new(items), sections[1]);
}

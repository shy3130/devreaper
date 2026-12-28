use crate::config::Config;
use crate::domain::{CacheEntry, CleanMode, CleanPlan, DiskUsage, format_bytes};
use crate::i18n::{is_zh, pad_right, tr};
use crate::tui::state::{ModalAction, Tab, UiHits};
use crate::tui::theme::{Theme, dim_backdrop, section_divider};
use ratatui::Frame;
use ratatui::layout::{Alignment, Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{
    Block, BorderType, Borders, Clear, List, ListItem, ListState, Padding, Paragraph, Wrap,
};
use std::collections::HashMap;
use std::path::PathBuf;
use unicode_width::UnicodeWidthStr;

fn modal_block<'a>(title: impl Into<String>, accent: Color) -> Block<'a> {
    Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(accent))
        .style(Style::default().bg(Theme::MODAL_BG).fg(Theme::TEXT))
        .padding(Padding::horizontal(1))
        .title(Span::styled(
            format!(" ◈ {} ", title.into().trim()),
            Style::default().fg(accent).add_modifier(Modifier::BOLD),
        ))
}

/// 渲染居中可点击按钮行并自动记录每个按钮的精确鼠标热区
fn render_centered_buttons(
    f: &mut Frame,
    area: Rect,
    buttons: &[(ModalAction, &str, Style)],
    hits: &mut UiHits,
) {
    let gap = 2u16;
    let total_w: u16 = buttons
        .iter()
        .map(|(_, label, _)| UnicodeWidthStr::width(*label) as u16)
        .sum::<u16>()
        + gap * (buttons.len().saturating_sub(1) as u16);

    let start_x = area.x + area.width.saturating_sub(total_w) / 2;
    let mut cur_x = start_x;
    let mut spans = Vec::new();
    if start_x > area.x {
        spans.push(Span::raw(" ".repeat((start_x - area.x) as usize)));
    }

    for (idx, (action, label, style)) in buttons.iter().enumerate() {
        let w = UnicodeWidthStr::width(*label) as u16;
        hits.modal_buttons
            .push((*action, Rect::new(cur_x, area.y, w, 1)));
        spans.push(Span::styled(*label, *style));
        cur_x = cur_x.saturating_add(w);
        if idx + 1 < buttons.len() {
            spans.push(Span::raw("  "));
            cur_x = cur_x.saturating_add(gap);
        }
    }

    let sep_line = Line::styled(
        "─".repeat(area.width as usize),
        Style::default().fg(Theme::BORDER),
    );
    f.render_widget(Paragraph::new(vec![Line::from(spans), sep_line]), area);
}

pub fn render_confirm_clean(
    f: &mut Frame,
    area: Rect,
    plan: &CleanPlan,
    devices: &HashMap<PathBuf, u64>,
    volumes: &[DiskUsage],
    hits: &mut UiHits,
) {
    dim_backdrop(f, area);
    let popup = centered_rect(76, 74, area);
    f.render_widget(Clear, popup);

    let mode = plan.mode;
    let backup_deps = plan.backup_deps;
    let title = if volumes.is_empty() {
        tr("清理预览 · 二次确认", "Confirm cleanup").to_owned()
    } else {
        let count = plan
            .items
            .iter()
            .filter_map(|i| devices.get(&i.path))
            .collect::<std::collections::HashSet<_>>()
            .len();
        if is_zh() {
            format!("全部磁盘 · 清理预览 · 涉及 {count} 个卷")
        } else {
            format!("All volumes · Confirm cleanup · {count} affected")
        }
    };
    let block = modal_block(title, Theme::AMBER);
    let inner = block.inner(popup);
    f.render_widget(block, popup);

    let sections = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(2),
            Constraint::Length(5),
            Constraint::Min(2),
        ])
        .split(inner);

    render_centered_buttons(
        f,
        sections[0],
        &[
            (
                ModalAction::Confirm,
                tr(" [y] 确认执行清理 ", " [y] Confirm Clean "),
                Style::default()
                    .fg(Theme::BG_BASE)
                    .bg(Theme::GREEN)
                    .add_modifier(Modifier::BOLD),
            ),
            (
                ModalAction::Cancel,
                tr(" [Esc] 取消返回 ", " [Esc] Cancel "),
                Style::default()
                    .fg(Theme::TEXT)
                    .bg(Theme::CHIP_BG)
                    .add_modifier(Modifier::BOLD),
            ),
            (
                ModalAction::ToggleMode,
                tr(" [m] 切换方式 ", " [m] Mode "),
                Style::default().fg(Theme::ACCENT).bg(Theme::CHIP_BG),
            ),
            (
                ModalAction::ToggleBackup,
                tr(" [b] 切换备份 ", " [b] Backup "),
                Style::default().fg(Theme::BLUE).bg(Theme::CHIP_BG),
            ),
        ],
        hits,
    );

    let backup_needed = plan.items.iter().filter(|i| i.needs_dep_backup).count();
    let mode_color = match mode {
        CleanMode::Quarantine => Theme::ACCENT,
        CleanMode::Trash => Theme::GREEN,
        CleanMode::Permanent => Theme::RED,
    };

    let summary_lines = vec![
        Line::from(vec![
            Span::styled(tr("待清理项数  ", "Items       "), Style::default().fg(Theme::SUBTEXT)),
            Span::styled(
                if is_zh() {
                    format!("{} 项", plan.items.len())
                } else {
                    format!("{} items", plan.items.len())
                },
                Style::default()
                    .fg(Theme::TEXT)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                if mode == CleanMode::Quarantine {
                    tr("    将隔离  ", "    To quarantine  ")
                } else {
                    tr("    预计释放  ", "    Est. Free  ")
                },
                Style::default().fg(Theme::SUBTEXT),
            ),
            Span::styled(
                format_bytes(plan.total_reclaim_bytes()),
                Style::default()
                    .fg(Theme::GREEN)
                    .add_modifier(Modifier::BOLD),
            ),
        ]),
        Line::from(vec![
            Span::styled(tr("回收方式    ", "Mode        "), Style::default().fg(Theme::SUBTEXT)),
            Span::styled(
                mode.label(),
                Style::default().fg(mode_color).add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                tr("  (点按钮或按 m 切换)", "  (click or press m)"),
                Style::default().fg(Theme::MUTED),
            ),
        ]),
        Line::from(vec![
            Span::styled(tr("依赖备份    ", "Dep Backup  "), Style::default().fg(Theme::SUBTEXT)),
            Span::styled(
                if backup_deps {
                    if is_zh() {
                        format!("开启 (将为 {backup_needed} 个无清单环境导出依赖)")
                    } else {
                        format!("ON (will export {backup_needed} manifest-less env(s))")
                    }
                } else {
                    tr("关闭", "OFF").to_string()
                },
                Style::default().fg(Theme::BLUE),
            ),
        ]),
        Line::from(vec![
            Span::styled(tr("安全保护    ", "Safety      "), Style::default().fg(Theme::SUBTEXT)),
            Span::styled(
                if is_zh() {
                    format!(
                        "已拦截 {} 项保护目标 · 支持鼠标直接点击上方按钮或按 y 执行",
                        plan.skipped.len()
                    )
                } else {
                    format!(
                        "{} protected skipped · click top buttons or press y to execute",
                        plan.skipped.len()
                    )
                },
                Style::default().fg(Theme::SUBTEXT),
            ),
        ]),
    ];
    f.render_widget(
        Paragraph::new(summary_lines).wrap(Wrap { trim: false }),
        sections[1],
    );

    let avail_rows = sections[2].height as usize;
    let max_items = avail_rows.saturating_sub(2).max(1);
    let mut preview_lines = vec![section_divider(
        tr("即将处理的项目预览", "Preview of items to clean"),
        Theme::ACCENT,
    )];

    let show_count = if plan.items.len() > max_items {
        max_items.saturating_sub(1).max(1)
    } else {
        plan.items.len()
    };

    for item in plan.items.iter().take(show_count) {
        let volume = devices
            .get(&item.path)
            .and_then(|id| volumes.iter().find(|d| d.dev_id == *id))
            .map(|d| format!("[{}] ", d.name))
            .unwrap_or_default();
        preview_lines.push(Line::from(vec![
            Span::styled(
                format!("  {:>9}  ", format_bytes(item.size_bytes)),
                Theme::size_style(item.size_bytes),
            ),
            Span::styled(volume, Style::default().fg(Theme::ACCENT)),
            Span::styled(item.name.clone(), Style::default().fg(Theme::TEXT)),
            Span::styled(
                format!("  ({})", item.reason),
                Style::default().fg(Theme::MUTED),
            ),
        ]));
    }
    if plan.items.len() > show_count {
        preview_lines.push(Line::styled(
            if is_zh() {
                format!("  ... 其余 {} 项已折叠", plan.items.len() - show_count)
            } else {
                format!("  ... {} more items collapsed", plan.items.len() - show_count)
            },
            Style::default().fg(Theme::MUTED),
        ));
    }

    f.render_widget(Paragraph::new(preview_lines), sections[2]);
}

pub fn render_confirm_purge_all(
    f: &mut Frame,
    area: Rect,
    item_count: usize,
    total_bytes: u64,
    all: bool,
    expired_only: bool,
    hits: &mut UiHits,
) {
    dim_backdrop(f, area);
    let popup = centered_rect(64, 38, area);
    f.render_widget(Clear, popup);

    let block = modal_block(
        if expired_only {
            tr(
                "全部磁盘 · 永久删除到期项",
                "All volumes · Purge expired items",
            )
        } else if all {
            tr("全部磁盘 · 清空隔离仓", "All volumes · Purge quarantine")
        } else {
            tr("清空本盘隔离仓 · 二次确认", "Purge Quarantine on This Disk")
        },
        Theme::RED,
    );
    let inner = block.inner(popup);
    f.render_widget(block, popup);

    let sections = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(2), Constraint::Min(3)])
        .split(inner);

    render_centered_buttons(
        f,
        sections[0],
        &[
            (
                ModalAction::Confirm,
                tr(" [y] 确认永久删除 ", " [y] Purge Permanently "),
                Style::default()
                    .fg(Theme::BG_BASE)
                    .bg(Theme::RED)
                    .add_modifier(Modifier::BOLD),
            ),
            (
                ModalAction::Cancel,
                tr(" [Esc] 取消返回 ", " [Esc] Cancel "),
                Style::default()
                    .fg(Theme::TEXT)
                    .bg(Theme::CHIP_BG)
                    .add_modifier(Modifier::BOLD),
            ),
        ],
        hits,
    );

    let body = if is_zh() {
        vec![
            Line::raw(""),
            Line::from(vec![
                Span::styled(
                    if expired_only {
                        "即将永久删除已到期的 "
                    } else {
                        "即将永久删除隔离仓中的全部 "
                    },
                    Style::default().fg(Theme::TEXT),
                ),
                Span::styled(
                    format!("{item_count} 项 ({})", format_bytes(total_bytes)),
                    Style::default()
                        .fg(Theme::RED)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(" 并立即释放硬盘空间。", Style::default().fg(Theme::TEXT)),
            ]),
            Line::raw(""),
            Line::styled(
                "永久删除后无法还原。按 Esc 取消。",
                Style::default().fg(Theme::AMBER),
            ),
        ]
    } else {
        vec![
            Line::raw(""),
            Line::from(vec![
                Span::styled(
                    if expired_only {
                        "Permanently purge "
                    } else {
                        "Permanently purge all "
                    },
                    Style::default().fg(Theme::TEXT),
                ),
                Span::styled(
                    if expired_only {
                        format!("{item_count} expired items ({})", format_bytes(total_bytes))
                    } else {
                        format!("{item_count} items ({})", format_bytes(total_bytes))
                    },
                    Style::default().fg(Theme::RED).add_modifier(Modifier::BOLD),
                ),
                Span::styled(" from quarantine.", Style::default().fg(Theme::TEXT)),
            ]),
            Line::raw(""),
            Line::styled(
                "Purged items cannot be restored. Press Esc to cancel.",
                Style::default().fg(Theme::AMBER),
            ),
        ]
    };

    f.render_widget(Paragraph::new(body).wrap(Wrap { trim: false }), sections[1]);
}

pub(super) fn render_confirm_stop_port(
    f: &mut Frame,
    area: Rect,
    plan: &crate::scanner::ports::StopPlan,
    hits: &mut UiHits,
) {
    dim_backdrop(f, area);
    let popup = centered_rect(82, 65, area);
    f.render_widget(Clear, popup);
    let block = modal_block(tr("停止项目进程？", "Stop project process?"), Theme::RED);
    let inner = block.inner(popup);
    f.render_widget(block, popup);
    let [content, buttons] = Layout::vertical([Constraint::Min(1), Constraint::Length(1)]).areas(inner);
    let row = &plan.listener;
    let ports = plan.ports().iter().map(|port| format!(":{port}")).collect::<Vec<_>>().join(", ");
    let mut lines = vec![
        Line::styled(
            format!("{}  ·  PID {}  ·  :{}", row.process_label(), row.pid.unwrap_or_default(), row.port),
            Style::default().fg(Theme::ACCENT),
        ),
        Line::raw(row.directory()),
        Line::raw(format!("{}  {ports}", tr("受影响的端口", "Affected ports"))),
        Line::raw(tr("将请求进程退出，正在处理的请求可能中断。", "Shutdown may interrupt active requests.")),
    ];
    if !plan.shared_ports.is_empty() {
        lines.push(Line::styled(
            tr("其他进程共用部分端口，停止后可能仍被占用。", "Shared ports may remain in use by other processes."),
            Style::default().fg(Theme::RED),
        ));
    }
    f.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), content);
    render_centered_buttons(f, buttons, &[
        (ModalAction::Cancel, tr(" [Esc] 取消 ", " [Esc] Cancel "), Style::default().bg(Theme::CHIP_BG)),
        (ModalAction::Confirm, tr(" [y] 确认停止 ", " [y] Confirm stop "), Style::default().fg(Theme::BG_BASE).bg(Theme::RED)),
    ], hits);
}

pub fn render_confirm_purge_one(
    f: &mut Frame,
    area: Rect,
    name: &str,
    original_path: &str,
    size_bytes: u64,
    hits: &mut UiHits,
) {
    dim_backdrop(f, area);
    let popup = centered_rect(66, 40, area);
    f.render_widget(Clear, popup);

    let block = modal_block(
        tr("永久清除单条隔离项 · 二次确认", "Confirm Purge Single Item"),
        Theme::RED,
    );
    let inner = block.inner(popup);
    f.render_widget(block, popup);

    let sections = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(2), Constraint::Min(4)])
        .split(inner);

    render_centered_buttons(
        f,
        sections[0],
        &[
            (
                ModalAction::Confirm,
                tr(" [y] 确认永久清除 ", " [y] Purge Permanently "),
                Style::default()
                    .fg(Theme::BG_BASE)
                    .bg(Theme::RED)
                    .add_modifier(Modifier::BOLD),
            ),
            (
                ModalAction::Cancel,
                tr(" [Esc] 取消返回 ", " [Esc] Cancel "),
                Style::default()
                    .fg(Theme::TEXT)
                    .bg(Theme::CHIP_BG)
                    .add_modifier(Modifier::BOLD),
            ),
        ],
        hits,
    );

    let body = if is_zh() {
        vec![
            Line::raw(""),
            Line::from(vec![
                Span::styled("清除对象  ", Style::default().fg(Theme::SUBTEXT)),
                Span::styled(
                    name.to_string(),
                    Style::default()
                        .fg(Theme::TEXT)
                        .add_modifier(Modifier::BOLD),
                ),
            ]),
            Line::from(vec![
                Span::styled("原始路径  ", Style::default().fg(Theme::SUBTEXT)),
                Span::styled(original_path.to_string(), Style::default().fg(Theme::MUTED)),
            ]),
            Line::from(vec![
                Span::styled("释放空间  ", Style::default().fg(Theme::SUBTEXT)),
                Span::styled(
                    format_bytes(size_bytes),
                    Style::default()
                        .fg(Theme::RED)
                        .add_modifier(Modifier::BOLD),
                ),
            ]),
            Line::raw(""),
            Line::styled(
                "注意：永久清除后无法再通过 u 或 `devreaper restore` 还原（不影响隔离仓内其他项目）。",
                Style::default().fg(Theme::AMBER),
            ),
        ]
    } else {
        vec![
            Line::raw(""),
            Line::from(vec![
                Span::styled("Item      ", Style::default().fg(Theme::SUBTEXT)),
                Span::styled(
                    name.to_string(),
                    Style::default()
                        .fg(Theme::TEXT)
                        .add_modifier(Modifier::BOLD),
                ),
            ]),
            Line::from(vec![
                Span::styled("Original  ", Style::default().fg(Theme::SUBTEXT)),
                Span::styled(original_path.to_string(), Style::default().fg(Theme::MUTED)),
            ]),
            Line::from(vec![
                Span::styled("Will Free ", Style::default().fg(Theme::SUBTEXT)),
                Span::styled(
                    format_bytes(size_bytes),
                    Style::default()
                        .fg(Theme::RED)
                        .add_modifier(Modifier::BOLD),
                ),
            ]),
            Line::raw(""),
            Line::styled(
                "Warning: permanently deleted and cannot be restored (other quarantined items stay intact).",
                Style::default().fg(Theme::AMBER),
            ),
        ]
    };

    f.render_widget(Paragraph::new(body).wrap(Wrap { trim: false }), sections[1]);
}

pub fn render_confirm_restore_all(
    f: &mut Frame,
    area: Rect,
    item_count: usize,
    total_bytes: u64,
    all: bool,
    hits: &mut UiHits,
) {
    dim_backdrop(f, area);
    let popup = centered_rect(64, 38, area);
    f.render_widget(Clear, popup);

    let block = modal_block(
        if all {
            tr("全部磁盘 · 还原隔离仓", "All volumes · Restore quarantine")
        } else {
            tr(
                "还原本盘隔离仓 · 二次确认",
                "Restore Quarantine on This Disk",
            )
        },
        Theme::GREEN,
    );
    let inner = block.inner(popup);
    f.render_widget(block, popup);

    let sections = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(2), Constraint::Min(3)])
        .split(inner);

    render_centered_buttons(
        f,
        sections[0],
        &[
            (
                ModalAction::Confirm,
                tr(" [y] 确认全部还原 ", " [y] Restore All "),
                Style::default()
                    .fg(Theme::BG_BASE)
                    .bg(Theme::GREEN)
                    .add_modifier(Modifier::BOLD),
            ),
            (
                ModalAction::Cancel,
                tr(" [Esc] 取消返回 ", " [Esc] Cancel "),
                Style::default()
                    .fg(Theme::TEXT)
                    .bg(Theme::CHIP_BG)
                    .add_modifier(Modifier::BOLD),
            ),
        ],
        hits,
    );

    let body = if is_zh() {
        vec![
            Line::raw(""),
            Line::from(vec![
                Span::styled("即将把隔离仓中的全部 ", Style::default().fg(Theme::TEXT)),
                Span::styled(
                    format!("{item_count} 项 ({})", format_bytes(total_bytes)),
                    Style::default()
                        .fg(Theme::GREEN)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(" 一次性原路还原。", Style::default().fg(Theme::TEXT)),
            ]),
            Line::raw(""),
            Line::styled(
                "安全保护：若某条的原路径已经新建了同名文件/目录，将自动跳过绝不覆盖，其余项目照常还原。",
                Style::default().fg(Theme::SUBTEXT),
            ),
        ]
    } else {
        vec![
            Line::raw(""),
            Line::from(vec![
                Span::styled("Restore all ", Style::default().fg(Theme::TEXT)),
                Span::styled(
                    format!("{item_count} items ({})", format_bytes(total_bytes)),
                    Style::default()
                        .fg(Theme::GREEN)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    " to their original paths.",
                    Style::default().fg(Theme::TEXT),
                ),
            ]),
            Line::raw(""),
            Line::styled(
                "Safety: if an original path already exists, that item is safely skipped without overwriting.",
                Style::default().fg(Theme::SUBTEXT),
            ),
        ]
    };

    f.render_widget(Paragraph::new(body).wrap(Wrap { trim: false }), sections[1]);
}

pub fn render_cache_clean(
    f: &mut Frame,
    area: Rect,
    caches: &[CacheEntry],
    cursor: usize,
    hits: &mut UiHits,
) {
    dim_backdrop(f, area);
    let popup = centered_rect(72, 60, area);
    f.render_widget(Clear, popup);

    let block = modal_block(
        tr("开发包缓存一键安全清理", "Developer Package Cache Cleanup"),
        Theme::PURPLE,
    );
    let inner = block.inner(popup);
    f.render_widget(block, popup);

    let sections = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(2), Constraint::Length(2), Constraint::Min(3)])
        .split(inner);

    render_centered_buttons(
        f,
        sections[0],
        &[
            (
                ModalAction::Confirm,
                tr(" [y / Enter] 执行选中项官方清理 ", " [y / Enter] Run Selected Cleanup "),
                Style::default()
                    .fg(Theme::BG_BASE)
                    .bg(Theme::GREEN)
                    .add_modifier(Modifier::BOLD),
            ),
            (
                ModalAction::Cancel,
                tr(" [Esc] 关闭 ", " [Esc] Close "),
                Style::default()
                    .fg(Theme::TEXT)
                    .bg(Theme::CHIP_BG)
                    .add_modifier(Modifier::BOLD),
            ),
        ],
        hits,
    );

    f.render_widget(
        Paragraph::new(Line::styled(
            tr(
                "下方显示预计可释放空间，执行后会显示实际变化。",
                "Estimated savings are shown below. Actual changes are measured after cleanup.",
            ),
            Style::default().fg(Theme::SUBTEXT),
        )),
        sections[1],
    );

    hits.modal_list_rect = Some(sections[2]);
    let items: Vec<ListItem> = caches
        .iter()
        .map(|c| {
            ListItem::new(Line::from(vec![
                Span::styled(
                    pad_right(&c.estimate_label(), 15),
                    Theme::size_style(c.disk_bytes()),
                ),
                Span::styled(format!("{:<18} ", c.name), Style::default().fg(Theme::TEXT)),
                Span::styled(format!("$ {}", c.clean_hint), Style::default().fg(Theme::ACCENT)),
            ]))
        })
        .collect();

    let mut list_state = ListState::default();
    if !caches.is_empty() {
        list_state.select(Some(cursor.min(caches.len() - 1)));
    }
    let list = List::new(items)
        .highlight_style(Theme::row_selected())
        .highlight_symbol("▌ ");
    f.render_stateful_widget(list, sections[2], &mut list_state);
}

pub fn render_edit_rules(
    f: &mut Frame,
    area: Rect,
    cursor: usize,
    draft: &Config,
    hits: &mut UiHits,
) {
    dim_backdrop(f, area);
    let popup = centered_rect(72, 62, area);
    f.render_widget(Clear, popup);

    let block = modal_block(
        tr(
            "调整守卫与临时盘规则（保存至 config.toml）",
            "Edit Guard & Temp Policy",
        ),
        Theme::ACCENT,
    );
    let inner = block.inner(popup);
    f.render_widget(block, popup);

    let sections = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(2), Constraint::Length(2), Constraint::Min(6)])
        .split(inner);

    render_centered_buttons(
        f,
        sections[0],
        &[
            (
                ModalAction::SaveRules,
                tr(" [s / Enter] 保存生效 ", " [s / Enter] Save "),
                Style::default()
                    .fg(Theme::BG_BASE)
                    .bg(Theme::GREEN)
                    .add_modifier(Modifier::BOLD),
            ),
            (
                ModalAction::Cancel,
                tr(" [Esc] 取消 ", " [Esc] Cancel "),
                Style::default()
                    .fg(Theme::TEXT)
                    .bg(Theme::CHIP_BG)
                    .add_modifier(Modifier::BOLD),
            ),
        ],
        hits,
    );

    f.render_widget(
        Paragraph::new(Line::styled(
            tr(
                "操作：↑↓ 选择规则项 · ← / → 或 - / + 调节数值 · s 保存到 ~/.config/devreaper/config.toml",
                "Keys: ↑↓ select · ←/→ or -/+ adjust value · s save to ~/.config/devreaper/config.toml",
            ),
            Style::default().fg(Theme::SUBTEXT),
        )),
        sections[1],
    );

    let rows: Vec<(&str, String)> = vec![
        (
            tr("临时盘自动滚删上限 (tmp_max_gb)", "Temp Auto-Reap Cap (GiB)"),
            format!("{:.0} GiB", draft.guard.tmp_max_gb),
        ),
        (
            tr("同前缀保留最新批数 (keep_latest)", "Keep Latest Runs per Group"),
            format!("{}", draft.tmp.keep_latest_per_group),
        ),
        (
            tr("临时目录静默冷却期 (min_idle_minutes)", "Temp Cooldown (minutes)"),
            format!("{} min", draft.tmp.min_idle_minutes),
        ),
        (
            tr("历史临时目录过期时长 (max_keep_age_hours)", "Single-Run Expire Age (hours)"),
            format!("{} h", draft.tmp.max_keep_age_hours),
        ),
        (
            tr("延迟隔离仓保留时长 (retention_hours)", "Quarantine Retention (hours)"),
            format!("{} h", draft.quarantine.retention_hours),
        ),
        (
            tr("低磁盘弹窗预警线 (low_disk_alert_gb)", "Low Disk Alert Threshold (GiB)"),
            format!("{:.0} GiB", draft.guard.low_disk_alert_gb),
        ),
        (
            tr("低盘急救穿透红线 (emergency_free_gb)", "Emergency Purge Line (GiB)"),
            format!("{:.0} GiB", draft.quarantine.emergency_free_gb),
        ),
    ];

    hits.modal_list_rect = Some(sections[2]);
    let items: Vec<ListItem> = rows
        .into_iter()
        .map(|(label, val)| {
            ListItem::new(Line::from(vec![
                Span::styled(format!(" {:<42} ", label), Style::default().fg(Theme::TEXT)),
                Span::styled(" ◀ ", Style::default().fg(Theme::MUTED)),
                Span::styled(
                    format!("{:>8}", val),
                    Style::default()
                        .fg(Theme::AMBER)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(" ▶", Style::default().fg(Theme::MUTED)),
            ]))
        })
        .collect();

    let mut list_state = ListState::default();
    list_state.select(Some(cursor.min(6)));
    let list = List::new(items)
        .highlight_style(Theme::row_selected())
        .highlight_symbol("▌ ");
    f.render_stateful_widget(list, sections[2], &mut list_state);
}

pub fn render_help(f: &mut Frame, area: Rect, hits: &mut UiHits) {
    dim_backdrop(f, area);
    let popup = centered_rect(88, 86, area);
    f.render_widget(Clear, popup);

    let block = modal_block(tr("DevReaper 使用指南", "DevReaper Guide"), Theme::ACCENT);
    let inner = block.inner(popup);
    f.render_widget(block, popup);

    let sections = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(2), Constraint::Min(4)])
        .split(inner);

    render_centered_buttons(
        f,
        sections[0],
        &[(
            ModalAction::Cancel,
            tr(" [Esc / ?] 关闭本窗口 ", " [Esc / ?] Close "),
            Style::default()
                .fg(Theme::TEXT)
                .bg(Theme::CHIP_BG)
                .add_modifier(Modifier::BOLD),
        )],
        hits,
    );

    let workspace = |tab: Tab, hint: &str| {
        Line::raw(format!(
            "  {} {}{hint}",
            tab.key_hint(),
            pad_right(tab.title(), 11)
        ))
    };
    let lines = vec![
        section_divider(
            tr(
                "点击顶栏、按数字键或 Tab 切页",
                "Click a top tab, press its number or use Tab",
            ),
            Theme::ACCENT,
        ),
        workspace(
            Tab::Overview,
            tr(
                "c 预览当前范围可清项，仅有缓存时进入缓存页",
                "c previews cleanup or opens Caches if only caches remain",
            ),
        ),
        workspace(
            Tab::Envs,
            tr(
                "f 切换筛选，a 勾选筛选范围内的可清项",
                "f changes filters, a picks eligible matches",
            ),
        ),
        workspace(
            Tab::Temp,
            tr(
                "Enter 收展分组，a 勾选全部可清临时项",
                "Enter toggles a group, a picks eligible items",
            ),
        ),
        workspace(
            Tab::Caches,
            tr(
                "Enter / c / y 直接清理当前可清缓存",
                "Enter / c / y cleans the current eligible cache now",
            ),
        ),
        workspace(
            Tab::Guard,
            tr(
                "u 还原选中项，U 确认还原当前范围全部隔离项",
                "u restores one, U asks to restore all in scope",
            ),
        ),
        Line::raw(tr(
            "               c / P 确认删除单项 / 全部，p 删除到期项（单卷直接删除）",
            "               c / P confirms one / all, p purges expired (immediate on one volume)",
        )),
        Line::raw(tr(
            "               s 启停守卫，g 试跑，e 编辑规则",
            "               s toggles the guard, g runs a dry run, e edits rules",
        )),
        workspace(
            Tab::Ports,
            tr(
                "/ 搜索端口或进程，r 刷新，s 确认停止项目进程",
                "/ searches listeners, r refreshes, s reviews a process before stopping",
            ),
        ),
        workspace(
            Tab::Worktrees,
            tr(
                "/ 搜索关联工作树，r 重新审计，o 定位目录（回收请用 CLI 或网页控制台）",
                "/ searches linked worktrees, r rescans, o reveals folder (clean via CLI or Web UI)",
            ),
        ),
        workspace(
            Tab::Storage,
            tr(
                "只读透视本地 AI 模型与容器虚拟盘，g 开关 Docker 明细，o 定位目录",
                "Read-only AI models & VM disks, g toggles Docker df probe, o reveals folder",
            ),
        ),
        section_divider(tr("环境和临时目录", "Envs and Temp"), Theme::GREEN),
        Line::raw(tr(
            "  Space 勾选或取消，c 预览勾选项，x 清空勾选",
            "  Space toggles selection, c previews it, x clears it",
        )),
        Line::raw(tr(
            "  / 搜索，v 收展详情，[ ] 滚动详情，i 切换保护",
            "  / searches, v toggles details, [ ] scrolls, i toggles protection",
        )),
        section_divider(tr("常用快捷键", "General"), Theme::GREEN),
        Line::raw(tr(
            "  d 切换单卷 / 全部磁盘，切换时清空勾选，↑↓ 选择，o 定位路径",
            "  d cycles volumes / all and clears picks, ↑↓ selects, o reveals a path",
        )),
        Line::raw(tr(
            "  L 切换语言，r 刷新，t 开关 60 秒自动扫描，q 退出",
            "  L switches language, r rescans, t toggles auto-scan, q quits",
        )),
    ];

    f.render_widget(
        Paragraph::new(lines)
            .alignment(Alignment::Left)
            .wrap(Wrap { trim: false }),
        sections[1],
    );
}

fn centered_rect(percent_x: u16, percent_y: u16, area: Rect) -> Rect {
    let vertical = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Percentage((100 - percent_y) / 2),
            Constraint::Percentage(percent_y),
            Constraint::Percentage((100 - percent_y) / 2),
        ])
        .split(area);
    Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Percentage((100 - percent_x) / 2),
            Constraint::Percentage(percent_x),
            Constraint::Percentage((100 - percent_x) / 2),
        ])
        .split(vertical[1])[1]
}

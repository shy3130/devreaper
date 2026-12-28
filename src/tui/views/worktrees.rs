use crate::domain::format_bytes;
use crate::i18n::{is_zh, pad_right, tr};
use crate::scanner::worktrees::WorktreeStatus;
use crate::tui::state::AppState;
use crate::tui::theme::{Theme, truncate_middle};
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{List, ListItem, ListState, Paragraph};

pub(super) fn render_worktrees(f: &mut Frame, area: Rect, state: &mut AppState) {
    let block = Theme::surface(true);
    let inner = block.inner(area);
    f.render_widget(block, area);
    let [title, header, body, detail] = Layout::vertical([
        Constraint::Length(2),
        Constraint::Length(1),
        Constraint::Min(1),
        Constraint::Length(4),
    ])
    .areas(inner);

    let wt = &state.worktrees;
    let rows: Vec<_> = wt.visible().collect();
    let label = tr("关联 Git Worktree", "Linked Git Worktrees");
    let summary = if let Some(rep) = wt.report() {
        if is_zh() {
            format!(
                "  {} 项（{} 仓库 · 总占 {} · 可回收 {} 项/{}）",
                rows.len(),
                rep.repo_count,
                format_bytes(rep.total_bytes),
                rep.cleanable_count,
                format_bytes(rep.cleanable_bytes),
            )
        } else {
            format!(
                "  {} ({} repos · {} total · {} cleanable / {})",
                rows.len(),
                rep.repo_count,
                format_bytes(rep.total_bytes),
                rep.cleanable_count,
                format_bytes(rep.cleanable_bytes),
            )
        }
    } else {
        String::new()
    };
    let search_hint = if state.search_active || !wt.query.is_empty() {
        format!(
            "  / {}{}",
            wt.query,
            if state.search_active { "▏" } else { "" }
        )
    } else if wt.is_loading() {
        tr("  正在扫描…", "  Scanning…").to_owned()
    } else {
        String::new()
    };

    f.render_widget(
        Paragraph::new(Theme::panel_title(
            format!("{label}{summary}{search_hint}"),
            Theme::ACCENT,
        )),
        title,
    );

    if rows.is_empty() {
        let message = match &wt.data {
            None => tr("正在扫描关联 Git Worktree…", "Auditing linked Git worktrees…"),
            Some(Err(err)) => err,
            Some(Ok(_)) => tr(
                "没有匹配的关联 Git Worktree（按 r 重新扫描）",
                "No matching linked Git worktrees (press r to rescan)",
            ),
        };
        f.render_widget(Paragraph::new(message), body);
        return;
    }

    let width = inner.width as usize;
    let status_w = 16usize;
    let repo_w = if width < 96 { 22 } else { 30 };
    let branch_w = if width < 82 { 0 } else { 20 };
    let path_w = width.saturating_sub(14 + status_w + repo_w + branch_w);

    let columns = format!(
        "  {}{}{}{}{}",
        pad_right(tr("占用", "Size"), 11),
        pad_right(tr("状态", "Status"), status_w),
        pad_right(tr("仓库 / Worktree", "Repo / Worktree"), repo_w),
        if branch_w > 0 {
            pad_right(tr("分支", "Branch"), branch_w)
        } else {
            String::new()
        },
        tr("路径", "Path")
    );
    f.render_widget(
        Paragraph::new(columns).style(Style::default().fg(Theme::MUTED).bg(Theme::BG_TABLE_HEAD)),
        header,
    );

    let items = rows.iter().map(|row| {
        let color = match row.status {
            WorktreeStatus::Merged => Theme::GREEN,
            WorktreeStatus::Prunable => Theme::AMBER,
            WorktreeStatus::Protected => Theme::RED,
            WorktreeStatus::StaleUnmerged => Theme::AMBER,
            WorktreeStatus::Active => Theme::SUBTEXT,
        };
        let repo_wt = format!("{}/{}", row.repo_name, row.name);
        let branch = row
            .branch
            .as_deref()
            .or(row.head_sha.as_deref())
            .unwrap_or("detached");
        ListItem::new(Line::from(vec![
            Span::styled(
                format!("{:>10} ", format_bytes(row.total_bytes)),
                Style::default().fg(Theme::TEXT),
            ),
            Span::styled(
                pad_right(row.status.label(), status_w),
                Style::default().fg(color),
            ),
            Span::raw(pad_right(&truncate_middle(&repo_wt, repo_w - 1), repo_w)),
            Span::styled(
                if branch_w > 0 {
                    pad_right(&truncate_middle(branch, branch_w - 1), branch_w)
                } else {
                    String::new()
                },
                Style::default().fg(Theme::ACCENT),
            ),
            Span::styled(
                truncate_middle(&row.short_path, path_w),
                Style::default().fg(Theme::SUBTEXT),
            ),
        ]))
    });

    let list = List::new(items)
        .highlight_style(Theme::row_selected())
        .highlight_symbol("▌ ");
    let mut selected = ListState::default().with_selected(Some(wt.cursor));
    f.render_stateful_widget(list, body, &mut selected);
    state.hits.list_rect = Some(body);
    state.hits.list_offset = selected.offset();

    if let Some(row) = rows.get(wt.cursor) {
        let panel = Theme::surface_accent(Theme::ACCENT);
        let dw = panel.inner(detail).width as usize;
        let lines = vec![
            Line::styled(
                truncate_middle(&row.reason, dw),
                Style::default().fg(Theme::ACCENT),
            ),
            Line::raw(truncate_middle(
                &format!(
                    "{} · {}: {}",
                    row.short_path,
                    tr("内含环境/构建", "Envs/builds"),
                    format_bytes(row.env_bytes)
                ),
                dw,
            )),
        ];
        f.render_widget(Paragraph::new(lines).block(panel), detail);
    }
}

pub(super) fn render_storage(f: &mut Frame, area: Rect, state: &mut AppState) {
    let block = Theme::surface(true);
    let inner = block.inner(area);
    f.render_widget(block, area);
    let [title, header, body, detail] = Layout::vertical([
        Constraint::Length(2),
        Constraint::Length(1),
        Constraint::Min(1),
        Constraint::Length(5),
    ])
    .areas(inner);

    let st = &state.storage;
    let rows: Vec<_> = st.visible().collect();
    let label = tr(
        "重型资产只读透视（按实际分配块计）",
        "Heavy Storage Footprint (read-only, allocated blocks)",
    );
    let summary = if let Some(rep) = st.report() {
        format!(
            "  {} · AI {} · VM/Container {}",
            format_bytes(rep.total_bytes),
            format_bytes(rep.ai_models_bytes),
            format_bytes(rep.containers_bytes),
        )
    } else {
        String::new()
    };
    let search_hint = if state.search_active || !st.query.is_empty() {
        format!(
            "  / {}{}",
            st.query,
            if state.search_active { "▏" } else { "" }
        )
    } else if st.is_loading() {
        tr("  正在扫描…", "  Scanning…").to_owned()
    } else {
        String::new()
    };

    f.render_widget(
        Paragraph::new(Theme::panel_title(
            format!("{label}{summary}{search_hint}"),
            Theme::AMBER,
        )),
        title,
    );

    if rows.is_empty() {
        let message = match &st.data {
            None => tr(
                "正在按实际分配磁盘块扫描本地 AI 模型、浏览器与容器虚拟盘…",
                "Measuring allocated blocks for AI models, browsers and container VMs…",
            ),
            Some(Err(err)) => err,
            Some(Ok(_)) => tr(
                "未发现大于 10 MiB 的本地模型或容器虚拟盘（按 g 可显式探测 Docker 明细）",
                "No AI model stores or container VMs above 10 MiB (press g to query Docker df)",
            ),
        };
        f.render_widget(Paragraph::new(message), body);
        return;
    }

    let width = inner.width as usize;
    let cat_w = 18usize;
    let name_w = if width < 96 { 22 } else { 26 };
    let path_w = width.saturating_sub(14 + cat_w + name_w);
    let columns = format!(
        "  {}{}{}{}",
        pad_right(tr("实际占用", "Allocated"), 11),
        pad_right(tr("分类", "Category"), cat_w),
        pad_right(tr("名称", "Store"), name_w),
        tr("路径", "Path")
    );
    f.render_widget(
        Paragraph::new(columns).style(Style::default().fg(Theme::MUTED).bg(Theme::BG_TABLE_HEAD)),
        header,
    );

    let items = rows.iter().map(|row| {
        ListItem::new(Line::from(vec![
            Span::styled(
                format!("{:>10} ", format_bytes(row.size_bytes)),
                Style::default().fg(Theme::AMBER),
            ),
            Span::styled(
                pad_right(row.category.label(), cat_w),
                Style::default().fg(Theme::ACCENT),
            ),
            Span::raw(pad_right(&truncate_middle(&row.name, name_w - 1), name_w)),
            Span::styled(
                truncate_middle(&row.short_path, path_w),
                Style::default().fg(Theme::SUBTEXT),
            ),
        ]))
    });

    let list = List::new(items)
        .highlight_style(Theme::row_selected())
        .highlight_symbol("▌ ");
    let mut selected = ListState::default().with_selected(Some(st.cursor));
    f.render_stateful_widget(list, body, &mut selected);
    state.hits.list_rect = Some(body);
    state.hits.list_offset = selected.offset();

    let panel = Theme::surface_accent(Theme::AMBER);
    let dw = panel.inner(detail).width as usize;
    let mut lines = Vec::new();
    if let Some(row) = rows.get(st.cursor) {
        lines.push(Line::styled(
            truncate_middle(
                &format!("{}: {}", tr("官方管理命令", "Manage with"), row.manage_hint),
                dw,
            ),
            Style::default().fg(Theme::AMBER),
        ));
        if !row.top_items.is_empty() {
            let top = row
                .top_items
                .iter()
                .take(3)
                .map(|c| format!("{} ({})", c.name, format_bytes(c.size_bytes)))
                .collect::<Vec<_>>()
                .join("  ·  ");
            lines.push(Line::raw(truncate_middle(&top, dw)));
        } else {
            lines.push(Line::raw(truncate_middle(&row.short_path, dw)));
        }
    }
    if let Some(docker) = st.report().and_then(|r| r.docker.as_ref()) {
        let dline = if docker.available {
            format!(
                "Docker df: {} {} · {} {}",
                tr("总占", "total"),
                format_bytes(docker.total_bytes),
                tr("可回收", "reclaimable"),
                format_bytes(docker.reclaimable_bytes)
            )
        } else {
            format!(
                "Docker df: {}",
                docker.error.as_deref().unwrap_or("unavailable")
            )
        };
        lines.push(Line::styled(
            truncate_middle(&dline, dw),
            Style::default().fg(Theme::GREEN),
        ));
    }
    f.render_widget(Paragraph::new(lines).block(panel), detail);
}

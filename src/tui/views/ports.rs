use crate::i18n::{pad_right, tr};
use crate::tui::state::AppState;
use crate::tui::theme::{Theme, truncate_middle};
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{List, ListItem, ListState, Paragraph};

pub(super) fn render(f: &mut Frame, area: Rect, state: &mut AppState) {
    let block = Theme::surface(true);
    let inner = block.inner(area);
    f.render_widget(block, area);
    let [title, header, body, detail] = Layout::vertical([
        Constraint::Length(2),
        Constraint::Length(1),
        Constraint::Min(1),
        Constraint::Length(3),
    ])
    .areas(inner);

    let ports = &state.ports;
    let rows: Vec<_> = ports.visible().collect();
    let label = tr("本机 TCP 监听", "Local TCP listeners");
    let hint = if state.search_active || !ports.query.is_empty() {
        format!(
            "  / {}{}",
            ports.query,
            if state.search_active { "▏" } else { "" }
        )
    } else {
        tr("  每 3 秒刷新", "  Refreshes every 3s").to_owned()
    };
    f.render_widget(
        Paragraph::new(Theme::panel_title(
            format!("{label}  {}{hint}", rows.len()),
            Theme::ACCENT,
        )),
        title,
    );

    if rows.is_empty() {
        let message = match &ports.data {
            None => tr("正在读取监听端口…", "Reading listeners…"),
            Some(Err(err)) => err,
            Some(Ok(_)) => tr("没有匹配的 TCP 监听端口", "No matching TCP listeners"),
        };
        f.render_widget(Paragraph::new(message), body);
        return;
    }
    let width = inner.width as usize;
    let name_width = if width < 90 { 13 } else { 20 };
    let addr_width = if width < 74 { 0 } else { 19 };
    let path_width = width.saturating_sub(19 + name_width + addr_width);
    let columns = format!(
        "  {}{}{}{}{}",
        pad_right(tr("端口", "Port"), 8),
        pad_right("PID", 9),
        pad_right(tr("进程", "Process"), name_width),
        if addr_width > 0 {
            pad_right(tr("监听地址", "Bind address"), addr_width)
        } else {
            String::new()
        },
        tr("工作目录", "Working directory")
    );
    f.render_widget(
        Paragraph::new(columns).style(Style::default().fg(Theme::MUTED).bg(Theme::BG_TABLE_HEAD)),
        header,
    );

    let items = rows.iter().map(|row| {
        let pid = row.pid.map(|v| v.to_string()).unwrap_or_else(|| "—".into());
        let process = row.process_label();
        let address = row
            .addresses
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(", ");
        ListItem::new(Line::from(vec![
            Span::styled(
                format!(":{:<7}", row.port),
                Style::default().fg(Theme::ACCENT),
            ),
            Span::raw(pad_right(&pid, 9)),
            Span::raw(pad_right(
                &truncate_middle(&process, name_width - 1),
                name_width,
            )),
            Span::styled(
                pad_right(
                    &truncate_middle(&address, addr_width.saturating_sub(1)),
                    addr_width,
                ),
                Style::default().fg(Theme::SUBTEXT),
            ),
            Span::raw(truncate_middle(&row.directory(), path_width)),
        ]))
    });
    let list = List::new(items)
        .highlight_style(Theme::row_selected())
        .highlight_symbol("▌ ");
    let mut selected = ListState::default().with_selected(Some(ports.cursor));
    f.render_stateful_widget(list, body, &mut selected);
    state.hits.list_rect = Some(body);
    state.hits.list_offset = selected.offset();
    if let Some(row) = rows.get(ports.cursor) {
        let panel = Theme::surface_accent(Theme::ACCENT);
        let detail_width = panel.inner(detail).width as usize;
        let lines = vec![
            Line::styled(
                truncate_middle(&row.endpoints(), detail_width),
                Style::default().fg(Theme::ACCENT),
            ),
            Line::raw(truncate_middle(
                &row.cwd
                    .as_deref()
                    .unwrap_or("—")
                    .replace(char::is_control, "?"),
                detail_width,
            )),
        ];
        f.render_widget(Paragraph::new(lines).block(panel), detail);
    }
}

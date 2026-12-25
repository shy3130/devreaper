use crate::domain::{EnvStatus, TmpDisposition};
use ratatui::Frame;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Padding};
use std::collections::HashMap;
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

/// 高对比现代深空无框层级配色（专为 Ghostty / iTerm2 / macOS Retina 真彩调校）
/// 画布 -> 侧边栏 -> 卡片 -> 交互高亮之间保持明显 RGB 阶跃，无需满屏细线框即可形成清晰纵深感
pub struct Theme;

impl Theme {
    // 清晰分层的表面亮度梯度（肉眼立即可分辨的浮起层次）
    pub const BG_BASE: Color = Color::Rgb(9, 11, 17); // 深邃黑曜石画布与卡片沟槽
    pub const BG_SIDEBAR: Color = Color::Rgb(15, 19, 31); // 顶部无框导航条底色
    pub const BG_CARD: Color = Color::Rgb(23, 28, 43); // 浮起卡片表面（比画布亮 Δ16）
    pub const BG_CARD_ACTIVE: Color = Color::Rgb(28, 35, 54); // 聚焦卡片表面
    pub const BG_TABLE_HEAD: Color = Color::Rgb(17, 21, 34); // 凹陷表头/详情托盘
    pub const BG_FOOTER: Color = Color::Rgb(14, 18, 29); // 底部精简停靠栏
    pub const ROW_BG: Color = Color::Rgb(42, 55, 88); // 列表选中高亮条
    pub const CHIP_BG: Color = Color::Rgb(35, 44, 68); // 按钮/药丸胶囊底色
    pub const MODAL_BG: Color = Color::Rgb(22, 27, 43); // 浮层弹窗底色

    // 霓虹柔和语义色（高辨识度、低视觉疲劳）
    pub const ACCENT: Color = Color::Rgb(110, 214, 255); // Electric Cyan
    pub const GREEN: Color = Color::Rgb(88, 230, 169); // Emerald Mint
    pub const BLUE: Color = Color::Rgb(126, 168, 255); // Cobalt Sky
    pub const AMBER: Color = Color::Rgb(255, 200, 102); // Warm Gold
    pub const RED: Color = Color::Rgb(255, 114, 144); // Coral Pink
    pub const PURPLE: Color = Color::Rgb(196, 158, 255); // Violet Glow

    // 文本与分割线层级
    pub const TEXT: Color = Color::Rgb(236, 241, 252);
    pub const SUBTEXT: Color = Color::Rgb(154, 169, 200);
    pub const MUTED: Color = Color::Rgb(98, 112, 144);
    pub const BORDER: Color = Color::Rgb(44, 54, 80);
    pub const BORDER_FOCUS: Color = Color::Rgb(110, 214, 255);
    pub const TRACK: Color = Color::Rgb(42, 51, 76);

    /// 无框浮起卡片（紧凑 1 列左右留白、0 冗余上下空行，在 100×28 常规窗口里也能完整呈现全部内容）
    pub fn surface<'a>(focused: bool) -> Block<'a> {
        let bg = if focused {
            Self::BG_CARD_ACTIVE
        } else {
            Self::BG_CARD
        };
        Block::default()
            .style(Style::default().bg(bg).fg(Self::TEXT))
            .padding(Padding::horizontal(1))
    }

    /// 左侧带 1 列色条强调的无框卡片（与 `surface()` 基线严格对齐）
    pub fn surface_accent<'a>(accent: Color) -> Block<'a> {
        Block::default()
            .borders(Borders::LEFT)
            .border_type(BorderType::Thick)
            .border_style(Style::default().fg(accent))
            .style(Style::default().bg(Self::BG_CARD_ACTIVE).fg(Self::TEXT))
            .padding(Padding::horizontal(1))
    }

    /// 卡片内精致标题行（`▍ 标题` + 可选右侧辅助标签）
    pub fn panel_title<'a>(title: impl Into<String>, accent: Color) -> Line<'a> {
        Line::from(vec![
            Span::styled("▍ ", Style::default().fg(accent).add_modifier(Modifier::BOLD)),
            Span::styled(
                title.into(),
                Style::default()
                    .fg(Self::TEXT)
                    .add_modifier(Modifier::BOLD),
            ),
        ])
    }

    pub fn size_style(bytes: u64) -> Style {
        const MIB: u64 = 1024 * 1024;
        const GIB: u64 = 1024 * MIB;
        if bytes >= 5 * GIB {
            Style::default().fg(Self::RED).add_modifier(Modifier::BOLD)
        } else if bytes >= GIB {
            Style::default().fg(Self::AMBER).add_modifier(Modifier::BOLD)
        } else if bytes >= 100 * MIB {
            Style::default().fg(Self::BLUE)
        } else {
            Style::default().fg(Self::SUBTEXT)
        }
    }

    pub fn env_status_style(status: EnvStatus) -> Style {
        match status {
            EnvStatus::Running => Style::default().fg(Self::GREEN).add_modifier(Modifier::BOLD),
            EnvStatus::Active | EnvStatus::ReadOnly => Style::default().fg(Self::BLUE),
            EnvStatus::Stale | EnvStatus::Rebuildable => Style::default().fg(Self::AMBER),
            EnvStatus::OrphanOrBroken => {
                Style::default().fg(Self::RED).add_modifier(Modifier::BOLD)
            }
        }
    }

    pub fn tmp_disp_style(disp: TmpDisposition) -> Style {
        match disp {
            TmpDisposition::ProtectedSystem => Style::default().fg(Self::MUTED),
            TmpDisposition::LockedByProcess => {
                Style::default().fg(Self::GREEN).add_modifier(Modifier::BOLD)
            }
            TmpDisposition::KeepLatest => Style::default().fg(Self::BLUE),
            TmpDisposition::CoolingDown => Style::default().fg(Self::AMBER),
            TmpDisposition::Reclaimable => {
                Style::default().fg(Self::RED).add_modifier(Modifier::BOLD)
            }
        }
    }

    pub fn row_selected() -> Style {
        Style::default()
            .bg(Self::ROW_BG)
            .fg(Self::ACCENT)
            .add_modifier(Modifier::BOLD)
    }
}

/// 渲染 3 行高几何像素大字数字（用于概览页核心磁盘空间与可释放空间大号视觉指标）
pub fn big_number_lines<'a>(num: &str, unit: &str, color: Color) -> [Line<'a>; 3] {
    let mut r0 = String::new();
    let mut r1 = String::new();
    let mut r2 = String::new();

    for (i, ch) in num.chars().enumerate() {
        if i > 0 {
            r0.push(' ');
            r1.push(' ');
            r2.push(' ');
        }
        let (a, b, c) = match ch {
            '0' => ("█▀█", "█ █", "▀▀▀"),
            '1' => ("▄█ ", " █ ", "▀▀▀"),
            '2' => ("▀▀█", "▄▀ ", "▀▀▀"),
            '3' => ("▀▀█", "▀▀█", "▀▀▀"),
            '4' => ("█ █", "▀▀█", "  ▀"),
            '5' => ("█▀▀", "▀▀█", "▀▀▀"),
            '6' => ("█▀▀", "█▀█", "▀▀▀"),
            '7' => ("▀▀█", "  █", "  ▀"),
            '8' => ("█▀█", "█▀█", "▀▀▀"),
            '9' => ("█▀█", "▀▀█", "▀▀▀"),
            '.' => (" ", " ", "▄"),
            '-' => ("   ", "▀▀▀", "   "),
            _ => ("  ", "  ", "  "),
        };
        r0.push_str(a);
        r1.push_str(b);
        r2.push_str(c);
    }

    let num_style = Style::default().fg(color).add_modifier(Modifier::BOLD);
    let unit_style = Style::default()
        .fg(Theme::SUBTEXT)
        .add_modifier(Modifier::BOLD);

    [
        Line::from(vec![Span::styled(r0, num_style)]),
        Line::from(vec![Span::styled(r1, num_style)]),
        Line::from(vec![
            Span::styled(r2, num_style),
            Span::styled(format!(" {unit} "), unit_style),
        ]),
    ]
}

/// 把字节数拆成大字数值 + 单位（如 `(138.5, "GiB")`）
pub fn split_bytes_for_hero(bytes: u64) -> (String, &'static str) {
    const KIB: f64 = 1024.0;
    const MIB: f64 = KIB * 1024.0;
    const GIB: f64 = MIB * 1024.0;
    const TIB: f64 = GIB * 1024.0;
    let b = bytes as f64;
    if b >= TIB {
        (format!("{:.2}", b / TIB), "TiB")
    } else if b >= GIB {
        if b / GIB >= 100.0 {
            (format!("{:.1}", b / GIB), "GiB")
        } else {
            (format!("{:.2}", b / GIB), "GiB")
        }
    } else if b >= MIB {
        (format!("{:.1}", b / MIB), "MiB")
    } else if b >= KIB {
        (format!("{:.0}", b / KIB), "KiB")
    } else {
        (format!("{bytes}"), "B")
    }
}

/// 平滑呼吸灯颜色（正弦波亮度呼吸，不闪烁刺眼）
pub fn pulse_rgb(base: (u8, u8, u8), tick: usize) -> Color {
    let phase = (tick as f64 * 0.16).sin();
    let factor = 0.78 + 0.26 * (phase * 0.5 + 0.5);
    let scale = |c: u8| ((c as f64) * factor).clamp(0.0, 255.0) as u8;
    Color::Rgb(scale(base.0), scale(base.1), scale(base.2))
}

/// 呼吸态状态圆点
pub fn pulse_dot(tick: usize) -> &'static str {
    const DOTS: &[&str] = &["●", "●", "◉", "◉", "●", "●", "◎", "●"];
    DOTS[(tick / 3) % DOTS.len()]
}

pub fn pulse_green(tick: usize) -> Color {
    pulse_rgb((88, 230, 169), tick)
}

pub fn pulse_accent(tick: usize) -> Color {
    pulse_rgb((110, 214, 255), tick)
}

/// 生成高精度分数块水平小进度条（使用 1/8 块字符，8 格宽度也有 64 级视觉精度）
pub fn mini_bar<'a>(width: usize, value: u64, max_val: u64, color: Color) -> Vec<Span<'a>> {
    if width == 0 {
        return Vec::new();
    }
    if max_val == 0 || value == 0 {
        return vec![Span::styled(
            "─".repeat(width),
            Style::default().fg(Theme::TRACK),
        )];
    }
    const FRACS: &[&str] = &["", "▏", "▎", "▍", "▌", "▋", "▊", "▉", "█"];
    let ratio = (value as f64 / max_val as f64).clamp(0.0, 1.0);
    let eighths = ((ratio * (width * 8) as f64).round() as usize).max(1);
    let full = (eighths / 8).min(width);
    let rem = if full < width { eighths % 8 } else { 0 };
    let empty = width.saturating_sub(full + usize::from(rem > 0));

    let mut spans = Vec::new();
    if full > 0 {
        spans.push(Span::styled("█".repeat(full), Style::default().fg(color)));
    }
    if rem > 0 {
        spans.push(Span::styled(FRACS[rem], Style::default().fg(color)));
    }
    if empty > 0 {
        spans.push(Span::styled(
            "─".repeat(empty),
            Style::default().fg(Theme::TRACK),
        ));
    }
    spans
}

/// 生成带缓动动画与微流光效果的分段彩色磁盘进度条
pub fn build_animated_segmented_bar<'a>(
    width: usize,
    segments: &[(u64, Color)],
    total: u64,
    ease: f64,
    tick: usize,
) -> Vec<Span<'a>> {
    if width == 0 || total == 0 {
        return vec![Span::styled(
            "━".repeat(width),
            Style::default().fg(Theme::TRACK),
        )];
    }

    let progress = ease.clamp(0.05, 1.0);
    let mut cells: Vec<Color> = Vec::with_capacity(width);
    for (val, color) in segments {
        if *val == 0 || cells.len() >= width {
            continue;
        }
        let ratio = (*val as f64 * progress) / (total as f64);
        let mut count = (ratio * width as f64).round() as usize;
        if count == 0 && ratio > 0.004 {
            count = 1;
        }
        count = count.min(width - cells.len());
        for _ in 0..count {
            cells.push(*color);
        }
    }

    let filled_len = cells.len();
    let shimmer_cycle = width.max(24) + 32;
    let shimmer_pos = tick % shimmer_cycle;

    let mut spans = Vec::with_capacity(width);
    for (i, color) in cells.into_iter().enumerate() {
        let is_shimmer = i == shimmer_pos || i + 1 == shimmer_pos;
        let final_color = if is_shimmer {
            brighten(color, 42)
        } else {
            color
        };
        spans.push(Span::styled("█", Style::default().fg(final_color)));
    }

    if filled_len < width {
        spans.push(Span::styled(
            "━".repeat(width - filled_len),
            Style::default().fg(Theme::TRACK),
        ));
    }

    spans
}

/// 生成扫描/后台清理时的柔和流光波浪条
pub fn animated_wave_bar<'a>(width: usize, tick: usize, color: Color) -> Vec<Span<'a>> {
    if width == 0 {
        return Vec::new();
    }
    let period = (width * 2).max(2);
    let step = tick % period;
    let head = if step < width {
        step
    } else {
        period.saturating_sub(step + 1)
    };
    let tail_color = dim_color(color, 0.45);
    let mut spans = Vec::with_capacity(width);
    for i in 0..width {
        let dist = head.abs_diff(i);
        let (ch, c) = match dist {
            0 => ("━", brighten(color, 45)),
            1 => ("━", color),
            2 => ("─", tail_color),
            _ => ("─", Theme::TRACK),
        };
        spans.push(Span::styled(ch, Style::default().fg(c)));
    }
    spans
}

/// 详情面板精致分组标题
pub fn section_divider<'a>(title: impl Into<String>, color: Color) -> Line<'a> {
    Line::from(vec![
        Span::styled("▍ ", Style::default().fg(color).add_modifier(Modifier::BOLD)),
        Span::styled(
            title.into(),
            Style::default().fg(color).add_modifier(Modifier::BOLD),
        ),
    ])
}

/// 弹窗打开时柔暗整个底层画面，让浮层像原生 Sheet 一样浮起
pub fn dim_backdrop(f: &mut Frame, area: Rect) {
    let buf = f.buffer_mut();
    for y in area.y..area.y.saturating_add(area.height) {
        for x in area.x..area.x.saturating_add(area.width) {
            if let Some(cell) = buf.cell_mut((x, y)) {
                cell.set_fg(dim_color(cell.fg, 0.36));
                cell.set_bg(dim_color(cell.bg, 0.48));
            }
        }
    }
}

pub fn brighten(color: Color, delta: u8) -> Color {
    match color {
        Color::Rgb(r, g, b) => Color::Rgb(
            r.saturating_add(delta),
            g.saturating_add(delta),
            b.saturating_add(delta),
        ),
        other => other,
    }
}

pub fn dim_color(color: Color, factor: f64) -> Color {
    match color {
        Color::Rgb(r, g, b) => Color::Rgb(
            ((r as f64) * factor) as u8,
            ((g as f64) * factor) as u8,
            ((b as f64) * factor) as u8,
        ),
        Color::Reset => Color::Rgb(6, 8, 13),
        other => other,
    }
}

pub fn spinner_frame(tick: usize) -> &'static str {
    const FRAMES: &[&str] = &["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
    FRAMES[tick % FRAMES.len()]
}

/// 按终端显示宽度安全截断文本（兼容中英文混排），超出时末尾补 `…`
pub fn truncate_width(s: &str, max_w: usize) -> String {
    if max_w == 0 {
        return String::new();
    }
    if UnicodeWidthStr::width(s) <= max_w {
        return s.to_string();
    }
    if max_w == 1 {
        return "…".to_string();
    }
    let mut out = String::new();
    let mut w = 0usize;
    let limit = max_w - 1;
    for ch in s.chars() {
        let cw = ch.width().unwrap_or(0);
        if w + cw > limit {
            break;
        }
        out.push(ch);
        w += cw;
    }
    out.push('…');
    out
}

/// 路径智能中段省略：优先保留开头项目名与结尾关键目录名（如 `Unis/…/frontend/.venv`）
pub fn truncate_middle(s: &str, max_w: usize) -> String {
    if max_w == 0 {
        return String::new();
    }
    if UnicodeWidthStr::width(s) <= max_w {
        return s.to_string();
    }
    if max_w <= 6 {
        return truncate_width(s, max_w);
    }
    let tail_budget = (max_w - 1) * 3 / 5;
    let head_budget = (max_w - 1).saturating_sub(tail_budget);

    let mut head = String::new();
    let mut hw = 0usize;
    for ch in s.chars() {
        let cw = ch.width().unwrap_or(0);
        if hw + cw > head_budget {
            break;
        }
        head.push(ch);
        hw += cw;
    }

    let mut tail_chars: Vec<char> = Vec::new();
    let mut tw = 0usize;
    for ch in s.chars().rev() {
        let cw = ch.width().unwrap_or(0);
        if tw + cw > tail_budget {
            break;
        }
        tail_chars.push(ch);
        tw += cw;
    }
    tail_chars.reverse();
    let tail: String = tail_chars.into_iter().collect();
    format!("{head}…{tail}")
}

// ---------------------------------------------------------------------------
// 终端颜色能力探测与降级
// ---------------------------------------------------------------------------
//
// 全站配色（`Theme::*`）均以 24-bit `Color::Rgb` 定义，在仅支持 256 色或 16 色的
// 终端（如默认 macOS Terminal.app 或 `TERM=xterm`）上会显示错乱、对比度不足。
// 这里在每帧渲染完成后对整块缓冲区做一次「颜色降级」后处理：
//   * TrueColor  -> 原样保留（逐字节一致，无任何视觉变化）
//   * Indexed256 -> 量化到最近的 xterm-256 调色板条目
//   * Ansi16     -> 映射到命名色，保证黑底上的可读性

/// 终端支持的颜色深度。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColorSupport {
    /// 24-bit 真彩（原始 RGB 输出）
    TrueColor,
    /// 256 色（xterm 调色板）
    Indexed256,
    /// 兼容 16 色的 ANSI 命名色
    Ansi16,
}

/// 探测当前终端颜色能力。
///
/// 可通过环境变量 `DEVREAPER_COLOR` 强制指定，取值（不区分大小写）：
/// `truecolor`/`24bit`/`rgb`、`256`/`256color`、`16`/`ansi`/`basic`/`none`，
/// 或 `auto`（等同未设置，走自动探测）。
pub fn detect_color_support() -> ColorSupport {
    detect_from(|key| std::env::var(key).ok())
}

/// 可测试的颜色探测核心：所有环境变量读取都通过 `get_env` 注入。
fn detect_from(get_env: impl Fn(&str) -> Option<String>) -> ColorSupport {
    let env = |key: &str| {
        get_env(key)
            .map(|v| v.trim().to_ascii_lowercase())
            .filter(|v| !v.is_empty())
    };

    // 1) 显式覆盖优先。
    if let Some(forced) = env("DEVREAPER_COLOR") {
        match forced.as_str() {
            "truecolor" | "24bit" | "rgb" => return ColorSupport::TrueColor,
            "256" | "256color" => return ColorSupport::Indexed256,
            "16" | "ansi" | "basic" | "none" => return ColorSupport::Ansi16,
            _ => {} // "auto" 或未知值 -> 继续自动探测
        }
    }

    // 2) 终端复用器 / 受限终端：外层终端的 COLORTERM/TERM_PROGRAM 不可信，按 TERM 判断。
    if let Some(term) = env("TERM") {
        if term.starts_with("screen")
            || term.starts_with("tmux")
            || term == "linux"
            || term == "dumb"
        {
            return if term.contains("256color") {
                ColorSupport::Indexed256
            } else {
                ColorSupport::Ansi16
            };
        }
    }

    // 3) COLORTERM 宣称真彩。
    if let Some(colorterm) = get_env("COLORTERM") {
        let ct = colorterm.to_ascii_lowercase();
        if ct.contains("truecolor") || ct.contains("24bit") {
            return ColorSupport::TrueColor;
        }
    }

    // 4) 已知真彩终端程序。
    if let Some(program) = get_env("TERM_PROGRAM") {
        let p = program.trim().to_ascii_lowercase();
        const TRUECOLOR_TERMS: &[&str] = &[
            "iterm.app",
            "wezterm",
            "vscode",
            "ghostty",
            "hyper",
            "tabby",
            "kitty",
            "warpterminal",
            "alacritty",
        ];
        if TRUECOLOR_TERMS.contains(&p.as_str()) {
            return ColorSupport::TrueColor;
        }
    }

    // 5) TERM 描述。
    if let Some(term) = get_env("TERM") {
        let t = term.to_ascii_lowercase();
        if t.contains("direct") {
            return ColorSupport::TrueColor;
        }
        if t.contains("256color") {
            return ColorSupport::Indexed256;
        }
    }

    // 6) 未知终端：最保守的 16 色。
    ColorSupport::Ansi16
}

/// 对整块渲染缓冲区做颜色降级（真彩模式下为原样直通）。
pub fn apply_color_fallback(buf: &mut Buffer, support: ColorSupport) {
    if support == ColorSupport::TrueColor {
        return;
    }
    // 一帧里不同的 RGB 通常只有几十种；按颜色缓存，避免逐格扫描 256 项调色板。
    let mut cache: HashMap<u32, Color> = HashMap::new();
    for cell in buf.content.iter_mut() {
        cell.fg = map_color_cached(cell.fg, support, &mut cache);
        cell.bg = map_color_cached(cell.bg, support, &mut cache);
        cell.underline_color = map_color_cached(cell.underline_color, support, &mut cache);
    }
}

fn map_color_cached(color: Color, support: ColorSupport, cache: &mut HashMap<u32, Color>) -> Color {
    match color {
        Color::Rgb(r, g, b) => {
            let key = ((r as u32) << 16) | ((g as u32) << 8) | (b as u32);
            if let Some(&mapped) = cache.get(&key) {
                mapped
            } else {
                let mapped = map_color(color, support);
                cache.insert(key, mapped);
                mapped
            }
        }
        other => other,
    }
}

/// 仅重映射 `Color::Rgb`，其余颜色（Reset / Indexed / 命名色）保持不变。
fn map_color(color: Color, support: ColorSupport) -> Color {
    match color {
        Color::Rgb(r, g, b) => match support {
            ColorSupport::TrueColor => color,
            ColorSupport::Indexed256 => Color::Indexed(nearest_xterm256(r, g, b)),
            ColorSupport::Ansi16 => map_ansi16(r, g, b),
        },
        other => other,
    }
}

/// 标准 xterm-256 调色板第 `i` 项的 RGB 值。
fn xterm256_rgb(i: u8) -> (u8, u8, u8) {
    const STANDARD: [(u8, u8, u8); 16] = [
        (0, 0, 0),
        (128, 0, 0),
        (0, 128, 0),
        (128, 128, 0),
        (0, 0, 128),
        (128, 0, 128),
        (0, 128, 128),
        (192, 192, 192),
        (128, 128, 128),
        (255, 0, 0),
        (0, 255, 0),
        (255, 255, 0),
        (0, 0, 255),
        (255, 0, 255),
        (0, 255, 255),
        (255, 255, 255),
    ];
    match i {
        0..=15 => STANDARD[i as usize],
        16..=231 => {
            const LEVELS: [u8; 6] = [0, 95, 135, 175, 215, 255];
            let idx = i - 16;
            let r = LEVELS[(idx / 36) as usize];
            let g = LEVELS[((idx % 36) / 6) as usize];
            let b = LEVELS[(idx % 6) as usize];
            (r, g, b)
        }
        _ => {
            let v = 8u8.saturating_add((i - 232).saturating_mul(10));
            (v, v, v)
        }
    }
}

/// 在 xterm-256 调色板中按平方欧氏距离取最近项。
fn nearest_xterm256(r: u8, g: u8, b: u8) -> u8 {
    let mut best = 0u8;
    let mut best_dist = u32::MAX;
    for i in 0u16..=255 {
        let (pr, pg, pb) = xterm256_rgb(i as u8);
        let d = sq_dist(r, g, b, pr, pg, pb);
        if d < best_dist {
            best_dist = d;
            best = i as u8;
        }
    }
    best
}

fn sq_dist(r1: u8, g1: u8, b1: u8, r2: u8, g2: u8, b2: u8) -> u32 {
    let dr = r1 as i32 - r2 as i32;
    let dg = g1 as i32 - g2 as i32;
    let db = b1 as i32 - b2 as i32;
    (dr * dr + dg * dg + db * db) as u32
}

/// 16 色模式下的 RGB -> 命名色映射。
///
/// 先命中已知 `Theme` 调色板的精选映射（确保深色背景压成 Black、正文保持亮白、
/// 强调色落到 Cyan 等），未命中时再按色相分类回退，保证任意 RGB（如
/// `pulse_rgb` / `dim_color` 的动态输出）都映射到可读的命名色。
///
/// 关键约束：16 色下 DarkGray 实际是中灰，绝不能用作卡片/胶囊底色；所有深色表面
/// 统一压成 Black，亮色文字与语义色才能保持足够对比。
fn map_ansi16(r: u8, g: u8, b: u8) -> Color {
    match (r, g, b) {
        // 所有深色表面（画布 / 导航 / 表头 / 停靠栏 / 弹窗 / 卡片 / 聚焦卡片 / 胶囊）-> 纯黑
        (9, 11, 17) | (15, 19, 31) | (17, 21, 34) | (14, 18, 29) | (22, 27, 43)
        | (23, 28, 43) | (28, 35, 54) | (35, 44, 68) => Color::Black,
        // 列表选中条 -> 深蓝（ANSI 4，与青色强调文字仍有足够对比）
        (42, 55, 88) => Color::Blue,
        // 文本层级
        (236, 241, 252) => Color::White,
        (154, 169, 200) => Color::Gray,
        (98, 112, 144) => Color::Gray,
        // 强调 / 聚焦描边 -> 青
        (110, 214, 255) => Color::Cyan,
        // 语义色（亮蓝在 16 色下偏暗，统一落到 Cyan 保证黑底可读）
        (88, 230, 169) => Color::LightGreen,
        (126, 168, 255) => Color::Cyan,
        (255, 200, 102) => Color::Yellow,
        (255, 114, 144) => Color::LightRed,
        (196, 158, 255) => Color::LightMagenta,
        // 描边 / 轨道（黑底上可见，且不与背景同色）
        (44, 54, 80) | (42, 51, 76) => Color::DarkGray,
        // 任意其他 RGB：按色相/亮度分类回退
        _ => nearest_ansi16(r, g, b),
    }
}

/// 色相感知的 16 色回退。避免把薄荷绿/青色脉冲等饱和色误判成灰色。
fn nearest_ansi16(r: u8, g: u8, b: u8) -> Color {
    let mx = r.max(g).max(b);
    let mn = r.min(g).min(b);
    let sat = mx - mn;

    // 接近消色：按亮度落在黑/灰/白。
    if sat < 28 {
        return if mx < 48 {
            Color::Black
        } else if mx < 150 {
            Color::DarkGray
        } else if mx < 224 {
            Color::Gray
        } else {
            Color::White
        };
    }

    // 饱和色：按 HSV 色相归类，保证绿色/青色动画色不会掉进灰色。
    let rf = r as f32;
    let gf = g as f32;
    let bf = b as f32;
    let d = sat as f32;
    let hue = if mx == r {
        60.0 * ((gf - bf) / d).rem_euclid(6.0)
    } else if mx == g {
        60.0 * ((bf - rf) / d + 2.0)
    } else {
        60.0 * ((rf - gf) / d + 4.0)
    }
    .rem_euclid(360.0);
    let bright = mx >= 150;

    match hue as u32 {
        0..=45 | 340..=360 => Color::LightRed,
        46..=90 => Color::Yellow,
        91..=165 => {
            if bright {
                Color::LightGreen
            } else {
                Color::Green
            }
        }
        166..=200 => Color::Cyan,
        // 201..=255 蓝色：亮蓝在 16 色下太暗，用 Cyan 保证黑底可读
        201..=255 => Color::Cyan,
        _ => {
            if bright {
                Color::LightMagenta
            } else {
                Color::Magenta
            }
        }
    }
}

#[cfg(test)]
mod color_tests {
    use super::*;
    use ratatui::layout::Rect;

    fn fake_env(vars: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let owned: Vec<(String, String)> = vars
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        move |key: &str| {
            owned
                .iter()
                .find(|(k, _)| k == key)
                .map(|(_, v)| v.clone())
        }
    }

    #[test]
    fn detect_from_rules() {
        // COLORTERM 真彩
        assert_eq!(
            detect_from(fake_env(&[("COLORTERM", "truecolor")])),
            ColorSupport::TrueColor
        );
        // TERM xterm-256color
        assert_eq!(
            detect_from(fake_env(&[("TERM", "xterm-256color")])),
            ColorSupport::Indexed256
        );
        // TERM xterm -> 保守 16 色
        assert_eq!(
            detect_from(fake_env(&[("TERM", "xterm")])),
            ColorSupport::Ansi16
        );
        // DEVREAPER_COLOR 覆盖优先于其他探测
        assert_eq!(
            detect_from(fake_env(&[
                ("DEVREAPER_COLOR", "16"),
                ("TERM", "xterm-256color"),
                ("COLORTERM", "truecolor"),
            ])),
            ColorSupport::Ansi16
        );
        assert_eq!(
            detect_from(fake_env(&[
                ("DEVREAPER_COLOR", "256"),
                ("COLORTERM", "truecolor"),
            ])),
            ColorSupport::Indexed256
        );
        // TERM_PROGRAM iTerm.app -> 真彩
        assert_eq!(
            detect_from(fake_env(&[("TERM_PROGRAM", "iTerm.app")])),
            ColorSupport::TrueColor
        );
        // 空环境 -> 16 色
        assert_eq!(detect_from(fake_env(&[])), ColorSupport::Ansi16);
        // 多路复用器继承外层真彩标志时不得误判为真彩
        assert_eq!(
            detect_from(fake_env(&[
                ("TERM", "screen"),
                ("COLORTERM", "truecolor"),
                ("TERM_PROGRAM", "iTerm.app"),
            ])),
            ColorSupport::Ansi16
        );
        assert_eq!(
            detect_from(fake_env(&[("TERM", "tmux-256color"), ("COLORTERM", "truecolor")])),
            ColorSupport::Indexed256
        );
        // 显式覆盖仍可强制真彩
        assert_eq!(
            detect_from(fake_env(&[("DEVREAPER_COLOR", "truecolor"), ("TERM", "screen")])),
            ColorSupport::TrueColor
        );
    }

    fn sample_buffer() -> Buffer {
        let mut buf = Buffer::empty(Rect::new(0, 0, 2, 1));
        buf.content[0].fg = Theme::TEXT;
        buf.content[0].bg = Theme::BG_BASE;
        buf.content[1].fg = Theme::ACCENT;
        buf.content[1].bg = Theme::BG_CARD;
        buf.content[1].underline_color = Theme::RED;
        buf
    }

    fn has_rgb(buf: &Buffer) -> bool {
        buf.content.iter().any(|c| {
            matches!(c.fg, Color::Rgb(..))
                || matches!(c.bg, Color::Rgb(..))
                || matches!(c.underline_color, Color::Rgb(..))
        })
    }

    #[test]
    fn truecolor_leaves_rgb_untouched() {
        let mut buf = sample_buffer();
        apply_color_fallback(&mut buf, ColorSupport::TrueColor);
        assert_eq!(buf.content[0].fg, Theme::TEXT);
        assert_eq!(buf.content[0].bg, Theme::BG_BASE);
        assert_eq!(buf.content[1].fg, Theme::ACCENT);
        assert!(has_rgb(&buf));
    }

    #[test]
    fn indexed256_removes_rgb_and_keeps_text_bright() {
        let mut buf = sample_buffer();
        apply_color_fallback(&mut buf, ColorSupport::Indexed256);
        assert!(!has_rgb(&buf));
        // 文本色应量化为高亮度调色板项
        let Color::Indexed(idx) = buf.content[0].fg else {
            panic!("期望 Indexed 颜色，实际 {:?}", buf.content[0].fg);
        };
        let (r, g, b) = xterm256_rgb(idx);
        let luminance = 299 * r as u32 + 587 * g as u32 + 114 * b as u32;
        assert!(luminance > 200 * 1000, "亮度不足: {luminance}");
    }

    #[test]
    fn ansi16_maps_backgrounds_text_and_accent() {
        let mut buf = sample_buffer();
        apply_color_fallback(&mut buf, ColorSupport::Ansi16);
        assert!(!has_rgb(&buf));
        assert_eq!(buf.content[0].bg, Color::Black); // BG_BASE
        assert_eq!(buf.content[0].fg, Color::White); // TEXT
        assert_eq!(buf.content[1].fg, Color::Cyan); // ACCENT
        assert_eq!(buf.content[1].bg, Color::Black); // BG_CARD -> 纯黑保证对比
        assert_eq!(buf.content[1].underline_color, Color::LightRed); // RED
    }

    #[test]
    fn ansi16_foregrounds_stay_readable_on_card_surface() {
        let card_bg = map_ansi16(23, 28, 43); // BG_CARD
        assert_eq!(card_bg, Color::Black);
        let fg_colors = [
            ("TEXT", Theme::TEXT),
            ("SUBTEXT", Theme::SUBTEXT),
            ("MUTED", Theme::MUTED),
            ("ACCENT", Theme::ACCENT),
            ("GREEN", Theme::GREEN),
            ("BLUE", Theme::BLUE),
            ("AMBER", Theme::AMBER),
            ("RED", Theme::RED),
            ("PURPLE", Theme::PURPLE),
            ("BORDER", Theme::BORDER),
            ("TRACK", Theme::TRACK),
        ];
        for (name, color) in fg_colors {
            let Color::Rgb(r, g, b) = color else { panic!() };
            let mapped = map_ansi16(r, g, b);
            assert_ne!(mapped, card_bg, "{name} 与卡片底色撞色");
            assert_ne!(mapped, Color::Black, "{name} 在黑底上不可见");
        }
    }

    #[test]
    fn ansi16_pulse_colors_keep_their_hue() {
        let green = |tick| pulse_rgb((88, 230, 169), tick);
        let accent = |tick| pulse_rgb((110, 214, 255), tick);
        for tick in 0..80 {
            let Color::Rgb(r, g, b) = green(tick) else { panic!() };
            let mapped = map_ansi16(r, g, b);
            assert!(
                matches!(mapped, Color::LightGreen | Color::Green),
                "pulse_green tick {tick} ({r},{g},{b}) 变成 {mapped:?}"
            );
            let Color::Rgb(r, g, b) = accent(tick) else { panic!() };
            let mapped = map_ansi16(r, g, b);
            assert!(
                matches!(mapped, Color::Cyan | Color::LightCyan),
                "pulse_accent tick {tick} ({r},{g},{b}) 变成 {mapped:?}"
            );
        }
    }

    #[test]
    fn ansi16_dimmed_text_stays_visible_on_dimmed_backdrop() {
        // dim_backdrop 会把 fg 乘 0.36、bg 乘 0.48
        let Color::Rgb(r, g, b) = dim_color(Theme::MUTED, 0.36) else { panic!() };
        let fg = map_ansi16(r, g, b);
        let Color::Rgb(r, g, b) = dim_color(Theme::BG_CARD, 0.48) else { panic!() };
        let bg = map_ansi16(r, g, b);
        assert_ne!(fg, bg, "弹窗遮罩下文字与底色撞色");
        assert_ne!(fg, Color::Black, "弹窗遮罩下文字不可见");
    }

    #[test]
    fn ansi16_nearest_fallback_is_deterministic() {
        // 任意非精选 RGB 也应确定性映射到某个命名色，且不再残留 RGB
        let pulse = pulse_rgb((88, 230, 169), 3);
        let Color::Rgb(r, g, b) = pulse else {
            panic!("pulse_rgb 应返回 RGB");
        };
        let mut buf = Buffer::empty(Rect::new(0, 0, 1, 1));
        buf.content[0].fg = pulse;
        apply_color_fallback(&mut buf, ColorSupport::Ansi16);
        assert!(!matches!(buf.content[0].fg, Color::Rgb(..)));
        assert_eq!(buf.content[0].fg, map_ansi16(r, g, b));
        // 相同输入两次映射结果一致
        assert_eq!(map_ansi16(r, g, b), map_ansi16(r, g, b));
    }
}

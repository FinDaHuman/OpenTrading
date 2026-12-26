//! What the next request carries, in the order it goes out: the window, each block, and the history.

use super::{Flow, Pane, Panel, Scroll};
use crate::app::App;
use crate::ui::bar::{Gauge, gauge, mini, percent, stacked};
use crate::ui::key::Key;
use crate::ui::picker::picked;
use crate::ui::text::{cut_lines, pad, pad_left, truncate, width};
use crate::ui::theme::{self, bold, fg};
use ot_core::agent::{Preview, preview};
use ot_core::compact::clamp_percent;
use ot_core::context_report::{Row, Section, SectionKind};
use ot_core::prompt::assemble::Channel;
use ot_llm::retry::group_digits;
use ratatui::style::Color;
use ratatui::text::{Line, Span};

const NAMES: [(&str, &str); 25] = [
    ("identity", "Danh tính & bất biến"),
    ("subagent", "Danh tính subagent"),
    ("chi_dan_agent", "Chỉ dẫn của agent"),
    ("tools", "Cách dùng tool"),
    ("tool_hoan", "Danh sách tool hoãn"),
    ("huong_dan_mcp", "Hướng dẫn từ MCP server"),
    ("citations", "Trình bày số liệu"),
    ("style", "Văn phong"),
    ("skills_always", "Skill luôn bật"),
    ("skill_catalog", "Danh sách skill"),
    ("ho_so_nha_dau_tu", "Hồ sơ nhà đầu tư"),
    ("rang_buoc", "Ràng buộc"),
    ("nguon_chua_nap", "Nguồn chưa nạp"),
    ("memory", "Memory (chỉ mục)"),
    ("skill_dang_bat", "Skill bật tay"),
    ("phien_giao_dich", "Đồng hồ phiên"),
    ("quyen_tep", "Quyền tệp"),
    ("goi_y_skill", "Gợi ý skill"),
    ("memory_policy", "Cách dùng memory"),
    ("memory_cards", "Thẻ gợi ý lưu memory"),
    ("memory_lien_quan", "Memory liên quan"),
    ("viec_can_lam", "Việc cần làm"),
    ("ultradesk", "Ultradesk"),
    ("history", "Lịch sử hội thoại"),
    ("input", "Tin nhắn bạn gõ"),
];

fn name(id: &str) -> String {
    match id {
        "tools:builtin" => "Tool có sẵn".into(),
        "tools:memory" => "Tool memory".into(),
        "tools:mcp:resources" => "MCP · tài nguyên".into(),
        _ => match id.strip_prefix("tools:mcp:") {
            Some(server) => format!("MCP · {server}"),
            None => NAMES.iter().find(|n| n.0 == id).map_or(id, |n| n.1).into(),
        },
    }
}

fn digits(n: u64) -> String {
    group_digits(n as f64)
}

enum Loaded {
    Waiting,
    Failed(String),
    Ready(Box<Preview>),
}

pub struct ContextPane {
    preview: Loaded,
    tab: usize,
    /// The block under the cursor.
    at: usize,
    scroll: Scroll,
    /// A block read in full.
    open: Option<(usize, Scroll)>,
}

const PARTS: [Color; 5] = [theme::TANG, theme::SAN, theme::TRAN, theme::THAM, theme::TX2];

impl ContextPane {
    pub fn open(app: &mut App) {
        app.open(Self {
            preview: Loaded::Waiting,
            tab: 0,
            at: 0,
            scroll: Scroll::default(),
            open: None,
        });
        let (turn, ui) = (app.turn(String::new()), app.ui.clone());
        tokio::spawn(async move {
            let found = preview(&turn).await;
            ui.tell(move |app| {
                if let Some(pane) = app.pane_as::<Self>() {
                    pane.preview =
                        found.map_or_else(|e| Loaded::Failed(e.to_string()), |p| Loaded::Ready(Box::new(p)));
                }
            });
        });
    }
}

fn blocks(preview: &Preview) -> Vec<&Row> {
    preview.sections.iter().flat_map(|s| &s.rows).collect()
}

fn color_of(section: &Section, row: &Row) -> Color {
    match section.kind {
        SectionKind::System => PARTS[0],
        SectionKind::Tools => PARTS[1],
        SectionKind::Messages if row.channel == Some(Channel::Context) => PARTS[2],
        SectionKind::Messages if row.id == "history" => PARTS[3],
        SectionKind::Messages => PARTS[4],
    }
}

/// Tokens of each part: system, tools, context, history, what the new turn adds.
fn parts(preview: &Preview) -> [u64; 5] {
    let mut out = [0; 5];
    for section in &preview.sections {
        for row in section.rows.iter().filter(|r| r.dropped != Some(true)) {
            let color = color_of(section, row);
            if let Some(i) = PARTS.iter().position(|c| *c == color) {
                out[i] += row.tokens.unwrap_or(0);
            }
        }
    }
    out
}

/// "■ Tool 12.345 · 8%", as many to a row as fit.
fn legend(panel: &mut Panel, items: &[(String, f64, Color)], total: f64, cells: usize) {
    let (mut row, mut used): (Vec<Span<'static>>, usize) = Default::default();
    for (label, value, color) in items {
        let share = if *value > 0.0 {
            format!(" · {}", percent(*value, total))
        } else {
            String::new()
        };
        let spans = [
            Span::styled("■ ", fg(*color)),
            Span::styled(label.clone(), fg(theme::TX)),
            Span::styled(format!(" {}", group_digits(*value)), fg(theme::TX2)),
            Span::styled(share, fg(theme::TX3)),
        ];
        let size: usize = spans.iter().map(Span::width).sum::<usize>() + 3;
        if used + size > cells + 3 && used > 0 {
            panel.line(std::mem::take(&mut row));
            used = 0;
        }
        used += size;
        row.extend(spans);
        row.push(Span::raw("   "));
    }
    panel.line(row);
}

fn title(panel: &mut Panel, text: &str, more: String) {
    panel.line(vec![
        Span::styled(text.to_owned(), bold(theme::TX)),
        Span::styled(format!("  {more}"), fg(theme::TX3)),
    ]);
}

fn overview(panel: &mut Panel, app: &App, p: &Preview, cells: usize) {
    let bar = cells.min(120);
    let small = fg(theme::TX3);
    let of = parts(p);
    let estimate = of.iter().sum::<u64>() as f64;
    panel.line(Line::styled(
        truncate(&format!("{} · hạng {}", p.model, p.tier.as_str()), cells),
        fg(theme::TX2),
    ));
    panel.blank();
    match app.limits() {
        None => panel.text(
            "Chưa biết cửa sổ context của model này (catalog không ghi), nên không vẽ thanh cửa sổ.",
            cells,
            small,
        ),
        Some(l) => {
            let cap = if l.capped { " (trần compactWindow)" } else { "" };
            title(panel, "Cửa sổ", format!("{} token{cap}", group_digits(l.window)));
            let used = app.context.tokens;
            let compacts = app.compacts_itself();
            panel.line(gauge(
                &Gauge {
                    total: l.window,
                    used: used.unwrap_or(estimate),
                    marker: compacts.then_some(l.threshold),
                    reserve: l.reserve,
                    sure: used.is_some(),
                },
                bar,
            ));
            let text = match used {
                Some(used) => format!(
                    "đang dùng {} ({}) · {}",
                    group_digits(used),
                    percent(used, l.window),
                    if app.context.estimated {
                        "ước lượng"
                    } else {
                        "provider đếm"
                    }
                ),
                None => format!(
                    "chưa có request · ước lượng ~{} ({})",
                    group_digits(estimate),
                    percent(estimate, l.window)
                ),
            };
            let marker = if compacts {
                format!(
                    "│ tự nén ở {} ({}%)",
                    group_digits(l.threshold),
                    clamp_percent(app.config.number("autoCompactPercent"))
                )
            } else {
                "tự nén tắt".into()
            };
            panel.text(
                &format!(
                    "{text}   {marker}   ▒ chừa {} cho trả lời",
                    group_digits(l.reserve)
                ),
                cells,
                fg(theme::TX2),
            );
        }
    }
    panel.blank();
    title(
        panel,
        "Lượt tới gồm",
        format!(
            "~{} token · ước lượng chars/4, chưa gồm tin bạn sắp gõ",
            group_digits(estimate)
        ),
    );
    let names = [
        "System prompt",
        "Tool",
        "Ngữ cảnh",
        "Lịch sử",
        "Nhắc nhở lượt mới",
    ];
    let items: Vec<(String, f64, Color)> = names
        .iter()
        .zip(of)
        .zip(PARTS)
        .map(|((n, v), c)| ((*n).to_owned(), v as f64, c))
        .collect();
    panel.line(stacked(
        &items.iter().map(|i| (i.1, i.2)).collect::<Vec<_>>(),
        bar,
    ));
    legend(
        panel,
        &items.iter().filter(|i| i.1 > 0.0).cloned().collect::<Vec<_>>(),
        estimate,
        cells,
    );
    panel.blank();
    title(panel, "Cache request trước", "provider đếm".into());
    match &app.context.last {
        None => panel.text(
            "Chưa có request nào trong phiên (hoặc vừa nén / đổi model).",
            cells,
            small,
        ),
        Some(r) if r.read.is_none() && r.uncached.is_none() => panel.text(
            "Provider không báo số token cache cho request trước.",
            cells,
            small,
        ),
        Some(r) => {
            let (read, written) = (r.read.unwrap_or(0) as f64, r.written.unwrap_or(0) as f64);
            let input = r.input as f64;
            let uncached = r
                .uncached
                .map_or_else(|| (input - read - written).max(0.0), |u| u as f64);
            let mut items = vec![
                ("đọc từ cache".to_owned(), read, theme::TANG),
                ("ghi vào cache".into(), written, theme::SAN),
                ("uncached".into(), uncached, theme::THAM),
            ];
            items.retain(|i| i.1 > 0.0 || i.0 != "ghi vào cache");
            panel.line(stacked(
                &items.iter().map(|i| (i.1, i.2)).collect::<Vec<_>>(),
                bar,
            ));
            legend(panel, &items, input, cells);
            if let Some(turn) = app.context.turn {
                let rest = turn.uncached.map_or_else(
                    || "có request không báo phần uncached".into(),
                    |u| {
                        format!(
                            "uncached {} ({})",
                            digits(u),
                            percent(u as f64, turn.input as f64)
                        )
                    },
                );
                panel.text(
                    &format!(
                        "Cả lượt trước: {} request · {} token vào · {rest}",
                        turn.requests,
                        digits(turn.input)
                    ),
                    cells,
                    fg(theme::TX2),
                );
            }
            if let Some(change) = &r.change {
                panel.text(&change.text(), cells, fg(theme::THAM));
            }
        }
    }
    if !app.agents.is_empty() {
        let tokens: u64 = app.agents.values().map(|a| a.tokens.total()).sum();
        panel.blank();
        panel.text(
            &format!(
                "Subagent: {} lần · {} token tính phí (cộng mọi request của subagent, không tính vào ctx)",
                app.agents.len(),
                digits(tokens)
            ),
            cells,
            fg(theme::TX2),
        );
    }
    for line in &p.unreadable {
        panel.blank();
        panel.text(line, cells, fg(theme::THAM));
    }
}

fn note(row: &Row) -> (String, Color) {
    let small = theme::TX3;
    if row.dropped == Some(true) {
        return ("bỏ (hết ngân sách)".into(), small);
    }
    if row.pending {
        return (
            if row.id == "input" {
                "nội dung, @file, ảnh"
            } else {
                "tính lúc gửi"
            }
            .into(),
            small,
        );
    }
    if row.truncated == Some(true) {
        return (
            format!(
                "đã cắt bớt{}",
                row.note.as_ref().map(|n| format!(" · {n}")).unwrap_or_default()
            ),
            theme::THAM,
        );
    }
    (
        row.count
            .map_or_else(|| row.note.clone().unwrap_or_default(), |n| format!("{n} tool")),
        small,
    )
}

fn order(panel: &mut Panel, p: &Preview, at: usize, cells: usize) {
    let all = blocks(p);
    let most = all
        .iter()
        .filter(|r| r.dropped != Some(true))
        .filter_map(|r| r.tokens)
        .max()
        .unwrap_or(1) as f64;
    let names = all
        .iter()
        .map(|r| width(&name(&r.id)))
        .max()
        .unwrap_or(8)
        .min((cells * 2 / 5).max(12));
    let bar = if cells >= 110 {
        20
    } else if cells >= 80 {
        12
    } else {
        6
    };
    let mut n = 0;
    for (i, section) in p.sections.iter().enumerate() {
        let (head, color, about) = match section.kind {
            SectionKind::System => ("SYSTEM PROMPT", PARTS[0], "prefix cố định, provider cache được"),
            SectionKind::Tools if p.tools_first => (
                "ĐỊNH NGHĨA TOOL",
                PARTS[1],
                "Anthropic: đứng trước system trong cache",
            ),
            SectionKind::Tools => ("ĐỊNH NGHĨA TOOL", PARTS[1], "trường tools riêng của request"),
            SectionKind::Messages => ("TIN NHẮN", PARTS[3], "ngữ cảnh → lịch sử → lượt mới"),
        };
        if i > 0 {
            panel.blank();
        }
        panel.line(vec![
            Span::styled(format!("{} {head}", ["①", "②", "③", "④"][i.min(3)]), bold(color)),
            Span::styled(format!("  {} token", digits(section.tokens)), fg(theme::TX2)),
            Span::styled(
                truncate(&format!("  · {about}"), cells.saturating_sub(34)),
                fg(theme::TX3),
            ),
        ]);
        for row in &section.rows {
            let on = n == at;
            let dim = row.dropped == Some(true) || row.pending;
            let tokens = row.tokens.map_or_else(
                || "?".into(),
                |t| format!("{}{}", if row.pending { "" } else { "~" }, digits(t)),
            );
            let (text, note_color) = note(row);
            let value = if row.dropped == Some(true) {
                0
            } else {
                row.tokens.unwrap_or(0)
            };
            let line = Line::from(vec![
                Span::styled(if on { "❯ " } else { "  " }, bold(theme::TANG)),
                Span::styled(format!("{:>2} ", n + 1), fg(theme::TX3)),
                Span::styled(
                    pad(&name(&row.id), names),
                    if on {
                        bold(theme::TX)
                    } else {
                        fg(if dim { theme::TX3 } else { theme::TX })
                    },
                ),
                Span::styled(
                    pad_left(&tokens, 10),
                    fg(if dim { theme::TX3 } else { theme::TX2 }),
                ),
                Span::styled(
                    format!("  {}", pad(&mini(value as f64, most, bar), bar)),
                    fg(color_of(section, row)),
                ),
                Span::styled(
                    format!("  {}", truncate(&text, cells.saturating_sub(names + bar + 21))),
                    fg(note_color),
                ),
            ]);
            if on {
                panel.focus = Some(panel.body.len());
            }
            panel.line(if on { picked(line, cells) } else { line });
            let mut under = |text: String, color: Color| {
                panel.line(Line::styled(
                    truncate(&format!("       {text}"), cells),
                    fg(color),
                ))
            };
            if row.id == "huong_dan_mcp" {
                for m in &p.mcp {
                    let cut = if m.cut {
                        " · bị cắt ở 2.048 ký tự lúc kết nối"
                    } else {
                        ""
                    };
                    under(
                        format!("· {}: {} ký tự{cut}", m.server, digits(m.chars as u64)),
                        if m.cut { theme::THAM } else { theme::TX3 },
                    );
                }
            }
            if row.id == "tool_hoan" {
                p.deferred.iter().for_each(|g| {
                    under(
                        format!("· {}: {} tool chỉ gửi tên", g.server, g.tools.len()),
                        theme::TX3,
                    )
                });
                if !p.loaded.is_empty() {
                    under(
                        format!("· đã nạp trong hội thoại: {}", p.loaded.join(", ")),
                        theme::TX3,
                    );
                }
            }
            n += 1;
        }
    }
}

fn history(panel: &mut Panel, app: &App, p: &Preview, cells: usize) {
    let h = &p.history;
    if h.messages == 0 {
        panel.text(
            "Chưa có lịch sử: lượt tới chỉ gồm system prompt, tool và tin bạn gõ.",
            cells,
            fg(theme::TX2),
        );
        return;
    }
    let summary = if h.summary.is_some() {
        " + bản tóm tắt"
    } else {
        ""
    };
    title(
        panel,
        &format!("{} lượt", h.turns),
        format!(
            "{summary} · {} tin nhắn · ~{} token · ước lượng chars/4",
            h.messages,
            digits(h.total)
        ),
    );
    let parts = [
        ("Bản tóm tắt nén".to_owned(), h.summary.unwrap_or(0), theme::TRAN),
        ("Bạn gõ".into(), h.user, theme::TX),
        ("Nhắc nhở đã gửi".into(), h.reminders, theme::TX2),
        ("Model trả lời".into(), h.assistant, theme::TANG),
        (
            format!("Gọi tool ({})", h.calls.count),
            h.calls.tokens,
            theme::SAN,
        ),
        (
            format!("Kết quả tool ({})", h.results.count),
            h.results.tokens,
            theme::THAM,
        ),
    ];
    panel.line(stacked(
        &parts.iter().map(|x| (x.1 as f64, x.2)).collect::<Vec<_>>(),
        cells.min(120),
    ));
    panel.blank();
    let most = parts.iter().map(|x| x.1).max().unwrap_or(1).max(1) as f64;
    let sum = parts.iter().map(|x| x.1).sum::<u64>() as f64;
    let bar = if cells >= 100 { 24 } else { 12 };
    let mut row = |label: &str, tokens: u64, color: Color, note: String| {
        panel.line(vec![
            Span::styled(pad(label, 26), fg(theme::TX)),
            Span::styled(pad_left(&format!("~{}", digits(tokens)), 11), fg(theme::TX2)),
            Span::styled(
                format!("  {}", pad(&mini(tokens as f64, most, bar), bar)),
                fg(color),
            ),
            Span::styled(format!("  {note}"), fg(theme::TX3)),
        ]);
    };
    for (i, (label, tokens, color)) in parts.iter().enumerate().filter(|(_, x)| x.1 > 0) {
        let pruned = if i == 5 && h.pruned > 0 {
            format!(" · {} kết quả cũ đã cắt bớt", h.pruned)
        } else {
            String::new()
        };
        row(
            label,
            *tokens,
            *color,
            format!("{}{pruned}", percent(*tokens as f64, sum)),
        );
        if i == 5 {
            for (tool, counted) in h.by_tool.iter().take(6) {
                row(
                    &format!("  · {tool} ({})", counted.count),
                    counted.tokens,
                    *color,
                    String::new(),
                );
            }
            if h.by_tool.len() > 6 {
                row(
                    &format!("  … {} tool khác", h.by_tool.len() - 6),
                    h.by_tool[6..].iter().map(|t| t.1.tokens).sum(),
                    *color,
                    String::new(),
                );
            }
        }
    }
    if h.images > 0 {
        panel.text(
            &format!("Ảnh: {} (mỗi ảnh tính ~1.600 token)", h.images),
            cells,
            fg(theme::TX2),
        );
    }
    panel.blank();
    let counted = app
        .context
        .tokens
        .filter(|_| !app.context.estimated)
        .map(|t| format!(" Provider đếm cả request trước: {} token.", group_digits(t)))
        .unwrap_or_default();
    panel.text(
        &format!("Từng phần ước lượng riêng nên cộng lại có thể lệch tổng một chút.{counted}"),
        cells,
        fg(theme::TX3),
    );
}

impl Pane for ContextPane {
    fn key(&mut self, _app: &mut App, key: &Key) -> Flow {
        if let Some((_, scroll)) = &self.open {
            if !scroll.key(key) && key.is("esc") {
                self.open = None;
            }
            return Flow::Stay;
        }
        if key.is("esc") {
            return Flow::Close;
        }
        let Loaded::Ready(preview) = &self.preview else {
            return Flow::Stay;
        };
        let count = blocks(preview).len().max(1);
        match key.name.as_str() {
            "right" | "tab" => (self.tab, self.scroll) = ((self.tab + 1) % 3, Scroll::default()),
            "left" | "shift+tab" => (self.tab, self.scroll) = ((self.tab + 2) % 3, Scroll::default()),
            "up" if self.tab == 1 => self.at = (self.at + count - 1) % count,
            "down" if self.tab == 1 => self.at = (self.at + 1) % count,
            "enter" if self.tab == 1 => match blocks(preview).get(self.at) {
                Some(row) if row.id == "history" => self.tab = 2,
                Some(row) if row.text.is_some() => self.open = Some((self.at, Scroll::default())),
                _ => {}
            },
            _ => {
                self.scroll.key(key);
            }
        }
        Flow::Stay
    }

    fn draw(&self, app: &App, (cells, rows): (usize, usize)) -> Panel {
        let preview = match &self.preview {
            Loaded::Ready(preview) => preview,
            Loaded::Waiting => {
                let mut panel = Panel::new("Ngữ cảnh", "esc đóng");
                panel.line(theme::shimmer(
                    "Đang tính…",
                    theme::TX3,
                    theme::TANG,
                    app.now() as f64 / 1000.0,
                ));
                return panel;
            }
            Loaded::Failed(why) => {
                let mut panel = Panel::new("Ngữ cảnh", "esc đóng");
                panel.text(why, cells, fg(theme::GIAM));
                return panel;
            }
        };
        if let Some((row, scroll)) = self
            .open
            .as_ref()
            .and_then(|(i, s)| Some((*blocks(preview).get(*i)?, s)))
        {
            let mut panel = Panel::new(
                format!(
                    "{} · ~{} token · đúng văn bản sẽ gửi",
                    name(&row.id),
                    digits(row.tokens.unwrap_or(0))
                ),
                "↑↓ pgup/pgdn cuộn · esc quay lại",
            );
            let text = row.text.as_deref().unwrap_or_default();
            panel.body = cut_lines(text, cells)
                .into_iter()
                .map(|l| Line::styled(l, fg(theme::TX)))
                .collect();
            scroll.apply(&mut panel, rows);
            return panel;
        }
        let hint = if self.tab == 1 {
            "↑↓ chọn · enter xem nội dung · ←/→ đổi tab · esc đóng"
        } else {
            "↑↓ cuộn · ←/→ đổi tab · esc đóng"
        };
        let mut panel = Panel::new("Ngữ cảnh", hint);
        panel.tabs = Some((
            ["Tổng quan", "Thứ tự gửi", "Lịch sử"].map(str::to_owned).to_vec(),
            self.tab,
        ));
        match self.tab {
            0 => overview(&mut panel, app, preview, cells),
            1 => order(&mut panel, preview, self.at, cells),
            _ => history(&mut panel, app, preview, cells),
        }
        if self.tab != 1 {
            self.scroll.apply(&mut panel, rows);
        }
        panel
    }
}

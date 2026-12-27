//! One entry of the conversation as rows.

use super::{Call, CallState, Item, Look, Thinking, desk, run_id_of, steps};
use crate::ui::clock::{elapsed, spinner, spoken};
use crate::ui::highlight::Highlighter;
use crate::ui::links::Links;
use crate::ui::text::{one_line, truncate, truncate_columns, width, wrap};
use crate::ui::theme::{self, bold, fg, mix};
use crate::ui::{Row, bar, chart, markdown, stream};
use ot_core::desk::tool::DESK_RUN;
use ot_core::memory::cards::{CardKind, CardState};
use ot_core::memory::render::card_kind_label;
use ot_core::permission::denial::{AUTO_BLOCK_PREFIXES, USER_DENY_PREFIXES, user_note_of};
use ot_core::tools::loaded::loaded_prefix_of;
use ot_core::tools::outcome::SOURCE_FAILED_PREFIX;
use ot_core::tools::todos::{LEGACY_TODO_PREFIX, TODO_PREFIX, VI_TODO_PREFIX};
use ratatui::style::Color;
use ratatui::text::{Line, Span};

/// Under a call: the first row of its result, and the next.
pub(super) const RESULT: &str = "  ╰ ";
pub(super) const NEXT: &str = "    ";

pub(super) struct Painter<'a, 'b> {
    pub look: &'a Look<'b>,
    pub open: bool,
    /// Another question came after it.
    pub past: bool,
    pub links: &'a mut Links,
    pub highlighter: &'a mut Highlighter,
}

/// The words of a reasoning block. A gateway writes "[REDACTED]" where the provider encrypted them.
pub(super) fn thought(text: &str) -> String {
    text.replace("[REDACTED]", "").trim().to_owned()
}

/// "valuation_run" of "mcp__opentrading__valuation_run", and the server.
pub(super) fn split_name(label: &str) -> (&str, Option<&str>) {
    let Some(rest) = label.strip_prefix("mcp__") else {
        return (label, None);
    };
    let name = &rest[..rest.find('(').unwrap_or(rest.len())];
    match name.find("__") {
        Some(at) => (&rest[at + 2..], Some(&rest[..at])),
        None => (label, None),
    }
}

/// Decoration, then text that hangs under itself.
pub(super) fn hanging(glyph: &str, color: Color, spans: &[Span<'static>], width: usize) -> Vec<Row> {
    let cells = self::width(glyph);
    let rows = wrap(spans, width.saturating_sub(cells).max(8));
    rows.into_iter()
        .enumerate()
        .map(|(i, wrapped)| {
            let before = if i == 0 {
                Span::styled(glyph.to_owned(), bold(color))
            } else {
                Span::raw(" ".repeat(cells))
            };
            Row {
                line: Line::from([vec![before], wrapped.spans].concat()),
                gutter: cells,
                joins: wrapped.joins,
                ground: None,
                shift: 0,
            }
        })
        .collect()
}

fn one(gutter: &str, color: Color, spans: Vec<Span<'static>>) -> Row {
    Row {
        line: Line::from([vec![Span::styled(gutter.to_owned(), fg(color))], spans].concat()),
        gutter: width(gutter),
        joins: None,
        ground: None,
        shift: 0,
    }
}

pub(super) fn result(first: bool, text: String, color: Color) -> Row {
    one(
        if first { RESULT } else { NEXT },
        theme::RULE,
        vec![Span::styled(text, fg(color))],
    )
}

/// Words in a box at the right end of `cells`, with a note at its left: half a row of ground above and below them.
pub(super) fn bubble(
    spans: &[Span<'static>],
    note: Option<(&str, Color)>,
    ground: Color,
    cells: usize,
) -> Vec<Row> {
    let most = (cells * 4 / 5).max(12).min(cells) - 4;
    let lines = wrap(spans, most);
    let wide = lines
        .iter()
        .map(|w| w.spans.iter().map(Span::width).sum())
        .max()
        .unwrap_or(0);
    let left = cells.saturating_sub(wide + 4);
    let edge = |half: &str| {
        let cap = if crate::ui::glyph::has_halves() {
            half.repeat(wide + 4)
        } else {
            String::new()
        };
        Row::from(Line::from(vec![
            Span::raw(" ".repeat(left)),
            Span::styled(cap, fg(ground)),
        ]))
    };
    let mut rows = vec![Row {
        gutter: cells,
        ..edge("▄")
    }];
    let last = lines.len().saturating_sub(1);
    for (i, line) in lines.into_iter().enumerate() {
        let used: usize = line.spans.iter().map(Span::width).sum();
        let before = note.filter(|_| i == last).map(|(text, color)| {
            let text = truncate(text, left.saturating_sub(2));
            (width(&text), Span::styled(text, fg(color)))
        });
        let said = before.as_ref().map_or(0, |b| b.0 + 1);
        let mut all = vec![Span::raw(" ".repeat(left.saturating_sub(said)))];
        all.extend(before.into_iter().flat_map(|b| [b.1, Span::raw(" ")]));
        all.push(Span::styled("  ", fg(ground).bg(ground)));
        all.extend(
            line.spans
                .into_iter()
                .map(|s| Span::styled(s.content, s.style.bg(ground))),
        );
        all.push(Span::styled(" ".repeat(wide - used + 2), fg(ground).bg(ground)));
        rows.push(Row {
            line: Line::from(all),
            gutter: left + 2,
            joins: line.joins,
            ground: None,
            shift: 0,
        });
    }
    rows.push(Row {
        gutter: cells,
        ..edge("▀")
    });
    rows
}

struct Said {
    color: Color,
    lines: Vec<String>,
    wrap: bool,
}

fn was_denied(output: &str) -> Option<&'static str> {
    USER_DENY_PREFIXES.into_iter().find(|p| output.starts_with(p))
}

/// What a call says under its head, when that is not simply its output.
fn said(call: &Call, open: bool) -> Option<Said> {
    let out = call.output.as_str();
    let first = out.lines().next().unwrap_or_default().to_owned();
    let line = |color, text: String| {
        Some(Said {
            color,
            lines: vec![text],
            wrap: true,
        })
    };
    let nothing = Some(Said {
        color: theme::TX2,
        lines: Vec::new(),
        wrap: false,
    });
    if call.state == CallState::Ok {
        if out.starts_with(SOURCE_FAILED_PREFIX) && !open {
            // The call worked, the source did not: its notice, not the envelope.
            return line(theme::THAM, first);
        }
        if [TODO_PREFIX, VI_TODO_PREFIX, LEGACY_TODO_PREFIX]
            .iter()
            .any(|p| out.starts_with(p))
            && !open
        {
            return nothing;
        }
        if call.name == DESK_RUN && run_id_of(out).is_some() {
            return line(theme::TX2, first);
        }
        if out.starts_with("The user answered:") || out.starts_with("Người dùng đã trả lời:") {
            let text = |s: &str| ot_base::js::parse::<String>(s).unwrap_or_else(|_| s.to_owned());
            let pairs: Vec<String> = ot_base::re!(r#"("(?:[^"\\]|\\.)*")=("(?:[^"\\]|\\.)*")"#)
                .captures_iter(out)
                .map(|m| format!("{} → {}", text(&m[1]), text(&m[2])))
                .collect();
            if !pairs.is_empty() {
                return Some(Said {
                    color: theme::TX2,
                    lines: pairs,
                    wrap: true,
                });
            }
        }
        return None;
    }
    if call.state != CallState::Failed {
        return None;
    }
    if loaded_prefix_of(out).is_some() && !open {
        // The call only loaded a tool that was named, not declared.
        return line(theme::TX2, out.lines().nth(1).map_or(first, str::to_owned));
    }
    if AUTO_BLOCK_PREFIXES.iter().any(|p| out.starts_with(p)) && !open {
        return line(theme::GIAM, format!("✘ {first} · /permissions để cho thử lại"));
    }
    let prefix = was_denied(out)?;
    // Auto mode's reason for asking stays with the user's no.
    let auto = ot_base::re!(r"^ \(auto mode (?:had blocked it|đã chặn)[^\n]*?\)\.")
        .find(&out[prefix.len()..])
        .map(|m| m.as_str().trim_end_matches('.').to_owned())
        .unwrap_or_default();
    let note = user_note_of(out)
        .map(|n| format!(" — \"{n}\""))
        .unwrap_or_default();
    line(theme::GIAM, format!("✘ Đã từ chối{auto}{note}"))
}

pub(super) fn seconds(millis: Option<u64>) -> String {
    match millis {
        None => String::new(),
        Some(ms @ 0..1000) => format!(" · {ms}ms"),
        Some(ms) => format!(" · {:.1}s", ms as f64 / 1000.0),
    }
}

impl Painter<'_, '_> {
    fn width(&self) -> usize {
        self.look.width
    }

    pub fn rows(&mut self, item: &Item) -> Vec<Row> {
        match item {
            Item::User { text, files } => self.user(text, files),
            Item::Answer { text, done } => self.answer(text, *done),
            Item::Thought {
                text,
                done,
                started,
                millis,
            } => self.thought(&thought(text), *done, *started, *millis),
            Item::Tool(call) => self.call(call),
            // Drawn from the whole turn, not from here.
            Item::Steps => Vec::new(),
            Item::Info(text) => hanging(
                "· ",
                theme::TX3,
                &[Span::styled(text.clone(), fg(theme::TX3))],
                self.width(),
            ),
            Item::Warning(text) => hanging(
                "▲ ",
                theme::THAM,
                &[Span::styled(text.clone(), fg(theme::TX2))],
                self.width(),
            ),
            Item::Error(text) => hanging(
                "✘ ",
                theme::GIAM,
                &[Span::styled(text.clone(), fg(theme::GIAM))],
                self.width(),
            ),
            Item::Chart(data) => self.chart(data),
            Item::Compacted {
                summary,
                sizes,
                pruned,
            } => self.compacted(summary.as_deref(), *sizes, *pruned),
            Item::Notice { text, good } => {
                let color = match good {
                    Some(true) => theme::TANG,
                    Some(false) => theme::GIAM,
                    None => theme::TX3,
                };
                hanging(
                    "◆ ",
                    color,
                    &[Span::styled(text.clone(), fg(theme::TX2))],
                    self.width(),
                )
            }
            Item::Done {
                millis,
                background,
                unanswered,
            } => {
                let head = if *unanswered {
                    "Dừng khi chưa có câu trả lời"
                } else {
                    "Xong"
                };
                let running = if *background > 0 {
                    format!(" · {background} subagent nền vẫn chạy")
                } else {
                    String::new()
                };
                let text = format!("{head} sau {}{running} ", elapsed(*millis));
                vec![self.divider("• ", if *unanswered { theme::THAM } else { theme::TX3 }, &text)]
            }
            Item::Card {
                card, state, saved, ..
            } => self.card(card, *state, *saved),
        }
    }

    /// Text with a line fading out behind it.
    fn divider(&self, glyph: &str, color: Color, text: &str) -> Row {
        let cells = width(glyph) + width(text);
        let rest = self.width().saturating_sub(cells);
        let mut spans = vec![
            Span::styled(glyph.to_owned(), bold(color)),
            Span::styled(text.to_owned(), fg(theme::TX3)),
        ];
        spans.extend(
            (0..rest).map(|i| Span::styled("─", fg(mix(theme::RULE, theme::BG, i as f64 / rest as f64)))),
        );
        Row {
            line: Line::from(spans),
            gutter: width(glyph),
            joins: None,
            ground: None,
            shift: 0,
        }
    }

    /// Small inside its answer; one line once the talk went on; whole when opened.
    fn chart(&self, data: &ot_core::tools::chart::ChartData) -> Vec<Row> {
        let cells = self.width().saturating_sub(2);
        let under = |line: Line<'static>| one("  ", theme::RULE, crate::ui::text::spans(line));
        if !self.open {
            if self.past {
                let mut left = vec![Span::styled("▸ ", fg(theme::TX3))];
                left.extend(chart::folded(data));
                return vec![Row {
                    gutter: 2,
                    ..steps::ends(left, "ctrl+o mở lại".into(), self.width())
                }];
            }
            if let Some(rows) = chart::small(data, cells) {
                return rows.into_iter().map(under).collect();
            }
        }
        chart::render(data, cells).into_iter().map(under).collect()
    }

    /// The user's words, in a bubble at the right.
    fn user(&self, text: &str, files: &[ot_core::mentions::AttachedFile]) -> Vec<Row> {
        let word = ot_core::desk::keyword::keyword_range(text);
        let spans = match word {
            Some(at) => vec![
                Span::styled(text[..at.start].to_owned(), fg(theme::TX)),
                Span::styled(text[at.clone()].to_owned(), fg(theme::ACCENT)),
                Span::styled(text[at.end..].to_owned(), fg(theme::TX)),
            ],
            None => vec![Span::styled(text.to_owned(), fg(theme::TX))],
        };
        let mut rows = bubble(&spans, None, theme::RAISED, self.width());
        let quiet = files.iter().map(|file| {
            let color = if file.ok { theme::TX3 } else { theme::GIAM };
            let text = truncate(&file.note, self.width());
            let left = self.width().saturating_sub(width(&text));
            one(&" ".repeat(left), color, vec![Span::styled(text, fg(color))])
        });
        rows.extend(quiet);
        rows
    }

    fn markdown(&mut self, source: &str, before: (&str, Color), muted: bool) -> Vec<Row> {
        let look = markdown::Look {
            muted,
            links: self.links.on,
            margin: if muted { 0 } else { self.look.margin },
        };
        let cells = width(before.0);
        let rows = markdown::render(source, self.width().saturating_sub(cells), look, self.highlighter);
        rows.into_iter()
            .enumerate()
            .map(|(i, row)| {
                let glyph = if i == 0 || muted {
                    before.0.to_owned()
                } else {
                    " ".repeat(cells)
                };
                let words = self.links.mark(row.line.spans);
                Row {
                    line: Line::from([vec![Span::styled(glyph, fg(before.1))], words].concat()),
                    gutter: cells + row.gutter,
                    joins: row.joins,
                    ground: None,
                    shift: row.shift,
                }
            })
            .collect()
    }

    fn answer(&mut self, text: &str, done: bool) -> Vec<Row> {
        let view = stream::view(text, done);
        let mut rows = self.markdown(&view.markdown, ("▲ ", theme::ACCENT), false);
        let blink = |spans: &mut Vec<Span<'static>>, now: i64| {
            let on = (now / 500) % 2 == 0;
            spans.push(Span::styled(
                "▍",
                fg(if on { theme::ACCENT } else { theme::RULE }),
            ));
        };
        if view.held > 0 {
            if !rows.is_empty() {
                rows.push(Row::default());
            }
            let text = format!("đang dựng bảng… {} hàng ", view.held);
            rows.push(one("  ", theme::RULE, crate::ui::busy(&text, self.look.now)));
        } else if !done {
            match rows.last_mut().filter(|_| view.writing) {
                Some(last) => blink(&mut last.line.spans, self.look.now),
                None => {
                    let mut line = Vec::new();
                    blink(&mut line, self.look.now);
                    rows.push(one("▲ ", theme::ACCENT, line));
                }
            }
        }
        rows
    }

    fn thought(&mut self, text: &str, done: bool, started: Option<i64>, millis: Option<i64>) -> Vec<Row> {
        let took = if done {
            millis
        } else {
            started.map(|s| self.look.now - s)
        };
        let took = took
            .filter(|ms| *ms >= 1000)
            .map(|ms| format!(" {}", elapsed(ms)))
            .unwrap_or_default();
        let open = !text.is_empty() && (self.open || self.look.thinking == Thinking::Full);
        let hint = if !text.is_empty() && !open {
            " · ctrl+o xem"
        } else {
            ""
        };
        let mut head = vec![Span::styled("• ", fg(theme::TX3))];
        if done {
            head.push(Span::styled(format!("Đã suy luận{took}"), fg(theme::TX3)));
        } else {
            head.push(Span::styled("Đang suy luận…", fg(theme::TX2)));
            head.push(Span::styled(took, fg(theme::TX3)));
        }
        head.push(Span::styled(hint, fg(theme::TX3)));
        let cells = head.iter().map(Span::width).sum();
        let mut rows = vec![Row {
            line: Line::from(head),
            gutter: cells,
            joins: None,
            ground: None,
            shift: 0,
        }];
        if open {
            let shown = stream::view(text, done).markdown;
            rows.extend(self.markdown(&shown, ("┊ ", theme::RULE), true));
        }
        rows
    }

    fn call(&mut self, call: &Call) -> Vec<Row> {
        let cells = self.width();
        if call.name == DESK_RUN && !self.open {
            if call.state == CallState::Running && !self.look.waiting.contains_key(&call.id) {
                // The line of the turn says so already.
                return Vec::new();
            }
            let card = self.desk_run(call);
            if !card.is_empty() {
                return card;
            }
        }
        let waiting = self
            .look
            .waiting
            .get(&call.id)
            .copied()
            .filter(|_| call.state == CallState::Running && call.decision.is_none());
        let failed_source = call.state == CallState::Ok && call.output.starts_with(SOURCE_FAILED_PREFIX);
        let loaded = call.state == CallState::Failed && loaded_prefix_of(&call.output).is_some();
        let (glyph, color) = match call.state {
            CallState::Running if waiting.is_some() => ("△", theme::THAM),
            CallState::Running => (spinner(self.look.now), theme::ACCENT),
            CallState::Ok if failed_source => ("△", theme::THAM),
            CallState::Ok => ("✓", theme::TANG),
            CallState::Failed if loaded => ("●", theme::TX3),
            CallState::Failed => ("✘", theme::GIAM),
        };
        let (label, server) = split_name(&call.label);
        let at = label.find('(').unwrap_or(label.len());
        let after = format!(
            "{}{}",
            server.map(|s| format!(" · {s}")).unwrap_or_default(),
            seconds(call.millis)
        );
        let mut rows = if self.open {
            // The whole call, under itself.
            let spans = [
                Span::styled(one_line(&label[..at]), bold(theme::TX)),
                Span::styled(one_line(&label[at..]), fg(theme::TX2)),
                Span::styled(after, fg(theme::TX3)),
            ];
            hanging(&format!("{glyph} "), color, &spans, cells)
        } else {
            // In plain words; its name, arguments and server with ctrl+o.
            let (what, with) = steps::named(call);
            let took = call.millis.map(|ms| spoken(ms as i64)).unwrap_or_default();
            let room = cells.saturating_sub(width(&what) + width(&took) + 6);
            let row = steps::ends(
                vec![
                    Span::styled(format!("{glyph} "), fg(color)),
                    Span::styled(what, bold(theme::TX)),
                    Span::styled(format!("  {}", truncate(&one_line(&with), room)), fg(theme::TX2)),
                ],
                took,
                cells,
            );
            vec![Row { gutter: 2, ..row }]
        };
        for row in &mut rows {
            let spans = std::mem::take(&mut row.line.spans);
            row.line.spans = self.links.mark(spans);
        }
        let mut first = true;
        if let Some(decision) = &call.decision {
            rows.push(result(true, decision.clone(), theme::TX3));
            first = false;
        }
        if let Some(waiting) = waiting {
            rows.push(result(first, waiting.into(), theme::THAM));
        } else if let Some(said) = said(call, self.open) {
            for line in said.lines {
                if said.wrap {
                    self.wrapped(&mut rows, &line, said.color, first);
                } else {
                    rows.push(result(
                        first,
                        truncate(&line, cells.saturating_sub(4)),
                        said.color,
                    ));
                }
                first = false;
            }
        } else if !call.output.is_empty() && (self.open || call.state == CallState::Failed) {
            self.output(&mut rows, call, loaded, first);
        }
        if call.name == DESK_RUN {
            rows.extend(self.desk_run(call));
        }
        rows
    }

    fn wrapped(&mut self, rows: &mut Vec<Row>, text: &str, color: Color, first: bool) {
        let spans = self
            .links
            .mark(vec![Span::styled(text.replace('\t', "  "), fg(color))]);
        for (i, mut row) in hanging(NEXT, theme::RULE, &spans, self.width())
            .into_iter()
            .enumerate()
        {
            if i == 0 && first {
                row.line.spans[0] = Span::styled(RESULT, fg(theme::RULE));
            }
            rows.push(row);
        }
    }

    fn output(&mut self, rows: &mut Vec<Row>, call: &Call, loaded: bool, mut first: bool) {
        let failed = call.state == CallState::Failed;
        let color = if failed && !loaded {
            theme::GIAM
        } else {
            theme::TX3
        };
        let max = if failed { 4 } else { 3 };
        let lines: Vec<&str> = call.output.trim_end().lines().collect();
        // One hidden line would only be replaced by the line that says so.
        let shown = if self.open || lines.len() <= max + 1 {
            lines.len()
        } else {
            max
        };
        for line in &lines[..shown] {
            if self.open {
                self.wrapped(rows, line, color, first);
            } else {
                let text = truncate_columns(line, self.width().saturating_sub(4));
                let mut row = result(first, text, color);
                let spans = std::mem::take(&mut row.line.spans);
                row.line.spans = self.links.mark(spans);
                rows.push(row);
            }
            first = false;
        }
        if shown < lines.len() {
            rows.push(result(
                false,
                format!("… +{} dòng (ctrl+o để mở rộng)", lines.len() - shown),
                theme::TX3,
            ));
        }
    }

    /// The card while the run goes, a line once it ended.
    fn desk_run(&self, call: &Call) -> Vec<Row> {
        let Some(run) = run_id_of(&call.output).and_then(|id| self.look.runs.get(id)) else {
            return Vec::new();
        };
        let card = desk::Card {
            run,
            agents: self.look.agents,
            playbooks: self.look.playbooks,
            rows: 8,
            now: self.look.now,
        };
        if (run.status.is_live() && !self.look.docked) || self.open {
            card.draw(self.width())
        } else {
            vec![card.line(self.width())]
        }
    }

    fn compacted(&mut self, summary: Option<&str>, sizes: Option<(f64, f64)>, pruned: usize) -> Vec<Row> {
        let sizes = sizes
            .map(|(a, b)| format!(" (~{} → ~{} token)", bar::short(a), bar::short(b)))
            .unwrap_or_default();
        let text = match summary {
            Some(_) => format!(
                "Đã nén hội thoại{sizes}{} ",
                if self.look.expand {
                    ""
                } else {
                    " · ctrl+o xem tóm tắt"
                }
            ),
            None => format!("Đã dọn {pruned} kết quả tool cũ{sizes} "),
        };
        let mut rows = vec![self.divider("• ", theme::TX3, &text)];
        if let Some(summary) = summary.filter(|_| self.look.expand) {
            rows.extend(self.markdown(summary, ("┊ ", theme::RULE), true));
        }
        rows
    }

    fn card(
        &self,
        card: &ot_core::memory::cards::CardDraft,
        state: CardState,
        saved: Option<(CardKind, i64)>,
    ) -> Vec<Row> {
        let pending = state == CardState::Pending;
        let frame = if pending {
            bold(theme::THAM)
        } else {
            fg(theme::TX3)
        };
        let cells = self.width();
        let lesson = card.kind == CardKind::Lesson;
        let title = format!(
            "Gợi ý lưu · {}{}",
            card_kind_label(card.kind),
            if lesson { " (model đề xuất)" } else { "" }
        );
        let text = |t: &Option<String>| t.clone().unwrap_or_default();
        let body = if lesson {
            format!("{}: {}", text(&card.title), text(&card.summary))
        } else {
            text(&card.text)
        };
        let status = match (state, saved) {
            (CardState::Saved, Some((kind, id))) => (
                format!("✓ Đã lưu thành {} #{id}", card_kind_label(kind)),
                theme::TANG,
            ),
            (CardState::Dismissed, _) => ("Đã bỏ qua".into(), theme::TX3),
            _ => ("Chưa lưu · /memory để lưu hoặc bỏ qua".into(), theme::TX3),
        };
        let mut lines = vec![(body, if pending { theme::TX } else { theme::TX3 })];
        lines.extend(
            card.quote
                .as_ref()
                .map(|q| (format!("Bạn đã nói: \"{q}\""), theme::TX3)),
        );
        lines.push(status);
        let mut rows = vec![
            Row::default(),
            Row::from(Line::styled(title.trim().to_owned(), frame)),
        ];
        for (text, color) in lines {
            rows.extend(
                wrap(&[Span::styled(text, fg(color))], cells)
                    .into_iter()
                    .map(|w| Row {
                        line: Line::from(w.spans),
                        joins: w.joins,
                        ..Row::default()
                    }),
            );
        }
        rows.push(Row::default());
        rows.iter_mut().for_each(|row| row.ground = Some(theme::PANEL));
        rows
    }
}

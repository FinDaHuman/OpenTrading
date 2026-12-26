//! One entry of the conversation as rows.

use super::{Call, CallState, Group, Item, Look, Thinking, desk, run_id_of};
use crate::ui::clock::{elapsed, spinner};
use crate::ui::highlight::Highlighter;
use crate::ui::links::Links;
use crate::ui::text::{one_line, pad, truncate, truncate_columns, width, wrap};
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
            }
        })
        .collect()
}

fn one(gutter: &str, color: Color, spans: Vec<Span<'static>>) -> Row {
    Row {
        line: Line::from([vec![Span::styled(gutter.to_owned(), fg(color))], spans].concat()),
        gutter: width(gutter),
        joins: None,
    }
}

pub(super) fn result(first: bool, text: String, color: Color) -> Row {
    one(
        if first { RESULT } else { NEXT },
        theme::RULE,
        vec![Span::styled(text, fg(color))],
    )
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

    pub fn rows(&mut self, item: &Item, group: Option<&Group>) -> Vec<Row> {
        match item {
            Item::User { text, files } => self.user(text, files),
            Item::Answer { text, done } => self.answer(text, *done),
            Item::Thought {
                text,
                done,
                started,
                millis,
            } => self.thought(&thought(text), *done, *started, *millis),
            Item::Tool(call) => {
                let mut rows = Vec::new();
                if let Some(group) = group {
                    rows.push(self.group(group, call));
                }
                if group.is_none_or(|g| g.open) {
                    rows.extend(self.call(call));
                }
                rows
            }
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
            Item::Chart(data) => chart::render(data, self.width().saturating_sub(2))
                .into_iter()
                .map(|line| one("  ", theme::RULE, crate::ui::text::spans(line)))
                .collect(),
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
                vec![self.divider("✻ ", if *unanswered { theme::THAM } else { theme::TANG }, &text)]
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
        }
    }

    fn user(&self, text: &str, files: &[ot_core::mentions::AttachedFile]) -> Vec<Row> {
        let cells = self.width();
        let wrapped = wrap(
            &[Span::styled(text.to_owned(), fg(theme::TX))],
            cells.saturating_sub(4).max(8),
        );
        let count = wrapped.len();
        let mut rows: Vec<Row> = wrapped
            .into_iter()
            .enumerate()
            .map(|(i, w)| {
                let bar = Span::styled(
                    "▌ ",
                    fg(theme::along(&theme::BRAND, i as f64 / count.max(2) as f64)),
                );
                let mut line = Line::from([vec![bar], w.spans].concat());
                let left = cells.saturating_sub(line.width());
                line.push_span(Span::raw(" ".repeat(left)));
                Row {
                    line: line.patch_style(ratatui::style::Style::new().bg(theme::PANEL)),
                    gutter: 2,
                    joins: w.joins,
                }
            })
            .collect();
        for (i, file) in files.iter().enumerate() {
            let color = if file.ok { theme::TX3 } else { theme::GIAM };
            rows.push(result(
                i == 0,
                truncate(&file.note, cells.saturating_sub(4)),
                color,
            ));
        }
        rows
    }

    fn markdown(&mut self, source: &str, before: (&str, Color), muted: bool) -> Vec<Row> {
        let look = markdown::Look {
            muted,
            links: self.links.on,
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
                }
            })
            .collect()
    }

    fn answer(&mut self, text: &str, done: bool) -> Vec<Row> {
        let view = stream::view(text, done);
        let mut rows = self.markdown(&view.markdown, ("● ", theme::TANG), false);
        let blink = |spans: &mut Vec<Span<'static>>, now: i64| {
            let light = (now as f64 / 400.0).sin().abs();
            spans.push(Span::styled("▍", fg(mix(theme::RULE, theme::TANG, light))));
        };
        if view.held > 0 {
            if !rows.is_empty() {
                rows.push(Row::default());
            }
            let text = format!("đang dựng bảng… {} hàng ", view.held);
            rows.push(one(
                "  ",
                theme::RULE,
                theme::shimmer(&text, theme::TX3, theme::TX, self.look.now as f64 / 1000.0),
            ));
        } else if !done {
            match rows.last_mut().filter(|_| view.writing) {
                Some(last) => blink(&mut last.line.spans, self.look.now),
                None => {
                    let mut line = Vec::new();
                    blink(&mut line, self.look.now);
                    rows.push(one(if rows.is_empty() { "● " } else { "  " }, theme::TANG, line));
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
        let mut head = vec![Span::styled("✻ ", fg(theme::TRAN))];
        if done {
            head.push(Span::styled(format!("Đã suy luận{took}"), fg(theme::TX3)));
        } else {
            head.extend(theme::shimmer(
                "Đang suy luận…",
                theme::TX3,
                theme::TRAN,
                self.look.now as f64 / 1000.0,
            ));
            head.push(Span::styled(took, fg(theme::TX3)));
        }
        head.push(Span::styled(hint, fg(theme::TX3)));
        let cells = head.iter().map(Span::width).sum();
        let mut rows = vec![Row {
            line: Line::from(head),
            gutter: cells,
            joins: None,
        }];
        if open {
            let shown = stream::view(text, done).markdown;
            rows.extend(self.markdown(&shown, ("┊ ", theme::RULE), true));
        }
        rows
    }

    /// "● Đã gọi 5 tool · 3 lần suy luận · 3.2s · ctrl+o xem".
    fn group(&self, group: &Group, first: &Call) -> Row {
        let running = group.running > 0;
        let what = if group.calls == 1 {
            split_name(&first.name).0.to_owned()
        } else {
            format!("{} tool", group.calls)
        };
        let (glyph, color, head) = if running {
            (spinner(self.look.now), theme::THAM, format!("Đang gọi {what}…"))
        } else {
            ("●", theme::TANG, format!("Đã gọi {what}"))
        };
        let thoughts = if group.thoughts > 0 {
            format!(" · {} lần suy luận", group.thoughts)
        } else {
            String::new()
        };
        let took = if running {
            String::new()
        } else {
            seconds(Some(group.millis))
        };
        let hint = if group.open {
            "bấm để gộp lại"
        } else {
            "ctrl+o xem"
        };
        one(
            &format!("{glyph} "),
            color,
            vec![
                Span::styled(
                    truncate(&head, self.width().saturating_sub(50).max(10)),
                    bold(theme::TX),
                ),
                Span::styled(format!("{thoughts}{took} · {hint}"), fg(theme::TX3)),
            ],
        )
    }

    fn call(&mut self, call: &Call) -> Vec<Row> {
        let cells = self.width();
        let waiting = self
            .look
            .waiting
            .get(&call.id)
            .copied()
            .filter(|_| call.state == CallState::Running);
        let failed_source = call.state == CallState::Ok && call.output.starts_with(SOURCE_FAILED_PREFIX);
        let loaded = call.state == CallState::Failed && loaded_prefix_of(&call.output).is_some();
        let (glyph, color) = match call.state {
            CallState::Running if waiting.is_some() => ("△", theme::THAM),
            CallState::Running => (spinner(self.look.now), theme::THAM),
            CallState::Ok if failed_source => ("●", theme::THAM),
            CallState::Ok => ("●", theme::TANG),
            CallState::Failed if loaded => ("●", theme::TX3),
            CallState::Failed => ("●", theme::GIAM),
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
            let shown = truncate(label, cells.saturating_sub(width(&after) + 3).max(10));
            // Of the cut text: a place in the whole one may stand inside the "…".
            let at = shown.find('(').unwrap_or(shown.len());
            vec![one(
                &format!("{glyph} "),
                color,
                vec![
                    Span::styled(shown[..at].to_owned(), bold(theme::TX)),
                    Span::styled(shown[at..].to_owned(), fg(theme::TX2)),
                    Span::styled(after, fg(theme::TX3)),
                ],
            )]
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
        } else if !call.output.is_empty() {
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
        let max = if failed { 10 } else { 3 };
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

    /// The live card while the run goes, a line once it ended.
    fn desk_run(&self, call: &Call) -> Vec<Row> {
        let Some(run) = run_id_of(&call.output).and_then(|id| self.look.runs.get(id)) else {
            return Vec::new();
        };
        if run.status.is_live() || self.open {
            let card = desk::Card {
                run,
                agents: self.look.agents,
                playbooks: self.look.playbooks,
                rows: 5,
                now: self.look.now,
                footer: None,
            };
            return card
                .draw(self.width().saturating_sub(4))
                .into_iter()
                .map(|line| one(NEXT, theme::RULE, crate::ui::text::spans(line)))
                .collect();
        }
        let color = if run.status == ot_core::desk::RunStatus::Done {
            theme::TANG
        } else {
            theme::THAM
        };
        let text = format!("◆ {} · ctrl+o xem · /desk", desk::run_summary(run, self.look.now));
        vec![result(
            false,
            truncate(&text, self.width().saturating_sub(4)),
            color,
        )]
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
        let mut rows = vec![self.divider("◈ ", theme::SAN, &text)];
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
        let frame = fg(if pending { theme::THAM } else { theme::RULE });
        let cells = self.width();
        let lesson = card.kind == CardKind::Lesson;
        let title = format!(
            " ◇ Gợi ý lưu · {}{} ",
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
        let rest = cells.saturating_sub(width(&title) + 3);
        let mut rows = vec![one(
            "",
            theme::RULE,
            vec![Span::styled(format!("╭─{title}{}╮", "─".repeat(rest)), frame)],
        )];
        for (text, color) in lines {
            for w in wrap(&[Span::styled(text, fg(color))], cells.saturating_sub(4)) {
                let used: usize = w.spans.iter().map(Span::width).sum();
                let mut spans = vec![Span::styled("│ ", frame)];
                spans.extend(w.spans);
                spans.push(Span::styled(
                    format!("{} │", pad("", cells.saturating_sub(used + 4))),
                    frame,
                ));
                rows.push(Row {
                    line: Line::from(spans),
                    gutter: 2,
                    joins: w.joins,
                });
            }
        }
        rows.push(one(
            "",
            theme::RULE,
            vec![Span::styled(
                format!("╰{}╯", "─".repeat(cells.saturating_sub(2))),
                frame,
            )],
        ));
        rows
    }
}

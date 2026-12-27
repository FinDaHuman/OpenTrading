//! Questions from the model. One with a single answer is sent as soon as it is picked; several have a tab
//! each and a look back before they go. Esc skips them: the model says what it assumed and goes on.

use super::{Flow, Pane, Panel};
use crate::app::App;
use crate::ui::editor::Editor;
use crate::ui::key::Key;
use crate::ui::picker::picked;
use crate::ui::text::{truncate, width};
use crate::ui::theme::{self, bold, fg};
use ot_core::ask::{Answers, AskQuestion, AskRequest};
use ratatui::text::{Line, Span};

#[derive(Clone, Debug, Default)]
struct Given {
    picked: Vec<usize>,
    other: String,
}

pub struct Question {
    request: AskRequest,
    answers: Vec<Given>,
    /// One past the last question is the look back.
    tab: usize,
    at: usize,
    typing: Option<Editor>,
}

impl Question {
    pub fn new(request: AskRequest) -> Self {
        Self {
            answers: vec![Given::default(); request.questions.len()],
            request,
            tab: 0,
            at: 0,
            typing: None,
        }
    }

    fn tabbed(&self) -> bool {
        self.request.questions.len() > 1 || self.request.questions[0].multi_select
    }

    fn current(&self) -> Option<&AskQuestion> {
        self.request.questions.get(self.tab)
    }

    fn text(&self, i: usize) -> String {
        let (question, given) = (&self.request.questions[i], &self.answers[i]);
        let labels = given
            .picked
            .iter()
            .filter_map(|p| question.options.get(*p))
            .map(|o| o.label.clone());
        let other = Some(given.other.trim().to_owned()).filter(|o| !o.is_empty());
        labels.chain(other).collect::<Vec<_>>().join(", ")
    }

    fn send(&self, app: &App) -> Flow {
        let all = self
            .request
            .questions
            .iter()
            .enumerate()
            .map(|(i, q)| (q.question.clone(), self.text(i)));
        let answers: Answers = all.filter(|(_, a)| !a.is_empty()).collect();
        app.rt.questions.respond(self.request.id, Some(answers));
        Flow::Close
    }

    fn skip(&self, app: &App) -> Flow {
        app.rt.questions.respond(self.request.id, None);
        Flow::Close
    }

    fn next(&mut self) {
        self.tab = (self.tab + 1).min(self.request.questions.len());
        self.at = 0;
    }

    fn pick(&mut self, app: &mut App, i: usize) -> Flow {
        // An answer, not text.
        (app.typed, app.typing) = ((0, 0), false);
        let Some(question) = self.current() else {
            return Flow::Stay;
        };
        let (multi, count) = (question.multi_select, question.options.len());
        let given = &mut self.answers[self.tab];
        if i == count {
            self.typing = Some(Editor::line(&given.other));
            return Flow::Stay;
        }
        if multi {
            match given.picked.iter().position(|p| *p == i) {
                Some(at) => {
                    given.picked.remove(at);
                }
                None => given.picked.push(i),
            }
            return Flow::Stay;
        }
        *given = Given {
            picked: vec![i],
            other: String::new(),
        };
        if !self.tabbed() {
            return self.send(app);
        }
        self.next();
        Flow::Stay
    }

    fn typed(&mut self, app: &App) -> Flow {
        let text = self
            .typing
            .take()
            .map(|t| t.text().trim().to_owned())
            .unwrap_or_default();
        // Enter in an empty box is "nothing yet", not "skip everything".
        if text.is_empty() {
            return Flow::Stay;
        }
        let multi = self.current().is_some_and(|q| q.multi_select);
        let given = &mut self.answers[self.tab];
        given.other = text;
        if !multi {
            given.picked.clear();
            if !self.tabbed() {
                return self.send(app);
            }
            self.next();
        }
        Flow::Stay
    }

    fn review(&self, panel: &mut Panel, cells: usize) {
        panel.line(Line::styled("Xem lại câu trả lời", bold(theme::TX)));
        let missing = (0..self.answers.len())
            .filter(|i| self.text(*i).is_empty())
            .count();
        if missing > 0 {
            panel.line(Line::styled(
                format!("△ Còn {missing} câu chưa trả lời"),
                fg(theme::THAM),
            ));
        }
        for (i, question) in self.request.questions.iter().enumerate() {
            let text = self.text(i);
            panel.blank();
            panel.line(Line::styled(
                truncate(&format!("• {}", question.question), cells),
                fg(theme::TX2),
            ));
            let (text, color) = if text.is_empty() {
                ("(chưa trả lời)".to_owned(), theme::TX3)
            } else {
                (text, theme::TANG)
            };
            panel.line(Line::styled(truncate(&format!("  → {text}"), cells), fg(color)));
        }
        panel.foot = ["Gửi câu trả lời", "Huỷ"]
            .iter()
            .enumerate()
            .map(|(i, l)| super::option(i, i == self.at, l, 16, "", theme::ACCENT, cells))
            .collect();
    }
}

impl Pane for Question {
    fn key(&mut self, app: &mut App, key: &Key) -> Flow {
        if key.is("ctrl+c") {
            return self.skip(app);
        }
        if let Some(typing) = &mut self.typing {
            match key.name.as_str() {
                "esc" => self.typing = None,
                "enter" => return self.typed(app),
                _ => {
                    typing.key(key);
                }
            }
            return Flow::Stay;
        }
        let count = self.request.questions.len();
        let name = key.name.as_str();
        if self.tabbed() && matches!(name, "left" | "right" | "tab" | "shift+tab" | "h" | "l") {
            let step = if matches!(name, "left" | "h" | "shift+tab") {
                count
            } else {
                1
            };
            (self.tab, self.at) = ((self.tab + step) % (count + 1), 0);
            return Flow::Stay;
        }
        if name == "esc" {
            return self.skip(app);
        }
        let Some(question) = self.current() else {
            match name {
                "up" | "down" | "k" | "j" => self.at = 1 - self.at,
                "1" => return self.send(app),
                "2" => return self.skip(app),
                "enter" => {
                    return if self.at == 0 {
                        self.send(app)
                    } else {
                        self.skip(app)
                    };
                }
                _ => {}
            }
            return Flow::Stay;
        };
        // The last one is for an answer of their own.
        let options = question.options.len() + 1;
        match name {
            "up" | "k" => self.at = (self.at + options - 1) % options,
            "down" | "j" => self.at = (self.at + 1) % options,
            " " if question.multi_select => return self.pick(app, self.at),
            "enter" => return self.pick(app, self.at),
            _ => {
                if let Some(d) = key.digit().filter(|d| *d <= options) {
                    self.at = d - 1;
                    return self.pick(app, d - 1);
                }
            }
        }
        Flow::Stay
    }

    fn writes(&self) -> bool {
        self.typing.is_some()
    }

    fn strict(&self) -> bool {
        false
    }

    fn paste(&mut self, _app: &mut App, text: &str) {
        if let Some(typing) = &mut self.typing {
            typing.insert(text);
        }
    }

    fn draw(&self, _app: &App, (cells, _): (usize, usize)) -> Panel {
        let mut panel = Panel::new("Câu hỏi cho bạn", "").accent(theme::THAM);
        if self.tabbed() {
            let mark = |i: usize| if self.text(i).is_empty() { "○" } else { "●" };
            let mut tabs: Vec<String> = self
                .request
                .questions
                .iter()
                .enumerate()
                .map(|(i, q)| format!("{} {}", mark(i), truncate(&q.header, 16)))
                .collect();
            tabs.push("✓ Gửi".into());
            panel.tabs = Some((tabs, self.tab));
        }
        let Some(question) = self.current() else {
            panel.hint = "↑↓ chọn · enter xác nhận · ←→ đổi câu · esc bỏ qua".into();
            self.review(&mut panel, cells);
            return panel;
        };
        let count = question.options.len() + 1;
        panel.hint = if self.typing.is_some() {
            "enter lưu câu trả lời · esc quay lại".into()
        } else {
            let pick = if question.multi_select {
                "space bật/tắt · → câu tiếp"
            } else {
                "enter chọn"
            };
            let tabs = if self.tabbed() {
                " · ←→/tab đổi câu"
            } else {
                ""
            };
            format!("↑↓ chọn · {pick} · 1-{count} chọn nhanh{tabs} · esc bỏ qua")
        };
        panel.text(&question.question, cells, bold(theme::TX));
        panel.blank();
        let given = &self.answers[self.tab];
        for i in 0..count {
            let option = question.options.get(i);
            let on = self.at == i;
            let chosen = if option.is_some() {
                given.picked.contains(&i)
            } else {
                !given.other.trim().is_empty()
            };
            let mark = match (question.multi_select, chosen) {
                (true, true) => "◉ ",
                (true, false) => "○ ",
                _ => "",
            };
            let label = option.map_or("Khác (tự nhập)", |o| o.label.as_str());
            let mut line = vec![
                Span::styled(if on { "› " } else { "  " }, bold(theme::ACCENT)),
                Span::styled(format!("{}. ", i + 1), fg(theme::TX3)),
                Span::styled(mark, fg(theme::TANG)),
                Span::styled(
                    truncate(label, cells.saturating_sub(8)),
                    if on { bold(theme::TX) } else { fg(theme::TX) },
                ),
            ];
            if chosen && !question.multi_select {
                line.push(Span::styled("  ✓", fg(theme::TANG)));
            }
            if option.is_none() && !given.other.is_empty() {
                line.push(Span::styled(
                    format!("  \"{}\"", truncate(&given.other, 40)),
                    fg(theme::TX2),
                ));
            }
            if on {
                panel.focus = Some(panel.body.len() + 1);
            }
            let line = Line::from(line);
            panel.line(if on { picked(line, cells) } else { line });
            if let Some(about) = option.and_then(|o| o.description.as_ref()) {
                panel.line(Line::styled(
                    format!("     {}", truncate(about, cells.saturating_sub(5))),
                    fg(theme::TX3),
                ));
            }
        }
        if let Some(typing) = &self.typing {
            let label = "Câu trả lời của bạn: ";
            let drawn = typing.draw(cells.saturating_sub(width(label)), 1, fg(theme::TX), &[]);
            panel.blank();
            panel.focus = Some(panel.body.len());
            panel.cursor = Some((width(label) + usize::from(drawn.cursor.0), panel.body.len()));
            let mut line = vec![Span::styled(label, fg(theme::ACCENT))];
            line.extend(drawn.lines.into_iter().flatten());
            panel.line(line);
        }
        panel
    }
}

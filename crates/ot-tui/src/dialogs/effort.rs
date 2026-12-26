//! How hard each kind of agent thinks, in one place. A change is saved at once; each row offers only levels
//! of the model it runs on.

use super::model::effort_text;
use super::{Flow, Pane, Panel};
use crate::app::App;
use crate::ui::key::Key;
use crate::ui::picker::picked;
use crate::ui::text::{pad, truncate};
use crate::ui::theme::{self, bold, fg};
use ot_core::desk::Size;
use ot_core::desk::settings::Settings;
use ot_llm::Target;
use ot_llm::effort::{Effort, effort_choices, remember_effort, step_effort, supported_efforts};
use ratatui::style::Color;
use ratatui::text::{Line, Span};
use serde_json::Value;

/// The model a row's level goes to.
enum Runs {
    On(Target),
    /// "auto": picked when it runs.
    Later,
    Unknown,
}

#[derive(Default)]
pub struct EffortPane {
    at: usize,
}

fn names(levels: &[Effort]) -> String {
    levels.iter().map(|l| l.as_str()).collect::<Vec<_>>().join(" · ")
}

impl App {
    pub fn set_effort(&mut self, next: Option<Effort>) {
        let Some(target) = self.target() else {
            self.warn("Chưa chọn model: /model trước, rồi đặt effort.");
            return;
        };
        let mut refused = None;
        let ok = self.update(|config| refused = remember_effort(config, &target, next).err());
        if let Some(why) = refused {
            self.fail(format!(
                "Không đặt {}: {why}",
                next.map_or("auto", Effort::as_str)
            ));
        } else if ok {
            self.done(format!(
                "Effort {} cho {} · {} · /effort",
                effort_text(self.effort(), "auto"),
                target.model,
                support(self).0
            ));
        }
    }

    /// Ctrl+T.
    pub fn next_effort(&mut self) {
        match self.target().filter(|t| !supported_efforts(t).is_empty()) {
            Some(target) => self.set_effort(step_effort(self.effort(), &effort_choices(&target), true)),
            None => self.warn(
                "Model này không có mức effort để đổi. /effort chỉnh effort của subagent và ultradesk.",
            ),
        }
    }

    pub fn effort_command(&mut self, args: &str) {
        let wanted = args.trim().to_lowercase();
        match wanted.as_str() {
            "" => self.open(EffortPane::default()),
            "auto" => self.set_effort(None),
            _ => match Effort::parse(&wanted) {
                Some(level) => self.set_effort(Some(level)),
                None => self.fail(format!(
                    "Mức effort không hợp lệ: {}. Dùng auto, {}.",
                    args.trim(),
                    Effort::ALL.map(Effort::as_str).join(", ")
                )),
            },
        }
    }
}

fn support(app: &App) -> (String, Color) {
    let levels = app.target().map(|t| supported_efforts(&t));
    let text = match levels {
        None => "chưa chọn model".into(),
        Some(levels) if levels.is_empty() => "model này không có mức effort".into(),
        Some(levels) => format!("model nhận: {} · lưu riêng cho model này", names(&levels)),
    };
    (text, theme::TX3)
}

/// A desk's agents use its own model, else the subagents', else the session's.
fn runs_on(app: &App, desk: bool) -> Runs {
    let of = |section: &str| {
        app.config
            .str(&format!("{section}.model"))
            .map(|m| (app.config.str(&format!("{section}.provider")), m))
    };
    let own = of("desk").filter(|_| desk).or_else(|| of("subagents"));
    let target = match own {
        Some((_, "auto")) => return Runs::Later,
        Some((provider, model)) => provider
            .or(app.provider.as_deref())
            .and_then(|p| app.target_of(p, model)),
        None => app.target(),
    };
    target.map_or(Runs::Unknown, Runs::On)
}

fn note(runs: &Runs, value: Option<Effort>, base: &str) -> (String, Color) {
    match runs {
        Runs::Later => (
            format!("{base}; model chọn lúc chạy, mức nó thiếu sẽ hạ"),
            theme::TX3,
        ),
        Runs::Unknown => (base.into(), theme::TX3),
        Runs::On(target) => {
            let levels = supported_efforts(target);
            if let Some(value) = value.filter(|v| !levels.contains(v)) {
                let has = if levels.is_empty() {
                    "không có mức nào".into()
                } else {
                    names(&levels)
                };
                (
                    format!(
                        "{} không có {}: ←→ chọn lại ({has})",
                        target.model,
                        value.as_str()
                    ),
                    theme::THAM,
                )
            } else if levels.is_empty() {
                (format!("{} không có mức effort", target.model), theme::TX3)
            } else {
                (
                    format!("mức của {}: {}", target.model, names(&levels)),
                    theme::TX3,
                )
            }
        }
    }
}

fn saved(app: &App, path: &str) -> Option<Effort> {
    app.config.str(path).and_then(Effort::parse)
}

impl EffortPane {
    fn change(&self, app: &mut App, forward: bool) {
        match self.at {
            0 => {
                if let Some(target) = app.target().filter(|t| !supported_efforts(t).is_empty()) {
                    app.set_effort(step_effort(app.effort(), &effort_choices(&target), forward));
                }
            }
            1 | 2 => {
                let path = if self.at == 1 {
                    "subagents.effort"
                } else {
                    "desk.effort"
                };
                let choices = match runs_on(app, self.at == 2) {
                    Runs::On(target) => effort_choices(&target),
                    Runs::Later => std::iter::once(None).chain(Effort::ALL.map(Some)).collect(),
                    Runs::Unknown => vec![None],
                };
                let next = step_effort(saved(app, path), &choices, forward);
                app.save(path, next.map(|e| Value::from(e.as_str())));
            }
            _ => {
                let now = Settings::of(&app.config).size;
                let i = Size::ALL.iter().position(|s| *s == now).unwrap_or(0);
                let next = Size::ALL[(i + if forward { 1 } else { 3 }) % 4];
                app.save("desk.size", Some(next.as_str().into()));
            }
        }
    }
}

impl Pane for EffortPane {
    fn key(&mut self, app: &mut App, key: &Key) -> Flow {
        match key.name.as_str() {
            "up" => self.at = (self.at + 3) % 4,
            "down" | "tab" => self.at = (self.at + 1) % 4,
            "left" => self.change(app, false),
            "right" => self.change(app, true),
            "esc" | "enter" => return Flow::Close,
            _ => {}
        }
        Flow::Stay
    }

    fn draw(&self, app: &App, (cells, _): (usize, usize)) -> Panel {
        let model = app.current_model().map_or_else(
            || "chưa chọn model".into(),
            |m| format!("{} · {}", app.provider_name(&m.provider), m.model),
        );
        let mut panel = Panel::new(
            format!("Effort · {model}"),
            "↑↓ chọn · ←→ đổi (lưu ngay) · enter/esc đóng · ctrl+t đổi nhanh",
        );
        let (sub, desk) = (saved(app, "subagents.effort"), saved(app, "desk.effort"));
        let rows = [
            ("Phiên chính", effort_text(app.effort(), "auto"), support(app)),
            (
                "Subagent",
                effort_text(sub, "theo model"),
                note(
                    &runs_on(app, false),
                    sub,
                    "loại agent có effort riêng thì dùng của nó",
                ),
            ),
            (
                "Ultradesk",
                effort_text(desk, "như subagent"),
                note(&runs_on(app, true), desk, "đổi riêng từng run trên thẻ duyệt"),
            ),
            (
                "Quy mô ultradesk",
                super::desk_ask::size_text(Settings::of(&app.config).size).into(),
                ("mặc định trên thẻ duyệt".into(), theme::TX3),
            ),
        ];
        for (i, (label, value, (note, color))) in rows.into_iter().enumerate() {
            let on = i == self.at;
            let main = if on { bold(theme::TX) } else { fg(theme::TX2) };
            let line = Line::from(vec![
                Span::styled(if on { "❯ " } else { "  " }, bold(theme::TANG)),
                Span::styled(pad(label, 18), main),
                Span::styled("◂ ", fg(theme::TX3)),
                Span::styled(
                    pad(&value, 14),
                    if on { bold(theme::TRAN) } else { fg(theme::TX) },
                ),
                Span::styled("▸  ", fg(theme::TX3)),
                Span::styled(truncate(&note, cells.saturating_sub(40)), fg(color)),
            ]);
            panel.line(if on { picked(line, cells) } else { line });
        }
        panel.blank();
        let legend = Effort::ALL
            .map(|e| format!("{} {}", e.symbol(), e.as_str()))
            .join(" · ");
        panel.text(
            &format!("Effort cao: model nghĩ lâu hơn, trả lời chậm hơn và tốn token/quota hơn. auto = mặc định của provider. Mỗi model nhớ mức riêng và chỉ hiện các mức nó có. Ký hiệu: {legend}. off tắt suy luận; model nhỏ có thể bỏ công cụ và đoán số liệu."),
            cells,
            fg(theme::TX3),
        );
        panel
    }
}

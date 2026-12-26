//! Stored conversations: this folder's first, Tab for all of them.

use super::{Flow, Pane, Panel};
use crate::app::App;
use crate::ui::clock::local;
use crate::ui::key::Key;
use crate::ui::picker::{Item, Picked, Picker};
use crate::ui::theme::{self, fg};
use ot_core::session::{Summary, list_sessions};
use ratatui::text::Line;

pub struct SessionsPane {
    everywhere: bool,
    /// None while the disk is read.
    list: Option<Picker<String>>,
}

/// "~" for the home folder.
pub fn short_path(path: &str) -> String {
    let home = std::env::var(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).unwrap_or_default();
    let same = |a: &str, b: &str| {
        if cfg!(windows) {
            a.eq_ignore_ascii_case(b)
        } else {
            a == b
        }
    };
    match path.get(..home.len()) {
        Some(start)
            if !home.is_empty()
                && same(start, &home)
                && path[home.len()..]
                    .chars()
                    .next()
                    .is_none_or(|c| c == '/' || c == '\\') =>
        {
            format!("~{}", &path[home.len()..])
        }
        _ => path.to_owned(),
    }
}

fn when(iso: &str) -> String {
    let at = iso
        .parse::<jiff::Timestamp>()
        .map(|t| local(t.as_millisecond()).strftime("%d/%m %H:%M").to_string());
    at.unwrap_or_default()
}

impl SessionsPane {
    pub fn open(app: &mut App) {
        app.open(Self {
            everywhere: false,
            list: None,
        });
        Self::load(app, false);
    }

    fn load(app: &App, everywhere: bool) {
        let (home, cwd, ui, now) = (
            app.rt.harness.home.clone(),
            app.rt.cwd.clone(),
            app.ui.clone(),
            app.session.id.clone(),
        );
        tokio::task::spawn_blocking(move || {
            let list = list_sessions(&home, (!everywhere).then_some(cwd.as_path()));
            let item = |s: Summary| {
                let model = s.model.map(|m| format!(" · {m}")).unwrap_or_default();
                let folder = s
                    .cwd
                    .filter(|_| everywhere)
                    .map(|c| format!(" · {}", short_path(&c)))
                    .unwrap_or_default();
                let mark = if s.id == now { "●" } else { " " };
                Item::new(s.title, s.id)
                    .hint(format!(
                        "{} · {} lượt{model}{folder}",
                        when(&s.updated_at),
                        s.turns
                    ))
                    .mark(mark)
            };
            let items: Vec<Item<String>> = list.into_iter().map(item).collect();
            ui.tell(move |app| {
                if let Some(pane) = app.pane_as::<Self>().filter(|p| p.everywhere == everywhere) {
                    pane.list = Some(Picker::new(items));
                }
            });
        });
    }
}

impl Pane for SessionsPane {
    fn key(&mut self, app: &mut App, key: &Key) -> Flow {
        match key.name.as_str() {
            "esc" => return Flow::Close,
            "tab" => {
                self.everywhere = !self.everywhere;
                Self::load(app, self.everywhere);
                return Flow::Stay;
            }
            _ => {}
        }
        if let Some(Picked::Chosen(id)) = self.list.as_mut().map(|l| l.key(key)) {
            if app.is_busy() {
                app.warn("Đang trả lời; dừng (esc) rồi mới mở phiên khác.");
            } else {
                app.resume(id);
            }
            return Flow::Close;
        }
        Flow::Stay
    }

    fn paste(&mut self, _app: &mut App, text: &str) {
        if let Some(list) = &mut self.list {
            list.paste(text);
        }
    }

    fn draw(&self, app: &App, (cells, rows): (usize, usize)) -> Panel {
        let scope = if self.everywhere {
            "mọi thư mục".into()
        } else {
            short_path(&app.rt.cwd.to_string_lossy())
        };
        let tab = if self.everywhere {
            "tab chỉ thư mục này"
        } else {
            "tab mọi thư mục"
        };
        let mut panel = Panel::new(
            format!("Phiên · {scope}"),
            format!("gõ để lọc · {tab} · enter mở lại · esc đóng"),
        );
        match &self.list {
            None => panel.line(Line::styled("Đang đọc…", fg(theme::TX2))),
            Some(list) if list.is_empty() => {
                let text = if self.everywhere {
                    "Chưa có phiên nào. Mỗi lượt hỏi–đáp được lưu tự động vào ~/.opentrading/sessions."
                } else {
                    "Chưa có phiên nào ở thư mục này. Bấm tab để xem phiên ở thư mục khác."
                };
                panel.text(text, cells, fg(theme::TX2));
            }
            Some(list) => panel.list(list.draw(cells, rows.saturating_sub(2).min(14))),
        }
        panel
    }
}

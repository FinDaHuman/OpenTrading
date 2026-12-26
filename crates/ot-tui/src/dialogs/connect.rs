//! An API key for a provider. The key never shows: users send screenshots.

use super::model::ModelPane;
use super::{Flow, Pane, Panel};
use crate::app::App;
use crate::notify::Level;
use crate::ui::key::Key;
use crate::ui::picker::{Item, Picked, Picker};
use crate::ui::theme::{self, fg};
use ot_base::auth;
use ot_llm::providers::{is_supported, sorted_providers};
use ratatui::text::{Line, Span};

pub struct Connect {
    list: Picker<String>,
    /// The provider chosen, and its key so far.
    entry: Option<(String, String)>,
    count: usize,
}

/// What of a paste belongs to a key.
pub fn secret(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_whitespace() && !c.is_control())
        .collect()
}

/// "•••••  32 ký tự".
pub fn dots(text: &str, empty: &str) -> Span<'static> {
    let count = text.chars().count();
    if count == 0 {
        return Span::styled(empty.to_owned(), fg(theme::TX3));
    }
    Span::styled(
        format!("{}  {count} ký tự", "•".repeat(count.min(48))),
        fg(theme::TX),
    )
}

impl Connect {
    pub fn new(app: &App) -> Self {
        let mut pane = Self {
            list: Picker::new(Vec::new()).placeholder("gõ tên provider để lọc…"),
            entry: None,
            count: usize::MAX,
        };
        pane.refresh(app);
        pane
    }

    fn save(&self, app: &mut App) -> Flow {
        let Some((id, key)) = self.entry.as_ref().filter(|(_, k)| !k.is_empty()) else {
            return Flow::Stay;
        };
        if let Err(error) = auth::set_key(&app.rt.harness.home, id, key) {
            app.fail(format!("Không lưu được: {error}"));
            return Flow::Stay;
        }
        if !app.connected.contains(id) {
            app.connected.push(id.clone());
        }
        // The first one becomes the default; later ones only add their models.
        if app.provider.is_none() && app.save("provider", Some(id.as_str().into())) {
            app.provider = Some(id.clone());
        }
        let name = app.provider_name(id);
        app.say_for(
            Level::Success,
            format!(
                "Đã lưu key {name} ({}) vào ~/.opentrading/auth.json",
                auth::mask_key(key)
            ),
            6000,
        );
        ModelPane::open(app, &name);
        Flow::Close
    }
}

impl Pane for Connect {
    fn refresh(&mut self, app: &App) {
        if app.catalog.len() != self.count {
            self.count = app.catalog.len();
            let item = |p: std::sync::Arc<ot_llm::CatalogProvider>| {
                let on = app.connected.contains(&p.id);
                let hint = if on {
                    "đã kết nối".to_owned()
                } else {
                    p.env.first().cloned().unwrap_or_default()
                };
                Item::new(&p.name, p.id.clone())
                    .hint(hint)
                    .mark(if on { "●" } else { " " })
            };
            self.list.set(
                sorted_providers(&app.catalog)
                    .into_iter()
                    .filter(|p| is_supported(p))
                    .map(item)
                    .collect(),
            );
        }
    }

    fn key(&mut self, app: &mut App, key: &Key) -> Flow {
        let Some((_, typed)) = &mut self.entry else {
            if key.is("esc") {
                return Flow::Close;
            }
            if let Picked::Chosen(id) = self.list.key(key) {
                self.entry = Some((id, String::new()));
            }
            return Flow::Stay;
        };
        match key.name.as_str() {
            "esc" => self.entry = None,
            "enter" => return self.save(app),
            "backspace" => {
                typed.pop();
            }
            "ctrl+u" => typed.clear(),
            _ => typed.extend(key.types.filter(|c| !c.is_whitespace())),
        }
        Flow::Stay
    }

    fn paste(&mut self, _app: &mut App, text: &str) {
        match &mut self.entry {
            Some((_, key)) => *key += &secret(text),
            None => self.list.paste(text),
        }
    }

    fn draw(&self, app: &App, (cells, rows): (usize, usize)) -> Panel {
        let Some((id, key)) = &self.entry else {
            let mut panel = Panel::new(
                "Kết nối provider",
                "gõ để lọc · ↑↓ chọn · enter nhập key · esc đóng",
            );
            if app.catalog.is_empty() {
                panel.line(Line::styled("Đang tải danh mục provider…", fg(theme::TX2)));
            } else {
                panel.list(self.list.draw(cells, rows.saturating_sub(2).min(14)));
            }
            return panel;
        };
        let mut panel = Panel::new(
            format!("API key · {}", app.provider_name(id)),
            "dán hoặc gõ key · enter lưu · ctrl+u xoá · esc quay lại",
        );
        if let Some(provider) = app.catalog.get(id) {
            let text = provider.doc.as_ref().map_or_else(
                || format!("Biến môi trường: {}", provider.env.join(", ")),
                |doc| format!("Tài liệu: {doc}"),
            );
            panel.text(&text, cells, fg(theme::TX2));
        }
        panel.blank();
        let color = if key.is_empty() { theme::THAM } else { theme::TANG };
        panel.line(vec![Span::styled("  ⚿  ", fg(color)), dots(key, "…")]);
        panel.blank();
        panel.line(Line::styled(
            "Key chỉ lưu trên máy này, trong ~/.opentrading/auth.json",
            fg(theme::TX3),
        ));
        panel
    }
}

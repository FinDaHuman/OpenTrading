//! Every tool the model can call now, by where it comes from, and one in detail.

use super::{Flow, Pane, Panel, Scroll, label_value};
use crate::app::App;
use crate::ui::key::Key;
use crate::ui::picker::{Item, Picked, Picker};
use crate::ui::text::truncate;
use crate::ui::theme::{self, bold, fg};
use ot_core::agent::preview;
use ot_core::tools::ToolDef;
use ot_core::tools::registry::MAX_TOOLS_PER_REQUEST;
use ratatui::style::Color;
use ratatui::text::{Line, Span};
use serde_json::Value;
use std::collections::HashSet;
use std::sync::Arc;

pub const LEGEND: &str = "[chỉ đọc] chạy ngay · [ghi] hỏi trước · [không hoàn tác] hỏi trước, khung đỏ";

fn group(tool: &ToolDef) -> (u8, String) {
    match tool.source.as_deref().unwrap_or_default() {
        "mcp:resources" => (3, "MCP · tài nguyên".into()),
        source if source.starts_with("mcp:") => (2, format!("MCP · {}", &source[4..])),
        source if source.starts_with("memory:") => (1, "Memory".into()),
        _ => (0, "Có sẵn".into()),
    }
}

/// How it runs: at once, or only after a yes.
pub fn badge(tool: &ToolDef) -> (&'static str, &'static str, Color) {
    if tool.read_only {
        ("◇", "[chỉ đọc]", theme::TANG)
    } else if tool.annotations.as_ref().and_then(|a| a.destructive) == Some(true) {
        ("◆", "[không hoàn tác]", theme::GIAM)
    } else {
        ("◆", "[ghi]", theme::THAM)
    }
}

/// Without the server in front.
pub fn short(tool: &ToolDef) -> String {
    let name = tool.display_name.as_ref().unwrap_or(&tool.name);
    name.rsplit(" · ").next().unwrap_or(name).to_owned()
}

pub fn detail(tool: &ToolDef, from: &str, cells: usize) -> Panel {
    let mut panel = Panel::new("Chi tiết tool", "↑↓ cuộn · esc quay lại");
    let (_, text, color) = badge(tool);
    let mut head = vec![
        Span::styled(short(tool), bold(theme::TANG)),
        Span::styled(format!("  {text}"), fg(color)),
    ];
    if tool.annotations.as_ref().and_then(|a| a.open_world) == Some(true) {
        head.push(Span::styled("  [ra ngoài]", fg(theme::TX3)));
    }
    panel.line(head);
    panel.body.extend(label_value("Nguồn", from, cells, theme::TX2));
    panel
        .body
        .extend(label_value("Tên đầy đủ", &tool.name, cells, theme::TX2));
    panel.blank();
    panel.text(&tool.description, cells, fg(theme::TX2));
    panel.blank();
    let required: HashSet<&str> = tool.schema["required"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let params = tool.schema["properties"].as_object();
    let none = params.is_none_or(|p| p.is_empty());
    panel.line(Line::styled(
        if none {
            "Tham số: không có"
        } else {
            "Tham số"
        },
        bold(theme::TX),
    ));
    for (name, schema) in params.into_iter().flatten() {
        let kind = match &schema["type"] {
            Value::String(kind) => kind.clone(),
            Value::Array(kinds) => kinds
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join("|"),
            _ if schema["anyOf"].is_array() => "nhiều kiểu".into(),
            _ if schema["enum"].is_array() => "enum".into(),
            _ => "bất kỳ".into(),
        };
        let must = if required.contains(name.as_str()) {
            " (bắt buộc)"
        } else {
            ""
        };
        let about = schema["description"]
            .as_str()
            .map(|d| format!(" – {d}"))
            .unwrap_or_default();
        let rest = truncate(
            &format!("{must}: {kind}{about}"),
            cells.saturating_sub(name.len() + 4),
        );
        panel.line(vec![
            Span::styled(format!("  • {name}"), fg(theme::TX)),
            Span::styled(rest, fg(theme::TX3)),
        ]);
    }
    panel
}

pub struct ToolsPane {
    list: Picker<String>,
    /// Sent by name only, and those the model loaded since.
    deferred: HashSet<String>,
    loaded: HashSet<String>,
    open: Option<(String, Scroll)>,
    count: usize,
}

impl ToolsPane {
    pub fn open(app: &mut App) {
        let mut pane = Self {
            list: Picker::new(Vec::new()),
            deferred: HashSet::new(),
            loaded: HashSet::new(),
            open: None,
            count: 0,
        };
        pane.refresh(app);
        app.open(pane);
        let (turn, ui) = (app.turn(String::new()), app.ui.clone());
        tokio::spawn(async move {
            if let Ok(preview) = preview(&turn).await {
                ui.tell(move |app| {
                    if let Some(pane) = app.pane_as::<Self>() {
                        pane.deferred = preview.deferred.into_iter().flat_map(|g| g.tools).collect();
                        pane.loaded = preview.loaded.into_iter().collect();
                        pane.count = 0;
                    }
                });
            }
        });
    }
}

impl Pane for ToolsPane {
    fn refresh(&mut self, app: &App) {
        let mut tools: Vec<Arc<ToolDef>> = app.rt.registry.list();
        if tools.len() + 1 == self.count {
            return;
        }
        self.count = tools.len() + 1;
        tools.sort_by_cached_key(|t| (group(t), t.name.clone()));
        let item = |t: &Arc<ToolDef>| {
            let state = if self.deferred.contains(&t.name) {
                "hoãn · "
            } else if self.loaded.contains(&t.name) {
                "đã nạp · "
            } else {
                ""
            };
            let (mark, text, color) = badge(t);
            let label = if t.is_mcp() { short(t) } else { t.name.clone() };
            let hint = format!("{state}{}", t.description.lines().next().unwrap_or_default());
            Item::new(label, t.name.clone())
                .hint(hint)
                .marked(mark, if t.read_only { theme::ACCENT } else { color })
                .right(text, color)
                .group(group(t).1)
        };
        self.list.set(tools.iter().map(item).collect());
    }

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
        if let Picked::Chosen(name) = self.list.key(key) {
            self.open = Some((name, Scroll::default()));
        }
        Flow::Stay
    }

    fn paste(&mut self, _app: &mut App, text: &str) {
        self.list.paste(text);
    }

    fn draw(&self, app: &App, (cells, rows): (usize, usize)) -> Panel {
        if let Some((tool, scroll)) = self
            .open
            .as_ref()
            .and_then(|(name, scroll)| Some((app.rt.registry.get(name)?, scroll)))
        {
            let mut panel = detail(&tool, &group(&tool).1, cells);
            scroll.apply(&mut panel, rows);
            return panel;
        }
        let count = self.count.saturating_sub(1);
        let mut panel = Panel::new(
            format!("Tool · {count}"),
            "gõ để lọc · ↑↓ chọn · enter xem chi tiết · esc đóng",
        );
        let over = count.saturating_sub(self.deferred.len() + MAX_TOOLS_PER_REQUEST);
        let about = if over > 0 {
            format!(
                "Model nhận tối đa {MAX_TOOLS_PER_REQUEST} tool mỗi lần; {over} tool của server xếp sau đang bị ẩn — lọc bằng enabledTools (/mcp)"
            )
        } else if !self.deferred.is_empty() {
            let used = if self.loaded.is_empty() {
                String::new()
            } else {
                format!(" · {} đã nạp", self.loaded.len())
            };
            format!(
                "{} tool hoãn: model chỉ thấy tên, tự nạp bằng tool_search{used} · đổi trong /config",
                self.deferred.len()
            )
        } else {
            LEGEND.into()
        };
        panel.line(Line::styled(truncate(&about, cells), fg(theme::TX3)));
        panel.list(self.list.draw(cells, rows.saturating_sub(3).min(16)));
        panel
    }
}

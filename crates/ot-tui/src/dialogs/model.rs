//! Choosing a model: favourites, recent ones, then every connected provider's. A model with levels of effort
//! asks for one before anything is saved.

use super::{Flow, Pane, Panel};
use crate::app::{App, Context, set_path};
use crate::notify::Level;
use crate::ui::clock::local;
use crate::ui::editor::Editor;
use crate::ui::key::Key;
use crate::ui::picker::{Item, Picked, Picker};
use crate::ui::theme::{self, fg};
use ot_core::model_prefs::ModelRef;
use ot_llm::catalog::{AddedModel, CatalogStatus};
use ot_llm::effort::{Effort, effort_detail, remember_effort, saved_effort, supported_efforts};
use ot_llm::providers::chat_models;
use ratatui::text::Line;
use std::time::UNIX_EPOCH;

const FAVORITES: &str = "★ Yêu thích";
const RECENT: &str = "Gần đây";

fn window(tokens: Option<f64>) -> String {
    match tokens.unwrap_or(0.0) {
        0.0 => String::new(),
        n if n >= 1e6 => format!("{}M", (n / 1e5).round() / 10.0),
        n => format!("{}k", (n / 1000.0).round()),
    }
}

impl App {
    /// Why a saved model cannot be used now.
    pub fn unusable(&self, model: &ModelRef) -> Option<&'static str> {
        if !self.connected.contains(&model.provider) {
            return Some("provider chưa kết nối");
        }
        let known = self
            .catalog
            .get(&model.provider)
            .is_some_and(|p| p.models.contains_key(&model.model));
        (!known).then_some("không còn trong danh mục")
    }

    /// `keep`: models that stay listed whatever the filters say.
    pub fn model_items(&self, chosen: Option<&ModelRef>, keep: &[ModelRef]) -> Vec<Item<ModelRef>> {
        let info = |m: &ModelRef| self.catalog.get(&m.provider).and_then(|p| p.models.get(&m.model));
        let about = |provider: &str, context: Option<f64>| {
            let window = window(context);
            let gap = if window.is_empty() { "" } else { " · " };
            format!("{}{gap}{window}", self.provider_name(provider))
        };
        let shortcut = |m: &ModelRef, group: &str| {
            let known = info(m);
            let item = Item::new(known.map_or(&m.model, |i| &i.name), m.clone());
            let item = item
                .hint(about(&m.provider, known.and_then(|i| i.limit?.context)))
                .group(group);
            let why = self.unusable(m).map(|w| format!("[{w}]")).unwrap_or_default();
            Item {
                shortcut: true,
                ..item
                    .mark(if Some(m) == chosen { "●" } else { " " })
                    .right(why, theme::TX3)
            }
        };
        let prefs = &self.prefs;
        let mut out: Vec<Item<ModelRef>> = prefs.favorite.iter().map(|m| shortcut(m, FAVORITES)).collect();
        let recent = prefs
            .recent
            .iter()
            .filter(|m| !prefs.favorite.contains(m) && self.unusable(m).is_none());
        out.extend(recent.map(|m| shortcut(m, RECENT)));
        let mut providers: Vec<&String> = self.connected.iter().collect();
        let own = chosen.map(|c| &c.provider);
        providers.sort_by(|a, b| {
            (Some(*b) == own)
                .cmp(&(Some(*a) == own))
                .then_with(|| ot_base::js::locale_compare(&self.provider_name(a), &self.provider_name(b)))
        });
        for id in providers {
            let Some(provider) = self.catalog.get(id) else {
                continue;
            };
            let keep: Vec<&str> = keep
                .iter()
                .chain(chosen)
                .chain(&prefs.favorite)
                .chain(&prefs.recent)
                .filter(|m| m.provider == *id)
                .map(|m| m.model.as_str())
                .collect();
            out.extend(chat_models(provider, &keep).into_iter().map(|m| {
                let value = ModelRef {
                    provider: id.clone(),
                    model: m.id.clone(),
                };
                let (mark, color) = if Some(&value) == chosen {
                    ("●", theme::ACCENT)
                } else if prefs.favorite.contains(&value) {
                    ("★", theme::THAM)
                } else {
                    (" ", theme::TX3)
                };
                Item::new(&m.name, value)
                    .hint(about(id, m.limit.and_then(|l| l.context)))
                    .marked(mark, color)
                    .group(&provider.name)
            }));
        }
        out
    }

    pub fn current_model(&self) -> Option<ModelRef> {
        Some(ModelRef {
            provider: self.provider.clone()?,
            model: self.model.clone()?,
        })
    }

    /// The level saved for a model.
    pub fn effort(&self) -> Option<Effort> {
        saved_effort(self.config.raw(), &self.target()?)
    }

    fn save_prefs(&mut self) {
        if let Err(error) = self.prefs.save(&self.rt.harness.home) {
            self.warn(format!("Không lưu được danh sách model yêu thích: {error}"));
        }
    }

    /// `effort`: only when the user picked one; without it the model keeps the level it has.
    pub fn use_model(&mut self, model: &ModelRef, effort: Option<Option<Effort>>) {
        let target = self.target_of(&model.provider, &model.model);
        let ok = self.update(|config| {
            set_path(config, "provider", Some(model.provider.as_str().into()));
            set_path(config, "model", Some(model.model.as_str().into()));
            if let (Some(effort), Some(target)) = (effort, &target) {
                // Only levels it takes were offered.
                let _ = remember_effort(config, target, effort);
            }
        });
        if !ok {
            return;
        }
        if self.current_model().as_ref() != Some(model) {
            // Another model has nothing of this conversation cached.
            self.context = Context {
                last: None,
                turn: None,
                ..std::mem::take(&mut self.context)
            };
        }
        (self.provider, self.model) = (Some(model.provider.clone()), Some(model.model.clone()));
        self.prefs.use_model(model.clone());
        self.save_prefs();
        let levels = target.is_some_and(|t| !supported_efforts(&t).is_empty());
        let runs = if levels {
            format!(" · effort {}", self.effort().map_or("auto", Effort::as_str))
        } else {
            String::new()
        };
        self.done(format!(
            "Model: {} · {}{runs}",
            self.provider_name(&model.provider),
            model.model
        ));
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Pick {
    Model(ModelRef),
    Manual,
}

enum Step {
    List,
    Effort(ModelRef, Picker<Option<Effort>>, Option<Effort>, bool),
    Manual(Editor, String),
}

pub struct ModelPane {
    list: Picker<Pick>,
    step: Step,
    status: CatalogStatus,
    loading: bool,
    /// What the list was made from.
    seen: (usize, usize, usize),
}

impl ModelPane {
    pub fn open(app: &mut App, filter: &str) {
        let mut list = Picker::new(Vec::new()).placeholder("gõ tên model hoặc provider để lọc…");
        list.jumps = true;
        list.paste(filter);
        let mut pane = Self {
            list,
            step: Step::List,
            status: app.rt.harness.catalog.status(),
            loading: false,
            seen: (0, 0, 0),
        };
        pane.refresh(app);
        app.open(pane);
        Self::reload(app, false);
    }

    /// On opening only when the copy is old; Ctrl+R always.
    fn reload(app: &App, force: bool) {
        let (rt, ui) = (app.rt.clone(), app.ui.clone());
        let slow = ui.clone();
        tokio::spawn(async move {
            let work = rt.harness.catalog.refresh(force);
            tokio::pin!(work);
            // Most of the time nothing is downloaded: "đang tải" only once it takes a moment.
            let wait = tokio::time::sleep(std::time::Duration::from_millis(if force { 0 } else { 150 }));
            let result = tokio::select! {
                done = &mut work => done,
                () = wait => {
                    slow.tell(|app| if let Some(pane) = app.pane_as::<Self>() { pane.loading = true; });
                    work.await
                }
            };
            ui.tell(move |app| {
                let status = app.rt.harness.catalog.status();
                if let Some(pane) = app.pane_as::<Self>() {
                    (pane.loading, pane.status) = (false, status);
                }
                match result {
                    Err(why) if force => app.warn(format!(
                        "Không tải được danh mục model: {why}. Vẫn dùng bản đang có."
                    )),
                    Err(_) => {}
                    Ok(got) => {
                        app.catalog = got.catalog;
                        let added: Vec<AddedModel> =
                            got.added.into_iter().filter(|a| app.is_listed(a)).collect();
                        if !added.is_empty() {
                            let name = |a: &AddedModel| {
                                app.catalog
                                    .get(&a.provider)
                                    .and_then(|p| p.models.get(&a.model))
                                    .map_or_else(|| a.model.clone(), |m| m.name.clone())
                            };
                            let names: Vec<String> = added.iter().take(3).map(name).collect();
                            let more = if added.len() > 3 {
                                format!(", và {} model khác", added.len() - 3)
                            } else {
                                String::new()
                            };
                            app.say_for(
                                Level::Success,
                                format!(
                                    "Danh mục đã cập nhật: +{} model mới ({}{more})",
                                    added.len(),
                                    names.join(", ")
                                ),
                                6000,
                            );
                        } else if force {
                            app.done(if got.changed {
                                "Đã tải lại danh mục, không có model mới."
                            } else {
                                "Danh mục model đã mới nhất."
                            });
                        }
                    }
                }
            });
        });
    }

    fn catalog_line(&self, now: i64) -> (String, bool) {
        let at = self
            .status
            .fetched_at
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_millis() as i64);
        let at = at.map(|ms| {
            let (at, today) = (local(ms), local(now));
            at.strftime(if at.date() == today.date() {
                "%H:%M"
            } else {
                "%d/%m %H:%M"
            })
            .to_string()
        });
        if self.loading {
            return ("Đang tải danh mục model từ models.dev…".into(), false);
        }
        if let Some(error) = &self.status.last_error {
            let using = at.map(|t| format!(" · đang dùng bản {t}")).unwrap_or_default();
            return (
                format!("Không tải được danh mục ({error}){using} · ctrl+r thử lại"),
                true,
            );
        }
        let when = at.map(|t| format!(" · cập nhật {t}")).unwrap_or_default();
        (format!("Danh mục models.dev{when} · ctrl+r tải lại"), false)
    }

    fn choose(&mut self, app: &mut App, model: ModelRef) -> Flow {
        // A name typed by hand may be newer than the catalog.
        let typed = matches!(self.step, Step::Manual(..));
        if let Some(why) = app.unusable(&model).filter(|_| !typed) {
            let reload = if why.starts_with("không còn") {
                " ctrl+r để tải lại danh mục,"
            } else {
                ""
            };
            app.fail(format!(
                "Không dùng được {}: {why}.{reload} ctrl+f để bỏ khỏi yêu thích.",
                model.model
            ));
            return Flow::Stay;
        }
        let target = app.target_of(&model.provider, &model.model);
        if let Some(target) = target
            .filter(|t| app.config.flag("ui.askEffort") != Some(false) && supported_efforts(t).len() > 1)
        {
            let saved = saved_effort(app.config.raw(), &target);
            let item = |level: Option<Effort>| {
                let mut hint = Vec::new();
                if level == saved {
                    hint.push("đã lưu cho model này");
                }
                match level {
                    None => hint.push("để provider tự chọn"),
                    Some(Effort::Off) => hint.push("tắt suy luận"),
                    Some(Effort::Xhigh | Effort::Max) => hint.push("tốn quota nhanh hơn"),
                    _ => {}
                }
                let right = level.map_or_else(
                    || "mặc định của model".into(),
                    |l| effort_detail(&target, l).unwrap_or_default(),
                );
                Item::new(level.map_or("auto", Effort::as_str), level)
                    .hint(hint.join(" · "))
                    .mark(level.map_or(" ", Effort::symbol))
                    .right(right, theme::TX3)
            };
            let mut levels = Picker::new(
                std::iter::once(None)
                    .chain(supported_efforts(&target).into_iter().map(Some))
                    .map(item)
                    .collect(),
            );
            levels.select(|l| *l == saved);
            self.step = Step::Effort(model, levels, saved, false);
            return Flow::Stay;
        }
        app.use_model(&model, None);
        Flow::Close
    }

    /// "provider/model-id", or a model of the current provider.
    fn manual(app: &App, text: &str) -> Result<ModelRef, String> {
        let text = text.trim();
        if text.is_empty() {
            return Err("Nhập model id.".into());
        }
        let known = text
            .split_once('/')
            .filter(|(p, _)| app.connected.iter().any(|c| c == p.trim()));
        let (provider, model) = match known {
            Some((provider, model)) => (Some(provider.trim().to_owned()), model.trim()),
            None => (app.provider.clone(), text),
        };
        if model.is_empty() || model.starts_with('/') || model.ends_with('/') {
            let after = known
                .map(|(p, _)| format!(" sau \"{}/\"", p.trim()))
                .unwrap_or_default();
            return Err(format!("Thiếu model id{after}. Dạng provider/model-id."));
        }
        let provider = provider.ok_or_else(|| {
            let head = text.split('/').next().unwrap_or(text);
            format!(
                "Provider \"{head}\" chưa kết nối. Gõ /connect trước, hoặc dùng {}.",
                app.connected.join(", ")
            )
        })?;
        Ok(ModelRef {
            provider,
            model: model.to_owned(),
        })
    }
}

impl App {
    /// Whether /model lists a model of a new catalog.
    fn is_listed(&self, added: &AddedModel) -> bool {
        self.connected.contains(&added.provider)
            && self
                .catalog
                .get(&added.provider)
                .is_some_and(|p| chat_models(p, &[]).iter().any(|m| m.id == added.model))
    }
}

impl Pane for ModelPane {
    fn refresh(&mut self, app: &App) {
        let seen = (
            std::sync::Arc::as_ptr(&app.catalog) as usize,
            app.connected.len(),
            app.prefs.favorite.len() + 1,
        );
        if seen != self.seen {
            self.seen = seen;
            let mut items: Vec<Item<Pick>> = app
                .model_items(app.current_model().as_ref(), &[])
                .into_iter()
                .map(|i| Item {
                    label: i.label,
                    hint: i.hint,
                    mark: i.mark,
                    mark_color: i.mark_color,
                    right: i.right,
                    right_color: i.right_color,
                    group: i.group,
                    shortcut: i.shortcut,
                    value: Pick::Model(i.value),
                })
                .collect();
            items.push(Item::new("+ Nhập model id thủ công", Pick::Manual).group("Khác"));
            self.list.set(items);
        }
    }

    fn key(&mut self, app: &mut App, key: &Key) -> Flow {
        match &mut self.step {
            Step::Effort(model, levels, saved, moved) => {
                if key.is("esc") {
                    self.step = Step::List;
                    return Flow::Stay;
                }
                match levels.key(key) {
                    Picked::Chosen(level) => {
                        // Enter on what is saved already saves nothing.
                        let effort = (*moved || level != *saved).then_some(level);
                        let model = model.clone();
                        app.use_model(&model, effort);
                        return Flow::Close;
                    }
                    Picked::Moved => *moved = true,
                    Picked::No => {}
                }
                Flow::Stay
            }
            Step::Manual(text, error) => {
                match key.name.as_str() {
                    "esc" => self.step = Step::List,
                    "enter" => match Self::manual(app, text.text()) {
                        Ok(model) => return self.choose(app, model),
                        Err(why) => *error = why,
                    },
                    _ => {
                        text.key(key);
                    }
                }
                Flow::Stay
            }
            Step::List => {
                match key.name.as_str() {
                    "esc" => return Flow::Close,
                    "ctrl+r" => {
                        if !self.loading {
                            self.loading = true;
                            Self::reload(app, true);
                        }
                        return Flow::Stay;
                    }
                    "ctrl+f" => {
                        if let Some(Pick::Model(model)) = self.list.current().cloned() {
                            let on = !app.prefs.favorite.contains(&model);
                            app.prefs.toggle_favorite(model.clone());
                            app.save_prefs();
                            app.done(if on {
                                format!("Đã thêm {} vào yêu thích", model.model)
                            } else {
                                format!("Đã bỏ {} khỏi yêu thích", model.model)
                            });
                            self.seen = (0, 0, 0);
                        }
                        return Flow::Stay;
                    }
                    _ => {}
                }
                match self.list.key(key) {
                    Picked::Chosen(Pick::Model(model)) => self.choose(app, model),
                    Picked::Chosen(Pick::Manual) => {
                        self.step = Step::Manual(Editor::line(""), String::new());
                        Flow::Stay
                    }
                    _ => Flow::Stay,
                }
            }
        }
    }

    fn paste(&mut self, _app: &mut App, text: &str) {
        match &mut self.step {
            Step::List => self.list.paste(text),
            Step::Manual(editor, _) => editor.insert(text),
            Step::Effort(..) => {}
        }
    }

    fn draw(&self, app: &App, (cells, rows): (usize, usize)) -> Panel {
        if app.connected.is_empty() {
            let mut panel = Panel::new("Chọn model", "esc đóng");
            panel.line(Line::styled(
                "Chưa kết nối provider nào. Gõ /connect trước.",
                fg(theme::THAM),
            ));
            return panel;
        }
        match &self.step {
            Step::List => {
                let mut panel = Panel::new(
                    format!("Chọn model · {} provider", app.connected.len()),
                    "ctrl+f yêu thích · ←/→ nhảy nhóm · enter chọn · esc đóng",
                );
                panel.list(self.list.draw(cells, rows.saturating_sub(4).min(16)));
                let (text, bad) = self.catalog_line(app.now());
                panel.foot =
                    crate::ui::text::paragraph(&text, cells, fg(if bad { theme::THAM } else { theme::TX3 }));
                panel
            }
            Step::Effort(model, levels, ..) => {
                let mut panel = Panel::new(
                    format!("Effort cho {}", model.model),
                    "enter lưu model + effort · esc quay lại",
                );
                panel.list(levels.draw(cells, rows.saturating_sub(6).min(8)));
                let text = "Effort cao: model nghĩ lâu hơn, trả lời chậm hơn, tốn token/quota hơn. Đổi sau bằng /effort hoặc ctrl+t; tắt bước này trong /config.";
                panel.foot = crate::ui::text::paragraph(text, cells, fg(theme::TX3));
                panel
            }
            Step::Manual(text, error) => {
                let mut panel = Panel::new("Nhập model id", "enter lưu · esc quay lại");
                panel.line(Line::styled(
                    format!("Dạng provider/model, ví dụ {}/<model-id>", app.connected[0]),
                    fg(theme::TX3),
                ));
                super::field(&mut panel, text, cells, "provider/model-id");
                if !error.is_empty() {
                    panel.text(error, cells, fg(theme::GIAM));
                }
                panel
            }
        }
    }
}

/// "◐ medium".
pub fn effort_text(effort: Option<Effort>, unset: &str) -> String {
    effort.map_or_else(|| unset.to_owned(), |e| format!("{} {}", e.symbol(), e.as_str()))
}

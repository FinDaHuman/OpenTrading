//! Settings that apply at once.

use super::effort::EffortPane;
use super::memory::settings_items;
use super::{Flow, Pane, Panel, field};
use crate::app::App;
use crate::ui::editor::Editor;
use crate::ui::key::Key;
use crate::ui::picker::{Item, Picked, Picker};
use crate::ui::theme::{self, fg};
use ot_core::compact::{
    DEFAULT_COMPACT_PERCENT, IDLE_COMPACT_CHOICES, MIN_COMPACT_WINDOW, clamp_percent, idle_compact_settings,
};
use ot_core::model_prefs::ModelRef;
use ot_core::permission::mode::Mode;
use ot_core::subagents::pick::AUTO;
use ot_core::subagents::result::short_tokens;
use ot_llm::retry::group_digits;
use ratatui::text::Line;
use serde_json::{Value, json};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Setting {
    Memory,
    ToolSearch,
    AutoCompact,
    IdleCompact,
    CompactLevel,
    MaxSteps,
    Effort,
    AskEffort,
    Thinking,
    ToolCalls,
    MaxAgents,
    AgentModel,
    WebModel,
    HostedSearch,
    DefaultMode,
    AutoModel,
    Notify,
    Scratch,
    Scroll,
    Tips,
    Updates,
}

#[derive(Clone, Debug, PartialEq)]
enum Choice {
    Session,
    Auto,
    Model(ModelRef),
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Level {
    Percent(f64),
    Cap,
    Uncap,
}

enum View {
    List,
    Memory(Picker<super::memory::Setting>),
    Models(Setting, Picker<Choice>),
    Levels(Picker<Level>),
    /// The setting, what is typed, and what is wrong with it.
    Number(Setting, Editor, String),
}

pub struct ConfigPane {
    list: Picker<Setting>,
    view: View,
}

/// Rows per notch of the wheel, from the settings: a number, or faster the faster it spins.
pub fn scroll_of(app: &App) -> (f64, bool) {
    let speed = app
        .config
        .number("ui.scrollSpeed")
        .filter(|s| *s > 0.0)
        .map_or(5.0, |s| s.min(50.0));
    (speed, app.config.flag("ui.scrollAcceleration") == Some(true))
}

fn model_path(setting: Setting) -> &'static str {
    match setting {
        Setting::AgentModel => "subagents",
        Setting::WebModel => "webModel",
        _ => "autoMode.model",
    }
}

fn chosen(app: &App, setting: Setting) -> Option<ModelRef> {
    let path = model_path(setting);
    let model = app.config.str(&format!("{path}.model"))?.to_owned();
    let provider = app
        .config
        .str(&format!("{path}.provider"))
        .or(app.provider.as_deref())
        .unwrap_or_default()
        .to_owned();
    Some(ModelRef { provider, model })
}

/// The last call of the web's own model, when it was slow and that model still is the one in use.
fn slow_web(app: &App) -> Option<(u64, Option<String>)> {
    let last = app.rt.web.last_model_call()?;
    let now = chosen(app, Setting::WebModel).or_else(|| app.current_model())?;
    let seconds = last.took.as_secs();
    if seconds <= 30 || (last.provider, last.model) != (now.provider.clone(), now.model.clone()) {
        return None;
    }
    // Names end in their version: the last one is the newest.
    let lite = |i: &Item<ModelRef>| {
        i.value.provider == now.provider && i.value.model.contains("flash-lite") && i.right.is_empty()
    };
    let faster = app
        .model_items(None, &[])
        .into_iter()
        .rfind(lite)
        .filter(|_| now.provider == "google" && !now.model.contains("flash-lite"));
    Some((seconds, faster.map(|f| f.label)))
}

impl ConfigPane {
    pub fn new(app: &App) -> Self {
        let mut pane = Self {
            list: Picker::new(Vec::new()),
            view: View::List,
        };
        pane.refresh(app);
        pane
    }

    fn models(app: &App, setting: Setting) -> Picker<Choice> {
        let now = chosen(app, setting);
        let on = |yes: bool| if yes { "●" } else { " " };
        let mut items =
            vec![Item::new("Theo model của phiên (mặc định)", Choice::Session).mark(on(now.is_none()))];
        if setting == Setting::AgentModel {
            let auto = now.as_ref().is_some_and(|m| m.model == AUTO);
            items.push(
                Item::new("Tự động (chọn model lite rẻ)", Choice::Auto)
                    .hint("tìm model nhỏ, gọi được tool từ các provider đã kết nối")
                    .mark(on(auto)),
            );
        }
        let keep: Vec<ModelRef> = [Setting::AgentModel, Setting::WebModel, Setting::AutoModel]
            .into_iter()
            .filter_map(|s| chosen(app, s))
            .collect();
        items.extend(app.model_items(now.as_ref(), &keep).into_iter().map(|i| Item {
            label: i.label,
            hint: i.hint,
            mark: i.mark,
            mark_color: i.mark_color,
            right: i.right,
            right_color: i.right_color,
            group: i.group,
            shortcut: i.shortcut,
            value: Choice::Model(i.value),
        }));
        let mut picker = Picker::new(items).placeholder("gõ tên model để lọc…");
        picker.jumps = true;
        picker
    }

    fn levels(app: &App) -> Picker<Level> {
        let now = clamp_percent(app.config.number("autoCompactPercent"));
        let cap = app.config.number("compactWindow");
        let on = |yes: bool| if yes { "●" } else { " " };
        let mut items: Vec<Item<Level>> = [95.0, 90.0, 80.0, 70.0]
            .into_iter()
            .map(|p| {
                Item::new(
                    format!(
                        "{p}%{}",
                        if p == DEFAULT_COMPACT_PERCENT {
                            " (mặc định)"
                        } else {
                            ""
                        }
                    ),
                    Level::Percent(p),
                )
                .mark(on(p == now))
            })
            .collect();
        let hint = cap.map_or_else(
            || "vd. 200000 cho Gemini gói miễn phí".into(),
            |c| format!("hiện tại {}", group_digits(c)),
        );
        items.push(
            Item::new("Trần theo token…", Level::Cap)
                .hint(hint)
                .mark(on(cap.is_some())),
        );
        if cap.is_some() {
            items.push(Item::new("Bỏ trần token", Level::Uncap).hint("dùng hết cửa sổ của model"));
        }
        Picker::new(items)
    }

    fn change(&mut self, app: &mut App, setting: Setting) -> Flow {
        let flip = |app: &mut App, path: &str, default: bool| {
            let now = app.config.flag(path).unwrap_or(default);
            app.save(path, Some(Value::Bool(!now)));
        };
        let next = |now: Option<&str>, order: [&'static str; 3]| {
            let at = order.iter().position(|o| Some(*o) == now).unwrap_or(0);
            order[(at + 1) % 3]
        };
        match setting {
            Setting::Memory => self.view = View::Memory(Picker::new(settings_items(app))),
            Setting::ToolSearch => {
                let to = next(app.config.str("toolSearch"), ["auto", "on", "off"]);
                app.save("toolSearch", Some(to.into()));
            }
            Setting::AutoCompact => {
                let to = if app.compacts_itself() { "off" } else { "auto" };
                app.save("autoCompact", Some(to.into()));
            }
            Setting::IdleCompact => {
                let now = idle_compact_settings(&app.config).0;
                let at = IDLE_COMPACT_CHOICES.iter().position(|c| *c == now).unwrap_or(3);
                app.save(
                    "idleCompact.minutes",
                    Some(json!(IDLE_COMPACT_CHOICES[(at + 1) % 4] as u64)),
                );
            }
            Setting::CompactLevel => self.view = View::Levels(Self::levels(app)),
            Setting::MaxSteps | Setting::MaxAgents => {
                self.view = View::Number(setting, Editor::line(""), String::new())
            }
            Setting::Effort => {
                app.open(EffortPane::default());
                return Flow::Close;
            }
            Setting::AskEffort => flip(app, "ui.askEffort", true),
            Setting::Thinking => {
                let to = next(app.config.str("ui.thinking"), ["collapsed", "full", "hidden"]);
                app.chat.keep_place();
                app.save("ui.thinking", Some(to.into()));
            }
            Setting::ToolCalls => {
                let to = if app.config.str("ui.toolCalls") == Some("grouped") {
                    "full"
                } else {
                    "grouped"
                };
                app.chat.keep_place();
                app.save("ui.toolCalls", Some(to.into()));
            }
            Setting::AgentModel | Setting::WebModel | Setting::AutoModel => {
                self.view = View::Models(setting, Self::models(app, setting))
            }
            Setting::HostedSearch => flip(app, "webSearchHostedMcp", false),
            Setting::DefaultMode => {
                // ▸▸▸ is never a default: only --yolo starts it.
                let to = next(
                    app.config.str("permissions.defaultMode"),
                    ["read-only", "ask", "auto"],
                );
                app.save("permissions.defaultMode", Some(to.into()));
            }
            Setting::Notify => flip(app, "ui.terminalNotify", true),
            Setting::Scratch => {
                flip(app, "scratchpad.enabled", true);
                if let Some(pad) = &app.rt.workspace.scratch {
                    pad.enable(app.config.flag("scratchpad.enabled") != Some(false));
                }
            }
            Setting::Scroll => {
                let (speed, fast) = scroll_of(app);
                let (speed, fast) = match [3.0, 5.0, 8.0].into_iter().find(|s| *s > speed) {
                    _ if fast => (3.0, false),
                    Some(more) => (more, false),
                    None => (speed, true),
                };
                app.save("ui.scrollSpeed", Some(json!(speed as u64)));
                app.save("ui.scrollAcceleration", Some(fast.into()));
            }
            Setting::Tips => flip(app, "ui.tips", true),
            Setting::Updates => flip(app, "update.check", true),
        }
        Flow::Stay
    }

    fn number(app: &mut App, setting: Setting, text: &str) -> Result<(), String> {
        let text = text.trim();
        match setting {
            Setting::MaxSteps => {
                let n = text
                    .parse::<u32>()
                    .ok()
                    .filter(|n| (2..=50).contains(n))
                    .ok_or("Nhập một số nguyên từ 2 đến 50.")?;
                app.save("maxSteps", Some(n.into()));
            }
            Setting::MaxAgents => {
                let n = text
                    .parse::<u32>()
                    .ok()
                    .filter(|n| *n >= 1)
                    .ok_or("Nhập một số nguyên từ 1 trở lên.")?;
                app.save("subagents.maxConcurrent", Some(n.into()));
                app.rt.subagents.set_max(n as usize);
            }
            _ => {
                let digits: String = text
                    .chars()
                    .filter(|c| !matches!(c, '.' | ',' | '_' | ' '))
                    .collect();
                if digits.is_empty() {
                    app.save("compactWindow", None);
                    return Ok(());
                }
                let n = digits
                    .parse::<u64>()
                    .ok()
                    .filter(|n| *n as f64 >= MIN_COMPACT_WINDOW);
                let n = n.ok_or_else(|| {
                    format!(
                        "Nhập số token từ {} trở lên, hoặc để trống để bỏ trần.",
                        group_digits(MIN_COMPACT_WINDOW)
                    )
                })?;
                app.save("compactWindow", Some(n.into()));
            }
        }
        Ok(())
    }

    fn save_model(app: &mut App, setting: Setting, choice: Choice) -> bool {
        if let Choice::Model(model) = &choice
            && let Some(why) = app.unusable(model)
        {
            app.fail(format!("Không dùng được {}: {why}.", model.model));
            return false;
        }
        let path = model_path(setting);
        let (provider, model) = match choice {
            Choice::Session => (None, None),
            Choice::Auto => (None, Some(AUTO.into())),
            Choice::Model(m) => (Some(m.provider.into()), Some(m.model.into())),
        };
        app.update(|config| {
            if model.is_none() && setting != Setting::AgentModel {
                crate::app::set_path(config, path, None);
                return;
            }
            crate::app::set_path(config, &format!("{path}.provider"), provider);
            crate::app::set_path(config, &format!("{path}.model"), model);
        })
    }
}

fn items(app: &App) -> Vec<Item<Setting>> {
    let flag = |path: &str, default: bool| app.config.flag(path).unwrap_or(default);
    let model = |setting: Setting| {
        chosen(app, setting).map(|m| format!("{} · {}", app.provider_name(&m.provider), m.model))
    };
    let item =
        |label: &str, setting: Setting, on: bool, hint: String| Item::new(label, setting).hint(hint).on(on);
    let either = |on: bool, yes: &str, no: &str| if on { yes.to_owned() } else { no.to_owned() };
    let memory = app.rt.memory();
    let compacts = app.compacts_itself();
    let at = app.limits().map_or_else(
        || "nén gần đầy cửa sổ của model".into(),
        |l| {
            format!(
                "nén ở ~{} / {}",
                short_tokens(l.threshold as u64),
                short_tokens(l.window as u64)
            )
        },
    );
    let (idle, idle_tokens) = idle_compact_settings(&app.config);
    let percent = clamp_percent(app.config.number("autoCompactPercent"));
    let cap = app.config.number("compactWindow").map_or_else(
        || " · hết cửa sổ của model".into(),
        |c| format!(" · trần {} token", short_tokens(c as u64)),
    );
    let steps = app.config.number("maxSteps").unwrap_or(25.0);
    let search = app.config.str("toolSearch").unwrap_or("auto");
    let mode = app
        .config
        .str("permissions.defaultMode")
        .and_then(Mode::parse)
        .unwrap_or(Mode::ReadOnly);
    let effort = |path: &str, unset: &str| app.config.str(path).unwrap_or(unset).to_owned();
    let agents = match chosen(app, Setting::AgentModel) {
        Some(m) if m.model == AUTO => Some("Tự động (chọn model lite rẻ)".into()),
        _ => model(Setting::AgentModel),
    };
    let slow = slow_web(app)
        .map(|(s, _)| format!("Chậm ({s} giây) · "))
        .unwrap_or_default();
    let (speed, fast) = scroll_of(app);
    let grouped = app.config.str("ui.toolCalls") == Some("grouped");
    let thinking = app.config.str("ui.thinking").unwrap_or("collapsed");
    vec![
        item(
            "Memory",
            Setting::Memory,
            memory.is_some(),
            match &memory {
                Some(m) if m.problem().is_some() => "Sổ ghi nhớ · chưa mở được, enter để xem".into(),
                Some(_) => "Sổ ghi nhớ · memory.db".into(),
                None => "Tắt · enter để chọn".into(),
            },
        ),
        item(
            "Tìm tool",
            Setting::ToolSearch,
            search != "off",
            match search {
                "on" => "Luôn hoãn tool (MCP và tool có sẵn) · model nạp bằng tool_search",
                "off" => "Tắt · gửi mọi tool (tối đa 128)",
                _ => "Tự động · hoãn tool khi > 40 tool hoặc > 10% context; model nạp bằng tool_search",
            }
            .into(),
        ),
        item(
            "Tự nén hội thoại",
            Setting::AutoCompact,
            compacts,
            if compacts {
                format!("Tự động · {at}: dọn kết quả tool cũ, rồi tóm tắt nếu cần (1 request)")
            } else {
                "Tắt · chỉ nén khi gõ /compact".into()
            },
        ),
        item(
            "Tự nén khi rảnh",
            Setting::IdleCompact,
            compacts && idle > 0.0,
            if compacts && idle > 0.0 {
                format!(
                    "Sau {idle} phút không dùng, hội thoại từ {} token được tóm tắt (1 request) · enter để đổi",
                    short_tokens(idle_tokens as u64)
                )
            } else {
                "Tắt".into()
            },
        ),
        item(
            "Ngưỡng tự nén",
            Setting::CompactLevel,
            true,
            format!("{percent}%{cap} · enter để đổi"),
        ),
        item(
            "Số bước mỗi lượt",
            Setting::MaxSteps,
            true,
            format!("{steps} bước gọi model · enter để đổi"),
        ),
        item(
            "Effort",
            Setting::Effort,
            app.effort().is_some(),
            format!(
                "phiên {} · subagent {} · ultradesk {} · enter mở /effort (ctrl+t đổi nhanh)",
                app.effort().map_or("auto", ot_llm::effort::Effort::as_str),
                effort("subagents.effort", "theo model"),
                effort("desk.effort", "như subagent")
            ),
        ),
        item(
            "Hỏi effort khi chọn model",
            Setting::AskEffort,
            flag("ui.askEffort", true),
            either(
                flag("ui.askEffort", true),
                "Bật · /model hỏi effort sau khi chọn model có nhiều mức",
                "Tắt · /model đổi model ngay, giữ effort · enter để bật",
            ),
        ),
        item(
            "Hiện suy luận",
            Setting::Thinking,
            thinking != "hidden",
            match thinking {
                "full" => "Đầy đủ · luôn in toàn bộ phần suy luận · enter để đổi",
                "hidden" => "Ẩn · model vẫn suy luận theo effort · enter để đổi",
                _ => "Thu gọn · một dòng mỗi lần, ctrl+o hoặc bấm chuột để xem · enter để đổi",
            }
            .into(),
        ),
        item(
            "Hiện tool calls",
            Setting::ToolCalls,
            !grouped,
            either(
                !grouped,
                "Từng tool một dòng, kèm kết quả · enter để gộp",
                "Gộp · một dòng mỗi nhóm; tool lỗi hoặc chờ bạn vẫn hiện riêng · enter để hiện đủ",
            ),
        ),
        item(
            "Subagent chạy song song",
            Setting::MaxAgents,
            true,
            format!(
                "{} cùng lúc (cả chạy nền) · vượt thì xếp hàng · enter để đổi",
                app.max_agents()
            ),
        ),
        item(
            "Model cho subagent",
            Setting::AgentModel,
            agents.is_some(),
            agents.unwrap_or_else(|| "Theo model của phiên · enter để chọn model khác (vd. rẻ hơn)".into()),
        ),
        item(
            "Model cho tìm kiếm / đọc web",
            Setting::WebModel,
            model(Setting::WebModel).is_some(),
            format!(
                "{slow}{}",
                model(Setting::WebModel)
                    .unwrap_or_else(|| "Mặc định: model của phiên · enter để chọn model rẻ hơn".into())
            ),
        ),
        item(
            "Tìm web qua Exa / Parallel MCP",
            Setting::HostedSearch,
            flag("webSearchHostedMcp", false),
            either(
                flag("webSearchHostedMcp", false),
                "Bật · câu tìm kiếm có thể gửi tới Exa hoặc Parallel · enter để tắt",
                "Tắt · bật để gửi câu tìm kiếm tới Exa hoặc Parallel khi cần nguồn dự phòng",
            ),
        ),
        item(
            "Chế độ quyền khi mở",
            Setting::DefaultMode,
            true,
            format!("{} · enter để đổi (trong phiên: shift+tab)", mode.label()),
        ),
        item(
            "Model duyệt auto mode",
            Setting::AutoModel,
            model(Setting::AutoModel).is_some(),
            model(Setting::AutoModel).unwrap_or_else(|| "Mặc định: model của phiên · enter để chọn".into()),
        ),
        item(
            "Báo khi xong / cần duyệt",
            Setting::Notify,
            flag("ui.terminalNotify", true),
            either(
                flag("ui.terminalNotify", true),
                "Bật · thông báo khi bạn đang ở cửa sổ khác; vòng tiến trình trên tab Windows Terminal",
                "Tắt · enter để bật",
            ),
        ),
        item(
            "Thư mục tạm của phiên",
            Setting::Scratch,
            flag("scratchpad.enabled", true),
            if flag("scratchpad.enabled", true) {
                let dir = app
                    .rt
                    .workspace
                    .scratch
                    .as_ref()
                    .map(|p| p.project.display().to_string())
                    .unwrap_or_default();
                format!("Bật · agent ghi file tạm vào đây không cần hỏi (trừ chỉ-đọc): {dir}")
            } else {
                "Tắt · enter để bật".into()
            },
        ),
        item(
            "Tốc độ lăn chuột",
            Setting::Scroll,
            true,
            if fast {
                "Tăng tốc khi lăn nhanh · enter để đổi (3 → 5 → 8 → tăng tốc)".into()
            } else {
                format!("{speed} dòng mỗi nấc lăn · enter để đổi (3 → 5 → 8 → tăng tốc)")
            },
        ),
        item(
            "Mẹo khi chờ",
            Setting::Tips,
            flag("ui.tips", true),
            either(
                flag("ui.tips", true),
                "Bật · một mẹo dưới dòng đang làm khi lượt chạy lâu",
                "Tắt · enter để bật",
            ),
        ),
        item(
            "Báo bản mới",
            Setting::Updates,
            flag("update.check", true),
            either(
                flag("update.check", true),
                "Bật · khi mở, tối đa 1 lần/ngày, báo có bản mới để chạy ot update",
                "Tắt · enter để bật (vẫn cập nhật được bằng ot update)",
            ),
        ),
    ]
}

impl Pane for ConfigPane {
    fn refresh(&mut self, app: &App) {
        self.list.set(items(app));
        if let View::Memory(picker) = &mut self.view {
            picker.set(settings_items(app));
        }
    }

    fn key(&mut self, app: &mut App, key: &Key) -> Flow {
        if key.is("esc") {
            if matches!(self.view, View::List) {
                return Flow::Close;
            }
            self.view = View::List;
            return Flow::Stay;
        }
        match &mut self.view {
            View::List => {
                if let Picked::Chosen(setting) = self.list.key(key) {
                    return self.change(app, setting);
                }
            }
            View::Memory(picker) => {
                if let Picked::Chosen(setting) = picker.key(key) {
                    super::memory::change(app, setting);
                }
            }
            View::Models(setting, picker) => {
                let setting = *setting;
                if let Picked::Chosen(choice) = picker.key(key)
                    && Self::save_model(app, setting, choice)
                {
                    self.view = View::List;
                }
            }
            View::Levels(picker) => match picker.key(key) {
                Picked::Chosen(Level::Cap) => {
                    self.view = View::Number(Setting::CompactLevel, Editor::line(""), String::new())
                }
                Picked::Chosen(level) => {
                    match level {
                        Level::Percent(p) => app.save("autoCompactPercent", Some(json!(p as u64))),
                        _ => app.save("compactWindow", None),
                    };
                    self.view = View::List;
                }
                _ => {}
            },
            View::Number(setting, text, error) => {
                if key.is("enter") {
                    match Self::number(app, *setting, text.text()) {
                        Ok(()) => self.view = View::List,
                        Err(why) => *error = why,
                    }
                } else {
                    text.key(key);
                }
            }
        }
        Flow::Stay
    }

    fn paste(&mut self, _app: &mut App, text: &str) {
        match &mut self.view {
            View::List => self.list.paste(text),
            View::Models(_, picker) => picker.paste(text),
            View::Number(_, editor, _) => editor.insert(text),
            _ => {}
        }
    }

    fn draw(&self, app: &App, (cells, rows): (usize, usize)) -> Panel {
        let small = fg(theme::TX3);
        match &self.view {
            View::List => {
                let mut panel = Panel::new("Cài đặt", "enter đổi · esc đóng");
                panel.list(self.list.draw(cells, rows.saturating_sub(4).min(22)));
                panel.foot = vec![Line::styled(
                    format!("File cấu hình: {}", app.rt.harness.home.config_file().display()),
                    small,
                )];
                panel
            }
            View::Memory(picker) => {
                super::memory::settings_panel(app, picker, cells, "enter chọn · esc quay lại")
            }
            View::Models(setting, picker) => {
                let (title, text) = match setting {
                    Setting::AgentModel => ("Model cho subagent", "Chỉ model gọi được tool."),
                    Setting::WebModel => (
                        "Model cho tìm kiếm / đọc web",
                        "Dùng cho web_search (tìm kiếm của chính provider: Gemini, Anthropic, OpenAI), web_fetch có prompt và đặt tiêu đề phiên. Model rẻ giúp tiết kiệm quota.",
                    ),
                    _ => (
                        "Model duyệt auto mode",
                        "Ở chế độ ▸▸ tự động, model này duyệt từng lệnh / lần ghi file thay bạn (khoảng 1 request mỗi lần, thêm 1 khi bị nghi ngờ). Model yếu duyệt kém hơn: dễ chặn nhầm hoặc cho qua nhầm.",
                    ),
                };
                let mut panel = Panel::new(title, "enter chọn · ←/→ nhảy nhóm · esc quay lại");
                panel.text(text, cells, small);
                if let Some((seconds, faster)) = slow_web(app).filter(|_| *setting == Setting::WebModel) {
                    let better = faster.map_or_else(
                        || "Có thể chọn model nhanh hơn.".into(),
                        |f| format!("Có thể chọn {f}."),
                    );
                    panel.text(
                        &format!("Lần gọi web gần nhất mất {seconds} giây. {better}"),
                        cells,
                        fg(theme::GIAM),
                    );
                }
                let left = rows.saturating_sub(panel.body.len() + 2).min(14);
                panel.list(picker.draw(cells, left));
                panel
            }
            View::Levels(picker) => {
                let mut panel = Panel::new("Ngưỡng tự nén", "enter chọn · esc quay lại");
                panel.text(
                    "Mặc định dùng hết cửa sổ của model. Tự nén khi context tới % này của (cửa sổ − phần chừa cho câu trả lời). Thấp hơn: rẻ hơn mỗi lượt, nén sớm hơn.",
                    cells,
                    small,
                );
                panel.list(picker.draw(cells, 8));
                panel
            }
            View::Number(setting, text, error) => {
                let (title, about, now) = match setting {
                    Setting::MaxSteps => (
                        "Số bước mỗi lượt",
                        "Số lần model được gọi trong một lượt hỏi (mỗi lần có thể chạy nhiều tool song song), từ 2 đến 50. Bước cuối luôn phải trả lời. Tăng khi câu hỏi nghiên cứu dài bị dừng giữa chừng; mỗi bước là một request tới model.",
                        app.config.number("maxSteps").unwrap_or(25.0),
                    ),
                    Setting::MaxAgents => (
                        "Subagent chạy song song",
                        "Số subagent chạy cùng lúc (cả chạy nền). Vượt quá thì xếp hàng chờ. Gói miễn phí (ví dụ Gemini) giới hạn số request mỗi phút: nên để thấp.",
                        app.max_agents() as f64,
                    ),
                    _ => (
                        "Trần cửa sổ context",
                        "Số token tối đa coi là cửa sổ (thấp hơn cửa sổ của model thì mới có tác dụng); ngưỡng tự nén và ctx % tính theo trần này. Để trống để bỏ trần. Gemini gói miễn phí nhận tối đa 250K token đầu vào mỗi phút: request lớn hơn luôn bị 429, nên đặt khoảng 200000.",
                        app.config.number("compactWindow").unwrap_or(200_000.0),
                    ),
                };
                let mut panel = Panel::new(title, "enter lưu · esc quay lại");
                panel.text(about, cells, small);
                field(&mut panel, text, cells, &now.to_string());
                if !error.is_empty() {
                    panel.text(error, cells, fg(theme::GIAM));
                }
                panel
            }
        }
    }
}

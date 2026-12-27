//! Small cards with a few answers: a held turn, a folder to trust, auto mode, and the warning of --yolo.

use super::{Ask, Flow, Pane, Panel, option};
use crate::app::App;
use crate::ui::clock::ENTER_GRACE;
use crate::ui::key::Key;
use crate::ui::text::width;
use crate::ui::theme::{self, fg};
use ot_core::folder_trust::ProjectExtras;
use ot_core::memory::binding::Sources;
use ot_core::permission::mode::Mode;
use ratatui::style::Color;
use serde_json::Value;
use tokio::sync::oneshot;

type Answer = Box<dyn FnMut(&mut App, usize)>;

pub struct Choice {
    title: String,
    accent: Color,
    text: Vec<(String, Color)>,
    options: Vec<(String, String)>,
    /// What Esc means.
    no: usize,
    at: usize,
    /// Enter before this was meant for the prompt.
    from: i64,
    /// Shift+Tab goes on to the next mode.
    cycles: bool,
    answer: Answer,
}

impl Pane for Choice {
    fn key(&mut self, app: &mut App, key: &Key) -> Flow {
        let count = self.options.len();
        let chosen = match key.name.as_str() {
            "up" => {
                self.at = (self.at + count - 1) % count;
                return Flow::Stay;
            }
            "down" | "tab" => {
                self.at = (self.at + 1) % count;
                return Flow::Stay;
            }
            "shift+tab" | "alt+m" if self.cycles => {
                let gate = &app.rt.permissions;
                gate.set_mode(Mode::Auto.next(true, gate.bypass_available()));
                return Flow::Close;
            }
            "enter" if app.now() >= self.from => self.at,
            "esc" | "ctrl+c" => self.no,
            _ => match key.digit().filter(|d| *d <= count) {
                Some(d) => d - 1,
                None => return Flow::Stay,
            },
        };
        (self.answer)(app, chosen);
        Flow::Close
    }

    /// The user called for most of these, often with half a question in the prompt; none runs a tool.
    fn strict(&self) -> bool {
        false
    }

    fn draw(&self, _app: &App, (cells, _): (usize, usize)) -> Panel {
        let keys = format!(
            "↑↓ chọn · enter xác nhận · 1-{} chọn nhanh · esc {}",
            self.options.len(),
            self.options[self.no].0.to_lowercase()
        );
        let mut panel = Panel::new(&self.title, keys).accent(self.accent);
        for (text, color) in &self.text {
            panel.text(text, cells, fg(*color));
        }
        panel.blank();
        let names = self.options.iter().map(|o| width(&o.0)).max().unwrap_or(0);
        let lines = self.options.iter().enumerate();
        panel.foot = lines
            .map(|(i, (label, hint))| option(i, i == self.at, label, names, hint, self.accent, cells))
            .collect();
        panel
    }
}

fn options(list: &[(&str, &str)]) -> Vec<(String, String)> {
    list.iter()
        .map(|(a, b)| ((*a).to_owned(), (*b).to_owned()))
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hold {
    Retry,
    /// Without the sources that failed, this turn only.
    Waive,
    Cancel,
}

/// A turn held before anything was sent.
pub fn hold(text: &str, failed: Sources, send: oneshot::Sender<Hold>, now: i64) -> Choice {
    let mut send = Some(send);
    Choice {
        title: "Chưa gửi câu hỏi".into(),
        accent: theme::THAM,
        text: text.lines().map(|l| (l.to_owned(), theme::TX)).collect(),
        options: vec![
            ("Thử lại".into(), String::new()),
            (failed.waive_label(), String::new()),
            ("Huỷ".into(), String::new()),
        ],
        no: 2,
        at: 0,
        from: now + ENTER_GRACE,
        cycles: false,
        answer: Box::new(move |_, i| {
            if let Some(send) = send.take() {
                let _ = send.send([Hold::Retry, Hold::Waive, Hold::Cancel][i]);
            }
        }),
    }
}

/// The folder brings skills or agents of its own: until the user says yes only ours and theirs are loaded.
pub fn trust(extras: &ProjectExtras) -> Choice {
    let mut what = Vec::new();
    if extras.skills > 0 {
        what.push(format!("{} skill", extras.skills));
    }
    if extras.agents > 0 {
        what.push(format!("{} agent", extras.agents));
    }
    Choice {
        title: "Thư mục này có skill/agent riêng".into(),
        accent: theme::THAM,
        text: vec![
            (format!("{}: {}", extras.dir.display(), what.join(", ")), theme::TX),
            ("Chúng trở thành chỉ dẫn cho model. Chỉ tin nếu bạn biết nguồn của thư mục này (repo tải về có thể cài chỉ dẫn xấu).".into(), theme::TX2),
        ],
        options: options(&[("Tin cậy và nạp", "lần sau không hỏi lại thư mục này"), ("Bỏ qua", "chỉ dùng skill/agent có sẵn và của bạn")]),
        no: 1,
        at: 0,
        from: 0,
        cycles: false,
        answer: Box::new(|app, i| {
            if i > 0 {
                return;
            }
            // The home folder or a drive's root is trusted for this run only.
            let remember = app.rt.workspace.fallback.is_none();
            match app.rt.trust.trust(&app.rt.cwd, remember) {
                Ok(()) => {
                    app.left_out = None;
                    app.reload();
                    app.done(format!("Đã nạp skill/agent của thư mục {}", app.rt.cwd.display()));
                }
                Err(error) => app.fail(format!("Không lưu được: {error}")),
            }
        }),
    }
}

pub const AUTO_TEXT: [&str; 3] = [
    "Agent làm liên tục, không hỏi từng bước. Mỗi lệnh shell, lần sửa file có sẵn, tool ghi hay trang web mới được một model duyệt trước (khoảng 1 request mỗi lần, thêm 1 khi bị nghi ngờ; đổi model duyệt ở /config).",
    "Đọc file và tạo file mới trong workspace không cần duyệt (vẫn /undo được). File khoá/mật khẩu, cấu hình OpenTrading, ghi ngoài workspace vẫn luôn hỏi bạn.",
    "Model duyệt có thể sai: đừng dùng cho việc nhạy cảm. Bị chặn 3 lần liên tiếp, hoặc model duyệt lỗi/hết quota, thì quay về hỏi bạn.",
];

/// The first switch to ▸▸ asks; until then the gate keeps its mode.
pub fn auto(from: Mode) -> Choice {
    Choice {
        title: "Bật chế độ Tự động?".into(),
        accent: theme::THAM,
        text: AUTO_TEXT.iter().map(|t| ((*t).to_owned(), theme::TX2)).collect(),
        options: vec![
            ("Bật".into(), "cho phiên này".into()),
            (
                "Bật và đặt làm mặc định".into(),
                "các phiên sau mở ở Tự động".into(),
            ),
            (
                "Không, quay lại".into(),
                format!("giữ {}", crate::view::mode_name(from)),
            ),
        ],
        no: 2,
        at: 0,
        from: 0,
        cycles: true,
        answer: Box::new(move |app, i| {
            if i == 2 {
                app.rt
                    .permissions
                    .set_mode(if from == Mode::Auto { Mode::Ask } else { from });
                return;
            }
            app.rt.permissions.set_mode(Mode::Auto);
            let mut ok = app.save("permissions.autoAcknowledged", Some(Value::Bool(true)));
            if i == 1 {
                ok &= app.save("permissions.defaultMode", Some("auto".into()));
                if ok {
                    app.done("Đã bật Tự động và đặt làm mặc định cho các phiên sau");
                }
            }
        }),
    }
}

/// Asked every time: nothing about it is saved, and Enter alone never turns it on.
pub fn yolo() -> Choice {
    let text = [
        "Model sẽ ghi file, chạy lệnh shell và gọi tool ghi (MCP, web) mà KHÔNG hỏi bạn, kể cả trong subagent.",
        "Chỉ dùng trong thư mục hoặc máy ảo có thể khôi phục, không chứa dữ liệu quan trọng.",
        "Vẫn chặn hoặc vẫn hỏi: luật chặn (deny) và luật hỏi (ask) của bạn, file khoá/mật khẩu, thư mục cấu hình (.git, .opentrading, .ssh…), đường mạng và ghi ngoài workspace.",
        "Tiếp tục nghĩa là bạn chịu trách nhiệm về mọi việc model làm trong phiên này.",
    ];
    Choice {
        title: "CẢNH BÁO: OpenTrading đang chạy ở chế độ Bỏ qua quyền (--yolo)".into(),
        accent: theme::GIAM,
        text: text.iter().map(|t| ((*t).to_owned(), theme::TX2)).collect(),
        options: options(&[("Không, thoát", ""), ("Tôi chấp nhận", "")]),
        no: 0,
        at: 0,
        from: 0,
        cycles: false,
        answer: Box::new(|app, i| {
            if i == 0 {
                app.quit();
                return;
            }
            // A waiting question about ▸▸ would put the session back below what was just chosen.
            app.asks.remove(&Ask::Auto);
            app.rt.permissions.set_mode(Mode::Bypass);
        }),
    }
}

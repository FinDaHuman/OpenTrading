//! Every command and key in one list, and the keys at a glance.

use super::{Flow, Pane, Panel};
use crate::app::App;
use crate::ui::key::Key;
use crate::ui::picker::{Item, Picked, Picker};
use crate::ui::text::{pad, truncate, width};
use crate::ui::theme::{self, bold, fg};
use ratatui::text::{Line, Span};

const PASTE: &str = if cfg!(windows) { "alt+v" } else { "ctrl+v" };

const KEYS: [(&str, &str); 19] = [
    ("enter", "gửi tin nhắn · chạy lệnh đang chọn trong danh sách /"),
    (
        "ctrl+j · \\ enter",
        "xuống dòng trong ô nhập (shift+enter nếu terminal hỗ trợ)",
    ),
    ("tab", "điền lệnh đang chọn vào ô nhập (không chạy)"),
    (
        "↑ ↓",
        "chọn trong danh sách / và các bảng · gọi lại prompt và lệnh đã dùng",
    ),
    (
        "ctrl+↑ · ctrl+↓",
        "đến câu hỏi trước · câu hỏi sau trong cuộc trò chuyện",
    ),
    ("ctrl+r", "tìm trong các prompt đã dùng"),
    (
        "shift+← → ↑ ↓",
        "bôi đen chữ trong ô nhập; gõ hoặc backspace để thay / xoá",
    ),
    ("ctrl+z · ctrl+y", "hoàn tác · làm lại trong ô nhập"),
    ("ctrl+s", "cất bản nháp sang một bên · bấm lại để lấy về"),
    (
        "ctrl+g",
        "soạn prompt trong trình soạn thảo ($EDITOR, mặc định Notepad trên Windows)",
    ),
    (
        "enter khi đang trả lời",
        "tin nằm chờ ngay trong cuộc trò chuyện, gửi khi câu trả lời xong · ↑ để sửa · esc dừng thì tin quay về ô nhập",
    ),
    (
        "alt+v · ctrl+v",
        "dán ảnh từ clipboard thành [Image #N] (hoặc kéo thả file ảnh vào) · đoạn dán dài thành [Pasted text #N]",
    ),
    (
        "esc",
        "đóng danh sách / · đóng bảng · dừng câu trả lời đang chạy · bấm 2 lần để xoá ô nhập",
    ),
    (
        "shift+tab · alt+m",
        "đổi chế độ quyền: Chỉ đọc (ghi file hỏi từng lần) ↔ Sửa có hỏi (cho phép được cả thư mục trong phiên)",
    ),
    (
        "ctrl+o",
        "xem từng bước làm việc: tên tool, tham số, kết quả, suy luận (bấm chuột: chỉ mở một dòng)",
    ),
    (
        "ctrl+t",
        "đổi effort phiên chính: auto → các mức model nhận → auto (/effort chỉnh cả subagent, ultradesk)",
    ),
    (
        "kéo chuột",
        "bôi đen để copy (tự copy khi thả chuột); trong ô nhập thì giữ vùng chọn để sửa · giữ shift để dùng chọn chữ của terminal",
    ),
    (
        "ctrl+c",
        "copy phần đang bôi đen · xoá ô nhập / dừng câu trả lời · bấm 2 lần để thoát",
    ),
    ("ctrl+d", "bấm 2 lần khi ô nhập trống để thoát"),
];

pub struct Help(Picker<Option<String>>);

impl Help {
    pub fn new(app: &App) -> Self {
        let commands = app.all_commands().into_iter().map(|c| {
            let aliases: Vec<String> = c.aliases.iter().map(|a| format!("/{a}")).collect();
            let more = if aliases.is_empty() {
                String::new()
            } else {
                format!(" · còn gọi: {}", aliases.join(", "))
            };
            let args = if c.args.is_empty() {
                String::new()
            } else {
                format!(" {}", c.args)
            };
            Item::new(format!("/{}{args}", c.name), Some(c.name))
                .hint(format!("{}{more}", c.about))
                .group("Lệnh")
        });
        let keys = KEYS
            .iter()
            .map(|(key, about)| Item::new(*key, None).hint(*about).group("Phím tắt"));
        Self(Picker::new(commands.chain(keys).collect()))
    }
}

impl Pane for Help {
    fn key(&mut self, app: &mut App, key: &Key) -> Flow {
        if key.is("esc") {
            return Flow::Close;
        }
        if let Picked::Chosen(Some(name)) = self.0.key(key) {
            app.close();
            app.enter(&format!("/{name}"));
            return Flow::Close;
        }
        Flow::Stay
    }

    fn paste(&mut self, _app: &mut App, text: &str) {
        self.0.paste(text);
    }

    fn draw(&self, _app: &App, (cells, rows): (usize, usize)) -> Panel {
        let mut panel = Panel::new("Trợ giúp", "gõ để lọc · ↑↓ chọn · enter chạy lệnh · esc đóng");
        panel.line(Line::styled(
            truncate(
                "OpenTrading · nghiên cứu chứng khoán Việt Nam bằng AI, không đặt lệnh · khuyến nghị có thể sai, bạn tự quyết định",
                cells,
            ),
            fg(theme::TX3),
        ));
        panel.list(self.0.draw(cells, rows.saturating_sub(3).min(18)));
        panel
    }
}

const COLUMNS: [(&str, &[(&str, &str)]); 3] = [
    (
        "Soạn",
        &[
            ("/", "lệnh"),
            ("@", "gắn file"),
            ("↑ ↓", "câu đã hỏi"),
            ("ctrl+r", "tìm câu cũ"),
            ("ctrl+j", "xuống dòng"),
            ("ctrl+g", "soạn trong editor"),
            (PASTE, "dán ảnh"),
            ("ctrl+s", "cất / lấy bản nháp"),
        ],
    ),
    (
        "Khi agent làm",
        &[
            ("esc", "dừng"),
            ("enter", "xếp hàng tin tiếp"),
            ("↓", "quản lý subagent"),
            ("ctrl+o", "xem chi tiết"),
            ("shift+tab", "đổi chế độ quyền"),
            ("ctrl+t", "đổi effort"),
        ],
    ),
    (
        "Khác",
        &[
            ("pgup/dn", "cuộn chat"),
            ("ctrl+end", "cuối chat"),
            ("esc ×2", "xoá ô nhập"),
            ("ctrl+c ×2", "thoát"),
            ("/help", "mọi lệnh"),
            ("/model", "đổi model"),
            ("/config", "cài đặt"),
        ],
    ),
];

/// "?" on an empty prompt. Any key closes it; a letter goes on into the prompt.
pub struct Shortcuts;

impl Pane for Shortcuts {
    fn key(&mut self, app: &mut App, key: &Key) -> Flow {
        if let Some(c) = key.types.filter(|c| *c != '?') {
            app.prompt.editor.insert(&c.to_string());
            app.prompt.changed();
        }
        Flow::Close
    }

    fn draw(&self, _app: &App, (cells, _): (usize, usize)) -> Panel {
        let mut panel = Panel::new("Phím tắt", "phím bất kỳ để đóng").accent(theme::ACCENT);
        let column = cells / 3;
        panel.line(
            COLUMNS
                .iter()
                .map(|(title, _)| Span::styled(pad(title, column), bold(theme::TX2)))
                .collect::<Vec<_>>(),
        );
        for row in 0..8 {
            let mut line = Vec::new();
            for (_, keys) in COLUMNS {
                let names = keys.iter().map(|k| width(k.0)).max().unwrap_or(0);
                match keys.get(row) {
                    Some((key, about)) => {
                        line.push(Span::styled(pad(key, names), bold(theme::ACCENT)));
                        line.push(Span::styled(
                            format!("  {}", pad(about, column.saturating_sub(names + 2))),
                            fg(theme::TX3),
                        ));
                    }
                    None => line.push(Span::raw(" ".repeat(column))),
                }
            }
            panel.line(line);
        }
        panel
    }
}

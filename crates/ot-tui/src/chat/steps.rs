//! What the app did for an answer, as a person would say it: a list while it works, one line once the answer
//! is there. No tool names, arguments or exit codes: ctrl+o shows those.

use super::{Call, CallState, Look};
use crate::ui::Row;
use crate::ui::clock::{spinner, spoken};
use crate::ui::text::{truncate, width};
use crate::ui::theme::{self, bold, fg};
use ot_core::subagents::tools::SPAWN_SUBAGENT;
use ot_core::subagents::{Status, View};
use ot_core::tools::todos::{Todo, TodoStatus, todo_progress};
use ratatui::text::{Line, Span};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum Kind {
    Data,
    Math,
    Read,
    Search,
    Page,
    Write,
    Chart,
    Agent,
    /// Finding tools, planning: worth a row while it runs, not a word in the end.
    /// Changes something, or may.
    Other,
    Quiet,
}

/// What the data server's tools are about, by a part of their names; the first that fits.
const ABOUT: &[(&str, &str)] = &[
    ("financial_ratio", "chỉ số tài chính"),
    ("fundamental", "chỉ số tài chính"),
    ("indicator", "chỉ số tài chính"),
    ("financial", "báo cáo tài chính"),
    ("valuation", "định giá"),
    ("overview_trading", "định giá và giao dịch"),
    ("news", "tin tức"),
    ("fireant", "tin tức"),
    ("sentiment", "tâm lý thị trường"),
    ("fear_greed", "tâm lý thị trường"),
    ("calendar", "lịch sự kiện"),
    ("event", "sự kiện"),
    ("working_dates", "lịch giao dịch"),
    ("flow", "dòng tiền"),
    ("selftrading", "tự doanh"),
    ("block_trades", "giao dịch thoả thuận"),
    ("insider", "giao dịch nội bộ"),
    ("holders", "cơ cấu cổ đông"),
    ("dividend", "cổ tức"),
    ("consensus", "khuyến nghị của các công ty chứng khoán"),
    ("peer", "so sánh cùng ngành"),
    ("compare", "so sánh"),
    ("industry", "số liệu ngành"),
    ("sector", "số liệu ngành"),
    ("screener", "bộ lọc cổ phiếu"),
    ("signal", "tín hiệu kỹ thuật"),
    ("pattern", "mẫu hình giá"),
    ("backtest", "kiểm thử chiến lược"),
    ("simulate", "mô phỏng"),
    ("risk", "đo rủi ro"),
    ("season", "tính mùa vụ"),
    ("cycle", "chu kỳ"),
    ("ind", "chỉ số thị trường"),
    ("gold", "giá vàng"),
    ("fx", "tỷ giá"),
    ("currency", "tỷ giá"),
    ("crypto", "giá tiền mã hoá"),
    ("commodit", "giá hàng hoá"),
    ("rates", "lãi suất"),
    ("macro", "số liệu vĩ mô"),
    ("fred", "số liệu vĩ mô"),
    ("alert", "cảnh báo giá"),
    ("watchlist", "danh sách theo dõi"),
    ("symbol", "thông tin mã"),
    ("listing", "danh sách mã"),
    ("company", "thông tin doanh nghiệp"),
    ("overview", "tổng quan"),
    ("market", "diễn biến thị trường"),
    ("breadth", "độ rộng thị trường"),
    ("quote", "giá"),
    ("ohlc", "giá"),
    ("candles", "giá"),
    ("price", "giá"),
    ("trade", "giá khớp lệnh"),
];

/// "FPT, VCB +2": the tickers a call names, from its label's arguments.
fn tickers(label: &str) -> String {
    let args = label.split_once('(').map_or("", |(_, args)| args);
    let mut found: Vec<&str> = Vec::new();
    for m in ot_base::re!(r"\b[A-Z][A-Z0-9]{2}\b").find_iter(args) {
        let word = matches!(
            m.as_str(),
            "USD" | "EUR" | "ROE" | "ROA" | "EPS" | "API" | "DAY" | "ETF"
        );
        if !word && !found.contains(&m.as_str()) {
            found.push(m.as_str());
        }
    }
    match found.as_slice() {
        [] => String::new(),
        few @ [..] if few.len() <= 3 => format!(" {}", few.join(", ")),
        many => format!(" {} +{}", many[..2].join(", "), many.len() - 2),
    }
}

/// What a call does, with room for "Đang" before it.
fn phrase(call: &Call) -> (Kind, String) {
    let plain = |kind, text: &str| (kind, text.to_owned());
    match call.name.as_str() {
        "shell" => return plain(Kind::Math, "Tính toán"),
        "current_time" => return plain(Kind::Quiet, "Xem giờ"),
        "tool_search" => return plain(Kind::Quiet, "Tìm công cụ phù hợp"),
        "load_skill" => return plain(Kind::Quiet, "Mở hướng dẫn phân tích"),
        "todo_write" => return plain(Kind::Quiet, "Lập danh sách việc"),
        "read_result" => return plain(Kind::Quiet, "Xem lại kết quả đã lấy"),
        "list_mcp_resources" => return plain(Kind::Quiet, "Xem nguồn dữ liệu có gì"),
        "read_mcp_resource" => return plain(Kind::Data, "Đọc tài liệu của nguồn dữ liệu"),
        "memory_read" => return plain(Kind::Quiet, "Mở sổ ghi nhớ"),
        "doctor_local" => return plain(Kind::Quiet, "Kiểm tra cài đặt"),
        "session_list" | "session_get" => return plain(Kind::Quiet, "Xem lại phiên cũ"),
        "chart_render" | "chart_compare" => return plain(Kind::Chart, "Vẽ biểu đồ"),
        "ask_user" => return plain(Kind::Quiet, "Hỏi bạn"),
        "desk_run" => return plain(Kind::Quiet, "Chuẩn bị ultradesk"),
        "read_file" => return plain(Kind::Read, "Đọc file"),
        "glob_files" | "grep_files" => return plain(Kind::Quiet, "Tìm trong thư mục"),
        "write_file" => return plain(Kind::Write, "Tạo file"),
        "edit_file" => return plain(Kind::Write, "Sửa file"),
        "web_search" => return plain(Kind::Search, "Tìm trên web"),
        "web_fetch" => return plain(Kind::Page, "Đọc trang web"),
        "send_message" | "stop_agent" => return plain(Kind::Quiet, "Điều phối subagent"),
        SPAWN_SUBAGENT => return plain(Kind::Agent, "Subagent"),
        name if name.starts_with("watchlist_local") => return plain(Kind::Quiet, "Danh sách theo dõi"),
        _ => {}
    }
    let tool = call
        .name
        .strip_prefix("mcp__")
        .and_then(|n| n.split_once("__"))
        .map_or(call.name.as_str(), |(_, t)| t);
    // "Lấy" is said only of what is known to read: by its own word, or as one of the data server's names.
    let server = call
        .name
        .strip_prefix("mcp__")
        .and_then(|n| n.split_once("__"))
        .map(|(s, _)| s);
    let writes = tool.split(['_', '-']).any(|w| {
        matches!(
            w,
            "add" | "create" | "delete" | "remove" | "update" | "set" | "send" | "write" | "place" | "cancel"
        )
    });
    if !call.reads.unwrap_or(server == Some("opentrading") && !writes) {
        let what = call
            .title
            .clone()
            .unwrap_or_else(|| tool.replace(['_', '-'], " "));
        let at = server.map(|s| format!(" · {s}")).unwrap_or_default();
        return (Kind::Other, format!("Chạy {what}{at}"));
    }
    if let Some(title) = &call.title {
        return (Kind::Data, format!("{title}{}", tickers(&call.label)));
    }
    let about = ABOUT.iter().find(|(part, _)| match *part {
        // Not "industry", not "indicator".
        "ind" => tool
            .split(['_', '-'])
            .any(|w| matches!(w, "ind" | "index" | "indices")),
        part => tool.contains(part),
    });
    let what = about.map_or_else(
        || format!("dữ liệu {}", tool.replace(['_', '-'], " ")),
        |(_, what)| (*what).to_owned(),
    );
    (Kind::Data, format!("Lấy {what}{}", tickers(&call.label)))
}

/// It changed something outside: that stays in view.
pub fn changes(call: &Call) -> bool {
    call.name.starts_with("mcp__") && call.reads == Some(false)
}

/// "Lấy giá FPT" and "đang lấy giá FPT" for one that runs.
pub fn doing(call: &Call) -> String {
    let text = phrase(call).1;
    let mut letters = text.chars();
    let first: String = letters
        .next()
        .map(|c| c.to_lowercase().collect())
        .unwrap_or_default();
    format!("Đang {first}{}", letters.as_str())
}

/// A subagent's call, of which only the label is kept.
pub fn of_label(label: &str) -> Call {
    Call {
        name: label.split('(').next().unwrap_or_default().to_owned(),
        label: label.to_owned(),
        ..Call::default()
    }
}

/// For a call with a row of its own: what it does, and what with.
pub fn named(call: &Call) -> (String, String) {
    let with = match call.label.split_once('(') {
        Some((name, args)) if !name.contains(' ') => args.strip_suffix(')').unwrap_or(args),
        // "write_file fpt.md"
        _ => call
            .label
            .strip_prefix(call.name.as_str())
            .unwrap_or_default()
            .trim_start(),
    };
    // Bare JSON says nothing to a person.
    let with = if with.starts_with('{') { "" } else { with };
    let what = if call.name == "shell" {
        "Chạy lệnh".to_owned()
    } else {
        phrase(call).1
    };
    (what, with.to_owned())
}

/// "Đã lấy 4 dữ liệu, tính 2 phép và dùng 2 subagent".
fn sum(calls: &[&Call]) -> String {
    let mut count: Vec<(Kind, usize)> = Vec::new();
    for call in calls {
        let kind = phrase(call).0;
        match count.iter_mut().find(|c| c.0 == kind) {
            Some(found) => found.1 += 1,
            None => count.push((kind, 1)),
        }
    }
    count.sort_by_key(|c| c.0);
    let said: Vec<String> = count
        .iter()
        .filter_map(|(kind, n)| {
            Some(match kind {
                Kind::Data => format!("lấy {n} dữ liệu"),
                Kind::Math => format!("tính {n} phép"),
                Kind::Read => format!("đọc {n} file"),
                Kind::Search => format!("tìm web {n} lần"),
                Kind::Page => format!("đọc {n} trang web"),
                Kind::Write => format!("ghi {n} file"),
                Kind::Chart => format!("vẽ {n} biểu đồ"),
                Kind::Agent => format!("dùng {n} subagent"),
                Kind::Other => format!("chạy {n} công cụ khác"),
                Kind::Quiet => return None,
            })
        })
        .collect();
    match said.as_slice() {
        [] if calls.is_empty() => "Đã suy luận".into(),
        // Nothing but looking around: its last step says it best.
        [] => format!(
            "Đã xong: {}",
            calls
                .last()
                .map(|c| phrase(c).1)
                .unwrap_or_default()
                .to_lowercase()
        ),
        [one] => format!("Đã {one}"),
        [first @ .., last] => format!("Đã {} và {last}", first.join(", ")),
    }
}

/// A row with something at the right end, which goes when there is no room.
pub fn ends(left: Vec<Span<'static>>, right: String, cells: usize) -> Row {
    let used: usize = left.iter().map(Span::width).sum();
    let wide = width(&right);
    let mut spans = left;
    if used + wide + 2 <= cells {
        spans.push(Span::raw(" ".repeat(cells - used - wide)));
        spans.push(Span::styled(right, fg(theme::TX3)));
    }
    Row::from(Line::from(spans))
}

/// The steps of one turn.
pub struct Steps<'a> {
    pub calls: Vec<&'a Call>,
    pub thoughts: usize,
    pub open: bool,
    /// The turn's whole time, once it is known.
    pub millis: Option<i64>,
}

/// Newest steps shown while working.
const SHOWN: usize = 8;

impl Steps<'_> {
    fn count(&self) -> usize {
        self.calls.len() + self.thoughts
    }

    /// One line for the turn that is over.
    pub fn folded(&self, cells: usize) -> Vec<Row> {
        if self.count() == 0 {
            return Vec::new();
        }
        let own = self.calls.iter().filter_map(|c| c.millis).sum::<u64>() as i64;
        let took = self
            .millis
            .or((own > 0).then_some(own))
            .map(|ms| spoken(ms) + " · ")
            .unwrap_or_default();
        let hint = if self.open {
            format!("{took}bấm để gập lại")
        } else {
            format!("{took}ctrl+o xem {} bước", self.count())
        };
        let sign = if self.open { "▾ " } else { "▸ " };
        let text = truncate(&sum(&self.calls), cells.saturating_sub(2));
        let mut row = ends(
            vec![Span::styled(format!("{sign}{text}"), fg(theme::TX3))],
            hint,
            cells,
        );
        row.gutter = 2;
        vec![row]
    }

    /// One line each, for those who want them to stay.
    pub fn list(&self, look: &Look) -> Vec<Row> {
        self.calls.iter().map(|call| step(call, look)).collect()
    }

    /// Everything so far, the step that runs in bold, and what is planned.
    pub fn live(&self, look: &Look) -> Vec<Row> {
        let Some(live) = &look.live else {
            return Vec::new();
        };
        let cells = look.width;
        let mut rows = vec![live.head(cells), Row::default()];
        let skipped = self.calls.len().saturating_sub(SHOWN);
        if skipped > 0 {
            rows.push(Row::from(Line::styled(
                format!("  {skipped} bước trước"),
                fg(theme::TX3),
            )));
        }
        for call in &self.calls[skipped..] {
            rows.push(step(call, look));
        }
        let next = live.todos.iter().filter(|t| t.status == TodoStatus::Pending);
        let left = next.clone().count();
        for todo in next.take(4) {
            let text = truncate(&todo.content, cells.saturating_sub(2));
            rows.push(Row::from(Line::styled(format!("○ {text}"), fg(theme::TX3))));
        }
        if left > 4 {
            rows.push(Row::from(Line::styled(
                format!("  và {} việc nữa", left - 4),
                fg(theme::TX3),
            )));
        }
        if let Some(tip) = live.tip.filter(|_| self.calls.is_empty() && left == 0) {
            rows.push(Row::from(Line::styled(
                truncate(&format!("Mẹo: {tip}"), cells),
                fg(theme::TX3),
            )));
        }
        while rows.last().is_some_and(|r| r.line.spans.is_empty()) {
            rows.pop();
        }
        rows
    }
}

fn step(call: &Call, look: &Look) -> Row {
    let cells = look.width;
    let agent = look
        .agents
        .values()
        .find(|v| v.parent_call.as_deref() == Some(&call.id));
    let running = call.state == CallState::Running;
    let (mut text, mut right) = (
        phrase(call).1,
        call.millis.map(|ms| spoken(ms as i64)).unwrap_or_default(),
    );
    let mut now = None;
    if let Some(view) = agent {
        (text, now, right) = of_agent(view, look.now);
    }
    if !running {
        let text = truncate(&text, cells.saturating_sub(2));
        let left = vec![
            Span::styled("✓ ", fg(theme::TANG)),
            Span::styled(text, fg(theme::TX2)),
        ];
        return ends(left, right, cells);
    }
    let text = truncate(&text, cells.saturating_sub(4));
    let mut left = vec![
        Span::styled(format!("{} ", spinner(look.now)), fg(theme::XANH)),
        Span::styled(text, bold(theme::TX)),
    ];
    if let Some(now) = now {
        let room = cells.saturating_sub(left.iter().map(Span::width).sum::<usize>() + width(&right) + 6);
        left.push(Span::styled(
            format!("  {}", truncate(&now, room)),
            fg(theme::TX2),
        ));
    }
    ends(left, right, cells)
}

/// Its task, what it does now, and its time and requests.
fn of_agent(view: &View, now: i64) -> (String, Option<String>, String) {
    let took = view
        .started_at
        .map(|start| spoken(view.ended_at.unwrap_or(now) - start));
    let requests = (view.requests > 0).then(|| format!("{} request", view.requests));
    let right: Vec<String> = took.into_iter().chain(requests).collect();
    let doing = view
        .tools
        .iter()
        .rfind(|t| t.ok.is_none())
        .or(view.tools.last())
        .map(|t| doing(&of_label(&t.label)).replacen('Đ', "đ", 1));
    let doing = match view.status {
        Status::Queued => Some("chờ lượt".into()),
        _ => doing,
    };
    (
        format!("Subagent: {}", view.description),
        doing,
        right.join(" · "),
    )
}

/// The turn that runs now.
pub struct Live {
    /// "Đang suy luận", or what the todo list says.
    pub doing: String,
    /// "18 giây · 1,2k token · esc dừng".
    pub stats: String,
    /// A request failed and waits to be sent again.
    pub trouble: Option<String>,
    pub todos: Vec<Todo>,
    pub tip: Option<&'static str>,
}

impl Live {
    pub fn head(&self, cells: usize) -> Row {
        if let Some(trouble) = &self.trouble {
            let text = truncate(trouble, cells.saturating_sub(2));
            return Row::from(Line::styled(format!("△ {text}"), fg(theme::THAM)));
        }
        let (done, total) = todo_progress(&self.todos);
        let place = if total > 0 {
            format!("  việc {}/{total}", (done + 1).min(total))
        } else {
            String::new()
        };
        let room = cells
            .saturating_sub(width(&self.stats) + width(&place) + 2)
            .max(16);
        let left = vec![
            Span::styled(truncate(&self.doing, room), bold(theme::TX)),
            Span::styled(place, fg(theme::TX2)),
        ];
        ends(left, self.stats.clone(), cells)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(name: &str, label: &str) -> Call {
        Call {
            name: name.into(),
            label: label.into(),
            ..Call::default()
        }
    }

    #[test]
    fn steps_in_plain_words() {
        let say = |name: &str, label: &str| phrase(&call(name, label)).1;
        assert_eq!(
            say("mcp__opentrading__vn_quote_history", "x(FPT, 30)"),
            "Lấy giá FPT"
        );
        assert_eq!(
            say("mcp__opentrading__financial_ratios", "x(symbols=VCB,BID)"),
            "Lấy chỉ số tài chính VCB, BID"
        );
        let other = |reads| {
            phrase(&Call {
                reads,
                ..call("mcp__other__find-things", "x()")
            })
        };
        assert_eq!(other(Some(true)).1, "Lấy dữ liệu find things");
        for reads in [None, Some(false)] {
            assert_eq!(other(reads), (Kind::Other, "Chạy find things · other".into()));
        }
        assert_eq!(
            say("mcp__opentrading__watchlist_add", "x(FPT)"),
            "Chạy watchlist add · opentrading"
        );
        assert_eq!(doing(&call("web_search", "")), "Đang tìm trên web");
        // No tool of our own is ever named to the user.
        for name in [
            "ask_user",
            "chart_render",
            "current_time",
            "desk_run",
            "doctor_local",
            "edit_file",
            "glob_files",
            "grep_files",
            "list_mcp_resources",
            "load_skill",
            "memory_read",
            "read_file",
            "read_mcp_resource",
            "read_result",
            "send_message",
            "session_get",
            "session_list",
            "shell",
            "spawn_subagent",
            "stop_agent",
            "todo_write",
            "tool_search",
            "watchlist_local",
            "web_fetch",
            "web_search",
            "write_file",
        ] {
            let said = say(name, "");
            assert!(
                !said.contains("dữ liệu ") || name == "list_mcp_resources" || name == "read_mcp_resource",
                "{name}: {said}"
            );
        }
        let titled = Call {
            title: Some("Bảng giá".into()),
            reads: Some(true),
            ..call("mcp__a__b", "b(HPG)")
        };
        assert_eq!(phrase(&titled).1, "Bảng giá HPG");
        let many = "x(FPT VCB BID CTG)";
        assert_eq!(tickers(many), " FPT, VCB +2");
    }

    #[test]
    fn a_turn_in_one_line() {
        let calls = [
            call("shell", ""),
            call("mcp__opentrading__vn_quote", ""),
            call("mcp__opentrading__news_market", ""),
            call("tool_search", ""),
            call("spawn_subagent", ""),
        ];
        let calls: Vec<&Call> = calls.iter().collect();
        assert_eq!(sum(&calls), "Đã lấy 2 dữ liệu, tính 1 phép và dùng 1 subagent");
        assert_eq!(sum(&calls[3..4]), "Đã xong: tìm công cụ phù hợp");
        assert_eq!(sum(&[]), "Đã suy luận");
        let steps = Steps {
            calls,
            thoughts: 1,
            open: false,
            millis: Some(11_200),
        };
        let row = steps.folded(80)[0].line.to_string();
        assert!(
            row.starts_with("▸ Đã lấy 2") && row.ends_with("11 giây · ctrl+o xem 6 bước"),
            "{row}"
        );
        assert_eq!(width(&row), 80);
    }
}

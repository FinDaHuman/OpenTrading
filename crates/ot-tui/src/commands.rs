//! What can be typed after a slash.

use crate::ui::text::{fold, rank};
use indexmap::IndexMap;
use ot_core::mcp::PromptArgument;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Command {
    pub name: String,
    pub args: String,
    /// It does nothing without them: Enter in the list fills in its name and waits.
    pub needs_args: bool,
    pub about: String,
    /// What another tool calls the same thing.
    pub aliases: &'static [&'static str],
}

const LIST: &[(&str, &str, &str, &[&str])] = &[
    (
        "connect",
        "",
        "Nhập API key (Groq, Gemini, NVIDIA và 200+ provider khác)",
        &["login", "auth"],
    ),
    ("model", "", "Chọn model từ mọi provider đã kết nối", &["models"]),
    (
        "effort",
        "[auto|off|low…max]",
        "Effort suy luận: phiên chính, subagent, ultradesk (ctrl+t đổi nhanh)",
        &["reasoning"],
    ),
    ("skills", "", "Danh sách skill; bật / tắt skill cho cả phiên", &[]),
    (
        "agents",
        "",
        "Các loại subagent (có sẵn, người dùng, dự án) và tool của từng loại",
        &[],
    ),
    (
        "tasks",
        "",
        "Subagent của phiên này: đang chạy, đã xong; xem kết quả, dừng",
        &[],
    ),
    (
        "desk",
        "[on|off|resume <run>]",
        "Ultradesk: xem các run nhiều agent; bật/tắt cho cả phiên; chạy tiếp run bị cắt",
        &[],
    ),
    ("skill", "<tên>", "Bật / tắt một skill cho cả phiên", &[]),
    (
        "watchlist",
        "[tên]",
        "Watchlist cá nhân: xem giá; new|add|rm|rename|del để sửa",
        &[],
    ),
    ("profile", "", "Mở hồ sơ nhà đầu tư (INVESTOR.md)", &[]),
    (
        "context",
        "",
        "Xem request tới theo thứ tự gửi: cửa sổ, cache, từng khối, lịch sử",
        &["stats"],
    ),
    ("mcp", "", "Trạng thái MCP server, cho phép / kết nối lại", &[]),
    ("tools", "", "Liệt kê mọi tool model đang gọi được", &[]),
    ("sessions", "", "Mở lại một phiên trước", &["resume"]),
    (
        "new",
        "",
        "Phiên mới, xoá màn hình (phiên cũ vẫn lưu: /sessions mở lại)",
        &["clear", "reset"],
    ),
    (
        "compact",
        "[hướng dẫn]",
        "Nén hội thoại: dọn kết quả tool cũ và tóm tắt phần đầu",
        &["compress", "summarize"],
    ),
    ("save", "", "Copy toàn bộ hội thoại (Markdown) vào clipboard", &[]),
    (
        "export",
        "[đường dẫn]",
        "Lưu hội thoại ra file .md (mặc định ~/.opentrading/exports)",
        &[],
    ),
    (
        "add-dir",
        "[thư mục] [--luu]",
        "Thêm thư mục vào workspace (nơi agent đọc/ghi file); không tham số: xem workspace",
        &[],
    ),
    (
        "scratch",
        "[clear [all]]",
        "Thư mục tạm của phiên: đường dẫn, dung lượng; clear xoá các phiên khác",
        &[],
    ),
    (
        "undo",
        "[số] [--force]",
        "Hoàn tác thay đổi file do agent ghi (write_file/edit_file); không tham số: xem danh sách",
        &["restore"],
    ),
    (
        "permissions",
        "",
        "Chế độ quyền, workspace và các quy tắc cho phép/chặn; xoá quy tắc",
        &["approvals", "allowed-tools"],
    ),
    (
        "memory",
        "",
        "Thẻ gợi ý đang chờ, sổ ghi nhớ (xem, sửa, xoá, xuất), bật/tắt memory",
        &[],
    ),
    (
        "nho",
        "[văn bản]",
        "Ghi nhớ một ràng buộc hoặc cách trình bày vào sổ ghi nhớ",
        &["remember"],
    ),
    (
        "luandiem",
        "[mã]",
        "Viết hoặc sửa luận điểm của một mã, một ngành",
        &[],
    ),
    ("baihoc", "", "Ghi một bài học vào sổ ghi nhớ", &[]),
    (
        "quyetdinh",
        "[mã]",
        "Ghi nhật ký quyết định (chỉ trên máy này, không phải lệnh giao dịch)",
        &[],
    ),
    ("config", "", "Cài đặt: bật / tắt memory…", &["settings"]),
    ("help", "", "Xem lệnh và phím tắt", &["?"]),
    ("exit", "", "Thoát OpenTrading", &["quit"]),
];

pub fn commands() -> Vec<Command> {
    let one = |(name, args, about, aliases): &(&str, &str, &str, &'static [&'static str])| Command {
        name: (*name).into(),
        args: (*args).into(),
        needs_args: false,
        about: (*about).into(),
        aliases,
    };
    LIST.iter().map(one).collect()
}

/// The playbooks stand right after /desk.
pub fn with_playbooks(mut list: Vec<Command>, playbooks: Vec<Command>) -> Vec<Command> {
    let at = list
        .iter()
        .position(|c| c.name == "desk")
        .map_or(list.len(), |i| i + 1);
    list.splice(at..at, playbooks);
    list
}

pub fn find<'a>(name: &str, list: &'a [Command]) -> Option<&'a Command> {
    let name = name.to_lowercase();
    let own = list.iter().find(|c| c.name.to_lowercase() == name);
    own.or_else(|| list.iter().find(|c| c.aliases.contains(&name.as_str())))
}

/// "/resume 3" is "/sessions 3".
pub fn canonical(text: &str, list: &[Command]) -> String {
    let Some(m) = ot_base::re!(r"(?s)^(\s*)/(\S+)(.*)$").captures(text) else {
        return text.to_owned();
    };
    find(&m[2], list)
        .filter(|c| c.name.to_lowercase() != m[2].to_lowercase())
        .map_or_else(|| text.to_owned(), |c| format!("{}/{}{}", &m[1], c.name, &m[3]))
}

/// The other name a search found this command by.
pub fn alias_matched(command: &Command, query: &str) -> Option<&'static str> {
    let q = fold(query.trim());
    if q.is_empty() || fold(&command.name).contains(&q) {
        return None;
    }
    let find = |ok: &dyn Fn(&str) -> bool| command.aliases.iter().find(|a| ok(&fold(a))).copied();
    find(&|a| a.starts_with(&q)).or_else(|| find(&|a| a.contains(&q)))
}

pub fn matching(list: &[Command], query: &str) -> Vec<usize> {
    rank(list, query, |c| {
        (
            c.name.clone(),
            c.about.clone(),
            c.aliases.iter().map(|a| (*a).to_owned()).collect(),
        )
    })
}

/// The command a wrong name probably meant.
pub fn closest<'a>(name: &str, list: &'a [Command]) -> Option<&'a Command> {
    let q = fold(name);
    let of = |c: &Command| {
        (
            c.name.clone(),
            String::new(),
            c.aliases.iter().map(|a| (*a).to_owned()).collect(),
        )
    };
    if ot_base::js::len(&q) < 2 {
        return None;
    }
    rank(list, &q, of).first().map(|i| &list[*i])
}

/// Name in small letters, and the rest, which may span lines.
pub fn parse(text: &str) -> Option<(String, String)> {
    let m = ot_base::re!(r"(?s)^/(\S+)\s*(.*)$").captures(text.trim())?;
    Some((m[1].to_lowercase(), m[2].trim().to_owned()))
}

/// "<ticker> [focus]".
pub fn usage(args: &[PromptArgument]) -> String {
    let one = |a: &PromptArgument| {
        if a.required {
            format!("<{}>", a.name)
        } else {
            format!("[{}]", a.name)
        }
    };
    args.iter().map(one).collect::<Vec<_>>().join(" ")
}

/// A server prompt's arguments: `ticker=VCB focus="biên lãi"`, or in order, the last one taking the rest.
pub fn prompt_args(args: &[PromptArgument], raw: &str) -> Result<IndexMap<String, String>, String> {
    let mut values = IndexMap::new();
    let text = raw.trim();
    let mut named: Vec<(usize, usize, &str)> = Vec::new();
    for arg in args {
        for (at, _) in text.match_indices(&format!("{}=", arg.name)) {
            if at == 0 || text[..at].ends_with(char::is_whitespace) {
                named.push((at, at + arg.name.len() + 1, &arg.name));
            }
        }
    }
    named.sort_unstable();
    if named.is_empty() {
        let words: Vec<&str> = text.split_whitespace().collect();
        for (i, arg) in args.iter().enumerate().take(words.len()) {
            let last = i + 1 == args.len() || i + 1 == words.len();
            values.insert(
                arg.name.clone(),
                if last {
                    words[i..].join(" ")
                } else {
                    words[i].to_owned()
                },
            );
        }
    }
    for (i, (_, from, name)) in named.iter().enumerate() {
        let to = named.get(i + 1).map_or(text.len(), |n| n.0);
        let value = text[*from..to].trim();
        let value = value
            .strip_prefix('"')
            .and_then(|v| v.split('"').next())
            .unwrap_or(value);
        values.insert((*name).to_owned(), value.to_owned());
    }
    let missing: Vec<&str> = args
        .iter()
        .filter(|a| a.required && values.get(&a.name).is_none_or(String::is_empty))
        .map(|a| a.name.as_str())
        .collect();
    if missing.is_empty() {
        Ok(values)
    } else {
        Err(format!(
            "Thiếu {}. Cách dùng: {}",
            missing.join(", "),
            usage(args)
        ))
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use ot_golden::check_plain;
    use serde_json::{Value, json};

    fn args_of(v: &Value) -> Vec<PromptArgument> {
        let one = |a: &Value| PromptArgument {
            name: a["name"].as_str().unwrap().into(),
            description: None,
            required: a["required"] == true,
        };
        v.as_array().unwrap().iter().map(one).collect()
    }

    #[test]
    fn as_before() {
        let module = "tui/commands";
        let list = commands();
        let text = |v: &Value| v.as_str().unwrap_or_default().to_owned();
        // Names only: the texts of a command may change.
        let same = |function: &str, found: &dyn Fn(&str) -> Option<String>| {
            for case in ot_golden::calls(module, function)
                .into_iter()
                .filter(|c| c.args.len() < 2 || !c.args[1].is_array())
            {
                let want = case.outcome.unwrap();
                let want = want.get("name").and_then(Value::as_str).map(str::to_owned);
                assert_eq!(found(&text(&case.args[0])), want, "{function} {:?}", case.args[0]);
            }
        };
        same("commandFor", &|n| find(n, &list).map(|c| c.name.clone()));
        same("closestCommand", &|n| closest(n, &list).map(|c| c.name.clone()));
        check_plain(module, "aliasMatched", |a| {
            let command = find(a[0]["name"].as_str().unwrap(), &list).unwrap();
            alias_matched(command, &text(&a[1])).into()
        });
        check_plain(module, "promptUsage", |a| usage(&args_of(&a[0])).into());
        check_plain(module, "parsePromptArgs", |a| {
            match prompt_args(&args_of(&a[0]), &text(&a[1])) {
                Ok(values) => json!({ "values": values }),
                Err(error) => json!({ "error": error }),
            }
        });
        for case in ot_golden::calls(module, "canonicalCommandLine")
            .into_iter()
            .filter(|c| c.args.len() < 2 || !c.args[1].is_array())
        {
            assert_eq!(canonical(&text(&case.args[0]), &list), case.outcome.unwrap());
        }
    }

    #[test]
    fn lists() {
        let desk = with_playbooks(
            commands(),
            vec![Command {
                name: "sang-loc".into(),
                ..Command::default()
            }],
        );
        let at = desk.iter().position(|c| c.name == "sang-loc").unwrap();
        assert_eq!(
            (desk[at - 1].name.as_str(), desk.last().unwrap().name.as_str()),
            ("desk", "exit")
        );
        assert_eq!(
            parse(" /Compact giữ\nsố liệu "),
            Some(("compact".into(), "giữ\nsố liệu".into()))
        );
        assert_eq!((parse("/"), parse("/ x"), parse("x")), (None, None, None));
        // Every name and alias stands for one command only.
        let mut names: Vec<&str> = desk
            .iter()
            .flat_map(|c| c.aliases.iter().copied().chain([c.name.as_str()]))
            .collect();
        let count = names.len();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), count);
    }
}

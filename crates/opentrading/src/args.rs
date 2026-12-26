//! The command line, parsed without touching the runtime, so help, version and errors start instantly and
//! work in any folder. `opentrading mcp …` keeps its own parser.

use ot_base::re;
use std::path::{Path, PathBuf};

pub const YOLO_FLAGS: [&str; 2] = ["--yolo", "--dangerously-skip-permissions"];
/// The smallest `--turn-requests`: one request can hold one answer.
pub const MIN_REQUEST_BUDGET: u32 = 1;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Cli {
    Help,
    Version,
    /// Hidden: smoke test of a built binary.
    SelfCheck,
    Mcp(Vec<String>),
    Update(Vec<String>),
    Tui {
        dir: Option<String>,
        resume: Option<String>,
        yolo: bool,
        sandbox: bool,
    },
    Print(Print),
    Error(String),
}

/// `-p`: one turn without the TUI.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Print {
    /// None: read stdin.
    pub prompt: Option<String>,
    pub dir: Option<String>,
    pub yolo: bool,
    pub sandbox: bool,
    pub model: Option<String>,
    pub json: bool,
    /// `--profile machine`: the caller is a program that sets its own format.
    pub machine: bool,
    pub max_requests: Option<u32>,
}

pub const HELP: &str = r#"OpenTrading — harness AI phân tích chứng khoán Việt Nam

  opentrading [thư mục]            mở TUI; workspace = thư mục (mặc định: thư mục hiện tại)
  opentrading -c, --continue       mở lại phiên mới nhất
  opentrading -r, --resume [id]    mở lại phiên theo id (bỏ trống = mới nhất)
  opentrading --yolo               ▸▸▸ bỏ qua quyền: không hỏi trước khi ghi file/chạy lệnh
                                   (alias --dangerously-skip-permissions; hỏi xác nhận khi mở)
  opentrading --sandbox            chạy lệnh shell trong sandbox: không mạng, chỉ ghi trong workspace
                                   và thư mục tạm (Linux: bubblewrap, macOS: sandbox-exec; Windows:
                                   KHÔNG cách ly). Nên dùng kèm --yolo. Dùng được cả với -p.
  opentrading -p "câu hỏi"         chạy một lượt không giao diện, in câu trả lời rồi thoát
                                   (không có câu hỏi hay "-": đọc từ stdin)
      --model provider/model       model cho lượt này (mặc định: model trong config)
      --output-format text|json    json: câu trả lời, file phiên, số request, token
      --yolo                       ở -p: chạy luôn tool ghi; không có thì tool cần duyệt bị từ chối
      --profile machine            người gọi là chương trình tự đặt định dạng: bỏ hướng dẫn trình bày
                                   cho terminal; shell chỉ còn tính số (trừ khi có --yolo)
      --turn-requests N            trần request tới model của lượt (gồm thử lại, subagent); gần chạm
                                   trần thì model trả lời tổng kết, không bao giờ vượt
  opentrading mcp …                quản lý MCP server (opentrading mcp --help)
  opentrading update [--check]     cập nhật lên bản mới (opentrading update --help)
  opentrading -v, --version        phiên bản và nơi cài
  opentrading -h, --help           trợ giúp này

  Lệnh tắt: ot. Thư mục tên "mcp" hay "update" thì gõ ./mcp, ./update.
"#;

pub fn parse(args: &[String]) -> Cli {
    match args.first().map(String::as_str) {
        Some("mcp") => return Cli::Mcp(args[1..].to_vec()),
        Some("update" | "upgrade") => return Cli::Update(args[1..].to_vec()),
        Some("--self-check") => return Cli::SelfCheck,
        _ => {}
    }
    parse_flags(args).unwrap_or_else(Cli::Error)
}

fn parse_flags(args: &[String]) -> Result<Cli, String> {
    let mut out = Print::default();
    let (mut print, mut format, mut profile) = (false, None, false);
    let mut resume: Option<String> = None;
    let mut rest = args.iter().map(String::as_str).peekable();
    let latest = || "latest".to_owned();
    while let Some(arg) = rest.next() {
        let mut value = || {
            rest.next_if(|v| !v.starts_with('-'))
                .ok_or_else(|| format!("{arg} cần một giá trị. Xem: opentrading --help"))
        };
        match arg {
            "-h" | "--help" => return Ok(Cli::Help),
            "-v" | "--version" => return Ok(Cli::Version),
            _ if YOLO_FLAGS.contains(&arg) => out.yolo = true,
            "--sandbox" => out.sandbox = true,
            "-p" | "--print" => {
                print = true;
                // The next word is the question unless it is another flag; "-" (or nothing) reads stdin.
                if let Some(next) = rest.next_if(|v| *v == "-" || !v.starts_with('-'))
                    && next != "-"
                {
                    out.prompt = Some(next.into());
                }
            }
            "--model" => {
                let v = value()?;
                if !re!("^[^/]+/.+").is_match(v) {
                    return Err(format!("--model phải có dạng provider/model (nhận \"{v}\")."));
                }
                out.model = Some(v.into());
            }
            "--output-format" => {
                format = Some(match value()? {
                    "text" => false,
                    "json" => true,
                    v => return Err(format!("--output-format chỉ nhận text hoặc json (nhận \"{v}\").")),
                });
            }
            "--profile" => match value()? {
                "terminal" => {}
                "machine" => profile = true,
                v => {
                    return Err(format!(
                        "--profile chỉ nhận machine hoặc terminal (nhận \"{v}\")."
                    ));
                }
            },
            "--turn-requests" => {
                let v = value()?;
                let n = v
                    .trim()
                    .parse::<f64>()
                    .ok()
                    .filter(|n| n.fract() == 0.0 && *n <= f64::from(u32::MAX));
                let Some(n) = n.filter(|n| *n >= f64::from(MIN_REQUEST_BUDGET)) else {
                    return Err(format!(
                        "--turn-requests cần số nguyên từ {MIN_REQUEST_BUDGET} trở lên (nhận \"{v}\")."
                    ));
                };
                out.max_requests = Some(n as u32);
            }
            "-c" | "--continue" => _ = resume.get_or_insert_with(latest),
            "-r" | "--resume" => match rest.next_if(|v| looks_like_id(v)) {
                Some(id) => resume = Some(id.into()),
                None => _ = resume.get_or_insert_with(latest),
            },
            _ if arg.starts_with("--resume=") => {
                let id = &arg["--resume=".len()..];
                resume = Some(if id.is_empty() { latest() } else { id.into() });
            }
            _ if arg.starts_with('-') => {
                return Err(format!("Không có tuỳ chọn \"{arg}\". Xem: opentrading --help"));
            }
            _ => {
                if let Some(dir) = &out.dir {
                    return Err(format!("Chỉ mở được một thư mục (nhận \"{dir}\" và \"{arg}\")."));
                }
                out.dir = Some(arg.into());
            }
        }
    }
    if print {
        if resume.is_some() {
            return Err("-p luôn mở phiên mới: không dùng cùng -c/-r.".into());
        }
        return Ok(Cli::Print(Print {
            json: format == Some(true),
            machine: profile,
            ..out
        }));
    }
    if out.model.is_some() || format.is_some() || profile || out.max_requests.is_some() {
        return Err("--model, --output-format, --profile và --turn-requests chỉ dùng với -p.".into());
    }
    Ok(Cli::Tui {
        dir: out.dir,
        resume,
        yolo: out.yolo,
        sandbox: out.sandbox,
    })
}

/// A `-r` value is a session id, not a folder: ids never hold a path separator or a dot.
fn looks_like_id(arg: &str) -> bool {
    !arg.starts_with('-') && !arg.contains(['\\', '/', '.', ':'])
}

/// The folder to open, resolved against `cwd`.
pub fn resolve_dir(dir: &str, cwd: &Path) -> Result<PathBuf, String> {
    let target = std::path::absolute(cwd.join(dir)).unwrap_or_else(|_| cwd.join(dir));
    // `absolute` keeps `..`; what the user reads should not.
    let target = target.components().fold(PathBuf::new(), |mut path, part| {
        if part == std::path::Component::ParentDir {
            path.pop();
        } else {
            path.push(part)
        }
        path
    });
    match std::fs::metadata(&target) {
        Err(_) => Err(format!("Không có thư mục {}.", target.display())),
        Ok(m) if !m.is_dir() => Err(format!("{} không phải thư mục.", target.display())),
        Ok(_) => Ok(target),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    #[test]
    fn as_before() {
        ot_golden::check_plain("cli/args", "parseCli", |a| {
            let args: Vec<String> = a[0]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect();
            let flags = |mut out: Value, dir: Option<String>, yolo: bool, sandbox: bool| {
                if let Some(dir) = dir {
                    out["dir"] = dir.into();
                }
                for (key, on) in [("yolo", yolo), ("sandbox", sandbox)] {
                    if on {
                        out[key] = true.into();
                    }
                }
                out
            };
            match parse(&args) {
                Cli::Help => json!({ "kind": "help" }),
                Cli::Version => json!({ "kind": "version" }),
                Cli::SelfCheck => json!({ "kind": "self-check" }),
                Cli::Mcp(args) => json!({ "kind": "mcp", "args": args }),
                Cli::Update(args) => json!({ "kind": "update", "args": args }),
                Cli::Error(message) => json!({ "kind": "error", "message": message }),
                Cli::Tui {
                    dir,
                    resume,
                    yolo,
                    sandbox,
                } => {
                    let mut out = json!({ "kind": "tui" });
                    if let Some(resume) = resume {
                        out["resume"] = resume.into();
                    }
                    flags(out, dir, yolo, sandbox)
                }
                Cli::Print(p) => {
                    let mut out = json!({ "kind": "print", "format": if p.json { "json" } else { "text" } });
                    if let Some(prompt) = p.prompt {
                        out["prompt"] = prompt.into();
                    }
                    if let Some(model) = p.model {
                        out["model"] = model.into();
                    }
                    if p.machine {
                        out["profile"] = "machine".into();
                    }
                    if let Some(max) = p.max_requests {
                        out["maxRequests"] = max.into();
                    }
                    flags(out, p.dir, p.yolo, p.sandbox)
                }
            }
        });
    }

    #[test]
    fn folders() {
        let here = std::env::current_dir().unwrap_or_default();
        assert_eq!(resolve_dir("src/..", &here).ok().as_deref(), Some(here.as_path()));
        assert!(resolve_dir("nope", &here).is_err_and(|e| e.starts_with("Không có thư mục")));
        assert!(resolve_dir("Cargo.toml", &here).is_err_and(|e| e.ends_with("không phải thư mục.")));
    }
}

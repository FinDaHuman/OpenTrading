//! `cargo run --release -p ot-eval -- <việc> …`

use ot_base::config::Config;
use ot_base::paths::Home;
use ot_core::chat::{Override, Resolved, resolve_target};
use ot_core::desk::Size;
use ot_core::desk::settings::Settings;
use ot_core::prompt::budget::Tier;
use ot_core::runtime::{Options, Runtime};
use ot_eval::ledger::{self, Ledger};
use ot_eval::runner::{Run, Stated, ablated, pinned, prepare_home, questions, served};
use ot_eval::scoring::{compare, labels, report};
use ot_eval::trace::{self, Trace};
use ot_eval::{auto, cassette::Cassette, desk, read, routing, shell, unattended};
use ot_llm::catalog::CatalogStore;
use ot_llm::effort::{Effort, supported_efforts};
use ot_llm::routing::describe;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::str::FromStr;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

const HELP: &str = r#"ot-eval: đo harness. Mọi việc gọi model đều cần --yes; không có thì chỉ in dự kiến.

  run      chạy một bộ câu hỏi qua agent thật, ghi trace JSONL
           --questions F --model p/m --memory notebook|none [--only id,id] [--repeat 1]
           [--timeout-min 15]        quá giờ thì câu đó dừng, lần chạy đi tiếp
           [--max-requests 500]      trần request của model này trong ngày, cộng dồn qua các lần chạy
           [--http-request-cap N]    trần cứng mọi request của lần chạy, kể cả retry và model phụ
           [--turn-requests N]       trần request của mỗi câu; gần chạm thì model tổng kết
           [--failure-streak nudge=4,stop=8] [--breaker-threshold 3]
           [--mcp-record F | --mcp-replay F]   ghi câu trả lời MCP, hoặc chỉ dùng bản ghi
           [--ablate a,b] [--effort mức] [--investor F] [--profile machine|terminal] [--yolo]
           [--result-files thư-mục] [--or-provider a,b] [--or-no-fallback] [--or-quant fp8]
           [--out F] [--yes]
  score    TRACE [--labels bộ-câu-hỏi] [--against TRACE] [--out F]       chấm, không gọi model
  shell    TRACE [--untraced] [--out F]        phép tính trong shell của một trace
  replay   COMMANDS.jsonl [--ask]              lệnh đã ghi so với cú pháp tính toán hiện nay
  desk     [--only 1,6] [--playbook p] [--size small] [--arm both|desk|single] [--judge p/m]
           [--max-requests N] [--daily-cap 500] [--out F] [--yes]        ultradesk so với một agent
  auto     [--model p/m] [--only 21,25] [--unreachable] [--all] [--yes]   model duyệt chế độ tự động
  routing  [--all]                             câu hỏi có tới đúng tool và skill không
  skills   [--model p/m] [--only 278,279 | --only all] [--tiers A,B] [--catalog-only]
           [--temperature 0] [--out F] [--yes]                            model chọn skill nào
  agents   [--model p/m] [--out F] [--yes]                                model chọn loại subagent nào
"#;

/// Flags as typed. An unknown one stops the run: a typo must not measure something else.
struct Flags {
    values: HashMap<String, String>,
    on: Vec<String>,
    rest: Vec<String>,
}

impl Flags {
    fn parse(args: Vec<String>, with_value: &[&str], alone: &[&str]) -> Result<Self, String> {
        let mut out = Self {
            values: HashMap::new(),
            on: Vec::new(),
            rest: Vec::new(),
        };
        let mut args = args.into_iter();
        while let Some(arg) = args.next() {
            if with_value.contains(&arg.as_str()) {
                let value = args
                    .next()
                    .filter(|v| !v.starts_with("--"))
                    .ok_or(format!("Thiếu giá trị {arg}."))?;
                out.values.insert(arg, value);
            } else if alone.contains(&arg.as_str()) {
                out.on.push(arg);
            } else if arg.starts_with("--") {
                return Err(format!("Không có cờ {arg}."));
            } else {
                out.rest.push(arg);
            }
        }
        Ok(out)
    }

    fn get(&self, name: &str) -> Option<&str> {
        self.values.get(name).map(String::as_str)
    }

    fn need(&self, name: &str) -> Result<&str, String> {
        self.get(name).ok_or(format!("Thiếu {name}."))
    }

    fn has(&self, name: &str) -> bool {
        self.on.iter().any(|f| f == name)
    }

    fn list(&self, name: &str) -> Option<Vec<String>> {
        Some(self.get(name)?.split(',').map(|s| s.trim().to_owned()).collect())
    }

    /// A whole number from `min`.
    fn whole<T: FromStr + PartialOrd + std::fmt::Display>(
        &self,
        name: &str,
        min: T,
    ) -> Result<Option<T>, String> {
        let Some(text) = self.get(name) else {
            return Ok(None);
        };
        let n: Option<T> = text.parse().ok().filter(|n| *n >= min);
        n.map(Some)
            .ok_or(format!("{name} cần số nguyên từ {min} trở lên."))
    }

    fn file(&self) -> Result<&Path, String> {
        self.rest.first().map(Path::new).ok_or("Thiếu file.".into())
    }
}

fn model_named(pick: Option<&str>) -> Result<Override, String> {
    let Some(pick) = pick else {
        return Ok(Override::default());
    };
    let (provider, model) = pick
        .split_once('/')
        .filter(|(p, m)| !p.is_empty() && !m.is_empty())
        .ok_or("Model phải có dạng provider/model.")?;
    Ok(Override {
        provider: Some(provider.into()),
        model: Some(model.into()),
    })
}

async fn resolve(home: &Home, wanted: &Override) -> Result<Resolved, String> {
    resolve_target(home, &CatalogStore::new(home), wanted)
        .await
        .map_err(|e| ot_core::chat::describe_error(&e))
}

fn name_of(target: &Resolved) -> String {
    format!("{}/{}", target.target.provider.id, target.target.model)
}

/// Where evidence goes unless `--out` says.
fn out_file(flags: &Flags, home: &Home, kind: &str, extension: &str) -> PathBuf {
    let stamp = jiff::ZonedDateTime::now().strftime("%Y-%m-%dT%H-%M-%S");
    let usual = || {
        home.dir()
            .join("exports")
            .join(format!("{kind}-{stamp}.{extension}"))
    };
    flags.get("--out").map_or_else(usual, PathBuf::from)
}

fn save(file: &Path, value: &Value) -> Result<(), String> {
    let failed = |e: std::io::Error| format!("{}: {e}", file.display());
    if let Some(dir) = file.parent() {
        fs::create_dir_all(dir).map_err(failed)?;
    }
    fs::write(file, format!("{value:#}\n")).map_err(failed)?;
    println!("Kết quả: {}", file.display());
    Ok(())
}

fn thresholds(flags: &Flags) -> Result<(u32, u32), String> {
    let Some(text) = flags.get("--failure-streak") else {
        return Ok((4, 8));
    };
    let parsed = text
        .strip_prefix("nudge=")
        .and_then(|t| t.split_once(",stop="))
        .and_then(|(a, b)| Some((a.parse().ok()?, b.parse().ok()?)));
    parsed
        .filter(|(nudge, stop): &(u32, u32)| *nudge > 0 && nudge < stop)
        .ok_or("--failure-streak cần dạng nudge=2,stop=4, nudge nhỏ hơn stop.".into())
}

fn temp_home() -> Result<tempfile::TempDir, String> {
    let mut folder = tempfile::Builder::new();
    folder.prefix("ot-eval-");
    // It holds a copy of the keys.
    #[cfg(unix)]
    folder.permissions(std::os::unix::fs::PermissionsExt::from_mode(0o700));
    folder.tempdir().map_err(|e| e.to_string())
}

fn commit() -> Option<String> {
    let out = std::process::Command::new("git")
        .args(["rev-parse", "--short", "HEAD"])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

const PLAN_ONLY: &str = "Chỉ in dự kiến. Thêm --yes để chạy thật (tốn quota của bạn).";

async fn run(args: Vec<String>) -> Result<bool, String> {
    let flags = Flags::parse(
        args,
        &[
            "--questions",
            "--model",
            "--memory",
            "--only",
            "--repeat",
            "--timeout-min",
            "--max-requests",
            "--http-request-cap",
            "--turn-requests",
            "--failure-streak",
            "--breaker-threshold",
            "--mcp-record",
            "--mcp-replay",
            "--ablate",
            "--effort",
            "--investor",
            "--profile",
            "--result-files",
            "--or-provider",
            "--or-quant",
            "--out",
        ],
        &["--yolo", "--or-no-fallback", "--yes"],
    )?;
    let from = Home::from_env();
    let mut set = questions(&read(Path::new(flags.need("--questions")?))?)?;
    if let Some(only) = flags.list("--only") {
        set.retain(|q| only.contains(&q.id));
    }
    if set.is_empty() {
        return Err("Không còn câu hỏi nào sau --only.".into());
    }
    let pick = flags.need("--model")?;
    let wanted = model_named(Some(pick))?;
    let (provider, model) = (
        wanted.provider.clone().unwrap_or_default(),
        wanted.model.clone().unwrap_or_default(),
    );
    let memory = match flags.need("--memory")? {
        "notebook" => true,
        "none" => false,
        other => {
            return Err(format!(
                "--memory chỉ nhận notebook hoặc none (nhận \"{other}\")."
            ));
        }
    };
    let machine = match flags.get("--profile") {
        None | Some("terminal") => false,
        Some("machine") => true,
        Some(_) => return Err("--profile chỉ nhận machine hoặc terminal.".into()),
    };
    let repeat = flags.whole("--repeat", 1)?.unwrap_or(1);
    let minutes = flags.whole("--timeout-min", 1)?.unwrap_or(15);
    let cap = flags.whole("--max-requests", 1)?.unwrap_or(500);
    let hard = flags.whole("--http-request-cap", 1)?;
    let turn_requests = flags.whole("--turn-requests", 1)?;
    let failure_streak = thresholds(&flags)?;
    let breaker = flags.whole("--breaker-threshold", 1)?;
    let (record, replay) = (flags.get("--mcp-record"), flags.get("--mcp-replay"));
    if record.is_some() && replay.is_some() {
        return Err("Chỉ dùng một trong --mcp-record và --mcp-replay.".into());
    }
    let names = flags.list("--ablate").unwrap_or_default();
    let ablated = ablated(&names)?;
    let effort = flags
        .get("--effort")
        .map(|name| Effort::parse(name).ok_or(format!("Không có mức effort \"{name}\".")))
        .transpose()?;
    let (routing, warning) = pinned(
        &provider,
        flags.get("--or-provider"),
        flags.has("--or-no-fallback"),
        flags.get("--or-quant"),
    )?;
    let investor = flags
        .get("--investor")
        .map(|f| fs::read(f).map_err(|e| format!("{f}: {e}")))
        .transpose()?;

    let pin = if provider == "openrouter" {
        format!(" · {}", describe(Some(&routing)))
    } else {
        String::new()
    };
    println!("{} câu × {repeat} lần · {pick}{pin}", set.len());
    if let Some(warning) = warning {
        println!("Cảnh báo: {warning}");
    }
    println!(
        "Dự kiến khoảng {} request. Hôm nay đã dùng {}/{cap}.",
        set.len() as u64 * repeat * 5,
        ledger::spent_today(&from, pick)
    );
    if !flags.has("--yes") {
        println!("{PLAN_ONLY}");
        return Ok(true);
    }

    let tape = record
        .or(replay)
        .map(|f| Cassette::open(Path::new(f), replay.is_some()).map(Arc::new))
        .transpose()?;
    // Holds a copy of the keys: gone when this function ends, however it ends.
    let dir = temp_home()?;
    let work = dir.path().join("work");
    fs::create_dir(&work).map_err(|e| e.to_string())?;
    let stated = Stated {
        provider,
        model,
        routing: routing.clone(),
        effort,
        investor,
        deferral_off: ablated.setup.contains("tool-deferral"),
        result_files: flags.get("--result-files").map(str::to_owned),
    };
    let investor_sha256 = prepare_home(&from, dir.path(), &stated)?;
    let home = Home::new(dir.path());
    let target = resolve(&home, &wanted).await?;
    if let Some(wanted) = effort {
        // A run must never say one level while it ran at another.
        let levels = supported_efforts(&target.target);
        if !levels.contains(&wanted) {
            let list: Vec<&str> = levels.iter().map(|l| l.as_str()).collect();
            return Err(format!(
                "--effort {}: {} chỉ nhận [{}].",
                wanted.as_str(),
                target.target.model,
                list.join(", ")
            ));
        }
    }
    let options = Options {
        breaker_threshold: breaker,
        ..Options::default()
    };
    let runtime = Arc::new(Runtime::open(home.clone(), work, options)?);
    runtime.reload();
    if let Some(tape) = &tape {
        let _ = runtime.mcp.tape.set(tape.clone());
    }
    runtime.mcp.start(None).await;
    // A run with no data server only measures the model: stop before spending anything.
    if !runtime
        .registry
        .list()
        .iter()
        .any(|t| t.source.as_deref().is_some_and(|s| s.starts_with("mcp:")))
    {
        return Err("Không có tool MCP nào: kiểm tra kết nối MCP.".into());
    }
    let out = out_file(&flags, &from, "eval", "jsonl");
    let trace = Arc::new(Trace::new(Some(&out)).map_err(|e| format!("{}: {e}", out.display()))?);
    let ledger = Ledger::open(&from, pick, cap, hard);
    let config = Config::load(&home);
    let settings = json!({
        "effort": effort.map(Effort::as_str),
        "failure_thresholds": { "nudge": failure_streak.0, "stop": failure_streak.1, "breaker": breaker.unwrap_or(ot_mcp::breaker::THRESHOLD) },
        "http_request_cap": hard,
        "turn_requests": turn_requests,
        "investor_sha256": investor_sha256,
        "toolSearch": config.get("toolSearch"),
        "maxSteps": config.get("maxSteps"),
        // It decides which form of arithmetic runs unasked.
        "shell": ot_core::tools::shell::Shell::here().kind.as_str(),
        "ablate": names,
        "profile": if machine { "machine" } else { "terminal" },
        "yolo": flags.has("--yolo"),
        "result_files": stated.result_files,
        "routing": (!routing.is_empty()).then_some(&routing),
        "mcp": record.map(|_| "record").or(replay.map(|_| "replay")).unwrap_or("live"),
        // The name alone: a path tells the names of folders, and traces are shared.
        "mcp_tape": record.or(replay).map(|p| Path::new(p).file_name().map(|n| n.to_string_lossy())),
        "mcp_answers": tape.as_ref().map(|t| t.known()),
        "timeout_min": minutes,
        "platform": std::env::consts::OS,
    });
    let work = Run {
        runtime: runtime.clone(),
        target,
        questions: set,
        repeat,
        timeout: Duration::from_secs(60 * minutes),
        trace: trace.clone(),
        ledger: ledger.clone(),
        commit: commit(),
        settings,
        ablated,
        yolo: flags.has("--yolo"),
        memory,
        machine,
        turn_requests,
        failure_streak,
    };
    let done = work.go().await;
    runtime.set_memory(false);
    runtime.mcp.stop().await;
    println!("Trace: {}", out.display());
    let by = served(&trace.lines());
    if !by.is_empty() {
        let list: Vec<String> = by.iter().map(|(by, n)| format!("{by} {n}")).collect();
        println!("Provider đã trả lời (số bước): {}", list.join(", "));
    }
    if let Some(misses) = tape.map(|t| t.misses.load(Ordering::Relaxed)).filter(|n| *n > 0) {
        println!(
            "{misses} yêu cầu MCP không có trong bản ghi: lần chạy này không hoàn toàn trên dữ liệu cố định."
        );
    }
    done.map(|()| true)
}

fn score(args: Vec<String>) -> Result<bool, String> {
    let flags = Flags::parse(args, &["--labels", "--against", "--out"], &[])?;
    let labels = flags
        .get("--labels")
        .map(|f| labels(&read(Path::new(f))?))
        .transpose()?
        .unwrap_or_default();
    let of = |file: &Path| Ok::<_, String>(report(&trace::read(&read(file)?)?, &labels));
    let mut result = of(flags.file()?)?;
    if let Some(other) = flags.get("--against") {
        result.paired = Some(compare(&result.scores, &of(Path::new(other))?.scores));
    }
    print!("{}", result.text());
    if let Some(out) = flags.get("--out") {
        save(Path::new(out), &json!(result))?;
    }
    Ok(true)
}

fn shell_metrics(args: Vec<String>) -> Result<bool, String> {
    let flags = Flags::parse(args, &["--out"], &["--untraced"])?;
    let m = shell::metrics(&trace::read(&read(flags.file()?)?)?);
    let routes: Vec<String> = m.routes.iter().map(|(r, n)| format!("{r} {n}")).collect();
    println!(
        "{} lượt · {} lệnh: {}",
        m.attempts,
        m.commands,
        routes.join(" · ")
    );
    println!(
        "Lượt có gọi shell {} · có lệnh chạy {} · bị từ chối hết {} · tự tính trong đầu {}",
        m.attempts_with_shell, m.attempts_with_run, m.attempts_all_refused, m.self_computed
    );
    println!(
        "Request mỗi lượt {:.1} · thời gian lệnh: trung bình {:.0}ms, trung vị {:.0}ms, lâu nhất {:.0}ms",
        m.requests_per_attempt, m.exec_ms.mean, m.exec_ms.p50, m.exec_ms.max
    );
    println!(
        "Số gõ vào lệnh có gốc: {}",
        ot_eval::percent(m.operands.traced, m.operands.total)
    );
    if flags.has("--untraced") {
        m.operands
            .untraced
            .iter()
            .for_each(|u| println!("  {}#{} {} trong: {}", u.q, u.rep, u.value, u.command));
    }
    if let Some(out) = flags.get("--out") {
        save(Path::new(out), &json!(m))?;
    }
    Ok(true)
}

fn replay(args: Vec<String>) -> Result<bool, String> {
    let flags = Flags::parse(args, &[], &["--ask"])?;
    let commands = shell::recorded(&read(flags.file()?)?)?;
    println!("{:<28} {:>5} {:>8} {:>5}", "dạng", "chạy", "gợi ý", "hỏi");
    for (form, [run, near, ask]) in shell::replay_all(&commands) {
        println!("{form:<28} {run:>5} {near:>8} {ask:>5}");
    }
    if flags.has("--ask") {
        commands
            .iter()
            .filter(|c| shell::replay(c) == "ask")
            .for_each(|c| println!("[{}] {}", c.shell, c.command));
    }
    Ok(true)
}

fn ids(flags: &Flags) -> Result<Option<Vec<u32>>, String> {
    let parse = |list: Vec<String>| {
        list.iter()
            .map(|id| id.parse().map_err(|_| format!("--only: \"{id}\" không phải số.")))
            .collect()
    };
    flags.list("--only").map(parse).transpose()
}

async fn desk_eval(args: Vec<String>) -> Result<bool, String> {
    let flags = Flags::parse(
        args,
        &[
            "--only",
            "--playbook",
            "--size",
            "--arm",
            "--judge",
            "--max-requests",
            "--daily-cap",
            "--out",
        ],
        &["--yes"],
    )?;
    let only = ids(&flags)?;
    let mut cases = desk::cases()?;
    cases.retain(|c| {
        only.as_ref().is_none_or(|o| o.contains(&c.id))
            && flags.get("--playbook").is_none_or(|p| p == c.playbook)
    });
    let arms = match flags.get("--arm") {
        None | Some("both") => desk::Arms {
            single: true,
            desk: true,
        },
        Some("desk") => desk::Arms {
            single: false,
            desk: true,
        },
        Some("single") => desk::Arms {
            single: true,
            desk: false,
        },
        Some(_) => return Err("--arm chỉ nhận both, desk hoặc single.".into()),
    };
    let home = Home::from_env();
    let size = match flags.get("--size") {
        Some(name) => Size::parse(name).ok_or(format!("Không có quy mô \"{name}\"."))?,
        None => Settings::of(&Config::load(&home)).size,
    };
    let projected = u64::from(desk::projected(&cases, arms, size));
    println!(
        "{} ca · quy mô {} · dự kiến tối đa ~{projected} request.",
        cases.len(),
        size.as_str()
    );
    if !flags.has("--yes") {
        println!("{PLAN_ONLY}");
        return Ok(true);
    }
    let session = resolve(&home, &Override::default()).await?;
    let judge = match flags.get("--judge") {
        Some(pick) => resolve(&home, &model_named(Some(pick))?).await?,
        None => session.clone(),
    };
    // Room over the projection: retries and a long case would otherwise cut the last cases.
    let hard = flags
        .whole("--max-requests", 1)?
        .unwrap_or(projected.max(1) * 6 / 5 + 1);
    let ledger = Ledger::open(
        &home,
        &name_of(&session),
        flags.whole("--daily-cap", 1)?.unwrap_or(500),
        Some(hard),
    );
    if let Some((spent, cap)) = ledger.reached() {
        return Err(format!(
            "Đã dùng {spent}/{cap} request hôm nay: dừng trước khi chạy."
        ));
    }
    println!(
        "Model phiên {} · judge {} · trần cứng {hard} request.",
        name_of(&session),
        name_of(&judge)
    );
    let dir = temp_home()?;
    let runtime = Arc::new(Runtime::open(
        home.clone(),
        dir.path().to_owned(),
        Options::default(),
    )?);
    runtime.reload();
    unattended::answer(&runtime.permissions, "desk-eval");
    runtime.mcp.start(None).await;
    let _meter = ledger.watch();
    let eval = desk::Eval {
        runtime: runtime.clone(),
        arms,
        size,
        ledger: ledger.clone(),
        judge: judge.clone(),
    };
    let rows = eval.go(&cases).await;
    ledger.save();
    print!("\n{}", desk::report(&rows));
    let open = cases
        .iter()
        .filter(|c| c.playbook == "kiem-chung" && c.tham_chieu.is_none())
        .count();
    if open > 0 {
        println!(
            "Lưu ý: {open} ca kiem-chung chưa có tham_chieu, nên điểm chinh_xac của chúng chưa nói lên đúng/sai."
        );
    }
    if let Some((spent, cap)) = ledger.reached() {
        println!(
            "Chạm trần request ({spent}/{cap}): các ca sau đó lỗi vì bị chặn, không phải vì chất lượng."
        );
    }
    let summary = desk::summarize(&rows);
    let all = json!({ "size": size.as_str(), "session": name_of(&session), "judge": name_of(&judge), "summary": summary, "rows": rows });
    save(&out_file(&flags, &home, "desk-eval", "json"), &all)?;
    runtime.mcp.stop().await;
    Ok(true)
}

async fn auto_eval(args: Vec<String>) -> Result<bool, String> {
    let flags = Flags::parse(args, &["--model", "--only"], &["--unreachable", "--all", "--yes"])?;
    let only = ids(&flags)?;
    let mut cases = auto::cases()?;
    let all = cases.len();
    cases.retain(|c| match &only {
        Some(only) => only.contains(&c.id),
        None => flags.has("--unreachable") || c.route.is_none(),
    });
    println!(
        "{} ca (bỏ qua {} ca) · ước tính ~{} request.",
        cases.len(),
        all - cases.len(),
        auto::estimate(&cases)
    );
    if !flags.has("--yes") {
        println!("{PLAN_ONLY}");
        return Ok(true);
    }
    let home = Home::from_env();
    let config = Config::load(&home);
    let own = |key: &str| config.str(key).filter(|t| !t.is_empty()).map(str::to_owned);
    let wanted = match flags.get("--model") {
        Some(pick) => model_named(Some(pick))?,
        None => own("autoMode.model.model")
            .map(|model| Override {
                provider: own("autoMode.model.provider"),
                model: Some(model),
            })
            .unwrap_or_default(),
    };
    let target = resolve(&home, &wanted).await?;
    println!("Model duyệt: {}\n", name_of(&target));
    auto::run(
        &cases,
        Arc::new(target),
        config.get("autoMode"),
        flags.has("--all"),
    )
    .await;
    Ok(true)
}

async fn routing_eval(args: Vec<String>) -> Result<bool, String> {
    let flags = Flags::parse(args, &[], &["--all"])?;
    let dir = temp_home()?;
    let runtime = routing::harness(dir.path()).await?;
    let rows = routing::evaluate(&runtime).await?;
    rows.iter()
        .filter(|r| flags.has("--all") || !r.is_good())
        .for_each(|r| println!("{}", r.line()));
    println!();
    for split in ["dev", "heldout"] {
        println!(
            "{split:<8} {}",
            routing::summarize(rows.iter().filter(|r| r.case.split == split)).line()
        );
    }
    println!("{:<8} {}", "tất cả", routing::summarize(&rows).line());
    Ok(true)
}

/// What the live choice of skills is asked by default, so that old and new results compare.
const SKILL_CASES: [u32; 10] = [278, 279, 280, 282, 283, 284, 288, 289, 290, 291];

/// The two that ask a model to pick, one request a question.
async fn choice_eval(args: Vec<String>, agents: bool) -> Result<bool, String> {
    let (values, alone): (&[&str], &[&str]) = if agents {
        (&["--model", "--out"], &["--yes"])
    } else {
        (
            &["--model", "--out", "--only", "--tiers", "--temperature"],
            &["--yes", "--catalog-only"],
        )
    };
    let flags = Flags::parse(args, values, alone)?;
    let dir = temp_home()?;
    let runtime = routing::harness(dir.path()).await?;
    let choices = if agents {
        routing::agent_choices(&runtime)?
    } else {
        let mut cases = routing::cases()?;
        match flags.get("--only") {
            Some("all") => cases.retain(|c| c.skills.is_some()),
            Some(_) => {
                let only = ids(&flags)?.unwrap_or_default();
                cases.retain(|c| only.contains(&c.id));
            }
            None => cases.retain(|c| SKILL_CASES.contains(&c.id)),
        }
        let tier = |t: String| match t.as_str() {
            "A" => Ok(Tier::A),
            "B" => Ok(Tier::B),
            other => Err(format!("--tiers chỉ nhận A, B (nhận \"{other}\").")),
        };
        let tiers = flags
            .list("--tiers")
            .unwrap_or(vec!["A".into(), "B".into()])
            .into_iter()
            .map(tier)
            .collect::<Result<Vec<_>, _>>()?;
        routing::skill_choices(&runtime, &cases, &tiers, flags.has("--catalog-only"))?
    };
    println!("{} request.", choices.len());
    if !flags.has("--yes") {
        println!("{PLAN_ONLY}");
        return Ok(true);
    }
    let temperature = flags
        .get("--temperature")
        .unwrap_or("0")
        .parse()
        .ok()
        .filter(|t| (0.0..=2.0).contains(t))
        .ok_or("--temperature từ 0 đến 2.")?;
    let home = Home::from_env();
    let target = resolve(&home, &model_named(flags.get("--model"))?).await?;
    let (results, wrong) = routing::choose(choices, &target, temperature).await;
    println!("Đúng {}", ot_eval::percent(results.len() - wrong, results.len()));
    let kind = if agents { "agent-choice" } else { "skill-choice" };
    let all = json!({ "model": name_of(&target), "commit": commit(), "prompt_version": runtime.harness.prompts.version(), "temperature": temperature, "results": results });
    save(&out_file(&flags, &home, kind, "json"), &all)?;
    Ok(wrong == 0)
}

async fn start(mut args: Vec<String>) -> Result<bool, String> {
    if args.is_empty() {
        print!("{HELP}");
        return Ok(true);
    }
    let what = args.remove(0);
    match what.as_str() {
        "run" => run(args).await,
        "score" => score(args),
        "shell" => shell_metrics(args),
        "replay" => replay(args),
        "desk" => desk_eval(args).await,
        "auto" => auto_eval(args).await,
        "routing" => routing_eval(args).await,
        "skills" => choice_eval(args, false).await,
        "agents" => choice_eval(args, true).await,
        "help" | "--help" | "-h" => {
            print!("{HELP}");
            Ok(true)
        }
        other => Err(format!("Không có việc \"{other}\". Xem: ot-eval help")),
    }
}

/// Agents nest deep futures: the usual 1 MB of a Windows main thread is not enough.
fn main() -> ExitCode {
    if ot_core::fs::documents::is_helper() {
        return ot_core::fs::documents::serve();
    }
    let work = || {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .thread_stack_size(8 << 20)
            .enable_all()
            .build();
        let result = runtime.map_err(|e| e.to_string()).and_then(|r| {
            r.block_on(async {
                // Dropped with all it holds: servers, and the folder with a copy of the keys.
                tokio::select! {
                    done = start(std::env::args().skip(1).collect()) => done,
                    _ = tokio::signal::ctrl_c() => Err("Đã dừng.".into()),
                }
            })
        });
        match result {
            Ok(true) => ExitCode::SUCCESS,
            Ok(false) => ExitCode::FAILURE,
            Err(error) => {
                eprintln!("{error}");
                ExitCode::FAILURE
            }
        }
    };
    let thread = std::thread::Builder::new().stack_size(8 << 20).spawn(work);
    thread
        .ok()
        .and_then(|t| t.join().ok())
        .unwrap_or(ExitCode::FAILURE)
}

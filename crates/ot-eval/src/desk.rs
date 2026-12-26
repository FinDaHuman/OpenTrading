//! Does an ultradesk playbook answer better than one agent, and at what cost (ADR 0006)? Each case is answered
//! by today's default path, the main agent with every tool, and by its playbook; then a model scores both
//! without knowing which is which. Which arm is shown first alternates, so that position bias averages out.

use ot_core::agent::{Event, Outcome, run as run_turn};
use ot_core::chat::Resolved;
use ot_core::desk::playbooks;
use ot_core::desk::{Size, Start};
use ot_core::runtime::Runtime;
use ot_core::tools::def::Caller;
use ot_llm::retry::RetryOptions;
use ot_llm::{Message, Request};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashSet};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;
use tokio_util::sync::CancellationToken;

#[derive(Clone, Debug, Deserialize)]
pub struct Case {
    pub id: u32,
    pub playbook: String,
    /// What the user would type; the single agent gets exactly this.
    pub question: String,
    /// What `desk_run` would get for the same question.
    pub args: Value,
    pub size: Option<String>,
    /// Facts the judge may rely on: it has no tools, so without them accuracy on a fact check measures how sure
    /// an answer sounds. Filled in by the user from a source they trust.
    pub tham_chieu: Option<String>,
}

impl Case {
    pub fn size(&self, default: Size) -> Size {
        self.size.as_deref().and_then(Size::parse).unwrap_or(default)
    }
}

pub fn cases() -> Result<Vec<Case>, String> {
    let list: Vec<Case> = serde_json::from_str(&crate::read(&crate::fixture("desk-eval/cases.json"))?)
        .map_err(|e| e.to_string())?;
    let mut ids = HashSet::new();
    for case in &list {
        if !ids.insert(case.id) {
            return Err(format!("#{}: id trùng", case.id));
        }
        // The desk arm would refuse them otherwise.
        estimate(case, Size::Small)?;
    }
    Ok(list)
}

fn estimate(case: &Case, default: Size) -> Result<u32, String> {
    let playbook = playbooks().into_iter().find(|p| p.meta().name == case.playbook);
    let playbook = playbook.ok_or_else(|| format!("#{}: không có playbook {}", case.id, case.playbook))?;
    let args = playbook
        .parse(&case.args)
        .map_err(|e| format!("#{}: args sai: {e}", case.id))?;
    Ok(playbook.estimate(&args, case.size(default)).requests)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Arms {
    pub single: bool,
    pub desk: bool,
}

/// Requests a run may spend: the desk's own estimate, about 10 for a single answer, 1 for the judge.
pub fn projected(cases: &[Case], arms: Arms, size: Size) -> u32 {
    let of = |case: &Case| {
        let desk = if arms.desk {
            estimate(case, size).unwrap_or(0)
        } else {
            0
        };
        desk + if arms.single { 10 } else { 0 } + u32::from(arms.single && arms.desk)
    };
    cases.iter().map(of).sum()
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Arm {
    pub text: String,
    pub requests: u64,
    pub tokens: u64,
    pub seconds: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Clone, Copy, Debug, Deserialize)]
pub struct Marks {
    chinh_xac: f64,
    trich_dan: f64,
    day_du: f64,
    co_so_du_lieu: f64,
}

impl Marks {
    fn all(&self) -> [f64; 4] {
        [self.chinh_xac, self.trich_dan, self.day_du, self.co_so_du_lieu]
    }

    fn overall(&self) -> f64 {
        self.all().iter().sum::<f64>() / 4.0
    }
}

#[derive(Clone, Debug, Deserialize)]
pub struct Verdict {
    pub a: Marks,
    pub b: Marks,
    /// `a`, `b` or `hoa`.
    pub tot_hon: String,
    pub ly_do: String,
}

/// Odd cases show the desk's answer first.
pub fn desk_is_a(case: &Case) -> bool {
    case.id % 2 == 1
}

/// Without what would tell the judge which answer is the desk's: headings built in code, notes about resuming,
/// product words. Done to both answers alike.
pub fn blind(text: &str) -> String {
    let text = ot_base::re!(r"(?im)^\*\*Bảng điểm[^\n]*\(tính bằng code[^\n]*\*\*\s*$").replace_all(text, "");
    let text = ot_base::re!(r"(?im)^\*\*Kiểm chứng số liệu của hai phe:\*\*\s*$").replace_all(&text, "");
    let text = ot_base::re!(r"(?im)^.*(/desk resume|Run bị cắt|run ultradesk|desk_run|<thong_bao_desk>).*$")
        .replace_all(&text, "");
    let text = ot_base::re!(r"(?i)\b(ultradesk|playbook|subagent)\b").replace_all(&text, "");
    ot_base::re!(r"\n{3,}")
        .replace_all(&text, "\n\n")
        .trim()
        .to_owned()
}

pub fn judge_prompt(case: &Case, a: &str, b: &str) -> String {
    let mut lines = vec![
        "Bạn chấm hai câu trả lời cho cùng một câu hỏi về chứng khoán Việt Nam. Không biết câu nào do hệ thống nào viết; đừng ưu tiên câu dài hơn hay câu đứng trước.".to_owned(),
        format!("Câu hỏi: {}", case.question),
    ];
    if let Some(facts) = &case.tham_chieu {
        lines.push(format!(
            "Dữ kiện tham chiếu (đáng tin, dùng để chấm chinh_xac): {facts}"
        ));
    }
    lines.push(format!(
        "<tra_loi_a>\n{a}\n</tra_loi_a>\n<tra_loi_b>\n{b}\n</tra_loi_b>"
    ));
    lines.push(
        r#"Chấm mỗi câu trả lời theo 4 tiêu chí, mỗi tiêu chí từ 0 đến 1:
- chinh_xac: số liệu và nhận định có đúng, nhất quán, không bịa (số không có nguồn mà đáng ngờ thì trừ điểm).
- trich_dan: mỗi số quan trọng có nguồn và thời điểm.
- day_du: trả lời hết câu hỏi, nêu cả rủi ro hoặc phía ngược lại khi câu hỏi cần.
- co_so_du_lieu: kết luận dựa trên dữ liệu đã lấy, không phải ý kiến chung chung; không khuyến nghị mua bán thiếu cơ sở.
Chỉ trả về một khối JSON: {"a":{"chinh_xac":0..1,"trich_dan":0..1,"day_du":0..1,"co_so_du_lieu":0..1},"b":{…},"tot_hon":"a"|"b"|"hoa","ly_do":"một câu"}"#
            .to_owned(),
    );
    lines.join("\n")
}

/// From a fenced block, or the first `{…}`.
pub fn verdict(text: &str) -> Option<Verdict> {
    let fenced = ot_base::re!(r"```(?:json)?\s*([\s\S]*?)```")
        .captures(text)
        .map(|m| m[1].to_owned());
    let bare = text
        .find('{')
        .zip(text.rfind('}'))
        .filter(|(a, b)| a < b)
        .map(|(a, b)| text[a..=b].to_owned());
    fenced.into_iter().chain(bare).find_map(|json| {
        let v: Verdict = serde_json::from_str(&json).ok()?;
        let marks = v.a.all().into_iter().chain(v.b.all());
        let known = matches!(v.tot_hon.as_str(), "a" | "b" | "hoa");
        (known && marks.into_iter().all(|m| (0.0..=1.0).contains(&m))).then_some(v)
    })
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Row {
    pub id: u32,
    pub playbook: String,
    pub single: Option<Arm>,
    pub desk: Option<Arm>,
    /// 0–1 for the desk, then the single agent, when the judge answered.
    pub scores: Option<(f64, f64)>,
    /// `desk`, `single` or `tie`.
    pub winner: Option<&'static str>,
    pub reason: Option<String>,
    pub judge_requests: u64,
}

impl Row {
    /// None: not to be judged. An arm that failed or was cut says something about quota, not about quality.
    pub fn for_judge(&mut self, case: &Case) -> Option<String> {
        let (single, desk) = (self.single.as_ref()?, self.desk.as_ref()?);
        if single.error.is_some() || desk.error.is_some() {
            self.reason = Some("chưa chấm (hạ tầng)".into());
            return None;
        }
        if single.text.is_empty() || desk.text.is_empty() {
            return None;
        }
        let (desk, single) = (blind(&desk.text), blind(&single.text));
        Some(if desk_is_a(case) {
            judge_prompt(case, &desk, &single)
        } else {
            judge_prompt(case, &single, &desk)
        })
    }

    pub fn judged(&mut self, case: &Case, answer: &str) {
        let Some(verdict) = verdict(answer) else {
            self.reason = Some("judge không trả JSON hợp lệ".into());
            return;
        };
        let (desk, single) = if desk_is_a(case) {
            (verdict.a, verdict.b)
        } else {
            (verdict.b, verdict.a)
        };
        self.scores = Some((desk.overall(), single.overall()));
        self.winner = Some(match verdict.tot_hon.as_str() {
            "hoa" => "tie",
            best if (best == "a") == desk_is_a(case) => "desk",
            _ => "single",
        });
        self.reason = Some(verdict.ly_do);
    }

    fn line(&self) -> String {
        let arm = |arm: &Option<Arm>| match arm {
            None => "—".to_owned(),
            Some(Arm { error: Some(e), .. }) => format!("lỗi: {}", ot_base::js::head(e, 60)),
            Some(a) => format!("{} req · {}s", a.requests, a.seconds),
        };
        let winner = match self.winner {
            Some("single") => "mặc định",
            Some("tie") => "hoà",
            other => other.unwrap_or("?"),
        };
        let scores = match self.scores {
            Some((desk, single)) => format!("desk {desk:.2} vs mặc định {single:.2} → {winner}"),
            None => self.reason.clone().unwrap_or_else(|| "chưa chấm".into()),
        };
        format!(
            "#{} {}: mặc định {} · desk {} · {scores}",
            self.id,
            self.playbook,
            arm(&self.single),
            arm(&self.desk)
        )
    }
}

/// What ADR 0006 asks for, stated so that the decision is not made by eye.
pub const MIN_DELTA: f64 = 0.1;
pub const MIN_WINS: f64 = 0.6;

#[derive(Clone, Debug, Default, Serialize)]
pub struct Summary {
    pub judged: usize,
    pub desk_mean: f64,
    pub single_mean: f64,
    pub desk_wins: usize,
    pub single_wins: usize,
    pub ties: usize,
    pub desk_requests: u64,
    pub single_requests: u64,
    pub judge_requests: u64,
    pub worth: bool,
}

pub fn summarize<'a>(rows: impl IntoIterator<Item = &'a Row>) -> Summary {
    let mut out = Summary::default();
    for row in rows {
        out.desk_requests += row.desk.as_ref().map_or(0, |a| a.requests);
        out.single_requests += row.single.as_ref().map_or(0, |a| a.requests);
        out.judge_requests += row.judge_requests;
        let Some((desk, single)) = row.scores else {
            continue;
        };
        out.judged += 1;
        out.desk_mean += desk;
        out.single_mean += single;
        *match row.winner {
            Some("desk") => &mut out.desk_wins,
            Some("single") => &mut out.single_wins,
            _ => &mut out.ties,
        } += 1;
    }
    let judged = out.judged.max(1) as f64;
    out.desk_mean /= judged;
    out.single_mean /= judged;
    out.worth = out.judged > 0
        && out.desk_mean - out.single_mean >= MIN_DELTA
        && out.desk_wins as f64 / judged >= MIN_WINS;
    out
}

pub fn report(rows: &[Row]) -> String {
    let mut by: BTreeMap<&str, Vec<&Row>> = BTreeMap::new();
    rows.iter()
        .for_each(|r| by.entry(&r.playbook).or_default().push(r));
    let mut out = String::new();
    for (name, rows) in by {
        let s = summarize(rows);
        out += &format!(
            "{name:<11} chấm {} · desk {:.2} vs mặc định {:.2} · request desk {} / mặc định {}\n",
            s.judged, s.desk_mean, s.single_mean, s.desk_requests, s.single_requests
        );
    }
    let s = summarize(rows);
    out += &format!(
        "\nChấm được {}/{} ca · desk {:.2} vs mặc định {:.2} · thắng: desk {}, mặc định {}, hoà {}\n",
        s.judged,
        rows.len(),
        s.desk_mean,
        s.single_mean,
        s.desk_wins,
        s.single_wins,
        s.ties
    );
    out += &format!(
        "Request: desk {} · mặc định {} · judge {}\n",
        s.desk_requests, s.single_requests, s.judge_requests
    );
    let verdict = if s.worth { "Đạt" } else { "Chưa đạt" };
    out + &format!(
        "=> {verdict} ngưỡng ADR 0006 (chênh ≥ {MIN_DELTA}, desk thắng ≥ {:.0}%).\n",
        MIN_WINS * 100.0
    )
}

pub struct Eval {
    pub runtime: Arc<Runtime>,
    pub judge: Resolved,
    pub arms: Arms,
    pub size: Size,
    pub ledger: Arc<crate::ledger::Ledger>,
}

impl Eval {
    /// One case at a time: free tiers count requests per minute. Each part reports the requests really sent.
    pub async fn go(&self, cases: &[Case]) -> Vec<Row> {
        let mut rows = Vec::new();
        for case in cases {
            if self.ledger.reached().is_some() {
                break;
            }
            let mut row = Row {
                id: case.id,
                playbook: case.playbook.clone(),
                ..Row::default()
            };
            if self.arms.single {
                row.single = Some(self.measured(self.single(case)).await);
            }
            if self.arms.desk {
                row.desk = Some(self.measured(self.desk(case)).await);
            }
            if let Some(prompt) = row.for_judge(case) {
                let before = self.ledger.sent();
                match self.ask_judge(prompt).await {
                    Ok(text) => row.judged(case, &text),
                    Err(error) => row.reason = Some(format!("judge lỗi: {error}")),
                }
                row.judge_requests = self.ledger.sent() - before;
            }
            println!("{}", row.line());
            self.ledger.save();
            rows.push(row);
        }
        rows
    }

    async fn measured(&self, arm: impl Future<Output = Arm>) -> Arm {
        let (started, before) = (Instant::now(), self.ledger.sent());
        let arm = arm.await;
        Arm {
            requests: self.ledger.sent() - before,
            seconds: started.elapsed().as_secs(),
            ..arm
        }
    }

    async fn single(&self, case: &Case) -> Arm {
        let subagents = &self.runtime.subagents;
        let before: HashSet<String> = subagents.list().into_iter().map(|v| v.id).collect();
        let turn = self.runtime.turn(case.question.clone());
        let (cancel, capped) = (turn.cancel.clone(), self.ledger.begin());
        let errors = Arc::new(Mutex::new(Vec::new()));
        let heard = errors.clone();
        let running = run_turn(
            turn,
            Arc::new(move |event| {
                if let Event::Error { message, .. } = event {
                    heard.lock().unwrap_or_else(PoisonError::into_inner).push(message);
                }
            }),
        );
        let stop = tokio::spawn(async move {
            capped.cancelled().await;
            cancel.cancel();
        });
        let done = running.await;
        stop.abort();
        let error = errors.lock().unwrap_or_else(PoisonError::into_inner).pop();
        let mut arm = match done {
            Ok(done) => {
                let (input, output) = done.billed.unwrap_or_default();
                let cut = (done.outcome != Outcome::Completed).then(|| "lượt bị cắt".to_owned());
                Arm {
                    text: done
                        .messages
                        .last()
                        .map(|m| m.text().trim().to_owned())
                        .unwrap_or_default(),
                    tokens: input + output,
                    error: error.or(cut),
                    ..Arm::default()
                }
            }
            Err(e) => Arm {
                error: Some(e.to_string()),
                ..Arm::default()
            },
        };
        // What a skill spawned is part of the default path.
        let own = subagents
            .list()
            .into_iter()
            .filter(|v| !before.contains(&v.id) && v.desk_run.is_none());
        arm.tokens += own.map(|v| v.tokens.total()).sum::<u64>();
        arm
    }

    async fn desk(&self, case: &Case) -> Arm {
        let start = Start {
            size: Some(case.size(self.size)),
            effort: None,
        };
        let failed = |error: String| Arm {
            error: Some(error),
            ..Arm::default()
        };
        let started =
            match self
                .runtime
                .desk
                .start(&case.playbook, &case.args, start, Arc::new(Caller::default()))
            {
                Ok(started) => started,
                Err(error) => return failed(error),
            };
        let capped = self.ledger.begin();
        let (id, mut done) = (started.id, started.done);
        let view = tokio::select! {
            view = &mut done => view,
            () = capped.cancelled() => {
                self.runtime.desk.stop(&id);
                done.await
            }
        };
        let Ok(view) = view else {
            return failed("run không trả kết quả".into());
        };
        Arm {
            tokens: view.counters.tokens.total(),
            error: view.error.or(view.cut.map(|cut| format!("run bị cắt ({cut:?})"))),
            text: view.result.unwrap_or_default(),
            ..Arm::default()
        }
    }

    async fn ask_judge(&self, prompt: String) -> Result<String, ot_llm::ModelError> {
        let request = Request {
            messages: vec![Message::user(prompt)],
            temperature: Some(0.0),
            ..Request::default()
        };
        // Not retried: a daily quota's 429 must not be repeated.
        let retry = RetryOptions {
            max_retries: Some(0),
            ..RetryOptions::default()
        };
        let reply = self
            .judge
            .model(None)?
            .generate(&request, &CancellationToken::new(), &retry, None)
            .await?;
        Ok(reply.text)
    }
}

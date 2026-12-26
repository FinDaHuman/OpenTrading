//! Checks the figures of a text. One agent pulls out the claims; each is checked against data by one to three
//! independent agents with different lenses; code counts the votes. A claim nobody could check is unverified,
//! never wrong.

use super::common::{cap_list, checked, table, text, tier};
use crate::desk::sanitize::{EVIDENCE_NOTE, evidence};
use crate::desk::{Call, Desk, DeskError, Estimate, Meta, Playbook, Size};
use async_trait::async_trait;
use ot_base::{js, re};
use ot_llm::effort::Effort;
use serde::Deserialize;
use serde_json::Value;

pub struct KiemChung;

static META: Meta = Meta {
    name: "kiem-chung",
    version: "1",
    description: "Kiểm chứng các con số trong một văn bản: trích khẳng định định lượng, mỗi khẳng định được 1–3 agent độc lập đối chiếu dữ liệu, kết luận đúng / sai / chưa kiểm chứng",
    when_to_use: "The user wants the figures of an answer, report or view checked (including your own previous answer: paste it verbatim into noi_dung). Not for looking up a single figure.",
    agent_types: &["tra-cuu"],
    phases: &["Trích", "Kiểm chứng"],
};

/// Claims and votes per size.
const TIERS: [(usize, usize); 3] = [(5, 1), (10, 3), (20, 3)];
const EXTRACT_STEPS: u32 = 2;
const CHECK_STEPS: u32 = 4;
const LENSES: [&str; 3] = [
    "source data: fetch that exact metric with a tool and compare the number",
    "period and unit: is the figure for the right period, in the right unit (tỷ/triệu, %, times), computed the right way (year on year or vs the previous quarter)",
    "context: is the figure used misleadingly (skewed comparison, one-offs left out, a convenient base date)",
];

fn schema(json: &str) -> Value {
    serde_json::from_str(json).unwrap_or_default()
}

/// What a claim is called: "FPT LNST".
fn name(claim: &Value) -> String {
    match text(claim, "ma") {
        "" => text(claim, "chi_tieu").to_owned(),
        code => format!("{code} {}", text(claim, "chi_tieu")),
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
struct Check {
    ket_luan: String,
    gia_tri_tim_thay: Option<String>,
    nguon: Option<String>,
    thoi_diem: Option<String>,
    giai_thich: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Outcome {
    Right,
    Wrong,
    Unchecked,
}

impl Outcome {
    fn mark(self) -> &'static str {
        match self {
            Self::Right => "✓ đúng",
            Self::Wrong => "✘ sai",
            Self::Unchecked => "? chưa kiểm chứng",
        }
    }
}

struct Row {
    claim: Value,
    outcome: Outcome,
    valid: usize,
    errored: usize,
    /// The vote that speaks for the outcome.
    best: Option<Check>,
}

/// More than half of the votes decide, those that failed included; otherwise it is unchecked.
fn tally(claim: Value, votes: Vec<Option<Check>>) -> Row {
    let all = votes.len();
    let valid: Vec<Check> = votes.into_iter().flatten().collect();
    let most = |word: &str| valid.iter().filter(|v| v.ket_luan == word).count() * 2 > all;
    let (outcome, word) = if most("sai") {
        (Outcome::Wrong, "sai")
    } else if most("dung") {
        (Outcome::Right, "dung")
    } else {
        (Outcome::Unchecked, "")
    };
    let best = valid
        .iter()
        .find(|v| word.is_empty() || v.ket_luan == word)
        .cloned();
    Row {
        claim,
        outcome,
        valid: valid.len(),
        errored: all - valid.len(),
        best,
    }
}

fn report(rows: &[Row], votes: usize, dropped: usize) -> String {
    let count = |o: Outcome| rows.iter().filter(|r| r.outcome == o).count();
    let row = |(i, r): (usize, &Row)| {
        let part = |key: &str| Some(text(&r.claim, key)).filter(|t| !t.is_empty());
        let code = part("ma").map(|m| format!("{m} · ")).unwrap_or_default();
        let period = part("ky").map(|k| format!(" ({k})")).unwrap_or_default();
        let best = r.best.clone().unwrap_or_default();
        let source: Vec<String> = [best.nguon, best.thoi_diem]
            .into_iter()
            .flatten()
            .filter(|t| !t.is_empty())
            .collect();
        let note = if r.valid == 0 {
            "không agent nào kiểm được (lỗi hoặc hết quota)".into()
        } else {
            best.giai_thich
        };
        vec![
            Some((i + 1).to_string()),
            Some(format!(
                "{code}{}{period}: {}",
                text(&r.claim, "chi_tieu"),
                text(&r.claim, "gia_tri")
            )),
            Some(r.outcome.mark().to_owned()),
            best.gia_tri_tim_thay,
            Some(source.join(" · ")),
            Some(note),
        ]
    };
    let header = [
        "#",
        "Khẳng định",
        "Kết luận",
        "Dữ liệu tìm thấy",
        "Nguồn · thời điểm",
        "Ghi chú",
    ];
    let mut out = format!(
        "Kiểm chứng {} khẳng định định lượng ({votes} phiếu mỗi khẳng định): {} đúng, {} sai, {} chưa kiểm chứng.\n\n{}",
        rows.len(),
        count(Outcome::Right),
        count(Outcome::Wrong),
        count(Outcome::Unchecked),
        table(&header, &rows.iter().enumerate().map(row).collect::<Vec<_>>())
    );
    let failed = rows
        .iter()
        .filter(|r| r.outcome == Outcome::Unchecked && r.valid == 0)
        .count();
    if failed > 0 {
        out += &format!(
            "\n\n{failed} khẳng định chưa kiểm chứng vì agent lỗi hoặc hết quota: đây không phải kết luận \"sai\". Chạy tiếp bằng /desk resume."
        );
    }
    if dropped > 0 {
        out += &format!("\n\n{dropped} khẳng định ít quan trọng hơn không được kiểm ở quy mô này.");
    }
    out
}

fn extract_prompt(args: &Value, max: usize) -> String {
    let context = Some(text(args, "boi_canh"))
        .filter(|t| !t.is_empty())
        .map(|c| format!(" Context: {c}."))
        .unwrap_or_default();
    [
        format!("Extract at most {max} checkable QUANTITATIVE claims from the text below (financial figures, prices, ratios, growth, numeric rankings).{context}"),
        EVIDENCE_NOTE.into(),
        evidence(text(args, "noi_dung"), "text to fact-check"),
        "- Skip qualitative views, forecasts, opinions. For each claim record the ticker, metric, value with unit, period, original sentence.".into(),
        "- muc_quan_trong: cao if the text's conclusion rests on it.".into(),
        "- No tool calls needed. Return the result with tra_ket_qua.".into(),
    ]
    .join("\n")
}

fn check_prompt(claim: &Value, lens: &str, context: &str) -> String {
    let context = if context.is_empty() {
        String::new()
    } else {
        format!(" Context: {context}.")
    };
    [
        format!("Check one claim against data. Your lens: {lens}.{context}"),
        EVIDENCE_NOTE.into(),
        evidence(&js::stringify(claim), "claim extracted from the text"),
        "- Get the figures with read tools (financial statements, ratios, prices for the exact period). Record the value found, the source, the time.".into(),
        "- ket_luan=sai when clearly off (beyond rounding), wrong period or wrong unit; dung when it matches; khong_kiem_duoc when there is no data to check against — never guess.".into(),
        "Return the result with tra_ket_qua.".into(),
    ]
    .join("\n")
}

#[async_trait]
impl Playbook for KiemChung {
    fn meta(&self) -> &Meta {
        &META
    }

    fn parse(&self, args: &Value) -> Result<Value, String> {
        Ok(checked("kiem_chung", args)?.into())
    }

    fn estimate(&self, _: &Value, size: Size) -> Estimate {
        let (claims, votes) = TIERS[tier(size)];
        let checks = (claims * votes) as u32;
        Estimate {
            agents: 1 + checks,
            requests: EXTRACT_STEPS + checks * CHECK_STEPS,
        }
    }

    fn summarize(&self, args: &Value) -> String {
        let text = text(args, "noi_dung");
        let more = if js::len(text) > 60 { "…" } else { "" };
        format!("{}{more}", js::head(&re!(r"\s+").replace_all(text, " "), 60))
    }

    async fn run(&self, desk: Desk) -> Result<String, DeskError> {
        let (max, votes) = TIERS[tier(desk.size)];
        desk.phase("Trích");
        let found = desk
            .agent(Call {
                prompt: extract_prompt(&desk.args, max),
                label: "trích khẳng định".into(),
                kind: Some("tra-cuu"),
                schema: Some(schema(include_str!("../schemas/claims.json"))),
                effort: Some(Effort::Low),
                max_steps: Some(EXTRACT_STEPS),
                ..Call::default()
            })
            .await?;
        // Most important first; within a level, as in the text.
        let mut ordered: Vec<Value> = found["claims"].as_array().cloned().unwrap_or_default();
        ordered.sort_by_key(|c| {
            ["cao", "vua", "thap"]
                .iter()
                .position(|w| *w == text(c, "muc_quan_trong"))
        });
        let claims = cap_list(&desk, &ordered, max, "khẳng định", name);
        if claims.is_empty() {
            return Ok("Không tìm thấy khẳng định định lượng nào kiểm chứng được trong văn bản.".into());
        }

        desk.phase("Kiểm chứng");
        let context = text(&desk.args, "boi_canh");
        let check = async |i: usize, claim: &Value, vote: usize| {
            let ballot = if votes > 1 {
                format!(" phiếu {}", vote + 1)
            } else {
                String::new()
            };
            let answer = desk
                .agent(Call {
                    prompt: check_prompt(claim, LENSES[vote % LENSES.len()], context),
                    label: format!("kiểm #{}{ballot}: {}", i + 1, name(claim)),
                    kind: Some("tra-cuu"),
                    schema: Some(schema(include_str!("../schemas/check.json"))),
                    max_steps: Some(CHECK_STEPS),
                    ..Call::default()
                })
                .await?;
            serde_json::from_value::<Check>(answer).map_err(|e| DeskError::Failed(e.to_string()))
        };
        let judge = async |i: usize, claim: &Value| {
            Ok(tally(
                claim.clone(),
                desk.all((0..votes).map(|vote| check(i, claim, vote))).await,
            ))
        };
        let rows: Vec<Row> = desk
            .all(claims.iter().enumerate().map(|(i, claim)| judge(i, claim)))
            .await
            .into_iter()
            .flatten()
            .collect();
        for r in &rows {
            let lost = if r.errored > 0 {
                format!(" ({} phiếu lỗi)", r.errored)
            } else {
                String::new()
            };
            desk.log(&format!("{}: {}{lost}", r.outcome.mark(), name(&r.claim)));
        }
        Ok(report(&rows, votes, ordered.len() - claims.len()))
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use ot_golden::{check_plain, plain};

    #[test]
    fn as_before() {
        let module = "core/desk/playbooks/kiem-chung";
        let read = |v: &Value| (!v.is_null()).then(|| serde_json::from_value::<Check>(plain(v)).unwrap());
        let word = |o: Outcome| match o {
            Outcome::Right => "dung",
            Outcome::Wrong => "sai",
            Outcome::Unchecked => "chua_kiem_chung",
        };
        for case in ot_golden::calls(module, "tally") {
            let row = tally(
                Value::Null,
                case.args[0].as_array().unwrap().iter().map(read).collect(),
            );
            let old = case.outcome.unwrap();
            assert_eq!(
                (word(row.outcome), row.valid as u64, row.errored as u64),
                (
                    old["outcome"].as_str().unwrap(),
                    old["valid"].as_u64().unwrap(),
                    old["errored"].as_u64().unwrap()
                )
            );
        }
        check_plain(module, "report", |a| {
            let count = |v: &Value| v.as_u64().unwrap() as usize;
            let row = |r: &Value| Row {
                claim: plain(&r["claim"]),
                outcome: [Outcome::Right, Outcome::Wrong, Outcome::Unchecked]
                    .into_iter()
                    .find(|o| word(*o) == r["outcome"])
                    .unwrap(),
                valid: count(&r["valid"]),
                errored: count(&r["errored"]),
                best: r.get("best").filter(|b| b["ket_luan"].is_string()).and_then(read),
            };
            report(
                &a[0].as_array().unwrap().iter().map(row).collect::<Vec<_>>(),
                count(&a[1]),
                count(&a[2]),
            )
            .into()
        });
    }
}

//! A debate on one ticker (the shape of TauricResearch/TradingAgents, driven by code). Analysts report; the
//! bull and the bear open, then rebut each other; at the largest size the figures both lean on are checked; a
//! referee weighs the evidence and makes the call, when the evidence supports one.

use super::common::{checked, text, tier, to_tickers};
use super::kiem_chung::KiemChung;
use crate::desk::sanitize::{EVIDENCE_NOTE, evidence};
use crate::desk::{Call, Desk, DeskError, Estimate, Meta, Playbook, Size};
use async_trait::async_trait;
use ot_base::js;
use serde_json::{Value, json};

pub struct TranhBien;

static META: Meta = Meta {
    name: "tranh-bien",
    version: "1",
    description: "Tranh biện một mã: các analyst báo cáo song song, phe lạc quan và thận trọng phản bác nhau, trọng tài đưa ra kịch bản và khuyến nghị",
    when_to_use: "A multi-angle analysis of one ticker with a bull/bear debate, e.g. \"FPT có đáng giữ không, nhìn cả hai phía\". Not for one-dimensional questions (only RSI, only P/E).",
    agent_types: &[
        "co-ban", "dinh-gia", "tin-tuc", "ky-thuat", "vi-mo", "bull", "bear", "tong-hop",
    ],
    phases: &["Phân tích", "Tranh luận", "Trọng tài"],
};

const ANALYSTS: [(&str, &str); 5] = [
    (
        "co-ban",
        "fundamentals: earnings quality, cash flow, financial health",
    ),
    ("dinh-gia", "valuation: the fair-value range and margin of safety"),
    ("tin-tuc", "news and events of the last 30 days"),
    ("ky-thuat", "technicals: trend, momentum, invalidation point"),
    ("vi-mo", "macro: tailwind or headwind for this ticker"),
];

struct Tier {
    analysts: usize,
    analyst_steps: u32,
    rounds: u32,
    check: bool,
    judge_steps: u32,
}

const TIERS: [Tier; 3] = [
    Tier {
        analysts: 3,
        analyst_steps: 6,
        rounds: 0,
        check: false,
        judge_steps: 4,
    },
    Tier {
        analysts: 5,
        analyst_steps: 6,
        rounds: 1,
        check: false,
        judge_steps: 4,
    },
    Tier {
        analysts: 5,
        analyst_steps: 8,
        rounds: 2,
        check: true,
        judge_steps: 6,
    },
];
const DEBATE_STEPS: u32 = 4;

fn analyst_prompt(role: &str, args: &Value) -> String {
    let asked = text(args, "cau_hoi");
    let asked = if asked.is_empty() {
        String::new()
    } else {
        format!(" The user cares about: {asked}.")
    };
    format!(
        "Analyse {} from the angle of {role}.{asked}
- Call the fewest tools that let you conclude; call independent tools together. Load a skill only when truly needed.
- Report in at most 12 lines: a one-sentence conclusion, then points with numbers. Every number with its source and time. If data is missing, say so; never estimate.
- The bull and bear sides will use this report as evidence: state only the facts and your angle's assessment; leave the buy/hold/sell call to the referee.",
        text(args, "ticker")
    )
}

fn opening_prompt(side: &str, ticker: &str, reports: &str) -> String {
    let case = if side == "bull" {
        "bull case (the price may rise)"
    } else {
        "bear case (downside risk)"
    };
    format!(
        "Build the strongest {case} for {ticker} from the reports below.
{EVIDENCE_NOTE}
{reports}
- 4–6 points, each citing evidence (number, source, time) from the reports; at most 1–2 tools to check a disputed number.
- Say clearly what would make your case wrong. Leave the buy/hold/sell call to the referee."
    )
}

fn rebuttal_prompt(side: &str, ticker: &str, round: u32, mine: &str, theirs: &str) -> String {
    let other = if side == "bull" { "bear" } else { "bull" };
    format!(
        "Rebuttal round {round} on {ticker}. You are the {side} side.
{EVIDENCE_NOTE}
{}
{}
- Break each of the other side's strongest points with specific figures; concede the points of theirs that hold.
- Update your case (at most 10 lines). Never repeat the previous round verbatim; leave the buy/hold/sell call to the referee.",
        evidence(mine, "your latest case"),
        evidence(theirs, &format!("the {other} side's latest case"))
    )
}

fn judge_prompt(
    args: &Value,
    reports: &str,
    sides: [&[String]; 2],
    check: Option<&str>,
    missing: &[&str],
) -> String {
    let asked = text(args, "cau_hoi");
    let asked = if asked.is_empty() {
        String::new()
    } else {
        format!(" (the user asks: {asked})")
    };
    let mut parts = vec![
        format!(
            "Referee the debate on {}{asked}. Weigh the evidence; do not side with whoever spoke last.",
            text(args, "ticker")
        ),
        EVIDENCE_NOTE.into(),
        reports.to_owned(),
    ];
    for (side, turns) in ["bull", "bear"].into_iter().zip(sides) {
        parts.extend(turns.iter().enumerate().map(|(i, t)| {
            evidence(
                t,
                &if i == 0 {
                    format!("{side} opening")
                } else {
                    format!("{side} round {i}")
                },
            )
        }));
    }
    parts.extend(check.map(|c| evidence(c, "fact-check of both sides' figures")));
    let lost = if missing.is_empty() {
        String::new()
    } else {
        format!("missing {} reports; ", missing.join(", "))
    };
    parts.push(format!(
        "Write in Vietnamese, concisely:
1. The main scenario (nghiêng tăng / giảm / đi ngang) and confidence (cao / trung bình / thấp), with 2–3 deciding pieces of evidence (number, source, time).
2. Three scenarios tích cực / cơ sở / tiêu cực: qualitative likelihood, triggers, milestones to watch.
3. Each side's strongest point that still stands; say clearly which figures the fact-check found wrong.
4. Limits: {lost}which data is old or unchecked.
5. The call (mua / giữ / bán / chờ), unless the user's question is not about what to do: the evidence it rests on, its main risks, what would make it wrong. Any price level comes from the reports' figures. If the evidence is balanced or too thin, say it does not support a call instead of picking one."
    ));
    parts.join("\n")
}

/// The text of an agent that wrote something.
fn wrote(answer: Option<String>) -> Option<String> {
    answer.filter(|t| !t.is_empty())
}

#[async_trait]
impl Playbook for TranhBien {
    fn meta(&self) -> &Meta {
        &META
    }

    fn parse(&self, args: &Value) -> Result<Value, String> {
        let mut args = Value::from(checked("tranh_bien", args)?);
        to_tickers("ticker", &mut args["ticker"])?;
        Ok(args)
    }

    fn estimate(&self, _: &Value, size: Size) -> Estimate {
        let tier = &TIERS[tier(size)];
        let analysts = tier.analysts as u32;
        let debaters = 2 * (1 + tier.rounds);
        // From its own numbers, so the two cannot drift apart.
        let check = if tier.check {
            KiemChung.estimate(&Value::Null, Size::Small)
        } else {
            Estimate::default()
        };
        Estimate {
            agents: analysts + debaters + check.agents + 1,
            requests: analysts * tier.analyst_steps
                + debaters * DEBATE_STEPS
                + check.requests
                + tier.judge_steps,
        }
    }

    fn summarize(&self, args: &Value) -> String {
        let asked = text(args, "cau_hoi");
        let more = if asked.is_empty() {
            String::new()
        } else {
            format!(" · {asked}")
        };
        format!("{}{more}", text(args, "ticker"))
    }

    async fn run(&self, desk: Desk) -> Result<String, DeskError> {
        let tier = &TIERS[tier(desk.size)];
        let ticker = text(&desk.args, "ticker");
        let analysts = &ANALYSTS[..tier.analysts];

        desk.phase("Phân tích");
        let analyse = async |kind: &'static str, role: &str| {
            let call = Call {
                prompt: analyst_prompt(role, &desk.args),
                label: format!("{kind} {ticker}"),
                kind: Some(kind),
                max_steps: Some(tier.analyst_steps),
                ..Call::default()
            };
            desk.text(call).await
        };
        let results: Vec<Option<String>> = desk
            .all(analysts.iter().map(|(kind, role)| analyse(kind, role)))
            .await
            .into_iter()
            .map(wrote)
            .collect();
        let missing: Vec<&str> = analysts
            .iter()
            .zip(&results)
            .filter(|(_, r)| r.is_none())
            .map(|((kind, _), _)| *kind)
            .collect();
        if !missing.is_empty() {
            desk.log(&format!("Thiếu báo cáo: {}", missing.join(", ")));
        }
        if missing.len() == analysts.len() {
            return Err(DeskError::Failed(format!(
                "No analyst report on {ticker} could be fetched: not enough evidence for a debate. The user can continue with /desk resume."
            )));
        }
        let reports: Vec<String> = analysts
            .iter()
            .zip(&results)
            .filter_map(|((kind, _), r)| Some(evidence(r.as_ref()?, &format!("{kind} report"))))
            .collect();
        let reports = reports.join("\n");

        desk.phase("Tranh luận");
        let speak = async |side: &'static str, prompt: String, label: String| {
            desk.text(Call {
                prompt,
                label,
                kind: Some(side),
                max_steps: Some(DEBATE_STEPS),
                ..Call::default()
            })
            .await
        };
        let sides = ["bull", "bear"];
        let opened = desk
            .all(sides.map(|side| {
                speak(
                    side,
                    opening_prompt(side, ticker, &reports),
                    format!("{side} mở màn {ticker}"),
                )
            }))
            .await;
        let mut cases: Vec<Vec<String>> = opened
            .into_iter()
            .map(|c| wrote(c).into_iter().collect())
            .collect();
        for round in 1..=tier.rounds {
            let (Some(bull), Some(bear)) = (cases[0].last().cloned(), cases[1].last().cloned()) else {
                break;
            };
            if desk.stopping() {
                break;
            }
            let turns = [("bull", &bull, &bear), ("bear", &bear, &bull)];
            let said = desk
                .all(turns.map(|(side, mine, theirs)| {
                    speak(
                        side,
                        rebuttal_prompt(side, ticker, round, mine, theirs),
                        format!("{side} vòng {round}"),
                    )
                }))
                .await;
            for (case, turn) in cases.iter_mut().zip(said) {
                case.extend(wrote(turn));
            }
        }
        if cases.iter().all(Vec::is_empty) {
            desk.log("Cả hai phe đều lỗi: trọng tài chỉ dựa vào báo cáo analyst.");
        }

        // The numbers both sides lean on, checked at the smallest size.
        let last: Vec<&str> = cases
            .iter()
            .filter_map(|c| c.last())
            .map(String::as_str)
            .collect();
        let mut check = None;
        if tier.check && !desk.stopping() && !last.is_empty() {
            let said = last.join("\n\n");
            if js::len(&said) < 40 {
                desk.log("Lập luận quá ngắn để kiểm chứng số liệu.");
            } else {
                let args =
                    json!({ "noi_dung": js::head(&said, 30_000), "boi_canh": format!("ticker {ticker}") });
                check = desk.playbook("kiem-chung", &args, Size::Small).await.ok();
            }
        }

        let named = [("Lạc quan", &cases[0]), ("Thận trọng", &cases[1])];
        if desk.stopping() {
            let said = named
                .iter()
                .flat_map(|(name, turns)| turns.iter().map(move |t| format!("**{name}:** {t}")));
            return Ok(
                std::iter::once("Run bị cắt trước bước trọng tài. Lập luận đã có:".to_owned())
                    .chain(said)
                    .collect::<Vec<_>>()
                    .join("\n\n"),
            );
        }
        desk.phase("Trọng tài");
        let prompt = judge_prompt(
            &desk.args,
            &reports,
            [&cases[0], &cases[1]],
            check.as_deref(),
            &missing,
        );
        let verdict = desk
            .text(Call {
                prompt,
                label: format!("trọng tài {ticker}"),
                kind: Some("tong-hop"),
                max_steps: Some(tier.judge_steps),
                ..Call::default()
            })
            .await;
        let tail = check
            .map(|c| format!("\n\n**Kiểm chứng số liệu của hai phe:**\n\n{c}"))
            .unwrap_or_default();
        if let Some(verdict) = wrote(verdict.ok()) {
            return Ok(verdict + &tail);
        }
        let said = named
            .iter()
            .filter_map(|(name, turns)| Some(format!("**{name}:** {}", turns.last()?)));
        let said = std::iter::once("Bước trọng tài lỗi; lập luận cuối của hai phe:".to_owned())
            .chain(said)
            .collect::<Vec<_>>();
        Ok(said.join("\n\n") + &tail)
    }
}

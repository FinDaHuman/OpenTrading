//! Screens and ranks tickers. Each gets a fundamentals scorecard; code ranks them (weighted scores for a few,
//! mixed with z-scores for many); the first ones are challenged by independent agents; a referee writes.

use super::common::{
    by_text, cap_list, card_for, checked, list_summary, num, rounded, table, text, tier, to_tickers, unique,
};
use crate::desk::sanitize::{EVIDENCE_NOTE, evidence};
use crate::desk::{Call, Desk, DeskError, Estimate, Meta, Playbook, Size};
use crate::skills::catalog::fold;
use async_trait::async_trait;
use ot_base::{js, re};
use ot_llm::effort::Effort;
use serde_json::{Map, Value, json};

pub struct SangLoc;

static META: Meta = Meta {
    name: "sang-loc",
    version: "1",
    description: "Sàng lọc và xếp hạng nhiều mã: thẻ điểm cơ bản từng mã (song song), xếp hạng bằng code, phản biện các mã dẫn đầu, bảng xếp hạng kèm kịch bản",
    when_to_use: "Compare, rank or filter 2 or more tickers on fundamentals/valuation (e.g. 8 bank tickers, the VN30 basket by ROE). Not for 1 ticker.",
    agent_types: &["co-ban", "phan-bien", "tong-hop"],
    phases: &["Thu thập", "Kiểm chứng", "Tổng hợp"],
};

/// Tickers, how many of the first are challenged, and by how many agents, per size.
const TIERS: [(usize, usize, usize); 3] = [(5, 0, 0), (10, 3, 1), (30, 5, 3)];
const STEPS: u32 = 6;
const LENSES: [&str; 3] = [
    "source data (recheck each number with a tool)",
    "against the sector (are the scores reasonable)",
    "earnings quality (real or paper profit, one-offs)",
];

pub fn scorecard_schema() -> Option<Value> {
    serde_json::from_str(include_str!("../schemas/scorecard.json")).ok()
}

/// A scorecard, kept as the agent wrote it: later prompts quote it whole.
#[derive(Clone, Debug)]
pub struct Ranked {
    pub card: Value,
    pub score: f64,
    pub note: Option<String>,
}

fn metric(card: &Value, name: &str) -> Option<f64> {
    card["chi_so"][name].as_f64()
}

/// Weights of quality, valuation, growth and health, from the user's own words.
fn weights(criteria: &str) -> [(&'static str, f64); 4] {
    let t = fold(criteria);
    let weight = |hit: bool| if hit { 2.0 } else { 1.0 };
    [
        (
            "chat_luong",
            weight(re!("chat luong|roe|bien|loi nhuan").is_match(&t)),
        ),
        (
            "dinh_gia",
            weight(re!(r"dinh gia|(?-u:\b)re(?-u:\b)|p/?e|p/?b|gia tri").is_match(&t)),
        ),
        ("tang_truong", weight(re!("tang truong|growth").is_match(&t))),
        (
            "suc_khoe",
            weight(re!(r"suc khoe|(?-u:\b)no(?-u:\b)|no vay|an toan|dong tien").is_match(&t)),
        ),
    ]
}

/// With more than ten tickers the weighted card is mixed half and half with z-scores of the raw ratios; with a
/// handful those are noise.
pub fn rank(cards: Vec<Value>, criteria: &str) -> Vec<Ranked> {
    let weights = weights(criteria);
    let total: f64 = weights.iter().map(|(_, w)| w).sum();
    let base = |c: &Value| {
        weights
            .iter()
            .map(|(k, w)| c["diem"][k].as_f64().unwrap_or(0.0) * w)
            .sum::<f64>()
            / total
    };
    let mut ranked: Vec<Ranked> = cards
        .iter()
        .map(|card| Ranked {
            card: card.clone(),
            score: base(card),
            note: None,
        })
        .collect();
    if cards.len() > 10 {
        // Higher is better for the first four, lower for the rest; a negative P/E says nothing.
        let keys = [
            ("roe", 1.0),
            ("tang_truong_lnst", 1.0),
            ("bien_gop", 1.0),
            ("ocf_lnst", 1.0),
            ("pe", -1.0),
            ("pb", -1.0),
            ("no_vay_von_chu", -1.0),
        ];
        let mut scores: Vec<Vec<f64>> = vec![Vec::new(); cards.len()];
        for (key, sign) in keys {
            let value = |c: &Value| metric(c, key).filter(|v| key != "pe" || *v > 0.0);
            let values: Vec<f64> = cards.iter().filter_map(value).collect();
            let n = values.len() as f64;
            let mean = values.iter().sum::<f64>() / n;
            let sd = (values.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / n).sqrt();
            if values.len() < 3 || sd == 0.0 {
                continue;
            }
            for (card, scores) in cards.iter().zip(&mut scores) {
                scores.extend(value(card).map(|v| (sign * (v - mean) / sd).clamp(-3.0, 3.0)));
            }
        }
        for (r, z) in ranked.iter_mut().zip(scores) {
            let mean = z.iter().sum::<f64>() / z.len() as f64;
            let measured = if z.is_empty() {
                r.score
            } else {
                (5.0 + 1.5 * mean).clamp(0.0, 10.0)
            };
            r.score = f64::midpoint(r.score, measured);
        }
    }
    let roe = |r: &Ranked| metric(&r.card, "roe").unwrap_or(f64::NEG_INFINITY);
    ranked.sort_by(|a, b| {
        b.score
            .total_cmp(&a.score)
            .then_with(|| roe(b).total_cmp(&roe(a)))
            .then_with(|| by_text(text(&a.card, "ticker"), text(&b.card, "ticker")))
    });
    ranked
}

/// The ranking from code: kept under the referee's text, and the whole result when it fails.
pub fn ranking_table(rows: &[Ranked]) -> String {
    let header = [
        "Hạng",
        "Mã",
        "Điểm",
        "P/E",
        "P/B",
        "ROE %",
        "Tăng trưởng LNST %",
        "Dữ liệu",
        "Ghi chú",
    ];
    let row = |(i, r): (usize, &Ranked)| {
        let cell = |key: &str| num(metric(&r.card, key), 1);
        let own = |key: &str| Some(text(&r.card, key).to_owned());
        vec![
            Some((i + 1).to_string()),
            own("ticker"),
            num(Some(r.score), 1),
            cell("pe"),
            cell("pb"),
            cell("roe"),
            cell("tang_truong_lnst"),
            own("data_time"),
            r.note.clone(),
        ]
    };
    table(&header, &rows.iter().enumerate().map(row).collect::<Vec<_>>())
}

/// The ranked cards as one JSON list for a referee.
pub fn ranked_json(rows: &[Ranked]) -> String {
    let row = |(i, r): (usize, &Ranked)| {
        let mut out = Map::from_iter([
            ("hang".to_owned(), json!(i + 1)),
            ("tong_diem".to_owned(), json!(rounded(r.score, 1))),
        ]);
        out.extend(r.card.as_object().cloned().unwrap_or_default());
        out.extend(r.note.clone().map(|note| ("phan_bien".to_owned(), note.into())));
        Value::Object(out)
    };
    js::stringify(&rows.iter().enumerate().map(row).collect())
}

/// Every scorecard, about the ticker it was asked for.
pub fn relabel(mut card: Value, ticker: &str) -> Value {
    card["ticker"] = ticker.into();
    card
}

fn card_prompt(ticker: &str, criteria: &str) -> String {
    let stress = if criteria.is_empty() {
        String::new()
    } else {
        format!("; the user stresses: {criteria}")
    };
    format!(
        "Build a fundamentals scorecard for {ticker}{stress}.
How:
- Get the latest figures with read tools: P/E, P/B, ROE, gross margin, borrowings/equity (vn_fundamentals or financial_ratios); year-on-year net profit growth and 4 quarters of operating cash flow (financial_statements). Call independent tools together.
- Load no skills and analyse nothing beyond the scorecard. A number you cannot get stays null and goes into thieu_du_lieu; never estimate.
- Score each dimension 0–10 against the ticker's sector level: chat_luong (ROE, margins, whether profit is real cash), dinh_gia (10 = cheap vs its history and sector), tang_truong (latest net profit, revenue), suc_khoe (borrowings, operating cash flow vs net profit).
- data_time is the time of the latest figures; nguon is the tools or sources used.
Return the result with tra_ket_qua."
    )
}

fn verify_prompt(r: &Ranked, place: usize, n: usize, lens: &str) -> String {
    format!(
        "Challenge the scorecard of {}, ranked {place}/{n} (score {}). Your lens: {lens}.
{EVIDENCE_NOTE}
{}
- Recheck with tools the 2–3 figures that decide the rank (P/E, ROE, net profit growth…). Wrong or mismatched-period figures go into so_lieu_sai with the correct value, source, time.
- giu_nguyen=true only when those figures match and the scores are reasonable; in doubt, false. dieu_chinh is the plus/minus (−3..3) to the total score.
Return the result with tra_ket_qua.",
        text(&r.card, "ticker"),
        num(Some(r.score), 1).unwrap_or_default(),
        evidence(&js::stringify(&r.card), "scorecard built by another agent")
    )
}

fn referee_prompt(rows: &[Ranked], criteria: &str, missing: &[String], challenged: bool) -> String {
    let wanted = if criteria.is_empty() {
        String::new()
    } else {
        format!(" (criteria: {criteria})")
    };
    let lost = (!missing.is_empty()).then(|| format!("could not get data for {}", missing.join(", ")));
    let unverified = (!challenged).then(|| "the ranking was not challenged at this size".to_owned());
    let limits: Vec<String> = [
        lost,
        unverified,
        Some("figures missing from the scorecards".into()),
    ]
    .into_iter()
    .flatten()
    .collect();
    format!(
        "Write the screening result for {} tickers for the user{wanted}. The ranking is already computed; do not re-rank.
{EVIDENCE_NOTE}
{}
Write in Vietnamese, concisely:
1. The ranking table: rank, ticker, score, P/E, P/B, ROE, net profit growth, a short note (main strength or risk; say if it was challenged). One line of source and data time under the table.
2. Where the top group stands out, where the bottom group is weak (2–4 bullets, with numbers).
3. Scenarios for the top group: tích cực / cơ sở / tiêu cực, each with its triggers.
4. Limits: {}.
5. The call, only when the criteria ask what to buy, hold or avoid: which of the top tickers to buy, wait for or avoid, following the ranking, with the reason, main risks and what would make it wrong. If the scorecards are too thin, say they do not support a call instead of picking one.
Call no tools, unless you need to check a conflicting number.",
        rows.len(),
        evidence(&ranked_json(rows), "scorecards and challenge results"),
        limits.join("; ")
    )
}

/// How the challenges change a ranked ticker: the average adjustment, and what the table says.
fn judged(votes: &[Value]) -> (f64, String) {
    let n = votes.len();
    if n == 0 {
        return (0.0, "chưa phản biện được (agent lỗi)".into());
    }
    let refuted = votes.iter().filter(|v| v["giu_nguyen"] != true).count();
    let adjust = votes.iter().filter_map(|v| v["dieu_chinh"].as_f64()).sum::<f64>() / n as f64;
    if refuted * 2 < n {
        return (adjust, format!("giữ hạng ({}/{n})", n - refuted));
    }
    let wrong = votes
        .iter()
        .flat_map(|v| v["so_lieu_sai"].as_array().into_iter().flatten())
        .filter_map(Value::as_str);
    let wrong: Vec<&str> = wrong.take(2).collect();
    let wrong = if wrong.is_empty() {
        String::new()
    } else {
        format!(": {}", wrong.join("; "))
    };
    (adjust, format!("bị phản biện ({refuted}/{n}){wrong}"))
}

#[async_trait]
impl Playbook for SangLoc {
    fn meta(&self) -> &Meta {
        &META
    }

    fn parse(&self, args: &Value) -> Result<Value, String> {
        let mut args = Value::from(checked("sang_loc", args)?);
        to_tickers("tickers", &mut args["tickers"])?;
        Ok(args)
    }

    fn estimate(&self, args: &Value, size: Size) -> Estimate {
        let (tickers, top, votes) = TIERS[tier(size)];
        let n = unique(&args["tickers"]).len().min(tickers);
        let agents = (n + top.min(n) * votes) as u32 + 1;
        Estimate {
            agents,
            requests: agents * STEPS,
        }
    }

    fn summarize(&self, args: &Value) -> String {
        let criteria = text(args, "tieu_chi");
        let more = if criteria.is_empty() {
            String::new()
        } else {
            format!(" · {criteria}")
        };
        list_summary(&unique(&args["tickers"]), "mã") + &more
    }

    async fn run(&self, desk: Desk) -> Result<String, DeskError> {
        let (max, top, votes) = TIERS[tier(desk.size)];
        let criteria = text(&desk.args, "tieu_chi");
        let tickers = cap_list(&desk, &unique(&desk.args["tickers"]), max, "mã", Clone::clone);

        desk.phase("Thu thập");
        let card = async |ticker: &String| {
            let call = Call {
                prompt: card_prompt(ticker, criteria),
                label: format!("thẻ điểm {ticker}"),
                kind: Some("co-ban"),
                schema: scorecard_schema(),
                effort: Some(Effort::Low),
                max_steps: Some(STEPS),
                accept: Some(card_for(ticker)),
                ..Call::default()
            };
            Ok(relabel(desk.agent(call).await?, ticker))
        };
        let cards = desk.all(tickers.iter().map(card)).await;
        let missing: Vec<String> = tickers
            .iter()
            .zip(&cards)
            .filter(|(_, c)| c.is_none())
            .map(|(t, _)| t.clone())
            .collect();
        let valid: Vec<Value> = cards.into_iter().flatten().collect();
        if !missing.is_empty() {
            desk.log(&format!("Không lấy được thẻ điểm: {}", missing.join(", ")));
        }
        if valid.len() < 2 {
            let lost = if missing.is_empty() {
                String::new()
            } else {
                format!(" (missing {})", missing.join(", "))
            };
            return Err(DeskError::Failed(format!(
                "Not enough data to screen: only {}/{} scorecards{lost}. The quota may be exhausted or a data source failed; the user can continue with /desk resume.",
                valid.len(),
                tickers.len()
            )));
        }
        let n = valid.len();
        let mut ranked = rank(valid, criteria);
        desk.log(&if n > 10 {
            format!("Xếp hạng {n} mã: điểm thẻ kết hợp z-score các chỉ số.")
        } else {
            format!("Xếp hạng {n} mã theo điểm thẻ có trọng số.")
        });

        if top > 0 && !desk.stopping() {
            desk.phase("Kiểm chứng");
            let refute = async |place: usize, r: &Ranked, vote: usize| {
                desk.agent(Call {
                    prompt: verify_prompt(r, place + 1, n, LENSES[vote % LENSES.len()]),
                    label: format!("phản biện {} #{}", text(&r.card, "ticker"), vote + 1),
                    kind: Some("phan-bien"),
                    schema: serde_json::from_str(include_str!("../schemas/verdict.json")).ok(),
                    effort: Some(Effort::High),
                    max_steps: Some(STEPS),
                    ..Call::default()
                })
                .await
            };
            let judge = async |place: usize, r: &Ranked| {
                Ok(desk
                    .all((0..votes).map(|vote| refute(place, r, vote)))
                    .await
                    .into_iter()
                    .flatten()
                    .collect::<Vec<_>>())
            };
            let verdicts = desk
                .all(
                    ranked
                        .iter()
                        .take(top)
                        .enumerate()
                        .map(|(place, r)| judge(place, r)),
                )
                .await;
            for (r, votes) in ranked.iter_mut().zip(verdicts.into_iter().flatten()) {
                let (adjust, note) = judged(&votes);
                (r.score, r.note) = ((r.score + adjust).clamp(0.0, 10.0), Some(note));
            }
            ranked.sort_by(|a, b| {
                b.score
                    .total_cmp(&a.score)
                    .then_with(|| by_text(text(&a.card, "ticker"), text(&b.card, "ticker")))
            });
        }

        let table = ranking_table(&ranked);
        if desk.stopping() {
            return Ok(format!(
                "Run bị cắt trước bước tổng hợp. Bảng xếp hạng theo thẻ điểm:\n\n{table}"
            ));
        }
        desk.phase("Tổng hợp");
        let report = desk
            .text(Call {
                prompt: referee_prompt(&ranked, criteria, &missing, votes > 0),
                label: "tổng hợp xếp hạng".into(),
                kind: Some("tong-hop"),
                max_steps: Some(STEPS),
                ..Call::default()
            })
            .await;
        Ok(match report {
            Ok(report) if !report.is_empty() => {
                format!("{report}\n\n**Bảng điểm (tính bằng code, để đối chiếu):**\n\n{table}")
            }
            _ => format!("Bước tổng hợp lỗi; bảng xếp hạng theo thẻ điểm:\n\n{table}"),
        })
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use ot_golden::{check_plain, plain};

    #[test]
    fn as_before() {
        let module = "core/desk/playbooks/sang-loc";
        check_plain(module, "weights", |a| {
            Value::Object(
                weights(a[0].as_str().unwrap_or_default())
                    .into_iter()
                    .map(|(k, w)| (k.to_owned(), json!(w as u32)))
                    .collect(),
            )
        });
        for case in ot_golden::calls(module, "rank") {
            let cards = plain(&case.args[0]).as_array().unwrap().clone();
            let got = rank(
                cards,
                case.args.get(1).and_then(Value::as_str).unwrap_or_default(),
            );
            let old = case.outcome.unwrap();
            for (new, old) in got.iter().zip(old.as_array().unwrap()) {
                assert_eq!(new.card["ticker"], old["card"]["ticker"]);
                assert!((new.score - old["score"].as_f64().unwrap()).abs() < 1e-12);
            }
        }
        check_plain(module, "rankingTable", |a| {
            let row = |r: &Value| Ranked {
                card: plain(&r["card"]),
                score: r["score"].as_f64().unwrap(),
                note: r["note"].as_str().map(str::to_owned),
            };
            ranking_table(&a[0].as_array().unwrap().iter().map(row).collect::<Vec<_>>()).into()
        });
    }
}

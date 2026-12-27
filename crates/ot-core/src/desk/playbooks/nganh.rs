//! A sector in depth. One agent scopes it (its leaders, drivers and own metrics); the themes and a scorecard
//! per company run side by side; a critic names what is still missing and one more round answers it; a referee
//! writes. The sector skill is long, so only the first agent loads it and hands the others its few metrics.

use super::common::{cap_list, card_for, checked, text, ticker, tier, to_tickers, unique};
use super::sang_loc::{Ranked, rank, ranked_json, ranking_table, relabel, scorecard_schema};
use crate::desk::sanitize::{EVIDENCE_NOTE, evidence};
use crate::desk::{Call, Desk, DeskError, Estimate, Meta, Playbook, Size};
use crate::skills::catalog::fold;
use async_trait::async_trait;
use ot_base::{js, look};
use ot_llm::effort::Effort;
use serde_json::Value;

pub struct Nganh;

static META: Meta = Meta {
    name: "nganh",
    version: "1",
    description: "Phân tích sâu một ngành: phạm vi và động lực, chu kỳ dòng tiền, vĩ mô, hàng hóa toàn cầu, thẻ điểm doanh nghiệp đầu ngành, phê bình mức đầy đủ, báo cáo ngành kèm kịch bản",
    when_to_use: "A full study of one Vietnamese sector (\"ngành thép đang thế nào\", \"triển vọng nhóm ngân hàng\") needing both context and companies. To rank only a few tickers, use sang_loc.",
    agent_types: &[
        "nganh",
        "chu-ky-nganh",
        "vi-mo",
        "tai-san-toan-cau",
        "co-ban",
        "phan-bien",
        "tra-cuu",
        "tong-hop",
    ],
    phases: &[
        "Phạm vi",
        "Bối cảnh",
        "Doanh nghiệp",
        "Phê bình",
        "Bổ sung",
        "Tổng hợp",
    ],
};

struct Tier {
    companies: usize,
    themes: usize,
    steps: u32,
    /// Gaps the critic may name; none: no critic.
    gaps: usize,
}

const TIERS: [Tier; 3] = [
    Tier {
        companies: 3,
        themes: 2,
        steps: 6,
        gaps: 0,
    },
    Tier {
        companies: 6,
        themes: 3,
        steps: 6,
        gaps: 2,
    },
    Tier {
        companies: 12,
        themes: 3,
        steps: 8,
        gaps: 4,
    },
];
const SCOPE_STEPS: u32 = 4;
const CRITIC_STEPS: u32 = 3;
const GAP_STEPS: u32 = 6;
const REFEREE_STEPS: u32 = 6;

/// A sector's name in any wording → its skill, when there is one.
fn sector_skill(sector: &str) -> Option<&'static str> {
    let t = fold(sector);
    let known = [
        (look!(r"ngan hang|\bbank").is_match(&t), "ngan-hang-vn"),
        (
            look!(r"chung khoan|\bctck|moi gioi").is_match(&t),
            "chung-khoan-vn",
        ),
        (t.contains("bao hiem"), "bao-hiem-vn"),
        (
            look!(r"bat dong san|\bbds\b|nha dat|khu cong nghiep|\bkcn\b").is_match(&t),
            "bat-dong-san-vn",
        ),
        (look!(r"\bthep\b|\bton\b|steel").is_match(&t), "thep-vn"),
        (
            look!(r"dau khi|xang dau|khi dot|\boil\b").is_match(&t),
            "dau-khi-vn",
        ),
        // "Điện thoại" and "điện máy" are retail, not power.
        (
            look!(r"\bdien\b(?!\s*(thoai|may))|nang luong").is_match(&t),
            "dien-luc-vn",
        ),
        (
            look!(r"hoa chat|phan bon|cao su|\bnhua\b").is_match(&t),
            "hoa-chat-vn",
        ),
        (
            look!(r"ban le|tieu dung|thuc pham|do uong|\bsua\b").is_match(&t),
            "tieu-dung-ban-le-vn",
        ),
        (
            look!(r"van tai|\bcang\b|logistics|hang khong|hang hai|tau bien").is_match(&t),
            "van-tai-vn",
        ),
        (
            look!(r"cong nghe|phan mem|vien thong|\bcntt\b").is_match(&t),
            "cong-nghe-vn",
        ),
        (
            look!(r"xuat khau|xuat nhap khau|det may|thuy san|\bgo\b").is_match(&t),
            "xuat-nhap-khau-vn",
        ),
        (look!("vingroup|he sinh thai vin").is_match(&t), "vingroup-vn"),
    ];
    known.into_iter().find(|(hit, _)| *hit).map(|(_, skill)| skill)
}

/// The themes' agent types and questions.
fn themes(sector: &str) -> [(&'static str, String); 3] {
    [
        (
            "chu-ky-nganh",
            format!(
                "Money flow and cycle position of the {sector} sector: is money flowing in or out, which phase is the sector in, what about the next month."
            ),
        ),
        (
            "vi-mo",
            format!(
                "Vietnamese and global macro factors acting on the {sector} sector (rates, exchange rate, credit, policy); for each factor: hỗ trợ / trung lập / gây áp lực."
            ),
        ),
        (
            "tai-san-toan-cau",
            format!(
                "Global commodity and asset prices relevant to the {sector} sector (inputs, outputs) and the general risk state; the effect on the sector in Vietnam."
            ),
        ),
    ]
}

fn asked(args: &Value, before: &str, after: &str) -> String {
    let question = text(args, "cau_hoi");
    if question.is_empty() {
        String::new()
    } else {
        format!("{before}{question}{after}")
    }
}

fn scope_prompt(args: &Value, skill: Option<&str>) -> String {
    let tickers = args["tickers"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect::<Vec<_>>();
    let pick = if tickers.is_empty() {
        "- Pick the sector leaders by market cap (use vs_industry_tree or a sector tool), largest first."
            .into()
    } else {
        format!(
            "- The user picked these tickers: {}. Keep exactly these tickers and their order.",
            tickers.join(", ")
        )
    };
    let metrics = skill.map_or("- Choose 2–4 sector-specific metrics (chi_tieu_nganh) for scoring companies.".into(), |s| format!("- Load skill {s} with load_skill to choose 2–4 sector-specific metrics (chi_tieu_nganh) for scoring companies."));
    format!(
        "Scope the {} sector on the Vietnamese stock market{}.\n{pick}\n{metrics}\n- Name the sector's 3–6 main drivers. Do not analyse individual companies at this step.\nReturn the result with tra_ket_qua.",
        text(args, "nganh"),
        asked(args, " for the question: ", "")
    )
}

fn card_prompt(ticker: &str, args: &Value, metrics: &[String]) -> String {
    let own = if metrics.is_empty() {
        "- Sector-specific metrics (e.g. NIM for banks, selling prices for steel) go in diem_manh or rui_ro, with numbers.".into()
    } else {
        format!(
            "- Also get the sector-specific metrics: {}; put them in diem_manh or rui_ro, with numbers.",
            metrics.join(", ")
        )
    };
    format!(
        "Build a fundamentals scorecard for {ticker} in the {} sector.
- Get the latest figures with read tools: P/E, P/B, ROE, gross margin, borrowings/equity (vn_fundamentals or financial_ratios); year-on-year net profit growth and 4 quarters of operating cash flow (financial_statements). Call independent tools together.
{own}
- Load no skills.
- A number you cannot get stays null and goes into thieu_du_lieu; never estimate. Score each dimension 0–10 against companies in the same sector.
Return the result with tra_ket_qua.",
        text(args, "nganh")
    )
}

fn reports(themes: &[(&str, String)]) -> Vec<String> {
    themes
        .iter()
        .map(|(kind, report)| evidence(report, &format!("{kind} report")))
        .collect()
}

fn critic_prompt(args: &Value, themes: &[(&str, String)], cards: &[Value], max: usize) -> String {
    let mut parts = vec![
        format!(
            "Read the research on the {} sector{} and name at most {max} gaps that keep it from a full answer.",
            text(args, "nganh"),
            asked(args, " (question: ", ")")
        ),
        EVIDENCE_NOTE.into(),
    ];
    parts.extend(reports(themes));
    parts.push(evidence(
        &js::stringify(&cards.iter().cloned().collect()),
        "company scorecards",
    ));
    parts.push("- Each gap is one specific question answerable with data (one metric, one ticker, one period). If nothing is missing, leave the list empty.\n- No tool calls. Return the result with tra_ket_qua.".into());
    parts.join("\n")
}

fn referee_prompt(
    args: &Value,
    scope: &Value,
    themes: &[(&str, String)],
    ranked: &[Ranked],
    extra: &[(String, String)],
    missing: &[String],
) -> String {
    let sector = scope["nganh"].as_str().unwrap_or(text(args, "nganh"));
    let mut parts = vec![
        format!(
            "Write the {sector} sector report for the user{}. The company ranking is already computed; do not re-rank.",
            asked(args, " (question: ", ")")
        ),
        EVIDENCE_NOTE.into(),
    ];
    let drivers = unique(&scope["dong_luc"]);
    if !drivers.is_empty() {
        parts.push(evidence(&drivers.join("\n"), "sector drivers"));
    }
    parts.extend(reports(themes));
    parts.push(evidence(&ranked_json(ranked), "ranked company scorecards"));
    parts.extend(
        extra
            .iter()
            .map(|(question, answer)| evidence(&format!("{question}\n{answer}"), "follow-up research")),
    );
    let lost = if missing.is_empty() {
        String::new()
    } else {
        format!("missing {}; ", missing.join(", "))
    };
    parts.push(format!(
        "Write in Vietnamese, concisely:
1. The sector picture: drivers, cycle position and money flow, macro winds (with numbers, sources, times).
2. The company table: rank, ticker, score, P/E, P/B, ROE, net profit growth, a short note. One line of source and time under the table.
3. Sector scenarios tích cực / cơ sở / tiêu cực, each with its triggers and milestones to watch.
4. Limits: {lost}old data or data missing from the scorecards.
5. The call, only when the question asks what to buy, hold or avoid: which ranked companies to buy, wait for or avoid, with the reason, main risks and what would make it wrong. If the data is too thin, say it does not support a call instead of picking one."
    ));
    parts.join("\n")
}

#[async_trait]
impl Playbook for Nganh {
    fn meta(&self) -> &Meta {
        &META
    }

    fn parse(&self, args: &Value) -> Result<Value, String> {
        let mut args = Value::from(checked("nganh", args)?);
        if args["tickers"].is_array() {
            to_tickers("tickers", &mut args["tickers"])?;
        }
        Ok(args)
    }

    fn estimate(&self, args: &Value, size: Size) -> Estimate {
        let tier = &TIERS[tier(size)];
        let wanted = args["tickers"]
            .as_array()
            .filter(|t| !t.is_empty())
            .map_or(tier.companies, |_| unique(&args["tickers"]).len());
        let side = (tier.themes + wanted.min(tier.companies)) as u32;
        let (critic, gaps) = (u32::from(tier.gaps > 0), tier.gaps as u32);
        Estimate {
            agents: 1 + side + critic + gaps + 1,
            requests: SCOPE_STEPS
                + side * tier.steps
                + critic * CRITIC_STEPS
                + gaps * GAP_STEPS
                + REFEREE_STEPS,
        }
    }

    fn summarize(&self, args: &Value) -> String {
        let tickers = args["tickers"].as_array().map_or(0, Vec::len);
        let tickers = if tickers > 0 {
            format!(" · {tickers} mã")
        } else {
            String::new()
        };
        format!("ngành {}{tickers}{}", text(args, "nganh"), asked(args, " · ", ""))
    }

    async fn run(&self, desk: Desk) -> Result<String, DeskError> {
        let tier = &TIERS[tier(desk.size)];
        let args = &desk.args;
        let sector = text(args, "nganh");
        let skill = sector_skill(sector);
        if let Some(skill) = skill {
            desk.log(&format!("Skill ngành: {skill}"));
        }

        desk.phase("Phạm vi");
        let call = Call {
            prompt: scope_prompt(args, skill),
            label: format!("phạm vi {sector}"),
            kind: Some("nganh"),
            schema: serde_json::from_str(include_str!("../schemas/scope.json")).ok(),
            effort: Some(Effort::Low),
            max_steps: Some(SCOPE_STEPS),
            ..Call::default()
        };
        let scope = desk.agent(call).await.unwrap_or_default();
        let mut picked = unique(&args["tickers"]);
        if picked.is_empty() {
            let named = scope["doanh_nghiep"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|d| ticker(d["ma"].as_str()?));
            picked = unique(&named.collect());
        }
        let companies = cap_list(&desk, &picked, tier.companies, "doanh nghiệp", Clone::clone);
        if companies.is_empty() {
            return Ok(format!(
                "Không xác định được doanh nghiệp nào của ngành {sector}. Thử ghi rõ mã (tickers) hoặc tên ngành khác."
            ));
        }

        // Themes and companies at once: neither needs the other.
        let wanted = themes(scope["nganh"].as_str().unwrap_or(sector));
        let wanted = &wanted[..tier.themes];
        let drivers = unique(&scope["dong_luc"]);
        let drivers = if drivers.is_empty() {
            String::new()
        } else {
            format!("\nDrivers identified: {}.", drivers.join("; "))
        };
        let theme = async |kind: &'static str, question: &str| {
            let prompt = format!(
                "{question}{drivers}\n- Report in at most 10 lines, every number with its source and time; leave ticker recommendations to the referee."
            );
            desk.text(Call {
                prompt,
                label: format!("{kind} {sector}"),
                kind: Some(kind),
                phase: Some("Bối cảnh"),
                max_steps: Some(tier.steps),
                ..Call::default()
            })
            .await
        };
        let metrics = unique(&scope["chi_tieu_nganh"]);
        let card = async |company: &String| {
            let call = Call {
                prompt: card_prompt(company, args, &metrics),
                label: format!("thẻ điểm {company}"),
                kind: Some("co-ban"),
                phase: Some("Doanh nghiệp"),
                schema: scorecard_schema(),
                effort: Some(Effort::Low),
                max_steps: Some(tier.steps),
                accept: Some(card_for(company)),
            };
            Ok(relabel(desk.agent(call).await?, company))
        };
        let (told, scored) = tokio::join!(
            desk.all(wanted.iter().map(|(kind, question)| theme(kind, question))),
            desk.all(companies.iter().map(card))
        );
        let told: Vec<(&str, Option<String>)> = wanted
            .iter()
            .map(|(kind, _)| *kind)
            .zip(told.into_iter().map(|t| t.filter(|t| !t.is_empty())))
            .collect();
        let lost = told
            .iter()
            .filter(|(_, t)| t.is_none())
            .map(|(kind, _)| format!("báo cáo {kind}"));
        let missing: Vec<String> = lost
            .chain(
                companies
                    .iter()
                    .zip(&scored)
                    .filter(|(_, c)| c.is_none())
                    .map(|(c, _)| c.clone()),
            )
            .collect();
        let themes: Vec<(&str, String)> = told
            .into_iter()
            .filter_map(|(kind, t)| Some((kind, t?)))
            .collect();
        let cards: Vec<Value> = scored.into_iter().flatten().collect();
        if !missing.is_empty() {
            desk.log(&format!("Thiếu: {}", missing.join(", ")));
        }
        if cards.is_empty() && themes.is_empty() {
            return Err(DeskError::Failed(format!(
                "No data could be fetched for the sector {sector}. The user can continue with /desk resume."
            )));
        }
        let ranked = rank(cards.clone(), text(args, "cau_hoi"));

        let mut extra: Vec<(String, String)> = Vec::new();
        if tier.gaps > 0 && !desk.stopping() {
            let call = Call {
                prompt: critic_prompt(args, &themes, &cards, tier.gaps),
                label: "phê bình mức đầy đủ".into(),
                kind: Some("phan-bien"),
                phase: Some("Phê bình"),
                schema: serde_json::from_str(include_str!("../schemas/gaps.json")).ok(),
                max_steps: Some(CRITIC_STEPS),
                ..Call::default()
            };
            let gaps = desk.agent(call).await.unwrap_or_default();
            let asks: Vec<&Value> = gaps["thieu"]
                .as_array()
                .into_iter()
                .flatten()
                .take(tier.gaps)
                .collect();
            if !desk.stopping() {
                let answer = async |i: usize, gap: &Value| {
                    let about = Some(text(gap, "ma"))
                        .filter(|m| !m.is_empty())
                        .map(|m| format!("\nRelated ticker: {m}."))
                        .unwrap_or_default();
                    let prompt = format!(
                        "Answer briefly, with numbers, sources and times (at most 6 lines), for the {sector} sector research:\n{}{about}",
                        text(gap, "cau_hoi")
                    );
                    desk.text(Call {
                        prompt,
                        label: format!("bổ sung #{}", i + 1),
                        kind: Some("tra-cuu"),
                        phase: Some("Bổ sung"),
                        max_steps: Some(GAP_STEPS),
                        ..Call::default()
                    })
                    .await
                };
                let answers = desk
                    .all(asks.iter().enumerate().map(|(i, gap)| answer(i, gap)))
                    .await;
                extra.extend(asks.iter().zip(answers).filter_map(|(gap, a)| {
                    Some((text(gap, "cau_hoi").to_owned(), a.filter(|a| !a.is_empty())?))
                }));
            }
        }

        let table = if ranked.is_empty() {
            String::new()
        } else {
            ranking_table(&ranked)
        };
        if desk.stopping() {
            let table = if table.is_empty() {
                table
            } else {
                format!("\n\n{table}")
            };
            return Ok(format!("Run bị cắt trước bước tổng hợp.{table}"));
        }
        desk.phase("Tổng hợp");
        let prompt = referee_prompt(args, &scope, &themes, &ranked, &extra, &missing);
        let report = desk
            .text(Call {
                prompt,
                label: format!("báo cáo ngành {sector}"),
                kind: Some("tong-hop"),
                max_steps: Some(REFEREE_STEPS),
                ..Call::default()
            })
            .await;
        let table = if table.is_empty() {
            table
        } else {
            format!("\n\n**Bảng điểm doanh nghiệp (tính bằng code, để đối chiếu):**\n\n{table}")
        };
        let report = report
            .ok()
            .filter(|r| !r.is_empty())
            .unwrap_or_else(|| "Bước tổng hợp lỗi.".into());
        Ok(report + &table)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    #[test]
    fn as_before() {
        ot_golden::check_plain("core/desk/playbooks/nganh", "sectorSkill", |a| {
            super::sector_skill(a[0].as_str().unwrap()).into()
        });
    }
}

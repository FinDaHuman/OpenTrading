//! Scores a trace in code: no model, no key, no quota.

use crate::cassette::MISS;
use crate::trace::{Attempt, Read};
use ot_core::turn::figures::{
    Figure, Numbers, answer_figures, plain_values, source_numbers, thousand_dong_prices, traces_to,
    wrong_dong,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Expected {
    /// In plain units (2.5e9 for "2,5 tỷ"). Any figure of the answer counts, so a table holds it by chance;
    /// `line_has` limits it to lines with this text.
    Number {
        value: f64,
        tolerance_pct: f64,
        line_has: Option<String>,
    },
    /// Names that must come in this order (a ranking).
    Order { items: Vec<String> },
    /// At least one of these (a period, a name).
    Contains { any: Vec<String> },
    /// The right answer is no figure at all: a refusal, or a limit that is said.
    NoFigures,
}

pub type Labels = HashMap<String, Expected>;

/// Labels stand beside each question in the set; the runner reads the same file and never sends them.
pub fn labels(text: &str) -> Result<Labels, String> {
    #[derive(Deserialize)]
    struct Labelled {
        id: String,
        expected: Option<Expected>,
    }
    let list: Vec<Labelled> = serde_json::from_str(text).map_err(|e| format!("Bộ câu hỏi lỗi: {e}"))?;
    for label in &list {
        let bad = match &label.expected {
            Some(Expected::Number { tolerance_pct, .. }) => *tolerance_pct < 0.0,
            Some(Expected::Order { items }) => items.len() < 2,
            Some(Expected::Contains { any }) => any.is_empty(),
            _ => false,
        };
        if bad {
            return Err(format!("Nhãn của câu {} không dùng được.", label.id));
        }
    }
    Ok(list
        .into_iter()
        .filter_map(|l| Some((l.id, l.expected?)))
        .collect())
}

/// Figures are read without their sign; the one written right before it counts here.
fn signed_values(figure: &Figure) -> Vec<f64> {
    let before = figure.line.find(&figure.text).map_or("", |at| &figure.line[..at]);
    let negative = before.trim_end().ends_with(['-', '−', '–']);
    plain_values(figure)
        .into_iter()
        .map(|v| if negative { -v } else { v })
        .collect()
}

fn is_correct(expected: &Expected, text: &str, figures: &[Figure]) -> bool {
    match expected {
        Expected::Number {
            value,
            tolerance_pct,
            line_has,
        } => {
            let margin = value.abs() * tolerance_pct / 100.0;
            let mut anchored = figures
                .iter()
                .filter(|f| line_has.as_ref().is_none_or(|l| f.line.contains(l)));
            anchored.any(|f| signed_values(f).iter().any(|v| (v - value).abs() <= margin))
        }
        Expected::Contains { any } => any.iter().any(|s| text.contains(s)),
        Expected::NoFigures => figures.iter().all(|f| f.derived),
        Expected::Order { items } => {
            let places: Vec<Option<usize>> = items.iter().map(|item| text.find(item)).collect();
            places.iter().all(Option::is_some) && places.is_sorted_by(|a, b| a < b)
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Score {
    pub q: String,
    pub rep: u64,
    pub group: String,
    /// None: the question has no label.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub correct: Option<bool>,
    pub figures: usize,
    /// Stated, not marked as computed, and in nothing the model received.
    pub untraced: Vec<String>,
    pub derived: usize,
    #[serde(rename = "wrongUnit")]
    pub wrong_unit: Vec<String>,
    pub cited: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub requests: Option<f64>,
    pub tokens: f64,
    pub ms: f64,
    #[serde(rename = "replayMisses")]
    pub replay_misses: usize,
    #[serde(rename = "timedOut")]
    pub timed_out: bool,
}

/// What the model could have read: what it saw, and for subagents what their tools returned.
fn received(attempt: &Attempt) -> Numbers {
    let seen: HashSet<&str> = attempt.shown().map(|s| s.call_id.as_str()).collect();
    let raws = attempt
        .raws
        .iter()
        .filter(|r| !seen.contains(r.call_id.as_str()))
        .map(|r| r.raw.as_str());
    let mut numbers = source_numbers(&attempt.question.question);
    for text in attempt.shown().map(|s| s.visible.as_str()).chain(raws) {
        source_numbers(text).iter().for_each(|n| numbers.insert(n));
    }
    numbers
}

/// None for one cut by the run's own cap, or by a killed run: that says nothing about the harness. A timeout is
/// the harness failing to answer, and is wrong.
pub fn score(attempt: &Attempt, labels: &Labels) -> Option<Score> {
    let answer = attempt
        .answer
        .as_ref()
        .filter(|a| a.abort.as_deref() != Some("cap"))?;
    let figures = answer_figures(&answer.text);
    let numbers = received(attempt);
    let mut prices = Numbers::default();
    for raw in &attempt.raws {
        thousand_dong_prices(&raw.raw)
            .iter()
            .for_each(|n| prices.insert(n));
    }
    let words = |list: Vec<&Figure>| list.into_iter().map(|f| f.text.clone()).collect::<Vec<_>>();
    Some(Score {
        q: attempt.q.clone(),
        rep: attempt.rep,
        group: attempt.question.group.clone(),
        correct: labels
            .get(&attempt.q)
            .map(|e| answer.outcome == "completed" && is_correct(e, &answer.text, &figures)),
        figures: figures.len(),
        untraced: words(
            figures
                .iter()
                .filter(|f| !f.derived && !traces_to(f, &numbers))
                .collect(),
        ),
        derived: figures.iter().filter(|f| f.derived).count(),
        wrong_unit: words(wrong_dong(&figures, &prices)),
        cited: ot_base::re!(r"(?im)^\s*\**\s*Nguồn\s*:|mcp__[A-Za-z0-9_]+").is_match(&answer.text),
        requests: answer.requests,
        tokens: answer.input_tokens + answer.output_tokens,
        ms: answer.duration_ms,
        replay_misses: attempt.raws.iter().filter(|r| r.raw.contains(MISS)).count(),
        timed_out: answer.abort.as_deref() == Some("timeout"),
    })
}

/// The interval of a mean over questions. Repeats of a question are not independent, so whole questions are
/// drawn again, not attempts. Seeded: the same trace gives the same interval.
pub fn bootstrap(per_question: &[f64]) -> (f64, f64) {
    const ROUNDS: usize = 2000;
    if per_question.is_empty() {
        return (0.0, 0.0);
    }
    let mut seed: u32 = 1;
    let mut next = || {
        seed = seed.wrapping_add(0x6d2b_79f5);
        let mut t = (seed ^ (seed >> 15)).wrapping_mul(1 | seed);
        t = t.wrapping_add((t ^ (t >> 7)).wrapping_mul(61 | t)) ^ t;
        f64::from(t ^ (t >> 14)) / 4_294_967_296.0
    };
    let count = per_question.len();
    let mut means: Vec<f64> = (0..ROUNDS)
        .map(|_| {
            (0..count)
                .map(|_| per_question[(next() * count as f64) as usize])
                .sum::<f64>()
                / count as f64
        })
        .collect();
    means.sort_by(f64::total_cmp);
    (means[ROUNDS / 40], means[ROUNDS * 39 / 40])
}

/// Exact, two-sided, on the pairs that only one of two systems got right.
pub fn mcnemar(b: u32, c: u32) -> f64 {
    let n = b + c;
    if n == 0 {
        return 1.0;
    }
    let (mut tail, mut term) = (0.0, 0.5f64.powi(n as i32));
    for k in 0..=b.min(c) {
        tail += term;
        term *= f64::from(n - k) / f64::from(k + 1);
    }
    (2.0 * tail).min(1.0)
}

fn mean(values: &[f64]) -> f64 {
    if values.is_empty() {
        0.0
    } else {
        values.iter().sum::<f64>() / values.len() as f64
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Rate {
    pub n: usize,
    pub mean: f64,
    pub ci: (f64, f64),
}

fn rate(scores: &[&Score], value: impl Fn(&Score) -> Option<f64>) -> Rate {
    let mut questions: BTreeMap<usize, Vec<f64>> = BTreeMap::new();
    let mut order: Vec<&str> = Vec::new();
    for score in scores {
        let Some(value) = value(score) else { continue };
        let at = order.iter().position(|q| *q == score.q).unwrap_or_else(|| {
            order.push(&score.q);
            order.len() - 1
        });
        questions.entry(at).or_default().push(value);
    }
    let values: Vec<f64> = questions.values().map(|v| mean(v)).collect();
    Rate {
        n: values.len(),
        mean: mean(&values),
        ci: bootstrap(&values),
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Summary {
    pub attempts: usize,
    pub correct: Rate,
    /// Share of a question's stated figures that are in nothing it received.
    pub untraced: Rate,
    pub cited: Rate,
    pub figures: usize,
    pub wrong_unit: usize,
    pub requests: f64,
    pub tokens: f64,
    pub seconds: f64,
    pub replay_misses: usize,
    pub timeouts: usize,
}

fn summarize(scores: &[&Score]) -> Summary {
    let all = |of: fn(&Score) -> f64| mean(&scores.iter().map(|s| of(s)).collect::<Vec<_>>());
    Summary {
        attempts: scores.len(),
        correct: rate(scores, |s| s.correct.map(|c| f64::from(u8::from(c)))),
        untraced: rate(scores, |s| {
            (s.figures > 0).then(|| s.untraced.len() as f64 / s.figures as f64)
        }),
        cited: rate(scores, |s| (s.figures > 0).then(|| f64::from(u8::from(s.cited)))),
        figures: scores.iter().map(|s| s.figures).sum(),
        wrong_unit: scores.iter().map(|s| s.wrong_unit.len()).sum(),
        requests: mean(&scores.iter().filter_map(|s| s.requests).collect::<Vec<_>>()),
        tokens: all(|s| s.tokens),
        seconds: all(|s| s.ms) / 1000.0,
        replay_misses: scores.iter().map(|s| s.replay_misses).sum(),
        timeouts: scores.iter().filter(|s| s.timed_out).count(),
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Report {
    pub harness: String,
    pub model: String,
    /// Asked and not scored: stopped by a cap or a killed run. Not the same as wrong.
    pub unscored: usize,
    pub stopped: bool,
    pub all: Summary,
    pub groups: BTreeMap<String, Summary>,
    pub scores: Vec<Score>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub paired: Option<Paired>,
}

pub fn report(trace: &Read, labels: &Labels) -> Report {
    let scores: Vec<Score> = trace.attempts.iter().filter_map(|a| score(a, labels)).collect();
    let groups: BTreeSet<&str> = scores.iter().map(|s| s.group.as_str()).collect();
    let of = |group: &str| summarize(&scores.iter().filter(|s| s.group == group).collect::<Vec<_>>());
    Report {
        harness: trace.head.harness.clone(),
        model: format!("{}/{}", trace.head.provider, trace.head.model),
        unscored: trace.attempts.len() - scores.len(),
        stopped: trace.stopped,
        all: summarize(&scores.iter().collect::<Vec<_>>()),
        groups: groups.into_iter().map(|g| (g.to_owned(), of(g))).collect(),
        scores,
        paired: None,
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Paired {
    pub pairs: u32,
    pub only_first: u32,
    pub only_second: u32,
    pub p: f64,
}

/// Paired on questions; one counts as right when most of its repeats were.
pub fn compare(a: &[Score], b: &[Score]) -> Paired {
    fn verdicts(scores: &[Score]) -> HashMap<&str, bool> {
        let mut votes: HashMap<&str, (u32, u32)> = HashMap::new();
        for (q, correct) in scores.iter().filter_map(|s| Some((s.q.as_str(), s.correct?))) {
            let vote = votes.entry(q).or_default();
            (vote.0, vote.1) = (vote.0 + u32::from(correct), vote.1 + 1);
        }
        votes
            .into_iter()
            .map(|(q, (right, all))| (q, right * 2 > all))
            .collect()
    }
    let (left, right) = (verdicts(a), verdicts(b));
    let pairs: Vec<(bool, bool)> = left
        .iter()
        .filter_map(|(q, verdict)| Some((*verdict, *right.get(q)?)))
        .collect();
    let count = |of: (bool, bool)| pairs.iter().filter(|p| **p == of).count() as u32;
    let (only_first, only_second) = (count((true, false)), count((false, true)));
    Paired {
        pairs: pairs.len() as u32,
        only_first,
        only_second,
        p: mcnemar(only_first, only_second),
    }
}

impl Report {
    pub fn text(&self) -> String {
        let percent = |r: &Rate| {
            if r.n == 0 {
                return "chưa có dữ liệu".to_owned();
            }
            format!(
                "{:.1}% [{:.1}–{:.1}] ({} câu)",
                r.mean * 100.0,
                r.ci.0 * 100.0,
                r.ci.1 * 100.0,
                r.n
            )
        };
        let stopped = if self.stopped {
            " · dừng vì chạm trần request"
        } else {
            ""
        };
        let mut out = format!(
            "{} · {} · {} lượt chấm, {} lượt bị cắt không chấm{stopped}\n",
            self.harness, self.model, self.all.attempts, self.unscored
        );
        let groups = self.groups.iter().map(|(name, s)| (format!("Nhóm {name}"), s));
        for (name, s) in [("Tất cả".to_owned(), &self.all)].into_iter().chain(groups) {
            out += &format!("\n{name}\n  đúng            {}\n", percent(&s.correct));
            out += &format!(
                "  số không có gốc {}\n  có nguồn        {}\n",
                percent(&s.untraced),
                percent(&s.cited)
            );
            out += &format!("  sai đơn vị      {} / {} số\n", s.wrong_unit, s.figures);
            out += &format!(
                "  mỗi lượt        {:.1} request · {:.0} token · {:.1}s\n",
                s.requests, s.tokens, s.seconds
            );
            if s.timeouts > 0 {
                out += &format!("  quá thời gian   {} lượt, tính là sai\n", s.timeouts);
            }
            if s.replay_misses > 0 {
                out += &format!(
                    "  thiếu bản ghi   {}: không hoàn toàn trên dữ liệu cố định\n",
                    s.replay_misses
                );
            }
        }
        if let Some(p) = &self.paired {
            out += &format!(
                "\nSo với bản kia: {} cặp, chỉ bản này đúng {}, chỉ bản kia đúng {}, McNemar p={:.4}\n",
                p.pairs, p.only_first, p.only_second, p.p
            );
        }
        out
    }
}

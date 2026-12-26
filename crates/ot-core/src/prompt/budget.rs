//! Token budgets per model tier. Counts are estimates: characters / 4 is rough for Vietnamese, so the
//! budgets keep about 20% headroom.

use ot_base::js;
use ot_llm::tokens::estimate;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tier {
    /// ≥ 200k tokens of context.
    A,
    /// 64k–200k, or unknown.
    B,
    /// < 64k.
    C,
}

impl Tier {
    pub fn of(context: Option<f64>) -> Self {
        match context.filter(|c| *c > 0.0) {
            Some(c) if c >= 200_000.0 => Self::A,
            Some(c) if c < 64_000.0 => Self::C,
            _ => Self::B,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::A => "A",
            Self::B => "B",
            Self::C => "C",
        }
    }
}

/// What a layer may take. `None`: never cut.
///
/// Never cut on purpose: the user's constraints (a turn that cannot fit them whole is held) and the card
/// guide (a cut guide teaches a broken block; tier C never gets it).
pub fn budget(layer: &str, tier: Tier) -> Option<u64> {
    let [a, b, c] = match layer {
        "investor_profile" => [1_400, 1_000, 600],
        "memory" => [1_000, 700, 300],
        "hook_context" => [2_500, 2_500, 1_000],
        "skills_always" => [1_800, 1_200, 600],
        "skills_sticky" => [2_500, 1_600, 800],
        // The full catalog must fit A with at least 20% headroom. B shortens descriptions while preserving
        // every name; C prioritizes the names-only index.
        "skill_catalog" => [2_600, 1_200, 280],
        "deferred_tools" => [2_000, 1_200, 600],
        "mcp_instructions" => [2_000, 1_200, 500],
        // The smallest tier keeps a real budget: the style guide holds the "write for a non-expert" rules.
        "style" => [1_000, 900, 800],
        "todos" => [600, 400, 300],
        _ => return None,
    };
    Some(match tier {
        Tier::A => a,
        Tier::B => b,
        Tier::C => c,
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fitted {
    pub text: String,
    pub tokens: u64,
    pub truncated: bool,
    pub dropped: bool,
}

/// The line [`fit`] ends a cut text with.
pub const BUDGET_MARK: &str = "[… the rest was cut to fit the context budget]";
/// The same line before 20/11/2026, still in saved sessions.
pub const LEGACY_BUDGET_MARK: &str = "[… phần còn lại đã được cắt bớt để vừa ngân sách ngữ cảnh]";

/// Cuts `text` to `budget` tokens (keeping the start) and says so, or drops it when the budget is 0.
pub fn fit(text: &str, budget: Option<u64>) -> Fitted {
    let tokens = estimate(text);
    match budget {
        Some(0) if tokens > 0 => Fitted {
            text: String::new(),
            tokens: 0,
            truncated: false,
            dropped: true,
        },
        Some(budget) if tokens > budget => {
            let room = (budget as usize * 4).saturating_sub(js::len(BUDGET_MARK) + 1);
            let text = format!("{}\n{BUDGET_MARK}", js::head(text, room).trim_end());
            Fitted {
                tokens: estimate(&text),
                text,
                truncated: true,
                dropped: false,
            }
        }
        _ => Fitted {
            text: text.into(),
            tokens,
            truncated: false,
            dropped: false,
        },
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use ot_golden::check_plain;
    use serde_json::{Value, json};

    #[test]
    fn as_before() {
        check_plain("core/prompt/budget", "estimateTokens", |a| {
            estimate(a[0].as_str().unwrap()).into()
        });
        check_plain("core/prompt/budget", "tierOf", |a| {
            Tier::of(a.first().and_then(Value::as_f64)).as_str().into()
        });
        check_plain("core/prompt/budget", "fit", |a| {
            let f = fit(a[0].as_str().unwrap(), a.get(1).and_then(Value::as_u64));
            json!({ "text": f.text, "tokens": f.tokens, "truncated": f.truncated, "dropped": f.dropped })
        });
    }
}

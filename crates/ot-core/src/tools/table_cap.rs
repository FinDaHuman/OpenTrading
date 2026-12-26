//! The output cap for a data result. Cutting text at a character count leaves broken JSON and loses rows
//! with no word of how many. This drops rows from the middle of the long arrays instead: every key stays,
//! with the first and latest rows, and a line in place of the rest says how many went and where they are.

use ot_base::{js, re};
use serde_json::Value;

const MIN_ROWS: usize = 8;
const KEEP_AT_LEAST: usize = 2;
const MAX_DEPTH: u32 = 6;
const STEPS: u32 = 12;

/// `value` with each long array cut to `share` of its rows. Counts the arrays cut.
fn shortened(value: &Value, share: f64, place: &str, depth: u32, cut: &mut usize) -> Value {
    if depth > MAX_DEPTH {
        return value.clone();
    }
    let mut child = |v: &Value| match v {
        Value::Array(rows) if rows.len() >= MIN_ROWS => {
            *cut += 1;
            let keep = ((rows.len() as f64 * share) as usize)
                .max(KEEP_AT_LEAST)
                .min(rows.len() - 1);
            let head = keep.div_ceil(2);
            let (total, gone) = (rows.len(), rows.len() - keep);
            let mut out = rows[..head].to_vec();
            out.push(format!("[... {gone}/{total} middle rows omitted; {place} ...]").into());
            out.extend_from_slice(&rows[total - (keep - head)..]);
            Value::Array(out)
        }
        _ => shortened(v, share, place, depth + 1, cut),
    };
    match value {
        Value::Array(items) => items.iter().map(&mut child).collect(),
        Value::Object(o) => o.iter().map(|(k, v)| (k.clone(), child(v))).collect(),
        _ => value.clone(),
    }
}

/// The result within `max` characters, or none when rows are not what makes it long.
pub fn cap_table(output: &str, max: usize) -> Option<String> {
    let label = re!(r"^\[ref (r[0-9]+)\] ").captures(output);
    let prefix = label.as_ref().map_or("", |m| m.get(0).map_or("", |m| m.as_str()));
    let place = label.as_ref().map_or_else(
        || "call the tool with a narrower range if needed".into(),
        |m| {
            format!(
                "full in ref {}: charts read it directly, read_result reads it verbatim",
                &m[1]
            )
        },
    );
    let parsed: Value = serde_json::from_str(&output[prefix.len()..]).ok()?;
    let room = max.checked_sub(prefix.len())?;
    // One share for every array: a batch of symbols keeps an even number of rows of each, so no symbol
    // reads as having had two candles.
    let at = |share: f64| {
        let mut cut = 0;
        let text = js::stringify(&shortened(&parsed, share, &place, 0, &mut cut));
        (cut > 0).then_some(text)
    };
    at(0.0)?;
    let (mut low, mut high) = (0.0, 1.0);
    for _ in 0..STEPS {
        let share = (low + high) / 2.0;
        if js::len(&at(share)?) <= room {
            low = share
        } else {
            high = share
        }
    }
    let text = at(low)?;
    (js::len(&text) <= room).then(|| format!("{prefix}{text}"))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    #[test]
    fn as_before() {
        ot_golden::check_plain("core/tools/table-cap", "capTable", |a| {
            super::cap_table(a[0].as_str().unwrap(), a[1].as_u64().unwrap() as usize).into()
        });
    }
}

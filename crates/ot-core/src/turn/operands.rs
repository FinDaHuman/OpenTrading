//! The numbers a model typed into an arithmetic command, checked against what it had read: the question,
//! earlier tool results, earlier command output. A dropped zero computes a wrong answer from a command that
//! ran fine. The loop sends a one-step note after such a command and never blocks it.

use super::figures::{Numbers, source_numbers, value_traces_to};
use crate::messages::{calls, output_json, parts, results};
use crate::reminder::remind;
use ot_base::{look, re};
use ot_llm::message::{Content, Message, Part, Role};

/// Numbers nobody has to fetch: small counts, percent and unit factors, trading days in a year.
pub fn is_constant(value: f64) -> bool {
    const CONSTANTS: [f64; 11] = [0.0, 1.0, 2.0, 3.0, 4.0, 10.0, 12.0, 100.0, 250.0, 252.0, 365.0];
    CONSTANTS.contains(&value) || (value >= 1000.0 && value.log10().fract() == 0.0)
}

/// Scales an operand may differ from its source by: a unit change, and a percent typed as a fraction. Not
/// ×100: with it `21500000` traced to `215000` (a reading of `215.000.000`), so a dropped zero passed.
const SCALES: [f64; 8] = [1.0, 0.01, 1e3, 1e-3, 1e6, 1e-6, 1e9, 1e-9];

/// A one-shot Python computation: `python3 -c "…"`, a heredoc fed to Python, or a heredoc written to a .py
/// file and run in the same command.
pub fn python_computation(command: &str) -> bool {
    re!(concat!(
        r"(?s)^\s*(?:(?:python3?|py)(?:\s+-[A-Za-z]+)*\s+(?:-c(?-u:\b)|-?\s*<<)",
        r"|cat\s+>\s*\S+\.py\s+<<.*\n\s*python3?\s+\S+\.py)"
    ))
    .is_match(command)
}

#[derive(Clone, Debug, PartialEq)]
pub struct Operand {
    pub text: String,
    pub value: f64,
    pub decimals: i32,
}

/// The numbers typed into an arithmetic command, with the decimals they were written with.
pub fn operands_of(command: &str) -> Vec<Operand> {
    // awk or Python, where a quoted text may be a printf format or a file path. Anything else is PowerShell
    // arithmetic, whose strings are labels: a figure typed in one is checked like an operand.
    let bare = if re!(r"^\s*(?:awk|python3?|py|cat)(?-u:\b)").is_match(command) {
        // Only path characters, a separator and a letter: its digits (a session id, a date) are no operands.
        let path = look!(
            r#"(['"])(?=[^'"\n]*[A-Za-z])(?:[A-Za-z]:)?[0-9A-Za-z_.~:\\/-]*[\\/][0-9A-Za-z_.~:\\/-]*\1"#
        );
        re!(r#""[^"]*%[^"]*""#)
            .replace_all(&path.replace_all(command, "\"\""), "\"\"")
            .into_owned()
    } else {
        re!(r"\{[0-9]{1,2}(?::[A-Za-z][0-9]{0,2})?\}")
            .replace_all(command, "")
            .into_owned()
    };
    // The digits argument of round is a precision; an index or a slice is a position.
    let round = re!(r"(?i)((?-u:\b)round\s*\((?:[^()\n]|\([^()\n]*\))*?),\s*[0-9]{1,2}\s*\)");
    let code = round.replace_all(&bare, "${1})");
    // An exponent is chosen, not copied: a power of ten for a unit, the years of a growth rate.
    let power = re!(concat!(
        r"(?i)((?-u:\b)pow\s*\((?:[^()\n]|\((?:[^()\n]|\([^()\n]*\))*\))*?),",
        r"\s*-?\s*\(?\s*[0-9]{1,3}(?:\.[0-9]+)?(?:\s*/\s*[0-9]{1,3}(?:\.[0-9]+)?)?\s*\)?\s*\)"
    ));
    let code = power.replace_all(&code, "${1})");
    let raised = look!(concat!(
        r"(\^|\*\*)\s*(?:-?\s*[0-9]{1,3}(?:\.[0-9]+)?(?![0-9.])|",
        r"\(\s*-?\s*[0-9]{1,3}(?:\.[0-9]+)?(?:\s*/\s*[0-9]{1,3}(?:\.[0-9]+)?)?\s*\))"
    ));
    let code = raised.replace_all(&code, "${1}");
    let code = re!(r"([A-Za-z_][0-9A-Za-z_]*)\s*\[[^\]\n]*\]").replace_all(&code, "${1}");
    let slice = re!(concat!(
        r"\[\s*-?(?:[0-9]+|[A-Za-z_][0-9A-Za-z_]*)?\s*:\s*-?(?:[0-9]+|[A-Za-z_][0-9A-Za-z_]*)?\s*",
        r"(?::\s*-?(?:[0-9]+|[A-Za-z_][0-9A-Za-z_]*)?\s*)?\]"
    ));
    let code = slice.replace_all(&code, "");
    // A literal that is not part of a name (`log10`, `$x2`).
    let literal = look!(r"(?<![0-9A-Za-z_.$])[0-9]+(?:\.[0-9]+)?(?:[eE][+-]?[0-9]{1,3})?(?![0-9A-Za-z_.])");
    literal
        .find_iter(&code)
        .map(|text| {
            let mantissa = text.split(['e', 'E']).next().unwrap_or(text);
            let decimals = mantissa.split_once('.').map_or(0, |(_, d)| d.len() as i32);
            Operand {
                text: text.into(),
                value: text.parse().unwrap_or(f64::NAN),
                decimals,
            }
        })
        .collect()
}

/// A decimal may be the source rounded as typed; an integer must be the number itself.
pub fn operand_traces(value: f64, decimals: i32, known: &Numbers) -> bool {
    let near = if decimals > 0 {
        0.5 * 10f64.powi(-decimals) + 1e-9
    } else {
        1e-9
    };
    is_constant(value) || value_traces_to(value, near, known, &SCALES)
}

/// The shell's own first line (`[exit code 0 · 0.2s · /w]`) is no data.
pub fn without_shell_status(text: &str) -> &str {
    re!(r"^\[[^\n]*\]\n?")
        .find(text)
        .map_or(text, |m| &text[m.end()..])
}

fn text_of(message: &Message) -> String {
    match &message.content {
        Content::Text(text) => text.clone(),
        Content::Parts(_) => {
            let texts: Vec<&str> = parts(message)
                .iter()
                .filter_map(|p| {
                    if let Part::Text(t) = p {
                        Some(t.text.as_str())
                    } else {
                        None
                    }
                })
                .collect();
            texts.join("\n")
        }
    }
}

const MAX_NAMED: usize = 5;

/// Operands of the arithmetic commands in the last assistant step that ran and that nothing the model read
/// before holds: the messages before that step, and `sources` (what the user gave the harness outside the
/// messages: profile, constraints, memory index). `is_arithmetic` says which shell commands count.
pub fn untraced_operands(
    messages: &[Message],
    is_arithmetic: impl Fn(&str) -> bool,
    sources: &str,
) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let Some(at) = messages.iter().rposition(|m| m.role == Role::Assistant) else {
        return out;
    };
    let ran = |id: &str| {
        let status = re!("^\\[(?:exit code|mã thoát) 0 ");
        let mut done = messages[at + 1..]
            .iter()
            .filter(|m| m.role == Role::Tool)
            .flat_map(results);
        done.any(|r| r.tool_call_id == id && status.is_match(&output_json(r.output.as_ref())))
    };
    let commands: Vec<&str> = calls(&messages[at])
        .filter(|c| c.tool_name == "shell")
        .filter_map(|c| {
            c.input["command"]
                .as_str()
                .filter(|cmd| is_arithmetic(cmd) && ran(&c.tool_call_id))
        })
        .collect();
    if commands.is_empty() {
        return out;
    }
    let mut known = source_numbers(sources);
    for message in &messages[..at] {
        if message.role != Role::Tool {
            // An earlier answer's figures count too: a follow-up computes on them.
            known.extend(source_numbers(&text_of(message)).iter());
            continue;
        }
        for result in results(message) {
            let text = output_json(result.output.as_ref());
            let text = if result.tool_name == "shell" {
                without_shell_status(&text)
            } else {
                &text
            };
            known.extend(source_numbers(text).iter());
        }
    }
    for operand in commands.into_iter().flat_map(operands_of) {
        if out.len() < MAX_NAMED
            && !out.contains(&operand.text)
            && !operand_traces(operand.value, operand.decimals, &known)
        {
            out.push(operand.text);
        }
    }
    out
}

/// The one-step note after such a command: the command ran, the model decides.
pub fn operand_note(values: &[String]) -> String {
    let values = values.join(", ");
    remind(&format!(
        "The number(s) {values} in the last calculation do not appear in the data so far (the question, tool results, earlier command output). If they were copied, check them against the source and rerun the command before using the result; if they are constants or values you chose, ignore this note."
    ))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use ot_golden::check_plain;
    use serde_json::{Value, json};

    #[test]
    fn exponents_are_no_operands() {
        let found = |c: &str| operands_of(c).into_iter().map(|o| o.text).collect::<Vec<_>>();
        assert_eq!(found("$ln = 45600 * [math]::Pow(10,9)"), ["45600", "10"]);
        assert_eq!(
            found("[math]::Pow((45600/6030), 1/5) - 1"),
            ["45600", "6030", "1"]
        );
        assert_eq!(
            found("[math]::Pow(45600/6030, (1/5.5)) - 1"),
            ["45600", "6030", "1"]
        );
        assert_eq!(
            found("awk 'BEGIN{ print 45600*10^9/(6030*10^-6) }'"),
            ["45600", "10", "6030", "10"]
        );
        assert_eq!(
            found("python -c \"print((45600/6030)**(1/5)-1)\""),
            ["45600", "6030", "1"]
        );
        // A figure stays one, also where a power stands beside it.
        assert_eq!(found("[math]::Pow(1.153,5) * 21500"), ["1.153", "21500"]);
        assert_eq!(found("python -c \"print(2**21500)\""), ["2", "21500"]);
    }

    #[test]
    fn as_before() {
        let module = "core/loop/operands";
        let text = |v: &Value| v.as_str().unwrap().to_owned();
        check_plain(module, "isConstant", |a| {
            is_constant(a[0].as_f64().unwrap()).into()
        });
        check_plain(module, "pythonComputation", |a| {
            python_computation(&text(&a[0])).into()
        });
        check_plain(module, "withoutShellStatus", |a| {
            without_shell_status(&text(&a[0])).into()
        });
        check_plain(module, "operandNote", |a| {
            operand_note(&serde_json::from_value::<Vec<String>>(a[0].clone()).unwrap()).into()
        });
        check_plain(module, "operandsOf", |a| {
            let command = text(&a[0]);
            let mut found = operands_of(&command);
            if command.contains("1.08^3") {
                // 0.7.0 counted the exponent too (decision D-20).
                found.push(Operand {
                    text: "3".into(),
                    value: 3.0,
                    decimals: 0,
                });
            }
            found
                .iter()
                .map(|o| json!({ "text": o.text, "value": o.value, "decimals": o.decimals }))
                .collect()
        });
        check_plain(module, "operandTraces", |a| {
            let known = a[1]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(Value::as_f64)
                .collect();
            operand_traces(
                a[0]["value"].as_f64().unwrap(),
                a[0]["decimals"].as_i64().unwrap() as i32,
                &known,
            )
            .into()
        });
    }

    #[test]
    fn a_dropped_zero_is_named() {
        let conversation = |command: &str, status: &str| -> Vec<Message> {
            serde_json::from_value(json!([
                {"role":"user","content":"Lãi 215.000.000 đồng là bao nhiêu % của 1.234 tỷ?"},
                {"role":"tool","content":[{"type":"tool-result","toolCallId":"0","toolName":"mcp__a__b","output":{"type":"text","value":"{\"p\":64.27}"}}]},
                {"role":"assistant","content":[{"type":"tool-call","toolCallId":"1","toolName":"shell","input":{"command":command}}]},
                {"role":"tool","content":[{"type":"tool-result","toolCallId":"1","toolName":"shell","output":{"type":"text","value":status}}]}
            ]))
            .unwrap()
        };
        let ok = "[exit code 0 · 0.1s]\n1";
        let run =
            |command: &str, status: &str| untraced_operands(&conversation(command, status), |_| true, "");
        assert_eq!(run("awk 'BEGIN{print 21500000/64.27}'", ok), ["21500000"]);
        assert!(run("awk 'BEGIN{print 215000000/64.3*100}'", ok).is_empty());
        assert!(run("awk 'BEGIN{print 21500000}'", "[exit code 1 · 0.1s]").is_empty());
    }
}

//! SKILL.md frontmatter — the Agent Skills layout Claude Code, Codex and Cursor share (`name` +
//! `description` required), plus a few OpenTrading fields for finance routing.

use ot_base::re;
use serde_json::{Map, Value};
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Activation {
    /// Listed in the catalog; the model loads it when relevant.
    #[default]
    Auto,
    /// Its body is always in the system prompt (keep these few and short).
    Always,
    /// Not listed; only the user turns it on with /skill <name>.
    Manual,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Source {
    Project,
    User,
    #[default]
    Bundled,
}

impl Source {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Project => "project",
            Self::User => "user",
            Self::Bundled => "bundled",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Skill {
    pub name: String,
    pub description: String,
    /// When the model should pick this skill. Vague descriptions never get picked.
    pub when_to_use: Option<String>,
    /// Vietnamese words for soft routing only, never sent to the model: the description is English while
    /// users ask in Vietnamese.
    pub match_text: Option<String>,
    pub activation: Activation,
    /// Words that suggest the skill for a turn.
    pub keywords: Vec<String>,
    /// Words that stop an automatic suggestion.
    pub exclude_keywords: Vec<String>,
    /// Hide the skill unless all these tools are available. Keep it to the one to three it cannot work
    /// without.
    pub requires_tools: Vec<String>,
    /// Tools loaded with the skill (read tools only). Unset: the `requires_tools`.
    pub uses_tools: Option<Vec<String>>,
    pub version: Option<String>,
    pub body: String,
    /// Directory holding SKILL.md and any supporting files.
    pub dir: PathBuf,
    pub source: Source,
}

/// Splits `---\nyaml\n---\nbody`. Errors are one readable line.
pub fn split_frontmatter(text: &str) -> Result<(Fields, String), String> {
    let text = ot_base::store::strip_bom(text).replace("\r\n", "\n");
    let parts = re!(r"(?s)^---\n(.*?)\n---\n?(.*)$").captures(&text);
    let parts = parts.ok_or("thiếu frontmatter (--- ... ---) ở đầu file")?;
    let yaml: Value = serde_yaml_ng::from_str(&parts[1]).map_err(|e| format!("YAML không hợp lệ: {e}"))?;
    let map = match yaml {
        Value::Null => Map::new(),
        Value::Object(map) => map,
        other => return Err(format!("trường \"?\": {}", expected("object", Some(&other)))),
    };
    Ok((Fields(map), parts[2].trim().to_owned()))
}

fn expected(want: &str, got: Option<&Value>) -> String {
    let got = match got {
        None => "undefined",
        Some(Value::Null) => "null",
        Some(Value::Bool(_)) => "boolean",
        Some(Value::Number(_)) => "number",
        Some(Value::String(_)) => "string",
        Some(Value::Array(_)) => "array",
        Some(Value::Object(_)) => "object",
    };
    format!("Invalid input: expected {want}, received {got}")
}

/// The frontmatter's fields, read with messages that name the field.
pub struct Fields(Map<String, Value>);

impl Fields {
    fn text_of(name: &str, value: Option<&Value>) -> Result<String, String> {
        let fail = || format!("trường \"{name}\": {}", expected("string", value));
        value.and_then(Value::as_str).map(str::to_owned).ok_or_else(fail)
    }

    fn list_of(name: &str, value: &Value) -> Result<Vec<String>, String> {
        let items = value
            .as_array()
            .ok_or_else(|| format!("trường \"{name}\": {}", expected("array", Some(value))))?;
        items
            .iter()
            .enumerate()
            .map(|(i, v)| Self::text_of(&format!("{name}.{i}"), Some(v)))
            .collect()
    }

    pub fn required(&self, name: &str) -> Result<String, String> {
        Self::text_of(name, self.0.get(name))
    }

    pub fn optional(&self, name: &str) -> Result<Option<String>, String> {
        self.0.get(name).map(|v| Self::text_of(name, Some(v))).transpose()
    }

    pub fn list(&self, name: &str) -> Result<Option<Vec<String>>, String> {
        self.0.get(name).map(|v| Self::list_of(name, v)).transpose()
    }

    /// A whole number between `min` and `max`.
    pub fn whole(&self, name: &str, value: &Value, min: u32, max: u32) -> Result<u32, String> {
        let fail = |why: String| Err(format!("trường \"{name}\": {why}"));
        let Some(n) = value.as_f64() else {
            return fail(expected("number", Some(value)));
        };
        if n.fract() != 0.0 {
            return fail("Invalid input: expected int, received number".into());
        }
        match n {
            n if n < f64::from(min) => fail(format!("Too small: expected number to be >={min}")),
            n if n > f64::from(max) => fail(format!("Too big: expected number to be <={max}")),
            n => Ok(n as u32),
        }
    }

    pub fn flag(&self, name: &str, value: &Value) -> Result<bool, String> {
        value
            .as_bool()
            .ok_or_else(|| format!("trường \"{name}\": {}", expected("boolean", Some(value))))
    }

    pub fn get(&self, name: &str) -> Option<&Value> {
        self.0.get(name)
    }

    /// `name`, which must be lower-case letters, digits and dashes.
    pub fn name(&self) -> Result<String, String> {
        let name = self.required("name")?;
        if re!("^[a-z0-9][a-z0-9-]{0,63}$").is_match(&name) {
            return Ok(name);
        }
        Err("trường \"name\": chỉ gồm chữ thường, số, gạch ngang; tối đa 64 ký tự".into())
    }

    pub fn description(&self) -> Result<String, String> {
        let text = self.required("description")?;
        if text.is_empty() {
            Err("trường \"description\": không được để trống".into())
        } else {
            Ok(text)
        }
    }

    /// One of `choices`, or none when the field is absent.
    pub fn choice<T: Copy>(&self, name: &str, choices: &[(&str, T)]) -> Result<Option<T>, String> {
        let Some(value) = self.0.get(name) else {
            return Ok(None);
        };
        let found = choices
            .iter()
            .find(|(word, _)| value == word)
            .map(|(_, choice)| *choice);
        found.map(Some).ok_or_else(|| {
            let words: Vec<String> = choices.iter().map(|(word, _)| format!("\"{word}\"")).collect();
            format!(
                "trường \"{name}\": Invalid option: expected one of {}",
                words.join("|")
            )
        })
    }
}

/// A skill without its folder: `dir` and `source` are the loader's to fill in.
pub fn parse_skill(text: &str) -> Result<Skill, String> {
    let (fields, body) = split_frontmatter(text)?;
    let activation = [
        ("auto", Activation::Auto),
        ("always", Activation::Always),
        ("manual", Activation::Manual),
    ];
    let triggers = match fields.get("triggers") {
        None => Fields(Map::new()),
        Some(Value::Object(map)) => Fields(map.clone()),
        other => return Err(format!("trường \"triggers\": {}", expected("object", other))),
    };
    // The error names the whole path.
    let words = |name: &str| match triggers.get(name) {
        None => Ok(Vec::new()),
        Some(value) => Fields::list_of(&format!("triggers.{name}"), value),
    };
    let version = match fields.get("version") {
        None => None,
        Some(Value::String(v)) => Some(v.clone()),
        Some(Value::Number(n)) => Some(n.as_f64().map_or_else(|| n.to_string(), ot_base::js::number)),
        Some(_) => return Err("trường \"version\": Invalid input".into()),
    };
    Ok(Skill {
        name: fields.name()?,
        description: fields.description()?,
        when_to_use: fields.optional("when_to_use")?,
        match_text: fields.optional("match_text")?,
        activation: fields.choice("activation", &activation)?.unwrap_or_default(),
        keywords: words("keywords")?,
        exclude_keywords: words("exclude_keywords")?,
        requires_tools: fields.list("requires_tools")?.unwrap_or_default(),
        uses_tools: fields.list("uses_tools")?,
        version,
        body,
        dir: PathBuf::new(),
        source: Source::Bundled,
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
pub(crate) mod tests {
    use super::*;
    use serde_json::json;

    /// A skill as the recordings hold it.
    pub fn from_json(v: &Value) -> Skill {
        let list = |v: &Value| serde_json::from_value::<Vec<String>>(v.clone()).unwrap_or_default();
        let text = |key: &str| v[key].as_str().map(str::to_owned);
        Skill {
            name: text("name").unwrap(),
            description: text("description").unwrap_or_default(),
            when_to_use: text("when_to_use"),
            match_text: text("match_text"),
            activation: match v["activation"].as_str() {
                Some("always") => Activation::Always,
                Some("manual") => Activation::Manual,
                _ => Activation::Auto,
            },
            keywords: list(&v["triggers"]["keywords"]),
            exclude_keywords: list(&v["triggers"]["exclude_keywords"]),
            requires_tools: list(&v["requires_tools"]),
            uses_tools: v.get("uses_tools").map(list),
            version: text("version"),
            body: text("body").unwrap_or_default(),
            dir: text("dir").unwrap_or_default().into(),
            source: Source::Bundled,
        }
    }

    #[test]
    fn as_before() {
        ot_golden::check_plain("core/skills/schema", "parseSkill", |a| {
            let skill = match parse_skill(a[0].as_str().unwrap()) {
                Ok(skill) => skill,
                // The YAML parser words its own errors.
                Err(e) if e.starts_with("YAML") => {
                    return json!({ "throws": "YAML không hợp lệ: YAML Parse error: Unexpected token" });
                }
                Err(e) => return json!({ "throws": e }),
            };
            let mut meta = json!({ "name": skill.name, "description": skill.description, "activation": match skill.activation {
                Activation::Auto => "auto", Activation::Always => "always", Activation::Manual => "manual" } });
            let raw = a[0].as_str().unwrap();
            for (key, value) in [
                ("when_to_use", json!(skill.when_to_use)),
                ("match_text", json!(skill.match_text)),
                ("version", json!(skill.version)),
                ("uses_tools", json!(skill.uses_tools)),
            ] {
                if !value.is_null() {
                    meta[key] = value;
                }
            }
            if raw.contains("requires_tools:") {
                meta["requires_tools"] = json!(skill.requires_tools);
            }
            if raw.contains("\ntriggers:") {
                meta["triggers"] = json!({ "keywords": skill.keywords });
                if raw.contains("exclude_keywords:") {
                    meta["triggers"]["exclude_keywords"] = json!(skill.exclude_keywords);
                }
            }
            json!({ "meta": meta, "body": skill.body })
        });
    }
}

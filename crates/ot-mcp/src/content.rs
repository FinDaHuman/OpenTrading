//! What a tool, a prompt or a resource returned, as text and pictures.

use crate::errors::{MAX_MODEL, for_model};
use ot_base::{js, re};
use serde_json::Value;

/// Base64 data and its type.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picture {
    pub data: String,
    pub media_type: String,
}

pub enum Part {
    Text(String),
    Picture(Picture),
}

/// One content block, or a note of what it was.
pub fn block(block: &Value) -> Part {
    let text = |v: &Value| v.as_str().map(str::to_owned);
    let picture = |data: &Value, kind: &Value| {
        let (data, kind) = (data.as_str().filter(|d| !d.is_empty())?, kind.as_str()?);
        let known = re!("(?i)^image/(png|jpe?g|gif|webp)$").is_match(kind);
        known.then(|| {
            Part::Picture(Picture {
                data: data.into(),
                media_type: kind.into(),
            })
        })
    };
    let kind = &block["mimeType"];
    let format = kind.as_str().unwrap_or("unknown format");
    match block["type"].as_str().unwrap_or("undefined") {
        "text" => Part::Text(text(&block["text"]).unwrap_or_default()),
        "image" => picture(&block["data"], kind)
            .unwrap_or_else(|| Part::Text(format!("[image: {format} — format not supported]"))),
        "audio" => Part::Text(format!("[audio: {format} — not supported]")),
        "resource" => {
            let r = &block["resource"];
            if let Some(text) = text(&r["text"]) {
                return Part::Text(text);
            }
            picture(&r["blob"], &r["mimeType"]).unwrap_or_else(|| {
                let kind = r["mimeType"]
                    .as_str()
                    .filter(|k| !k.is_empty())
                    .map(|k| format!(" ({k})"))
                    .unwrap_or_default();
                Part::Text(format!(
                    "[resource: {}{kind}]",
                    r["uri"].as_str().unwrap_or("unknown")
                ))
            })
        }
        "resource_link" => {
            let of = |key: &str| block[key].as_str().unwrap_or_default().to_owned();
            let line = format!("[resource link: {} {}]", of("name"), of("uri"));
            Part::Text(re!(r"\s+\]").replace(&line, "]").into_owned())
        }
        other => Part::Text(format!("[content of type {other} not supported]")),
    }
}

/// A tool's result: text, and pictures for models that can see them. An error the tool reports is cut to one
/// short line that keeps its codes.
pub fn result(result: &Value) -> Result<(String, Vec<Picture>), String> {
    let (mut texts, mut pictures) = (Vec::new(), Vec::new());
    for part in result["content"].as_array().into_iter().flatten().map(block) {
        match part {
            Part::Text(text) if text.is_empty() => {}
            Part::Text(text) => texts.push(text),
            Part::Picture(picture) => pictures.push(picture),
        }
    }
    if let Some(data) = result
        .get("structuredContent")
        .filter(|_| texts.is_empty() && pictures.is_empty())
    {
        texts.push(js::stringify_pretty(data));
    }
    let text = texts.join("\n\n");
    if result["isError"] == true {
        return Err(match text.trim() {
            "" => "The MCP tool reported an error without a message.".into(),
            _ => for_model(&text, None, MAX_MODEL),
        });
    }
    let text = match (text.is_empty(), pictures.len()) {
        (false, _) => text,
        (true, 0) => "(the tool returned no content)".into(),
        (true, n) => format!("(the tool returned {n} images)"),
    };
    Ok((text, pictures))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use ot_golden::check_plain;
    use serde_json::json;

    fn picture(p: &Picture) -> Value {
        json!({ "data": p.data, "mediaType": p.media_type })
    }

    #[test]
    fn as_before() {
        let module = "core/mcp/convert";
        check_plain(module, "blockToParts", |a| match block(&a[0]) {
            Part::Text(text) => json!({ "text": text }),
            Part::Picture(p) => json!({ "image": picture(&p) }),
        });
        check_plain(module, "resultToOutput", |a| match result(&a[0]) {
            Ok((text, pictures)) if pictures.is_empty() => text.into(),
            Ok((text, pictures)) => {
                json!({ "output": text, "images": pictures.iter().map(picture).collect::<Vec<_>>() })
            }
            Err(why) => json!({ "throws": why }),
        });
    }
}

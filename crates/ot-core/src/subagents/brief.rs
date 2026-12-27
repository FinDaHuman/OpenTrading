//! The brief the main agent hands a subagent, as typed fields rather than one free text: the model fills each
//! part and the harness lays them out the same way every time.

use serde::Deserialize;

#[derive(Clone, Debug, Deserialize)]
pub struct Brief {
    task: String,
    #[serde(default)]
    depth: Option<String>,
    purpose: String,
    #[serde(default)]
    context: Option<String>,
    questions: Vec<String>,
    #[serde(default)]
    scope: Option<String>,
    output: String,
    #[serde(default)]
    done_when: Option<String>,
}

impl Brief {
    /// Empty optional parts are left out.
    pub fn render(&self) -> String {
        let bare = |text: &str| text.trim().trim_end_matches('.').to_owned();
        let depth = match self.depth.as_deref() {
            Some("quick") => "nhanh",
            Some("thorough") => "rất kỹ",
            _ => "vừa",
        };
        let line = |label: &str, text: Option<&String>| {
            let text = text.map(|t| t.trim()).filter(|t| !t.is_empty())?;
            Some(format!("{label}: {text}"))
        };
        let work: Vec<String> = self.questions.iter().map(|q| format!("- {}", q.trim())).collect();
        let parts = [
            Some(format!("{} (mức kỹ: {depth}).", bare(&self.task))),
            line("Mục đích", Some(&self.purpose)),
            line("Bối cảnh đã có", self.context.as_ref()),
            Some(format!("Việc cần làm:\n{}", work.join("\n"))),
            line("Phạm vi", self.scope.as_ref()),
            Some(format!(
                "Trả về: {}. Report in English; keep Nguồn lines, the labels tự tính, tính từ, [suy luận] and quoted text in Vietnamese. Mark [suy luận] anything not taken from tool results.",
                bare(&self.output)
            )),
            line("Xong khi", self.done_when.as_ref()),
        ];
        parts.into_iter().flatten().collect::<Vec<_>>().join("\n")
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    #[test]
    fn as_before() {
        ot_golden::check_plain("core/subagents/brief", "renderBrief", |a| {
            serde_json::from_value::<super::Brief>(ot_golden::plain(&a[0]))
                .unwrap()
                .render()
                .into()
        });
    }
}

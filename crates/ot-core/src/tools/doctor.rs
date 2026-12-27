//! `doctor_local`: a health check of this machine's harness, as opposed to the data server's own `doctor`.

use super::builtin::SkillSource;
use super::patterns::match_tool_pattern;
use crate::agent::Harness;
use crate::chat::connected_providers;
use crate::prompt::assemble::LOCAL_SOURCE;
use crate::skills::schema::Activation;
use crate::tool_schema;
use crate::tools::ToolRegistry;
use crate::tools::def::{Reply, Tool, ToolContext, ToolDef};
use async_trait::async_trait;
use ot_base::config::Config;
use ot_base::js;
use serde_json::Value;
use std::sync::{Arc, PoisonError, Weak};

/// A configured MCP server as it is now.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ServerStatus {
    pub name: String,
    pub state: String,
    pub tools: usize,
    pub error: Option<String>,
}

pub type Servers = Arc<dyn Fn() -> Vec<ServerStatus> + Send + Sync>;

struct Doctor {
    harness: Arc<Harness>,
    registry: Weak<ToolRegistry>,
    skills: SkillSource,
    servers: Servers,
}

pub fn doctor_local(
    harness: Arc<Harness>,
    registry: Weak<ToolRegistry>,
    skills: SkillSource,
    servers: Servers,
) -> ToolDef {
    let about = "Checks OpenTrading on this machine: the model, providers with a key (keys are never shown), the data folder, MCP servers and their tool counts, skills hidden for missing tools. Use when the user asks about the setup or connection errors. It does not check the server's data sources (that is the server's own doctor tool).";
    ToolDef {
        // Not deferred by default: hidden, turns listed files or checked config with shell instead.
        deferrable: true,
        source: Some(LOCAL_SOURCE.into()),
        ..ToolDef::new(
            "doctor_local",
            about,
            tool_schema!("doctor_local"),
            Doctor {
                harness,
                registry,
                skills,
                servers,
            },
        )
    }
}

#[async_trait]
impl Tool for Doctor {
    fn summarize(&self, _: &Value) -> Option<String> {
        Some("doctor_local()".into())
    }

    async fn execute(&self, _: Value, _: ToolContext) -> Result<Reply, String> {
        let names = self.registry.upgrade().map(|r| r.names()).unwrap_or_default();
        let skills = self.skills.read().unwrap_or_else(PoisonError::into_inner).clone();
        let missing = |tools: &[String]| {
            tools
                .iter()
                .filter(|t| {
                    !names.contains(*t) && match_tool_pattern(t, names.iter().map(String::as_str)).is_empty()
                })
                .cloned()
                .collect::<Vec<_>>()
        };
        let hidden: Vec<String> = skills
            .iter()
            .filter(|s| s.activation != Activation::Manual)
            .map(|s| (&s.name, missing(&s.requires_tools)))
            .filter(|(_, missing)| !missing.is_empty())
            .map(|(name, missing)| format!("- {name}: missing {}", missing.join(", ")))
            .collect();
        let config = Config::load(&self.harness.home);
        let keys = connected_providers(&self.harness.home, &self.harness.catalog)
            .await
            .join(", ");
        let from_env = std::env::var_os("OPENTRADING_HOME").map_or("", |_| " (from OPENTRADING_HOME)");
        let servers = (self.servers)();
        let mut lines = vec![
            format!(
                "Model: {}",
                config.str("model").unwrap_or("none selected (type /model)")
            ),
            format!(
                "Providers with a key: {}",
                if keys.is_empty() {
                    "none (type /connect)"
                } else {
                    &keys
                }
            ),
            format!("Data folder: {}{from_env}", self.harness.home.dir().display()),
            if servers.is_empty() {
                "MCP: no server configured"
            } else {
                "MCP:"
            }
            .into(),
        ];
        for s in servers {
            let error = s
                .error
                .map(|e| format!(" — {}", js::head(&e, 160)))
                .unwrap_or_default();
            lines.push(format!("- {}: {} ({} tool){error}", s.name, s.state, s.tools));
        }
        lines.push(if hidden.is_empty() {
            "Skills: none hidden for missing tools.".into()
        } else {
            format!("Skills hidden ({}) for missing tools:", hidden.len())
        });
        lines.extend(hidden);
        Ok(lines.join("\n").into())
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::tools::registry::golden::check_defs;

    #[tokio::test]
    async fn names_what_is_set_up_and_never_a_key() {
        let b = crate::tools::web::testing::bench(Some("http://x"), &[], |_| unreachable!());
        let servers = || {
            vec![ServerStatus {
                name: "ot".into(),
                state: "error".into(),
                tools: 0,
                error: Some("x".repeat(300)),
            }]
        };
        let def = doctor_local(b.harness, Weak::new(), SkillSource::default(), Arc::new(servers));
        let text = def
            .tool
            .execute(Value::Null, ToolContext::new("c"))
            .await
            .unwrap()
            .output;
        assert!(
            text.starts_with("Model: gemini-x\nProviders with a key: google\nData folder: ")
                && !text.contains("bi-mat"),
            "{text}"
        );
        assert!(text.contains(&format!(
            "MCP:\n- ot: error (0 tool) — {}\nSkills: none",
            "x".repeat(160)
        )));
        check_defs(vec![def]);
    }
}

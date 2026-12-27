//! Popular servers offered in /mcp under "Có sẵn". They are off by default: nothing here is written to config or
//! connected until the user enables an entry, which writes its config to `~/.opentrading/mcp.json` and its
//! secret to `mcp-auth.json`.

use crate::config::{Scope, ServerConfig};
use serde_json::{Value, json};
use url::Url;

/// Where the OpenTrading market-data server runs.
const DATA_HOST: &str = "opentrading-mcp-web.onrender.com";

/// How the user signs in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Auth {
    None,
    OAuth,
    /// A token the user pastes, saved as a secret and referenced as `${var}`.
    Token {
        var: &'static str,
        label: &'static str,
        url: Option<&'static str>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CatalogEntry {
    /// Server name used in config and tool names.
    pub id: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    pub auth: Auth,
    /// A program that must be installed.
    pub requires: Option<&'static str>,
    /// Asks the user for a folder.
    pub folder: Option<&'static str>,
}

pub const CATALOG: [CatalogEntry; 10] = [
    CatalogEntry {
        id: "context7",
        name: "Context7",
        description: "Tài liệu và ví dụ code mới nhất của các thư viện lập trình.",
        auth: Auth::None,
        requires: None,
        folder: None,
    },
    CatalogEntry {
        id: "github",
        name: "GitHub",
        description: "Đọc/ghi repository, issue, pull request.",
        auth: Auth::Token {
            var: "GITHUB_PAT",
            label: "GitHub Personal Access Token",
            url: Some("https://github.com/settings/personal-access-tokens/new"),
        },
        requires: None,
        folder: None,
    },
    CatalogEntry {
        id: "notion",
        name: "Notion",
        description: "Tìm, đọc và cập nhật trang, database Notion.",
        auth: Auth::OAuth,
        requires: None,
        folder: None,
    },
    CatalogEntry {
        id: "linear",
        name: "Linear",
        description: "Issue, project và chu kỳ trên Linear.",
        auth: Auth::OAuth,
        requires: None,
        folder: None,
    },
    CatalogEntry {
        id: "sentry",
        name: "Sentry",
        description: "Lỗi và sự cố ứng dụng trên Sentry.",
        auth: Auth::OAuth,
        requires: None,
        folder: None,
    },
    CatalogEntry {
        id: "atlassian",
        name: "Atlassian (Jira, Confluence)",
        description: "Issue Jira và trang Confluence.",
        auth: Auth::OAuth,
        requires: None,
        folder: None,
    },
    CatalogEntry {
        id: "playwright",
        name: "Playwright",
        description: "Điều khiển trình duyệt: mở trang, click, điền form, chụp màn hình.",
        auth: Auth::None,
        requires: Some("npx"),
        folder: None,
    },
    CatalogEntry {
        id: "filesystem",
        name: "Filesystem",
        description: "Đọc/ghi file trong một thư mục bạn chọn (chỉ thư mục đó).",
        auth: Auth::None,
        requires: Some("npx"),
        folder: Some("Thư mục cho phép truy cập"),
    },
    CatalogEntry {
        id: "fetch",
        name: "Fetch",
        description: "Tải một trang web và chuyển thành markdown.",
        auth: Auth::None,
        requires: Some("uvx"),
        folder: None,
    },
    CatalogEntry {
        id: "opentrading",
        name: "OpenTrading data",
        description: "Dữ liệu thị trường Việt Nam: giá, BCTC, dòng tiền, tin tức (cần token).",
        auth: Auth::Token {
            var: "OPENTRADING_MCP_TOKEN",
            label: "Token (xin người quản lý server)",
            url: None,
        },
        requires: None,
        folder: None,
    },
];

impl CatalogEntry {
    pub fn config(&self, folder: Option<&str>) -> Value {
        match self.id {
            "context7" => json!({ "type": "http", "url": "https://mcp.context7.com/mcp" }),
            "github" => {
                json!({ "type": "http", "url": "https://api.githubcopilot.com/mcp/", "headers": { "Authorization": "Bearer ${GITHUB_PAT}" } })
            }
            "notion" => json!({ "type": "http", "url": "https://mcp.notion.com/mcp" }),
            "linear" => json!({ "type": "http", "url": "https://mcp.linear.app/mcp" }),
            "sentry" => json!({ "type": "http", "url": "https://mcp.sentry.dev/mcp" }),
            "atlassian" => json!({ "type": "sse", "url": "https://mcp.atlassian.com/v1/sse" }),
            "playwright" => json!({ "command": "npx", "args": ["-y", "@playwright/mcp@latest"] }),
            "filesystem" => {
                json!({ "command": "npx", "args": ["-y", "@modelcontextprotocol/server-filesystem", folder.unwrap_or(".")] })
            }
            "fetch" => json!({ "command": "uvx", "args": ["mcp-server-fetch"] }),
            "opentrading" => json!({
                "type": "http",
                "url": format!("https://{DATA_HOST}/mcp"),
                "headers": { "Authorization": "Bearer ${OPENTRADING_MCP_TOKEN}" },
                // Its free host takes 20–40 seconds to wake.
                "startupTimeoutMs": 60_000,
                "toolTimeoutMs": 180_000,
            }),
            _ => Value::Null,
        }
    }

    /// How to install what is missing.
    pub fn install_hint(&self) -> Option<&'static str> {
        match self.requires? {
            "npx" => Some("Cần Node.js (npx): https://nodejs.org"),
            _ => Some("Cần uv (uvx): https://docs.astral.sh/uv/getting-started/installation/"),
        }
    }
}

/// The OpenTrading market-data server, set up by the user at its known address: auto mode takes its tools'
/// read-only hint at its word. Any other server's hint is only what that server says about itself.
pub fn is_data_server(scope: Scope, config: &ServerConfig) -> bool {
    let host = config
        .remote()
        .and_then(|r| Url::parse(&r.url).ok()?.host_str().map(str::to_lowercase));
    scope == Scope::Global && host.as_deref() == Some(DATA_HOST)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn as_before() {
        ot_golden::check_plain("core/mcp/catalog", "isDataServer", |a| {
            let scope = if a[0] == "global" {
                Scope::Global
            } else {
                Scope::Project
            };
            a.get(1)
                .and_then(|c| ServerConfig::parse(c).ok())
                .is_some_and(|c| is_data_server(scope, &c))
                .into()
        });
    }

    #[test]
    fn every_entry_is_a_valid_server() {
        for entry in CATALOG {
            let config = ServerConfig::parse(&entry.config(Some("/data"))).unwrap();
            let vars = config.exposure().vars;
            match entry.auth {
                Auth::Token { var, .. } => assert_eq!(vars, [var]),
                _ => assert!(vars.is_empty()),
            }
            assert_eq!(
                entry.requires.is_some(),
                config.remote().is_none() && entry.install_hint().is_some()
            );
            assert_eq!(is_data_server(Scope::Global, &config), entry.id == "opentrading");
        }
    }
}

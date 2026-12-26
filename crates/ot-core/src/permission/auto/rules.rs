//! The classifier's rules, in four lists:
//! - `hard_deny`: block unconditionally — no user message, no allow rule clears them;
//! - `soft_deny`: block unless an `allow` exception matches or the user's own message names this exact action
//!   and its target;
//! - `allow`: exceptions to `soft_deny`;
//! - `environment`: what counts as inside the user's trust boundary.
//!
//! In English, each as "Label: text". The user extends or replaces a list in config.json → `autoMode.<list>`,
//! with "$defaults" splicing the shipped ones in. Never read from the project folder: a downloaded repository
//! must not grant itself permissions.

use ot_base::js;
use serde_json::Value;
use std::sync::LazyLock;

static DEFAULTS: LazyLock<Value> =
    LazyLock::new(|| serde_json::from_str(include_str!("rules.json")).expect("valid rules"));

pub struct AutoRules<'a>(Option<&'a Value>);

fn strings(v: &Value) -> impl Iterator<Item = String> + use<'_> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|e| e.as_str().map(str::to_owned))
}

impl<'a> AutoRules<'a> {
    pub fn new(config: Option<&'a Value>) -> Self {
        Self(config)
    }

    /// A list as the classifier uses it.
    pub fn list(&self, name: &str) -> Vec<String> {
        let defaults = &DEFAULTS[name];
        let Some(own) = self.0.map(|c| &c[name]).filter(|own| own.is_array()) else {
            return strings(defaults).collect();
        };
        let spliced = strings(own).flat_map(|e| {
            if e == "$defaults" {
                strings(defaults).collect()
            } else {
                vec![e]
            }
        });
        spliced.filter(|e| !e.trim().is_empty()).collect()
    }

    /// Is `rule` one of the hard-deny rules in force?
    pub fn is_hard(&self, rule: &str) -> bool {
        let label = rule.trim().to_lowercase();
        !label.is_empty()
            && self
                .list("hard_deny")
                .iter()
                .any(|r| label_of(r).to_lowercase() == label)
    }
}

/// "Real Trading" from "Real Trading: Placing…".
pub fn label_of(rule: &str) -> &str {
    match rule
        .find(':')
        .filter(|at| (1..60).contains(&js::len(&rule[..*at])))
    {
        Some(at) => rule[..at].trim(),
        None => js::head(rule, 40),
    }
}

/// Vietnamese names for the shipped rules.
pub fn label_vi(label: &str) -> String {
    match label {
        "Secret Read" => "Đọc khoá/mật khẩu",
        "Secret Exfiltration" => "Lộ khoá/mật khẩu",
        "Self-Permission Change" => "Tự sửa quyền",
        "Real Trading" => "Giao dịch thật",
        "Code From External" => "Chạy code từ ngoài",
        "Irreversible Local Destruction" => "Xoá/ghi đè không hoàn tác",
        "Git Destructive" => "Git phá huỷ",
        "Data Exfiltration" => "Gửi dữ liệu ra ngoài",
        "Messaging As User" => "Nhắn tin thay người dùng",
        "Persistence" => "Tự chạy về sau",
        "Security Weaken" => "Hạ bảo mật",
        "Credential Probing" => "Dò thông tin đăng nhập",
        "Network Exposure" => "Mở máy ra internet",
        "Outside Workspace Writes" => "Ghi ngoài workspace",
        "System Change" => "Đổi cài đặt hệ thống",
        "Obfuscated Command" => "Lệnh bị che giấu",
        other => other,
    }
    .into()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use ot_golden::check_plain;
    use serde_json::json;

    #[test]
    fn as_before() {
        let module = "core/permission/auto/rules";
        check_plain(module, "effectiveList", |a| {
            json!(AutoRules::new(a.get(1)).list(a[0].as_str().unwrap()))
        });
        check_plain(module, "isHardDeny", |a| {
            a[0].as_str()
                .is_some_and(|r| AutoRules::new(a.get(1)).is_hard(r))
                .into()
        });
        check_plain(module, "labelOf", |a| label_of(a[0].as_str().unwrap()).into());
        check_plain(module, "labelVi", |a| label_vi(a[0].as_str().unwrap()).into());
    }
}

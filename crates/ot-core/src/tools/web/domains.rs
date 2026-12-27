//! Domain presets for Vietnamese market research, and the hosts web_fetch may read without asking.

use ot_base::re;

pub const PRESETS: [(&str, &[&str]); 3] = [
    (
        "vn_finance",
        &[
            "cafef.vn",
            "vietstock.vn",
            "ndh.vn",
            "ssi.com.vn",
            "hsx.vn",
            "hnx.vn",
            "vsd.vn",
            "fireant.vn",
            "tinnhanhchungkhoan.vn",
            "vneconomy.vn",
            "cafebiz.vn",
            "vnexpress.net",
        ],
    ),
    (
        "vn_news",
        &[
            "vnexpress.net",
            "tuoitre.vn",
            "thanhnien.vn",
            "vneconomy.vn",
            "vietnamnet.vn",
            "dantri.com.vn",
            "baodautu.vn",
            "nhandan.vn",
        ],
    ),
    (
        "vn_official",
        &[
            "sbv.gov.vn",
            "gso.gov.vn",
            "ssc.gov.vn",
            "mof.gov.vn",
            "hsx.vn",
            "hnx.vn",
            "vsd.vn",
            "chinhphu.vn",
        ],
    ),
];

/// `cafef.vn` matches cafef.vn and s.cafef.vn, never notcafef.vn.
pub fn host_matches(host: &str, domain: &str) -> bool {
    let host = host.to_lowercase();
    let host = host.strip_suffix('.').unwrap_or(&host);
    let domain = domain.to_lowercase();
    let domain = domain.strip_prefix("*.").unwrap_or(&domain);
    let domain = domain.strip_prefix("www.").unwrap_or(domain);
    host.strip_suffix(domain)
        .is_some_and(|rest| rest.is_empty() || rest.ends_with('.'))
}

/// Read without a prompt: the presets' hosts and every *.gov.vn site.
pub fn is_preapproved(host: &str) -> bool {
    let host = host.to_lowercase();
    host == "gov.vn"
        || host.ends_with(".gov.vn")
        || PRESETS
            .iter()
            .flat_map(|(_, list)| *list)
            .any(|d| host_matches(&host, d))
}

/// A domain list from the model: bare hosts, no scheme or path.
pub fn clean_domains(list: &[String]) -> Vec<String> {
    let clean = |d: &String| {
        let d = d.trim().to_lowercase();
        let d = re!("^https?://").replace(&d, "");
        let d = d.split('/').next().unwrap_or_default();
        d.strip_prefix("www.").unwrap_or(d).to_owned()
    };
    list.iter()
        .map(clean)
        .filter(|d| re!(r"^[a-z0-9.-]+\.[a-z]{2,}$").is_match(d))
        .collect()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use ot_golden::check_plain;
    use serde_json::json;

    #[test]
    fn as_before() {
        let module = "core/tools/web/domains";
        check_plain(module, "hostMatches", |a| {
            host_matches(a[0].as_str().unwrap(), a[1].as_str().unwrap()).into()
        });
        check_plain(module, "isPreapproved", |a| {
            is_preapproved(a[0].as_str().unwrap()).into()
        });
        check_plain(module, "cleanDomains", |a| {
            json!(clean_domains(
                &serde_json::from_value::<Option<Vec<String>>>(a[0].clone())
                    .unwrap()
                    .unwrap_or_default()
            ))
        });
    }
}

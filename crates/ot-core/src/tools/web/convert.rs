//! A downloaded page as text the model can read.

use super::markdown::{is_absurd, is_too_deep, plain_text, render};
use dom_query::Document;
use dom_smoothie::{Config, Readability};
use ot_base::{js, re};
use tokio_util::sync::CancellationToken;

/// Charset from the Content-Type header, else a <meta charset>, else UTF-8: some Vietnamese sites still use
/// windows-1258.
pub fn decode(bytes: &[u8], content_type: &str) -> String {
    let head: String = bytes.iter().take(2048).map(|b| char::from(*b)).collect();
    let from = |found: Option<ot_base::Captures>| found.map(|m| m[1].to_owned());
    let label = from(re!(r#"(?i)charset=["']?([0-9A-Za-z_-]+)"#).captures(content_type))
        .or_else(|| from(re!(r#"(?i)<meta[^>]+charset=["']?([0-9A-Za-z_-]+)"#).captures(&head)));
    let encoding = label.and_then(|l| encoding_rs::Encoding::for_label(l.as_bytes()));
    encoding
        .unwrap_or(encoding_rs::UTF_8)
        .decode(bytes)
        .0
        .into_owned()
}

pub fn is_pdf(content_type: &str, bytes: &[u8]) -> bool {
    content_type.to_lowercase().contains("application/pdf") || bytes.starts_with(b"%PDF")
}

pub fn is_html(content_type: &str, text: &str) -> bool {
    re!("(?i)html|xml").is_match(content_type) || re!(r"(?i)^\s*<(!doctype html|html)").is_match(text)
}

/// Text-like types read as they are; anything else is binary.
pub fn is_textual(content_type: &str) -> bool {
    content_type.is_empty()
        || re!(r"(?i)^(text/|application/(json|xml|javascript|x-ndjson|ld\+json|rss|atom))")
            .is_match(content_type)
}

pub struct Converted {
    pub title: Option<String>,
    pub markdown: String,
    /// The main article was found; otherwise this is the whole page without its menus.
    pub article: bool,
}

fn some(text: &str) -> Option<String> {
    Some(text.trim()).filter(|t| !t.is_empty()).map(str::to_owned)
}

/// Main content as markdown: pages of cafef or vietstock are mostly menus and ads. Pages without an article
/// (data tables, listings) fall back to the whole body minus navigation.
pub fn html_to_markdown(html: &str, base: &str) -> Converted {
    let page = (!is_absurd(html)).then(|| Document::from(html));
    // What reads the page below calls itself for each level.
    let Some(page) = page.filter(|p| !is_too_deep(p)) else {
        return Converted {
            title: None,
            markdown: plain_text(html),
            article: false,
        };
    };
    let config = Config {
        char_threshold: 300,
        ..Config::default()
    };
    let article =
        Readability::with_document(page.clone(), Some(base), Some(config)).and_then(|mut r| r.parse());
    if let Ok(article) = article
        && js::len(article.text_content.trim()) > 300
    {
        return Converted {
            title: some(&article.title),
            markdown: render(&Document::fragment(&*article.content), base),
            article: true,
        };
    }
    let title = some(&page.select("title").text());
    page.select("nav, header, footer, aside, script, style, noscript, svg")
        .remove();
    // A search box, a sign-up: not the page itself, which some sites wrap whole in one form.
    let whole = js::len(&page.select("body").text());
    for form in page.select("form").nodes() {
        if js::len(&form.text()) * 2 < whole {
            form.remove_from_parent();
        }
    }
    // Menus, sidebars and ad slots that are plain divs on many Vietnamese news sites.
    let menu = re!(
        r"(^|[\s_-])(menu|nav|navbar|breadcrumb|sidebar|footer|header|banner|ads?|advert|social|share|popup|modal|cookie)([\s_-]|$)"
    );
    for node in page.select("body [class], body [id]").nodes() {
        let name = |attr| node.attr(attr).map(|v| v.to_lowercase()).unwrap_or_default();
        if menu.is_match(&format!("{} {}", name("class"), name("id"))) {
            node.remove_from_parent();
        }
    }
    Converted {
        title,
        markdown: render(&page, base),
        article: false,
    }
}

/// Text of a PDF and its number of pages.
pub fn pdf_text(bytes: &[u8], stop: &CancellationToken) -> Result<(String, usize), String> {
    let pages = crate::fs::documents::pdf(bytes, stop).map_err(|e| format!("Could not read the PDF: {e}"))?;
    let text = pages.join("\n");
    Ok((
        re!(r"[ \t]+\n").replace_all(&text, "\n").trim().to_owned(),
        pages.len(),
    ))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use ot_golden::{calls, check_plain};

    #[test]
    fn as_before() {
        let module = "core/tools/web/convert";
        check_plain(module, "isHtml", |a| {
            is_html(a[0].as_str().unwrap(), a[1].as_str().unwrap()).into()
        });
        check_plain(module, "isTextual", |a| is_textual(a[0].as_str().unwrap()).into());
        // The same content; blank lines and escapes may differ.
        let words = |text: &str| re!(r"[\s\\|-]+").replace_all(text, " ").into_owned();
        for case in calls(module, "htmlToMarkdown") {
            let got = html_to_markdown(case.args[0].as_str().unwrap(), case.args[1].as_str().unwrap());
            let want = case.outcome.unwrap();
            assert_eq!(words(&got.markdown), words(want["markdown"].as_str().unwrap()));
            assert_eq!(
                (got.title.as_deref(), got.article),
                (want["title"].as_str(), want["extracted"] == true)
            );
        }
    }

    #[test]
    fn a_page_without_an_article_loses_its_menus() {
        let page = "<html><head><title> Bảng giá </title></head><body class=\"page header\"><div class=\"main-menu\">MENU</div>\
            <table><tr><th>Mã</th><th>Giá</th></tr><tr><td>FPT</td><td>120</td></tr></table><a href=\"/x\"><img src=\"a.png\"></a><p id=\"top_ads\">QC</p></body></html>";
        let got = html_to_markdown(page, "https://a.vn/");
        assert!(!got.article && got.title.as_deref() == Some("Bảng giá"));
        assert!(
            got.markdown.contains("FPT") && got.markdown.contains('|'),
            "{}",
            got.markdown
        );
        assert!(
            !got.markdown.contains("MENU") && !got.markdown.contains("QC") && !got.markdown.contains("](/x)")
        );
    }

    #[test]
    fn a_page_inside_one_form_is_read() {
        let page = "<html><body><form id=aspnetForm><input value=x><form></form><table><tr><th>Mã</th><th>Giá</th></tr><tr><td>FPT</td><td>120</td></tr></table></form><form><label>Tìm</label></form></body></html>";
        let got = html_to_markdown(page, "https://a.vn/").markdown;
        assert_eq!(got, "| Mã | Giá |\n| --- | --- |\n| FPT | 120 |");
    }

    #[test]
    fn charsets() {
        assert_eq!(
            decode(b"<meta charset=\"windows-1252\">caf\xe9", ""),
            "<meta charset=\"windows-1252\">café"
        );
        assert_eq!(decode("Đồng".as_bytes(), "text/plain; charset=khong-co"), "Đồng");
    }
}

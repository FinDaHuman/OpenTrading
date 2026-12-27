//! HTML as markdown for a model that reads figures: every cell of a table keeps the labels of its row and its
//! column, and text and links stay as they were written, without escapes.

use dom_query::{Document, NodeRef};
use ot_base::re;
use std::collections::HashMap;
use url::Url;

/// Elements inside each other. Pages have a few dozen; the parsers and [`render`] call themselves for each
/// level, so a page made to nest thousands would overflow the stack.
const MAX_DEPTH: usize = 256;
/// A merged cell never spans more than this.
const MAX_SPAN: usize = 100;
/// More cells than this once merged ones are spread out: the rest of the table is left out, and said.
const MAX_CELLS: usize = 20_000;

const SKIPPED: &str = "script style noscript iframe button select svg img head template";
const BLOCKS: &str = "address article aside dd details div dl dt fieldset figcaption figure form footer header main nav p section summary body html center";
/// Often left open: a list of thousands of these is not deep.
const UNCLOSED: &str = "li p td th tr dd dt option tbody thead tfoot colgroup area base br col embed hr img input link meta param source track wbr";

fn listed(list: &str, name: &str) -> bool {
    list.split(' ').any(|n| n == name)
}

/// Measured on what the parser really built, without calling itself: raw tags lie about their nesting.
pub fn is_too_deep(document: &Document) -> bool {
    let mut left = vec![(document.root(), 0)];
    while let Some((node, depth)) = left.pop() {
        if depth > MAX_DEPTH {
            return true;
        }
        left.extend(
            node.children()
                .into_iter()
                .filter(NodeRef::is_element)
                .map(|child| (child, depth + 1)),
        );
    }
    false
}

/// The page without comments and without the elements `start` finds, up to their closing tags. Never closed, a
/// comment or a script takes the rest of the page, as in a browser; a head ends where the body starts, as HTML
/// lets it, and of any other only the tag goes. Every letter is looked at once per kind: a page of openings alone
/// must not take minutes.
fn without(html: &str, start: &ot_base::Regex) -> String {
    let (mut out, mut at) = (String::with_capacity(html.len()), 0);
    let mut unclosed: Vec<String> = Vec::new();
    while let Some(found) = start.captures_at(html, at) {
        let Some(whole) = found.get(0) else { break };
        out.push_str(&html[at..whole.start()]);
        out.push(' ');
        let rest = &html[whole.end()..];
        let end = match found.get(1) {
            None => rest.find("-->").map(|i| i + 3),
            Some(name) => {
                let name = name.as_str().to_ascii_lowercase();
                let end = (!unclosed.contains(&name))
                    .then(|| closing(rest, &name))
                    .flatten();
                if end.is_none() && !matches!(name.as_str(), "script" | "style" | "textarea" | "title") {
                    // To the end of its tag, or of a head's content.
                    let body = (name == "head").then(|| re!(r"(?i)<body\b").find(rest)).flatten();
                    unclosed.push(name);
                    body.map(|b| b.start()).or_else(|| rest.find('>').map(|i| i + 1))
                } else {
                    end
                }
            }
        };
        let Some(end) = end else { return out };
        at = whole.end() + end;
    }
    out + &html[at..]
}

/// Right after `</name …>`.
fn closing(html: &str, name: &str) -> Option<usize> {
    for (i, _) in html.match_indices("</") {
        let after = &html[i + 2..];
        if after
            .get(..name.len())
            .is_some_and(|n| n.eq_ignore_ascii_case(name))
        {
            let tail = &after[name.len()..];
            let space = tail.len() - tail.trim_start().len();
            if tail[space..].starts_with('>') {
                return Some(i + 2 + name.len() + space + 1);
            }
        }
    }
    None
}

/// Many times deeper than any page, by its raw tags. The parser's time grows with the square of the depth, so
/// such a page is not given to it at all. Only for this: what is really built, [`is_too_deep`] measures.
pub fn is_absurd(html: &str) -> bool {
    let html = without(html, re!(r"(?i)<!--|<(script|style|textarea|title)\b"));
    let tags = re!(r"(?i)<(/?)([a-z][a-z0-9]*)");
    let mut open: HashMap<String, usize> = HashMap::new();
    let mut depth = 0;
    for tag in tags.captures_iter(&html) {
        let name = tag[2].to_ascii_lowercase();
        if listed(UNCLOSED, &name) {
            continue;
        }
        let own = open.entry(name).or_default();
        if tag[1].is_empty() {
            (*own, depth) = (*own + 1, depth + 1);
        } else if *own > 0 {
            (*own, depth) = (*own - 1, depth - 1);
        }
        if depth > 16 * MAX_DEPTH {
            return true;
        }
    }
    false
}

/// The words of a page too deep to read as a tree.
pub fn plain_text(html: &str) -> String {
    let text = without(html, re!(r"(?i)<!--|<(script|style|noscript|svg|head)\b"));
    let text = re!(r"(?i)</?(p|div|br|li|tr|table|h[1-6]|section|article)\b[^>]*>").replace_all(&text, "\n");
    let text = re!(r"(?s)<[^>]*>").replace_all(&text, " ");
    let text = Document::fragment(text.as_ref()).text().to_string();
    let text = re!(r"[^\S\n]+").replace_all(&text, " ");
    re!(r"\s*\n\s*").replace_all(&text, "\n").trim().to_owned()
}

/// The page's body, or a fragment.
pub fn render(document: &Document, base: &str) -> String {
    let body = document.select("body");
    let root = body.nodes().first().copied().unwrap_or_else(|| document.root());
    let mut writer = Writer {
        base: Url::parse(base).ok(),
        ..Writer::default()
    };
    writer.children(&root);
    let text = re!(r"[^\S\n]+\n").replace_all(&writer.out, "\n");
    re!(r"\n{3,}").replace_all(&text, "\n\n").trim().to_owned()
}

#[derive(Default)]
struct Writer {
    base: Option<Url>,
    out: String,
    /// Inside bold or italic words already: marks do not nest.
    bold: bool,
    italic: bool,
}

fn name_of(node: &NodeRef) -> String {
    node.node_name()
        .map(|n| n.to_ascii_lowercase())
        .unwrap_or_default()
}

/// Every line after the first moved right.
fn indented(text: &str, by: usize) -> String {
    text.trim().replace('\n', &format!("\n{}", " ".repeat(by)))
}

/// Descendants named `name` that belong to this table, not to one inside it.
fn own<'a>(node: &NodeRef<'a>, name: &str, found: &mut Vec<NodeRef<'a>>) {
    for child in node.children() {
        let at = name_of(&child);
        if at == name {
            found.push(child);
        } else if at != "table" {
            own(&child, name, found);
        }
    }
}

struct Cell {
    text: String,
    header: bool,
}

struct Line {
    cells: Vec<Cell>,
    /// One cell over the whole width: the title of the rows under it.
    title: bool,
}

impl Writer {
    /// What an element's content gives on its own.
    fn inner(&self, node: &NodeRef) -> String {
        let mut writer = Self {
            base: self.base.clone(),
            out: String::new(),
            bold: self.bold,
            italic: self.italic,
        };
        writer.children(node);
        writer.out.trim().to_owned()
    }

    fn inline(&self, node: &NodeRef) -> String {
        re!(r"\s+").replace_all(&self.inner(node), " ").into_owned()
    }

    fn block(&mut self, text: &str) {
        if !text.is_empty() {
            self.gap();
            self.out.push_str(text);
            self.gap();
        }
    }

    fn gap(&mut self) {
        let end = self.out.trim_end_matches([' ', '\n']).len();
        self.out.truncate(end);
        if end > 0 {
            self.out.push_str("\n\n");
        }
    }

    fn text(&mut self, text: &str) {
        let flat = re!(r"[ \t\r\n\f]+").replace_all(text, " ");
        let fresh = self.out.is_empty() || self.out.ends_with([' ', '\n']);
        self.out.push_str(if fresh {
            flat.trim_start_matches(' ')
        } else {
            &flat
        });
    }

    /// Words of an element, already rendered; the spaces around them stay outside of `open` and `close`.
    /// Blocks among them stand on their own.
    fn put(&mut self, node: &NodeRef, text: &str, open: &str, close: &str) {
        if text.contains('\n') {
            return self.block(text);
        }
        let around = node.text();
        if around.starts_with(char::is_whitespace) {
            self.text(" ");
        }
        if !text.is_empty() {
            self.out.push_str(&format!("{open}{text}{close}"));
            if around.ends_with(char::is_whitespace) {
                self.text(" ");
            }
        }
    }

    /// `**x**`. Everything is rendered once, however deep the marks stand in each other.
    fn marked(&mut self, node: &NodeRef, mark: &str) {
        let before = (self.bold, self.italic);
        let open = if mark == "**" {
            &mut self.bold
        } else {
            &mut self.italic
        };
        if std::mem::replace(open, true) {
            return self.children(node);
        }
        let text = self.inner(node);
        (self.bold, self.italic) = before;
        // One line broken by hand stays one.
        let text = if text.contains("\n\n") || text.contains("\n|") || text.contains("\n- ") {
            text
        } else {
            text.replace('\n', " ")
        };
        let mark = if text.contains(mark) { "" } else { mark };
        self.put(node, &text, mark, mark);
    }

    fn link(&mut self, node: &NodeRef) {
        let text = self.inner(node);
        let href = node
            .attr("href")
            .map(|h| h.trim().to_string())
            .unwrap_or_default();
        let url = match &self.base {
            Some(base) => base.join(&href).map_or_else(
                |_| href.clone(),
                |u| {
                    if u.fragment().is_none() && href.contains("://") {
                        href.clone()
                    } else {
                        u.to_string()
                    }
                },
            ),
            None => href.clone(),
        };
        let web =
            !href.is_empty() && !href.starts_with('#') && !re!("(?i)^(javascript|data):").is_match(&href);
        // A whole card inside a link: its content is worth more than the link.
        if !web || text.is_empty() || text.contains('\n') {
            return self.put(node, &text, "", "");
        }
        let url = url.replace(' ', "%20").replace('(', "%28").replace(')', "%29");
        self.out.push_str(&format!("[{text}]({url})"));
    }

    fn list(&mut self, node: &NodeRef, ordered: bool) {
        let mut number = node
            .attr("start")
            .and_then(|s| s.trim().parse::<i64>().ok())
            .unwrap_or(1);
        let mut items = Vec::new();
        for item in node.children().iter().filter(|c| c.is_element()) {
            let text = self.inner(item);
            if text.is_empty() {
                continue;
            }
            // A list right inside a list belongs to the item before it.
            if matches!(name_of(item).as_str(), "ul" | "ol") {
                items.push(format!("  {}", indented(&text, 2)));
                continue;
            }
            let mark = if ordered {
                format!("{number}. ")
            } else {
                "- ".into()
            };
            items.push(format!("{mark}{}", indented(&text, mark.len())));
            number += 1;
        }
        self.block(&items.join("\n"));
    }

    /// Merged cells are spread over every place they cover, so each figure has its labels.
    fn grid(&self, rows: &[NodeRef]) -> (Vec<Line>, bool) {
        let mut grid: Vec<Line> = Vec::new();
        // Cells still reaching down from above: column → rows left, and what they say.
        let mut above: Vec<Option<(usize, String, bool)>> = Vec::new();
        let mut cells = 0;
        for row in rows {
            let mut line: Vec<Cell> = Vec::new();
            let from_above = |line: &mut Vec<Cell>, above: &mut Vec<Option<(usize, String, bool)>>| {
                while let Some(Some((left, text, header))) = above.get_mut(line.len()) {
                    line.push(Cell {
                        text: text.clone(),
                        header: *header,
                    });
                    *left -= 1;
                    if *left == 0 {
                        above[line.len() - 1] = None;
                    }
                }
            };
            let mut own = row.children();
            own.retain(|c| matches!(name_of(c).as_str(), "td" | "th"));
            let title = own.len() == 1 && !above.iter().any(Option::is_some);
            for cell in &own {
                from_above(&mut line, &mut above);
                let span = |name: &str| {
                    cell.attr(name)
                        .and_then(|n| n.trim().parse::<usize>().ok())
                        .unwrap_or(1)
                        .clamp(1, MAX_SPAN)
                };
                let (text, header) = (self.inline(cell).replace('|', "\\|"), name_of(cell) == "th");
                for _ in 0..span("colspan") {
                    let down = span("rowspan");
                    if down > 1 {
                        if above.len() <= line.len() {
                            above.resize_with(line.len() + 1, || None);
                        }
                        above[line.len()] = Some((down - 1, text.clone(), header));
                    }
                    line.push(Cell {
                        text: text.clone(),
                        header,
                    });
                }
            }
            from_above(&mut line, &mut above);
            cells += line.len();
            if cells > MAX_CELLS {
                return (grid, true);
            }
            if line.iter().any(|c| !c.text.is_empty()) {
                let title = title && line.len() > 1;
                grid.push(Line { cells: line, title });
            }
        }
        (grid, false)
    }

    fn table(&mut self, node: &NodeRef) {
        let mut rows = Vec::new();
        own(node, "tr", &mut rows);
        if let Some(caption) = node.children().iter().find(|c| name_of(c) == "caption") {
            let caption = self.inline(caption);
            self.block(&caption);
        }
        let mut nested = Vec::new();
        rows.iter().for_each(|row| own(row, "table", &mut nested));
        if !nested.is_empty() {
            // A table used for layout: what each row holds, one after the other.
            for row in rows {
                self.children(&row);
                self.gap();
            }
            return;
        }
        let (grid, cut) = self.grid(&rows);
        let columns = grid.iter().map(|l| l.cells.len()).max().unwrap_or(0);
        if columns == 0 {
            return;
        }
        // Rows of header cells only, from the top. Stacked ones become one: "2026 / Q1". A title under them
        // names the rows that follow, not the columns.
        let first = grid.iter().position(|row| !row.title).unwrap_or(0);
        let is_head = |row: &Line| row.cells.len() > 1 && row.cells.iter().all(|c| c.header);
        let heads = grid
            .iter()
            .enumerate()
            .take_while(|(i, row)| is_head(row) && (*i < first || !row.title))
            .count();
        let heads = if heads == grid.len() { 1.min(heads) } else { heads };
        let head = (0..columns).map(|column| {
            let mut parts: Vec<&str> = Vec::new();
            for text in grid[..heads]
                .iter()
                .filter_map(|row| row.cells.get(column))
                .map(|c| c.text.as_str())
            {
                if !text.is_empty() && !parts.contains(&text) {
                    parts.push(text);
                }
            }
            parts.join(" / ")
        });
        let line = |cells: Vec<String>| format!("| {} |", cells.join(" | "));
        let mut lines = vec![line(head.collect()), line(vec!["---".into(); columns])];
        lines.extend(grid[heads..].iter().map(|row| {
            line(
                (0..columns)
                    .map(|i| row.cells.get(i).filter(|_| i == 0 || !row.title))
                    .map(|c| c.map(|c| c.text.clone()).unwrap_or_default())
                    .collect(),
            )
        }));
        if cut {
            lines.push("[the rest of this table is too large and was left out]".into());
        }
        self.block(&lines.join("\n"));
    }

    fn children(&mut self, node: &NodeRef) {
        for child in node.children() {
            self.node(&child);
        }
    }

    fn node(&mut self, node: &NodeRef) {
        if node.is_text() {
            return self.text(&node.text());
        }
        if !node.is_element() {
            return;
        }
        let name = name_of(node);
        match name.as_str() {
            _ if listed(SKIPPED, &name) => {}
            "br" => {
                let end = self.out.trim_end_matches(' ').len();
                self.out.truncate(end);
                self.out.push('\n');
            }
            "hr" => self.block("* * *"),
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                let text = self.inline(node);
                if !text.is_empty() {
                    self.block(&format!(
                        "{} {text}",
                        "#".repeat(usize::from(name.as_bytes()[1] - b'0'))
                    ));
                }
            }
            "ul" | "ol" | "menu" => self.list(node, name == "ol"),
            "blockquote" => {
                let text = self.inner(node);
                let quoted: Vec<String> = text
                    .lines()
                    .map(|l| format!("> {l}").trim_end().to_owned())
                    .collect();
                self.block(&quoted.join("\n"));
            }
            "pre" => {
                let text = node.text();
                let fence = if text.contains("```") { "````" } else { "```" };
                self.block(&format!("{fence}\n{}\n{fence}", text.trim_matches('\n')));
            }
            "code" | "kbd" | "samp" => {
                let text = node.text();
                let fence = if text.contains('`') { "``" } else { "`" };
                if !text.trim().is_empty() {
                    self.out.push_str(&format!("{fence}{}{fence}", text.trim()));
                }
            }
            "a" => self.link(node),
            "b" | "strong" => self.marked(node, "**"),
            "i" | "em" => self.marked(node, "_"),
            "table" => self.table(node),
            _ if listed(BLOCKS, &name) => {
                self.gap();
                self.children(node);
                self.gap();
            }
            // Cells outside a readable table still stand apart.
            "td" | "th" => {
                self.children(node);
                self.text(" ");
            }
            _ => self.children(node),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn md(html: &str) -> String {
        render(
            &Document::from(format!("<html><body>{html}</body></html>")),
            "https://a.vn/p/",
        )
    }

    #[test]
    fn every_figure_keeps_its_labels() {
        assert_eq!(
            md(
                "<table class=x><tr><th>Doanh thu</th><td>100</td><td>200</td></tr><tr><th>LNST</th><td>10</td><td>20</td></tr></table>"
            ),
            "|  |  |  |\n| --- | --- | --- |\n| Doanh thu | 100 | 200 |\n| LNST | 10 | 20 |"
        );
        assert_eq!(
            md(
                "<table><tr><th rowspan=2>Mã</th><th colspan=2>2026</th></tr><tr><th>Q1</th><th>Q2</th></tr><tr><td>FPT</td><td>1</td><td>2</td></tr><tr><td rowspan='2'>HPG</td><td>3</td><td>4|5</td></tr><tr><td colspan=2>6</td></tr></table>"
            ),
            "| Mã | 2026 / Q1 | 2026 / Q2 |\n| --- | --- | --- |\n| FPT | 1 | 2 |\n| HPG | 3 | 4\\|5 |\n| HPG | 6 | 6 |"
        );
        assert_eq!(
            md("<table><tr><td>Giá</td><td><b>12</b></td></tr></table>"),
            "|  |  |\n| --- | --- |\n| Giá | **12** |"
        );
        // A table for layout around a real one.
        let nested = md(
            "<table><tr><td>Trái</td><td><table><tr><th>Mã</th><th>Giá</th></tr><tr><td>FPT</td><td>120</td></tr></table></td></tr></table>",
        );
        assert_eq!(nested, "Trái\n\n| Mã | Giá |\n| --- | --- |\n| FPT | 120 |");
        // A balance sheet: each part under its own title.
        assert_eq!(
            md(
                "<table><tr><th>Mục</th><th>Q1</th></tr><tr><th colspan=2>Tài sản</th></tr><tr><td>Tiền</td><td>5</td></tr><tr><th colspan=2>Nợ</th></tr><tr><td>Vay</td><td>3</td></tr></table>"
            ),
            "| Mục | Q1 |\n| --- | --- |\n| Tài sản |  |\n| Tiền | 5 |\n| Nợ |  |\n| Vay | 3 |"
        );
        let wide = md(&format!(
            "<table>{}</table>",
            "<tr><td colspan=9999>x</td><td>y</td></tr>".repeat(300)
        ));
        assert!(wide.contains("too large and was left out") && wide.len() < 200_000);
    }

    #[test]
    fn text_and_links_stay_as_written() {
        assert_eq!(
            md("<p>S&amp;P 500 ~ 5% * 3_a_b [x] &lt;div&gt;</p><p>1. a</p>"),
            "S&P 500 ~ 5% * 3_a_b [x] <div>\n\n1. a"
        );
        assert_eq!(
            md(
                "<a href='/x?a=1&amp;b=2'>giá <b>mới</b></a>, <a href='/a(b)_c'>n</a>, <a href='https://b.vn/c?d=1&amp;e=2'>q</a> <a href='javascript:x()'>nút</a> <a href='/y'><img src=a></a>"
            ),
            "[giá **mới**](https://a.vn/x?a=1&b=2), [n](https://a.vn/a%28b%29_c), [q](https://b.vn/c?d=1&e=2) nút"
        );
        assert_eq!(
            md(
                "<h1>A <b>b</b></h1><ul><li>x<ul><li>y</li></ul></li><li><p>z</p><p>t</p></li></ul><ol start=3><li>a</li><li>b</li></ol><blockquote>q<br>r</blockquote><pre><code>a &lt; b\n  c</code></pre><p>x <code>y`z</code><em> e </em>s</p><hr>"
            ),
            "# A **b**\n\n- x\n\n  - y\n- z\n\n  t\n\n3. a\n4. b\n\n> q\n> r\n\n```\na < b\n  c\n```\n\nx ``y`z`` _e_ s\n\n* * *"
        );
    }

    #[test]
    fn a_page_made_to_nest_is_read_as_text() {
        for (open, close) in [
            ("<b><i>", "</i></b>"),
            ("<ul><li>", "</li></ul>"),
            ("<div>", "</div>"),
            ("<span>", ""),
            ("<table><tr><td>", ""),
            ("<table><tr><td></zz></zz>", ""),
            ("<b/>", ""),
            ("<div/>", ""),
            ("<div></zz>", ""),
            ("<ruby><rt>", ""),
            ("<select><optgroup>", ""),
        ] {
            let page = format!(
                "<html><head><title>x</title></head><body>{}giá FPT 120{}</body></html>",
                open.repeat(8_000),
                close.repeat(8_000)
            );
            let began = std::time::Instant::now();
            let got = super::super::convert::html_to_markdown(&page, "https://a.vn/");
            assert_eq!(got.markdown, "giá FPT 120");
            assert!(began.elapsed().as_secs() < 5, "{open}: {:?}", began.elapsed());
        }
        // Old pages leave many elements open that end by themselves, and scripts are full of tags.
        let old = "<ul><li>a<li>b<p>c<br></ul><table><tr><td>x</table>".repeat(500);
        assert!(!is_too_deep(&Document::from(old)));
        let script = format!(
            "<script>var d=[{}];</script><table><tr><th>Mã</th><th>Giá</th></tr><tr><td>FPT</td><td>120</td></tr></table>",
            r#""<div class=a><p>x<\/p><\/div>","#.repeat(300)
        );
        assert_eq!(
            super::super::convert::html_to_markdown(&script, "https://a.vn/").markdown,
            "| Mã | Giá |\n| --- | --- |\n| FPT | 120 |"
        );
    }

    #[test]
    fn marks_inside_marks_cost_nothing() {
        let began = std::time::Instant::now();
        let nested = format!("<p>{}giá{}</p>", "<b><i>".repeat(60), "</i></b>".repeat(60));
        assert_eq!(md(&nested), "**_giá_**");
        assert_eq!(
            md("<b>a <b>b</b><br>c</b> <b><p>x</p><p>y</p></b>"),
            "**a b c**\n\nx\n\ny"
        );
        assert!(began.elapsed().as_secs() < 2);
    }

    /// The time must grow with the page, not with its square.
    #[test]
    fn openings_that_never_close_take_no_time() {
        let started = std::time::Instant::now();
        for page in ["<script ", "<title>", "<!-- ", "<script></", "<style>x</script>"] {
            let page = page.repeat(100_000);
            is_absurd(&page);
            plain_text(&page);
        }
        assert!(started.elapsed().as_secs() < 8, "{:?}", started.elapsed());
        let page = "<p>một</p><!-- <p>ẩn --><SCRIPT>a</b></Script >hai<style>b";
        assert_eq!(
            without(page, re!(r"(?i)<!--|<(script|style)\b")),
            "<p>một</p>  hai "
        );
        // HTML lets a head go unclosed; only its tag goes when no body says where it ends.
        let deep = "<div>".repeat(300);
        for page in [
            format!("<html><head><title>FPT</title><body><p>Giá FPT 73.000</p>{deep}"),
            format!("<html><head><p>Giá FPT 73.000</p><svg><noscript>{deep}cuối"),
        ] {
            assert!(plain_text(&page).contains("Giá FPT 73.000"), "{page}");
        }
        assert!(plain_text(&format!("<svg>{deep}cuối")).contains("cuối"));
    }
}

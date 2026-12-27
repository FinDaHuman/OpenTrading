//! Excel (.xlsx) and Word (.docx) as text: broker statements and financial reports often come as one of these.
//! Both are ZIP files of XML. Formulas show their last computed value; dates stay Excel serial numbers unless
//! the cell is typed as a date string; numbers are shown to 15 significant digits, as Excel does. Parts are
//! capped by what they actually inflate to: a crafted file can lie about its declared size.

use ot_base::{js, re};
use roxmltree::{Document, Node, ParsingOptions};
use std::collections::HashMap;
use std::io::{Cursor, Read};
use zip::ZipArchive;
use zip::result::ZipError;

const MAX_ENTRY_BYTES: u64 = 32 * 1024 * 1024;
/// The namespace of a relationship id (`r:id`).
const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

struct Package<'a>(ZipArchive<Cursor<&'a [u8]>>);

impl<'a> Package<'a> {
    fn open(bytes: &'a [u8]) -> Result<Self, String> {
        let archive = ZipArchive::new(Cursor::new(bytes));
        archive
            .map(Self)
            .map_err(|_| "not a valid ZIP file (it may be damaged or password-protected)".into())
    }

    /// The text of a part; none when the package lacks it.
    fn part(&mut self, name: &str) -> Result<Option<String>, String> {
        let file = match self.0.by_name(name) {
            Ok(file) => file,
            Err(ZipError::FileNotFound) => return Ok(None),
            Err(ZipError::UnsupportedArchive(why)) if why == ZipError::PASSWORD_REQUIRED => {
                return Err("the file is password-protected and cannot be read".into());
            }
            Err(e) => return Err(format!("part {name} cannot be read: {e}")),
        };
        let mut bytes = Vec::new();
        file.take(MAX_ENTRY_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| format!("part {name} is damaged"))?;
        if bytes.len() as u64 > MAX_ENTRY_BYTES {
            return Err(format!("part {name} is too large once decompressed"));
        }
        Ok(Some(String::from_utf8_lossy(&bytes).into_owned()))
    }
}

fn parse<'t>(name: &str, text: &'t str) -> Result<Document<'t>, String> {
    let options = ParsingOptions {
        nodes_limit: 20_000_000,
        ..ParsingOptions::default()
    };
    let text = text.trim_start_matches('\u{feff}');
    Document::parse_with_options(text, options).map_err(|e| format!("part {name} is damaged: {e}"))
}

/// Elements by local name: the prefix is the writer's choice.
fn tags<'a, 'i>(node: Node<'a, 'i>, name: &'static str) -> impl Iterator<Item = Node<'a, 'i>> {
    node.descendants()
        .skip(1)
        .filter(move |n| n.is_element() && n.tag_name().name() == name)
}

/// All text under `node`.
fn text_of(node: Node) -> String {
    node.descendants()
        .filter(Node::is_text)
        .filter_map(|n| n.text())
        .collect()
}

#[derive(serde::Serialize, serde::Deserialize)]
pub struct Workbook {
    /// Every sheet with its row count.
    pub sheets: Vec<(String, usize)>,
    /// The sheet that was read.
    pub index: usize,
    pub rows: Vec<Vec<String>>,
}

/// A stored double as Excel shows it: 15 significant digits (0.30000000000000004 is the 0.3 the user sees).
fn excel_number(text: &str) -> String {
    match text.trim().parse::<f64>() {
        Ok(n) if n.is_finite() => js::number(format!("{n:.14e}").parse().unwrap_or(n)),
        _ => text.to_owned(),
    }
}

/// "C12" → 2.
fn column_of(name: &str) -> usize {
    let letters = name.bytes().take_while(u8::is_ascii_alphabetic);
    letters
        .fold(0, |n: usize, c| {
            n.saturating_mul(26)
                .saturating_add(usize::from(c.to_ascii_uppercase() - b'A') + 1)
        })
        .saturating_sub(1)
}

/// Excel's own limits: a crafted reference must not make us build an enormous row.
const MAX_COLUMNS: usize = 16_384;
const MAX_ROWS: usize = 1_048_576;
/// Rows of a few bytes can each reach the last column: together no more than this.
const MAX_CELLS: usize = 20_000_000;

/// One sheet's cells as text, chosen by exact name, else by 1-based number (default the first).
pub fn read_xlsx(bytes: &[u8], pick: Option<&str>) -> Result<Workbook, String> {
    let mut package = Package::open(bytes)?;
    let book = package
        .part("xl/workbook.xml")?
        .ok_or("no xl/workbook.xml: not an Excel .xlsx file")?;
    let rels = package
        .part("xl/_rels/workbook.xml.rels")?
        .unwrap_or_else(|| "<r/>".into());
    let rels = parse("workbook.xml.rels", &rels)?;
    let targets: HashMap<&str, &str> = tags(rels.root(), "Relationship")
        .filter_map(|r| Some((r.attribute("Id")?, r.attribute("Target")?)))
        .collect();
    let book = parse("workbook.xml", &book)?;
    let entries: Vec<(String, String)> = tags(book.root(), "sheet")
        .enumerate()
        .map(|(i, s)| {
            let name = s
                .attribute("name")
                .map_or_else(|| format!("Sheet{}", i + 1), str::to_owned);
            let target = s.attribute((REL, "id")).and_then(|id| targets.get(id));
            let target = target.map_or_else(|| format!("worksheets/sheet{}.xml", i + 1), |t| (*t).to_owned());
            let target = target.trim_start_matches('/');
            (
                name,
                format!("xl/{}", target.strip_prefix("xl/").unwrap_or(target)),
            )
        })
        .collect();
    let mut sheets = Vec::new();
    for (name, path) in &entries {
        let text = package.part(path)?.unwrap_or_default();
        sheets.push((
            name.clone(),
            re!(r"<(?:[0-9A-Za-z_.-]+:)?row[\s>]").find_iter(&text).count(),
        ));
    }
    let want = pick.map(str::trim).filter(|w| !w.is_empty());
    let index = match want {
        None => Some(0),
        // A sheet named "2026" is that sheet, not the 2026th.
        Some(want) => entries
            .iter()
            .position(|(name, _)| name.trim().to_lowercase() == want.to_lowercase())
            .or_else(|| want.parse::<usize>().ok()?.checked_sub(1)),
    };
    let Some((index, (_, path))) = index.and_then(|i| Some((i, entries.get(i)?))) else {
        if entries.is_empty() && want.is_none() {
            return Ok(Workbook {
                sheets,
                index: 0,
                rows: Vec::new(),
            });
        }
        let names: Vec<String> = entries
            .iter()
            .enumerate()
            .map(|(i, (n, _))| format!("{}. {n}", i + 1))
            .collect();
        return Err(format!(
            "no sheet \"{}\". Sheets: {}",
            want.unwrap_or_default(),
            names.join(" · ")
        ));
    };
    let strings = package
        .part("xl/sharedStrings.xml")?
        .unwrap_or_else(|| "<s/>".into());
    let strings = parse("sharedStrings.xml", &strings)?;
    let shared: Vec<String> = tags(strings.root(), "si")
        .map(|si| tags(si, "t").map(text_of).collect())
        .collect();
    let sheet = package.part(path)?.unwrap_or_else(|| "<s/>".into());
    let sheet = parse(path, &sheet)?;
    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut total = 0;
    for row in tags(sheet.root(), "row") {
        let at = row
            .attribute("r")
            .and_then(|r| r.parse::<usize>().ok()?.checked_sub(1))
            .unwrap_or(rows.len());
        let mut cells: Vec<String> = Vec::new();
        for c in tags(row, "c") {
            let column = c.attribute("r").map_or(cells.len(), column_of);
            if column >= MAX_COLUMNS {
                continue;
            }
            let v = tags(c, "v").next().map(text_of).unwrap_or_default();
            let value = match c.attribute("t") {
                Some("s") => v
                    .parse::<usize>()
                    .ok()
                    .and_then(|i| shared.get(i).cloned())
                    .unwrap_or_default(),
                Some("inlineStr") => tags(c, "t").map(text_of).collect(),
                Some("b") => if v == "1" { "TRUE" } else { "FALSE" }.into(),
                None | Some("n") => excel_number(&v),
                _ => v,
            };
            cells.resize(cells.len().max(column + 1), String::new());
            cells[column] = value;
        }
        total += cells.len();
        if total > MAX_CELLS {
            return Err("the sheet has too many cells".into());
        }
        if at < MAX_ROWS {
            rows.resize(rows.len().max(at + 1), Vec::new());
            rows[at] = cells;
        }
    }
    Ok(Workbook { sheets, index, rows })
}

pub fn csv_row(cells: &[String]) -> String {
    let cell = |v: &String| {
        if v.contains(['"', ',', '\n', '\r']) {
            format!("\"{}\"", v.replace('"', "\"\""))
        } else {
            v.clone()
        }
    };
    cells.iter().map(cell).collect::<Vec<_>>().join(",")
}

fn is(node: Node, name: &str) -> bool {
    node.tag_name().name() == name
}

/// A paragraph's text in order: runs, tabs and line breaks.
fn paragraph_text(node: Node) -> String {
    let mut out = String::new();
    for child in node.children().filter(Node::is_element) {
        match child.tag_name().name() {
            "t" => out += &text_of(child),
            "tab" => out.push('\t'),
            "br" | "cr" => out.push('\n'),
            _ => out += &paragraph_text(child),
        }
    }
    out
}

fn paragraph(p: Node) -> String {
    let text = paragraph_text(p);
    let text = text.trim();
    if text.is_empty() {
        return String::new();
    }
    let word = |name: &str, n: Node| {
        n.attributes()
            .find(|a| a.name() == name)
            .map(|a| a.value().to_owned())
    };
    let style = tags(p, "pStyle")
        .next()
        .and_then(|s| word("val", s))
        .unwrap_or_default();
    if let Some(level) = re!(r"(?i)^(?:Heading|Tieude|Title)([0-9])?$").captures(&style) {
        let level = level
            .get(1)
            .and_then(|l| l.as_str().parse().ok())
            .unwrap_or(1)
            .min(6);
        return format!("{} {text}", "#".repeat(level));
    }
    if tags(p, "numPr").next().is_some() {
        format!("- {text}")
    } else {
        text.to_owned()
    }
}

/// A cell on one line, its paragraphs kept apart: "100" and "200" must not read as 100200.
fn cell(tc: Node) -> String {
    let clean = |p: Node| {
        let text = paragraph_text(p).replace('|', "\\|");
        let text = re!(r"\s*\n\s*").replace_all(&text, "<br>");
        text.split_whitespace().collect::<Vec<_>>().join(" ")
    };
    tags(tc, "p")
        .map(clean)
        .filter(|t| !t.is_empty())
        .collect::<Vec<_>>()
        .join("<br>")
}

fn table(tbl: Node) -> String {
    let rows: Vec<Vec<String>> = tags(tbl, "tr")
        .map(|tr| tags(tr, "tc").map(cell).collect())
        .collect();
    let width = rows.iter().map(Vec::len).max().unwrap_or(0);
    let line = |row: &Vec<String>| {
        let cells: Vec<&str> = (0..width)
            .map(|i| row.get(i).map_or("", String::as_str))
            .collect();
        format!("| {} |", cells.join(" | "))
    };
    let mut lines: Vec<String> = rows.iter().map(line).collect();
    if !lines.is_empty() {
        lines.insert(1, format!("|{}", " --- |".repeat(width)));
    }
    lines.join("\n")
}

/// Each table is read with all rows below it, so tables inside tables multiply. Nobody nests them this deep.
const MAX_TABLES: usize = 50;

fn is_nested_too_deep(root: Node) -> bool {
    let mut left = vec![(root, 0)];
    while let Some((node, tables)) = left.pop() {
        let tables = tables + usize::from(is(node, "tbl"));
        if tables > MAX_TABLES {
            return true;
        }
        left.extend(node.children().filter(Node::is_element).map(|c| (c, tables)));
    }
    false
}

/// The document body as markdown: headings, list items, paragraphs, tables.
pub fn read_docx(bytes: &[u8]) -> Result<String, String> {
    let text = Package::open(bytes)?.part("word/document.xml")?;
    let text = text.ok_or("no word/document.xml: not a Word .docx file")?;
    let doc = parse("document.xml", &text)?;
    if is_nested_too_deep(doc.root()) {
        return Err(format!("it has more than {MAX_TABLES} tables inside each other"));
    }
    let mut blocks = Vec::new();
    // Content controls (templates, a table of contents) hold paragraphs and tables too.
    fn walk(node: Node, blocks: &mut Vec<String>) {
        for child in node.children().filter(Node::is_element) {
            if is(child, "p") {
                blocks.push(paragraph(child));
            } else if is(child, "tbl") {
                blocks.push(table(child));
            } else if is(child, "sdt") || is(child, "sdtContent") {
                walk(child, blocks);
            }
        }
    }
    if let Some(body) = tags(doc.root(), "body").next() {
        walk(body, &mut blocks);
    }
    blocks.retain(|b| !b.is_empty());
    Ok(blocks.join("\n\n"))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
pub mod tests {
    use super::*;
    use ot_golden::check_plain;
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    pub fn package(parts: &[(&str, &str)]) -> Vec<u8> {
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, text) in parts {
            zip.start_file(*name, SimpleFileOptions::default()).unwrap();
            zip.write_all(text.as_bytes()).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    #[test]
    fn as_before() {
        check_plain("core/fs/office", "excelNumber", |a| {
            excel_number(a[0].as_str().unwrap()).into()
        });
        check_plain("core/fs/office", "toCsvRow", |a| {
            csv_row(&serde_json::from_value::<Vec<String>>(a[0].clone()).unwrap()).into()
        });
    }

    #[test]
    fn a_workbook_whatever_its_prefixes() {
        let main = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
        let bytes = package(&[
            (
                "xl/workbook.xml",
                &format!(
                    "<x:workbook xmlns:x=\"{main}\" xmlns:q=\"{REL}\"><x:sheets><x:sheet name=\"Giá\" q:id=\"r1\"/><x:sheet name=\"2\" q:id=\"r2\"/></x:sheets></x:workbook>"
                ),
            ),
            (
                "xl/_rels/workbook.xml.rels",
                "<Relationships xmlns=\"p\"><Relationship Id=\"r1\" Target=\"/xl/worksheets/a.xml\"/><Relationship Id=\"r2\" Target=\"worksheets/b.xml\"/></Relationships>",
            ),
            (
                "xl/sharedStrings.xml",
                "<sst><si><r><t>Doanh </t></r><r><t>thu</t></r></si></sst>",
            ),
            (
                "xl/worksheets/a.xml",
                "<worksheet><sheetData><row r=\"1\"><c r=\"A1\" t=\"s\"><v>0</v></c><c r=\"C1\"><v>0.30000000000000004</v></c></row><row r=\"3\"><c r=\"B3\" t=\"b\"><v>1</v></c><c t=\"inlineStr\"><is><t>x</t></is></c></row></sheetData></worksheet>",
            ),
            (
                "xl/worksheets/b.xml",
                "<worksheet><row><c><v>7</v></c></row></worksheet>",
            ),
        ]);
        let book = read_xlsx(&bytes, None).unwrap();
        assert_eq!(book.sheets, [("Giá".to_owned(), 2), ("2".to_owned(), 1)]);
        assert_eq!(
            book.rows,
            [vec!["Doanh thu", "", "0.3"], vec![], vec!["", "TRUE", "x"]]
        );
        // By name before by number.
        assert_eq!(read_xlsx(&bytes, Some("2")).unwrap().rows, [["7"]]);
        assert_eq!(read_xlsx(&bytes, Some("1")).unwrap().index, 0);
        assert!(
            read_xlsx(&bytes, Some("9"))
                .err()
                .unwrap()
                .contains("Sheets: 1. Giá · 2. 2")
        );
        assert!(read_xlsx(b"khong phai zip", None).is_err());
    }

    #[test]
    fn a_document_as_markdown() {
        let p = |style: &str, text: &str| {
            format!("<w:p><w:pPr>{style}</w:pPr><w:r><w:t>{text}</w:t></w:r></w:p>")
        };
        let cell = |text: &str| {
            format!(
                "<w:tc>{}</w:tc>",
                text.split('/').map(|t| p("", t)).collect::<String>()
            )
        };
        let body = [
            p("<w:pStyle w:val=\"Heading2\"/>", "Kết quả"),
            p("<w:numPr/>", "ý một"),
            format!(
                "<w:sdt><w:sdtContent>{}</w:sdtContent></w:sdt>",
                p("", "trong khung")
            ),
            format!(
                "<w:tbl><w:tr>{}{}</w:tr><w:tr>{}</w:tr></w:tbl>",
                cell("A"),
                cell("B|C"),
                cell("100/200")
            ),
        ];
        let xml = format!(
            "<w:document xmlns:w=\"u\"><w:body>{}</w:body></w:document>",
            body.concat()
        );
        let text = read_docx(&package(&[("word/document.xml", &xml)])).unwrap();
        assert_eq!(
            text,
            "## Kết quả\n\n- ý một\n\ntrong khung\n\n| A | B\\|C |\n| --- | --- |\n| 100<br>200 |  |"
        );
    }
}

//! Markup a model writes into its answer that is not for the user:
//! - the harness's own tags, which the model copies (`<nhac_nho>`);
//! - a tool call written as text (`<tool_call>…`, `<function=…>`, DeepSeek's `<｜DSML｜ invoke name="…">`),
//!   never run;
//! - its own working notes (`<thought>`).
//!
//! Removing it is deterministic, so the user, `ot -p`, evals and the history never see it. Code is left
//! alone: inside ``` fences or `inline code` a tag is something being shown. So is a tag named in the middle
//! of a sentence that never closes. One scanner does both the streamed answer and the stored text, so the
//! screen and the history always agree.

use indexmap::IndexSet;
use ot_base::{js, re};

/// Tags the harness sends the model (reminders, notices, prompt sections).
const HARNESS_TAGS: [&str; 17] = [
    "nhac_nho",
    "thong_bao_subagent",
    "thong_bao_desk",
    "ket_qua",
    "subagent_meta",
    "tom_tat_hoi_thoai",
    "viec_can_lam_luu",
    "memory_lien_quan",
    "tep_dinh_kem",
    "quyen_tep",
    "tool_hoan",
    "ultradesk",
    "bat_bien",
    "thu_tu_uu_tien",
    "vi_du",
    "subagent",
    "bang_chung",
];

/// Tool-call wrappers other harnesses and model families use (Hermes, Qwen, Claude XML, GLM).
const CALL_TAGS: [&str; 13] = [
    "tool_call",
    "tool_calls",
    "tool_use",
    "tool_code",
    "function_call",
    "function_calls",
    "function",
    "parameter",
    "invoke",
    "param_key",
    "param_value",
    "arg_key",
    "arg_value",
];

/// Working notes, never an answer.
const NOTE_TAGS: [&str; 8] = [
    "thought",
    "thinking",
    "think",
    "analysis",
    "reasoning",
    "scratchpad",
    "phan_tich_tool",
    "chi_dan_agent",
];

/// DeepSeek's own tool-call syntax, leaked as text when its template is not parsed upstream. Whatever the
/// name after the prefix, the tag is a call, reported under this one name.
const DSML_TAG: &str = "dsml";
const DSML_PREFIXES: [&str; 2] = ["｜DSML｜", "|DSML|"];

/// The memory card is an answer part: its own filter takes it out, never this one.
const CARD_TAG: &str = "the_goi_y";

/// An unclosed block opened mid-sentence goes back to being text past this many characters.
const MAX_INLINE_BLOCK: usize = 4000;
/// Longest opening tag read.
const MAX_TOKEN: usize = 200;

fn is_known(name: &str) -> bool {
    HARNESS_TAGS.contains(&name) || CALL_TAGS.contains(&name) || NOTE_TAGS.contains(&name) || name == DSML_TAG
}

/// Whether a removed tag was a tool call written as text.
pub fn is_call_tag(name: &str) -> bool {
    !HARNESS_TAGS.contains(&name) && !NOTE_TAGS.contains(&name)
}

struct Tag {
    name: String,
    /// Length of the whole `<name …>` token.
    len: usize,
    closing: bool,
    /// A DSML tag's block ends with `</｜DSML｜ name>`, this name.
    dsml: Option<String>,
}

enum Read {
    Tag(Tag),
    /// The text ends inside what may be a tag.
    More,
    None,
}

/// The tag at the start of `text`.
fn read_tag(text: &str) -> Read {
    let fits = js::len(text) <= MAX_TOKEN;
    let more = if fits { Read::More } else { Read::None };
    let closing = text[1..].starts_with('/');
    let mut at = if closing { 2 } else { 1 };
    let dsml = re!(r"^[｜|]DSML[｜|][ \t]*").find(&text[at..]);
    if let Some(prefix) = dsml {
        at += prefix.end();
    } else if text.len() > at && DSML_PREFIXES.iter().any(|p| p.starts_with(&text[at..])) {
        // "<｜DS" at the end of what has arrived: wait.
        return more;
    }
    let rest = &text[at..];
    let Some(name) = re!("^[a-z][a-z0-9_]*").find(rest) else {
        let partial = rest
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
        return if partial { more } else { Read::None };
    };
    let name = name.as_str();
    at += name.len();
    let rest = &text[at..];
    if rest.is_empty() {
        return more;
    }
    // `<function=name>`, `<parameter name="x">`, `<invoke name="x">`.
    let Some(attrs) = re!(r"^(?:[\s=][^<>\n]*)?(>|$)").captures(js::head(rest, MAX_TOKEN)) else {
        return Read::None;
    };
    if attrs[1].is_empty() {
        return more;
    }
    let len = at + attrs[0].len();
    Read::Tag(if dsml.is_some() {
        Tag {
            name: DSML_TAG.into(),
            len,
            closing,
            dsml: Some(name.into()),
        }
    } else {
        Tag {
            name: name.into(),
            len,
            closing,
            dsml: None,
        }
    })
}

struct Block {
    name: String,
    token: String,
    /// It opened its line.
    own_line: bool,
    dsml: Option<String>,
}

impl Block {
    /// Where the block closes in `text`: start and length of the closing tag.
    fn close(&self, text: &str) -> Option<(usize, usize)> {
        let Some(name) = &self.dsml else {
            let close = format!("</{}>", self.name);
            return text.find(&close).map(|at| (at, close.len()));
        };
        re!(r"</[｜|]DSML[｜|][ \t]*([a-z0-9_]+)>")
            .captures_iter(text)
            .find(|m| m[1] == **name)
            .and_then(|m| m.get(0))
            .map(|m| (m.start(), m.len()))
    }
}

/// One per streamed step (or per stored text).
pub struct MarkupFilter {
    buf: String,
    /// Tag names removed so far.
    pub tags: IndexSet<String>,
    line_start: bool,
    fence: bool,
    inline: bool,
    block: Option<Block>,
}

impl Default for MarkupFilter {
    fn default() -> Self {
        Self {
            buf: String::new(),
            tags: IndexSet::new(),
            line_start: true,
            fence: false,
            inline: false,
            block: None,
        }
    }
}

impl MarkupFilter {
    /// Text of the next chunk that can be shown now.
    pub fn push(&mut self, chunk: &str) -> String {
        self.buf.push_str(chunk);
        self.run(false)
    }

    /// The rest, at the end of the step.
    pub fn end(&mut self) -> String {
        let out = self.run(true);
        (self.line_start, self.fence, self.inline) = (true, false, false);
        out
    }

    fn emit(&mut self, len: usize, out: &mut String) {
        let text: String = self.buf.drain(..len).collect();
        for c in text.chars() {
            if c == '\n' {
                self.line_start = true;
                self.inline = false;
            } else if !c.is_whitespace() && c != '\u{feff}' {
                self.line_start = false;
            }
        }
        out.push_str(&text);
    }

    fn emit_all(&mut self, out: &mut String) {
        self.emit(self.buf.len(), out);
    }

    fn run(&mut self, last: bool) -> String {
        let mut out = String::new();
        while self.step(last, &mut out) {}
        out
    }

    /// Handles what `buf` starts with; false when nothing more can be decided now.
    fn step(&mut self, last: bool, out: &mut String) -> bool {
        if self.block.is_some() {
            return self.in_block(last, out);
        }
        if self.buf.is_empty() {
            return false;
        }
        if self.line_start {
            // Fences open and close at the start of a line.
            let after = self.buf.trim_start_matches([' ', '\t']);
            if !last && after.len() < 3 && "```".starts_with(after) {
                return false;
            }
            if after.starts_with("```") || after.starts_with("~~~") {
                let Some(end) = self
                    .buf
                    .find('\n')
                    .map(|n| n + 1)
                    .or(last.then_some(self.buf.len()))
                else {
                    return false;
                };
                self.fence = !self.fence;
                self.emit(end, out);
                return true;
            }
        }
        if self.fence {
            if let Some(end) = self.buf.find('\n') {
                self.emit(end + 1, out);
                return true;
            }
            // Hold a line that may still close the fence; anything else goes.
            if last || !self.line_start || !self.buf.trim_matches([' ', '\t']).is_empty() {
                self.emit_all(out);
            }
            return false;
        }
        // Plain text up to the next tag, backtick or line break.
        match self.buf.find(['<', '`', '\n']) {
            None => {
                self.emit_all(out);
                return false;
            }
            Some(0) => {}
            Some(next) => {
                self.emit(next, out);
                return true;
            }
        }
        if self.buf.starts_with('\n') {
            self.emit(1, out);
            return true;
        }
        if self.buf.starts_with('`') {
            // A run of backticks opens or closes inline code (a fence at line start is handled above).
            let run = self.buf.len() - self.buf.trim_start_matches('`').len();
            if !last && run == self.buf.len() && self.line_start {
                return false;
            }
            self.inline = !self.inline;
            self.emit(run, out);
            return true;
        }
        self.at_tag(last, out)
    }

    fn at_tag(&mut self, last: bool, out: &mut String) -> bool {
        if self.inline {
            self.emit(1, out);
            return true;
        }
        let tag = match read_tag(&self.buf) {
            Read::Tag(tag) => tag,
            Read::More if !last => return false,
            Read::More => {
                self.emit_all(out);
                return false;
            }
            Read::None => {
                self.emit(1, out);
                return true;
            }
        };
        if tag.closing {
            // A stray closing tag of a call or note: what is left of a fake call ("</parameter>").
            if !is_known(&tag.name) {
                self.emit(tag.len, out);
                return true;
            }
            if self.line_start && tag.len == self.buf.len() && !last {
                return false;
            }
            self.tags.insert(tag.name);
            self.drop_through(tag.len, self.line_start);
            return true;
        }
        if tag.name == CARD_TAG {
            self.emit(tag.len, out);
            return true;
        }
        if !is_known(&tag.name) {
            // An unknown tag is a tool call written as text only when JSON follows it.
            let tool_like = re!("^[a-z][a-z0-9]*(?:__?[a-z0-9]+)+$").is_match(&tag.name);
            let body = self.buf[tag.len..].trim_start();
            if !tool_like || (body.is_empty() && last) || (!body.is_empty() && !body.starts_with(['{', '[']))
            {
                self.emit(tag.len, out);
                return true;
            }
            if body.is_empty() {
                return false;
            }
        }
        let token = self.buf[..tag.len].to_owned();
        self.block = Some(Block {
            name: tag.name,
            token,
            own_line: self.line_start,
            dsml: tag.dsml,
        });
        true
    }

    /// Removes `len` bytes, and with `own_line` the line break after them.
    fn drop_through(&mut self, len: usize, own_line: bool) {
        let end = if own_line && self.buf[len..].starts_with('\n') {
            len + 1
        } else {
            len
        };
        self.buf.drain(..end);
    }

    fn in_block(&mut self, last: bool, out: &mut String) -> bool {
        let Some(block) = self.block.take() else {
            return true;
        };
        if let Some((at, len)) = block.close(&self.buf) {
            // A block on its own line takes its line break with it: wait to see whether one follows.
            if block.own_line && at + len == self.buf.len() && !last {
                self.block = Some(block);
                return false;
            }
            self.tags.insert(block.name);
            self.drop_through(at + len, block.own_line);
            return true;
        }
        if !block.own_line && block.dsml.is_none() && (last || js::len(&self.buf) > MAX_INLINE_BLOCK) {
            // Never closed, opened mid-sentence: it was text after all. (No prose names a DSML tag.)
            self.emit(block.token.len(), out);
            return true;
        }
        if last {
            // Opened its own line and never closed: the rest of the step is that block.
            self.tags.insert(block.name);
            self.buf.clear();
        } else {
            self.block = Some(block);
        }
        false
    }
}

/// The text without markup, and the tags taken out.
pub fn strip_markup(text: &str) -> (String, Vec<String>) {
    if text.contains('<') {
        let mut filter = MarkupFilter::default();
        let out = filter.push(text) + &filter.end();
        if !filter.tags.is_empty() {
            let out = re!(r"\n{3,}").replace_all(&out, "\n\n").trim().to_owned();
            return (out, filter.tags.into_iter().collect());
        }
    }
    (text.to_owned(), Vec::new())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use ot_golden::{calls, check_plain};
    use serde_json::json;

    #[test]
    fn as_before() {
        check_plain("core/loop/markup", "isCallTag", |a| {
            is_call_tag(a[0].as_str().unwrap()).into()
        });
        check_plain("core/loop/markup", "stripMarkup", |a| {
            let (text, tags) = strip_markup(a[0].as_str().unwrap());
            json!({ "text": text, "tags": tags })
        });
    }

    #[test]
    fn streamed_in_any_pieces_it_reads_the_same() {
        for case in calls("core/loop/markup", "stripMarkup") {
            let text = case.args[0].as_str().unwrap();
            let mut whole = MarkupFilter::default();
            let want = whole.push(text) + &whole.end();
            let chars: Vec<String> = text.chars().map(String::from).collect();
            for size in [1, 2, 7] {
                let mut filter = MarkupFilter::default();
                let mut got: String = chars.chunks(size).map(|c| filter.push(&c.concat())).collect();
                got += &filter.end();
                assert_eq!(
                    (got, &filter.tags),
                    (want.clone(), &whole.tags),
                    "pieces of {size}: {text}"
                );
            }
        }
    }
}

//! A shell command that only does arithmetic, by an exact grammar (not a character filter): such a command runs
//! without a prompt in every permission mode, headless and in evals, so the model computes figures with the
//! shell instead of in its head.
//!
//! Two forms, each tied to the shell that will run it. Both are a list of statements (`;` or a line break
//! between them) over numbers, variables assigned earlier in the same command, brackets and a short list of
//! math functions:
//! - PowerShell: `$x = expr` and bare expressions (each prints its value), functions only as
//!   `[math]::Name(…)`. A comma outside a call builds an array (`1,2*3` prints 1 2 1 2 1 2) and `1..3` is a
//!   range, so neither is in the grammar. A bare expression may start with a label: `"g = $g"`,
//!   `"g = " + ($g*100) + " %"`, `"g={0:N2}" -f $g`.
//! - POSIX shells: `awk 'BEGIN{ x = expr; printf "%.4f\n", x }'`, with `print` and `printf`. A bare `1/2` would
//!   run a file under bash, `(…)` a subshell.
//!
//! python -c and node -e are left out: `^` is XOR there and Python integers have no bound.
//!
//! What keeps it arithmetic:
//! - No loop and no function definition, so a command ends; no pipe, redirect or file.
//! - awk: the only strings are a printf format and a label in `print`; `<` and `>` compare only inside brackets
//!   (`print a > b` would write a file named by b); a name followed by `(` must be a listed function; awk's own
//!   names (`getline`, `system`, `ENVIRON`…) are not variables.
//! - PowerShell: a variable is `$name` and nothing more (no member, index, scope or call), and never one of
//!   PowerShell's own. A string is only a label, only first in a bare expression, of a short list of
//!   characters: no backtick, no `${` or `$env:`, none of the Unicode quotes PowerShell also ends a string at.
//!   A label is an operand of `+` and `-f` alone, never of `*` (`"a" * 1e9` repeats it), and never a value.
//! - A variable is read only after this command assigned it: a mistyped name would otherwise compute silently
//!   with 0 (awk) or $null (PowerShell).

use super::run::{Shell, ShellKind};
use ot_base::{js, look, re};
use std::collections::HashSet;

/// awk's keywords, builtin functions and variables: never a variable of an arithmetic command.
const AWK_RESERVED: &str = "BEGIN END BEGINFILE ENDFILE function func if else while for do break continue next nextfile exit return delete in getline print printf system close fflush length substr index split sub gsub gensub match sprintf tolower toupper rand srand strftime systime mktime and or xor compl lshift rshift sin cos atan2 ENVIRON ARGV ARGC ARGIND FS OFS RS ORS NR NF FNR FILENAME SUBSEP RSTART RLENGTH RT CONVFMT OFMT PROCINFO IGNORECASE FIELDWIDTHS FPAT BINMODE ERRNO LINT TEXTDOMAIN SYMTAB FUNCTAB sqrt log exp int";

/// PowerShell's automatic and preference variables: reading one leaks state, writing one changes the session.
const POWERSHELL_RESERVED: &str = "_ args input this true false null host home pwd pid pshome psversiontable psculture psuiculture executioncontext error matches lastexitcode myinvocation psscriptroot pscommandpath psitem psboundparameters pscmdlet foreach switch sender event eventargs eventsubscriber profile shellid stacktrace nestedpromptlevel ofs env iswindows islinux ismacos iscoreclr psedition enabledexperimentalfeatures erroractionpreference progresspreference verbosepreference debugpreference warningpreference informationpreference confirmpreference whatifpreference errorview outputencoding formatenumerationlimit maximumhistorycount psdefaultparametervalues psmoduleautoloadingpreference psnativecommandargumentpassing psnativecommanduseerroractionpreference maximumaliascount maximumdrivecount maximumerrorcount maximumfunctioncount maximumvariablecount psemailserver pssessionoption pssessionapplicationname pssessionconfigurationname psstyle logcommandhealthevent logcommandlifecycleevent logengineevent logenginehealthevent logproviderhealthevent logproviderlifecycleevent transcript";

const MAX_CHARS: usize = 8000;
/// Statements in a command, and values in one print.
const MAX_STATEMENTS: usize = 60;
const MAX_DEPTH: usize = 32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Form {
    PowerShell,
    Awk,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Token {
    Number,
    Op(char),
    Compare,
    Question,
    Colon,
    Assign {
        plain: bool,
    },
    Function,
    Name(String),
    Print,
    Printf,
    Text(String),
    /// PowerShell's `-f`.
    Format,
    Open,
    Close,
    Comma,
    End,
}

/// Why a command that computes numbers is not in the grammar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Miss {
    /// It walks a list of numbers with an array or a loop.
    Series,
    /// Python or node.
    Interpreter,
    /// Arithmetic the shell would run, written another way.
    Form,
    // PowerShell only, in the order they are looked for.
    Brackets,
    /// `^`, which PowerShell does not have.
    Power,
    /// Write-Output or Write-Host around the value.
    Write,
    /// `$(…)` in a string.
    Subexpression,
    /// Two numbers in a row after a label.
    Joined,
    /// A variable read before it has a value.
    Unassigned,
    /// A string the grammar does not take in another way.
    Label,
}

fn listed(list: &str, word: &str) -> bool {
    list.split(' ').any(|w| w == word)
}

/// A name at the start of `text`.
fn name_at(text: &str) -> Option<&str> {
    let len = text
        .bytes()
        .take_while(|b| b.is_ascii_alphanumeric() || *b == b'_')
        .count();
    Some(&text[..len]).filter(|name| name.starts_with(|c: char| !c.is_ascii_digit()))
}

fn tokenize(text: &str, form: Form) -> Option<Vec<Token>> {
    let mut out = Vec::new();
    let mut at = 0;
    let ps = form == Form::PowerShell;
    let operators = if ps { "+-*/%" } else { "+-*/%^" };
    let before = |at: usize| text[..at].chars().next_back();
    while let Some(c) = text[at..].chars().next() {
        let rest = &text[at..];
        let next = rest[c.len_utf8()..].chars().next();
        match c {
            ' ' | '\t' | '\r' => {
                at += 1;
                continue;
            }
            '\n' | ';' => {
                out.push(Token::End);
                at += 1;
                continue;
            }
            // A comment runs to the end of its line in both languages. Only where a token may start: glued to
            // one (`1#x`), PowerShell reads a single word, which it would run as a command.
            '#' => {
                if before(at).is_some_and(|b| !b.is_whitespace() && b != ';') {
                    return None;
                }
                at = rest.find('\n').map_or(text.len(), |end| at + end);
                continue;
            }
            _ => {}
        }
        // A decimal point and an exponent of at most 308; nothing else (no hex, no 1kb, no 1d).
        if let Some(m) = re!(r"^(?:[0-9]+(?:\.[0-9]+)?|\.[0-9]+)(?:[eE][+-]?([0-9]{1,3}))?").captures(rest) {
            if m.get(1)
                .is_some_and(|e| e.as_str().parse::<u32>().is_ok_and(|e| e > 308))
            {
                return None;
            }
            // Past a double, a literal is a parse error in PowerShell.
            if ps && !m[0].parse::<f64>().is_ok_and(f64::is_finite) {
                return None;
            }
            at += m[0].len();
            // `1.2.3`, `1..3`, `2e5x`: a number must end at an operator, a bracket, a comma or a space.
            if text[at..].starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_' || c == '.') {
                return None;
            }
            out.push(Token::Number);
            continue;
        }
        if c == '"' {
            let end = at + 1 + rest[1..].find('"')?;
            // To PowerShell a quote glued to a number or a word is one word, which it runs as a command; after
            // one, `.x`, `[0]` or another quote carries the string on.
            if ps && before(at).is_some_and(|b| !b.is_whitespace() && b != ';' && b != '+') {
                return None;
            }
            out.push(Token::Text(text[at + 1..end].to_owned()));
            at = end + 1;
            let after = text[at..].chars().next();
            if ps && after.is_some_and(|a| !a.is_whitespace() && !";+-".contains(a)) {
                return None;
            }
            continue;
        }
        if ps {
            if let Some(m) = re!(r"(?i)^\[math\]::([a-z0-9]+)").captures(rest) {
                let known = "round abs sqrt pow log log10 exp max min floor ceiling truncate";
                at += m[0].len();
                // `[math]::Round (1)` is a parse error.
                if !listed(known, &m[1].to_ascii_lowercase()) || !text[at..].starts_with('(') {
                    return None;
                }
                out.push(Token::Function);
                continue;
            }
            if c == '$' {
                // Names differ only by case in PowerShell.
                let name = name_at(&rest[1..])?;
                let lower = name.to_ascii_lowercase();
                at += 1 + name.len();
                // `$x.Member`, `$x[0]`, `$env:PATH`, `$f(…)`: a variable and nothing more.
                if listed(POWERSHELL_RESERVED, &lower) || text[at..].starts_with(['.', '[', ':', '(']) {
                    return None;
                }
                out.push(Token::Name(lower));
                continue;
            }
            if re!(r"(?i)^-f[ \t($]").is_match(rest) {
                out.push(Token::Format);
                at += 2;
                continue;
            }
        } else {
            if let Some(name) = name_at(rest) {
                at += name.len();
                let call = text[at..].trim_start_matches([' ', '\t']).starts_with('(');
                out.push(match name {
                    "print" => Token::Print,
                    "printf" => Token::Printf,
                    // A name before `(` is a call: only the listed functions.
                    _ if call => listed("sqrt log exp int", name).then_some(Token::Function)?,
                    _ if listed(AWK_RESERVED, name) => return None,
                    _ => Token::Name(name.to_owned()),
                });
                continue;
            }
            if let Some(m) = re!("^(?:[<>]=?|==|!=)").find(rest) {
                out.push(Token::Compare);
                at += m.len();
                continue;
            }
            if c == '?' || c == ':' {
                out.push(if c == '?' { Token::Question } else { Token::Colon });
                at += 1;
                continue;
            }
        }
        // `++` and `--` are increment and decrement in both shells: `1 - -2` is fine.
        if (c == '+' || c == '-') && next == Some(c) {
            return None;
        }
        let op = operators.contains(c);
        out.push(match c {
            '=' => Token::Assign { plain: true },
            _ if op && next == Some('=') => {
                at += 1;
                Token::Assign { plain: false }
            }
            _ if op => Token::Op(c),
            '(' => Token::Open,
            ')' => Token::Close,
            ',' => Token::Comma,
            _ => return None,
        });
        at += 1;
    }
    Some(out)
}

/// The characters a PowerShell label may hold as they are: part of ASCII, Latin letters with their marks, a
/// few signs. Not here: quotes of any kind (PowerShell ends a string at U+201C–U+201E too), `$`, a backtick, a
/// line end, control, invisible and direction-changing characters, and brackets and braces
/// (`"[math]::Round($x,3)"` and `"{0:N2}"` without -f would print themselves).
macro_rules! label_text {
    () => {
        r"[ %()*+,\-./0-9:;<=>?A-Z^_a-z\u{c0}-\u{24f}\u{300}-\u{36f}\u{1e00}-\u{1eff}\u{20ab}\u{b0}\u{b1}\u{d7}\u{f7}\u{2248}]"
    };
}
/// `$name` in a label, up to a character PowerShell ends a name at: `$x:` is a drive, `$x?` and `$ròng` are
/// other variables. `.` only at the end of a sentence (`$x.Length` meant a member).
macro_rules! label_variable {
    () => {
        r"\$([A-Za-z_][A-Za-z0-9_]*)(?=$|[ %),\-/;<=>*+^]|\.(?:$| ))"
    };
}

/// ```text
/// program := stmt ((; | newline)+ stmt)*
/// stmt    := name (= | += …) expr | print item (, item)* | printf format (, expr)*
///          | expr | label ((+ label) | (+ term))* | label -f primary (, primary)*        (PowerShell only)
///            (no two terms in a row: after a label `+ $a + $b` joins digits, it does not add)
/// expr    := sum [cmp sum] [? expr : expr]        (the two optional parts only inside brackets, awk only)
/// sum     := term ((+|-) term)*;  term := unary ((*|/|%) unary)*;  unary := (+|-) unary | power
/// power   := primary [^ unary]                    (awk only)
/// primary := number | name | ( expr ) | fn ( expr (, expr)* )
/// ```
struct Parser {
    form: Form,
    /// The command's, or for a moment those inside a label's `$(…)`.
    tokens: Vec<Token>,
    at: usize,
    depth: usize,
    assigned: HashSet<String>,
    /// The first reason found, for the advice.
    miss: Option<Miss>,
}

impl Parser {
    fn new(tokens: Vec<Token>, form: Form) -> Self {
        Self {
            form,
            tokens,
            at: 0,
            depth: 0,
            assigned: HashSet::new(),
            miss: None,
        }
    }

    fn why(&mut self, miss: Miss) -> bool {
        self.miss.get_or_insert(miss);
        false
    }

    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.at)
    }

    fn take(&mut self) -> Option<Token> {
        let token = self.peek().cloned();
        self.at += 1;
        token
    }

    fn eat(&mut self, token: &Token) -> bool {
        self.take().as_ref() == Some(token)
    }

    fn is_op(&self, ops: &str) -> bool {
        matches!(self.peek(), Some(Token::Op(op)) if ops.contains(*op))
    }

    fn bracketed(&mut self, list: bool) -> bool {
        self.depth += 1;
        if self.depth > MAX_DEPTH || !self.expr() {
            return false;
        }
        while list && self.peek() == Some(&Token::Comma) {
            self.at += 1;
            if !self.expr() {
                return false;
            }
        }
        self.depth -= 1;
        self.eat(&Token::Close)
    }

    fn primary(&mut self) -> bool {
        match self.take() {
            Some(Token::Number) => true,
            Some(Token::Name(name)) => self.assigned.contains(&name) || self.why(Miss::Unassigned),
            Some(Token::Open) => self.bracketed(false),
            Some(Token::Function) => self.eat(&Token::Open) && self.bracketed(true),
            _ => false,
        }
    }

    fn unary(&mut self) -> bool {
        // A long run of signs would recurse as deep as it is long.
        while self.is_op("+-") {
            self.at += 1;
        }
        if !self.primary() {
            return false;
        }
        if self.form == Form::Awk && self.is_op("^") {
            self.at += 1;
            self.depth += 1;
            let ok = self.depth <= MAX_DEPTH && self.unary();
            self.depth -= 1;
            return ok;
        }
        true
    }

    fn chain(&mut self, ops: &str, part: fn(&mut Self) -> bool) -> bool {
        if !part(self) {
            return false;
        }
        while self.is_op(ops) {
            self.at += 1;
            if !part(self) {
                return false;
            }
        }
        true
    }

    fn term(&mut self) -> bool {
        self.chain("*/%", Self::unary)
    }

    fn sum(&mut self) -> bool {
        self.chain("+-", Self::term)
    }

    fn expr(&mut self) -> bool {
        if !self.sum() {
            return false;
        }
        // Outside brackets `>` after print is a redirect to a file: a comparison needs brackets.
        if self.depth == 0 {
            return true;
        }
        if self.peek() == Some(&Token::Compare) {
            self.at += 1;
            if !self.sum() {
                return false;
            }
        }
        if self.peek() == Some(&Token::Question) {
            self.at += 1;
            return self.expr() && self.eat(&Token::Colon) && self.expr();
        }
        true
    }

    fn ends(&self) -> bool {
        matches!(self.peek(), None | Some(Token::End))
    }

    fn closes(&self) -> bool {
        self.peek() == Some(&Token::Close)
    }

    /// `item (, item)*` up to `stop`: how many.
    fn items(&mut self, item: fn(&mut Self) -> bool, stop: fn(&Self) -> bool) -> Option<usize> {
        let mut n = 0;
        loop {
            n += 1;
            if !item(self) || n > MAX_STATEMENTS {
                return None;
            }
            if stop(self) {
                return Some(n);
            }
            if !self.eat(&Token::Comma) {
                return None;
            }
        }
    }

    fn print_item(&mut self) -> bool {
        if let Some(Token::Text(text)) = self.peek() {
            let plain = re!(r#"^(?:\\[nt]|[^\\"'\x00-\x1f\x7f])*$"#).is_match(text);
            self.at += 1;
            return plain;
        }
        self.expr()
    }

    /// `print a, b` or `print(a, b)`: the bracketed list is tried when the plain one does not parse.
    fn print(&mut self) -> bool {
        let start = self.at;
        if self.items(Self::print_item, Self::ends).is_some() {
            return true;
        }
        (self.at, self.depth) = (start, 0);
        if !self.eat(&Token::Open) || self.items(Self::print_item, Self::closes).is_none() {
            return false;
        }
        self.at += 1;
        self.ends()
    }

    /// `printf "fmt", a, b` or `printf("fmt", a, b)`: as many values as the format has conversions.
    fn printf(&mut self) -> bool {
        let bracket = self.peek() == Some(&Token::Open);
        if bracket {
            self.at += 1;
        }
        let Some(Token::Text(format)) = self.take() else {
            return false;
        };
        // Conversions with a width and a precision of at most two digits, no `*`, no `%s`; `%%`, `\n`, `\t`
        // and plain text (no control character: the output reaches a terminal).
        let fits =
            re!(r#"^(?:%[-+ 0]*[0-9]{0,2}(?:\.[0-9]{1,2})?[fgdeEG]|%%|\\[nt]|[^%\\"'\x00-\x1f\x7f])*$"#);
        if !fits.is_match(&format) {
            return false;
        }
        let wanted = format.replace("%%", "").matches('%').count();
        let done = if bracket { Self::closes } else { Self::ends };
        let mut values = 0;
        if !done(self) {
            if !self.eat(&Token::Comma) {
                return false;
            }
            let Some(n) = self.items(Self::expr, done) else {
                return false;
            };
            values = n;
        }
        if bracket {
            self.at += 1;
        }
        values == wanted && self.ends()
    }

    /// `$(…)` in a label is code PowerShell runs: only one arithmetic expression over numbers and variables
    /// already assigned, read by this same grammar. Each becomes a space for the text check. None when one
    /// holds anything else.
    fn without_subexpressions(&mut self, text: &str) -> Option<String> {
        let mut out = String::new();
        let mut rest = text;
        while let Some(start) = rest.find("$(") {
            let end = closing(&rest[start + 2..])? + start + 2;
            let inner = tokenize(&rest[start + 2..end], Form::PowerShell).filter(|inner| {
                let plain = |t: &Token| {
                    matches!(
                        t,
                        Token::Number
                            | Token::Op(_)
                            | Token::Name(_)
                            | Token::Function
                            | Token::Open
                            | Token::Close
                            | Token::Comma
                    )
                };
                !inner.is_empty() && inner.iter().all(plain)
            });
            let ok = inner.is_some_and(|inner| {
                let len = inner.len();
                let saved = (std::mem::replace(&mut self.tokens, inner), self.at, self.depth);
                self.at = 0;
                let ok = self.expr() && self.at == len;
                (self.tokens, self.at, self.depth) = saved;
                ok
            });
            if !ok {
                self.why(Miss::Subexpression);
                return None;
            }
            out += &rest[..start];
            out.push(' ');
            rest = &rest[end + 1..];
        }
        Some(out + rest)
    }

    /// A label's text, with the variables in it assigned.
    fn label(&mut self, raw: &str) -> bool {
        let Some(text) = self.without_subexpressions(raw) else {
            return false;
        };
        if !look!(concat!("^(?:", label_text!(), "|", label_variable!(), ")*$")).is_match(&text) {
            return false;
        }
        let mut names = look!(label_variable!()).captures_iter(&text);
        names.all(|m| {
            m.get(1)
                .is_some_and(|n| self.assigned.contains(&n.as_str().to_ascii_lowercase()))
        }) || self.why(Miss::Unassigned)
    }

    /// PowerShell `"text $x"`, `"text " + 1 + " text"`, `"{0:N2}" -f $x`: the statement's end included.
    fn labelled(&mut self) -> bool {
        let Some(Token::Text(first)) = self.take() else {
            return false;
        };
        if self.peek() == Some(&Token::Format) {
            self.at += 1;
            // No alignment: `{0,999999999}` pads that far.
            if !re!(concat!(
                "^(?:",
                label_text!(),
                r"|\{[0-9]{1,2}(?::[FNPEGfnpeg][0-9]{0,2})?\})*$"
            ))
            .is_match(&first)
            {
                return false;
            }
            let used: HashSet<usize> = re!(r"\{([0-9]{1,2})")
                .captures_iter(&first)
                .filter_map(|m| m[1].parse().ok())
                .collect();
            // -f binds tighter than every other operator here, so its values are primaries: `"{0}" -f 5 * 3`
            // repeats the text three times. Each value is printed, and no other is asked for.
            return self
                .items(Self::primary, Self::ends)
                .is_some_and(|n| used == (0..n).collect());
        }
        if !self.label(&first) {
            return false;
        }
        let mut number = false;
        while self.is_op("+") {
            self.at += 1;
            if let Some(Token::Text(text)) = self.peek().cloned() {
                self.at += 1;
                if !self.label(&text) {
                    return false;
                }
                number = false;
            } else if number {
                // `"Tong = " + $a + $b` prints the digits of both, one after the other.
                return self.why(Miss::Joined);
            } else if !self.term() {
                return false;
            } else {
                number = true;
            }
        }
        self.ends()
    }

    fn statement(&mut self) -> bool {
        match (self.peek().cloned(), self.tokens.get(self.at + 1)) {
            (Some(Token::Print), _) => {
                self.at += 1;
                self.print()
            }
            (Some(Token::Printf), _) => {
                self.at += 1;
                self.printf()
            }
            (Some(Token::Name(name)), Some(Token::Assign { plain })) => {
                // `x += 1` reads x first.
                if !plain && !self.assigned.contains(&name) {
                    return false;
                }
                self.at += 2;
                let ok = self.expr();
                if ok {
                    self.assigned.insert(name);
                }
                ok
            }
            // A bare expression prints its value in PowerShell; in awk it does nothing.
            _ if self.form == Form::Awk => false,
            (Some(Token::Text(_)), _) => self.labelled(),
            _ => self.expr(),
        }
    }

    fn program(&mut self) -> bool {
        // A text alone computes nothing, and would put any figure in the output unchecked.
        if self.form == Form::PowerShell && !self.tokens.contains(&Token::Number) {
            return false;
        }
        let mut statements = 0;
        loop {
            while self.peek() == Some(&Token::End) {
                self.at += 1;
            }
            if self.peek().is_none() {
                return statements > 0;
            }
            statements += 1;
            if statements > MAX_STATEMENTS || !self.statement() || !self.ends() {
                return false;
            }
        }
    }
}

/// Where the bracket closes that was open before `text`.
fn closing(text: &str) -> Option<usize> {
    let mut open = 1;
    text.char_indices().find_map(|(i, c)| {
        match c {
            '(' => open += 1,
            ')' => open -= 1,
            _ => {}
        }
        (open == 0).then_some(i)
    })
}

fn is_program(text: &str, form: Form) -> bool {
    tokenize(text, form).is_some_and(|tokens| Parser::new(tokens, form).program())
}

/// The command only computes numbers, in the form the shell that will run it understands.
pub fn is_math(command: &str, shell: ShellKind) -> bool {
    let text = command.trim();
    // A line may end in LF or CRLF only. PowerShell also ends a statement, and a comment, at a lone CR, where
    // this grammar would read on to the next LF: `1 # note<CR>Remove-Item x` would hide a command in what we
    // take for a comment. The same goes for any other character a shell might read as a line end.
    let odd = look!(r"\r(?!\n)|[\x00-\x08\x0b\x0c\x0e-\x1f\x7f\u{85}\u{2028}\u{2029}]");
    if text.is_empty() || js::len(text) > MAX_CHARS || odd.is_match(command) {
        return false;
    }
    // The command runs as it was written: PowerShell reads a Unicode space before `3/2` as part of the word.
    let around = command.len() - text.len();
    if command.trim_matches([' ', '\t', '\r', '\n']).len() + around != command.len() {
        return false;
    }
    if shell.is_powershell() {
        return is_program(text, Form::PowerShell);
    }
    // One program in single quotes and nothing else: no option, no input file, no second block.
    let awk = re!(r"^awk[ \t]+'BEGIN\s*\{([^'{}]*)\}'$").captures(text);
    awk.is_some_and(|m| is_program(&m[1], Form::Awk))
}

/// How awk prints a number that is not an integer under `print`: its default keeps six digits.
const AWK_NUMBER: &str = "%.15g";

/// The awk command as it is run, with a value's digits kept. Only for one [`is_math`] accepted.
pub fn awk_with_precision(command: &str) -> String {
    let command = spaced_operators(command.trim());
    let rest = command
        .strip_prefix("awk")
        .map_or(command.as_str(), |rest| rest.trim_start_matches([' ', '\t']));
    format!("awk -v OFMT={AWK_NUMBER} -v CONVFMT={AWK_NUMBER} {rest}")
}

/// A space around each binary + and - that follows a number or `)`. The awk of macOS reads a run like
/// `12000000+12000001+…` as one number token and dies past about 108 characters, while the same sum with
/// spaces runs. Strings are left as they are.
fn spaced_operators(command: &str) -> String {
    let Some((open, close)) = command
        .find('\'')
        .zip(command.rfind('\''))
        .filter(|(open, close)| close > open)
    else {
        return command.to_owned();
    };
    let parts = command[open + 1..close].split('"').enumerate().map(|(i, part)| {
        if i % 2 == 1 {
            part.into()
        } else {
            re!(r"([0-9.)])\s*([+-])\s*").replace_all(part, "$1 $2 ")
        }
    });
    let program = parts.collect::<Vec<_>>().join("\"");
    format!("{}{program}{}", &command[..=open], &command[close..])
}

/// Only numbers, operators, brackets, commas and a few function names.
fn is_numeric(text: &str) -> bool {
    let functions = re!(
        r"(?i)\[math\]::[a-z0-9]+|(?-u:\b)math\.[a-z0-9]+|(?-u:\b)(?:round|abs|min|max|pow|sqrt|log|exp|int)(?-u:\b)"
    );
    let bare = functions.replace_all(text, "");
    let bare = re!(r"(?i)([0-9])e([+-]?[0-9])").replace_all(&bare, "$1$2");
    re!(r"^[0-9\s.,+\-*/%^()]+$").is_match(&bare) && bare.contains(|c: char| c.is_ascii_digit())
}

/// `>` outside brackets on a print line is a redirect to a file, not a comparison.
fn awk_redirects(body: &str) -> bool {
    body.split([';', '\n', '{', '}'])
        .filter(|s| re!(r"^\s*printf?(?-u:\b)").is_match(s))
        .any(|statement| {
            let mut flat = re!(r#""[^"]*""#).replace_all(statement, "\"\"").into_owned();
            loop {
                let next = re!(r"\([^()]*\)").replace_all(&flat, "").into_owned();
                if next == flat {
                    return flat.contains('>');
                }
                flat = next;
            }
        })
}

/// A PowerShell script with its comments and strings taken out: `""` is left of a string, or the code of its
/// `$(…)`. None when a string holds anything but a label, a format or such code.
struct Script {
    code: String,
    strings: bool,
    subexpressions: bool,
}

fn powershell_code(text: &str) -> Option<Script> {
    let mut script = Script {
        code: String::new(),
        strings: false,
        subexpressions: false,
    };
    let mut from = 0;
    for part in re!(r#""[^"\r\n]*"|'[^'\r\n]*'|#[^\n]*"#).find_iter(text) {
        script.code += &text[from..part.start()];
        from = part.end();
        let part = part.as_str();
        if part.starts_with('#') {
            script.code.push(' ');
            continue;
        }
        script.strings = true;
        let mut rest = part[1..part.len() - 1].to_owned();
        let mut inner = String::new();
        while let Some(start) = rest.find("$(").filter(|_| part.starts_with('"')) {
            let end = closing(&rest[start + 2..])? + start + 2;
            script.subexpressions = true;
            inner += &format!("({})", &rest[start + 2..end]);
            rest = format!("{} {}", &rest[..start], &rest[end + 1..]);
        }
        // Only text and `$name`: no drive (`$env:X`), no `${…}`, no backtick.
        let plain = look!(
            r"^(?:[\p{L}\p{M}\p{N}\s{}\[\]:.,;%#=()\-+/*^?!|<>_~×÷±≈₫°]|\$[A-Za-z_][0-9A-Za-z_]*(?![0-9A-Za-z_]|:[0-9A-Za-z_\\]))*$"
        );
        if !plain.is_match(&rest) {
            return None;
        }
        script.code += &format!(" \"\"{inner} ");
    }
    script.code += &text[from..];
    Some(script)
}

fn brackets_match(code: &str) -> bool {
    let mut open = Vec::new();
    for c in code.chars() {
        match c {
            '(' => open.push(')'),
            '[' => open.push(']'),
            '{' => open.push('}'),
            ')' | ']' | '}' if open.pop() != Some(c) => return false,
            _ => {}
        }
    }
    open.is_empty()
}

/// Why a PowerShell command that computes numbers misses the grammar; none when it may do anything else.
fn powershell_miss(text: &str) -> Option<Miss> {
    let Script {
        code,
        strings,
        subexpressions,
    } = powershell_code(text)?;
    // What a script may hold and still be nothing but arithmetic on numbers: with every piece taken out,
    // nothing is left. Only ever used to answer with the accepted form.
    let mut left = code.replace("\"\"", " ");
    for piece in [
        // A list of numbers built with .NET. Only these two types: New-Object of anything else may do anything.
        look!(
            r"(?i)\bNew-Object\s+(?:System\.Collections\.Generic\.List(?=\[)|System\.Collections\.ArrayList\b)"
        ),
        look!(r"(?i)\[math\]::[a-z0-9]+"),
        look!(r"(?i)\[array\]::IndexOf\b"),
        look!(r"(?i)\[(?:double|single|float|decimal|int|int32|int64|long)(?:\[\])?\]"),
        look!(r"(?i)\$(?:_|[a-z_][0-9a-z_]*)(?![0-9a-z_:])"),
        look!(r"(?i)\.(?:Count|Length|Sum|Average|Maximum|Minimum|ToString|Add)\b"),
        look!(r"(?i)\b(?:Measure-Object|ForEach-Object|Write-Output|Write-Host)\b"),
        look!(r"(?i)-(?:Sum|Average|Maximum|Minimum|lt|le|gt|ge|eq|ne|and|or|not|f)(?![a-z_])"),
        look!(r"(?i)\b(?:foreach|for|in|if|else|elseif|while)\b"),
        look!(r"(?i)[0-9]+(?:\.[0-9]+)?(?:e[+-]?[0-9]+)?"),
        look!(r"[\s+\-*/%^=<>!()\[\]{}@,;|.]"),
    ] {
        left = piece.replace_all(&left, " ").into_owned();
    }
    let computes =
        re!(r"(?i)[+\-*/%^]|\[math\]").is_match(&code) && code.contains(|c: char| c.is_ascii_digit());
    if !left.trim().is_empty() || !computes {
        return None;
    }
    if !brackets_match(&code) {
        return Some(Miss::Brackets);
    }
    if code.contains('^') {
        return Some(Miss::Power);
    }
    // A `[` starts an index only after a variable or a bracket: `[math]` is no array.
    let series = re!(
        r"(?i)(?-u:\b)for(?:each)?\s*\(|(?-u:\b)while\s*\(|@\(|(?:\$[0-9a-z_]+|[)\]])\[|\[[0-9a-z_]+\[\]\]|=\s*-?[0-9.]+\s*,|Measure-Object|ForEach-Object|New-Object"
    );
    if series.is_match(&code) {
        return Some(Miss::Series);
    }
    if re!(r"(?i)(?-u:\b)Write-(?:Output|Host)(?-u:\b)").is_match(&code) {
        return Some(Miss::Write);
    }
    if subexpressions {
        return Some(Miss::Subexpression);
    }
    let parsed = tokenize(text, Form::PowerShell).and_then(|tokens| {
        let mut parser = Parser::new(tokens, Form::PowerShell);
        parser.program();
        parser.miss
    });
    Some(parsed.unwrap_or(if strings { Miss::Label } else { Miss::Form }))
}

/// A command that is clearly an attempt at arithmetic in a form the grammar does not take. It gets a tool error
/// with the accepted form instead of the approval path: a headless denial tells the model to stop, and it then
/// computes in its head.
///
/// This never lets a command run. A wrong "yes" only costs the user one prompt they might have wanted, so the
/// checks err towards saying no when a command does more than print numbers.
pub fn compute_intent(command: &str, shell: ShellKind) -> Option<Miss> {
    let text = command.trim();
    if text.is_empty() || js::len(text) > 4 * MAX_CHARS || is_math(text, shell) {
        return None;
    }
    let digit = |code: &str| code.contains(|c: char| c.is_ascii_digit());
    // A python or node one-liner or heredoc script; the code is the last group of whichever matched.
    let python = [
        look!(r#"(?i)^(?:python3?|py)\s+-c\s+"([^"]*)"$"#),
        look!(r"(?i)^(?:python3?|py)\s+-c\s+'([^']*)'$"),
        look!(r#"(?i)^(?:python3?|py)\s+(?:-\s+)?<<-?\s*['"]?([0-9A-Za-z_]+)['"]?\r?\n([\s\S]*?)\r?\n\1$"#),
        look!(
            r#"(?i)^cat\s*>\s*(\S+\.py)\s*<<-?\s*['"]?([0-9A-Za-z_]+)['"]?\r?\n([\s\S]*?)\r?\n\2\s*(?:\r?\n|;|&&)\s*(?:python3?|py)\s+\1$"#
        ),
    ];
    let code = |forms: &[&ot_base::look::Look]| {
        let found = forms.iter().find_map(|form| form.captures(text))?;
        Some(found.get(found.len() - 1)?.as_str().to_owned())
    };
    if let Some(code) = code(&python) {
        // Anything but printing numbers: another module, files, the system, code built at run time.
        let other = look!(
            r"\b(?:import|from)\s+(?!math\b|statistics\b)|\bopen\s*\(|__|\b(?:os|sys|subprocess|socket|shutil|pathlib|requests|urllib|exec|eval|compile|input|globals|locals|getattr|setattr|with)\b"
        );
        let prints = re!(r"(?-u:\b)print\s*\(").is_match(&code);
        return (prints && digit(&code) && !other.is_match(&code)).then_some(Miss::Interpreter);
    }
    if let Some(code) = code(&[
        look!(r#"(?i)^node\s+-e\s+"([^"]*)"$"#),
        look!(r"(?i)^node\s+-e\s+'([^']*)'$"),
    ]) {
        let other = re!(
            r"(?-u:\b)(?:require|import|process|child_process|fetch|eval|Function|globalThis|Bun|Deno|fs)(?-u:\b)"
        );
        let prints = re!(r"console\.log\s*\(").is_match(&code);
        return (prints && digit(&code) && !other.is_match(&code)).then_some(Miss::Interpreter);
    }
    if let Some(awk) =
        re!(r"^awk[ \t]+(?:-v[ \t]+[0-9A-Za-z_]+=[0-9A-Za-z_.+-]+[ \t]+)*'\s*BEGIN\s*\{([^']*)\}\s*'$")
            .captures(text)
    {
        let body = &awk[1];
        // Beyond printing numbers: a program, a file, a pipe.
        let other = re!(
            r"(?-u:\b)(?:system|getline|close|fflush|ENVIRON|ARGV|PROCINFO)(?-u:\b)|(?:^|[^|])\|(?:[^|]|$)|>>"
        );
        let quoted = re!(r#""[^"]*""#).replace_all(body, "\"\"");
        if other.is_match(&quoted) || awk_redirects(body) || !re!(r"(?-u:\b)printf?(?-u:\b)").is_match(body) {
            return None;
        }
        let series =
            re!(r"(?i)(?-u:\b)for(?:each)?\s*\(|(?-u:\b)while\s*\(|(?-u:\b)split\s*\(|\[\s*[0-9a-z_$-]");
        return Some(if series.is_match(body) {
            Miss::Series
        } else {
            Miss::Form
        });
    }
    if !text.contains(['\r', '\n']) {
        let echo = look!(
            r#"(?i)^(?:echo\s+\$\(\((.*)\)\)|expr\s+(.*)|echo\s+["']?(.*?)["']?\s*\|\s*bc(?:\s+-l)?)$"#
        );
        if let Some(echo) = echo.captures(text) {
            let inner = echo.iter().skip(1).flatten().next().map_or("", |m| m.as_str());
            return is_numeric(inner).then_some(Miss::Form);
        }
        if text.contains(['+', '-', '*', '/', '%', '^']) && is_numeric(text) {
            return Some(Miss::Form);
        }
    }
    if shell.is_powershell() {
        powershell_miss(text)
    } else {
        None
    }
}

/// What to tell the model about its command, before the accepted form.
pub fn rewrite_advice(miss: Miss, shell: ShellKind) -> String {
    match miss {
        Miss::Series => "The command uses arrays or loops. Write each number of the series into the expression (an average is (a+b+c)/3) and assign each intermediate step to a variable.",
        Miss::Interpreter if shell.is_powershell() => "The command uses Python or Node. Rewrite that calculation as a PowerShell expression in the form below.",
        Miss::Interpreter => "The command uses Python or Node. Rewrite that calculation as awk in the form below.",
        Miss::Power => "PowerShell has no ^ operator: write a power as [math]::Pow(a, b), e.g. [math]::Pow($x / $y, 1/17).",
        Miss::Brackets => "The brackets do not match: a ( or [ is closed by another bracket or not at all.",
        Miss::Write => "The command uses Write-Output or Write-Host. Drop it: an expression on its own prints its value.",
        Miss::Subexpression => "The command has $(…) in a string holding more than arithmetic. Inside $(…) put only numbers, assigned $names and [math] functions, or write \"label \" + (expression).",
        Miss::Joined => "After a label, + $a + $b joins the digits of both numbers instead of adding them. Put the sum in brackets: \"label \" + ($a + $b).",
        Miss::Unassigned => "The command reads a variable before any statement assigned it.",
        Miss::Label => "A string is taken only as a label, first in a statement that prints: \"g = $g\", \"g % = \" + ($g*100), \"g={0:N2}\" -f $g (formats N, F, P, E, G). Double quotes; no string in a variable, in brackets or in a call; in the text no quotes, backticks, [ ] or other symbols, and no : right after a $name.",
        Miss::Form => "",
    }
    .into()
}

/// The arithmetic form for this machine's shell, for the tool description: one pattern per task models get
/// wrong on the first call.
pub fn math_hint(shell: ShellKind) -> &'static str {
    if shell.is_powershell() {
        "Numbers: a command made only of arithmetic runs at once, with no approval. One statement out of this form stops the whole command:\n- steps in variables, each assigned before use: `$g = 128.4/112 - 1; $cagr = [math]::Pow(1 + $g, 1/3) - 1`;\n- one result a line: `\"g = $g\"`, `\"g % = \" + ($g*100)`, `\"pe={0:N2} pb={1:N2}\" -f $pe, $pb`;\n- a series written out: `$avg = (12.4 + 12.45 + 9.05)/3` (no @(), Measure-Object or loops);\n- powers as [math]::Pow(a, b) (no ^); functions only [math]::Round/Abs/Sqrt/Pow/Log/Log10/Exp/Max/Min/Floor/Ceiling/Truncate; $(…) in a string holds arithmetic only; no Python.\nKeep all digits in intermediate steps; round only the final result."
    } else {
        "Numbers: a command made only of arithmetic runs at once, with no approval. One statement out of this form stops the whole command:\n- `awk 'BEGIN{ g = 128.4/112 - 1; printf \"%.15g %.15g\\n\", g*100, (1+g)^3 }'`: statements separated by ; or newlines, each variable assigned before it is read, results printed with print or printf;\n- a series written out: `avg = (12.4 + 12.45 + 9.05)/3` (no arrays, split or loops);\n- functions only sqrt/log/exp/int; comparisons and ?: in parentheses; no Python.\nKeep all digits in intermediate steps; round only the final result."
    }
}

/// The shell this machine runs, for callers outside the tool.
pub fn is_math_here(command: &str) -> bool {
    is_math(command, Shell::here().kind)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use ot_golden::check_plain;
    use serde_json::Value;

    fn kind(v: &Value) -> ShellKind {
        ShellKind::parse(v["kind"].as_str().unwrap()).unwrap()
    }

    fn miss(name: &str) -> Miss {
        use Miss::*;
        let all = [
            Series,
            Interpreter,
            Form,
            Brackets,
            Power,
            Write,
            Subexpression,
            Joined,
            Unassigned,
            Label,
        ];
        all.into_iter()
            .find(|m| format!("{m:?}").to_lowercase() == name)
            .unwrap()
    }

    #[test]
    fn as_before() {
        let module = "core/tools/shell/math";
        let text = |a: &[Value]| a[0].as_str().unwrap().to_owned();
        check_plain(module, "mathOnlyCommand", |a| {
            is_math(&text(a), kind(&a[1])).into()
        });
        check_plain(module, "computeIntent", |a| {
            compute_intent(&text(a), kind(&a[1]))
                .map(|m| format!("{m:?}").to_lowercase())
                .into()
        });
        check_plain(module, "mathNearMiss", |a| {
            compute_intent(&text(a), kind(&a[1])).is_some().into()
        });
        check_plain(module, "awkWithPrecision", |a| {
            awk_with_precision(&text(a)).into()
        });
        check_plain(module, "spacedOperators", |a| spaced_operators(&text(a)).into());
        check_plain(module, "mathHint", |a| math_hint(kind(&a[0])).into());
        check_plain(module, "rewriteAdvice", |a| {
            rewrite_advice(miss(a[0].as_str().unwrap()), kind(&a[1])).into()
        });
    }

    #[test]
    fn nothing_but_arithmetic() {
        let awk = |body: &str| is_math(&format!("awk 'BEGIN{{{body}}}'"), ShellKind::Bash);
        for body in [
            "print 1.5/3",
            "x=2; x^=3; print x, \"đồng\"",
            "printf(\"%.2f%%\\n\", 1/3*100)",
            "print (1>2 ? 3 : 4)",
            "a=1 # ghi chú\nprint a",
        ] {
            assert!(awk(body), "{body}");
        }
        for body in [
            "print 1 > \"f\"",
            "print x",
            "system(\"id\")",
            "print 1 | \"sh\"",
            "while(1) print 1",
            "x=1",
            "print ENVIRON",
            "printf \"%s\", 1",
            "getline x; print 1",
            "print 1\r2",
        ] {
            assert_eq!(awk(body), body == "x=1", "{body}");
        }
        let ps = |text: &str| is_math(text, ShellKind::Pwsh);
        for text in [
            "1.2*3",
            "$g = 128.4/112 - 1; \"g % = \" + ($g*100)",
            "$a=1; \"a=$($a*2) lần\"",
            "\"{0:N2}\" -f (1/3)",
            "[math]::Pow(2, 0.5)",
        ] {
            assert!(ps(text), "{text}");
        }
        for text in [
            "1,2*3",
            "1..3",
            "$env:PATH",
            "\"$(Get-Date) 1\"",
            "\"a\" * 1e9",
            "$x.Length + 1",
            "1 # a\rRemove-Item x",
            "\u{a0}3/2",
            "\u{feff}3/2",
            "2^3",
            "\"{0,99}\" -f 1",
            "$PID + 1",
        ] {
            assert!(!ps(text), "{text:?}");
        }
        // Deep nesting ends with "no", not with a crash.
        assert!(
            !ps(&"(".repeat(7000))
                && ps(&format!("{}1", "-+".repeat(3000)))
                && !awk(&format!("print {}2", "2^".repeat(2000)))
        );
    }
}

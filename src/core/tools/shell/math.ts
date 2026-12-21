import type { ShellInfo } from "./run"

/**
 * Một lệnh shell chỉ làm phép tính số học, theo một ngữ pháp chính xác (không phải bộ lọc ký tự):
 * lệnh như vậy chạy không cần hỏi ở mọi permission mode, cả headless lẫn trong eval, nhờ đó
 * model tính các con số bằng shell thay vì tính nhẩm.
 *
 * Hai dạng, mỗi dạng gắn với shell mà `run.ts` thực sự khởi chạy. Cả hai đều là một danh sách câu lệnh
 * (`;` hoặc xuống dòng giữa chúng) trên các số, các biến đã gán trước đó trong cùng
 * lệnh, dấu ngoặc và một danh sách ngắn các hàm toán học:
 * - PowerShell (Windows): `$x = expr` và biểu thức trần (mỗi cái in ra giá trị của nó), hàm
 *   chỉ ở dạng `[math]::Name(…)`. Dấu phẩy bên ngoài lời gọi hàm tạo một mảng trong PowerShell (`1,2*3`
 *   in ra 1 2 1 2 1 2) và `1..3` là một khoảng, nên cả hai đều không có trong ngữ pháp. Một biểu thức trần có thể
 *   bắt đầu bằng một nhãn (issue #268: 12 trong 21 lệnh không chạy được chỉ vì điều đó):
 *   `"g = $g"`, `"g = " + ($g*100) + " %"`, `"g={0:N2}" -f $g`.
 * - Shell POSIX: `awk 'BEGIN{ x = expr; printf "%.4f\n", x }'`, với `print` và `printf`.
 *   Một `1/2` trần sẽ chạy một file trong bash, còn `(…)` là một subshell.
 * python -c và node -e bị loại: ở đó `^` là XOR và số nguyên Python không có giới hạn
 * (`9**9**9**9` không bao giờ kết thúc).
 *
 * Những gì giữ cho nó chỉ là số học (mỗi điều có một test trong test/shell-math.test.ts):
 * - Không có vòng lặp và không định nghĩa hàm, nên lệnh luôn kết thúc; không pipe, redirect hay file.
 * - awk: chuỗi duy nhất là format của printf và một nhãn trong `print`; `<` và `>` chỉ so sánh
 *   bên trong dấu ngoặc (`print a > b` sẽ ghi một file tên là b); một tên theo sau bởi `(` phải
 *   là một hàm trong danh sách; các tên riêng của awk (`getline`, `system`, `ENVIRON`…) không phải là biến.
 * - PowerShell: một biến là `$name` và không gì thêm (không member, index, scope hay lời gọi), và
 *   không bao giờ là một biến có sẵn của PowerShell.
 * - Chuỗi PowerShell: chỉ là một nhãn, chỉ đứng đầu trong một biểu thức trần. Nội dung của nó là một danh sách ngắn
 *   ký tự, nên không có backtick, không có `$(`, `${` hay `$env:`, và không có dấu nháy Unicode nào mà PowerShell
 *   cũng coi là kết thúc chuỗi. Nhãn chỉ là toán hạng của `+` và `-f`, không bao giờ của `*` (`"a" * 1e9`
 *   lặp lại nó), và không bao giờ là một giá trị: không nằm trong biến, trong ngoặc hay trong lời gọi hàm.
 * - Một biến chỉ được đọc sau khi lệnh này đã gán nó: nếu không, một tên gõ sai sẽ
 *   lặng lẽ tính với 0 (awk) hoặc $null (PowerShell).
 */

export const MATH_MAX_CHARS = 8000
/** Các câu lệnh trong một lệnh, và các giá trị trong một lần print. */
export const MATH_MAX_STATEMENTS = 60

type Form = "powershell" | "awk"

const FUNCTIONS: Record<Form, Set<string>> = {
  powershell: new Set(["round", "abs", "sqrt", "pow", "log", "log10", "exp", "max", "min", "floor", "ceiling", "truncate"]),
  awk: new Set(["sqrt", "log", "exp", "int"]),
}

/** Từ khóa, hàm dựng sẵn và biến của awk: không bao giờ là biến của một lệnh số học. */
const AWK_RESERVED = new Set(
  "BEGIN END BEGINFILE ENDFILE function func if else while for do break continue next nextfile exit return delete in getline print printf system close fflush length substr index split sub gsub gensub match sprintf tolower toupper rand srand strftime systime mktime and or xor compl lshift rshift sin cos atan2 ENVIRON ARGV ARGC ARGIND FS OFS RS ORS NR NF FNR FILENAME SUBSEP RSTART RLENGTH RT CONVFMT OFMT PROCINFO IGNORECASE FIELDWIDTHS FPAT BINMODE ERRNO LINT TEXTDOMAIN SYMTAB FUNCTAB"
    .split(" ")
    .concat([...FUNCTIONS.awk]),
)

/** Các biến tự động và biến preference của PowerShell (chữ thường): đọc một biến làm lộ state, ghi một biến làm thay đổi session. */
const POWERSHELL_RESERVED = new Set(
  "_ args input this true false null host home pwd pid pshome psversiontable psculture psuiculture executioncontext error matches lastexitcode myinvocation psscriptroot pscommandpath psitem psboundparameters pscmdlet foreach switch sender event eventargs eventsubscriber profile shellid stacktrace nestedpromptlevel ofs env iswindows islinux ismacos iscoreclr psedition enabledexperimentalfeatures erroractionpreference progresspreference verbosepreference debugpreference warningpreference informationpreference confirmpreference whatifpreference errorview outputencoding formatenumerationlimit maximumhistorycount psdefaultparametervalues psmoduleautoloadingpreference psnativecommandargumentpassing psnativecommanduseerroractionpreference maximumaliascount maximumdrivecount maximumerrorcount maximumfunctioncount maximumvariablecount psemailserver pssessionoption pssessionapplicationname pssessionconfigurationname psstyle logcommandhealthevent logcommandlifecycleevent logengineevent logenginehealthevent logproviderhealthevent logproviderlifecycleevent transcript"
    .split(" "),
)

type Token =
  | { kind: "num" }
  | { kind: "op"; op: string }
  | { kind: "cmp" }
  | { kind: "question" }
  | { kind: "colon" }
  | { kind: "assign"; plain: boolean }
  | { kind: "fn" }
  | { kind: "id"; name: string }
  | { kind: "print" }
  | { kind: "printf" }
  | { kind: "str"; text: string }
  | { kind: "format" }
  | { kind: "open" }
  | { kind: "close" }
  | { kind: "comma" }
  | { kind: "sep" }

/** Những gì `$(…)` của một nhãn được chứa: một biểu thức, không có gì gán, in, đặt trong nháy hay kết thúc câu lệnh. */
const SUBEXPRESSION_TOKENS = new Set<Token["kind"]>(["num", "op", "id", "fn", "open", "close", "comma"])

/** Số có dấu thập phân và số mũ tối đa 308; không gì khác (không hex, không 1kb, không 1d). */
const NUMBER = /^(?:\d+(?:\.\d+)?|\.\d+)(?:[eE][+-]?(\d{1,3}))?/
const NAME = /^[A-Za-z_][A-Za-z0-9_]*/
const OPERATORS: Record<Form, string> = { powershell: "+-*/%", awk: "+-*/%^" }

function tokenize(text: string, form: Form): Token[] | undefined {
  const out: Token[] = []
  let i = 0
  while (i < text.length) {
    const c = text[i]!
    const rest = text.slice(i)
    if (c === " " || c === "\t" || c === "\r") {
      i++
      continue
    }
    if (c === "\n" || c === ";") {
      out.push({ kind: "sep" })
      i++
      continue
    }
    // Một comment kéo dài đến cuối dòng trong cả hai ngôn ngữ. Chỉ ở nơi một token có thể bắt đầu:
    // khi dính vào một token (`1#x`), PowerShell đọc thành một từ duy nhất, và sẽ chạy nó như một lệnh.
    if (c === "#") {
      if (i > 0 && !/[\s;]/.test(text[i - 1]!)) return undefined
      const end = text.indexOf("\n", i)
      i = end < 0 ? text.length : end
      continue
    }
    const num = NUMBER.exec(rest)
    if (num) {
      if (num[1] !== undefined && Number(num[1]) > 308) return undefined
      // Vượt quá phạm vi double, một literal là lỗi parse trong PowerShell.
      if (form === "powershell" && !Number.isFinite(Number(num[0]))) return undefined
      i += num[0].length
      // `1.2.3`, `1..3`, `2e5x`: một số phải kết thúc ở một toán tử, dấu ngoặc, dấu phẩy hoặc khoảng trắng.
      if (i < text.length && /[\w.]/.test(text[i]!)) return undefined
      out.push({ kind: "num" })
      continue
    }
    if (form === "powershell") {
      const fn = /^\[math\]::([a-z0-9]+)/i.exec(rest)
      if (fn) {
        if (!FUNCTIONS.powershell.has(fn[1]!.toLowerCase())) return undefined
        i += fn[0].length
        // `[math]::Round (1)` là lỗi parse.
        if (text[i] !== "(") return undefined
        out.push({ kind: "fn" })
        continue
      }
      if (c === "$") {
        const name = NAME.exec(rest.slice(1))
        if (!name || POWERSHELL_RESERVED.has(name[0].toLowerCase())) return undefined
        i += 1 + name[0].length
        // `$x.Member`, `$x[0]`, `$env:PATH`, `$x::Static`, `$f(…)`: một biến và không gì thêm.
        if (i < text.length && /[.[:(]/.test(text[i]!)) return undefined
        // Trong PowerShell, các tên chỉ khác nhau về hoa thường là như nhau.
        out.push({ kind: "id", name: name[0].toLowerCase() })
        continue
      }
      // Một nhãn. Dấu nháy dính vào một số hoặc một từ thành một từ duy nhất với PowerShell, và nó chạy đó như một
      // lệnh (`5"a"` chạy `5a`); sau một chuỗi, `.x`, `[0]` hoặc một dấu nháy khác sẽ nối tiếp chuỗi đó.
      if (c === '"') {
        const end = text.indexOf('"', i + 1)
        if (end < 0 || (i > 0 && !/[\s;+]/.test(text[i - 1]!))) return undefined
        out.push({ kind: "str", text: text.slice(i + 1, end) })
        i = end + 1
        if (i < text.length && !/[\s;+-]/.test(text[i]!)) return undefined
        continue
      }
      if (/^-f[ \t($]/i.test(rest)) {
        out.push({ kind: "format" })
        i += 2
        continue
      }
    } else {
      const name = NAME.exec(rest)
      if (name) {
        i += name[0].length
        if (name[0] === "print" || name[0] === "printf") {
          out.push({ kind: name[0] })
          continue
        }
        // Một tên đứng trước `(` là lời gọi hàm: chỉ các hàm trong danh sách.
        if (/^[ \t]*\(/.test(text.slice(i))) {
          if (!FUNCTIONS.awk.has(name[0])) return undefined
          out.push({ kind: "fn" })
          continue
        }
        if (AWK_RESERVED.has(name[0])) return undefined
        out.push({ kind: "id", name: name[0] })
        continue
      }
      if (c === '"') {
        const end = text.indexOf('"', i + 1)
        if (end < 0) return undefined
        out.push({ kind: "str", text: text.slice(i + 1, end) })
        i = end + 1
        continue
      }
      const cmp = /^(?:[<>]=?|==|!=)/.exec(rest)
      if (cmp) {
        out.push({ kind: "cmp" })
        i += cmp[0].length
        continue
      }
      if (c === "?" || c === ":") {
        out.push({ kind: c === "?" ? "question" : "colon" })
        i++
        continue
      }
    }
    // `++` và `--` là tăng/giảm trong cả hai shell (lỗi parse khi đứng với một số): `1 - -2` thì không sao.
    if ((c === "+" || c === "-") && text[i + 1] === c) return undefined
    if (c === "=" || (OPERATORS[form].includes(c) && text[i + 1] === "=")) {
      out.push({ kind: "assign", plain: c === "=" })
      i += c === "=" ? 1 : 2
      continue
    }
    if (OPERATORS[form].includes(c)) out.push({ kind: "op", op: c })
    else if (c === "(") out.push({ kind: "open" })
    else if (c === ")") out.push({ kind: "close" })
    else if (c === ",") out.push({ kind: "comma" })
    else return undefined
    i++
  }
  return out
}

/** Một phép chuyển số của printf: flag, độ rộng và độ chính xác tối đa hai chữ số, không `*`, không `%s`. */
const CONVERSION = /%[-+ 0]*\d{0,2}(?:\.\d{1,2})?[fgdeEG]/g
/** Một format printf: các phép chuyển, `%%`, `\n`, `\t` và văn bản thường (không ký tự điều khiển: output đi tới terminal). */
const FORMAT = /^(?:%[-+ 0]*\d{0,2}(?:\.\d{1,2})?[fgdeEG]|%%|\\[nt]|[^%\\"'\x00-\x1f\x7f])*$/
/** Một nhãn trong `print`: văn bản thường. */
const LABEL = /^(?:\\[nt]|[^\\"'\x00-\x1f\x7f])*$/

/**
 * Những gì một nhãn PowerShell được chứa nguyên dạng: một phần ASCII, chữ Latin cùng dấu của chúng, một vài
 * ký hiệu. Không có ở đây: mọi loại dấu nháy (PowerShell cũng kết thúc chuỗi ở U+201C–U+201E), `$`, một
 * backtick, ký tự xuống dòng, ký tự điều khiển, ký tự vô hình và ký tự đổi chiều văn bản, cùng ngoặc vuông và
 * ngoặc nhọn (`"[math]::Round($x,3)"` và `"{0:N2}"` khi không có -f sẽ in ra chính chúng).
 * `<` và `>` là văn bản thường bên trong chuỗi (`"30/10 -> nay"`, gặp 12/2026 ở 6 trong 24 lệnh
 * không chạy được): lệnh tới PowerShell dưới dạng -EncodedCommand, nên không shell bên ngoài nào thấy chúng.
 */
const LABEL_TEXT = "[ %()*+,\\-./0-9:;<=>?A-Z^_a-z\\u00c0-\\u024f\\u0300-\\u036f\\u1e00-\\u1eff\\u20ab\\u00b0\\u00b1\\u00d7\\u00f7\\u2248]"
/**
 * `$name` trong một nhãn, kéo dài tới một ký tự mà PowerShell kết thúc tên: `$x:` là một ổ đĩa, `$x?` và
 * `$ròng` là các biến khác. `.` chỉ ở cuối câu (`$x.Length` nghĩa là một member).
 */
const LABEL_VARIABLE = "\\$([A-Za-z_][A-Za-z0-9_]*)(?=$|[ %),\\-/;<=>*+^]|\\.(?:$| ))"
const PS_LABEL = new RegExp(`^(?:${LABEL_TEXT}|${LABEL_VARIABLE})*$`)
const PS_LABEL_NAMES = new RegExp(LABEL_VARIABLE, "g")
/**
 * Một format -f: văn bản thường (không `$`) và `{0}`…`{99}` với một format chuẩn; không căn lề (`{0,999999999}` sẽ đệm xa đến vậy).
 * Hai chữ số: một dòng có 10 con số trở lên (`{10:N2}`) từng bị từ chối (12/2026: 3 lệnh trong một lượt).
 */
const PS_FORMAT = new RegExp(`^(?:${LABEL_TEXT}|\\{\\d{1,2}(?::[FNPEGfnpeg]\\d{0,2})?\\})*$`)

/**
 * program := stmt ((; | newline)+ stmt)*
 * stmt    := name (= | += …) expr | print item (, item)* | printf format (, expr)*
 *          | expr | label ((+ label) | (+ term))* | label -f primary (, primary)*            (chỉ PowerShell)
 *            (không có hai term liền nhau: sau một nhãn, `+ $a + $b` nối các chữ số, không cộng)
 * expr    := sum [cmp sum] [? expr : expr]        (hai phần tùy chọn chỉ trong ngoặc, chỉ awk)
 * sum     := term ((+|-) term)*;  term := unary ((*|/|%) unary)*;  unary := (+|-) unary | power
 * power   := primary [^ unary]                    (chỉ awk)
 * primary := number | name | ( expr ) | fn ( expr (, expr)* )
 */
function parses(input: Token[], form: Form, why: (miss: ComputeMiss) => void = () => {}): boolean {
  // Một đoạn văn bản đứng một mình không tính gì cả, và sẽ đưa bất kỳ con số nào vào output mà không được kiểm tra.
  if (form === "powershell" && !input.some((t) => t.kind === "num")) return false
  /** Các token đang được đọc: của lệnh, hoặc trong chốc lát là các token bên trong `$(…)` của một nhãn. */
  let tokens = input
  let at = 0
  let depth = 0
  const assigned = new Set<string>()
  const peek = () => tokens[at]
  const isOp = (ops: string) => {
    const t = peek()
    return t?.kind === "op" && ops.includes(t.op)
  }
  const primary = (): boolean => {
    const t = tokens[at++]
    if (!t) return false
    if (t.kind === "num") return true
    if (t.kind === "id") {
      if (assigned.has(t.name)) return true
      why("unassigned")
      return false
    }
    if (t.kind === "open") {
      if (++depth > 32 || !expr()) return false
      depth--
      return tokens[at++]?.kind === "close"
    }
    if (t.kind === "fn") {
      if (tokens[at++]?.kind !== "open" || ++depth > 32 || !expr()) return false
      while (peek()?.kind === "comma") {
        at++
        if (!expr()) return false
      }
      depth--
      return tokens[at++]?.kind === "close"
    }
    return false
  }
  const power = (): boolean => {
    if (!primary()) return false
    if (form === "awk" && isOp("^")) {
      at++
      return unary()
    }
    return true
  }
  const unary = (): boolean => {
    if (isOp("+-")) {
      at++
      return unary()
    }
    return power()
  }
  const term = (): boolean => {
    if (!unary()) return false
    while (isOp("*/%")) {
      at++
      if (!unary()) return false
    }
    return true
  }
  const sum = (): boolean => {
    if (!term()) return false
    while (isOp("+-")) {
      at++
      if (!term()) return false
    }
    return true
  }
  const expr = (): boolean => {
    if (!sum()) return false
    // Bên ngoài ngoặc, `>` sau print là redirect tới một file: phép so sánh cần ngoặc.
    if (depth === 0) return true
    if (peek()?.kind === "cmp") {
      at++
      if (!sum()) return false
    }
    if (peek()?.kind === "question") {
      at++
      if (!expr() || tokens[at++]?.kind !== "colon") return false
      return expr()
    }
    return true
  }
  const ends = () => peek() === undefined || peek()!.kind === "sep"
  /** `item (, item)*` cho tới `stop`; trả về số lượng, hoặc -1. */
  const items = (item: () => boolean, stop: () => boolean): number => {
    let n = 0
    for (;;) {
      if (!item() || ++n > MATH_MAX_STATEMENTS) return -1
      if (stop()) return n
      if (tokens[at++]?.kind !== "comma") return -1
    }
  }
  const printItem = () => {
    const t = peek()
    if (t?.kind === "str") {
      at++
      return LABEL.test(t.text)
    }
    return expr()
  }
  /** `print a, b` hoặc `print(a, b)`: danh sách trong ngoặc được thử khi danh sách thường không parse được. */
  const print = (): boolean => {
    const start = at
    if (items(printItem, ends) > 0) return true
    at = start
    depth = 0
    if (tokens[at++]?.kind !== "open") return false
    if (items(printItem, () => peek()?.kind === "close") < 0) return false
    at++
    return ends()
  }
  /** `printf "fmt", a, b` hoặc `printf("fmt", a, b)`: số giá trị bằng số phép chuyển trong format. */
  const printf = (): boolean => {
    const bracket = peek()?.kind === "open"
    if (bracket) at++
    const format = tokens[at++]
    if (format?.kind !== "str" || !FORMAT.test(format.text)) return false
    const conversions = (format.text.replace(/%%/g, "").match(CONVERSION) ?? []).length
    const done = () => (bracket ? peek()?.kind === "close" : ends())
    let values = 0
    if (!done()) {
      if (tokens[at++]?.kind !== "comma") return false
      values = items(expr, done)
      if (values < 0) return false
    }
    if (bracket) at++
    return values === conversions && ends()
  }
  /** Nội dung của một nhãn, với các biến trong đó đã được gán. */
  /**
   * `$(…)` trong một nhãn là code mà PowerShell chạy: chỉ một biểu thức số học trên các số và
   * biến đã gán, được đọc bằng chính ngữ pháp này (12/2026: dạng nhãn phổ biến nhất mà các model
   * viết ra nhưng không chạy được). Mỗi cái trở thành một khoảng trắng khi kiểm tra văn bản (tên kết thúc ở đó, như tại `$(`).
   * Undefined khi một cái chứa bất cứ gì khác: một chuỗi, `;`, một member, một mảng, một `$(` lồng nhau.
   */
  const withoutSubexpressions = (text: string): string | undefined => {
    let out = ""
    let from = 0
    for (let start = text.indexOf("$(", from); start >= 0; start = text.indexOf("$(", from)) {
      let open = 1
      let end = start + 2
      while (end < text.length && open > 0) {
        if (text[end] === "(") open++
        else if (text[end] === ")") open--
        end++
      }
      if (open > 0) return undefined
      const inner = tokenize(text.slice(start + 2, end - 1), "powershell")
      if (!inner || inner.length === 0 || inner.some((t) => !SUBEXPRESSION_TOKENS.has(t.kind))) {
        why("subexpression")
        return undefined
      }
      const saved = { tokens, at, depth }
      tokens = inner
      at = 0
      const ok = expr() && at === inner.length
      ;({ tokens, at, depth } = saved)
      if (!ok) {
        why("subexpression")
        return undefined
      }
      out += `${text.slice(from, start)} `
      from = end
    }
    return out + text.slice(from)
  }
  const label = (raw: string): boolean => {
    const text = withoutSubexpressions(raw)
    if (text === undefined || !PS_LABEL.test(text)) return false
    const names = [...text.matchAll(PS_LABEL_NAMES)].map((m) => m[1]!.toLowerCase())
    if (names.every((name) => assigned.has(name))) return true
    why("unassigned")
    return false
  }
  /** PowerShell `"text $x"`, `"text " + 1 + " text"`, `"{0:N2}" -f $x`: bao gồm cả phần kết thúc câu lệnh. */
  const labelled = (): boolean => {
    const first = tokens[at++]
    if (first?.kind !== "str") return false
    if (peek()?.kind === "format") {
      at++
      if (!PS_FORMAT.test(first.text)) return false
      const used = new Set([...first.text.matchAll(/\{(\d{1,2})/g)].map((m) => Number(m[1])))
      // -f liên kết chặt hơn mọi toán tử khác ở đây, nên các giá trị của nó là primary:
      // `"{0}" -f 5 * 3` lặp văn bản ba lần. Mỗi giá trị được in ra, và không cần giá trị nào khác.
      const values = items(primary, ends)
      return values > 0 && used.size === values && Math.max(...used) === values - 1
    }
    if (!label(first.text)) return false
    let number = false
    while (isOp("+")) {
      at++
      const t = peek()
      if (t?.kind === "str") {
        at++
        if (!label(t.text)) return false
        number = false
      } else {
        // `"Tong = " + $a + $b` in các chữ số của cả hai, cái này nối sau cái kia.
        if (number) why("joined")
        if (number || !term()) return false
        number = true
      }
    }
    return ends()
  }
  const statement = (): boolean => {
    const t = peek()
    if (t?.kind === "print" || t?.kind === "printf") {
      at++
      return t.kind === "print" ? print() : printf()
    }
    const next = tokens[at + 1]
    if (t?.kind === "id" && next?.kind === "assign") {
      // `x += 1` đọc x trước.
      if (!next.plain && !assigned.has(t.name)) return false
      at += 2
      if (!expr()) return false
      assigned.add(t.name)
      return true
    }
    // Một biểu thức trần in giá trị của nó trong PowerShell; trong awk nó không làm gì.
    if (form !== "powershell") return false
    return t?.kind === "str" ? labelled() : expr()
  }
  let statements = 0
  for (;;) {
    while (peek()?.kind === "sep") at++
    if (peek() === undefined) return statements > 0
    if (++statements > MATH_MAX_STATEMENTS || !statement() || !ends()) return false
  }
}

function program(text: string, form: Form): boolean {
  const tokens = tokenize(text, form)
  return !!tokens && parses(tokens, form)
}

/**
 * Một dòng chỉ được kết thúc bằng LF hoặc CRLF. PowerShell cũng kết thúc một câu lệnh, và một comment, ở một
 * CR đứng riêng (đã thử trên 5.1: `1<CR>2` in ra 1 và 2), trong khi ngữ pháp này sẽ đọc tiếp tới LF kế tiếp:
 * `1 # note<CR>Remove-Item x` sẽ giấu một lệnh trong thứ mà ta tưởng là comment. Điều tương tự áp dụng
 * cho mọi ký tự khác mà một shell có thể đọc là xuống dòng, và cho các ký tự điều khiển.
 */
const ODD_LINE_END = /\r(?!\n)|[\x00-\x08\x0b\x0c\x0e-\x1f\x7f\u0085\u2028\u2029]/

/** Một chương trình trong nháy đơn và không gì khác: không option, không file input, không block thứ hai. */
const AWK = /^awk[ \t]+'BEGIN\s*\{([^'{}]*)\}'$/

/**
 * Lệnh chỉ tính các con số, ở dạng mà shell sẽ chạy nó hiểu được.
 * Bất cứ thứ gì khác (một pipe, một file, một hàm khác, một vòng lặp, một biến chưa từng được gán) đều không phải.
 */
export function mathOnlyCommand(command: string, shell: Pick<ShellInfo, "kind">): boolean {
  const text = command.trim()
  if (text === "" || text.length > MATH_MAX_CHARS || ODD_LINE_END.test(command)) return false
  // trim() cũng bỏ byte order mark và các khoảng trắng Unicode, nhưng lệnh chạy đúng như khi được viết:
  // PowerShell đọc `<BOM>3/2` thành một từ và chạy file có đường dẫn đó.
  const at = command.indexOf(text)
  if (/[^ \t\r\n]/.test(command.slice(0, at) + command.slice(at + text.length))) return false
  if (shell.kind === "pwsh" || shell.kind === "powershell") return program(text, "powershell")
  const awk = AWK.exec(text)
  return !!awk && program(awk[1]!, "awk")
}

/** Cách awk in một số không nguyên dưới `print`: mặc định giữ sáu chữ số. */
export const AWK_NUMBER_FORMAT = "%.15g"

/**
 * Lệnh awk như khi được chạy: `print` giữ đủ chữ số của một giá trị (OFMT mặc định của awk là `%.6g`,
 * nên `print 2.5e12/3` hiện 8.33333e+11). Chỉ dùng cho lệnh mà mathOnlyCommand đã chấp nhận.
 */
export function awkWithPrecision(command: string): string {
  return spacedOperators(command.trim()).replace(/^awk[ \t]+/, `awk -v OFMT=${AWK_NUMBER_FORMAT} -v CONVFMT=${AWK_NUMBER_FORMAT} `)
}

/**
 * Chương trình awk với một khoảng trắng quanh mỗi dấu + và - nhị phân đứng sau một số hoặc `)`. awk
 * của macOS (onetrue awk) đọc một chuỗi như `12000000+12000001+…` thành một token số và chết khi vượt
 * khoảng 108 ký tự ("pushed back too much"), trong khi cùng tổng đó có khoảng trắng thì chạy được (đo
 * bằng original-awk, #372). Các khoảng trắng không thay đổi gì với awk. Chuỗi (format printf, nhãn)
 * được giữ nguyên, và dấu của số mũ cũng vậy (`1e+5`: dấu đứng sau một chữ cái).
 */
export function spacedOperators(command: string): string {
  const open = command.indexOf("'")
  const close = command.lastIndexOf("'")
  if (open < 0 || close <= open) return command
  const program = command
    .slice(open + 1, close)
    .split(/("[^"]*")/)
    .map((part, i) => (i % 2 === 1 ? part : part.replace(/([0-9.)])\s*([+-])\s*/g, "$1 $2 ")))
    .join("")
  return command.slice(0, open + 1) + program + command.slice(close)
}

/** Chỉ có số, toán tử, ngoặc, dấu phẩy và vài tên hàm: một biểu thức, dù ở dạng nào. */
const LOOKS_NUMERIC = /^[\d\s.,+\-*/%^()]+$/
const ECHO_ARITH = /^(?:echo\s+\$\(\((.*)\)\)|expr\s+(.*)|echo\s+["']?(.*?)["']?\s*\|\s*bc(?:\s+-l)?)$/i

const numeric = (text: string | undefined) => {
  const bare = (text ?? "")
    .replace(/\[math\]::[a-z0-9]+|\bmath\.[a-z0-9]+|\b(?:round|abs|min|max|pow|sqrt|log|exp|int)\b/gi, "")
    .replace(/(\d)e([+-]?\d)/gi, "$1$2")
  return LOOKS_NUMERIC.test(bare) && /\d/.test(bare)
}

/**
 * Lý do một lệnh tính số không nằm trong ngữ pháp:
 * - "series": nó duyệt một danh sách số bằng mảng hoặc vòng lặp (`split` + `for`, `@(…)` +
 *   `foreach`, `Measure-Object`). Gặp 14/11 với gemini-3.1-flash-lite: 6 trong 24 lệnh.
 * - "interpreter": python hoặc node (issue #268: 17 trong 51 lệnh bị từ chối).
 * - "form": phép tính số học mà shell sẽ chạy, nhưng viết theo cách khác (`1,2*3`, `echo $((1+2))`).
 * Chỉ PowerShell, theo thứ tự được tìm:
 * - "brackets": một ngoặc mở không có ngoặc đóng tương ứng (`[math]::Max($a,$b]`).
 * - "power": `^`, thứ PowerShell không có (`($a/$b)^(1/17)` là lỗi parse). Nếu không có mục này lệnh
 *   sẽ đi tới cổng phê duyệt, chạy và thất bại (12/2026: hai lần liên tiếp sau khi viết lại từ Python).
 * - "write": Write-Output hoặc Write-Host bao quanh giá trị.
 * - "subexpression": `$(…)` trong một chuỗi.
 * - "joined": hai số liền nhau sau một nhãn. "unassigned": một biến được đọc trước khi có giá trị.
 * - "label": một chuỗi mà ngữ pháp không chấp nhận theo cách khác (nội dung, format, vị trí của nó).
 */
export type ComputeMiss = "series" | "interpreter" | "form" | "brackets" | "power" | "write" | "subexpression" | "joined" | "unassigned" | "label"

/** Một one-liner hoặc script heredoc python hay node; code là group 1 của nhánh nào khớp. */
const PYTHON_FORMS = [
  /^(?:python3?|py)\s+-c\s+"([^"]*)"$/i,
  /^(?:python3?|py)\s+-c\s+'([^']*)'$/i,
  /^(?:python3?|py)\s+(?:-\s+)?<<-?\s*['"]?(\w+)['"]?\r?\n([\s\S]*?)\r?\n\1$/i,
  /^cat\s*>\s*(\S+\.py)\s*<<-?\s*['"]?(\w+)['"]?\r?\n([\s\S]*?)\r?\n\2\s*(?:\r?\n|;|&&)\s*(?:python3?|py)\s+\1$/i,
]
const NODE_FORMS = [/^node\s+-e\s+"([^"]*)"$/i, /^node\s+-e\s+'([^']*)'$/i]
/** Bất cứ thứ gì ngoài việc in số: một module khác, file, hệ thống, code dựng lúc chạy. */
const PYTHON_OTHER = /\b(?:import|from)\s+(?!math\b|statistics\b)|\bopen\s*\(|__|\b(?:os|sys|subprocess|socket|shutil|pathlib|requests|urllib|exec|eval|compile|input|globals|locals|getattr|setattr|with)\b/
const NODE_OTHER = /\b(?:require|import|process|child_process|fetch|eval|Function|globalThis|Bun|Deno)\b|\bfs\b/
/** awk vượt quá việc in số: một chương trình, một file, một pipe. */
const AWK_OTHER = /\b(?:system|getline|close|fflush|ENVIRON|ARGV|PROCINFO)\b|(?:^|[^|])\|(?:[^|]|$)|>>/
const AWK_PROGRAM = /^awk[ \t]+(?:-v[ \t]+\w+=[\w.+-]+[ \t]+)*'\s*BEGIN\s*\{([^']*)\}\s*'$/
/** Một mảng hoặc vòng lặp trong awk. */
const SERIES = /\bfor(?:each)?\s*\(|\bwhile\s*\(|\bsplit\s*\(|\[\s*[\w$-]/i

/** `>` bên ngoài ngoặc trên một dòng print là redirect tới file, không phải phép so sánh. */
function awkRedirects(body: string): boolean {
  return body.split(/[;\n{}]/).some((statement) => {
    if (!/^\s*printf?\b/.test(statement)) return false
    let flat = statement.replace(/"[^"]*"/g, '""')
    for (let last = ""; last !== flat; ) {
      last = flat
      flat = flat.replace(/\([^()]*\)/g, "")
    }
    return flat.includes(">")
  })
}

/**
 * Những gì một script PowerShell được chứa mà vẫn chỉ là số học trên các số: khi bỏ hết mọi
 * phần bên dưới ra thì không còn gì. Chỉ dùng để trả lời bằng dạng được chấp nhận.
 */
const POWERSHELL_PIECES = [
  // Một danh sách số dựng bằng .NET (gặp 15/11: `New-Object System.Collections.Generic.List[double]`,
  // rồi `.Add($r)`). Chỉ hai type này: New-Object của bất cứ type nào khác có thể làm bất cứ điều gì.
  /\bNew-Object\s+(?:System\.Collections\.Generic\.List(?=\[)|System\.Collections\.ArrayList\b)/gi,
  /\[math\]::[a-z0-9]+/gi,
  /\[array\]::IndexOf\b/gi,
  /\[(?:double|single|float|decimal|int|int32|int64|long)(?:\[\])?\]/gi,
  /\$(?:_|[a-z_]\w*)(?![\w:])/gi,
  /\.(?:Count|Length|Sum|Average|Maximum|Minimum|ToString|Add)\b/gi,
  /\b(?:Measure-Object|ForEach-Object|Write-Output|Write-Host)\b/gi,
  /-(?:Sum|Average|Maximum|Minimum|lt|le|gt|ge|eq|ne|and|or|not|f)(?![a-z_])/gi,
  /\b(?:foreach|for|in|if|else|elseif|while)\b/gi,
  /\d+(?:\.\d+)?(?:e[+-]?\d+)?/gi,
  /[\s+\-*/%^=<>!()[\]{}@,;|.]/g,
]

/** Một chuỗi chỉ là một nhãn hoặc một format: văn bản và `$name`, không ổ đĩa (`$env:X`), không `${…}`, không backtick. Một tên được đọc trọn vẹn, nên không có gì để backtrack. */
const PS_TEXT = /^(?:[\p{L}\p{M}\p{N}\s{}[\]:.,;%#=()\-+/*^?!|<>_~×÷±≈₫°]|\$[A-Za-z_]\w*(?!\w|:[\w\\]))*$/u

/**
 * Một script PowerShell đã bỏ comment và chuỗi (với một chuỗi thì còn lại `""`, hoặc code trong
 * `$(…)` của nó); undefined khi một chuỗi chứa bất cứ gì ngoài nhãn, format hoặc code như vậy.
 */
function powershellCode(text: string): { code: string; strings: boolean; subexpressions: boolean } | undefined {
  let ok = true
  let strings = false
  let subexpressions = false
  const code = text.replace(/"[^"\r\n]*"|'[^'\r\n]*'|#[^\n]*/g, (part) => {
    if (part[0] === "#") return " "
    strings = true
    let inner = ""
    let rest = part.slice(1, -1)
    for (let start = part[0] === '"' ? rest.indexOf("$(") : -1; start >= 0; start = rest.indexOf("$(")) {
      let depth = 1
      let end = start + 2
      while (end < rest.length && depth > 0) {
        if (rest[end] === "(") depth++
        else if (rest[end] === ")") depth--
        end++
      }
      if (depth > 0) {
        ok = false
        break
      }
      subexpressions = true
      inner += `(${rest.slice(start + 2, end - 1)})`
      rest = `${rest.slice(0, start)} ${rest.slice(end)}`
    }
    if (!PS_TEXT.test(rest)) ok = false
    return ` ""${inner} `
  })
  return ok ? { code, strings, subexpressions } : undefined
}

function bracketsMatch(code: string): boolean {
  const open: string[] = []
  for (const c of code) {
    if ("([{".includes(c)) open.push(c)
    else if (")]}".includes(c) && open.pop() !== "([{"[")]}".indexOf(c)]) return false
  }
  return open.length === 0
}

/** Một mảng hoặc vòng lặp trong code PowerShell (đã bỏ chuỗi). `[` chỉ bắt đầu một index khi đứng sau một biến hoặc ngoặc: `[math]` không phải mảng. */
const PS_SERIES = /\bfor(?:each)?\s*\(|\bwhile\s*\(|@\(|(?:\$\w+|[)\]])\[|\[\w+\[\]\]|=\s*-?[\d.]+\s*,|Measure-Object|ForEach-Object|New-Object/i

/** Lý do một lệnh PowerShell tính số lại không khớp ngữ pháp; undefined khi nó có thể làm bất cứ điều gì khác. */
function powershellMiss(text: string): ComputeMiss | undefined {
  const script = powershellCode(text)
  if (!script) return undefined
  const { code, strings, subexpressions } = script
  let left = code.replace(/""/g, " ")
  for (const piece of POWERSHELL_PIECES) left = left.replace(piece, " ")
  if (left.trim() !== "" || !/\d/.test(code) || !/[+\-*/%^]|\[math\]/i.test(code)) return undefined
  if (!bracketsMatch(code)) return "brackets"
  if (code.includes("^")) return "power"
  if (PS_SERIES.test(code)) return "series"
  if (/\bWrite-(?:Output|Host)\b/i.test(code)) return "write"
  if (subexpressions) return "subexpression"
  let miss: ComputeMiss | undefined
  const tokens = tokenize(text, "powershell")
  if (tokens) parses(tokens, "powershell", (why) => (miss ??= why))
  return miss ?? (strings ? "label" : "form")
}

/**
 * Một lệnh rõ ràng là cố gắng tính số học ở dạng ngữ pháp không chấp nhận
 * (`python -c "print(1.2*3)"`, `1,2*3`, awk với `split` và vòng lặp, một mảng PowerShell). Nó
 * nhận một tool error kèm dạng được chấp nhận thay vì đi qua đường phê duyệt: một lần từ chối headless
 * bảo model dừng lại và không bao giờ viết lại lệnh, và khi đó nó tính nhẩm
 * (issue #268; lần chạy R0 ngày 14/11: 5 trong 7 câu trả lời như vậy sai).
 *
 * Điều này không bao giờ cho phép một lệnh chạy. Một câu "có" sai chỉ khiến người dùng tốn một lần hỏi phê duyệt
 * mà có thể họ đã muốn có, nên các kiểm tra nghiêng về phía nói không khi một lệnh làm nhiều hơn việc in
 * số (một module khác, một file, một pipe, biến môi trường).
 */
export function computeIntent(command: string, shell: Pick<ShellInfo, "kind">): ComputeMiss | undefined {
  const text = command.trim()
  if (text === "" || text.length > 4 * MATH_MAX_CHARS || mathOnlyCommand(text, shell)) return undefined
  for (const form of PYTHON_FORMS) {
    const code = form.exec(text)?.at(-1)
    if (code !== undefined) return /\bprint\s*\(/.test(code) && /\d/.test(code) && !PYTHON_OTHER.test(code) ? "interpreter" : undefined
  }
  for (const form of NODE_FORMS) {
    const code = form.exec(text)?.[1]
    if (code !== undefined) return /console\.log\s*\(/.test(code) && /\d/.test(code) && !NODE_OTHER.test(code) ? "interpreter" : undefined
  }
  const awk = AWK_PROGRAM.exec(text)
  if (awk) {
    const body = awk[1]!
    if (AWK_OTHER.test(body.replace(/"[^"]*"/g, '""')) || awkRedirects(body) || !/\bprintf?\b/.test(body)) return undefined
    return SERIES.test(body) ? "series" : "form"
  }
  if (!/[\r\n]/.test(text)) {
    const echo = ECHO_ARITH.exec(text)
    if (echo) return numeric(echo[1] ?? echo[2] ?? echo[3]) ? "form" : undefined
    if (/[+\-*/%^]/.test(text) && numeric(text)) return "form"
  }
  return shell.kind === "pwsh" || shell.kind === "powershell" ? powershellMiss(text) : undefined
}

/** Lệnh là phép tính số học ở dạng ngữ pháp không chấp nhận (xem computeIntent). */
export const mathNearMiss = (command: string, shell: Pick<ShellInfo, "kind">): boolean => computeIntent(command, shell) !== undefined

/** Những gì cần nói với model về lệnh của nó, trước dạng được chấp nhận (mathHint). */
export function rewriteAdvice(miss: ComputeMiss, shell: Pick<ShellInfo, "kind">): string {
  const ps = shell.kind === "pwsh" || shell.kind === "powershell"
  if (miss === "series") return "The command uses arrays or loops. Write each number of the series into the expression (an average is (a+b+c)/3) and assign each intermediate step to a variable."
  if (miss === "interpreter") return `The command uses Python or Node. Rewrite that calculation as ${ps ? "a PowerShell expression" : "awk"} in the form below.`
  if (miss === "power") return "PowerShell has no ^ operator: write a power as [math]::Pow(a, b), e.g. [math]::Pow($x / $y, 1/17)."
  if (miss === "brackets") return "The brackets do not match: a ( or [ is closed by another bracket or not at all."
  if (miss === "write") return "The command uses Write-Output or Write-Host. Drop it: an expression on its own prints its value."
  if (miss === "subexpression") return 'The command has $(…) in a string holding more than arithmetic. Inside $(…) put only numbers, assigned $names and [math] functions, or write "label " + (expression).'
  if (miss === "joined") return 'After a label, + $a + $b joins the digits of both numbers instead of adding them. Put the sum in brackets: "label " + ($a + $b).'
  if (miss === "unassigned") return "The command reads a variable before any statement assigned it."
  if (miss === "label") return 'A string is taken only as a label, first in a statement that prints: "g = $g", "g % = " + ($g*100), "g={0:N2}" -f $g (formats N, F, P, E, G). Double quotes; no string in a variable, in brackets or in a call; in the text no quotes, backticks, [ ] or other symbols, and no : right after a $name.'
  return ""
}

/**
 * Dạng số học cho shell của máy này, dùng trong mô tả tool. Viết thành một mẫu
 * cho mỗi tác vụ mà model hay làm sai ở lần gọi đầu (12/2026, không tính một session solar-mini: 10 trong 37
 * lệnh shell đầu tiên bị từ chối, so với 4 trong 36 lệnh về sau): một chuỗi số lấy trung bình bằng mảng,
 * nhiều con số trong một dòng -f hoặc trong `$(…)`, phép lũy thừa bằng `^`, Python. Quy tắc rằng một câu lệnh
 * sai dạng sẽ chặn cả lệnh được nói rõ, vì model viết 15 đến 20 câu lệnh mỗi lần.
 */
export function mathHint(shell: Pick<ShellInfo, "kind">): string {
  return shell.kind === "pwsh" || shell.kind === "powershell"
    ? "Numbers: a command made only of arithmetic runs at once, with no approval. One statement out of this form stops the whole command:\n" +
        "- steps in variables, each assigned before use: `$g = 128.4/112 - 1; $cagr = [math]::Pow(1 + $g, 1/3) - 1`;\n" +
        '- one result a line: `"g = $g"`, `"g % = " + ($g*100)`, `"pe={0:N2} pb={1:N2}" -f $pe, $pb`;\n' +
        "- a series written out: `$avg = (12.4 + 12.45 + 9.05)/3` (no @(), Measure-Object or loops);\n" +
        "- powers as [math]::Pow(a, b) (no ^); functions only [math]::Round/Abs/Sqrt/Pow/Log/Log10/Exp/Max/Min/Floor/Ceiling/Truncate; $(…) in a string holds arithmetic only; no Python.\n" +
        "Keep all digits in intermediate steps; round only the final result."
    : "Numbers: a command made only of arithmetic runs at once, with no approval. One statement out of this form stops the whole command:\n" +
        "- `awk 'BEGIN{ g = 128.4/112 - 1; printf \"%.15g %.15g\\n\", g*100, (1+g)^3 }'`: statements separated by ; or newlines, each variable assigned before it is read, results printed with print or printf;\n" +
        "- a series written out: `avg = (12.4 + 12.45 + 9.05)/3` (no arrays, split or loops);\n" +
        "- functions only sqrt/log/exp/int; comparisons and ?: in parentheses; no Python.\n" +
        "Keep all digits in intermediate steps; round only the final result."
}

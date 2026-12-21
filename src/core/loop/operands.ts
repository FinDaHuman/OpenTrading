import type { ModelMessage } from "ai"
import { sourceNumbers, valueTracesTo } from "./figures"

/**
 * Các con số mà model gõ vào một lệnh tính toán, được đối chiếu với những gì nó đã đọc: câu
 * hỏi, các tool result trước đó, output của các lệnh trước đó. Issue #278 N2: khi không còn `calculate`, các
 * toán hạng phải gõ lại, nên một chữ số 0 bị rớt (`21500000` thay cho `215000000`, lần chạy 15/11) cho ra kết quả
 * sai từ một lệnh chạy hoàn toàn bình thường. shell-metrics của eval đo điều này; vòng lặp gửi một
 * ghi chú một bước sau lệnh như vậy (không bao giờ chặn nó).
 */

/**
 * Những con số không ai cần phải lấy về: số đếm nhỏ, hệ số phần trăm và đơn vị, số ngày giao dịch trong năm.
 * Một toán hạng được gõ nằm ngoài danh sách này phải có ở đâu đó trong những gì model đã đọc.
 */
const CONSTANTS = new Set([0, 1, 2, 3, 4, 10, 12, 100, 250, 252, 365])
export const isConstant = (value: number) => CONSTANTS.has(value) || (value >= 1000 && Number.isInteger(Math.log10(value)))

/**
 * Các tỷ lệ mà một toán hạng có thể chênh so với nguồn của nó: đổi đơn vị (đồng, nghìn, triệu, tỷ), và
 * phần trăm gõ dưới dạng phân số (40% thành 0.40). Không có ×100: nếu có thì `21500000` truy được về `215000` (một
 * cách đọc của `215.000.000`), khiến một chữ số 0 bị rớt lại lọt qua như một số liệu chép đúng (lần chạy 15/11).
 */
export const OPERAND_SCALES = [1, 0.01, 1e3, 1e-3, 1e6, 1e-6, 1e9, 1e-9]

/** Một literal số không thuộc về một tên (`log10`, `$x2`) hay một định dạng (`%.2f` nằm trong dấu nháy). */
const LITERAL = /(?<![\w.$])\d+(?:\.\d+)?(?:[eE][+-]?\d{1,3})?(?![\w.])/g
/** Chỉ số mảng (`data[6]`, `$prices[$i-1]`): là vị trí, không phải số liệu. */
const INDEX = /([A-Za-z_]\w*)\s*\[[^\]\n]*\]/g
/**
 * Một slice (`c[-61:]`, `[...][1:]` sau khi INDEX đã lấy đi tên, `[a:b:2]`): cũng là vị trí. Chỉ khớp cú pháp slice
 * (số hoặc tên quanh dấu hai chấm), nên một danh sách dict (`[{"p": 21500000}]`) vẫn giữ các số liệu của nó.
 */
const BOUND = String.raw`\s*-?(?:\d+|[A-Za-z_]\w*)?\s*`
const SLICE = new RegExp(String.raw`\[${BOUND}:${BOUND}(?::${BOUND})?\]`, "g")
/**
 * Một đường dẫn file trong dấu nháy (`open('/tmp/…/ket-qua/r3.json')`): chỉ gồm ký tự đường dẫn, một dấu phân cách và một chữ cái. Các
 * chữ số của nó (session id, ngày tháng) không phải toán hạng (#311 review F4). Code trong dấu nháy (`python3 -c "…"`) vẫn có
 * dấu ngoặc hoặc dấu cách, nên không bao giờ khớp.
 */
const PATH_STRING = /(['"])(?=[^'"\n]*[A-Za-z])(?:[A-Za-z]:)?[\w.~:\\/-]*[\\/][\w.~:\\/-]*\1/g
/** Đối số số chữ số của round (`round(v, 6)`, `[math]::Round($x, 2)`): là độ chính xác, không phải số liệu. */
const ROUND_DIGITS = /(\bround\s*\((?:[^()\n]|\([^()\n]*\))*?),\s*\d{1,2}\s*\)/gi

/**
 * Một phép tính Python chạy một lần: `python3 -c "…"`, một heredoc đưa vào Python, hoặc một heredoc ghi ra một
 * file .py rồi chạy trong cùng lệnh. Với bypass (--yolo, một benchmark chạy trong sandbox) model tính
 * các chuỗi số bằng Python, và các literal nó gõ là số liệu gõ lại giống như của awk (issue #309 A3).
 */
const PYTHON_RUN = /^\s*(?:(?:python3?|py)(?:\s+-[A-Za-z]+)*\s+(?:-c\b|-?\s*<<)|cat\s+>\s*\S+\.py\s+<<[\s\S]*\n\s*python3?\s+\S+\.py)/
export const pythonComputation = (command: string) => PYTHON_RUN.test(command)

/**
 * awk hoặc Python, nơi một đoạn văn bản trong dấu nháy có thể là định dạng printf hoặc đường dẫn file. Mọi thứ khác là phép tính
 * PowerShell (math.ts), mà chuỗi của nó là nhãn: một số liệu gõ trong đó (`"ROE % = 25.7"`, `"P/E: 12.4"`)
 * sẽ quay lại thành output của lệnh, nên nó được kiểm tra như một toán hạng.
 */
const FORMATS_AND_PATHS = /^\s*(?:awk|python3?|py|cat)\b/
/** Vị trí của một giá trị trong định dạng -f (`{5:N2}`, `{12:N0}`): là vị trí, không phải số liệu. */
const FORMAT_ITEM = /\{\d{1,2}(?::[A-Za-z]\d{0,2})?\}/g

/** Các con số được gõ vào một lệnh tính toán, kèm số chữ số thập phân mà chúng được viết. */
export function operandsOf(command: string): { text: string; value: number; decimals: number }[] {
  // Định dạng printf không phải toán hạng ("%.2f"); văn bản khác trong dấu nháy có thể là code (python -c "…").
  const bare = FORMATS_AND_PATHS.test(command) ? command.replace(PATH_STRING, '""').replace(/"[^"]*%[^"]*"/g, '""') : command.replace(FORMAT_ITEM, "")
  const code = bare
    .replace(ROUND_DIGITS, "$1)")
    .replace(INDEX, "$1")
    .replace(SLICE, "")
  return [...code.matchAll(LITERAL)].map((m) => {
    const text = m[0]
    const mantissa = text.split(/[eE]/)[0]!
    return { text, value: Number(text), decimals: mantissa.includes(".") ? mantissa.length - mantissa.indexOf(".") - 1 : 0 }
  })
}

/** Một toán hạng có trong `known`: số thập phân có thể là nguồn đã làm tròn như khi gõ; số nguyên phải đúng là chính con số đó. */
export function operandTraces(operand: { value: number; decimals: number }, known: Set<number>) {
  if (isConstant(operand.value)) return true
  const near = operand.decimals > 0 ? 0.5 * 10 ** -operand.decimals + 1e-9 : 1e-9
  return valueTracesTo(operand.value, near, known, OPERAND_SCALES)
}

/** Dòng đầu tiên của chính shell (`[mã thoát 0 · 0.2s · /w]`): mã thoát, số giây, chữ số trong thư mục không phải dữ liệu. */
export const withoutShellStatus = (text: string) => text.replace(/^\[[^\n]*\]\n?/, "")

/** Văn bản của một tool result đúng như model đã đọc. */
function outputText(output: unknown): string {
  if (typeof output === "string") return output
  if (!output || typeof output !== "object") return ""
  const { value } = output as { value?: unknown }
  if (typeof value === "string") return value
  if (value !== undefined) return JSON.stringify(value)
  const inner = (output as { output?: unknown }).output
  return typeof inner === "string" ? inner : ""
}

const textOf = (message: ModelMessage) =>
  typeof message.content === "string" ? message.content : message.content.flatMap((p) => (p.type === "text" ? [p.text] : [])).join("\n")

/**
 * Các toán hạng của những lệnh tính toán trong bước assistant cuối cùng đã chạy mà không có trong bất cứ thứ gì
 * model đã đọc trước đó: các message trước bước đó, và `sources` (những gì người dùng đưa cho
 * harness bên ngoài các message: hồ sơ nhà đầu tư, các ràng buộc, chỉ mục memory; không phải
 * toàn bộ system prompt, vì các ví dụ trong đó có số riêng của chúng). `isArithmetic` cho biết lệnh shell nào được tính (theo
 * ngữ pháp của shell đã chạy chúng). Tối đa `max`, mỗi cái một lần.
 */
export function untracedOperands(messages: readonly ModelMessage[], isArithmetic: (command: string) => boolean, sources = "", max = 5): string[] {
  const at = messages.findLastIndex((m) => m.role === "assistant")
  if (at < 0) return []
  const step = messages[at]!
  if (typeof step.content === "string") return []
  const calls = step.content.flatMap((p) => (p.type === "tool-call" && p.toolName === "shell" ? [p] : []))
  if (calls.length === 0) return []
  // Những gì người dùng nói với harness nằm bên ngoài các message (hồ sơ, ràng buộc, chỉ mục
  // memory). Nơi gọi truyền chúng vào.
  const known = sourceNumbers(sources)
  for (const message of messages.slice(0, at)) {
    // Số liệu của câu trả lời trước cũng được tính: câu hỏi tiếp theo có thể tính toán trên chúng.
    if (message.role === "user" || message.role === "system" || message.role === "assistant") for (const n of sourceNumbers(textOf(message))) known.add(n)
    if (message.role !== "tool") continue
    for (const part of message.content) {
      if (part.type !== "tool-result") continue
      const text = outputText(part.output)
      for (const n of sourceNumbers(part.toolName === "shell" ? withoutShellStatus(text) : text)) known.add(n)
    }
  }
  const results = messages.slice(at + 1).filter((m) => m.role === "tool")
  const ran = (id: string) =>
    results.some((m) => typeof m.content !== "string" && m.content.some((p) => p.type === "tool-result" && p.toolCallId === id && /^\[(?:exit code|mã thoát) 0 /.test(outputText(p.output))))
  const out: string[] = []
  for (const call of calls) {
    const command = (call.input as { command?: unknown } | undefined)?.command
    if (typeof command !== "string" || !isArithmetic(command) || !ran(call.toolCallId)) continue
    for (const operand of operandsOf(command)) {
      if (out.length >= max) return out
      if (!out.includes(operand.text) && !operandTraces(operand, known)) out.push(operand.text)
    }
  }
  return out
}

/** Ghi chú một bước sau lệnh như vậy: lệnh đã chạy, model tự quyết định. */
export function operandNote(values: readonly string[]): string {
  return `<nhac_nho>\nThe number(s) ${values.join(", ")} in the last calculation do not appear in the data so far (the question, tool results, earlier command output). If they were copied, check them against the source and rerun the command before using the result; if they are constants or values you chose, ignore this note.\n</nhac_nho>`
}

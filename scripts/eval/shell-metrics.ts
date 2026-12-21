import { sourceNumbers } from "../../src/core/loop/figures"
import { isConstant, operandsOf, operandTraces, withoutShellStatus } from "../../src/core/loop/operands"
import type { Attempt, Trace } from "./read-trace"
import { RAN, SHELL_ROUTES, SHELL_TOOL, type ShellRoute } from "./shell-route"

/**
 * Các phép tính số học của model đã đi qua `shell` thế nào trong một trace: các con số mà issue #268 yêu cầu
 * trước khi một thay đổi cho tool được merge. Đọc offline từ trace; không cần model, không key.
 */
export interface ShellMetrics {
  /** Các câu hỏi đã được trả lời (các lần chạy bị cắt bị loại ra). */
  attempts: number
  commands: number
  routes: Record<ShellRoute, number>
  /** Các lần thử có gọi shell, những lần có ít nhất một lệnh đã chạy, và những lần không lệnh nào chạy. */
  attempts_with_shell: number
  attempts_with_run: number
  attempts_all_refused: number
  /** Các câu trả lời có ghi "tự tính": model đã tự nhẩm phép tính trong đầu. */
  self_computed: number
  requests_per_attempt: number
  /** Thời gian chạy của các lệnh đã chạy, lấy từ dòng đầu tiên của chính tool. */
  exec_ms: { n: number; mean: number; p50: number; max: number }
  operands: { total: number; traced: number; untraced: Untraced[] }
}

export interface Untraced {
  q: string
  rep: number
  value: string
  command: string
}

/** Tự viết phép tính (prompts/tools.md bảo nó phải nói rõ điều đó). */
const SELF_COMPUTED = /tự tính/iu

/** Các con số được gõ vào một lệnh số học (src/core/loop/operands.ts). */
export { operandsOf } from "../../src/core/loop/operands"

const commandOf = (input: unknown) => (input && typeof input === "object" && typeof (input as { command?: unknown }).command === "string" ? (input as { command: string }).command : "")

function attemptOperands(attempt: Attempt) {
  // Những gì model đã đọc khi nó viết mỗi lệnh: câu hỏi, rồi mọi result trước đó
  // (kể cả result của shell, để một giá trị trung gian được mang sang lệnh tiếp theo cũng truy được).
  const known = sourceNumbers(attempt.question.question)
  const inputs = new Map<string, string>()
  let total = 0
  let traced = 0
  const untraced: Untraced[] = []
  for (const event of attempt.timeline) {
    if (event.type === "tool_call") {
      if (event.tool === SHELL_TOOL) inputs.set(event.call_id, commandOf(event.input))
      continue
    }
    const command = inputs.get(event.call_id)
    // Chỉ các lệnh chắc chắn là số học: lệnh đã chạy như vậy, hoặc bị từ chối như vậy.
    if (command !== undefined && (event.shell?.route === "math" || event.shell?.route === "near-miss")) {
      for (const operand of operandsOf(command)) {
        if (isConstant(operand.value)) continue
        total++
        // Kiểm tra riêng của loop (loop/operands.ts): một số thập phân có thể là số nguồn được làm tròn như khi gõ, một
        // số nguyên phải là chính con số đó, theo một thang đơn vị hoặc là phần trăm được gõ dưới dạng phân số.
        if (operandTraces(operand, known)) traced++
        else untraced.push({ q: attempt.q, rep: attempt.rep, value: operand.text, command })
      }
    }
    // Chỉ dữ liệu model đã đọc: không phải lời từ chối hay text lỗi, và không phải dòng trạng thái của chính shell
    // (exit code, số giây, các chữ số của đường dẫn thư mục).
    if (!event.ok || (event.shell && !RAN.has(event.shell.route))) continue
    const data = event.shell ? withoutShellStatus(event.visible) : event.visible
    for (const n of sourceNumbers(data)) known.add(n)
  }
  return { total, traced, untraced }
}

export function shellMetrics(trace: Trace): ShellMetrics {
  const routes = Object.fromEntries(SHELL_ROUTES.map((r) => [r, 0])) as Record<ShellRoute, number>
  const answered = trace.attempts.filter((a) => a.answer && a.answer.abort !== "cap")
  const times: number[] = []
  const operands = { total: 0, traced: 0, untraced: [] as Untraced[] }
  let withShell = 0
  let withRun = 0
  let selfComputed = 0
  let requests = 0
  for (const attempt of answered) {
    const shell = attempt.results.flatMap((r) => (r.shell ? [r.shell] : []))
    for (const call of shell) {
      routes[call.route]++
      if (call.exec_ms !== undefined) times.push(call.exec_ms)
    }
    if (shell.length > 0) withShell++
    if (shell.some((call) => RAN.has(call.route))) withRun++
    if (SELF_COMPUTED.test(attempt.answer!.text)) selfComputed++
    requests += attempt.answer!.requests ?? attempt.answer!.model_steps
    const found = attemptOperands(attempt)
    operands.total += found.total
    operands.traced += found.traced
    operands.untraced.push(...found.untraced)
  }
  times.sort((a, b) => a - b)
  return {
    attempts: answered.length,
    commands: Object.values(routes).reduce((a, b) => a + b, 0),
    routes,
    attempts_with_shell: withShell,
    attempts_with_run: withRun,
    attempts_all_refused: withShell - withRun,
    self_computed: selfComputed,
    requests_per_attempt: answered.length ? requests / answered.length : 0,
    exec_ms: {
      n: times.length,
      mean: times.length ? times.reduce((a, b) => a + b, 0) / times.length : 0,
      p50: times[Math.floor((times.length - 1) / 2)] ?? 0,
      max: times.at(-1) ?? 0,
    },
    operands,
  }
}

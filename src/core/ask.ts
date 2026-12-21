/**
 * Câu hỏi từ model gửi tới người dùng (tool `ask_user`), mô phỏng AskUserQuestion của Claude Code,
 * question tool của opencode và request_user_input của Codex: vài câu hỏi trắc nghiệm,
 * được trả lời trong một prompt thay chỗ ô nhập liệu.
 *
 * Cùng dạng với PermissionGate: mỗi lúc chỉ hiện một request, hủy lượt sẽ hủy những gì
 * đang chờ, và khi không gắn UI thì model được báo hãy hỏi bằng văn bản thường.
 */

export interface AskOption {
  label: string
  description?: string
}

export interface AskQuestion {
  /** Nhãn chip ngắn (≤ 12 ký tự), ví dụ "Khung thời gian". */
  header: string
  question: string
  options: AskOption[]
  multiSelect?: boolean
}

export interface AskRequest {
  id: number
  /** Tool call mà câu hỏi này thuộc về, để transcript có thể hiện "đang chờ bạn". */
  callId?: string
  questions: AskQuestion[]
}

export type AskResult =
  | { answered: true; answers: Record<string, string> }
  | { answered: false; reason: "declined" | "cancelled" | "headless" }

interface Pending {
  request: AskRequest
  resolve: (r: AskResult) => void
  cleanup: () => void
}

export class AskBroker {
  private queue: Pending[] = []
  private listeners = new Set<(head: AskRequest | undefined) => void>()
  private nextId = 1
  /** Do TUI gán. Không có nó thì model được báo hãy hỏi bằng văn bản thường. */
  interactive = false
  /** Câu trả lời của người dùng khi chúng đến (bộ phân loại auto mode coi chúng là lời của người dùng). */
  onAnswered?: (questions: AskQuestion[], answers: Record<string, string>) => void

  head(): AskRequest | undefined {
    return this.queue[0]?.request
  }

  onChange(listener: (head: AskRequest | undefined) => void) {
    this.listeners.add(listener)
    return () => this.listeners.delete(listener)
  }

  private emit() {
    const head = this.head()
    for (const listener of this.listeners) listener(head)
  }

  ask(questions: AskQuestion[], signal: AbortSignal, callId?: string): Promise<AskResult> {
    if (!this.interactive) return Promise.resolve({ answered: false, reason: "headless" })
    if (signal.aborted) return Promise.resolve({ answered: false, reason: "cancelled" })
    return new Promise<AskResult>((resolve) => {
      const request: AskRequest = { id: this.nextId++, callId, questions }
      const onAbort = () => {
        this.queue = this.queue.filter((p) => p.request.id !== request.id)
        resolve({ answered: false, reason: "cancelled" })
        this.emit()
      }
      signal.addEventListener("abort", onAbort, { once: true })
      this.queue.push({ request, resolve, cleanup: () => signal.removeEventListener("abort", onAbort) })
      if (this.queue.length === 1) this.emit()
    })
  }

  /** Câu trả lời của người dùng (nội dung câu hỏi → câu trả lời), hoặc undefined khi họ từ chối. */
  respond(id: number, answers: Record<string, string> | undefined) {
    const index = this.queue.findIndex((p) => p.request.id === id)
    if (index < 0) return
    const [pending] = this.queue.splice(index, 1)
    pending!.cleanup()
    if (answers) this.onAnswered?.(pending!.request.questions, answers)
    pending!.resolve(answers ? { answered: true, answers } : { answered: false, reason: "declined" })
    this.emit()
  }

  cancelAll() {
    for (const p of this.queue) {
      p.cleanup()
      p.resolve({ answered: false, reason: "cancelled" })
    }
    this.queue = []
    this.emit()
  }
}

/** Những gì model đọc lại. */
export function formatAskResult(result: AskResult) {
  if (result.answered) {
    // Chuỗi JSON, để câu trả lời gõ vào có chứa " không thể làm hỏng định dạng.
    const pairs = Object.entries(result.answers).map(([q, a]) => `${JSON.stringify(q)}=${JSON.stringify(a)}`)
    return `The user answered: ${pairs.join(", ")}. Carry on based on these answers.`
  }
  if (result.reason === "headless") {
    return "There is no interface to ask the user with choices. Ask one short question in your answer, then stop."
  }
  if (result.reason === "cancelled") return "The question was cancelled."
  return "The user skipped the questions. Pick the most reasonable option yourself, state the assumption at the start of the answer and carry on; if you really cannot continue without an answer, say what information you need and stop."
}

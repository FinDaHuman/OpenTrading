import type { ModelMessage } from "ai"
import { z } from "zod"
import { compactCarry, isCompactMarker } from "../compact-marker"

export const TODO_WRITE = "todo_write"
/**
 * Những từ đầu tiên của mọi kết quả todo_write thành công; TUI dựa vào nó để hiển thị bản tóm tắt một dòng.
 * Kết quả được đọc như một chỉ dẫn, không phải văn xuôi mà câu trả lời có thể dùng lại: câu cũ "Đã cập nhật
 * việc cần làm: 1/3 xong" từng bị chép vào câu trả lời, rồi trở thành cả một câu trả lời (29/10).
 */
export const TODO_PREFIX = "[todo_write] Saved"
/** Prefix từ 29/10 tới 16/11/2026 (văn bản tool tiếng Việt), vẫn còn trong các session đã lưu. */
export const VI_TODO_PREFIX = "[todo_write] Đã lưu"
/** Prefix trước 29/10, vẫn còn trong các session đã lưu. */
export const LEGACY_TODO_PREFIX = "Đã cập nhật việc cần làm"
/**
 * Được đặt trên message assistant cuối cùng của lượt khi model đã trả lời nhưng để mở các mục của một danh sách
 * mà nó đã động tới trong lượt đó (retireLeftTodos). Harness cho danh sách nghỉ — không còn được nhắc lại
 * hay ghim, nên câu hỏi tiếp theo không bị trả lời theo một checklist cũ — nhưng không bao giờ
 * đánh dấu một mục là xong thay cho model: các mục được ghi lại là chưa xác nhận, đúng như trạng thái của chúng.
 * Provider bỏ qua một namespace mà nó không sở hữu, nên model không bao giờ thấy nó (test/harness-marks.test.ts).
 */
export const HARNESS_OPTIONS = "opentrading"
export type HarnessMarks = { retiredTodos?: Todo[] }
export const MAX_TODOS = 20

export const TodoStatus = z.enum(["pending", "in_progress", "completed", "cancelled"])
export type TodoStatus = z.infer<typeof TodoStatus>

export const Todo = z.object({
  content: z.string().trim().min(1).max(200).describe("The task as a short imperative, in Vietnamese, e.g.: Lấy BCTC 4 quý gần nhất của FPT"),
  status: TodoStatus.describe("pending: not started · in_progress: in progress (at most 1) · completed: done · cancelled: dropped"),
})
export type Todo = z.infer<typeof Todo>

export const TodoWriteInput = z.object({
  todos: z.array(Todo).max(MAX_TODOS).describe("The whole list; a new list replaces the old one"),
})
export type TodoWriteInput = z.infer<typeof TodoWriteInput>

/** Các luật mà schema không diễn đạt được; mỗi message nói cho model cách sửa lần gọi. */
export function todoProblems(todos: readonly Todo[]): string[] {
  const problems: string[] = []
  const running = todos.filter((t) => t.status === "in_progress").length
  if (running > 1) problems.push(`${running} tasks are in_progress; keep one in progress and the others pending.`)
  const seen = new Set<string>()
  for (const t of todos) {
    const key = t.content.trim().toLowerCase()
    if (seen.has(key)) problems.push(`Duplicate task: "${t.content}". List each task once.`)
    seen.add(key)
  }
  return problems
}

const MARK: Record<TodoStatus, string> = { completed: "[x]", in_progress: "[>]", pending: "[ ]", cancelled: "[-]" }

export const todoMark = (status: TodoStatus) => MARK[status]

export const renderTodos = (todos: readonly Todo[]) => todos.map((t) => `${MARK[t.status]} ${t.content}`).join("\n")

/** Số mục đã xong trên số mục còn trong phạm vi (các mục đã hủy không tính). */
export function todoProgress(todos: readonly Todo[]) {
  const scope = todos.filter((t) => t.status !== "cancelled")
  return { done: scope.filter((t) => t.status === "completed").length, total: scope.length }
}

export const hasOpenTodos = (todos: readonly Todo[]) => todos.some((t) => t.status === "pending" || t.status === "in_progress")

type Part = { type: string; toolCallId?: string; toolName?: string; input?: unknown; output?: { type?: string } }

/**
 * Một danh sách mà model không động tới sau ngần ấy lượt người dùng thuộc về một câu hỏi trước đó:
 * nó không còn được nhắc lại hay ghim, nên không thể kéo một câu hỏi mới quay về việc cũ.
 */
export const TODO_STALE_TURNS = 2

/**
 * Danh sách todo tính tới lần gọi todo_write thành công cuối cùng trong lịch sử, hoặc [] khi nó
 * đã cũ. Chỉ suy ra từ lịch sử (giống loadedTools), nên nó tồn tại qua --resume và được làm rỗng
 * bằng /new.
 */
export function currentTodos(messages: readonly ModelMessage[]): Todo[] {
  const calls = new Map<string, unknown>()
  let current: Todo[] = []
  let userTurnsSince = 0
  for (const message of messages) {
    if (message.role === "user") userTurnsSince++
    if (message.role === "assistant" && harnessMarks(message).retiredTodos) current = []
    // Danh sách có hiệu lực khi lịch sử được compact (các lần gọi todo_write của nó đã được tóm tắt).
    if (isCompactMarker(message)) {
      const carried = z.array(Todo).safeParse(compactCarry(message).todos)
      if (carried.success) {
        current = carried.data
        userTurnsSince = 0
      }
    }
    if (typeof message.content === "string") continue
    for (const part of message.content as Part[]) {
      if (part.type === "tool-call" && part.toolName === TODO_WRITE && part.toolCallId) calls.set(part.toolCallId, part.input)
      if (part.type === "tool-result" && part.toolName === TODO_WRITE && part.toolCallId) {
        const failed = part.output?.type === "error-text" || part.output?.type === "error-json"
        const parsed = TodoWriteInput.safeParse(calls.get(part.toolCallId))
        if (!failed && parsed.success) {
          current = parsed.data.todos
          userTurnsSince = 0
        }
      }
    }
  }
  return userTurnsSince >= TODO_STALE_TURNS ? [] : current
}

/** Các dấu riêng của harness trên một message (không bao giờ gửi tới model của provider). */
export function harnessMarks(message: ModelMessage): HarnessMarks {
  const marks = (message.providerOptions as Record<string, unknown> | undefined)?.[HARNESS_OPTIONS]
  return marks && typeof marks === "object" ? (marks as HarnessMarks) : {}
}

/** Các message của lượt này có chứa một todo_write thành công không (model đã động tới danh sách của nó). */
export function touchedTodos(messages: readonly ModelMessage[]): boolean {
  return messages.some(
    (m) =>
      m.role === "tool" &&
      typeof m.content !== "string" &&
      (m.content as Part[]).some((p) => p.type === "tool-result" && p.toolName === TODO_WRITE && p.output?.type !== "error-text" && p.output?.type !== "error-json"),
  )
}

/**
 * Các message của lượt với danh sách đã cho nghỉ khi model trả lời nhưng để mở các mục trong một
 * danh sách mà nó đã động tới trong lượt này; `left` là những gì nó để lại (chưa xác nhận, chưa xong). Các danh sách
 * không được động tới từ các lượt trước được để nguyên (TODO_STALE_TURNS cho chúng nghỉ).
 */
export function retireLeftTodos(history: readonly ModelMessage[], turn: ModelMessage[]): { messages: ModelMessage[]; left: Todo[] } {
  if (!touchedTodos(turn)) return { messages: turn, left: [] }
  const left = currentTodos([...history, ...turn]).filter((t) => t.status === "pending" || t.status === "in_progress")
  const index = turn.findLastIndex((m) => m.role === "assistant")
  if (left.length === 0 || index < 0) return { messages: turn, left: [] }
  const last = turn[index]!
  const marked = { ...last, providerOptions: { ...last.providerOptions, [HARNESS_OPTIONS]: { retiredTodos: left } } } as ModelMessage
  return { messages: [...turn.slice(0, index), marked, ...turn.slice(index + 1)], left }
}

/** Những gì người dùng được báo về một danh sách đã cho nghỉ: các mục vẫn chưa xác nhận, không bao giờ là xong. */
export function retiredNote(left: readonly Todo[]): string {
  const items = left.map((t) => `${MARK[t.status]} ${t.content}`).join("; ")
  return `Model trả lời nhưng chưa đóng ${left.length} việc trong danh sách: ${items}. Đã gỡ danh sách; các việc này CHƯA được xác nhận là xong.`
}

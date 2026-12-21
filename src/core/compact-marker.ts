import type { ModelMessage } from "ai"
import { REMINDER_TAG } from "./reminder-tag"
import { LOADED_PREFIX, loadedPrefixOf } from "./tools/search"

/**
 * Tin nhắn người dùng mở đầu một lịch sử đã được nén. Ngoài việc báo cho model điều đã xảy ra,
 * nó mang theo những gì harness suy ra từ lịch sử — các deferred tool đã nạp, các skill đã nạp,
 * danh sách todo đang mở — vì các tin nhắn sinh ra chúng đã bị tóm tắt mất.
 * Không import module core nào khác: loaded.ts và todos.ts đọc nó.
 */

export const COMPACT_TAG = "tom_tat_hoi_thoai"
const TODOS_TAG = "viec_can_lam_luu"
const SKILLS_PREFIX = "Skills loaded: "
/** Dòng dùng trước 16/11/2026 (tiếng Việt), vẫn còn trong các session đã lưu. */
const VI_SKILLS_PREFIX = "Skill đã nạp: "

const COMPACT_HEADER =
  "The start of the conversation was compressed into the summary in the next message; the messages after it came later. For the first question or earlier answers, consult the summary before the later messages. Figures in the summary keep their source and time. Omitted details: read them with read_result if the summary has an id; call the tool again for newer figures."

interface CarriedTodo {
  content: string
  status: "pending" | "in_progress" | "completed" | "cancelled"
}

const markerText = (m: ModelMessage) =>
  m.role !== "user" ? "" : typeof m.content === "string" ? m.content : m.content.map((p) => (p.type === "text" ? p.text : "")).join("\n")

export const isCompactMarker = (m: ModelMessage) => m.role === "user" && markerText(m).includes(`<${COMPACT_TAG}>`)

/** Những gì harness đã ghi vào một compact marker. */
export function compactCarry(m: ModelMessage): { tools: string[]; skills: string[]; todos?: unknown } {
  const text = markerText(m)
  const skillLine = text.split("\n").find((l) => l.startsWith(SKILLS_PREFIX) || l.startsWith(VI_SKILLS_PREFIX))
  const skills = skillLine
    ? skillLine
        .slice((skillLine.startsWith(SKILLS_PREFIX) ? SKILLS_PREFIX : VI_SKILLS_PREFIX).length)
        .split(" — ")[0]!
        .split(",")
        .map((s) => s.trim())
        .filter(Boolean)
    : []
  const line = text.split("\n").find((l) => loadedPrefixOf(l))
  const tools = line
    ? line
        .slice(loadedPrefixOf(line)!.length)
        .split(",")
        .map((s) => s.trim())
        .filter(Boolean)
    : []
  const json = new RegExp(`<${TODOS_TAG}>([\\s\\S]*?)</${TODOS_TAG}>`).exec(text)?.[1]
  let todos: unknown
  if (json) {
    try {
      todos = JSON.parse(json)
    } catch {
      todos = undefined
    }
  }
  return { tools, skills, todos }
}

export function compactPair(summary: string, carry: { tools: string[]; skills: string[]; todos: CarriedTodo[] }): ModelMessage[] {
  const lines = [`<${REMINDER_TAG}>`, `<${COMPACT_TAG}>`, COMPACT_HEADER]
  if (carry.tools.length > 0) lines.push(`${LOADED_PREFIX}${carry.tools.join(", ")}`)
  if (carry.skills.length > 0) lines.push(`${SKILLS_PREFIX}${carry.skills.join(", ")} — call load_skill again if you need the detailed guide.`)
  if (carry.todos.length > 0) lines.push(`<${TODOS_TAG}>${JSON.stringify(carry.todos)}</${TODOS_TAG}>`)
  lines.push(`</${COMPACT_TAG}>`, `</${REMINDER_TAG}>`)
  return [
    { role: "user", content: lines.join("\n") },
    { role: "assistant", content: summary.trim() },
  ]
}

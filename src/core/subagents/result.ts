import type { ModelMessage } from "ai"
import type { AgentStatus, SubagentResult } from "./types"

export const META_TAG = "subagent_meta"

const STATUS_TEXT: Record<AgentStatus, string> = {
  queued: "queued",
  running: "running",
  completed: "done",
  failed: "failed",
  stopped: "stopped",
}

/** 18234 → "18.234" (dấu phân cách hàng nghìn kiểu Việt Nam). */
export const groupDigits = (n: number) => String(Math.round(n)).replace(/\B(?=(\d{3})+(?!\d))/g, ".")

/** Số token gọn cho UI: 850, 12,3k, 123k. */
export function fmtTokens(n: number) {
  if (n < 1000) return String(Math.round(n))
  if (n < 100_000) return `${(n / 1000).toFixed(1).replace(/\.0$/, "").replace(".", ",")}k`
  if (n < 999_500) return `${Math.round(n / 1000)}k`
  return `${(n / 1_000_000).toFixed(1).replace(/\.0$/, "").replace(".", ",")}M`
}

export const fmtSeconds = (ms: number) => (ms < 60_000 ? `${Math.max(0, Math.round(ms / 1000))}s` : `${Math.floor(ms / 60_000)}m${Math.round((ms % 60_000) / 1000)}s`)

/** Văn bản của message assistant cuối cùng có nội dung (báo cáo của subagent). */
export function lastAssistantText(messages: readonly ModelMessage[]): string {
  for (let i = messages.length - 1; i >= 0; i--) {
    const m = messages[i]!
    if (m.role !== "assistant") continue
    const text =
      typeof m.content === "string"
        ? m.content
        : m.content
            .filter((p): p is { type: "text"; text: string } => p.type === "text")
            .map((p) => p.text)
            .join("\n")
    if (text.trim()) return text.trim()
  }
  return ""
}

export interface Trailer {
  agentId: string
  type: string
  status: string
  tools: number
  tokens: number
  seconds: number
}

/**
 * Những gì model cha đọc: báo cáo, rồi một khối metadata (Claude Code nối thêm
 * agentId, total_tokens, tool_uses, duration_ms). Khối này nằm ở cuối để việc cắt bớt output
 * (đầu + cuối) vẫn giữ được nó.
 */
export function formatResult(agent: { id: string; type: string }, result: SubagentResult): string {
  const tokens = result.usage.input + result.usage.output
  const body =
    result.status === "failed"
      ? `⚠ The subagent failed partway: ${result.error ?? "unknown"}. The result below may be incomplete.\n\n${result.text}`
      : result.status === "stopped"
        ? `(The subagent was stopped${result.error ? `: ${result.error}` : ""}; the result below may be incomplete.)\n\n${result.text}`
        : result.text || "(The subagent gave no answer. Summarise from the data you have.)"
  const meta = [
    `agent_id: ${agent.id} · type: ${agent.type} · status: ${STATUS_TEXT[result.status]}`,
    `${result.toolCount} tool · ${groupDigits(tokens)} token · ${Math.round(result.durationMs / 1000)}s`,
    "The user does not see this result: present the points that matter (keeping sources).",
  ]
  return `${body}\n\n<${META_TAG}>\n${meta.join("\n")}\n</${META_TAG}>`
}

/** Khối metadata của một kết quả đã lưu (resume), hoặc undefined với output cũ hoặc lạ. */
export function parseTrailer(output: string | undefined): Trailer | undefined {
  if (!output) return undefined
  const m = new RegExp(
    `<${META_TAG}>\\nagent_id: (\\S+) · (?:type|loại): (\\S+) · (?:status|trạng thái): ([^\\n]+)\\n(\\d+) tool · ([\\d.]+) token · (\\d+)s`,
  ).exec(output)
  if (!m) return undefined
  return {
    agentId: m[1]!,
    type: m[2]!,
    status: m[3]!,
    tools: Number(m[4]),
    tokens: Number(m[5]!.replace(/\./g, "")),
    seconds: Number(m[6]),
  }
}

/** Báo cáo không kèm khối metadata (thứ ctrl+o hiển thị là "Kết quả"). */
export const stripTrailer = (output: string) => output.replace(new RegExp(`\\n*<${META_TAG}>[\\s\\S]*</${META_TAG}>\\s*$`), "")

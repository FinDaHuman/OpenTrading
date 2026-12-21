import { groupDigits } from "../subagents/result"
import { cleanText } from "./sanitize"
import type { DeskRunStatus, DeskRunView } from "./types"

/**
 * Một lần chạy desk đã xong đến với agent chính dưới dạng MỘT tin nhắn vai user, giống
 * <thong_bao_subagent> của subagent chạy nền. Các agent của nó không bao giờ thông báo từng cái một.
 */
export const DESK_TAG = "thong_bao_desk"

/** Lý do một lần chạy kết thúc sớm, dùng cho log và thông báo của nó. */
export const CUT_TEXT: Record<NonNullable<DeskRunView["cut"]>, string> = {
  quota: "The model's daily quota is exhausted: no new agents run.",
  agents: "The run hit its agent cap (desk.maxAgents).",
  requests: "The run hit its request cap (desk.maxRequests).",
  rate: "The model kept reporting rate limits (429): the run stopped; continue later with /desk resume.",
  stop: "The run was stopped.",
}

/** Khối kết quả bị giới hạn độ dài để một lần chạy không thể làm tràn context chính. */
export const MAX_RESULT_CHARS = 20_000

const STATUS: Record<DeskRunStatus, string> = {
  running: "running",
  paused: "paused",
  done: "done",
  partial: "partly done",
  failed: "failed",
  stopped: "stopped",
}

export const DESK_NOTE =
  "This is the harness's automatic notice that an ultradesk run finished, not the user's words. The user has not seen the result: present it to them, keeping data sources and times, and say clearly which parts are unverified or cut."

/** Giữ lại cho các session được lưu trước đợt chuyển văn bản runtime sang tiếng Anh. */
const LEGACY_DESK_NOTE =
  "Đây là thông báo tự động của harness khi một run ultradesk kết thúc, không phải lời người dùng. Người dùng chưa thấy kết quả: trình bày cho họ, giữ nguồn và thời điểm dữ liệu, và nói rõ phần chưa kiểm chứng hoặc bị cắt."

function resultText(view: DeskRunView) {
  if (view.result === undefined) return view.error ? `Error: ${view.error}` : "(no result)"
  const raw = typeof view.result === "string" ? view.result : JSON.stringify(view.result, null, 2)
  const text = cleanText(raw)
  return text.length > MAX_RESULT_CHARS ? `${text.slice(0, MAX_RESULT_CHARS)}\n… (${groupDigits(text.length - MAX_RESULT_CHARS)} characters cut)` : text
}

/** Một thông báo desk đã lưu, dùng cho các dòng transcript khi resume (splitNotices trong subagents/notification.ts). */
export const DESK_NOTICE_PATTERN = new RegExp(
  `<${DESK_TAG}>\\nrun_id: (\\S+) · playbook: (\\S+) · (?:size|quy mô): \\S+ · (?:status|trạng thái): ([^\\n]+)\\n[\\s\\S]*?\\n([^\\n]*)\\n</${DESK_TAG}>(?:\\n${escape(DESK_NOTE)}|\\n${escape(LEGACY_DESK_NOTE)})?`,
  "g",
)

function escape(text: string) {
  return text.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")
}

/** Độ dài tối đa của danh sách các agent đã trả lời khi thiếu một số nguồn. */
const MAX_GAPS_CHARS = 1000

/**
 * Các agent đã trả lời nhưng tool của chúng thất bại với một số nguồn (#325). Một câu trả lời có kiểu trông
 * đầy đủ dù thiếu gì đi nữa, nên thông báo nêu rõ các chỗ thiếu để agent chính nói ra.
 */
function gapsText(view: DeskRunView) {
  const gapped = view.agents.filter((a) => (a.status === "done" || a.status === "cached") && a.dataGaps?.length)
  if (gapped.length === 0) return undefined
  let list = gapped.map((a) => `${a.label} (${a.dataGaps!.join(", ")})`).join("; ")
  if (list.length > MAX_GAPS_CHARS) list = `${list.slice(0, MAX_GAPS_CHARS)}… (${gapped.length} agents in all)`
  return `Missing data: ${gapped.length} agents answered without some sources because those tools failed, so the parts built on them are incomplete — say so, do not fill them in: ${list}.`
}

export function deskNotification(view: DeskRunView): string {
  const c = view.counters
  const failed = view.agents.filter((a) => a.status === "failed").length
  const skipped = view.agents.filter((a) => a.status === "skipped").length
  const seconds = Math.round(((view.endedAt ?? Date.now()) - view.createdAt) / 1000)
  const lines = [
    `<${DESK_TAG}>`,
    `run_id: ${view.id} · playbook: ${view.playbook} · size: ${view.size} · status: ${STATUS[view.status]}`,
  ]
  if (view.cut && view.cut !== "stop") lines.push(`Cut short: ${CUT_TEXT[view.cut]} Continue: /desk resume ${view.id}`)
  if (failed + skipped > 0) lines.push(`${failed} agents failed, ${skipped} agents did not run (their results are "unverified", not "wrong").`)
  const gaps = gapsText(view)
  if (gaps) lines.push(gaps)
  lines.push(`<ket_qua>\n${resultText(view)}\n</ket_qua>`)
  lines.push(`${c.agents} agents (${c.cached} reused from the journal) · ${groupDigits(c.requests)} request · ${groupDigits(c.input + c.output)} token · ${seconds}s`)
  lines.push(`</${DESK_TAG}>`)
  return lines.join("\n")
}

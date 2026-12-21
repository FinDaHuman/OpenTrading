import { DESK_NOTICE_PATTERN } from "../desk/notification"
import { groupDigits } from "./result"
import type { AgentStatus, SubagentView } from "./types"

/**
 * Kết quả của một subagent background đến agent chính dưới dạng một message vai trò user (<task-notification>
 * của Claude Code): được xếp hàng khi một câu trả lời đang chạy, gửi riêng khi rảnh, hoặc
 * đặt trước message tiếp theo của người dùng.
 */
export const NOTICE_TAG = "thong_bao_subagent"

const STATUS: Record<AgentStatus, string> = {
  queued: "queued",
  running: "running",
  completed: "done",
  failed: "failed",
  stopped: "stopped",
}

export const NOTE =
  "This is the harness's automatic notice that a background subagent finished, not the user's words. The user has not seen this result: if it relates to what they are asking, summarise it for them (keeping sources and times)."

/** Giữ lại cho các session được lưu trước đợt chuyển văn bản runtime sang tiếng Anh. */
const LEGACY_NOTE =
  "Đây là thông báo tự động của harness khi một subagent chạy nền kết thúc, không phải lời người dùng. Người dùng chưa thấy kết quả này: nếu liên quan tới việc họ đang hỏi thì tóm tắt cho họ (giữ nguồn và thời điểm)."

export function notificationText(view: SubagentView): string {
  const tokens = view.usage.input + view.usage.output
  const seconds = Math.round(((view.endedAt ?? Date.now()) - (view.startedAt ?? view.createdAt)) / 1000)
  const result = view.status === "completed" ? view.text || "(the subagent gave no answer)" : [view.error ? `Error: ${view.error}` : "", view.text].filter(Boolean).join("\n\n") || "(no result)"
  return [
    `<${NOTICE_TAG}>`,
    `agent_id: ${view.id} · type: ${view.type} · description: ${view.description} · status: ${STATUS[view.status]}`,
    `<ket_qua>\n${result}\n</ket_qua>`,
    `${view.toolCount} tool · ${groupDigits(tokens)} token · ${seconds}s`,
    `</${NOTICE_TAG}>`,
  ].join("\n")
}

/** Nhiều notification (và ghi chú một lần) gộp thành một message. */
export const noticesMessage = (texts: string[]) => `${texts.join("\n\n")}\n${NOTE}`

export interface ParsedNotice {
  agentId: string
  type: string
  description: string
  status: string
  stats: string
}

/**
 * Một message người dùng đã lưu, tách thành các notification và phần người dùng gõ (resume
 * hiển thị notification thành dòng riêng, không bao giờ thành văn bản "❯").
 */
export function splitNotices(text: string): { notices: ParsedNotice[]; rest: string } {
  const notices: ParsedNotice[] = []
  const pattern = new RegExp(`<${NOTICE_TAG}>\\nagent_id: (\\S+) · (?:type|loại): (\\S+) · (?:description|mô tả): (.*?) · (?:status|trạng thái): ([^\\n]+)\\n[\\s\\S]*?\\n([^\\n]*)\\n</${NOTICE_TAG}>`, "g")
  let rest = text.replace(pattern, (_m, agentId, type, description, status, stats) => {
    notices.push({ agentId, type, description, status, stats })
    return ""
  })
  // Các lần chạy desk thông báo theo cùng cách, mỗi lần chạy một khối (desk/notification.ts).
  rest = rest.replace(new RegExp(DESK_NOTICE_PATTERN.source, "g"), (_m, runId, playbook, status, stats) => {
    notices.push({ agentId: runId, type: "ultradesk", description: playbook, status, stats })
    return ""
  })
  if (notices.length > 0) rest = rest.replace(NOTE, "").replace(LEGACY_NOTE, "")
  return { notices, rest: rest.trim() }
}

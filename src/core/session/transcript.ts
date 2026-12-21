import type { ModelMessage } from "ai"
import { isCompactMarker } from "../compact-marker"
import { harnessMarks, retiredNote } from "../tools/todos"
import { toolErrorText } from "../tools/errors"
import { splitNotices, type ParsedNotice } from "../subagents/notification"
import { attachedFromTag, attachmentsOf, isAttachmentText, type AttachedFile } from "../mentions"

/**
 * Dựng lại một transcript trung lập với UI từ các message model đã lưu, để session được resume trông
 * giống như lúc được ghi: văn bản của người dùng (không có các khối reminder), văn bản của assistant, và một
 * mục cho mỗi tool call cùng kết quả của nó.
 */
export type TranscriptItem =
  /** `files`: những gì người dùng đã đính kèm bằng @, dựng lại từ các thẻ đính kèm. */
  | { kind: "user"; text: string; files?: AttachedFile[] }
  | { kind: "assistant"; text: string }
  | { kind: "tool"; callId: string; name: string; input: unknown; ok: boolean; output: string }
  /** Lịch sử đã được compaction tại đây; `text` là phần tóm tắt thay cho những gì có trước đó. */
  | { kind: "compact"; text: string }
  /** Kết quả của một subagent chạy nền đã được giao tại đây. */
  | ({ kind: "agent-notice" } & ParsedNotice)
  /** Những gì harness đã làm với lượt, được giữ trên các message của nó (todos.ts harnessMarks). */
  | { kind: "note"; text: string }

function outputText(output: unknown): { ok: boolean; text: string } {
  const o = output as { type?: string; value?: unknown }
  const text =
    typeof o?.value === "string"
      ? o.value
      : o?.type === "content" && Array.isArray(o.value)
        ? (o.value as { type: string; text?: string }[]).map((p) => (p.type === "text" ? p.text : "[ảnh]")).join("\n")
        : JSON.stringify(o?.value ?? output, null, 2)
  const ok = !String(o?.type ?? "").startsWith("error")
  // Các session được lưu trước khi lỗi được làm sạch mang các tiền tố "AI_…Error: Error: …" của SDK.
  return { ok, text: ok ? text : toolErrorText(text) }
}

export function transcriptFromMessages(messages: ModelMessage[]): TranscriptItem[] {
  const results = new Map<string, { ok: boolean; text: string }>()
  for (const m of messages) {
    if (m.role !== "tool") continue
    for (const p of m.content) if (p.type === "tool-result") results.set(p.toolCallId, outputText(p.output))
  }

  const items: TranscriptItem[] = []
  let summaryNext = false
  for (const m of messages) {
    if (isCompactMarker(m)) {
      summaryNext = true
      continue
    }
    if (summaryNext && m.role === "assistant") {
      summaryNext = false
      const text = typeof m.content === "string" ? m.content : m.content.map((p) => (p.type === "text" ? p.text : "")).join("")
      items.push({ kind: "compact", text })
      continue
    }
    summaryNext = false
    if (m.role === "user") {
      const text =
        typeof m.content === "string"
          ? m.content.trimStart().startsWith("<nhac_nho>")
            ? ""
            : m.content
          : m.content
              .filter((p) => p.type === "text" && !p.text.trimStart().startsWith("<nhac_nho>") && !isAttachmentText(p.text))
              .map((p) => (p as { text: string }).text)
              .join("\n")
      const files = attachmentsOf(m).flatMap((t) => attachedFromTag(t) ?? [])
      const { notices, rest } = splitNotices(text)
      for (const n of notices) items.push({ kind: "agent-notice", ...n })
      if (rest.trim()) items.push({ kind: "user", text: rest, ...(files.length > 0 ? { files } : {}) })
    } else if (m.role === "assistant") {
      if (typeof m.content === "string") {
        if (m.content.trim()) items.push({ kind: "assistant", text: m.content })
        const retired = harnessMarks(m).retiredTodos
        if (retired?.length) items.push({ kind: "note", text: retiredNote(retired) })
        continue
      }
      let text = ""
      for (const p of m.content) {
        if (p.type === "text") text += p.text
        else if (p.type === "tool-call") {
          if (text.trim()) items.push({ kind: "assistant", text })
          text = ""
          const result = results.get(p.toolCallId) ?? { ok: false, text: "(không có kết quả)" }
          items.push({ kind: "tool", callId: p.toolCallId, name: p.toolName, input: p.input, ok: result.ok, output: result.text })
        }
      }
      if (text.trim()) items.push({ kind: "assistant", text })
    }
    if (m.role === "assistant") {
      const retired = harnessMarks(m).retiredTodos
      if (retired?.length) items.push({ kind: "note", text: retiredNote(retired) })
    }
  }
  return items
}

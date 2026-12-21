import { z } from "zod"
import { listSessions, loadSession } from "../../session/store"
import { visibleUserText } from "../../agent"
import type { ModelMessage } from "ai"
import type { RedactionCheck } from "../../memory/redaction/check"
import { LOCAL_SOURCE, type ToolDef } from "../types"

const clip = (text: string, max: number) => {
  const flat = text.replace(/\s+/g, " ").trim()
  return flat.length > max ? flat.slice(0, max - 1) + "…" : flat
}

function assistantText(m: ModelMessage) {
  if (typeof m.content === "string") return m.content
  return m.content
    .map((p) => (p.type === "text" ? p.text : ""))
    .join("")
    .trim()
}

/** Mỗi câu hỏi của người dùng kèm đoạn văn bản cuối của assistant trước câu hỏi tiếp theo (phần kết luận). */
export function turnsOf(messages: ModelMessage[]) {
  const turns: { question: string; answer: string }[] = []
  for (const m of messages) {
    if (m.role === "user") {
      const q = visibleUserText(m)
      if (q) turns.push({ question: q, answer: "" })
    } else if (m.role === "assistant" && turns.length > 0) {
      const text = assistantText(m)
      if (text) turns[turns.length - 1]!.answer = text
    }
  }
  return turns
}

/**
 * Các session đã lưu của người dùng này (~/.opentrading/sessions), bản cục bộ tương ứng với nhật ký
 * chạy dùng chung của server MCP: các hội thoại cũ không bao giờ bị lẫn giữa những người dùng.
 */
export function sessionHistoryTools(deps: { redaction?: RedactionCheck } = {}): ToolDef[] {
  const list: ToolDef<{ limit?: number }> = {
    name: "session_list",
    description:
      "Lists the conversations saved on this machine (newest first). Use when the user asks about an earlier session. Not for market data (that is the MCP tools).",
    input: z.object({ limit: z.number().int().min(1).max(30).optional().describe("Number of sessions (default 10)") }),
    readOnly: true,
    deferrable: true,
    deferByDefault: true,
    source: LOCAL_SOURCE,
    summarize: () => "session_list()",
    async execute(input) {
      const all = await listSessions()
      const rows = all.slice(0, input.limit ?? 10).map((s) => ({
        id: s.id,
        title: s.title,
        turns: s.turns,
        updatedAt: s.updatedAt,
        model: s.model,
      }))
      if (rows.length === 0) return "No saved sessions yet."
      return rows.map((r) => `- ${r.id} · ${r.turns} turns · ${r.title} (${r.updatedAt})`).join("\n")
    },
  }
  const get: ToolDef<{ id: string }> = {
    name: "session_get",
    description:
      "Reads an earlier session by id: each user question and the conclusion given (shortened). Use when you need the context or conclusions of an earlier session.",
    input: z.object({ id: z.string().min(4).describe("Session id from session_list (a prefix of at least 4 characters is fine)") }),
    readOnly: true,
    deferrable: true,
    deferByDefault: true,
    source: LOCAL_SOURCE,
    summarize: (input) => `session_get(${input.id})`,
    async execute(input) {
      const matches = (await listSessions()).filter((s) => s.id === input.id || s.id.startsWith(input.id))
      if (matches.length > 1 && !matches.some((s) => s.id === input.id)) {
        throw new Error(`Prefix "${input.id}" matches ${matches.length} sessions: ${matches.slice(0, 5).map((s) => s.id).join(", ")}. Use a longer id.`)
      }
      // Đọc kèm các mặt nạ (không bao giờ ghi ở đây): những gì người dùng đã xóa không quay lại qua một session cũ.
      const loaded = await loadSession(input.id, { check: deps.redaction })
      // Toàn bộ hội thoại (phần hiển thị), không chỉ phần còn lại sau lần compaction gần nhất.
      const turns = turnsOf(loaded.display).slice(-12)
      return [
        `Session ${loaded.summary.id} · ${loaded.summary.turns} turns · ${loaded.summary.title} (${loaded.summary.updatedAt})`,
        ...turns.map((t, i) => `${i + 1}. Q: ${clip(t.question, 200)}${t.answer ? `\n   A: ${clip(t.answer, 400)}` : ""}`),
      ].join("\n")
    },
  }
  // Đánh dấu ở đây, cho mọi tool trong nhóm, để tool lịch sử thêm sau này cũng bị chặn với
  // subagent mà không ai phải liệt kê tên nó.
  return [list, get].map((def): ToolDef => ({ ...def, mainAgentOnly: true }))
}

/** Kiểm tra tình trạng harness trên máy này, khác với `doctor` riêng của server MCP. */
export function doctorLocalTool(deps: {
  mcpStatus: () => { name: string; state: string; tools: string[]; error?: string }[]
  /** Id model đã cấu hình, không bao giờ là key của nó. */
  model: () => Promise<string | undefined>
  home: string
  /** Các provider đã lưu key (chỉ tên). */
  providers?: () => Promise<string[]>
  /** Các skill tự động bị ẩn vì thiếu tool bắt buộc, kèm tên các tool thiếu. */
  hiddenSkills?: () => { name: string; missing: string[] }[]
}): ToolDef<Record<string, never>> {
  return {
    name: "doctor_local",
    description:
      "Checks OpenTrading on this machine: the model, providers with a key (keys are never shown), the data folder, MCP servers and their tool counts, skills hidden for missing tools. Use when the user asks about the setup or connection errors. It does not check the server's data sources (that is the server's own doctor tool).",
    input: z.object({}),
    readOnly: true,
    deferrable: true,
    // Mặc định không bị hoãn (#317): nếu ẩn đi, các lượt sẽ liệt kê file hoặc kiểm tra config bằng shell thay thế.
    source: LOCAL_SOURCE,
    summarize: () => "doctor_local()",
    async execute() {
      const servers = deps.mcpStatus()
      const providers = (await deps.providers?.()) ?? []
      const hidden = deps.hiddenSkills?.() ?? []
      return [
        `Model: ${(await deps.model()) ?? "none selected (type /model)"}`,
        `Providers with a key: ${providers.length > 0 ? providers.join(", ") : "none (type /connect)"}`,
        `Data folder: ${deps.home}${process.env.OPENTRADING_HOME ? " (from OPENTRADING_HOME)" : ""}`,
        servers.length > 0 ? "MCP:" : "MCP: no server configured",
        ...servers.map((s) => `- ${s.name}: ${s.state} (${s.tools.length} tool)${s.error ? ` — ${s.error.slice(0, 160)}` : ""}`),
        hidden.length > 0 ? `Skills hidden (${hidden.length}) for missing tools:` : "Skills: none hidden for missing tools.",
        ...hidden.map((h) => `- ${h.name}: missing ${h.missing.join(", ")}`),
      ].join("\n")
    },
  }
}

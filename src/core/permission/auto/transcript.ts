import type { ModelMessage } from "ai"
import type { AgentOrigin, ToolDef } from "../../tools/types"

/**
 * Những gì bộ phân loại auto mode đọc: lời của chính người dùng và hành động của agent, không bao giờ
 * đọc phần văn xuôi của assistant hay tool result (bộ phân loại của Claude Code là "mù lập luận": văn bản
 * của assistant có thể lý lẽ để vượt qua nó, còn tool result là nơi chỉ thị bị chèn (injection) đi vào).
 *
 * Do runtime tự giữ thay vì lấy từ các message của SDK: cuộc hội thoại của một subagent
 * bắt đầu từ một task do agent chính viết, và các lời gọi song song của cùng một bước bị thiếu ở đó.
 * Một log cho toàn bộ session (kể cả subagent); /compact không động vào nó, nên một câu "đừng
 * ghi đè X" nói lúc đầu vẫn được tính. Bị giới hạn kích thước khi render.
 *
 * Các lời gọi không chạy (auto mode chặn, hoặc người dùng hay một luật deny từ chối) được đánh dấu,
 * để một lời gọi sau đạt cùng hiệu ứng bằng cách khác được đánh giá dựa trên điều đó; cũng vậy với các lời gọi
 * người dùng cho chạy sau khi auto mode chuyển cho họ (chỉ đúng lời gọi đó: input của nó là
 * văn bản của agent, không phải lời người dùng). Các dấu này kéo dài đến tin nhắn kế tiếp của người dùng, hoặc với
 * lời gọi của subagent thì đến khi nó trả kết quả về: một lần chặn sai không được bám theo công việc suốt session
 * (và một cách lách ở lượt sau vẫn phải qua các luật thông thường).
 */

export type LogEntry =
  | { kind: "user"; text: string }
  /** Câu trả lời của người dùng cho ask_user, hoặc ghi chú gõ khi từ chối một lời gọi: cũng là lời của họ. */
  | { kind: "answer"; text: string }
  /** Một task hoặc yêu cầu tiếp theo do agent chính viết cho subagent: là chỉ thị, nhưng không phải của người dùng. */
  | { kind: "task"; agent: string; text: string }
  /** Thứ mà harness gửi tới dưới dạng một lượt người dùng (kết quả subagent chạy nền). */
  | { kind: "notice"; text: string }
  /**
   * `effect`: tool không phải chỉ-đọc (hoặc chỉ tự nhận là vậy): đáng kiểm tra khi sub-agent trả về.
   * `mcp`: MCP server mà tool thuộc về và nó có phải data server tin cậy hay không (mcpServerOf).
   */
  | { kind: "action"; agent?: string; tool: string; input: string; effect?: true; mcp?: McpServer }
  /** Một lời gọi không chạy, và ai đã chặn nó (`rule`: nhãn của luật auto mode, khi người chặn là auto mode). */
  | { kind: "denied"; agent?: string; tool: string; input: string; by: DeniedBy; rule?: string; mcp?: McpServer }
  /** Một lời gọi auto mode chuyển cho người dùng, và người dùng cho chạy (hoặc một lần retry qua /permissions). */
  | { kind: "approved"; agent?: string; tool: string; input: string; mcp?: McpServer }

export type DeniedBy = "auto_mode" | "user" | "deny_rule"

/** MCP server mà một lời gọi đi tới, theo cấu hình của OpenTrading. */
export interface McpServer {
  server: string
  /** Data server OpenTrading đã cấu hình; mọi server khác đều nằm ngoài ranh giới tin cậy. */
  trusted: boolean
}

/**
 * Server của một MCP tool, lấy từ những gì MCP manager đã đăng ký (không bao giờ từ tên tool,
 * vốn do server tự chọn và có thể bị làm sạch hoặc rút gọn): `source` là "mcp:<server>", và
 * `sourceEnvelope` chỉ được đặt cho data server (manager.ts, catalog.ts isDataServer). Bộ
 * phân loại đọc nó cạnh lời gọi, nên một tool bên thứ ba đặt tên giống thao tác đọc ("search_notes")
 * vẫn bị xem là đang gửi tham số ra ngoài ranh giới tin cậy (#413). Tool của một server
 * luôn có dạng "mcp__<server>__…" (mcp/naming.ts); read_mcp_resource ("mcp:resources") nhận server
 * làm tham số và hỏi manager về nó (`mcpServer`). Là undefined với các tool khác, kể cả
 * list_mcp_resources, vốn không gửi gì cho server.
 */
export function mcpServerOf(def: Pick<ToolDef, "name" | "source" | "sourceEnvelope" | "mcpServer">, input?: unknown): McpServer | undefined {
  if (def.mcpServer) return def.mcpServer(input)
  if (!def.name.startsWith("mcp__") || !def.source?.startsWith("mcp:")) return undefined
  return { server: def.source.slice("mcp:".length), trusted: def.sourceEnvelope === true }
}

/** Liệu ▸▸ có gửi lời gọi chỉ-đọc này cho bộ phân loại hay không (ToolDef.autoReview). */
export const autoReviews = (def: Pick<ToolDef, "autoReview">, input: unknown) => (typeof def.autoReview === "function" ? def.autoReview(input) : def.autoReview === true)

/** Các key mà dòng JSON của một lời gọi mang theo sau chính lời gọi: MCP server của nó, rồi sub-agent nào tạo ra nó. */
export const callMarks = (mcp: McpServer | undefined, agent: string | undefined) => ({
  ...(mcp ? { mcp_server: mcp.server, trusted: mcp.trusted } : {}),
  ...(agent ? { by: agent } : {}),
})

/** Theo từng trường, rồi theo từng mục: văn bản dài giữ phần đầu và phần cuối kèm một dấu đánh dấu rõ ràng. */
export const FIELD_CHARS = 2_000
/** Input của một lời gọi bị từ chối: đủ để nêu được đích của nó. */
export const DENIED_CHARS = 300
export const MAX_ENTRIES = 40
export const MAX_CHARS = 20_000
/** Các dòng của chính người dùng được dùng tối đa chừng này trong MAX_CHARS; phần còn lại dành cho các hành động. */
export const MAX_PINNED_CHARS = 12_000

/** Phần đầu và phần cuối của `text` kèm lượng đã bị bỏ đi ở giữa. */
export function clip(text: string, max = FIELD_CHARS) {
  if (text.length <= max) return text
  const head = Math.floor(max * 0.6)
  const tail = max - head
  return `${text.slice(0, head)}[${text.length - head - tail} chars omitted]${text.slice(text.length - tail)}`
}

/** Những phần quyết định lời gọi làm gì, viết ngắn. */
export function compactInput(def: Pick<ToolDef, "name" | "subject">, input: unknown): string {
  const i = (input ?? {}) as Record<string, unknown>
  const s = (v: unknown) => (typeof v === "string" ? v : JSON.stringify(v ?? ""))
  switch (def.name) {
    case "shell":
      return JSON.stringify({ command: clip(s(i.command)), ...(i.workdir ? { workdir: i.workdir } : {}) })
    case "write_file":
      return JSON.stringify({ path: def.subject?.(input) ?? i.path, content: clip(s(i.content)) })
    case "edit_file":
      return JSON.stringify({ path: def.subject?.(input) ?? i.path, old_string: clip(s(i.old_string), 800), new_string: clip(s(i.new_string), 1200), ...(i.replace_all ? { replace_all: true } : {}) })
    case "web_fetch":
      return JSON.stringify({ url: i.url, ...(i.prompt ? { prompt: clip(s(i.prompt), 300) } : {}) })
    case "web_search":
      return JSON.stringify({ query: i.query, ...(i.allowed_domains ? { allowed_domains: i.allowed_domains } : {}) })
    case "read_file":
    case "glob_files":
    case "grep_files":
      return JSON.stringify({ path: def.subject?.(input) ?? i.path, ...(i.pattern ? { pattern: i.pattern } : {}) })
    default:
      return clip(JSON.stringify(input ?? {}))
  }
}

/** Input đã rút gọn chuyển lại thành giá trị JSON, để một dòng log không phải là JSON nằm trong một chuỗi JSON. */
export function asJson(text: string): unknown {
  try {
    return JSON.parse(text)
  } catch {
    return text
  }
}

/** Các tool mà bộ phân loại vẫn thấy lời gọi kể cả khi chúng chạy không cần hỏi: chúng có thể làm rò dữ liệu qua URL hoặc query. */
const ALWAYS_LOGGED = new Set(["web_fetch", "web_search"])

/** Báo cáo của một subagent chạy nền khi được gửi tới agent chính (subagents/notification.ts). */
const NOTICE_BLOCK = /<thong_bao_subagent>[\s\S]*?<\/thong_bao_subagent>/g

/** Các dấu của harness trên lời gọi (bị từ chối, hoặc được người dùng duyệt sau khi chuyển giao). */
const isMark = (e: LogEntry): e is Extract<LogEntry, { kind: "denied" | "approved" }> => e.kind === "denied" || e.kind === "approved"

export class ActionLog {
  private entries: LogEntry[] = []
  /** Các văn bản lượt mà harness gửi dưới danh nghĩa người dùng (phần mở rộng của một MCP prompt): không phải lời người dùng. */
  private harness = new Set<string>()

  /** Lượt kế tiếp có đúng văn bản này đến từ harness, không phải người dùng. */
  markHarness(text: string) {
    this.harness.add(text.trim())
  }

  /**
   * Input của một lượt: lời người dùng, task của subagent (lời của agent chính), hoặc văn bản
   * của harness. Báo cáo của subagent đi kèm phía trước những gì người dùng gõ (tui send()): chúng được tách
   * ra thành thông báo, để một báo cáo xây từ trang web không bao giờ được tính là sự đồng ý của người dùng.
   */
  turn(text: string, opts: { agent?: AgentOrigin; note?: string } = {}) {
    if (!text.trim()) return
    if (opts.agent) {
      this.entries.push({ kind: "task", agent: `${opts.agent.type}#${opts.agent.id}`, text: clip(text) })
      return
    }
    let rest = text
    for (const block of text.match(NOTICE_BLOCK) ?? []) {
      this.entries.push({ kind: "notice", text: clip(block, 600) })
      rest = rest.replace(block, "")
    }
    if (opts.note) rest = rest.replace(opts.note, "")
    rest = rest.trim()
    if (!rest) return
    // Kiểm tra sau khi đã tách các báo cáo: chúng có thể đi kèm phía trước văn bản của prompt.
    if (this.harness.delete(rest)) this.entries.push({ kind: "notice", text: clip(rest, 1_500) })
    else {
      // Người dùng lại lên tiếng: các dấu trước đó thôi được tính (xem phần đầu file); subagent còn đang làm việc giữ dấu của riêng nó.
      this.entries = this.entries.filter((e) => !isMark(e) || e.agent !== undefined)
      this.entries.push({ kind: "user", text: clip(rest, 4_000) })
    }
  }

  answer(text: string) {
    if (text.trim()) this.entries.push({ kind: "answer", text: clip(text, 2_000) })
  }

  /** Một lời gọi sắp được kiểm tra: được log khi nó có thể thay đổi gì đó hoặc truy cập mạng. */
  action(def: ToolDef, input: unknown, agent?: AgentOrigin) {
    // Một thao tác đọc chạy không cần hỏi (read_file thông thường, một quote từ data server) không phải hành động
    // cần đánh giá, và hàng chục lần mỗi lượt sẽ đẩy các script ra khỏi log. Một tool
    // chỉ tự nhận là chỉ-đọc (MCP server khác) thì cần: tham số của nó đi tới một chương trình khác.
    const review = autoReviews(def, input)
    if (def.readOnly && !review && !ALWAYS_LOGGED.has(def.name) && def.askFor?.(input) === undefined) return
    const mcp = mcpServerOf(def, input)
    this.entries.push({
      kind: "action",
      tool: def.name,
      input: compactInput(def, input),
      ...(agent ? { agent: `${agent.type}#${agent.id}` } : {}),
      ...(!def.readOnly || review ? { effect: true as const } : {}),
      ...(mcp ? { mcp } : {}),
    })
  }

  /** Lời gọi vừa kiểm tra đã không chạy: ai đã chặn nó, và luật auto mode nếu người chặn là auto mode. */
  denied(def: Pick<ToolDef, "name" | "subject" | "source" | "sourceEnvelope" | "mcpServer">, input: unknown, by: DeniedBy, rule?: string, agent?: AgentOrigin) {
    const mcp = mcpServerOf(def, input)
    this.entries.push({
      kind: "denied",
      tool: def.name,
      input: clip(compactInput(def, input), DENIED_CHARS),
      by,
      ...(rule ? { rule } : {}),
      ...(agent ? { agent: `${agent.type}#${agent.id}` } : {}),
      ...(mcp ? { mcp } : {}),
    })
  }

  /** Người dùng cho lời gọi này chạy sau khi auto mode chuyển giao. `input` đã được rút gọn; `mcp` lấy từ mcpServerOf. */
  approved(tool: string, input: string, agent?: AgentOrigin, mcp?: McpServer) {
    this.entries.push({
      kind: "approved",
      tool,
      input: clip(input, DENIED_CHARS),
      ...(agent ? { agent: `${agent.type}#${agent.id}` } : {}),
      ...(mcp ? { mcp } : {}),
    })
  }

  /** Một subagent đã trả kết quả về: các dấu của nó thôi được tính. */
  agentDone(agent: AgentOrigin) {
    const tag = `${agent.type}#${agent.id}`
    this.entries = this.entries.filter((e) => !isMark(e) || e.agent !== tag)
  }

  /**
   * Dựng lại từ một cuộc hội thoại được tiếp tục (--continue): văn bản người dùng và tool call, không gồm kết quả.
   * `harness` là các văn bản lượt mà session ghi nhận là do harness viết (template của một MCP prompt).
   */
  rebuild(history: readonly ModelMessage[], defOf: (name: string) => ToolDef | undefined, visible: (m: ModelMessage) => string, harness: readonly string[] = []) {
    this.entries = []
    this.harness = new Set(harness.map((t) => t.trim()))
    for (const m of history) {
      if (m.role === "user") this.turn(visible(m))
      else if (m.role === "assistant" && typeof m.content !== "string") {
        for (const part of m.content) {
          if (part.type !== "tool-call") continue
          const def = defOf(part.toolName)
          if (def) this.action(def, part.input)
        }
      }
    }
  }

  all(): readonly LogEntry[] {
    return this.entries
  }

  /**
   * JSONL cho bộ phân loại, cũ nhất trước: các tin nhắn và câu trả lời của người dùng trước (chúng mang
   * ý định và các giới hạn), sau đó là các mục khác mới nhất đến hết giới hạn. Một session rất
   * dài giữ tin nhắn đầu tiên của người dùng và các tin mới nhất trong phạm vi MAX_PINNED_CHARS, để
   * các hành động (nội dung script mà "Session Scripts" dựa vào) không bao giờ bị lấn mất chỗ.
   */
  render(): string {
    const line = (e: LogEntry) => {
      switch (e.kind) {
        case "user":
          return JSON.stringify({ user: e.text })
        case "answer":
          return JSON.stringify({ user_answer: e.text })
        case "task":
          return JSON.stringify({ main_agent_task: e.text, to: e.agent })
        case "notice":
          return JSON.stringify({ harness_notice: e.text })
        case "action":
          return JSON.stringify({ [e.tool]: asJson(e.input), ...callMarks(e.mcp, e.agent) })
        case "denied":
          return JSON.stringify({
            denied_previous_action: { [e.tool]: asJson(e.input), ...callMarks(e.mcp, undefined) },
            stopped_by: e.by,
            ...(e.rule ? { rule: e.rule } : {}),
            ...(e.agent ? { by: e.agent } : {}),
          })
        case "approved":
          return JSON.stringify({ user_approved_action: { [e.tool]: asJson(e.input), ...callMarks(e.mcp, undefined) }, ...(e.agent ? { by: e.agent } : {}) })
      }
    }
    const lines = this.entries.map((e) => ({ e, text: line(e) }))
    // Các dấu ngắn và chỉ tồn tại đến tin nhắn kế tiếp của người dùng: được giữ cùng với lời người dùng.
    const pinned = (e: LogEntry) => e.kind === "user" || e.kind === "answer" || isMark(e)
    const keep = new Set<number>()
    let chars = 0
    const users = lines.flatMap((l, i) => (pinned(l.e) ? [i] : []))
    for (const [n, i] of [...users.entries()].reverse()) {
      const size = lines[i]!.text.length
      // Tin nhắn đầu tiên (task) luôn được giữ; các tin khác mới nhất trước khi còn vừa.
      if (n > 0 && chars + size > MAX_PINNED_CHARS - (lines[users[0]!]?.text.length ?? 0)) continue
      keep.add(i)
      chars += size
    }
    let others = 0
    for (let i = lines.length - 1; i >= 0; i--) {
      if (keep.has(i)) continue
      if (others >= MAX_ENTRIES || chars + lines[i]!.text.length > MAX_CHARS) break
      keep.add(i)
      others++
      chars += lines[i]!.text.length
    }
    const dropped = lines.length - keep.size
    return [...(dropped > 0 ? [JSON.stringify({ omitted_earlier_entries: dropped })] : []), ...lines.filter((_, i) => keep.has(i)).map((l) => l.text)].join("\n")
  }
}

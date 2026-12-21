import { expect, test } from "bun:test"
import { createAnthropic } from "@ai-sdk/anthropic"
import { createOpenAICompatible } from "@ai-sdk/openai-compatible"
import { generateText, type LanguageModelUsage, type ModelMessage } from "ai"
import { compactPair } from "../src/core/compact-marker"
import { PRUNED_TEXT } from "../src/core/compact"
import { cacheDetails, groupTools, historyBreakdown, mcpDetail, toolText, wireSections, type WireInput } from "../src/core/context-report"
import { INSTRUCTIONS_CUT_MARK, MAX_INSTRUCTIONS } from "../src/core/mcp/manager"
import { assemble, REMINDER_ORDER, type AssembleInput } from "../src/core/prompt/assemble"
import { loadCalendar } from "../src/core/prompt/market-clock"
import { addToTurn, cacheSeen, requestCache, toolChange, toolChangeText } from "../src/tui/cache-usage"

const calendar = loadCalendar()
const now = new Date("2026-09-28T10:00:00+07:00")

const base = (over: Partial<AssembleInput> = {}): AssembleInput => ({
  tier: "B",
  tools: ["current_time", "load_skill", "tool_search"],
  skills: [{ name: "devil", description: "phản biện", activation: "auto", body: "BODY", dir: "/x", source: "bundled" }],
  sticky: [],
  input: "",
  now,
  calendar,
  investorProfile: "Tôi đầu tư dài hạn.",
  memoryIndex: "- FPT: theo dõi",
  memoryInstructions: "Dùng memory khi cần. Nhắc tới thẻ <memory> trong văn bản.",
  deferredTools: [{ server: "ot", tools: ["money_flow", "vn_quote_history"] }],
  mcpInstructions: [{ server: "ot", text: "Dùng symbol_lookup khi chưa chắc mã." }],
  ...over,
})

const tag = (id: string, text: string) => `<${id}>\n${text}\n</${id}>`

test("blocks rebuild the system prompt byte for byte, in report order", () => {
  const a = assemble(base())
  const system = a.blocks.filter((b) => b.channel === "system")
  // Mọi lớp mà system prompt chứa, theo thứ tự, và không có gì khác: văn bản /context hiển thị chính là thứ được gửi đi.
  expect(system.map((b) => tag(b.id, b.text)).join("\n\n")).toBe(a.system)
  expect(system.map((b) => b.id)).toEqual(a.report.filter((r) => r.channel === "system" && !r.dropped).map((r) => r.id))
  expect(a.reminders).toEqual(a.blocks.filter((b) => b.channel === "reminder").map((b) => tag(b.id, b.text)))
  expect(a.context).toContain(a.blocks.filter((b) => b.channel === "context").map((b) => tag(b.id, b.text)).join("\n\n"))
  // Bản hướng dẫn có nhắc tới <memory>: khối memory_policy vẫn được đọc nguyên vẹn, không bị cắt ở chỗ nhắc đó.
  expect(system.find((b) => b.id === "memory_policy")?.text).toContain("<memory> trong văn bản")
})

const wire = (over: Partial<WireInput> = {}): WireInput => {
  const a = assemble(base())
  return {
    report: [...a.report, { id: "tool_schemas", layer: 7, channel: "system", tokens: 300, truncated: false, dropped: false, note: "2 tool" }],
    blocks: a.blocks,
    toolsFirst: false,
    toolGroups: groupTools([
      { name: "current_time", tokens: 100, text: "current_time" },
      { name: "mcp__ot__quote", source: "mcp:ot", tokens: 200, text: "quote" },
    ]),
    toolNote: "2 tool",
    history: [],
    pending: ["memory_lien_quan"],
    ...over,
  }
}

test("sections follow the wire: system, tools, then messages; Anthropic caches tools first", () => {
  const sections = wireSections(wire())
  expect(sections.map((s) => s.kind)).toEqual(["system", "tools", "messages"])
  // tool_schemas không phải là một hàng system: token của nó thuộc mục tool.
  expect(sections[0]!.rows.some((r) => r.id === "tool_schemas")).toBe(false)
  expect(sections[1]!.rows.map((r) => r.id)).toEqual(["tools:builtin", "tools:mcp:ot"])
  expect(sections[1]!.tokens).toBe(300)
  expect(sections[1]!.rows[0]!.note).toBe("2 tool")
  expect(wireSections(wire({ toolsFirst: true })).map((s) => s.kind)).toEqual(["tools", "system", "messages"])
  // Một model không có tool: không có mục tool.
  expect(wireSections(wire({ toolGroups: [] })).map((s) => s.kind)).toEqual(["system", "messages"])
})

test("messages: context first, then history, reminders, what is computed at send time, the typed message", () => {
  const history: ModelMessage[] = [
    { role: "user", content: "Giá FPT?" },
    { role: "assistant", content: "FPT 120.000" },
  ]
  const messages = (h: ModelMessage[]) => wireSections(wire({ history: h })).at(-1)!.rows
  const ids = messages(history).map((r) => r.id)
  expect(ids).toEqual(["memory", "history", "phien_giao_dich", "memory_lien_quan", "input"])
  expect(messages(history)[0]!.note).toBe("đầu tin nhắn đầu tiên")
  expect(messages(history)[1]!.note).toBe("1 lượt · 2 tin nhắn")
  expect(messages(history).filter((r) => r.pending).map((r) => r.id)).toEqual(["memory_lien_quan", "input"])
  // Chưa có lịch sử: khối context đi kèm tin nhắn mới, vẫn đứng trước các lời nhắc của nó.
  const first = messages([])
  expect(first.map((r) => r.id)).toEqual(["memory", "phien_giao_dich", "memory_lien_quan", "input"])
  expect(first[0]!.note).toBe("đầu tin nhắn mới")
  expect(first[0]!.text).toBe("- FPT: theo dõi")
})

test("REMINDER_ORDER is the order assemble() emits every reminder in", () => {
  const a = assemble(
    base({
      tools: ["current_time", "load_skill", "tool_search", "todo_write"],
      skills: [{ name: "devil", description: "phản biện", activation: "auto", body: "BODY", dir: "/x", source: "bundled", triggers: { keywords: ["phản biện"] } }],
      input: "phản biện giúp tôi",
      recalled: "- FPT: đã ghi",
      todos: [{ content: "Lấy giá", status: "in_progress" }],
      hookContext: ["từ hook"],
      desk: "ultradesk on",
      fileAccess: "workspace D:/x",
    }),
  )
  const ids = a.blocks.filter((b) => b.channel === "reminder").map((b) => b.id)
  expect(ids).toEqual([...REMINDER_ORDER])
})

test("rows computed at send time take their place among the reminders, not after them", () => {
  const a = assemble(base({ tools: ["current_time", "load_skill", "tool_search", "todo_write"], todos: [{ content: "Lấy giá", status: "pending" }] }))
  const rows = wireSections({ ...wire(), report: a.report, blocks: a.blocks, pending: ["memory_lien_quan", "goi_y_skill"] }).at(-1)!.rows
  expect(rows.map((r) => r.id)).toEqual(["memory", "phien_giao_dich", "memory_lien_quan", "viec_can_lam", "goi_y_skill", "input"])
})

test("after a compaction the history row counts turns as the breakdown does", () => {
  const history: ModelMessage[] = [...compactPair("Tóm tắt.", { tools: [], skills: [], todos: [] }), { role: "user", content: "Giá FPT?" }, { role: "assistant", content: "120" }]
  const row = wireSections(wire({ history })).at(-1)!.rows.find((r) => r.id === "history")!
  expect(row.note).toBe("1 lượt + tóm tắt · 4 tin nhắn")
  expect(historyBreakdown(history).turns).toBe(1)
})

test("a dropped layer keeps its place in the order, without text", () => {
  const a = assemble(base({ tier: "C", mcpInstructions: [{ server: "ot", text: "x ".repeat(20_000) }] }))
  const rows = wireSections({ ...wire(), report: a.report, blocks: a.blocks })[0]!.rows
  const mcp = rows.find((r) => r.id === "huong_dan_mcp")!
  expect(mcp.truncated || mcp.dropped).toBe(true)
  expect(rows.map((r) => r.id)).toEqual(a.report.filter((r) => r.channel === "system").map((r) => r.id))
  for (const r of rows) expect(r.text === undefined).toBe(!!r.dropped)
})

test("history breakdown: compaction summary, user text, reminders, tool calls and results, pruned results, images", () => {
  const history: ModelMessage[] = [
    ...compactPair("Tóm tắt: FPT tăng.", { tools: [], skills: [], todos: [] }),
    { role: "user", content: [{ type: "text", text: "<nhac_nho>\nđồng hồ\n</nhac_nho>" }, { type: "text", text: "Giá FPT?" }] },
    { role: "assistant", content: [{ type: "text", text: "Để tôi xem." }, { type: "tool-call", toolCallId: "a", toolName: "quote", input: { s: "FPT" } }] },
    { role: "tool", content: [{ type: "tool-result", toolCallId: "a", toolName: "quote", output: { type: "text", value: "FPT 120.000 ".repeat(50) } }] },
    { role: "assistant", content: [{ type: "tool-call", toolCallId: "b", toolName: "news", input: {} }] },
    { role: "tool", content: [{ type: "tool-result", toolCallId: "b", toolName: "news", output: { type: "text", value: PRUNED_TEXT } }] },
    { role: "user", content: [{ type: "text", text: "Ảnh này?" }, { type: "image", image: "A".repeat(5000), mediaType: "image/png" }] },
    { role: "assistant", content: "Đó là biểu đồ." },
  ]
  const h = historyBreakdown(history)
  expect(h.summary).toBeGreaterThan(0)
  expect(h.turns).toBe(2)
  expect(h.messages).toBe(history.length)
  expect(h.reminders).toBeGreaterThan(0)
  expect(h.user).toBeGreaterThan(0)
  expect(h.toolCalls.count).toBe(2)
  expect(h.toolResults).toMatchObject({ count: 2, pruned: 1 })
  expect(h.byTool.map((t) => t.name)).toEqual(["quote", "news"])
  expect(h.images).toBe(1)
  // Một ảnh được tính là IMAGE_TOKENS, không tính theo base64 của nó.
  expect(h.user).toBeLessThan(2500)
  expect(historyBreakdown([]).turns).toBe(0)
})

test("MCP instructions cut at connect time are flagged, with what the server sent up to the cap", () => {
  const [short, cut] = mcpDetail([
    { server: "a", text: "ngắn" },
    { server: "b", text: "x".repeat(MAX_INSTRUCTIONS) + INSTRUCTIONS_CUT_MARK },
  ])
  expect(short).toMatchObject({ server: "a", chars: 4, cut: false })
  expect(cut).toMatchObject({ server: "b", chars: MAX_INSTRUCTIONS, cut: true })
})

test("tool groups: built-in, memory, then MCP servers by name, resources last", () => {
  const t = (name: string, source?: string) => ({ name, source, ...toolText(name, "d", {}) })
  const groups = groupTools([t("mcp__z__a", "mcp:z"), t("read_result"), t("x", "mcp:resources"), t("note", "memory:notebook"), t("mcp__a__b", "mcp:a")])
  expect(groups.map((g) => g.source)).toEqual(["builtin", "memory", "mcp:a", "mcp:z", "mcp:resources"])
  expect(toolText("ab", "cd", { x: 1 }).tokens).toBe(Math.ceil((2 + 2 + JSON.stringify({ x: 1 }).length) / 4))
})

test("cache split as the SDK reports it: Anthropic counts reads and writes in the input total", async () => {
  const anthropic = createAnthropic({
    apiKey: "test",
    fetch: (async () =>
      new Response(
        JSON.stringify({
          id: "m",
          type: "message",
          role: "assistant",
          model: "claude-test",
          content: [{ type: "text", text: "ok" }],
          stop_reason: "end_turn",
          usage: { input_tokens: 100, output_tokens: 5, cache_read_input_tokens: 800, cache_creation_input_tokens: 50 },
        }),
        { headers: { "content-type": "application/json" } },
      )) as unknown as typeof fetch,
  })
  const { usage } = await generateText({ model: anthropic("claude-test"), prompt: "hi" })
  expect(usage.inputTokens).toBe(950)
  expect(cacheDetails(usage)).toEqual({ cachedInputTokens: 800, cacheWriteTokens: 50, noCacheTokens: 100 })
})

test("cache split as the SDK reports it: OpenAI-compatible providers report cached_tokens inside prompt_tokens", async () => {
  const provider = createOpenAICompatible({
    name: "x",
    baseURL: "https://example.invalid/v1",
    includeUsage: true,
    fetch: (async () =>
      Response.json({
        id: "c",
        object: "chat.completion",
        created: 1,
        model: "m",
        choices: [{ index: 0, message: { role: "assistant", content: "ok" }, finish_reason: "stop" }],
        usage: { prompt_tokens: 1000, completion_tokens: 5, prompt_tokens_details: { cached_tokens: 900 } },
      })) as unknown as typeof fetch,
  })
  const { usage } = await generateText({ model: provider("m"), prompt: "hi" })
  expect(usage.inputTokens).toBe(1000)
  expect(cacheDetails(usage)).toMatchObject({ cachedInputTokens: 900, noCacheTokens: 100 })
  // Không có chi tiết sử dụng: không đoán gì cả.
  expect(cacheDetails(undefined)).toEqual({})
})

test("turn cache sums its requests; one request without the split leaves the turn's uncached unknown", () => {
  const step = (input: number, extra: object = {}) => requestCache({ type: "step-usage", inputTokens: input, outputTokens: 1, ...extra }, 1)
  const a = step(1000, { cachedInputTokens: 900, noCacheTokens: 100 })
  const b = step(1200, { cachedInputTokens: 1000, cacheWriteTokens: 100, noCacheTokens: 100 })
  expect(a).toEqual({ at: 1, input: 1000, cacheRead: 900, noCache: 100 })
  expect(addToTurn(addToTurn(undefined, a), b)).toEqual({ requests: 2, input: 2200, uncached: 200 })
  expect(addToTurn(addToTurn(undefined, a), step(500))).toEqual({ requests: 2, input: 1500 })
  expect(cacheSeen(a)).toBe(true)
  expect(cacheSeen(step(500, { cachedInputTokens: 0, noCacheTokens: 500 }))).toBe(false)
  expect(cacheSeen(undefined)).toBe(false)
})

test("OpenRouter counts cache writes inside noCache: the split is made disjoint again (numbers from a real Haiku turn)", () => {
  // @openrouter/ai-sdk-provider computeTokenUsage: total = prompt, noCache = prompt − cacheRead, cacheWrite tách riêng.
  const usage = (prompt: number, read: number, write?: number) =>
    ({ inputTokens: prompt, outputTokens: 1, inputTokenDetails: { noCacheTokens: prompt - read, cacheReadTokens: read, cacheWriteTokens: write } }) as unknown as LanguageModelUsage
  // /context từng hiển thị "ghi vào cache 2.712 · uncached 2.714": 2.712 token đã ghi bị đếm hai lần.
  expect(cacheDetails(usage(81_308, 78_594, 2_712))).toEqual({ cachedInputTokens: 78_594, cacheWriteTokens: 2_712, noCacheTokens: 2 })
  // Không ghi gì: noCache đúng như đã báo.
  expect(cacheDetails(usage(10_000, 9_000))).toEqual({ cachedInputTokens: 9_000, noCacheTokens: 1_000 })
  // SDK riêng của Anthropic báo các phần tách riêng (total = input + write + read): không đổi.
  const direct = { inputTokens: 950, outputTokens: 5, inputTokenDetails: { noCacheTokens: 100, cacheReadTokens: 800, cacheWriteTokens: 50 } } as unknown as LanguageModelUsage
  expect(cacheDetails(direct)).toEqual({ cachedInputTokens: 800, cacheWriteTokens: 50, noCacheTokens: 100 })
})

test("tool changes between requests: appended, removed, moved; the same list is no change", () => {
  expect(toolChange(["a", "b"], ["a", "b"])).toBeUndefined()
  expect(toolChange(undefined, ["a"])).toBeUndefined()
  expect(toolChange(["a", "b"], ["a", "b", "c"])).toEqual({ added: ["c"], removed: [], moved: false })
  expect(toolChange(["a", "b", "c"], ["a", "c"])).toEqual({ added: [], removed: ["b"], moved: false })
  expect(toolChange(["a", "t007", "t031"], ["a", "t031", "t007"])).toEqual({ added: [], removed: [], moved: true })
  // Request ghi lại thay đổi của nó so với request trước (state.lastRequest).
  const prev = requestCache({ type: "step-usage", inputTokens: 10, outputTokens: 1, tools: ["a", "b"] }, 1)
  const next = requestCache({ type: "step-usage", inputTokens: 12, outputTokens: 1, tools: ["a", "b", "mcp__ot__quote"] }, 2, prev)
  expect(next.toolChange).toEqual({ added: ["mcp__ot__quote"], removed: [], moved: false })
  expect(requestCache({ type: "step-usage", inputTokens: 12, outputTokens: 1, tools: ["a", "b"] }, 3, prev).toolChange).toBeUndefined()
  expect(toolChangeText({ added: ["t1", "t2", "t3", "t4"], removed: [], moved: true })).toBe(
    "Request này đổi danh sách tool so với request trước (thêm t1, t2, t3 +1; đổi thứ tự tool): tool đứng đầu prompt nên provider ghi cache lại từ đầu.",
  )
})
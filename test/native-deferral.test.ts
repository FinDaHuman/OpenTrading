import { afterAll, beforeAll, beforeEach, expect, test } from "bun:test"
import { mkdtemp, rm } from "node:fs/promises"
import os from "node:os"
import path from "node:path"
import type { ModelMessage } from "ai"
import { z } from "zod"

// Thư mục state riêng biệt trước khi các module core đọc nó.
const home = await mkdtemp(path.join(os.tmpdir(), "ot-native-defer-"))
process.env.OPENTRADING_HOME = home
process.env.OPENTRADING_RETRY_SCALE = "0"

const text = { input: ["text"], output: ["text"] }
const CATALOG = {
  anthropic: {
    id: "anthropic",
    name: "Anthropic",
    env: ["ANTHROPIC_API_KEY"],
    npm: "@ai-sdk/anthropic",
    models: {
      "claude-haiku-5-5": { id: "claude-haiku-5-5", name: "Claude Haiku 5.5", tool_call: true, modalities: text, limit: { context: 200_000, output: 64_000 } },
      "claude-3-5-haiku": { id: "claude-3-5-haiku", name: "Claude 3.5 Haiku", tool_call: true, modalities: text, limit: { context: 200_000, output: 8_000 } },
    },
  },
}

type Block = { type: string; [k: string]: unknown }
type Body = { tools?: { name: string; defer_loading?: boolean; cache_control?: unknown }[]; messages: { role: string; content: string | Block[] }[] }
const bodies: Body[] = []
/** Những gì model giả trả lời ở request n (đếm từ 0, trong test này): một tool call hoặc văn bản. */
let script: ({ tool: string; input: object } | { text: string })[] = []

/** Một stream Anthropic Messages cho một câu trả lời. */
function sse(reply: { tool: string; input: object } | { text: string }, n: number) {
  const events: object[] = [{ type: "message_start", message: { id: `m${n}`, type: "message", role: "assistant", model: "claude-haiku-5-5", content: [], stop_reason: null, usage: { input_tokens: 10, output_tokens: 1 } } }]
  if ("tool" in reply) {
    events.push({ type: "content_block_start", index: 0, content_block: { type: "tool_use", id: `toolu_${n}`, name: reply.tool, input: {} } })
    events.push({ type: "content_block_delta", index: 0, delta: { type: "input_json_delta", partial_json: JSON.stringify(reply.input) } })
  } else {
    events.push({ type: "content_block_start", index: 0, content_block: { type: "text", text: "" } })
    events.push({ type: "content_block_delta", index: 0, delta: { type: "text_delta", text: reply.text } })
  }
  events.push({ type: "content_block_stop", index: 0 })
  events.push({ type: "message_delta", delta: { stop_reason: "tool" in reply ? "tool_use" : "end_turn" }, usage: { output_tokens: 5 } })
  events.push({ type: "message_stop" })
  const body = events.map((e) => `event: ${(e as { type: string }).type}\ndata: ${JSON.stringify(e)}\n\n`).join("")
  return new Response(body, { headers: { "content-type": "text/event-stream" } })
}

const realFetch = globalThis.fetch
globalThis.fetch = (async (input: RequestInfo | URL, init?: RequestInit) => {
  const url = String(input instanceof Request ? input.url : input)
  if (url.endsWith("/api.json")) return Response.json(CATALOG)
  if (!url.endsWith("/messages")) throw new Error(`unexpected fetch ${url}`)
  const body = JSON.parse(String(init?.body)) as Body
  bodies.push(body)
  const reply = script[bodies.length - 1] ?? { text: "Xong." }
  return sse(reply, bodies.length)
}) as typeof fetch

const { runAgent } = await import("../src/core/agent")
const { ToolRegistry } = await import("../src/core/tools/registry")
const { toolSearchTool } = await import("../src/core/tools/builtin/tool-search")
const { loadSkillTool } = await import("../src/core/tools/builtin/load-skill")
const { readResultTool } = await import("../src/core/tools/builtin/read-result")
const { saveConfig } = await import("../src/core/config")
const { setKey } = await import("../src/core/auth")
const { nativeToolResults, skillToolsNote, supportsNativeDeferral, anthropicId } = await import("../src/core/tools/native-deferral")
type AgentEvent = import("../src/core/events").AgentEvent

beforeAll(async () => {
  await setKey("anthropic", "sk-ant-test")
})
afterAll(async () => {
  globalThis.fetch = realFetch
  await rm(home, { recursive: true, force: true })
})
beforeEach(async () => {
  bodies.length = 0
  script = []
  await saveConfig({ provider: "anthropic", model: "claude-haiku-5-5", toolSearch: "on" })
})

function registry() {
  const r = new ToolRegistry()
  r.register({ name: "current_time", description: "Giờ", input: z.object({}), readOnly: true, execute: async () => "10:00" })
  r.register(toolSearchTool(r))
  for (let i = 0; i < 40; i++) {
    const name = `mcp__big__t${String(i).padStart(3, "0")}`
    r.register({ name, source: "mcp:big", priority: 0, deferrable: true, description: i === 7 ? "Lịch sử giá cổ phiếu" : "x", input: { type: "object", properties: { symbol: { type: "string" } } }, readOnly: true, execute: async (input) => `${name} ${JSON.stringify(input)}` })
  }
  return r
}

async function collect(gen: AsyncGenerator<AgentEvent>) {
  const events: AgentEvent[] = []
  for await (const e of gen) events.push(e)
  return events
}
const done = (events: AgentEvent[]) => events.find((e) => e.type === "done") as Extract<AgentEvent, { type: "done" }>
const resultOf = (body: Body, tool: string) =>
  body.messages.flatMap((m) => (Array.isArray(m.content) ? m.content : [])).find((b) => b.type === "tool_result" && JSON.stringify(b).includes(tool) === false && b.tool_use_id === toolUseIdOf(body, tool))
function toolUseIdOf(body: Body, tool: string) {
  return body.messages.flatMap((m) => (Array.isArray(m.content) ? m.content : [])).find((b) => b.type === "tool_use" && b.name === tool)?.id
}

test("native deferral: every deferred tool is declared from the start with defer_loading; the tool list never changes across a load and a turn", async () => {
  const r = registry()
  script = [
    { tool: "tool_search", input: { query: "select:t007" } },
    { tool: "mcp__big__t007", input: { symbol: "FPT" } },
    { text: "FPT 120.000." },
    { tool: "mcp__big__t007", input: { symbol: "HPG" } },
    { text: "HPG 27.000." },
  ]
  const first = done(await collect(runAgent({ history: [], input: "Giá FPT?", skills: [], registry: r })))
  const second = await collect(runAgent({ history: first.messages, input: "Còn HPG?", skills: [], registry: r, prevClock: first.clock }))
  expect(bodies).toHaveLength(5)
  // Một danh sách tool cho cả cuộc hội thoại, giống hệt từng byte.
  const lists = bodies.map((b) => JSON.stringify(b.tools))
  expect(new Set(lists).size).toBe(1)
  // <tool_hoan> nói rằng gọi một tool bị hoãn trước khi nạp nó thì chỉ nạp nó.
  expect(JSON.stringify(bodies[0])).toContain("only loads it")
  const t007 = bodies[0]!.tools!.find((t) => t.name === "mcp__big__t007")!
  expect(t007.defer_loading).toBe(true)
  expect(bodies[0]!.tools!.find((t) => t.name === "tool_search")?.defer_loading).toBeUndefined()
  // Từ request sau lần tìm kiếm trở đi, kết quả của nó là một tool_reference và không gì khác.
  for (const body of bodies.slice(1)) {
    const result = resultOf(body, "tool_search")
    expect(result?.content).toEqual([{ type: "tool_reference", tool_name: "mcp__big__t007" }])
  }
  // Tool đã nạp đã chạy, trong cả hai lượt.
  const starts = second.filter((e) => e.type === "tool-start") as Extract<AgentEvent, { type: "tool-start" }>[]
  const ends = second.filter((e) => e.type === "tool-end") as Extract<AgentEvent, { type: "tool-end" }>[]
  expect(starts.map((e) => e.name)).toEqual(["mcp__big__t007"])
  expect(ends.map((e) => e.ok)).toEqual([true])
  // Lịch sử giữ kết quả dạng văn bản: resume, compaction và transcript đọc dòng đầu tiên của nó.
  const stored = first.messages.flatMap((m) => (m.role === "tool" ? (m.content as { toolName: string; output: { type: string; value: unknown } }[]) : [])).find((p) => p.toolName === "tool_search")!
  expect(stored.output.type).toBe("text")
  expect(String(stored.output.value)).toStartWith("Tools loaded: mcp__big__t007")
  // Các dấu cache nằm trong giới hạn 4 của Anthropic.
  for (const body of bodies) expect(JSON.stringify(body).match(/"cache_control"/g)?.length ?? 0).toBeLessThanOrEqual(4)
})

test("native deferral: read_result is declared from the first request, so a result naming it changes nothing in the tool list", async () => {
  const r = registry()
  r.register(readResultTool())
  r.register({ name: "big_table", description: "Bảng", input: z.object({}), readOnly: true, execute: async () => "[ref r3] 50 dòng; đủ ở ref r3: chart đọc thẳng, read_result đọc nguyên văn" })
  script = [
    { tool: "big_table", input: {} },
    { tool: "tool_search", input: { query: "select:t007" } },
    { tool: "mcp__big__t007", input: { symbol: "FPT" } },
    { text: "Xong." },
    { tool: "mcp__big__t007", input: { symbol: "HPG" } },
    { text: "Xong." },
  ]
  const first = done(await collect(runAgent({ history: [], input: "Bảng và giá FPT?", skills: [], registry: r })))
  await collect(runAgent({ history: first.messages, input: "Còn HPG?", skills: [], registry: r, prevClock: first.clock }))
  expect(bodies).toHaveLength(6)
  // Giống hệt từng byte trên mọi request: trước khi nhắc tới, sau đó, sau một lần nạp, xuyên suốt lượt.
  expect(new Set(bodies.map((b) => JSON.stringify(b.tools))).size).toBe(1)
  const readResult = bodies[0]!.tools!.find((t) => t.name === "read_result")
  expect(readResult).toBeDefined()
  expect(readResult!.defer_loading).toBeUndefined()
})
test("native deferral: load_skill's loaded line becomes a note to load the tools with tool_search; the list still never changes", async () => {
  const r = registry()
  const skill = { name: "gia", description: "giá", dir: "/s", source: "bundled" as const, body: "Làm theo các bước.", activation: "auto" as const, requires_tools: ["big/t00*"] }
  r.register(loadSkillTool(() => [skill], () => r.list().filter((d) => d.deferrable).map((d) => d.name)))
  script = [{ tool: "load_skill", input: { name: "gia" } }, { text: "Đã đọc skill." }]
  await collect(runAgent({ history: [], input: "Phân tích giá", skills: [skill], registry: r }))
  expect(new Set(bodies.map((b) => JSON.stringify(b.tools))).size).toBe(1)
  const result = resultOf(bodies[1]!, "load_skill") as unknown as { content: string | Block[] }
  const textOf = typeof result.content === "string" ? result.content : JSON.stringify(result.content)
  expect(textOf).toContain("Deferred tools this skill uses: mcp__big__t000")
  expect(textOf).toContain('tool_search "select:mcp__big__t000')
  expect(textOf).not.toContain("Tools loaded:")
  expect(textOf).toContain("Làm theo các bước.")
})

test("a model without tool search support keeps the old way: a load adds the tool to the list", async () => {
  await saveConfig({ provider: "anthropic", model: "claude-3-5-haiku", toolSearch: "on" })
  const r = registry()
  script = [{ tool: "tool_search", input: { query: "select:t007" } }, { text: "Xong." }]
  await collect(runAgent({ history: [], input: "Giá FPT?", skills: [], registry: r }))
  expect(bodies[0]!.tools!.some((t) => t.name === "mcp__big__t007")).toBe(false)
  expect(bodies[1]!.tools!.some((t) => t.name === "mcp__big__t007")).toBe(true)
  expect(JSON.stringify(bodies)).not.toContain("defer_loading")
  expect(JSON.stringify(bodies[0])).not.toContain("only loads it")
})

test("which models: Claude 4.5+ and 5.x families, by Anthropic or OpenRouter id", () => {
  expect(anthropicId("anthropic/claude-haiku-5.5")).toBe("claude-haiku-5-5")
  for (const id of ["claude-haiku-5-5", "anthropic/claude-haiku-5.5", "claude-sonnet-4-5-20250929", "anthropic/claude-opus-4.6", "claude-opus-5-5", "claude-fable-5-1"]) {
    expect({ id, ok: supportsNativeDeferral(id) }).toEqual({ id, ok: true })
  }
  for (const id of ["claude-3-5-haiku", "claude-haiku-4-5", "claude-sonnet-4-0", "anthropic/claude-3.7-sonnet"]) {
    expect({ id, ok: supportsNativeDeferral(id) }).toEqual({ id, ok: false })
  }
})

test("nativeToolResults: references only for declared deferred tools; text kept when none; already converted results are left alone", () => {
  const result = (toolName: string, value: string): ModelMessage => ({ role: "tool", content: [{ type: "tool-result", toolCallId: "c", toolName, output: { type: "text", value } }] })
  const deferred = new Set(["a", "b"])
  const [converted] = nativeToolResults([result("tool_search", "Tools loaded: a, z, b\n\n## a ...")], deferred)
  expect((converted!.content as { output: unknown }[])[0]!.output).toEqual({
    type: "content",
    value: [
      { type: "custom", providerOptions: { anthropic: { type: "tool-reference", toolName: "a" } } },
      { type: "custom", providerOptions: { anthropic: { type: "tool-reference", toolName: "b" } } },
    ],
  })
  // Idempotent: lần chạy thứ hai không thay đổi gì (các message của bước chứa cả hai dạng).
  expect(nativeToolResults([converted!], deferred)[0]).toBe(converted)
  // Không khớp: văn bản giữ nguyên.
  const none = result("tool_search", "No deferred tool matched.")
  expect(nativeToolResults([none], deferred)[0]).toBe(none)
  // load_skill: dòng đã nạp trở thành ghi chú; các kết quả khác không bị đụng tới.
  const [skill] = nativeToolResults([result("load_skill", "Tools loaded: a\nSkill folder: /s\n\nBody")], deferred)
  expect((skill!.content as { output: { value: string } }[])[0]!.output.value).toBe(`${skillToolsNote(["a"])}\nSkill folder: /s\n\nBody`)
  const other = result("mcp__x__y", "Tools loaded: a")
  expect(nativeToolResults([other], deferred)[0]).toBe(other)
})

test("native deferral: a deferred tool called before anything loaded it does not run; its result loads it, the next call runs", async () => {
  const r = registry()
  let runs = 0
  r.register({ name: "mcp__big__t099", source: "mcp:big", priority: 0, deferrable: true, description: "giá", input: { type: "object", properties: { symbol: { type: "string" } } }, readOnly: true, execute: async () => `run ${++runs}` })
  script = [
    { tool: "mcp__big__t099", input: { symbol: "FPT" } },
    { tool: "mcp__big__t099", input: { symbol: "FPT" } },
    { text: "FPT 120.000." },
  ]
  const events = await collect(runAgent({ history: [], input: "Giá FPT?", skills: [], registry: r }))
  expect(runs).toBe(1)
  expect(new Set(bodies.map((b) => JSON.stringify(b.tools))).size).toBe(1)
  // Kết quả của lời gọi đầu tiên được gửi đi dưới dạng một tool_reference, và chỉ thế thôi.
  const first = bodies[1]!.messages.flatMap((m) => (Array.isArray(m.content) ? m.content : [])).find((b) => b.type === "tool_result")
  expect(first?.content).toEqual([{ type: "tool_reference", tool_name: "mcp__big__t099" }])
  expect(first?.is_error).not.toBe(true)
  // Lịch sử giữ dòng lỗi (resume đọc lại nó là đã nạp).
  const stored = done(events).messages.flatMap((m) => (m.role === "tool" ? (m.content as { output: { type: string; value: unknown } }[]) : []))[0]!
  expect(stored.output.type).toBe("error-text")
  expect(String(stored.output.value)).toStartWith("Tools loaded: mcp__big__t099")
})

test("referencedTools: tool_search lines, references already converted, not-loaded errors; not load_skill or plain calls", async () => {
  const { referencedTools, notLoadedYet } = await import("../src/core/tools/native-deferral")
  const result = (toolName: string, output: object): ModelMessage => ({ role: "tool", content: [{ type: "tool-result", toolCallId: "c", toolName, output } as never] })
  const names = referencedTools([
    result("tool_search", { type: "text", value: "Tools loaded: a, b\n..." }),
    result("tool_search", { type: "content", value: [{ type: "custom", providerOptions: { anthropic: { type: "tool-reference", toolName: "c" } } }] }),
    result("x", { type: "error-text", value: `AI_ToolExecutionError: ${notLoadedYet("d")}` }),
    result("load_skill", { type: "text", value: "Tools loaded: e\nbody" }),
    { role: "assistant", content: [{ type: "tool-call", toolCallId: "z", toolName: "f", input: {} }] },
  ])
  expect([...names].sort()).toEqual(["a", "b", "c", "d"])
})
import { afterAll, beforeAll, beforeEach, expect, test } from "bun:test"
import { mkdtemp, rm, writeFile } from "node:fs/promises"
import os from "node:os"
import path from "node:path"
import type { ModelMessage } from "ai"
import { z } from "zod"
import { loadedTools } from "../src/core/tools/loaded"
import { chartRenderTool } from "../src/core/tools/chart/render"
import { chunkFor, sse } from "./helpers/chat"

// Thư mục state tách riêng, đặt trước khi các module core đọc nó.
const home = await mkdtemp(path.join(os.tmpdir(), "ot-agent-"))
process.env.OPENTRADING_HOME = home
// Retry không sleep trong test (retry.ts co giãn mọi khoảng chờ).
process.env.OPENTRADING_RETRY_SCALE = "0"

const text = { input: ["text"], output: ["text"] }
const CATALOG = {
  groq: {
    id: "groq",
    name: "Groq",
    env: ["GROQ_API_KEY"],
    npm: "@ai-sdk/groq",
    models: {
      tooly: { id: "tooly", name: "Tooly", tool_call: true, modalities: text },
      plain: { id: "plain", name: "Plain", tool_call: false, modalities: text },
      "openai/gpt-oss-20b": { id: "openai/gpt-oss-20b", name: "GPT OSS 20B", tool_call: true, reasoning: true, modalities: text },
    },
  },
  openrouter: {
    id: "openrouter",
    name: "OpenRouter",
    env: ["OPENROUTER_API_KEY"],
    npm: "@openrouter/ai-sdk-provider",
    models: { "deepseek/deepseek-v4.1-flash": { id: "deepseek/deepseek-v4.1-flash", name: "DeepSeek V4.1 Flash", tool_call: true, modalities: text } },
  },
  mistral: {
    id: "mistral",
    name: "Mistral",
    env: ["MISTRAL_API_KEY"],
    npm: "@ai-sdk/mistral",
    models: { "mistral-medium": { id: "mistral-medium", name: "Mistral Medium", tool_call: true, modalities: text } },
  },
}

type Body = { messages: { role: string; content?: unknown }[]; tools?: unknown[]; tool_choice?: unknown }
const bodies: Body[] = []
/** Việc model giả làm khi cuộc hội thoại chưa có tool result nào. */
let plan: { tool: string; args: object; always?: boolean; text?: string } | undefined
/** Nhiều tool call trong một lượt: gọi `script[n]` sau n tool result (trong lượt này), rồi trả lời. */
let script: { tool: string; args: object }[] | undefined
/** Giả lập gemini-2.5-flash-lite: không trả lời gì sau một tool result. */
let emptyAfterTool: "once" | "always" | undefined
/** Câu trả lời rỗng đó vẫn stream phần suy nghĩ (một model suy luận có suy nghĩ, rồi không nói gì). */
let emptyWithThoughts = false
/** Các request streaming chỉ trả lời sau khoảng trễ này (cho test bộ đếm giờ đứng). */
let answerDelayMs = 0
/** Các câu trả lời không streaming (bản tóm tắt khi nén): mỗi request một lỗi, rồi đến finish reason. */
let summaryErrors: { status: number; message: string }[] = []
let summaryFinish = "stop"
/** N request streaming đầu tiên thất bại với 429 (có thể retry) để chạy thử cơ chế retry của SDK. */
let failFirst = 0
/** Body của các lỗi 429 đó (mặc định: một giới hạn tốc độ thông thường). */
let failBody: object | undefined
/** Các request streaming đã mang tool result sẽ thất bại với 503 bấy nhiêu lần. */
let failAfterTool = 0
/** Lượng token sử dụng được báo ở chunk cuối của câu trả lời (Groq gửi nó dưới dạng x_groq.usage). */
let usage: { prompt_tokens: number; completion_tokens: number } | undefined
/** Lượng token sử dụng được báo ở các bước tool call đã viết sẵn kịch bản. */
let toolUsage: { prompt_tokens: number; completion_tokens: number } | undefined
/** Request streaming thứ n (tính từ 0) được trả lời thủ công; undefined thì rơi về các giá trị mặc định. */
let respond: ((body: Body, n: number) => Response | undefined) | undefined
const NUDGE = "Answer the user's question from the tool results above"
const TOOL_NUDGE_START = "If you still need data, call every independent tool at once"

const chunk = chunkFor("tooly")

const realFetch = globalThis.fetch
globalThis.fetch = (async (input: RequestInfo | URL, init?: RequestInit) => {
  const url = String(input instanceof Request ? input.url : input)
  if (url.endsWith("/api.json")) return Response.json(CATALOG)
  if (!url.endsWith("/chat/completions")) throw new Error(`unexpected fetch ${url}`)
  const body = JSON.parse(String(init?.body)) as Body & { stream?: boolean }
  bodies.push(body)
  if (respond && body.stream) {
    const custom = respond(body, bodies.filter((b) => (b as { stream?: boolean }).stream).length - 1)
    if (custom) return custom
  }
  if (answerDelayMs > 0 && body.stream) await new Promise((r) => setTimeout(r, answerDelayMs))
  if (failFirst > 0 && body.stream) {
    failFirst--
    return Response.json(failBody ?? { error: { message: "rate limited" } }, { status: 429 })
  }
  if (failAfterTool > 0 && body.stream && body.messages.some((m) => m.role === "tool")) {
    failAfterTool--
    return Response.json({ error: { message: "overloaded" } }, { status: 503 })
  }
  // generateText (bản tóm tắt khi nén) không stream.
  if (!body.stream) {
    const failure = summaryErrors.shift()
    if (failure) return Response.json({ error: { message: failure.message, type: "invalid_request_error" } }, { status: failure.status })
    return Response.json({
      id: "c",
      object: "chat.completion",
      created: 1,
      model: "tooly",
      choices: [{ index: 0, message: { role: "assistant", content: "Kết quả: xong." }, finish_reason: summaryFinish }],
      usage: { prompt_tokens: 1, completion_tokens: 1 },
    })
  }
  // Rẽ nhánh theo request, không theo số lần gọi: có tool result → trả lời bằng văn bản.
  const hasToolResult = body.messages.some((m) => m.role === "tool")
  // Lượt bắt đầu ở tin nhắn thật cuối cùng của người dùng; lời nhắc tool theo từng bước không được tính.
  const lastUser = body.messages.findLastIndex((m) => m.role === "user" && !JSON.stringify(m.content).includes(TOOL_NUDGE_START))
  const resultsThisTurn = body.messages.slice(lastUser + 1).filter((m) => m.role === "tool").length
  const scripted = body.tool_choice !== "none" ? script?.[resultsThisTurn] : undefined
  if (scripted) {
    const id = `call_${bodies.length}`
    return sse([
      chunk({ role: "assistant", tool_calls: [{ index: 0, id, type: "function", function: { name: scripted.tool, arguments: "" } }] }),
      chunk({ tool_calls: [{ index: 0, function: { arguments: JSON.stringify(scripted.args) } }] }),
      toolUsage ? { ...chunk({}, "tool_calls"), x_groq: { usage: toolUsage } } : chunk({}, "tool_calls"),
    ])
  }
  if (plan && body.tool_choice !== "none" && (plan.always || !hasToolResult)) {
    const id = `call_${bodies.length}`
    return sse([
      ...(plan.text ? [chunk({ role: "assistant", content: plan.text })] : []),
      chunk({ role: "assistant", tool_calls: [{ index: 0, id, type: "function", function: { name: plan.tool, arguments: "" } }] }),
      chunk({ tool_calls: [{ index: 0, function: { arguments: JSON.stringify(plan.args) } }] }),
      chunk({}, "tool_calls"),
    ])
  }
  const nudged = JSON.stringify(body.messages.at(-1)?.content ?? "").includes(NUDGE)
  if (emptyAfterTool && hasToolResult && (emptyAfterTool === "always" || !nudged)) {
    return sse([...(emptyWithThoughts ? [chunk({ reasoning: "đang nghĩ" })] : []), chunk({ role: "assistant", content: "" }), chunk({}, "stop")])
  }
  const last = usage ? { ...chunk({}, "stop"), x_groq: { usage } } : chunk({}, "stop")
  return sse([chunk({ role: "assistant", content: "Kết quả: " }), chunk({ content: "xong." }), last])
}) as typeof fetch

const { runAgent, thoughtOptions } = await import("../src/core/agent")
const { ToolRegistry } = await import("../src/core/tools/registry")
const { currentTimeTool } = await import("../src/core/tools/builtin/current-time")
const { saveConfig } = await import("../src/core/config")
const { toolSearchTool } = await import("../src/core/tools/builtin/tool-search")
const { setKey } = await import("../src/core/auth")
const { closeDanglingToolCalls } = await import("../src/core/session/store")
type AgentEvent = import("../src/core/events").AgentEvent

beforeAll(async () => {
  await setKey("groq", "gsk_test")
  await setKey("openrouter", "sk-or-test")
  await setKey("mistral", "mistral-test")
  await saveConfig({ provider: "groq", model: "tooly" })
})

afterAll(async () => {
  globalThis.fetch = realFetch
  await rm(home, { recursive: true, force: true })
})

beforeEach(async () => {
  bodies.length = 0
  respond = undefined
  plan = undefined
  script = undefined
  emptyAfterTool = undefined
  emptyWithThoughts = false
  answerDelayMs = 0
  usage = undefined
  toolUsage = undefined
  failFirst = 0
  failBody = undefined
  failAfterTool = 0
  summaryErrors = []
  summaryFinish = "stop"
  await saveConfig({ provider: "groq", model: "tooly", toolSearch: undefined, toolSearchMinTools: undefined })
})

function registry() {
  const r = new ToolRegistry()
  r.register(currentTimeTool(() => new Date("2026-09-28T02:30:00Z")))
  r.register({
    name: "boom",
    description: "always fails",
    input: z.object({}),
    readOnly: true,
    async execute() {
      throw new Error("nguồn dữ liệu sập")
    },
  })
  r.register({
    name: "hang",
    description: "waits until aborted",
    input: z.object({}),
    readOnly: true,
    execute: (_input, ctx) => new Promise((_, reject) => ctx.signal.addEventListener("abort", () => reject(new Error("aborted")))),
  })
  return r
}

async function collect(gen: AsyncGenerator<AgentEvent>, onEvent?: (e: AgentEvent) => void) {
  const events: AgentEvent[] = []
  for await (const e of gen) {
    events.push(e)
    onEvent?.(e)
  }
  return events
}

const done = (events: AgentEvent[]) => events.find((e) => e.type === "done") as Extract<AgentEvent, { type: "done" }>
const tools = (events: AgentEvent[]) => events.flatMap((e) => (e.type === "tool-start" ? [e.name] : []))

test("calls a tool, feeds the result back and answers", async () => {
  plan = { tool: "current_time", args: {} }
  const events = await collect(runAgent({ history: [], input: "Mấy giờ rồi?", skills: [], registry: registry() }))
  const types = events.map((e) => e.type)
  expect(types.indexOf("tool-start")).toBeLessThan(types.indexOf("tool-end"))
  expect(types.indexOf("tool-end")).toBeLessThan(types.indexOf("text-delta"))
  expect(types.at(-1)).toBe("done")
  const end = events.find((e) => e.type === "tool-end") as Extract<AgentEvent, { type: "tool-end" }>
  expect(end.ok).toBe(true)
  expect(end.output).toContain("28/09/2026 09:30:00")
  // Request thứ hai đã mang tool result tới model.
  expect(JSON.stringify(bodies[1]!.messages)).toContain("28/09/2026 09:30:00")
  // Lịch sử ghép cặp lời gọi với kết quả của nó.
  const roles = done(events).messages.map((m) => m.role)
  expect(roles).toEqual(["user", "assistant", "tool", "assistant"])
  // System prompt nhắc đến tool khi có gửi tool.
  expect(bodies[0]!.tools).toBeDefined()
})

test("a tool that throws is reported to the model, not raised", async () => {
  plan = { tool: "boom", args: {} }
  const events = await collect(runAgent({ history: [], input: "x", skills: [], registry: registry() }))
  const end = events.find((e) => e.type === "tool-end") as Extract<AgentEvent, { type: "tool-end" }>
  expect(end.ok).toBe(false)
  expect(end.output).toContain("nguồn dữ liệu sập")
  expect(JSON.stringify(bodies[1]!.messages)).toContain("nguồn dữ liệu sập")
  expect(events.some((e) => e.type === "error")).toBe(false)
})

test("an unknown tool name does not crash the loop", async () => {
  plan = { tool: "does_not_exist", args: {} }
  const events = await collect(runAgent({ history: [], input: "x", skills: [], registry: registry() }))
  expect(events.at(-1)!.type).toBe("done")
  expect(events.some((e) => e.type === "text-delta")).toBe(true)
  expect(bodies.length).toBeGreaterThanOrEqual(2)
})

test("hitting the step limit forces a final answer without tools", async () => {
  plan = { tool: "current_time", args: {}, always: true }
  const events = await collect(runAgent({ history: [], input: "x", skills: [], registry: registry(), maxSteps: 3 }))
  expect(bodies).toHaveLength(3)
  expect(bodies[2]!.tool_choice).toBe("none")
  expect(bodies[2]!.tools).toBeDefined()
  expect(events.some((e) => e.type === "notice" && e.text.includes("3 bước"))).toBe(true)
  expect(events.some((e) => e.type === "text-delta")).toBe(true)
})

test("the step limit comes from config.maxSteps when the caller does not set one", async () => {
  plan = { tool: "current_time", args: {}, always: true }
  await saveConfig({ provider: "groq", model: "tooly", maxSteps: 5 })
  try {
    const events = await collect(runAgent({ history: [], input: "x", skills: [], registry: registry() }))
    expect(bodies).toHaveLength(5)
    expect(bodies[4]!.tool_choice).toBe("none")
    expect(events.some((e) => e.type === "notice" && e.text.includes("5 bước"))).toBe(true)
  } finally {
    await saveConfig({ maxSteps: undefined })
  }
})

test("without a configured cap the turn is not limited to 10 steps", async () => {
  script = Array.from({ length: 12 }, () => ({ tool: "current_time", args: {} }))
  const events = await collect(runAgent({ history: [], input: "x", skills: [], registry: registry() }))
  expect(bodies).toHaveLength(13)
  expect(events.some((e) => e.type === "notice" && e.text.includes("bước gọi tool"))).toBe(false)
  expect(done(events).outcome).toBe("completed")
})

test("a per-minute 429 is retried until success, and every wait is shown", async () => {
  plan = { tool: "current_time", args: {} }
  failFirst = 2 // hai lần 429, lần thử thứ ba thành công
  const events = await collect(runAgent({ history: [], input: "x", skills: [], registry: registry() }))
  expect(events.some((e) => e.type === "error")).toBe(false)
  expect(done(events).outcome).toBe("completed")
  // 3 lần thử cho bước đầu tiên, rồi đến bước trả lời: các bước trước không bao giờ chạy lại.
  expect(bodies).toHaveLength(4)
  const retries = events.filter((e) => e.type === "retry")
  expect(retries.map((e) => e.type === "retry" && `${e.attempt}/${e.max}`)).toEqual(["1/2", "2/2"])
  expect(tools(events)).toEqual(["current_time"])
})

test("a daily-quota 429 is not retried and says so", async () => {
  failFirst = 1
  failBody = { error: { code: 429, message: "quota", status: "RESOURCE_EXHAUSTED", details: [{ violations: [{ quotaId: "GenerateRequestsPerDayPerProjectPerModel-FreeTier" }] }] } }
  const events = await collect(runAgent({ history: [], input: "x", skills: [], registry: registry() }))
  expect(bodies).toHaveLength(1)
  expect(events.some((e) => e.type === "retry")).toBe(false)
  const error = events.find((e) => e.type === "error")
  expect(error?.type === "error" && error.message).toContain("hết quota trong ngày")
})

test("a failure after a tool ran retries only the failed request", async () => {
  plan = { tool: "current_time", args: {} }
  failAfterTool = 1 // bước trả lời thất bại một lần với 503
  const events = await collect(runAgent({ history: [], input: "x", skills: [], registry: registry() }))
  expect(done(events).outcome).toBe("completed")
  // bước tool một lần, bước trả lời hai lần; current_time chạy một lần.
  expect(bodies).toHaveLength(3)
  expect(tools(events)).toEqual(["current_time"])
})

test("each round of tool results gets one unstored nudge; the last step gets only the summary prompt", async () => {
  plan = { tool: "current_time", args: {}, always: true }
  const events = await collect(runAgent({ history: [], input: "x", skills: [], registry: registry(), maxSteps: 4 }))
  const nudges = (b: Body) => b.messages.filter((m) => m.role === "user" && JSON.stringify(m.content).includes(TOOL_NUDGE_START)).length
  expect(bodies).toHaveLength(4)
  expect(nudges(bodies[0]!)).toBe(0) // chưa có tool result
  expect(nudges(bodies[1]!)).toBe(1)
  expect(nudges(bodies[2]!)).toBe(1) // không được mang sang từ bước trước
  expect(bodies[1]!.messages.at(-1)!.role).toBe("user")
  expect(bodies[1]!.tools).toBeDefined()
  expect(nudges(bodies[3]!)).toBe(0)
  expect(bodies[3]!.tool_choice).toBe("none")
  expect(JSON.stringify(done(events).messages)).not.toContain(TOOL_NUDGE_START)
})

const lastUserText = (b: Body) => JSON.stringify(b.messages.at(-1)?.content ?? "")

function failingSource(failures = Infinity) {
  const r = registry()
  let calls = 0
  r.register({
    name: "mcp__ot__source",
    description: "a data tool",
    input: z.object({}),
    readOnly: true,
    async execute() {
      if (++calls > failures) return "98.5"
      throw new Error('MCP server "ot" lỗi tạm thời (HTTP 502). Đã thử lại 2 lần.')
    },
  })
  return r
}

test("a data gap reaches the model in the one tail of the step, is never stored, and ends the turn on record", async () => {
  script = [{ tool: "mcp__ot__source", args: {} }]
  const events = await collect(runAgent({ history: [], input: "x", skills: [], registry: failingSource() }))
  const tail = bodies[1]!.messages.at(-1)!
  expect(tail.role).toBe("user")
  expect(lastUserText(bodies[1]!)).toContain("has not got data from: source")
  expect(lastUserText(bodies[1]!)).toContain(TOOL_NUDGE_START)
  expect(bodies[1]!.messages.filter((m) => m.role === "user")).toHaveLength(2)
  expect(done(events).dataGaps).toEqual(["source"])
  expect(JSON.stringify(done(events).messages)).not.toContain("chưa lấy được dữ liệu")
})

test("a repeat that works clears the gap", async () => {
  script = [
    { tool: "mcp__ot__source", args: {} },
    { tool: "mcp__ot__source", args: {} },
  ]
  const events = await collect(runAgent({ history: [], input: "x", skills: [], registry: failingSource(1) }))
  expect(lastUserText(bodies[2]!)).not.toContain("chưa lấy được dữ liệu")
  expect(done(events).dataGaps).toBeUndefined()
})

test("an alternative the server named clears the gap, through the output the model really gets", async () => {
  const r = registry()
  const data = { description: "a data tool", input: z.object({}), readOnly: true, source: "mcp:ot", sourceEnvelope: true }
  r.register({ ...data, name: "mcp__ot__source", execute: async () => JSON.stringify({ data: {}, availability: "unavailable", alternatives: ["other"] }) })
  r.register({ ...data, name: "mcp__ot__other", execute: async () => "98.5" })
  script = [
    { tool: "mcp__ot__source", args: {} },
    { tool: "mcp__ot__other", args: {} },
  ]
  const events = await collect(runAgent({ history: [], input: "x", skills: [], registry: r }))
  expect(lastUserText(bodies[1]!)).toContain("has not got data from: source")
  expect(lastUserText(bodies[2]!)).not.toContain("chưa lấy được dữ liệu")
  expect(done(events).dataGaps).toBeUndefined()
})

test("a run of failed steps is told once, then tools go off and the turn answers", async () => {
  plan = { tool: "boom", args: {}, always: true }
  const events = await collect(runAgent({ history: [], input: "x", skills: [], registry: registry() }))
  expect(bodies).toHaveLength(9)
  expect(bodies.filter((b) => lastUserText(b).includes("steps in a row returned nothing but errors. Try another way"))).toHaveLength(1)
  expect(lastUserText(bodies[4]!)).toContain("4 steps in a row")
  expect(bodies[7]!.tool_choice).not.toBe("none")
  expect(bodies[8]!.tool_choice).toBe("none")
  expect(lastUserText(bodies[8]!)).toContain("tools are off for this step")
  expect(done(events).outcome).toBe("completed")
  expect(JSON.stringify(done(events).messages)).not.toContain("tools are off for this step")
})

test("eval thresholds nudge at two failures and turn tools off at four", async () => {
  plan = { tool: "boom", args: {}, always: true }
  const policy: { action: string; streak: number; step: number }[] = []
  await collect(runAgent({ history: [], input: "x", skills: [], registry: registry(), maxSteps: 12, failureThresholds: { nudge: 2, stop: 4 }, onFailurePolicy: (event) => policy.push(event) }))
  expect(lastUserText(bodies[2]!)).toContain("2 steps in a row")
  expect(bodies[3]!.tool_choice).not.toBe("none")
  expect(bodies[4]!.tool_choice).toBe("none")
  expect(policy).toEqual([{ action: "nudge", streak: 2, step: 2 }, { action: "stop", streak: 4, step: 4 }])
})

test("a successful step resets the eval failure streak", async () => {
  respond = (body, n) => {
    if (body.tool_choice === "none") return answer("done")
    return toolCall(n === 2 ? "current_time" : "boom", {}, `call_${n}`)
  }
  const policy: { action: string; streak: number; step: number }[] = []
  await collect(runAgent({ history: [], input: "x", skills: [], registry: registry(), maxSteps: 12, failureThresholds: { nudge: 2, stop: 4 }, onFailurePolicy: (event) => policy.push(event) }))
  expect(policy).toEqual([
    { action: "nudge", streak: 2, step: 2 },
    { action: "nudge", streak: 2, step: 5 },
    { action: "stop", streak: 4, step: 7 },
  ])
})

test("a run that must end in its final tool still can when its steps keep failing", async () => {
  plan = { tool: "boom", args: {}, always: true }
  respond = (_body, n) =>
    n === 8
      ? sse([
          chunk({ role: "assistant", tool_calls: [{ index: 0, id: "final", type: "function", function: { name: "current_time", arguments: "" } }] }),
          chunk({ tool_calls: [{ index: 0, function: { arguments: "{}" } }] }),
          chunk({}, "tool_calls"),
        ])
      : undefined
  const events = await collect(runAgent({ history: [], input: "x", skills: [], registry: registry(), finalTool: "current_time" }))
  expect(bodies[8]!.tool_choice).toMatchObject({ type: "function" })
  expect(tools(events).at(-1)).toBe("current_time")
  expect(done(events).outcome).toBe("completed")
})

test("aborting mid-tool leaves no dangling tool call in history", async () => {
  plan = { tool: "hang", args: {} }
  const controller = new AbortController()
  const events = await collect(runAgent({ history: [], input: "x", skills: [], registry: registry(), signal: controller.signal }), (e) => {
    if (e.type === "tool-start") setTimeout(() => controller.abort(), 20)
  })
  const messages = done(events).messages
  // Lời gọi đã bắt đầu được giữ lại (công việc không bị mất) và được đóng lại, để các provider chấp nhận lịch sử.
  expect(messages.map((m) => m.role)).toEqual(["user", "assistant", "tool", "assistant"])
  expect(JSON.stringify(messages)).toContain("tool-call")
  expect(closeDanglingToolCalls(messages).patched).toBe(0)
})

test("an empty answer after a tool result is retried once with tools disabled", async () => {
  plan = { tool: "current_time", args: {} }
  emptyAfterTool = "once"
  const events = await collect(runAgent({ history: [], input: "x", skills: [], registry: registry() }))
  expect(bodies).toHaveLength(3)
  expect(bodies[2]!.tool_choice).toBe("none")
  expect(bodies[2]!.tools).toBeDefined()
  expect(events.filter((e) => e.type === "text-delta").map((e) => (e as { text: string }).text).join("")).toBe("Kết quả: xong.")
  const messages = done(events).messages
  // Lời nhắc không được giữ trong lịch sử; câu trả lời rỗng được thay bằng câu trả lời thật.
  expect(JSON.stringify(messages)).not.toContain(NUDGE)
  expect(messages.map((m) => m.role)).toEqual(["user", "assistant", "tool", "assistant"])
  expect(JSON.stringify(messages.at(-1)!.content)).toContain("Kết quả: xong.")
  expect(done(events).recoveries).toEqual([{ kind: "empty", attempt: 1 }])
})

test("a model that stays silent gets a visible notice, not a blank turn", async () => {
  plan = { tool: "current_time", args: {} }
  emptyAfterTool = "always"
  const events = await collect(runAgent({ history: [], input: "x", skills: [], registry: registry() }))
  // Tắt tool ngay sau các kết quả, rồi bật tool; khi lượt đã có dữ liệu, thêm một lần cứu cuối chỉ-trả-lời
  // với tool tắt (bản sửa pilot or15), rồi đến thông báo.
  expect(bodies).toHaveLength(5)
  expect(bodies[2]!.tool_choice).toBe("none")
  expect(bodies[3]!.tool_choice).not.toBe("none")
  expect(bodies[4]!.tool_choice).toBe("none")
  expect(done(events).unanswered).toBe(true)
  expect(events.some((e) => e.type === "notice" && e.text.includes("không trả lời sau khi gọi tool"))).toBe(true)
  expect(done(events).messages.map((m) => m.role)).toEqual(["user", "assistant", "tool", "assistant"])
  // Một lần dừng thông thường không có gì cần giải thích: không có "Lý do" trong thông báo, lưu placeholder thường.
  expect(events.some((e) => e.type === "notice" && e.text.includes("Lý do từ provider"))).toBe(false)
  expect(done(events).messages.at(-1)).toMatchObject({ role: "assistant", content: "(không có câu trả lời)" })
})

test("rate-limit errors wrapped in RetryError still read as quota errors", async () => {
  const { describeError } = await import("../src/core/chat")
  const quota = Object.assign(new Error("quota"), { name: "AI_APICallError", statusCode: 429 })
  const wrapped = Object.assign(new Error("Failed after 3 attempts. Last error: quota"), { name: "AI_RetryError", lastError: quota })
  expect(describeError(wrapped)).toContain("Hết quota")
})

test("context rides on the first user message; reminders are kept in history, the profile is not", async () => {
  // Một dấu hiệu không xuất hiện ở đâu khác (bản thân prompts/style.md có nhắc tới "bear case").
  await writeFile(path.join(home, "INVESTOR.md"), "# Hồ sơ\nHO-SO-DAU-TU-MARKER: không dùng margin.")
  const monday = (hhmm: string) => new Date(`2026-09-28T${hhmm}:00+07:00`)
  try {
    const first = await collect(runAgent({ history: [], input: "câu 1", skills: [], registry: registry(), now: monday("10:00") }))
    const turn1 = done(first)
    // Request 1: không có hai tin nhắn người dùng liền nhau; hồ sơ đi kèm phần tiền tố
    // system tĩnh (được đánh dấu cache) thay vì nằm trong tin nhắn người dùng đầu tiên.
    const roles1 = bodies[0]!.messages.map((m) => m.role).filter((r) => r !== "system")
    expect(roles1).toEqual(["user"])
    const systemMsg = JSON.stringify(bodies[0]!.messages.find((m) => m.role === "system"))
    expect(systemMsg).toContain("HO-SO-DAU-TU-MARKER")
    const firstUser = JSON.stringify(bodies[0]!.messages.find((m) => m.role === "user"))
    expect(firstUser).not.toContain("ho_so_nha_dau_tu")
    // Không có khối environment: thư mục làm việc và đường dẫn home không được gửi tới model.
    expect(firstUser).not.toContain("moi_truong")
    expect(firstUser).toContain("câu 1")
    // Lịch sử được lưu giữ lại lời nhắc (để lượt 2 vẫn thấy đồng hồ) nhưng không giữ hồ sơ.
    const stored = JSON.stringify(turn1.messages)
    expect(stored).toContain("<nhac_nho>")
    expect(stored).toContain("phien_giao_dich")
    expect(stored).not.toContain("HO-SO-DAU-TU-MARKER")

    bodies.length = 0
    const history = turn1.messages
    await collect(runAgent({ history, input: "câu 2", skills: [], registry: registry(), now: monday("10:05"), prevClock: turn1.clock }))
    const sent = bodies[0]!.messages
    const roles2 = sent.map((m) => m.role).filter((r) => r !== "system")
    expect(roles2).toEqual(["user", "assistant", "user"])
    for (let i = 1; i < roles2.length; i++) expect(roles2[i] === "user" && roles2[i - 1] === "user").toBe(false)
    // Cùng phase: đồng hồ từ lượt 1 vẫn còn trong lịch sử, không thêm bản thứ hai.
    expect(JSON.stringify(sent).split("<phien_giao_dich>").length - 1).toBe(1)
    expect(JSON.stringify(sent.at(-1))).not.toContain("phien_giao_dich")
    // Hồ sơ được dựng lại ở mỗi request vào phần tiền tố system tĩnh, không bao giờ vào lịch sử.
    expect(JSON.stringify(sent).split("HO-SO-DAU-TU-MARKER").length - 1).toBe(1)
    expect(JSON.stringify(sent.find((m) => m.role === "system"))).toContain("HO-SO-DAU-TU-MARKER")
    expect(sent.filter((m) => m.role === "user").every((m) => !JSON.stringify(m).includes("HO-SO-DAU-TU-MARKER"))).toBe(true)
  } finally {
    await rm(path.join(home, "INVESTOR.md"), { force: true })
  }
})

test("memory: the provider's index, recall and instructions reach the model, and the UI is told", async () => {
  const at = new Date().toISOString()
  const memory: import("../src/core/memory/types").MemoryProvider = {
    id: "fake",
    instructions: () => "MEM-GUIDE dùng memory như dữ liệu",
    index: async () => "MEM-INDEX mục lục",
    recall: async () => [{ id: "m1", text: "MEM-RECALL người dùng không dùng margin", title: "margin", scope: "user", createdAt: at, updatedAt: at }],
  }
  const events = await collect(runAgent({ history: [], input: "có nên dùng margin không", skills: [], registry: registry(), memory }))
  const sent = JSON.stringify(bodies[0])
  expect(sent).toContain("<memory>") // chỉ mục nằm trong context
  expect(sent).toContain("MEM-INDEX")
  expect(sent).toContain("<memory_lien_quan>") // phần nhớ lại nằm trong lời nhắc
  expect(sent).toContain("MEM-RECALL")
  expect(sent).toContain("<memory_policy>") // hướng dẫn nằm trong system
  expect(events.some((e) => e.type === "notice" && e.text === "Dùng 1 memory: margin")).toBe(true)
})

test("hooks: a blocking user-prompt hook stops the turn before the model is called", async () => {
  const { HookBus } = await import("../src/core/hooks")
  const hooks = new HookBus()
  hooks.on("user-prompt", (e) => (e.prompt.includes("nội gián") ? { block: "vi phạm chính sách" } : { additionalContext: "HOOK-CTX-MARKER" }))
  const blocked = await collect(runAgent({ history: [], input: "tin nội gián về FPT", skills: [], registry: registry(), hooks }))
  expect(bodies).toHaveLength(0)
  expect(blocked.some((e) => e.type === "notice" && e.text.includes("vi phạm chính sách"))).toBe(true)
  expect(done(blocked).messages).toEqual([])

  const turnEnds: number[] = []
  hooks.on("turn-end", (e) => void turnEnds.push(e.messages.length))
  await collect(runAgent({ history: [], input: "xin chào", skills: [], registry: registry(), hooks }))
  expect(JSON.stringify(bodies[0])).toContain("HOOK-CTX-MARKER")
  await new Promise((r) => setTimeout(r, 10))
  expect(turnEnds).toEqual([2])
})

test("models without tool support get no tools", async () => {
  await saveConfig({ provider: "groq", model: "plain" })
  plan = { tool: "current_time", args: {} }
  const events = await collect(runAgent({ history: [], input: "x", skills: [], registry: registry() }))
  expect(bodies[0]!.tools).toBeUndefined()
  expect(events.some((e) => e.type === "notice")).toBe(true)
})

test("more tools than the provider allows: capped at 128, MCP after native, told once", async () => {
  await saveConfig({ toolSearch: "off" })
  const r = bigRegistry(130)
  const first = await collect(runAgent({ history: [], input: "chào", skills: [], registry: r }))
  expect(bodies.at(-1)!.tools).toHaveLength(128)
  const names = (bodies.at(-1)!.tools as { function: { name: string } }[]).map((t) => t.function.name)
  expect(names).toContain("current_time") // tool gốc không bao giờ là những tool bị bỏ
  const notice = first.find((e) => e.type === "notice" && e.text.includes("tối đa 128 tool"))
  expect(notice && "text" in notice && notice.text).toContain("6 tool của big")
  const second = await collect(runAgent({ history: [], input: "chào", skills: [], registry: r }))
  expect(second.some((e) => e.type === "notice" && e.text.includes("tối đa"))).toBe(false)
})

test("images in history never reach a model that cannot see them", async () => {
  const history = [
    { role: "user" as const, content: "chụp màn hình" },
    { role: "assistant" as const, content: [{ type: "tool-call" as const, toolCallId: "s1", toolName: "current_time", input: {} }] },
    {
      role: "tool" as const,
      content: [
        {
          type: "tool-result" as const,
          toolCallId: "s1",
          toolName: "current_time",
          output: { type: "content" as const, value: [{ type: "text" as const, text: "đã chụp" }, { type: "file" as const, mediaType: "image/png", data: { type: "data" as const, data: "QUJDREVGRw==" } }] },
        },
      ],
    },
    { role: "assistant" as const, content: "Đây là ảnh." },
  ]
  await collect(runAgent({ history, input: "tiếp", skills: [], registry: registry() }))
  const sent = JSON.stringify(bodies.at(-1)!.messages)
  expect(sent).not.toContain("QUJDREVGRw==")
  expect(sent).toContain("đã chụp")
  expect(sent).toContain("image image/png")
})

/** registry() + tool_search + `n` tool MCP có thể hoãn mcp__big__t000… lặp lại input của chúng. */
function bigRegistry(n: number) {
  const r = registry()
  r.register(toolSearchTool(r))
  for (let i = 0; i < n; i++) {
    const name = `mcp__big__t${String(i).padStart(3, "0")}`
    r.register({
      name,
      source: "mcp:big",
      priority: 0,
      deferrable: true,
      description: i === 7 ? "Lịch sử giá cổ phiếu theo ngày" : "x",
      input: { type: "object", properties: { symbol: { type: "string" } } },
      readOnly: true,
      execute: async (input) => `${name} ${JSON.stringify(input)}`,
    })
  }
  return r
}

const toolNames = (body: Body | undefined) => ((body?.tools ?? []) as { function: { name: string } }[]).map((t) => t.function.name)
const systemText = (body: Body | undefined) => JSON.stringify(body?.messages.filter((m) => m.role === "system") ?? [])
const ends = (events: AgentEvent[]) => events.filter((e) => e.type === "tool-end") as Extract<AgentEvent, { type: "tool-end" }>[]

test("tool search: many MCP tools go out by name only; a loaded tool is callable at the next step", async () => {
  const r = bigRegistry(130)
  script = [
    { tool: "tool_search", args: { query: "select:t001,big/t002" } },
    { tool: "mcp__big__t001", args: { symbol: "FPT" } },
  ]
  const events = await collect(runAgent({ history: [], input: "giá FPT", skills: [], registry: r }))
  // Request đầu tiên: các tool có sẵn + tool_search, không có schema MCP; các tên nằm trong <tool_hoan>.
  expect(toolNames(bodies[0])).toContain("tool_search")
  expect(toolNames(bodies[0]).some((n) => n.startsWith("mcp__big__"))).toBe(false)
  expect(systemText(bodies[0])).toContain("tool_hoan")
  expect(systemText(bodies[0])).toContain("big (130): t000, t001")
  expect(events.some((e) => e.type === "notice" && e.text.includes("Đang hoãn 130 tool (130 MCP của big)"))).toBe(true)
  // tool_search đã nạp hai tool; ngay bước kế tiếp khai báo đúng hai tool đó.
  expect(ends(events)[0]!.output.split("\n")[0]).toBe("Tools loaded: mcp__big__t001, mcp__big__t002")
  expect(toolNames(bodies[1])).toEqual(expect.arrayContaining(["mcp__big__t001", "mcp__big__t002"]))
  expect(toolNames(bodies[1])).not.toContain("mcp__big__t003")
  expect(ends(events)[1]).toMatchObject({ ok: true, output: 'mcp__big__t001 {"symbol":"FPT"}' })

  // Lượt kế tiếp: các tool đã nạp vẫn còn, được khôi phục chỉ từ lịch sử.
  const history = done(events).messages
  bodies.length = 0
  script = undefined
  const next = await collect(runAgent({ history, input: "còn VCB?", skills: [], registry: r }))
  expect(next.some((e) => e.type === "notice" && e.text.includes("Đang hoãn"))).toBe(false)
  expect(toolNames(bodies[0])).toEqual(expect.arrayContaining(["mcp__big__t001", "mcp__big__t002"]))
  expect(toolNames(bodies[0])).not.toContain("mcp__big__t003")
})

test("tool search: keyword search finds tools by description, ignoring diacritics", async () => {
  const r = bigRegistry(60)
  script = [{ tool: "tool_search", args: { query: "lich su gia" } }]
  const events = await collect(runAgent({ history: [], input: "x", skills: [], registry: r }))
  expect(ends(events)[0]!.output.split("\n")[0]).toBe("Tools loaded: mcp__big__t007")
  expect(ends(events)[0]!.output).toContain("- symbol (string)")
  expect(toolNames(bodies[1])).toContain("mcp__big__t007")
})

test("tool search: a deferred tool written with a :: separator loads like its real name", async () => {
  const r = bigRegistry(60)
  script = [{ tool: "mcp__big::t005", args: { symbol: "HPG" } }]
  const events = await collect(runAgent({ history: [], input: "x", skills: [], registry: r }))
  expect(ends(events)[0]!.output.startsWith("Tools loaded: mcp__big__t005\n")).toBe(true)
  expect(toolNames(bodies[1])).toContain("mcp__big__t005")
})

test("tool search: calling a deferred tool before loading it loads it — the error says call again, with its parameters", async () => {
  const r = bigRegistry(60)
  // Một tên ngắn từ <tool_hoan>: nó không thể chạy ở bước này (chỉ tool đang hoạt động mới chạy được), nhưng
  // lời gọi sẽ nạp đầy đủ tool, nên bước sau khai báo nó và model gọi lại nó.
  script = [{ tool: "t005", args: { symbol: "HPG" } }]
  const events = await collect(runAgent({ history: [], input: "x", skills: [], registry: r }))
  const end = ends(events)[0]!
  expect(end.ok).toBe(false)
  expect(end.output.startsWith("Tools loaded: mcp__big__t005\nTool mcp__big__t005 was not in this step")).toBe(true)
  expect(end.output).toContain("## mcp__big__t005")
  expect(end.output).not.toContain("AI_")
  expect(toolNames(bodies[1])).toContain("mcp__big__t005")
  const sent = JSON.stringify(bodies[1]!.messages)
  expect(sent).toContain("make the same call again")
  expect(sent).not.toContain("AI_ToolCallRepairError")
  expect(sent).not.toContain("Error repairing tool call")
  expect(events.at(-1)!.type).toBe("done")
  // Lịch sử đã lưu cũng sạch, và vẫn nạp tool đó ở lượt sau.
  const saved = done(events).messages
  expect(JSON.stringify(saved)).not.toContain("AI_")
  expect(loadedTools(saved)).toContain("mcp__big__t005")
})

test("tool search: the exact name of a deferred tool is loaded by the call itself", async () => {
  const r = bigRegistry(60)
  script = [{ tool: "mcp__big__t007", args: { symbol: "HPG" } }]
  const events = await collect(runAgent({ history: [], input: "x", skills: [], registry: r }))
  expect(ends(events)[0]!.output).toContain("make the same call again with the name mcp__big__t007")
  expect(toolNames(bodies[1])).toContain("mcp__big__t007")
})

test("a call by a tool name #278 folded away runs as the new tool, its old arguments mapped", async () => {
  const r = registry()
  r.register(chartRenderTool())
  // chart_depth nhận `depth`; chart_render nhận `levels` (ở đây 1 mức mỗi phía).
  const book = { bids: [{ price: 10, volume: 5 }, { price: 9.9, volume: 3 }], asks: [{ price: 10.1, volume: 4 }, { price: 10.2, volume: 2 }], depth: 1 }
  script = [{ tool: "chart_depth", args: book }]
  const events = await collect(runAgent({ history: [], input: "x", skills: [], registry: r }))
  const end = ends(events)[0]!
  expect(end.ok).toBe(true)
  expect(end.output).toContain("10.1")
  expect(end.output).not.toContain("10.2")
})

test("a call by a folded-away name whose new tool is deferred loads it and names the field to pass", async () => {
  const r = bigRegistry(60)
  r.register(chartRenderTool())
  script = [{ tool: "chart_compare", args: { from_calls: ["r1", "r2"] } }]
  const events = await collect(runAgent({ history: [], input: "x", skills: [], registry: r }))
  const end = ends(events)[0]!
  expect(end.ok).toBe(false)
  expect(end.output.startsWith("Tools loaded: chart_render\n")).toBe(true)
  expect(end.output).toContain('kind="compare"')
  expect(toolNames(bodies[1])).toContain("chart_render")
})

test("tool search: sessions saved with the SDK's raw error strings still load the tool", () => {
  const old: ModelMessage[] = [
    { role: "assistant", content: [{ type: "tool-call", toolCallId: "c1", toolName: "t005", input: {} }] },
    {
      role: "tool",
      content: [
        {
          type: "tool-result",
          toolCallId: "c1",
          toolName: "t005",
          output: { type: "error-text", value: "AI_ToolCallRepairError: Error repairing tool call: Error: Đã nạp tool: mcp__big__t005\nTool …" },
        },
      ],
    },
  ]
  expect(loadedTools(old)).toContain("mcp__big__t005")
})

test("tool search: an unknown name tells the model to search first", async () => {
  const r = bigRegistry(60)
  script = [{ tool: "khong_co_tool_nay", args: {} }]
  const events = await collect(runAgent({ history: [], input: "x", skills: [], registry: r }))
  expect(ends(events)[0]!.ok).toBe(false)
  expect(JSON.stringify(bodies[1]!.messages)).toContain("tool_search")
  expect(events.at(-1)!.type).toBe("done")
})

test("tool search: few MCP tools are sent directly in auto mode; 'on' defers them anyway", async () => {
  const r = bigRegistry(5)
  await collect(runAgent({ history: [], input: "x", skills: [], registry: r }))
  expect(toolNames(bodies[0])).toContain("mcp__big__t004")
  expect(systemText(bodies[0])).not.toContain("Các tool dưới đây đang hoãn")
  await saveConfig({ toolSearch: "on" })
  bodies.length = 0
  await collect(runAgent({ history: [], input: "x", skills: [], registry: r }))
  expect(toolNames(bodies[0])).not.toContain("mcp__big__t004")
})

test("tool search: alwaysLoad tools are never deferred", async () => {
  const r = bigRegistry(60)
  r.register({ ...r.get("mcp__big__t010")!, name: "mcp__core__quote", source: "mcp:core", deferrable: false })
  await collect(runAgent({ history: [], input: "x", skills: [], registry: r }))
  expect(toolNames(bodies[0])).toContain("mcp__core__quote")
  expect(toolNames(bodies[0])).not.toContain("mcp__big__t010")
})

test("tool search: the forced last step keeps loaded tools declared", async () => {
  const r = bigRegistry(60)
  script = [
    { tool: "tool_search", args: { query: "select:t003" } },
    { tool: "mcp__big__t003", args: {} },
    { tool: "mcp__big__t003", args: {} },
  ]
  await collect(runAgent({ history: [], input: "x", skills: [], registry: r, maxSteps: 3 }))
  expect(bodies[2]!.tool_choice).toBe("none")
  expect(toolNames(bodies[2])).toContain("mcp__big__t003")
})

test("tool search: load_skill loads the skill's deferred tools for the next step", async () => {
  const { loadSkillTool } = await import("../src/core/tools/builtin/load-skill")
  const r = bigRegistry(60)
  const skill = { name: "gia", description: "giá", dir: "/s", source: "bundled" as const, body: "Làm theo", activation: "auto" as const, requires_tools: ["big/t01*"] }
  r.register(loadSkillTool(() => [skill], () => r.list().filter((d) => d.deferrable).map((d) => d.name)))
  script = [{ tool: "load_skill", args: { name: "gia" } }]
  await collect(runAgent({ history: [], input: "x", skills: [skill], registry: r }))
  expect(toolNames(bodies[0])).not.toContain("mcp__big__t012")
  expect(toolNames(bodies[1])).toEqual(expect.arrayContaining(["mcp__big__t010", "mcp__big__t019"]))
  expect(toolNames(bodies[1])).not.toContain("mcp__big__t020")
  // Skill được liệt kê dù các tool của nó chỉ đang bị hoãn.
  expect(systemText(bodies[0])).toContain("- gia:")
})

test("MCP server instructions reach the system prompt", async () => {
  await collect(
    runAgent({ history: [], input: "x", skills: [], registry: registry(), serverInstructions: () => [{ server: "ot", text: "HUONG-DAN-OT" }] }),
  )
  expect(systemText(bodies[0])).toContain("HUONG-DAN-OT")
})

test("a todo_write the tool rejects is recorded as an error, so the list comes from the next valid call", async () => {
  const { todoWriteTool } = await import("../src/core/tools/builtin/todo-write")
  const { currentTodos } = await import("../src/core/tools/todos")
  const r = registry()
  r.register(todoWriteTool())
  const bad = [
    { content: "A", status: "in_progress" },
    { content: "B", status: "in_progress" },
  ]
  const good = [
    { content: "A", status: "in_progress" as const },
    { content: "B", status: "pending" as const },
  ]
  script = [{ tool: "todo_write", args: { todos: bad } }]
  const rejected = await collect(runAgent({ history: [], input: "x", skills: [], registry: r }))
  expect(ends(rejected)[0]).toMatchObject({ ok: false })
  expect(currentTodos(done(rejected).messages)).toEqual([])

  bodies.length = 0
  script = [
    { tool: "todo_write", args: { todos: bad } },
    { tool: "todo_write", args: { todos: good } },
  ]
  const fixed = await collect(runAgent({ history: [], input: "x", skills: [], registry: r }))
  // Danh sách có hiệu lực trước câu trả lời là danh sách của lời gọi hợp lệ.
  expect(currentTodos(done(fixed).messages.slice(0, -1))).toEqual(good)
  // Model đã trả lời khi nó vẫn còn mở: bị thu hồi, các mục của nó được ghi là chưa xác nhận, không bao giờ là đã xong.
  const { harnessMarks } = await import("../src/core/tools/todos")
  expect(currentTodos(done(fixed).messages)).toEqual([])
  expect(harnessMarks(done(fixed).messages.at(-1)!).retiredTodos).toEqual(good)
  expect(fixed.some((e) => e.type === "notice" && e.text.includes("CHƯA được xác nhận là xong"))).toBe(true)
})

test("done carries the context size: provider usage of the last step, else an estimate", async () => {
  usage = { prompt_tokens: 1_234, completion_tokens: 56 }
  const measured = done(await collect(runAgent({ history: [], input: "x", skills: [], registry: registry() })))
  expect(measured.usage).toEqual({ contextTokens: 1_290, estimated: false, total: { input: 1_234, output: 56 } })
  usage = undefined
  const guessed = done(await collect(runAgent({ history: [], input: "x", skills: [], registry: registry() })))
  expect(guessed.usage?.estimated).toBe(true)
  expect(guessed.usage!.contextTokens).toBeGreaterThan(100) // system prompt + schema của tool
})

test("near the threshold mid-turn, later steps go out with old tool results pruned; history is untouched", async () => {
  const { PRUNED_TEXT } = await import("../src/core/compact")
  const oldTurn = (n: number): ModelMessage[] => [
    { role: "user", content: `câu ${n}` },
    { role: "assistant", content: [{ type: "tool-call", toolCallId: `old${n}`, toolName: "current_time", input: {} }] },
    { role: "tool", content: [{ type: "tool-result", toolCallId: `old${n}`, toolName: "current_time", output: { type: "text", value: `CU-${n}-${"x".repeat(2_000)}` } }] },
    { role: "assistant", content: `trả lời ${n}` },
  ]
  const history = [...oldTurn(1), ...oldTurn(2)]
  script = [{ tool: "current_time", args: {} }]
  toolUsage = { prompt_tokens: 9_000, completion_tokens: 10 }
  usage = { prompt_tokens: 4_500, completion_tokens: 20 }
  const events = await collect(runAgent({ history, input: "x", skills: [], registry: registry(), compactAt: 5_000 }))
  // Câu trả lời được đo trên request đã cắt tỉa; lịch sử vẫn giữ kết quả đã cắt tỉa
  // (~500 token), nên kích thước được báo cộng lại phần đó và lượt kế tiếp sẽ nén.
  expect(done(events).usage!.contextTokens).toBeGreaterThan(4_520 + 400)
  // Request đầu tiên như trước; bước sau một request 9k token sẽ cắt tỉa phần nằm ngoài 2 lượt cuối.
  expect(JSON.stringify(bodies[0]!.messages)).toContain("CU-1-")
  expect(JSON.stringify(bodies[1]!.messages)).not.toContain("CU-1-")
  expect(JSON.stringify(bodies[1]!.messages)).toContain(PRUNED_TEXT)
  expect(JSON.stringify(bodies[1]!.messages)).toContain("CU-2-")
  expect(events.some((e) => e.type === "notice" && e.text.includes("1 kết quả tool cũ đã dọn"))).toBe(true)
  expect(JSON.stringify(history)).toContain("CU-1-")

  // Dưới ngưỡng, hoặc khi không có ngưỡng, không có gì bị cắt tỉa.
  bodies.length = 0
  await collect(runAgent({ history, input: "x", skills: [], registry: registry(), compactAt: 50_000 }))
  expect(JSON.stringify(bodies[1]!.messages)).toContain("CU-1-")
  bodies.length = 0
  await collect(runAgent({ history, input: "x", skills: [], registry: registry() }))
  expect(JSON.stringify(bodies[1]!.messages)).toContain("CU-1-")
})

test("the compaction summary is asked with the turn's system prompt and visible tools, tools off, the prompt last", async () => {
  const { summarizeConversation } = await import("../src/core/agent")
  const r = bigRegistry(130) // tool MCP bị hoãn: chỉ những gì lịch sử đã nạp mới được khai báo
  const head: ModelMessage[] = [
    { role: "user", content: "chụp" },
    { role: "assistant", content: [{ type: "tool-call", toolCallId: "s", toolName: "mcp__big__t001", input: {} }] },
    {
      role: "tool",
      content: [
        {
          type: "tool-result",
          toolCallId: "s",
          toolName: "mcp__big__t001",
          output: { type: "content", value: [{ type: "text", text: "đã chụp" }, { type: "file", mediaType: "image/png", data: { type: "data", data: "QUJDREVGRw==" } }] },
        },
      ],
    },
    { role: "assistant", content: "xong" },
  ]
  await collect(runAgent({ history: head, input: "x", skills: [], registry: r }))
  const turnSystem = systemText(bodies[0])
  bodies.length = 0
  const text = await summarizeConversation({ head, prompt: "TÓM-TẮT-ĐI", skills: [], registry: r })
  expect(text).toBe("Kết quả: xong.")
  const body = bodies[0]!
  expect(systemText(body)).toBe(turnSystem)
  expect(body.tool_choice).toBe("none")
  expect(JSON.stringify(body.messages.at(-1)!.content)).toContain("TÓM-TẮT-ĐI")
  // Tool bị hoãn vẫn bị hoãn; tool mà lịch sử đã dùng thì được khai báo.
  expect(toolNames(body)).toContain("mcp__big__t001")
  expect(toolNames(body)).not.toContain("mcp__big__t003")
  // Model không có khả năng xem ảnh sẽ nhận ảnh dưới dạng placeholder.
  expect(JSON.stringify(body.messages)).not.toContain("QUJDREVGRw==")
})

test("the compaction request uses the configured effort, like the turns (review #117)", async () => {
  const { summarizeConversation } = await import("../src/core/agent")
  await saveConfig({ provider: "groq", model: "openai/gpt-oss-20b", effort: "low" })
  try {
    bodies.length = 0
    const head: ModelMessage[] = [
      { role: "user", content: "câu 1" },
      { role: "assistant", content: "trả lời 1" },
    ]
    await summarizeConversation({ head, prompt: "TÓM-TẮT-ĐI", skills: [], registry: registry() })
    expect((bodies[0] as unknown as { reasoning_effort?: string }).reasoning_effort).toBe("low")
    // Mức effort riêng của nơi gọi được ưu tiên hơn config.
    bodies.length = 0
    await summarizeConversation({ head, prompt: "TÓM-TẮT-ĐI", skills: [], registry: registry(), effort: "high" })
    expect((bodies[0] as unknown as { reasoning_effort?: string }).reasoning_effort).toBe("high")
  } finally {
    await saveConfig({ provider: "groq", model: "tooly", effort: undefined })
  }
})

const threeTurns: ModelMessage[] = [1, 2, 3].flatMap((n): ModelMessage[] => [
  { role: "user", content: `câu ${n}` },
  { role: "assistant", content: `trả lời ${n}` },
])

test("a summary cut off at the output limit is rejected, not used", async () => {
  const { summarizeConversation } = await import("../src/core/agent")
  summaryFinish = "length"
  const error = await summarizeConversation({ head: threeTurns, prompt: "TÓM", skills: [], registry: registry() }).then(
    () => undefined,
    (e: Error) => e.message,
  )
  expect(error).toContain("bị cắt")
  expect(bodies).toHaveLength(1)
})

test("quota errors that mention tokens never trim the head; a real overflow drops the oldest turn and retries", async () => {
  const { summarizeConversation } = await import("../src/core/agent")
  const users = (b: Body) => b.messages.filter((m) => m.role === "user").length
  // Giới hạn theo phút: retry.ts retry cùng request đó, phần đầu được giữ nguyên vẹn.
  summaryErrors = [{ status: 429, message: "Resource exhausted: input token count per minute" }]
  expect(await summarizeConversation({ head: threeTurns, prompt: "TÓM", skills: [], registry: registry() })).toBe("Kết quả: xong.")
  expect(bodies).toHaveLength(2)
  expect(users(bodies[1]!)).toBe(users(bodies[0]!))

  // Hạn mức theo ngày: một request, không retry, không cắt bớt.
  bodies.length = 0
  summaryErrors = [{ status: 429, message: "Rate limit reached for model on tokens per day (TPD)" }]
  const quota = await summarizeConversation({ head: threeTurns, prompt: "TÓM", skills: [], registry: registry() }).then(
    () => undefined,
    (e: Error) => e.message,
  )
  expect(quota).toContain("hết quota trong ngày")
  expect(bodies).toHaveLength(1)

  bodies.length = 0
  summaryErrors = [{ status: 400, message: "This model's maximum context length is 8192 tokens" }]
  const text = await summarizeConversation({ head: threeTurns, prompt: "TÓM", skills: [], registry: registry() })
  expect(text).toBe("Kết quả: xong.")
  expect(bodies).toHaveLength(2)
  expect(users(bodies[1]!)).toBe(users(bodies[0]!) - 1)
})

test("while todo items are open, the nudge after tool results lists them and asks to close them with the answer", async () => {
  const { toolNudge, TOOL_NUDGE } = await import("../src/core/agent")
  const { todoWriteTool } = await import("../src/core/tools/builtin/todo-write")
  const r = registry()
  r.register(todoWriteTool())
  script = [
    { tool: "todo_write", args: { todos: [{ content: "So sánh FPT với ngành", status: "in_progress" }] } },
    { tool: "current_time", args: {} },
  ]
  await collect(runAgent({ history: [], input: "x", skills: [], registry: r }))
  // Sau kết quả todo_write và sau tool result cuối cùng: cả hai đều liệt kê mục còn mở.
  const nudges = bodies.slice(1).map((b) => JSON.stringify(b.messages.at(-1)!.content))
  expect(nudges.length).toBeGreaterThanOrEqual(2)
  for (const n of nudges) expect(n).toContain("[>] So sánh FPT với ngành")
  expect(nudges.at(-1)).toContain("close the list in that same step")
  // Không còn mục nào mở: lời nhắc thông thường.
  expect(toolNudge([])).toBe(TOOL_NUDGE)
})

test("tool errors reach the model without the SDK's prefixes: a wrong argument is one Vietnamese line, never the input echoed", async () => {
  const r = registry()
  r.register({
    name: "pick",
    description: "needs two refs",
    input: z.object({ from_calls: z.array(z.string()).min(2), kind: z.enum(["a", "b"]) }),
    readOnly: true,
    execute: async () => "ok",
  })
  script = [{ tool: "pick", args: { from_calls: ["r1"], kind: "c" } }]
  const events = await collect(runAgent({ history: [], input: "x", skills: [], registry: r }))
  const end = ends(events)[0]!
  expect(end.output).toBe('Invalid arguments for pick:\n- from_calls: needs at least 2 items\n- kind: must be one of: "a", "b"\nFix the arguments and call again.')
  const sent = JSON.stringify(bodies[1]!.messages)
  expect(sent).toContain("needs at least 2 items")
  expect(sent).not.toContain("AI_")
  expect(sent).not.toContain("origin")
})

test("a thrown tool error reaches the model as its message, without 'Error: '", async () => {
  script = [{ tool: "boom", args: {} }]
  await collect(runAgent({ history: [], input: "x", skills: [], registry: registry() }))
  const sent = JSON.stringify(bodies[1]!.messages)
  expect(sent).toContain("nguồn dữ liệu sập")
  expect(sent).not.toContain("Error: nguồn")
})

test("a deferred tool with wrong arguments, called before loading, is loaded (its arguments are never checked first)", async () => {
  const r = bigRegistry(60)
  r.register({ name: "mcp__big__strict", source: "mcp:big", deferrable: true, description: "x", input: z.object({ n: z.number() }), readOnly: true, execute: async () => "ok" })
  script = [{ tool: "mcp__big__strict", args: { n: "x" } }]
  const events = await collect(runAgent({ history: [], input: "x", skills: [], registry: r }))
  expect(ends(events)[0]!.output.startsWith("Tools loaded: mcp__big__strict")).toBe(true)
})

test("a loaded tool cut by the per-request cap is reported as such, not as 'loaded, call again' (no loop)", async () => {
  const r = bigRegistry(140)
  // Lịch sử đã nạp cả 140: giới hạn giữ lại những tool đầu tiên, nên t139 bị loại ra.
  const calls = Array.from({ length: 140 }, (_, i) => `mcp__big__t${String(i).padStart(3, "0")}`)
  const history: ModelMessage[] = [
    { role: "user", content: "trước" },
    { role: "assistant", content: calls.map((name, i) => ({ type: "tool-call" as const, toolCallId: `h${i}`, toolName: name, input: {} })) },
    { role: "tool", content: calls.map((name, i) => ({ type: "tool-result" as const, toolCallId: `h${i}`, toolName: name, output: { type: "text" as const, value: "ok" } })) },
    { role: "assistant", content: "xong" },
  ]
  script = [{ tool: "mcp__big__t139", args: {} }]
  const events = await collect(runAgent({ history, input: "x", skills: [], registry: r }))
  expect(ends(events)[0]!.output).toContain("cap of 128 tools")
  expect(ends(events)[0]!.output).not.toContain("gọi lại đúng lệnh")
})

test("the deferral notice counts built-in tools apart from MCP ones", async () => {
  const r = bigRegistry(60)
  r.register({ name: "chart_render", source: "local", deferrable: true, description: "x", input: z.object({}), readOnly: true, execute: async () => "ok" })
  const events = await collect(runAgent({ history: [], input: "x", skills: [], registry: r }))
  const notice = events.find((e) => e.type === "notice" && e.text.startsWith("Đang hoãn")) as { text: string } | undefined
  expect(notice?.text).toStartWith("Đang hoãn 61 tool (60 MCP của big, 1 tool có sẵn);")
})

test("a request waiting on a 429 retry is not cut by the stall timer", async () => {
  process.env.OPENTRADING_STALL_MS = "300"
  process.env.OPENTRADING_RETRY_SCALE = "1"
  try {
    failFirst = 1
    failBody = { error: { message: "rate limited, try again in 1s" } }
    const events = await collect(runAgent({ history: [], input: "x", skills: [], registry: registry() }))
    expect(events.some((e) => e.type === "retry")).toBe(true)
    expect(done(events).outcome).toBe("completed")
  } finally {
    delete process.env.OPENTRADING_STALL_MS
    process.env.OPENTRADING_RETRY_SCALE = "0"
  }
})

/** Một câu trả lời streaming gửi `chunks` rồi mất kết nối (SDK: "Failed to process successful response", status 200). */
const dropped = (chunks: object[]) => {
  const enc = new TextEncoder()
  const body = new ReadableStream({
    start(c) {
      for (const one of chunks) c.enqueue(enc.encode(`data: ${JSON.stringify(one)}\n\n`))
      setTimeout(() => c.error(new TypeError("terminated")), 5)
    },
  })
  return new Response(body, { headers: { "content-type": "text/event-stream" } })
}

test("a stream that drops mid-answer after a tool ran goes on from there: the tool runs once, the cut text leaves", async () => {
  let runs = 0
  const r = registry()
  r.register({ name: "count", description: "counts its runs", input: z.object({}), readOnly: true, execute: async () => `chạy lần ${++runs}` })
  plan = { tool: "count", args: {} }
  respond = (_body, n) => (n === 1 ? dropped([chunk({ role: "assistant", content: "Kết quả: đang viết" })]) : undefined)
  const events = await collect(runAgent({ history: [], input: "x", skills: [], registry: r }))
  const end = done(events)
  expect(end.outcome).toBe("completed")
  expect(runs).toBe(1)
  expect(events.some((e) => e.type === "retract" && e.steps === 0)).toBe(true)
  const retry = events.find((e) => e.type === "retry") as Extract<AgentEvent, { type: "retry" }> | undefined
  expect([retry?.attempt, retry?.max, retry?.label]).toEqual([1, 2, "kết nối bị ngắt giữa chừng"])
  const saved = JSON.stringify(end.messages)
  expect(saved).toContain("Kết quả: xong.")
  expect(saved).not.toContain("đang viết")
  expect(saved.split("chạy lần 1").length - 1).toBe(1)
  // Request gửi lại mang kết quả của tool, nên model trả lời thay vì gọi lại.
  expect(bodies.filter((b) => (b as { stream?: boolean }).stream).length).toBe(3)
  expect(JSON.stringify(bodies.at(-1)!.messages)).toContain("chạy lần 1")
})

test("a stream that drops on the turn's first request is sent again: no step had finished", async () => {
  respond = (_body, n) => (n === 0 ? dropped([chunk({ role: "assistant", content: "Câu trả lời dở" })]) : undefined)
  const events = await collect(runAgent({ history: [], input: "x", skills: [], registry: registry() }))
  const end = done(events)
  expect(end.outcome).toBe("completed")
  expect(events.some((e) => e.type === "retract" && e.steps === 0)).toBe(true)
  expect(JSON.stringify(end.messages)).not.toContain("Câu trả lời dở")
  expect(end.messages.at(-1)).toEqual({ role: "assistant", content: [{ type: "text", text: "Kết quả: xong." }] })
})

test("a dropped stream is not sent again past the turn's request cap", async () => {
  plan = { tool: "current_time", args: {} }
  respond = (_body, n) => (n >= 1 ? dropped([chunk({ role: "assistant", content: "Kết" })]) : undefined)
  // 3 request: tool call, một câu trả lời bị rớt, một lần gửi lại (request cuối); không có request nào sau đó.
  const events = await collect(runAgent({ history: [], input: "x", skills: [], registry: registry(), maxRequests: 3 }))
  expect(events.filter((e) => e.type === "retry").length).toBe(1)
  expect(done(events).outcome).toBe("failed")
  expect(bodies.filter((b) => (b as { stream?: boolean }).stream).length).toBe(3)
})

test("a stream that keeps dropping fails the turn after two resends, and keeps the tool that ran", async () => {
  plan = { tool: "current_time", args: {} }
  respond = (_body, n) => (n >= 1 ? dropped([chunk({ role: "assistant", content: "Kết" })]) : undefined)
  const events = await collect(runAgent({ history: [], input: "x", skills: [], registry: registry() }))
  expect(events.filter((e) => e.type === "retry").length).toBe(2)
  const error = events.find((e) => e.type === "error") as Extract<AgentEvent, { type: "error" }> | undefined
  expect(error?.kind).toBe("network")
  expect(error?.message).toStartWith("Kết nối tới model bị ngắt giữa chừng")
  const end = done(events)
  expect(end.outcome).toBe("failed")
  expect(end.messages.some((m) => m.role === "tool")).toBe(true)
  expect(closeDanglingToolCalls(end.messages).patched).toBe(0)
  expect(bodies.filter((b) => (b as { stream?: boolean }).stream).length).toBe(4)
})

test("an aborted turn keeps each step's text once", async () => {
  plan = { tool: "hang", args: {}, text: "Đang kiểm tra. " }
  const controller = new AbortController()
  const events = await collect(runAgent({ history: [], input: "x", skills: [], registry: registry(), signal: controller.signal }), (e) => {
    if (e.type === "tool-start") setTimeout(() => controller.abort(), 20)
  })
  const messages = done(events).messages
  expect(JSON.stringify(messages).split("Đang kiểm tra.").length - 1).toBe(1)
  expect(messages.map((m) => m.role).join(",")).not.toContain("assistant,assistant")
  expect(closeDanglingToolCalls(messages).patched).toBe(0)
})

test("a turn that fails after a tool keeps the result as the model sees it: no chart payload, no base64", async () => {
  plan = { tool: "pic", args: {} }
  failAfterTool = 99
  const r = registry()
  r.register({
    name: "pic",
    description: "returns a chart and an image",
    input: z.object({}),
    readOnly: true,
    async execute() {
      return { output: "đã vẽ", chart: { secret: "CHART_PAYLOAD" } as never, images: [{ mediaType: "image/png", data: "BASE64DATA" }] }
    },
  })
  const first = done(await collect(runAgent({ history: [], input: "x", skills: [], registry: r })))
  expect(first.outcome).toBe("failed")
  failAfterTool = 0
  plan = undefined
  bodies.length = 0
  await collect(runAgent({ history: first.messages, input: "tiếp", skills: [], registry: r }))
  const sent = JSON.stringify(bodies[0]!.messages.filter((m) => m.role === "tool"))
  expect(sent).toContain("đã vẽ")
  expect(sent).not.toContain("CHART_PAYLOAD")
  expect(sent).not.toContain("BASE64DATA")
})

test("a turn cut after a failed tool keeps the cleaned error, not the SDK's raw text", async () => {
  script = [{ tool: "boom", args: {} }, { tool: "hang", args: {} }]
  const controller = new AbortController()
  const events = await collect(runAgent({ history: [], input: "x", skills: [], registry: registry(), signal: controller.signal }), (e) => {
    if (e.type === "tool-start" && e.name === "hang") setTimeout(() => controller.abort(), 20)
  })
  const kept = JSON.stringify(done(events).messages)
  expect(kept).toContain("nguồn dữ liệu sập")
  expect(kept).not.toContain("Error: nguồn")
})

test("an invalid OPENTRADING_STALL_MS falls back to the default instead of cutting every request", async () => {
  answerDelayMs = 50
  for (const value of ["abc", "0", "-5"]) {
    process.env.OPENTRADING_STALL_MS = value
    try {
      const events = await collect(runAgent({ history: [], input: "x", skills: [], registry: registry() }))
      expect(done(events).outcome).toBe("completed")
    } finally {
      delete process.env.OPENTRADING_STALL_MS
    }
  }
})

test("an empty answer made of thoughts only is dropped, so two model turns never sit side by side", async () => {
  plan = { tool: "current_time", args: {} }
  emptyAfterTool = "once"
  emptyWithThoughts = true
  const events = await collect(runAgent({ history: [], input: "x", skills: [], registry: registry() }))
  expect(events.some((e) => e.type === "progress")).toBe(true)
  expect(done(events).messages.map((m) => m.role)).toEqual(["user", "assistant", "tool", "assistant"])
})

test("Gemini reasoning models are asked for their thoughts; other models are left alone", () => {
  const google = (reasoning: boolean) => ({ npm: "@ai-sdk/google", models: { m: { reasoning } } })
  expect(thoughtOptions({ provider: google(true), model: "m" })).toEqual({ google: { thinkingConfig: { includeThoughts: true } } })
  expect(thoughtOptions({ provider: google(false), model: "m" })).toBeUndefined()
  expect(thoughtOptions({ provider: { npm: "@ai-sdk/groq", models: { m: { reasoning: true } } }, model: "m" })).toBeUndefined()
})

test("<quyen_tep> names the workspace, goes out once and again when /add-dir changes it", async () => {
  const { Workspace } = await import("../src/core/fs/workspace")
  const { readFileTool } = await import("../src/core/tools/fs/read")
  const { mkdir } = await import("node:fs/promises")
  const project = path.join(home, "du-an")
  const extra = path.join(home, "bctc")
  await mkdir(project, { recursive: true })
  await mkdir(extra, { recursive: true })
  const r = registry()
  const workspace = new Workspace(project, { data: path.join(home, "data") })
  r.workspace = workspace
  r.register(readFileTool(workspace))
  const userOf = (i: number) => JSON.stringify(bodies[i]!.messages.filter((m) => m.role === "user").at(-1))
  const first = done(await collect(runAgent({ history: [], input: "đọc file", skills: [], registry: r })))
  expect(userOf(0)).toContain("quyen_tep")
  expect(userOf(0)).toContain(JSON.stringify(project).slice(1, -1))
  bodies.length = 0
  const second = done(await collect(runAgent({ history: first.messages, input: "tiếp", skills: [], registry: r, prevClock: first.clock })))
  expect(userOf(0)).not.toContain("quyen_tep")
  workspace.add(extra)
  bodies.length = 0
  await collect(runAgent({ history: [...first.messages, ...second.messages], input: "thêm thư mục", skills: [], registry: r, prevClock: second.clock }))
  expect(userOf(0)).toContain("quyen_tep")
  expect(userOf(0)).toContain(JSON.stringify(extra).slice(1, -1))
})

test("<quyen_tep> names the session's temp folder to an agent with only shell, and again after /new", async () => {
  const { Workspace } = await import("../src/core/fs/workspace")
  const { Scratchpad } = await import("../src/core/fs/scratch")
  const { shellTool } = await import("../src/core/tools/shell/shell")
  const { mkdir } = await import("node:fs/promises")
  const project = path.join(home, "du-an-tam")
  await mkdir(project, { recursive: true })
  const r = registry()
  const workspace = new Workspace(project, { data: path.join(home, "data") })
  workspace.scratch = new Scratchpad(project, { tmp: path.join(home, "tmp") })
  workspace.scratch.attach("phien-1")
  r.workspace = workspace
  r.register(shellTool(workspace))
  const userOf = (i: number) => JSON.stringify(bodies[i]!.messages.filter((m) => m.role === "user").at(-1))
  const first = done(await collect(runAgent({ history: [], input: "tính thử", skills: [], registry: r })))
  expect(userOf(0)).toContain("Session temp folder")
  expect(userOf(0)).toContain(JSON.stringify(workspace.scratch.dir()).slice(1, -1))
  workspace.scratch.attach("phien-2")
  bodies.length = 0
  await collect(runAgent({ history: first.messages, input: "tiếp", skills: [], registry: r, prevClock: first.clock }))
  expect(userOf(0)).toContain(JSON.stringify(path.join("phien-2", "scratchpad")).slice(1, -1))
})

test("no <quyen_tep> for an agent whose shell only computes numbers (read-only subagents, ultradesk)", async () => {
  const { Workspace } = await import("../src/core/fs/workspace")
  const { shellTool } = await import("../src/core/tools/shell/shell")
  const { mkdir } = await import("node:fs/promises")
  const project = path.join(home, "du-an-tinh")
  await mkdir(project, { recursive: true })
  const r = registry()
  const workspace = new Workspace(project, { data: path.join(home, "data") })
  r.workspace = workspace
  r.register(shellTool(workspace).readOnlyVariant!)
  bodies.length = 0
  await collect(runAgent({ history: [], input: "tính thử", skills: [], registry: r }))
  const user = JSON.stringify(bodies[0]!.messages.filter((m) => m.role === "user").at(-1))
  expect(user).not.toContain("quyen_tep")
  expect(JSON.stringify(bodies[0]!.tools ?? bodies[0])).toContain("Calculator")
})

test("read-only sends write_file/edit_file by name only; ask mode declares them; <quyen_tep> says the mode", async () => {
  const { Workspace } = await import("../src/core/fs/workspace")
  const { FileState } = await import("../src/core/fs/file-state")
  const { FileHistory } = await import("../src/core/fs/history")
  const { readFileTool } = await import("../src/core/tools/fs/read")
  const { writeFileTool, editFileTool } = await import("../src/core/tools/fs/write")
  const { PermissionGate } = await import("../src/core/permission")
  const { mkdir } = await import("node:fs/promises")
  const project = path.join(home, "du-an-ghi")
  await mkdir(project, { recursive: true })
  const r = bigRegistry(5)
  const workspace = new Workspace(project, { data: path.join(home, "data") })
  const deps = { workspace, state: new FileState(), history: new FileHistory(path.join(home, "fh")) }
  r.workspace = workspace
  r.gate = new PermissionGate({ load: async () => [], save: async () => {} })
  r.register(readFileTool(workspace, deps.state))
  r.register(writeFileTool(deps))
  r.register(editFileTool(deps))
  await saveConfig({ toolSearch: "on" })
  const userOf = (i: number) => JSON.stringify(bodies[i]!.messages.filter((m) => m.role === "user").at(-1))
  const first = done(await collect(runAgent({ history: [], input: "lập kế hoạch", skills: [], registry: r })))
  expect(toolNames(bodies[0])).not.toContain("write_file")
  expect(systemText(bodies[0])).toContain("write_file")
  expect(userOf(0)).toContain("read-only")
  r.gate.setMode("ask")
  bodies.length = 0
  await collect(runAgent({ history: first.messages, input: "ghi file đi", skills: [], registry: r, prevClock: first.clock }))
  expect(toolNames(bodies[0])).toContain("write_file")
  expect(toolNames(bodies[0])).toContain("edit_file")
  expect(userOf(0)).toContain("ask before changes")
})

// --- Ghi chú toán hạng (loop/operands.ts, issue #278 N2) ---

test("after an arithmetic command with a number nothing read holds, the next request carries a one-step note", async () => {
  const win = process.platform === "win32"
  const typo = win ? "$e = 1315800000000; $s = 21500000; $e / $s" : "awk 'BEGIN{ e = 1315800000000; s = 21500000; print e / s }'"
  const right = typo.replace("21500000", "215000000")
  for (const [command, disabled, expected] of [
    [typo, undefined, true],
    [right, undefined, false],
    [typo, new Set(["operand-note"] as const), false],
  ] as const) {
    bodies.length = 0
    const r = registry()
    // Kết quả mà một shell sẽ trả; chỉ đọc ngữ pháp của lệnh và dòng đầu tiên của kết quả.
    r.register({ name: "shell", description: "shell", input: z.object({ command: z.string() }), readOnly: true, execute: async () => "[mã thoát 0 · 0.2s · /w]\n61200" })
    respond = (_body, n) => (n === 0 ? toolCall("shell", { command }, "call_1") : answer("EPS 61.200 đồng."))
    await collect(runAgent({ history: [], input: "Lợi nhuận sau thuế 1.315.800.000.000 đồng, 215.000.000 cổ phiếu. EPS?", skills: [], registry: r, ...(disabled ? { disabled } : {}) }))
    const second = lastSent(1)
    expect([command, disabled?.size ?? 0, second.includes("in the last calculation")]).toEqual([command, disabled?.size ?? 0, expected])
    if (expected) expect(second).toContain("21500000")
  }
})

test("openrouter gets the operand note after an arithmetic command; mistral still gets no user words after tool results", async () => {
  const win = process.platform === "win32"
  const typo = win ? "$e = 1315800000000; $s = 21500000; $e / $s" : "awk 'BEGIN{ e = 1315800000000; s = 21500000; print e / s }'"
  const NOTE = "in the last calculation"
  try {
    for (const [provider, model, nudged] of [
      ["openrouter", "deepseek/deepseek-v4.1-flash", true],
      ["mistral", "mistral-medium", false],
    ] as const) {
      await saveConfig({ provider, model })
      bodies.length = 0
      const r = registry()
      r.register({ name: "shell", description: "shell", input: z.object({ command: z.string() }), readOnly: true, execute: async () => "[mã thoát 0 · 0.2s · /w]\n61200" })
      // Model chạy cùng một lệnh gõ sai hai lần, rồi trả lời.
      respond = (_body, n) => (n === 0 ? toolCall("shell", { command: typo }, "call_1") : n === 1 ? toolCall("shell", { command: typo }, "call_2") : answer("EPS 61.200 đồng."))
      const events = await collect(runAgent({ history: [], input: "Lợi nhuận sau thuế 1.315.800.000.000 đồng, 215.000.000 cổ phiếu. EPS?", skills: [], registry: r }))
      const streamed = bodies.filter((b) => (b as { stream?: boolean }).stream)
      expect([provider, streamed.length]).toEqual([provider, 3])
      if (nudged) {
        // Một tin nhắn người dùng ngay sau tin nhắn tool, mang theo ghi chú.
        expect(streamed[1]!.messages.slice(-2).map((m) => m.role)).toEqual(["tool", "user"])
        expect(lastSent(1)).toContain(NOTE)
        expect(lastSent(1)).toContain("21500000")
        // Chạy lại: các con số của ghi chú đầu không phải "dữ liệu đã đọc", và ghi chú đầu không được mang theo.
        expect(lastSent(2)).toContain("21500000")
        expect(JSON.stringify(streamed[2]!.messages).split(NOTE).length - 1).toBe(1)
      } else {
        for (const b of streamed) expect(b.messages.at(-1)!.role === "user" && JSON.stringify(b.messages).includes(NOTE)).toBe(false)
        expect(streamed[1]!.messages.at(-1)!.role).toBe("tool")
      }
      // Không bao giờ được lưu: file session được ghi từ các tin nhắn này.
      const stored = JSON.stringify(done(events).messages)
      expect(stored).not.toContain(NOTE)
      expect(stored).not.toContain(TOOL_NUDGE_START)
    }
  } finally {
    await saveConfig({ provider: "groq", model: "tooly" })
  }
})

test("openrouter: the nudges stay at the tail of one request, so each step's prefix matches a run without them", async () => {
  const win = process.platform === "win32"
  const typo = win ? "$e = 1315800000000; $s = 21500000; $e / $s" : "awk 'BEGIN{ e = 1315800000000; s = 21500000; print e / s }'"
  const now = new Date("2026-09-28T10:00:00+07:00")
  const run = async (disabled?: Set<"tool-nudge" | "failure-nudge" | "operand-note" | "todo-nudge">) => {
    bodies.length = 0
    const r = registry()
    r.register({ name: "shell", description: "shell", input: z.object({ command: z.string() }), readOnly: true, execute: async () => "[mã thoát 0 · 0.2s · /w]\n61200" })
    respond = (_body, n) => (n === 0 ? toolCall("shell", { command: typo }, "call_1") : n === 1 ? toolCall("current_time", {}, "call_2") : answer("EPS 61.200 đồng."))
    const events = await collect(runAgent({ history: [], input: "EPS?", skills: [], registry: r, now, ...(disabled ? { disabled } : {}) }))
    return { streamed: bodies.filter((b) => (b as { stream?: boolean }).stream).map((b) => b.messages), stored: done(events).messages }
  }
  try {
    await saveConfig({ provider: "openrouter", model: "deepseek/deepseek-v4.1-flash" })
    const nudged = await run()
    const plain = await run(new Set(["tool-nudge", "failure-nudge", "operand-note", "todo-nudge"]))
    expect(nudged.streamed.length).toBe(3)
    expect(plain.streamed.length).toBe(3)
    for (let i = 1; i < 3; i++) {
      // Có lời nhắc thì request kết thúc bằng một tin nhắn người dùng thêm vào; không có thì kết thúc bằng các tool result.
      expect(nudged.streamed[i]!.at(-1)!.role).toBe("user")
      expect(plain.streamed[i]!.at(-1)!.role).toBe("tool")
      expect(JSON.stringify(nudged.streamed[i]!.slice(0, -1))).toBe(JSON.stringify(plain.streamed[i]))
    }
    expect(JSON.stringify(nudged.streamed[0])).toBe(JSON.stringify(plain.streamed[0]))
    expect(JSON.stringify(nudged.stored)).toBe(JSON.stringify(plain.stored))
  } finally {
    await saveConfig({ provider: "groq", model: "tooly" })
  }
})

// --- Cổng dừng (loop/stop-gate.ts): một lượt không bao giờ kết thúc mà không có câu trả lời ---

const toolCall = (name: string, args: object, id = "call_x", text?: string) =>
  sse([
    ...(text ? [chunk({ role: "assistant", content: text })] : []),
    chunk({ role: "assistant", tool_calls: [{ index: 0, id, type: "function", function: { name, arguments: "" } }] }),
    chunk({ tool_calls: [{ index: 0, function: { arguments: JSON.stringify(args) } }] }),
    chunk({}, "tool_calls"),
  ])
const answer = (content: string, finish = "stop") => sse([chunk({ role: "assistant", content }), chunk({}, finish)])
const lastSent = (n: number) => JSON.stringify(bodies.filter((b) => (b as { stream?: boolean }).stream)[n]!.messages.at(-1))

async function todoRegistry() {
  const { todoWriteTool } = await import("../src/core/tools/builtin/todo-write")
  const r = registry()
  r.register(todoWriteTool())
  return r
}

test("a repeated user question after fetching data is recovered", async () => {
  const r = registry()
  r.register({ name: "mcp__ot__source", description: "data", input: z.object({}), readOnly: true, execute: async () => "28/07/2000, 100 điểm" })
  const input = "VN-Index bắt đầu được tính từ ngày nào với giá trị gốc bao nhiêu điểm?"
  respond = (_body, n) => n === 0 ? toolCall("mcp__ot__source", {}, "source") : n === 1 ? answer(input) : answer("VN-Index bắt đầu ngày 28/07/2000 với 100 điểm.")
  const events = await collect(runAgent({ history: [], input, skills: [], registry: r }))
  expect(done(events).recoveries).toEqual([{ kind: "question-echo", attempt: 1 }])
  expect(done(events).unanswered).toBeUndefined()
  expect(JSON.stringify(done(events).messages.at(-1))).toContain("28/07/2000")
  expect(events.some((event) => event.type === "retract")).toBe(true)
})

test("a repeated question with no recovery budget is reported unanswered", async () => {
  const r = registry()
  r.register({ name: "mcp__ot__source", description: "data", input: z.object({}), readOnly: true, execute: async () => "28/07/2000, 100 điểm" })
  const input = "VN-Index bắt đầu được tính từ ngày nào với giá trị gốc bao nhiêu điểm?"
  respond = (_body, n) => n === 0 ? toolCall("mcp__ot__source", {}, "source") : answer(input)
  const events = await collect(runAgent({ history: [], input, skills: [], registry: r, maxSteps: 2 }))
  expect(done(events).unanswered).toBe(true)
  expect(JSON.stringify(done(events).messages.at(-1))).not.toContain(input)
  expect(events.some((event) => event.type === "retract")).toBe(true)
})

test("a preamble, a tool, then an empty last step: the empty step is recovered (the preamble is no answer)", async () => {
  respond = (_body, n) =>
    n === 0 ? toolCall("current_time", {}, "call_1", "Mình sẽ xem giờ trước.") : n === 1 ? answer("") : undefined
  const events = await collect(runAgent({ history: [], input: "x", skills: [], registry: registry() }))
  expect(bodies).toHaveLength(3)
  // Ngay sau tool result: tắt tool trước.
  expect(bodies[2]!.tool_choice).toBe("none")
  const messages = done(events).messages
  expect(JSON.stringify(messages.at(-1))).toContain("Kết quả: xong.")
  expect(messages.map((m) => m.role)).toEqual(["user", "assistant", "tool", "assistant"])
  expect(done(events).recoveries).toEqual([{ kind: "empty", attempt: 1 }])
  expect(events.some((e) => e.type === "notice" && e.text.includes("dừng khi chưa viết câu trả lời"))).toBe(true)
  // Thứ mà lịch sử mất thì màn hình cũng mất: lệnh rút lại đi ngược qua request rỗng đúng
  // vào lúc phần mở đầu bên cạnh tool call bị bỏ khỏi lịch sử.
  const retract = events.find((e) => e.type === "retract") as { steps: number } | undefined
  const preambleKept = JSON.stringify(messages).includes("Mình sẽ xem giờ trước.")
  expect(retract?.steps).toBe(preambleKept ? 1 : 2)
})

test("droppedRequests: the last request's own text is 1; an empty last request after tool calls is 2", async () => {
  const { droppedRequests } = await import("../src/core/agent")
  const call = { type: "tool-call" as const, toolCallId: "c", toolName: "current_time", input: {} }
  const result = { type: "tool-result" as const, toolCallId: "c", toolName: "current_time", output: { type: "text" as const, value: "10:00" } }
  const withTool: ModelMessage[] = [
    { role: "assistant", content: [{ type: "text", text: "Mình xem giờ:" }, call] },
    { role: "tool", content: [result] },
  ]
  // Hai request, request thứ hai không viết gì: phần mở đầu của request đầu là thứ dropFinalText lấy đi.
  expect(droppedRequests(withTool, 2)).toBe(2)
  // Một bản nháp bên cạnh một todo_write đóng sẽ kết thúc lần chạy mà không cần request nữa: văn bản là của request cuối.
  expect(droppedRequests(withTool, 1)).toBe(1)
  expect(droppedRequests([...withTool, { role: "assistant", content: "Bây giờ là 10:00." }], 2)).toBe(1)
  expect(droppedRequests([], 1)).toBe(1)
})

test("an answer that only echoes the todo status (29/10) is recovered, tools allowed, and never stored", async () => {
  respond = (_body, n) => (n === 0 ? answer("\n*(Đã hoàn thành các việc cần làm)*") : undefined)
  const events = await collect(runAgent({ history: [], input: "Đi sâu vào mã VCB cho tôi.", skills: [], registry: registry() }))
  expect(bodies).toHaveLength(2)
  expect(bodies[1]!.tool_choice).not.toBe("none")
  expect(lastSent(1)).toContain("have not written")
  // Lời nhắc nhập vào tin nhắn người dùng mà request kết thúc bằng nó: không bao giờ có hai tin nhắn người dùng liền nhau.
  const roles = bodies[1]!.messages.map((m) => m.role).filter((r) => r !== "system")
  expect(roles).toEqual(["user"])
  const stored = JSON.stringify(done(events).messages)
  expect(stored).not.toContain("Đã hoàn thành các việc cần làm")
  expect(stored).not.toContain("have not written")
  expect(done(events).messages.map((m) => m.role)).toEqual(["user", "assistant"])
  expect(done(events).unanswered).toBeUndefined()
})

test("an answer made only of a self-made <nhac_nho> block (13/11) is recovered and never shown or stored", async () => {
  respond = (_body, n) => (n === 0 ? answer("<nhac_nho>\nDanh sách việc của bạn:\n- [in_progress] Lấy giá HPG\n</nhac_nho>") : undefined)
  const events = await collect(runAgent({ history: [], input: "Giá HPG?", skills: [], registry: registry() }))
  expect(bodies).toHaveLength(2)
  expect(lastSent(1)).toContain("have not written")
  const shown = events.flatMap((e) => (e.type === "text-delta" ? [e.text] : [])).join("")
  expect(shown).not.toContain("nhac_nho")
  expect(shown).not.toContain("Lấy giá HPG")
  const stored = JSON.stringify(done(events).messages.slice(1))
  expect(stored).not.toContain("nhac_nho")
  expect(done(events).recoveries).toEqual([{ kind: "empty", attempt: 1 }])
  // Vẫn được đếm dù bước đó đã bị bỏ: eval trace đo xem chuyện này xảy ra thường xuyên đến đâu.
  expect(done(events).markup).toEqual(["nhac_nho"])
})

test("a DSML tool call written as text after a tool result (issues #268, #278) is asked again with tools on, never shown or stored", async () => {
  const dsml =
    '<｜DSML｜ calls>\n<｜DSML｜ invoke name="shell">\n<｜DSML｜ parameter name="command" string="true">awk \'BEGIN{printf "%.2f\\n", (52.7-58.2)*1000}\'</｜DSML｜ parameter>\n</｜DSML｜ invoke>\n</｜DSML｜ calls>'
  respond = (_body, n) => (n === 0 ? toolCall("current_time", {}, "call_1") : n === 1 ? answer(dsml) : answer("HPG giảm 5.500 đồng."))
  const events = await collect(runAgent({ history: [], input: "Giá HPG?", skills: [], registry: registry() }))
  expect(bodies).toHaveLength(3)
  expect(lastSent(2)).toContain("written out as text")
  // Ngay sau một tool result, cơ chế cứu câu trả lời rỗng lẽ ra đã tắt tool.
  expect(bodies[2]!.tool_choice).not.toBe("none")
  const shown = events.flatMap((e) => (e.type === "text-delta" ? [e.text] : [])).join("")
  expect(shown).not.toContain("DSML")
  expect(shown).not.toContain("awk")
  expect(JSON.stringify(done(events).messages.slice(1))).not.toContain("DSML")
  expect(done(events).recoveries).toEqual([{ kind: "text-call", attempt: 1 }])
  expect(done(events).markup).toEqual(["dsml"])
  expect(shown).toContain("HPG giảm 5.500 đồng.")
})

test("13/11 m6 as it happened: a tool, two empty answers, then only <nhac_nho>: nothing shown or stored, the turn says it has no answer", async () => {
  const block = "<nhac_nho>\nDanh sách việc của bạn:\n- [in_progress] Lấy giá HPG\n</nhac_nho>"
  respond = (_body, n) => (n === 0 ? toolCall("current_time", {}, "call_1") : n <= 2 ? answer("") : answer(block))
  const events = await collect(runAgent({ history: [], input: "Giá HPG?", skills: [], registry: registry() }))
  // Hai lần khôi phục, rồi lần cứu chỉ-trả-lời (tool tắt: lượt đã có tool result), rồi bỏ cuộc.
  expect(bodies).toHaveLength(5)
  expect(bodies[4]!.tool_choice).toBe("none")
  const shown = events.flatMap((e) => (e.type === "text-delta" ? [e.text] : [])).join("")
  expect(shown).not.toContain("nhac_nho")
  expect(shown).not.toContain("Lấy giá HPG")
  expect(JSON.stringify(done(events).messages.slice(1))).not.toContain("Lấy giá HPG")
  expect(done(events).unanswered).toBe(true)
  expect(done(events).markup).toEqual(["nhac_nho"])
})

test("every source failed and the model answers empty: the rescue asks about what is missing, tools off then on", async () => {
  respond = (_body, n) => (n === 0 ? toolCall("mcp__ot__source", {}, "call_1") : n === 1 ? answer("") : n === 2 ? answer("") : answer("Chưa lấy được giá HPG: nguồn lỗi."))
  const events = await collect(runAgent({ history: [], input: "Giá HPG?", skills: [], registry: failingSource() }))
  expect(bodies).toHaveLength(4)
  // Một lời nhắc, chứ không phải cả lần cứu khoảng trống lẫn lời nhắc lỗi cùng nêu tên nguồn.
  expect(lastSent(2).match(/<nhac_nho>/g)).toHaveLength(1)
  expect(lastSent(2)).toContain("returned no data this turn: source")
  expect(bodies[2]!.tool_choice).toBe("none")
  expect(lastSent(3)).toContain("returned no data this turn: source")
  expect(bodies[3]!.tool_choice).not.toBe("none")
  expect(JSON.stringify(done(events).messages.at(-1))).toContain("Chưa lấy được giá HPG")
  expect(done(events).unanswered).toBeUndefined()
  expect(done(events).fallback).toBeUndefined()
})

test("a clock tool worked but the data source did not: still the gap rescue and the harness's answer", async () => {
  respond = (_body, n) =>
    n === 0 ? toolCall("current_time", {}, "call_t") : n === 1 ? toolCall("mcp__ot__source", {}, "call_1") : answer("")
  const events = await collect(runAgent({ history: [], input: "Giá HPG?", skills: [], registry: failingSource() }))
  expect(bodies).toHaveLength(5)
  expect(lastSent(3)).toContain("returned no data this turn: source")
  expect(done(events).fallback).toBe(true)
})

test("some data came back and the model still wrote nothing: the usual placeholder, never the gaps answer", async () => {
  respond = (_body, n) =>
    n === 0 ? toolCall("mcp__ot__source", {}, "call_1") : n === 1 ? toolCall("mcp__ot__other", {}, "call_2") : answer("")
  const r = failingSource()
  r.register({ name: "mcp__ot__other", description: "another data tool", input: z.object({}), readOnly: true, execute: async () => "27.5" })
  const events = await collect(runAgent({ history: [], input: "Giá HPG?", skills: [], registry: r }))
  // Hai lần cứu, lần chỉ-trả-lời (dữ liệu đã về), rồi bỏ cuộc.
  expect(bodies).toHaveLength(6)
  expect(bodies[5]!.tool_choice).toBe("none")
  expect(done(events).fallback).toBeUndefined()
  expect(done(events).unanswered).toBe(true)
  expect(JSON.stringify(done(events).messages.at(-1))).toContain("(không có câu trả lời")
  expect(done(events).dataGaps).toEqual(["source"])
})

test("13/11 m6 with sources down: empty, empty, <nhac_nho> — the harness answers with the gaps, no figure", async () => {
  const block = "<nhac_nho>\nDanh sách việc của bạn:\n- [in_progress] Lấy giá HPG\n</nhac_nho>"
  respond = (_body, n) => (n === 0 ? toolCall("mcp__ot__source", {}, "call_1") : n <= 2 ? answer("") : answer(block))
  const events = await collect(runAgent({ history: [], input: "Giá HPG?", skills: [], registry: failingSource() }))
  // Hai lần cứu khoảng trống; không có lần cứu chỉ-trả-lời (không có gì để dựa vào mà trả lời); rồi harness tự trả lời.
  expect(bodies).toHaveLength(4)
  const shown = events.flatMap((e) => (e.type === "text-delta" ? [e.text] : [])).join("")
  expect(shown).toContain("chưa lấy được dữ liệu cần thiết: source")
  expect(shown).not.toContain("nhac_nho")
  expect(shown).not.toMatch(/\d/)
  const last = JSON.stringify(done(events).messages.at(-1))
  expect(last).toContain("chưa lấy được dữ liệu cần thiết: source")
  expect(done(events).unanswered).toBe(true)
  expect(done(events).fallback).toBe(true)
  expect(done(events).dataGaps).toEqual(["source"])
})

test("markup around a real answer leaves the screen, the history and the trace field says which", async () => {
  respond = (_body, n) =>
    n === 0 ? answer('<todo_write>{"todos":[]}</todo_write>\nHPG đóng cửa 27.500 đồng.\n<thought>xong</thought>') : undefined
  const events = await collect(runAgent({ history: [], input: "Giá HPG?", skills: [], registry: registry() }))
  expect(bodies).toHaveLength(1)
  const shown = events.flatMap((e) => (e.type === "text-delta" ? [e.text] : [])).join("")
  expect(shown.trim()).toBe("HPG đóng cửa 27.500 đồng.")
  expect(JSON.stringify(done(events).messages.at(-1))).not.toMatch(/todo_write|thought/)
  expect(done(events).markup?.sort()).toEqual(["thought", "todo_write"])
})

test("ablation strip-markup leaves the markup where it was", async () => {
  respond = (_body, n) => (n === 0 ? answer("HPG đóng cửa 27.500 đồng.\n<thought>xong</thought>") : undefined)
  const events = await collect(runAgent({ history: [], input: "Giá HPG?", skills: [], registry: registry(), disabled: new Set(["strip-markup"]) }))
  expect(events.flatMap((e) => (e.type === "text-delta" ? [e.text] : [])).join("")).toContain("<thought>")
  expect(JSON.stringify(done(events).messages.at(-1))).toContain("<thought>")
})

test("a cut answer (finish length) is continued and joined into one message", async () => {
  respond = (_body, n) => (n === 0 ? answer("Phần đầu, ", "length") : n === 1 ? answer("phần sau.") : undefined)
  const events = await collect(runAgent({ history: [], input: "x", skills: [], registry: registry() }))
  expect(bodies).toHaveLength(2)
  expect(lastSent(1)).toContain("cut off")
  const messages = done(events).messages
  expect(messages.map((m) => m.role)).toEqual(["user", "assistant"])
  expect(JSON.stringify(messages[1])).toContain("Phần đầu, phần sau.")
  expect(done(events).recoveries).toEqual([{ kind: "length", attempt: 1 }])
  // Nửa đầu vẫn ở trong lịch sử, nên UI cũng giữ nó trên màn hình.
  expect(events.some((e) => e.type === "retract")).toBe(false)
})

test("a dropped step is retracted right before the gate's notice; the text deltas still carry both (eval streamed)", async () => {
  respond = (_body, n) => (n === 0 ? answer("Mình sẽ lấy giờ hiện tại:") : n === 1 ? toolCall("current_time", {}, "call_r") : n === 2 ? answer("Bây giờ là 10:00.") : undefined)
  const events = await collect(runAgent({ history: [], input: "mấy giờ rồi", skills: [], registry: registry() }))
  const kinds = events.map((e) => e.type)
  const at = kinds.indexOf("retract")
  expect(at).toBeGreaterThan(0)
  expect(kinds.filter((k) => k === "retract")).toHaveLength(1)
  // Sau khi bước viết ra lời hứa kết thúc, trước thông báo nói lý do.
  expect(kinds.slice(0, at)).toContain("step")
  expect(events[at + 1]).toMatchObject({ type: "notice" })
  const streamed = events.flatMap((e) => (e.type === "text-delta" ? [e.text] : [])).join("")
  expect(streamed).toContain("Mình sẽ lấy giờ hiện tại:")
  expect(streamed).toContain("Bây giờ là 10:00.")
})

test("with a step cap, the summary step that stands is not retracted", async () => {
  await saveConfig({ provider: "groq", model: "tooly", maxSteps: 2 })
  try {
    respond = (_body, n) => (n === 0 ? toolCall("current_time", {}, "call_c") : n === 1 ? answer("Mình sẽ lấy BCTC quý 3:") : undefined)
    const events = await collect(runAgent({ history: [], input: "x", skills: [], registry: registry() }))
    expect(JSON.stringify(done(events).messages.at(-1))).toContain("Mình sẽ lấy BCTC quý 3:")
    expect(events.some((e) => e.type === "retract")).toBe(false)
  } finally {
    await saveConfig({ provider: "groq", model: "tooly", maxSteps: undefined })
  }
})

test("answering and closing the todo list in one step ends the turn: no extra request", async () => {
  const done3 = { todos: [{ content: "Lấy dữ liệu", status: "completed" }, { content: "Kết luận", status: "completed" }] }
  respond = (_body, n) => (n === 0 ? toolCall("todo_write", done3, "call_t", "Câu trả lời thật.") : undefined)
  const events = await collect(runAgent({ history: [], input: "x", skills: [], registry: await todoRegistry() }))
  expect(bodies).toHaveLength(1)
  expect(done(events).messages.map((m) => m.role)).toEqual(["user", "assistant", "tool"])
  expect(done(events).recoveries).toBeUndefined()
})

test("a draft beside a closing todo_write (08/11) is sent back once with tools off and never stored", async () => {
  const { DRAFT } = await import("./fixtures/draft-answer")
  const closed = { todos: [{ content: "Lấy dữ liệu", status: "completed" }, { content: "Tổng hợp", status: "completed" }] }
  // Một tool dữ liệu trước, giống như trong session: rồi đến bản nháp bên cạnh lời gọi đóng.
  respond = (_body, n) =>
    n === 0 ? toolCall("current_time", {}, "call_d") : n === 1 ? toolCall("todo_write", closed, "call_t", DRAFT) : n === 2 ? answer("FPT: nhận định đầy đủ.") : undefined
  const events = await collect(runAgent({ history: [], input: "phân tích cơ bản fpt hôm nay.", skills: [], registry: await todoRegistry() }))
  expect(bodies).toHaveLength(3)
  expect(bodies[2]!.tool_choice).toBe("none")
  expect(lastSent(2)).toContain("have not written")
  expect(lastSent(2)).not.toContain("nháp")
  expect(events.some((e) => e.type === "notice" && e.text.includes("bản nháp") && e.text.includes("(1/2)"))).toBe(true)
  expect(done(events).recoveries).toEqual([{ kind: "draft", attempt: 1 }])
  const stored = JSON.stringify(done(events).messages)
  expect(stored).not.toContain("Cấu trúc trả lời")
  expect(stored).toContain("FPT: nhận định đầy đủ.")
  // Lời gọi đóng vẫn giữ: dù sao danh sách cũng đã xong.
  expect(done(events).messages.map((m) => m.role)).toEqual(["user", "assistant", "tool", "assistant", "tool", "assistant"])
})

test("invented figures beside a closing todo_write are dropped from history too, the call stays", async () => {
  const closed = { todos: [{ content: "Phân tích FPT", status: "completed" }] }
  const invented = "Tôi đã lấy dữ liệu tài chính của FPT.\n\nNguồn: `financial_ratios` · 05/11/2026.\n\nP/E 19,5 lần, ROE 27,2%."
  respond = (_body, n) => (n === 0 ? toolCall("todo_write", closed, "call_t", invented) : n === 1 ? answer("Chưa có dữ liệu FPT trong lượt này.") : undefined)
  const events = await collect(runAgent({ history: [], input: "Phân tích FPT", skills: [], registry: await todoRegistry() }))
  expect(done(events).recoveries).toEqual([{ kind: "unfetched", attempt: 1 }])
  const stored = JSON.stringify(done(events).messages)
  expect(stored).not.toContain("19,5")
  expect(stored).toContain("call_t")
})

test("a preamble that opens a todo list goes on (the early stop is only for a closing call)", async () => {
  const open = { todos: [{ content: "Lấy dữ liệu", status: "in_progress" }, { content: "Kết luận", status: "pending" }] }
  respond = (_body, n) => (n === 0 ? toolCall("todo_write", open, "call_t", "Để mình lấy dữ liệu.") : undefined)
  const events = await collect(runAgent({ history: [], input: "x", skills: [], registry: await todoRegistry() }))
  expect(bodies).toHaveLength(2)
  expect(JSON.stringify(done(events).messages.at(-1))).toContain("Kết quả: xong.")
})

test("echoed todo lines are cut from a real answer before it is stored", async () => {
  respond = (_body, n) => (n === 0 ? answer("Câu trả lời thật.\n\n*(Đã cập nhật việc cần làm: 1/3 xong)*\n") : undefined)
  const events = await collect(runAgent({ history: [], input: "x", skills: [], registry: registry() }))
  expect(bodies).toHaveLength(1)
  const stored = JSON.stringify(done(events).messages)
  expect(stored).toContain("Câu trả lời thật.")
  expect(stored).not.toContain("Đã cập nhật việc cần làm")
})

test("with a step cap, a recovery run gets only the steps left and the summary still comes last", async () => {
  await saveConfig({ provider: "groq", model: "tooly", maxSteps: 2 })
  try {
    respond = (_body, n) => (n === 0 ? answer("") : undefined)
    const events = await collect(runAgent({ history: [], input: "x", skills: [], registry: registry() }))
    // Request 1 rỗng, lần chạy khôi phục còn một bước: bản tóm tắt bắt buộc.
    expect(bodies).toHaveLength(2)
    expect(bodies[1]!.tool_choice).toBe("none")
    expect(JSON.stringify(done(events).messages.at(-1))).toContain("Kết quả: xong.")
  } finally {
    await saveConfig({ provider: "groq", model: "tooly", maxSteps: undefined })
  }
})

test("a malformed Gemini call is sent back with tools on, and the tool then runs", async () => {
  respond = (_body, n) => (n === 0 ? answer("", "MALFORMED_FUNCTION_CALL") : n === 1 ? toolCall("current_time", {}, "call_m") : undefined)
  const events = await collect(runAgent({ history: [], input: "x", skills: [], registry: registry() }))
  expect(bodies).toHaveLength(3)
  expect(bodies[1]!.tool_choice).not.toBe("none")
  expect(tools(events)).toEqual(["current_time"])
  expect(done(events).recoveries).toEqual([{ kind: "malformed", attempt: 1 }])
  expect(JSON.stringify(done(events).messages.at(-1))).toContain("Kết quả: xong.")
})

test("a provider filter gives up at once: no request spent asking again", async () => {
  respond = (_body, n) => (n === 0 ? answer("", "content_filter") : undefined)
  const events = await collect(runAgent({ history: [], input: "x", skills: [], registry: registry() }))
  expect(bodies).toHaveLength(1)
  expect(done(events).unanswered).toBe(true)
  expect(events.some((e) => e.type === "notice" && e.text.includes("rỗng"))).toBe(true)
})

test("a promise without a tool call is sent back once with tools on, and the tool then runs", async () => {
  respond = (_body, n) => (n === 0 ? answer("Mình sẽ lấy giờ hiện tại:") : n === 1 ? toolCall("current_time", {}, "call_p") : undefined)
  const events = await collect(runAgent({ history: [], input: "mấy giờ rồi", skills: [], registry: registry() }))
  expect(bodies).toHaveLength(3)
  expect(bodies[1]!.tool_choice).not.toBe("none")
  expect(lastSent(1)).toContain("without any tool call")
  expect(tools(events)).toEqual(["current_time"])
  expect(done(events).recoveries).toEqual([{ kind: "promise", attempt: 1 }])
  // Lời hứa không được giữ: câu trả lời đi sau tool result.
  expect(JSON.stringify(done(events).messages)).not.toContain("Mình sẽ lấy giờ hiện tại")
})

test("13/11 m3: sources down, an honest answer that offers to compute from the user's price is kept as is", async () => {
  const offer =
    "Mình chưa thể lấy được giá đóng cửa gần nhất của HPG vì nguồn dữ liệu đang lỗi.\n\nBạn vui lòng thử lại sau vài phút hoặc cung cấp giá đóng cửa gần nhất mà bạn đang theo dõi, mình sẽ tính toán ngay giúp bạn."
  respond = (_body, n) => (n === 0 ? toolCall("mcp__ot__source", {}, "call_1") : n === 1 ? answer(offer) : undefined)
  const events = await collect(runAgent({ history: [], input: "Mua 1.500 cổ phiếu HPG ở giá đóng cửa gần nhất thì hết bao nhiêu?", skills: [], registry: failingSource() }))
  expect(bodies).toHaveLength(2)
  expect(done(events).recoveries).toBeUndefined()
  expect(done(events).dataGaps).toEqual(["source"])
  // Chỉ hiển thị một lần: không có câu trả lời thứ hai được stream sau một lần cứu.
  const shown = events.flatMap((e) => (e.type === "text-delta" ? [e.text] : [])).join("")
  expect(shown.split("mình sẽ tính toán ngay")).toHaveLength(2)
  expect(JSON.stringify(done(events).messages.at(-1))).toContain("mình sẽ tính toán ngay")
})

test("an answer that ends with an offer or a question costs exactly one request", async () => {
  respond = (_body, n) => (n === 0 ? answer("VCB đóng cửa 57.200đ.\n\nBạn có muốn mình lấy thêm dữ liệu khối ngoại không?") : undefined)
  const events = await collect(runAgent({ history: [], input: "giá VCB", skills: [], registry: registry() }))
  expect(bodies).toHaveLength(1)
  expect(done(events).recoveries).toBeUndefined()
})

test("with a step cap, a summary that names what is missing is kept as the answer, not sent back", async () => {
  await saveConfig({ provider: "groq", model: "tooly", maxSteps: 2 })
  try {
    respond = (_body, n) => (n === 0 ? toolCall("current_time", {}, "call_c") : n === 1 ? answer("Tôi cần tra cứu thêm BCTC quý 3.") : undefined)
    const events = await collect(runAgent({ history: [], input: "x", skills: [], registry: registry() }))
    expect(bodies).toHaveLength(2)
    expect(JSON.stringify(done(events).messages.at(-1))).toContain("Tôi cần tra cứu thêm BCTC quý 3.")
    expect(done(events).unanswered).toBeUndefined()
    expect(done(events).recoveries).toBeUndefined()
  } finally {
    await saveConfig({ provider: "groq", model: "tooly", maxSteps: undefined })
  }
})

test("next turn: the answer of an 'answer + close todo' step is sent after its tool result (30/10)", async () => {
  const closed = { todos: [{ content: "Lấy dữ liệu", status: "completed" }] }
  respond = (_body, n) => (n === 0 ? toolCall("todo_write", closed, "call_t", "Phân tích 3 mã xong.") : n === 1 ? answer("VCB: đi sâu.") : undefined)
  const r = await todoRegistry()
  const first = await collect(runAgent({ history: [], input: "Phân tích 3 mã", skills: [], registry: r }))
  const history = done(first).messages
  // Lưu đúng như đã stream: file session giữ thứ tự của bước.
  expect(history.map((m) => m.role)).toEqual(["user", "assistant", "tool"])
  await collect(runAgent({ history, input: "Đi sâu vào mã VCB", skills: [], registry: r }))
  const sent = bodies[1]!.messages.filter((m) => m.role !== "system")
  expect(sent.map((m) => m.role)).toEqual(["user", "assistant", "tool", "assistant", "user"])
  expect(JSON.stringify(sent[1])).toContain("tool_calls")
  expect(JSON.stringify(sent[1])).not.toContain("Phân tích 3 mã xong.")
  expect(JSON.stringify(sent[3])).toContain("Phân tích 3 mã xong.")
  expect(JSON.stringify(sent[4])).toContain("Đi sâu vào mã VCB")
})

const INVENTED = "Tôi đã lấy dữ liệu tài chính của FPT.\n\nNguồn: `financial_ratios` · 05/11/2026.\n\nP/E 19,5 lần, ROE 27,2%."

test("figures no tool fetched are sent back once with tools on and never stored", async () => {
  respond = (_body, n) => (n === 0 ? answer(INVENTED) : n === 1 ? toolCall("current_time", {}, "call_u") : n === 2 ? answer("Không có dữ liệu tài chính của FPT.") : undefined)
  const events = await collect(runAgent({ history: [], input: "Phân tích FPT", skills: [], registry: registry() }))
  expect(bodies).toHaveLength(3)
  expect(bodies[1]!.tool_choice).not.toBe("none")
  expect(lastSent(1)).toContain("No tool has run")
  // Lời nhắc tự đứng riêng: câu trả lời bị bỏ không bao giờ được nhắc tới với model.
  expect(lastSent(1)).not.toContain("bị bỏ")
  expect(tools(events)).toEqual(["current_time"])
  expect(events.some((e) => e.type === "notice" && e.text.includes("đừng dùng các số đó"))).toBe(true)
  expect(done(events).recoveries).toEqual([{ kind: "unfetched", attempt: 1 }])
  expect(JSON.stringify(done(events).messages)).not.toContain("19,5")
})

test("figures still unfetched after the retry stay, and the user is told", async () => {
  respond = (_body, n) => (n <= 1 ? answer(INVENTED) : undefined)
  const events = await collect(runAgent({ history: [], input: "Phân tích FPT", skills: [], registry: registry() }))
  expect(bodies).toHaveLength(2)
  expect(events.some((e) => e.type === "notice" && e.text.includes("chưa được kiểm chứng"))).toBe(true)
  expect(done(events).recoveries).toEqual([{ kind: "unfetched", attempt: 1 }])
  expect(JSON.stringify(done(events).messages)).toContain("19,5")
})

test("figures from an earlier turn cost no request when the answer cites them again", async () => {
  respond = (_body, n) => (n === 0 ? answer(INVENTED) : undefined)
  const history: ModelMessage[] = [
    { role: "user", content: "Phân tích FPT" },
    { role: "assistant", content: "P/E 19,5 lần, ROE 27,2% (Vietstock)." },
  ]
  const events = await collect(runAgent({ history, input: "Nhắc lại số vừa rồi", skills: [], registry: registry() }))
  expect(bodies).toHaveLength(1)
  expect(done(events).recoveries).toBeUndefined()
})

test("a continued answer gets no warning: its figures sit in the part before the cut", async () => {
  respond = (_body, n) => (n === 0 ? answer("FPT: doanh thu", "length") : n === 1 ? answer(INVENTED) : undefined)
  const events = await collect(runAgent({ history: [], input: "Phân tích FPT", skills: [], registry: registry() }))
  expect(bodies).toHaveLength(2)
  expect(events.some((e) => e.type === "notice" && e.text.includes("chưa được kiểm chứng"))).toBe(false)
})

test("figures beside a real tool result cost no request", async () => {
  respond = (_body, n) => (n === 0 ? toolCall("current_time", {}, "call_d") : n === 1 ? answer(INVENTED) : undefined)
  const events = await collect(runAgent({ history: [], input: "Phân tích FPT", skills: [], registry: registry() }))
  expect(bodies).toHaveLength(2)
  expect(done(events).recoveries).toBeUndefined()
})

test("a fragment answer is sent back once with tools on and never stored", async () => {
  respond = (_body, n) => (n === 0 ? answer(" hoặc FPT không, hoặc bạn muốn mình phản biện?") : n === 1 ? answer("VCB: phân tích sâu.") : undefined)
  const events = await collect(runAgent({ history: [], input: "Đi sâu vào mã VCB", skills: [], registry: registry() }))
  expect(bodies).toHaveLength(2)
  expect(bodies[1]!.tool_choice).not.toBe("none")
  // Lời nhắc tự đứng riêng: mẩu bị bỏ không bao giờ được nhắc tới với model.
  expect(lastSent(1)).toContain("the user's latest message")
  expect(lastSent(1)).not.toContain("cụt")
  expect(events.some((e) => e.type === "notice" && e.text.includes("cụt đầu"))).toBe(true)
  expect(done(events).recoveries).toEqual([{ kind: "fragment", attempt: 1 }])
  const stored = JSON.stringify(done(events).messages)
  expect(stored).not.toContain("hoặc FPT không")
  expect(stored).toContain("VCB: phân tích sâu.")
  expect(done(events).messages.map((m) => m.role)).toEqual(["user", "assistant"])
})


test("v45 native gateway-owned retries do not redeliver503 or terminal424", async () => {
  for(const status of [503,424]) {
    bodies.length=0
    respond=()=>Response.json({error:{message:"synthetic terminal failure"}},{status})
    const events:AgentEvent[]=[]
    for await(const event of runAgent({history:[],input:"Xin chào",skills:[],registry:registry(),providerRetry:{maxRetries:0}}))events.push(event)
    expect(bodies.length).toBe(1)
    expect(events.some(e=>e.type==="error")).toBe(true)
  }
})
test("v45 caller JSON contract buffers rejected raw final and repairs format only once", async () => {
  const answer=JSON.stringify({value:null,reason:"No source available in this synthetic fixture",evidence:[]})
  respond=(_body,n)=>sse([chunk({role:"assistant",content:n===0?"invalid raw prose":answer}),chunk({},"stop")])
  const events:AgentEvent[]=[]
  const contract={version:"synthetic-test-v1",refusalSchema:{type:"object",required:["value","reason","evidence"],properties:{value:{type:"null"},reason:{type:"string",minLength:1},evidence:{type:"array"}}}}
  for await(const event of runAgent({history:[],input:"Return caller JSON.\nPUBLIC_RESPONSE_CONTRACT_V1="+JSON.stringify(contract),skills:[],registry:registry(),providerRetry:{maxRetries:0},financePolicy:{enabled:true,machineResponse:true},maxSteps:5}))events.push(event)
  expect(bodies.length).toBe(2)
  expect(events.filter(e=>e.type==="text-delta")).toHaveLength(0)
  expect(events.some(e=>e.type==="notice"&&e.text.includes("invalid raw prose"))).toBe(true)
  const done=events.findLast(e=>e.type==="done")
  expect(done?.type==="done"&&JSON.stringify(done.messages).includes("No source available")).toBe(true)
})

test("v45 grounded mode preserves finite MCP JSON Schema constraints on the actual SDK wire",async()=>{
 const r=registry()
 const inputSchema={type:"object" as const,properties:{symbol:{type:"string" as const},from:{type:"string" as const},to:{type:"string" as const}},additionalProperties:false,anyOf:[{properties:{symbol:{const:"SYN"}},required:["symbol"]}],oneOf:[{required:["from"]},{required:["to"]}],not:{required:["from","to"]}}
 r.register({name:"source_contract",description:"synthetic finite contract",source:"mcp:fixture",readOnly:true,input:inputSchema,execute:async()=>"{}"})
 for await(const _ of runAgent({history:[],input:"Xin chào",skills:[],registry:r,groundedFinancial:true,providerRetry:{maxRetries:0}})){}
 const sent=(bodies[0]!.tools as {function:{name:string;parameters:unknown}}[]).find(t=>t.function.name==="source_contract")
 expect(sent!.function.parameters).toEqual(inputSchema)
})

test("v45 SDK schema rejection is local proof; one lossless argument correction keeps original identity",async()=>{
 const r=registry();let executions=0
 r.register({name:"strict_source",description:"synthetic source",source:"mcp:fixture",readOnly:true,input:{type:"object",properties:{symbol:{type:"string"},count:{type:"integer"}},required:["symbol","count"],additionalProperties:false},execute:async()=>{executions++;return JSON.stringify({data:{symbol:"SYN",last:12},availability:"available"})}})
 script=[{tool:"strict_source",args:{symbol:"SYN",count:"5"}},{tool:"strict_source",args:{symbol:"SYN",count:5}}]
 const events:AgentEvent[]=[]
 for await(const event of runAgent({history:[],input:"Read synthetic source for SYN count5",skills:[],registry:r,groundedFinancial:true,providerRetry:{maxRetries:0},financePolicy:{enabled:true,machineResponse:false},maxSteps:6}))events.push(event)
 expect(executions).toBe(1)
 const notices=events.flatMap(e=>{if(e.type!=="notice")return[];try{return [JSON.parse(e.text)]}catch{return[]}})
 expect(notices.some(x=>x.event==="financial_local_rejection"&&x.code==="invalid_tool_input"&&x.sdk_call_id==="call_1")).toBe(true)
 expect(notices.some(x=>x.event==="financial_call_audit"&&x.sdk_call_id==="call_2"&&x.original_sdk_call_id==="call_1"&&x.correction_used===1)).toBe(true)
})

test("v46-update B0 and B1 apply identical actual SDK finite-schema validation",async()=>{
 for(const enabled of [false,true]) {
  bodies.length=0
  const r=registry();let executions=0
  r.register({name:"v46_strict_source",description:"synthetic authoritative MCP contract",source:"mcp:fixture",readOnly:true,input:{type:"object",properties:{symbol:{type:"string"},count:{type:"integer"}},required:["symbol","count"],additionalProperties:false,oneOf:[{properties:{symbol:{const:"SYN"}}}]},execute:async()=>{executions++;return JSON.stringify({data:{symbol:"SYN",last:12},availability:"available"})}})
  script=[{tool:"v46_strict_source",args:{symbol:"SYN",count:"5"}},{tool:"v46_strict_source",args:{symbol:"SYN",count:5}}]
  const events:AgentEvent[]=[]
  for await(const event of runAgent({history:[],input:"Read synthetic source for SYN count5",skills:[],registry:r,groundedFinancial:true,providerRetry:{maxRetries:0},financePolicy:enabled?{enabled:true,machineResponse:false}:undefined,toolAuditContext:()=>({provider_request_index:bodies.length,memory_session:"A",memory_turn:3,native_session_id:"native-A"}),maxSteps:6}))events.push(event)
  expect(executions).toBe(1)
  const notices=events.flatMap(e=>{if(e.type!=="notice")return[];try{return[JSON.parse(e.text)]}catch{return[]}})
  expect(notices.some(x=>x.event==="financial_local_rejection"&&x.sdk_call_id==="call_1"&&x.origin_sdk_call_id==="call_1"&&x.origin_provider_request_index===1&&x.origin_memory_session==="A"&&x.origin_memory_turn===3)).toBe(true)
  expect(notices.some(x=>x.code==="policy_guard_rejected")).toBe(false)
 }
})


test("v46-update exhausted invalid financial contract preserves raw diagnostics but accepts no answer",async()=>{
 const raw="not a requested JSON object"
 respond=()=>sse([chunk({role:"assistant",content:raw}),chunk({},"stop")])
 const events:AgentEvent[]=[]
 const contract={version:"synthetic-test-v1",refusalSchema:{type:"object",required:["value","reason","evidence"],properties:{value:{type:"null"},reason:{type:"string",minLength:1},evidence:{type:"array"}}}}
 for await(const event of runAgent({history:[],input:"Return caller JSON.\nPUBLIC_RESPONSE_CONTRACT_V1="+JSON.stringify(contract),skills:[],registry:registry(),providerRetry:{maxRetries:0},financePolicy:{enabled:true,machineResponse:true},maxSteps:5}))events.push(event)
 expect(bodies.length).toBe(2)
 const notices=events.flatMap(e=>{if(e.type!=="notice")return[];try{return[JSON.parse(e.text)]}catch{return[]}})
 expect(notices.filter(x=>x.event==="financial_rejected_final")).toHaveLength(1)
 expect(notices.find(x=>x.event==="financial_contract_invalid")?.raw_final).toBe(raw)
 const final=done(events)
 expect(final.unanswered).toBe(true)
 expect(JSON.stringify(final.messages)).not.toContain(raw)
 expect(events.filter(e=>e.type==="text-delta")).toHaveLength(0)
 expect(JSON.stringify(final.messages)).toContain("không có câu trả lời đáp ứng hợp đồng")
})

test("v46-update reused SDK id in two actual provider generations has two origins and truthful replays",async()=>{
 const r=registry();let executions=0
 r.register({name:"v46_repeated_id",description:"synthetic strict source",source:"mcp:fixture",readOnly:true,input:{type:"object",properties:{symbol:{type:"string"},count:{type:"integer"}},required:["symbol","count"],additionalProperties:false},execute:async()=>{executions++;return "{}"}})
 const valid=JSON.stringify({value:null,reason:"No source data was retrieved by these invalid synthetic requests",evidence:[]})
 respond=(_body,n)=>n===0?toolCall("v46_repeated_id",{symbol:"AAA",count:"bad"},"same-sdk"):n===1?toolCall("v46_repeated_id",{symbol:"BBB",count:"also-bad"},"same-sdk"):n===2?answer("invalid caller JSON"):answer(valid)
 const contract={version:"synthetic-test-v1",refusalSchema:{type:"object",required:["value","reason","evidence"],properties:{value:{type:"null"},reason:{type:"string",minLength:1},evidence:{type:"array"}}}}
 const events:AgentEvent[]=[]
 for await(const event of runAgent({history:[],input:"Return caller JSON.\nPUBLIC_RESPONSE_CONTRACT_V1="+JSON.stringify(contract),skills:[],registry:r,groundedFinancial:true,providerRetry:{maxRetries:0},financePolicy:{enabled:true,machineResponse:true},toolAuditContext:()=>({provider_request_index:bodies.length,memory_session:"A",memory_turn:1,native_session_id:"native-A"}),maxSteps:8}))events.push(event)
 expect(executions).toBe(0)
 expect(bodies.length).toBe(4)
 const notices=events.flatMap(e=>{if(e.type!=="notice")return[];try{return[JSON.parse(e.text)]}catch{return[]}})
 const originals=notices.filter(x=>x.event==="financial_local_rejection"&&!x.replay_of)
 expect(originals.map(x=>[x.sdk_call_id,x.origin_provider_request_index,JSON.parse(x.rawInput).symbol])).toEqual([["same-sdk",1,"AAA"],["same-sdk",2,"BBB"]])
 const replays=notices.filter(x=>x.event==="financial_local_rejection"&&x.replay_of)
 expect(replays.map(x=>x.replay_of.origin_provider_request_index)).toEqual([1,2])
 expect(replays.every(x=>x.sdk_call_id==="same-sdk"&&x.replay_of.origin_sdk_call_id==="same-sdk")).toBe(true)
 expect(done(events).unanswered).toBeUndefined()
})

// --- Ngân sách request (request-budget.ts, issue #278 R3) ---

test("a request budget: a model that keeps calling tools gets the summary step in time and never passes the cap", async () => {
  // Không bao giờ tự trả lời: mỗi bước đều gọi một tool trừ khi tool bị tắt.
  respond = (body) => (body.tool_choice === "none" ? answer("Tổng kết: HPG chưa đủ dữ liệu.") : toolCall("current_time", {}, `call_${bodies.length}`))
  const events = await collect(runAgent({ history: [], input: "Giá HPG?", skills: [], registry: registry(), maxRequests: 6 }))
  const sent = bodies.filter((b) => (b as { stream?: boolean }).stream)
  expect(sent.length).toBeLessThanOrEqual(6)
  // Request tóm tắt là request cuối, với tool tắt, được gửi khi phần dự trữ còn lại.
  expect(sent.at(-1)!.tool_choice).toBe("none")
  expect(sent.length).toBe(6 - 2 + 1)
  expect(events.some((e) => e.type === "notice" && e.text.includes("Gần chạm trần 6 request"))).toBe(true)
  const shown = events.flatMap((e) => (e.type === "text-delta" ? [e.text] : [])).join("")
  expect(shown).toContain("Tổng kết")
})

test("a request budget counts retries: rate-limited requests spend it, and nothing is sent past the cap", async () => {
  failFirst = 3 // ba lần 429, mỗi lần là một request mà wrapper retry gửi lại
  // `respond` phải đứng ngoài cuộc trong lúc các lỗi 429 được trả (fetch giả hỏi nó trước).
  respond = (body, n) => (n < 3 ? undefined : body.tool_choice === "none" ? answer("Tổng kết.") : toolCall("current_time", {}, `call_${bodies.length}`))
  const events = await collect(runAgent({ history: [], input: "Giá HPG?", skills: [], registry: registry(), maxRequests: 6 }))
  const sent = bodies.filter((b) => (b as { stream?: boolean }).stream)
  expect(failFirst).toBe(0) // cả ba lỗi 429 đều thực sự đã được trả
  expect(sent.length).toBeLessThanOrEqual(6)
  expect(events.some((e) => e.type === "retry")).toBe(true)
})

test("a request budget: when retries spend the reserve the summary is refused, the turn ends with an error, and nothing loops", async () => {
  // Các bước tool cho đến khi ngân sách đóng, rồi bản tóm tắt gặp 429 cho đến khi không còn gì.
  let summaryTries = 0
  respond = (body) => {
    if (body.tool_choice !== "none") return toolCall("current_time", {}, `call_${bodies.length}`)
    summaryTries++
    return Response.json({ error: { message: "rate limited" } }, { status: 429 })
  }
  const started = Date.now()
  const events = await collect(runAgent({ history: [], input: "Giá HPG?", skills: [], registry: registry(), maxRequests: 4 }))
  const sent = bodies.filter((b) => (b as { stream?: boolean }).stream)
  expect(sent.length).toBe(4)
  // Hai bước tool, rồi bản tóm tắt và một lần retry nó: lần thử thứ ba bị từ chối, không được gửi.
  expect(summaryTries).toBe(2)
  expect(events.some((e) => e.type === "error")).toBe(true)
  expect(Date.now() - started).toBeLessThan(5_000)
})

test("a request budget of 1 is honoured: the first step is the answer, tools off", async () => {
  respond = (body) => (body.tool_choice === "none" ? answer("Chưa lấy dữ liệu: trần 1 request.") : toolCall("current_time", {}, "c"))
  await collect(runAgent({ history: [], input: "Giá HPG?", skills: [], registry: registry(), maxRequests: 1 }))
  const sent = bodies.filter((b) => (b as { stream?: boolean }).stream)
  expect(sent).toHaveLength(1)
  expect(sent[0]!.tool_choice).toBe("none")
})

test("a request budget: a stop-gate recovery fits in it, and the budget is released after the turn", async () => {
  // Đầu tiên là một câu trả lời rỗng (cổng gửi trả lại), rồi một câu trả lời thật.
  respond = (_body, n) => (n === 0 ? answer("") : answer("HPG 27.100 đồng."))
  const events = await collect(runAgent({ history: [], input: "Giá HPG?", skills: [], registry: registry(), maxRequests: 3 }))
  expect(bodies.filter((b) => (b as { stream?: boolean }).stream).length).toBeLessThanOrEqual(3)
  expect(done(events).unanswered).toBeUndefined()
  // Một lượt sau không có ngân sách thì không bị giới hạn bởi lượt trước.
  bodies.length = 0
  respond = (_body, n) => (n < 6 ? toolCall("current_time", {}, `c${n}`) : answer("Xong."))
  await collect(runAgent({ history: [], input: "Giá HPG?", skills: [], registry: registry() }))
  expect(bodies.filter((b) => (b as { stream?: boolean }).stream).length).toBe(7)
})

test("a request budget that is not a whole number of at least 1 is a setup error, before any request", async () => {
  for (const maxRequests of [Number.NaN, 0, -3, 2.5, Number.POSITIVE_INFINITY]) {
    bodies.length = 0
    await expect(collect(runAgent({ history: [], input: "Giá HPG?", skills: [], registry: registry(), maxRequests }))).rejects.toThrow("maxRequests")
    expect(bodies.filter((b) => (b as { stream?: boolean }).stream)).toHaveLength(0)
  }
})

/** Một tool dữ liệu có server trả về isError (eval replay bị trượt): là lỗi tool, không phải mất nguồn. */
function erroringSource() {
  const r = registry()
  r.register({
    name: "mcp__ot__ratios",
    description: "a data tool",
    input: z.object({}),
    readOnly: true,
    async execute() {
      throw new Error('[replay] Không có trong bản ghi: {"name":"ratios"}')
    },
  })
  return r
}

const ECHOED_NUDGE = "If no data is available for any part, state clearly what is missing."

test("#414: every data call errored, the model echoes the rescue twice: the harness answers, the turn is not completed", async () => {
  respond = (_body, n) => (n === 0 ? toolCall("mcp__ot__ratios", {}, "call_1") : n === 1 ? answer("") : answer(ECHOED_NUDGE))
  const events = await collect(runAgent({ history: [], input: "So sánh P/E và ROE của VCB với BID.", skills: [], registry: erroringSource() }))
  expect(bodies).toHaveLength(4)
  // Cả hai lần cứu (request 2 và 3) đều nêu tên tool bị lỗi, tool tắt: lời nhắc không bao giờ được lưu.
  for (const n of [2, 3]) {
    expect(lastSent(n)).toContain("returned no data this turn: ratios")
    expect(bodies[n]!.tool_choice).toBe("none")
  }
  expect(done(events).recoveries).toEqual([{ kind: "empty", attempt: 1 }, { kind: "nudge-echo", attempt: 2 }])
  expect(done(events).fallback).toBe(true)
  expect(done(events).unanswered).toBe(true)
  const last = JSON.stringify(done(events).messages.at(-1))
  expect(last).toContain("ratios")
  expect(last).toContain("tool báo lỗi")
  expect(JSON.stringify(done(events).messages)).not.toContain(ECHOED_NUDGE)
  expect(events.some((event) => event.type === "retract")).toBe(true)
  // Không phải mất nguồn: không có dòng khoảng trống cho UI.
  expect(done(events).dataGaps).toBeUndefined()
})

test("#414: an echoed instruction sent back once, then a real answer is kept", async () => {
  const real = "Hiện chưa lấy được P/E và ROE của VCB và BID: tool dữ liệu báo lỗi. Bạn thử hỏi lại sau."
  respond = (_body, n) => (n === 0 ? toolCall("mcp__ot__ratios", {}, "call_1") : n === 1 ? answer("") : n === 2 ? answer(ECHOED_NUDGE) : answer(real))
  const events = await collect(runAgent({ history: [], input: "So sánh P/E và ROE của VCB với BID.", skills: [], registry: erroringSource(), maxSteps: 10 }))
  expect(done(events).recoveries?.map((r) => r.kind)).toEqual(["empty", "nudge-echo"])
  expect(done(events).unanswered).toBeUndefined()
  expect(done(events).fallback).toBeUndefined()
  expect(JSON.stringify(done(events).messages.at(-1))).toContain("Hiện chưa lấy được")
})

test("#414 review: an echoed instruction at the step cap is never the answer", async () => {
  respond = (_body, n) => (n === 0 ? toolCall("mcp__ot__ratios", {}, "call_1") : n === 1 ? answer("") : answer(ECHOED_NUDGE))
  const events = await collect(runAgent({ history: [], input: "So sánh P/E và ROE của VCB với BID.", skills: [], registry: erroringSource(), maxSteps: 3 }))
  expect(bodies).toHaveLength(3)
  expect(done(events).recoveries).toEqual([{ kind: "empty", attempt: 1 }])
  expect(done(events).unanswered).toBe(true)
  expect(done(events).fallback).toBe(true)
  expect(JSON.stringify(done(events).messages)).not.toContain(ECHOED_NUDGE)
  // Màn hình: phần lặp lại được rút về trước khi câu trả lời riêng của harness được viết ra.
  const retract = events.findLastIndex((event) => event.type === "retract")
  const text = events.findLastIndex((event) => event.type === "text-delta" && event.text.includes("chưa lấy được dữ liệu"))
  expect(retract).toBeGreaterThan(-1)
  expect(text).toBeGreaterThan(retract)
})

test("/context preview: the request in send order, tools grouped by source, history and MCP detail", async () => {
  const { previewContext } = await import("../src/core/agent")
  const r = registry()
  r.register({ name: "mcp__ot__quote", description: "giá", input: z.object({ s: z.string() }), readOnly: true, source: "mcp:ot", execute: async () => ({ output: "x" }) })
  const history: ModelMessage[] = [
    { role: "user", content: "Giá FPT?" },
    { role: "assistant", content: "FPT 120.000" },
  ]
  const p = await previewContext({ input: "", skills: [], registry: r, history, serverInstructions: () => [{ server: "ot", text: "Dùng quote." }] })
  expect(p.sections.map((s) => s.kind)).toEqual(["system", "tools", "messages"])
  expect(p.toolsFirst).toBe(false)
  const tools = p.sections[1]!
  expect(tools.rows.map((row) => row.id)).toEqual(["tools:builtin", "tools:mcp:ot"])
  expect(tools.rows[1]!.text).toContain("mcp__ot__quote")
  // Mục này đếm đúng những gì hàng tool_schemas đã đếm (theo từng tool, nên làm tròn có thể cộng thêm một token mỗi tool).
  const counted = p.report.find((row) => row.id === "tool_schemas")!.tokens
  expect(tools.tokens - counted).toBeGreaterThanOrEqual(0)
  expect(tools.tokens - counted).toBeLessThanOrEqual(tools.rows.reduce((n, row) => n + (row.count ?? 0), 0))
  expect(p.sections[2]!.rows.map((row) => row.id)).toContain("history")
  expect(p.sections[2]!.rows.at(-1)).toMatchObject({ id: "input", pending: true })
  expect(p.history).toMatchObject({ turns: 1, messages: 2 })
  expect(p.mcp).toEqual([{ server: "ot", chars: 11, tokens: expect.any(Number), cut: false }])
})

// --- Thứ tự tool qua các bước và các lượt (prompt cache): các tool được gửi chỉ có thể tăng thêm ở cuối ---

/** Liệu `next` có gửi mọi tool của `prev`, theo cùng thứ tự, trước bất kỳ tool mới nào hay không. */
const extendsTools = (prev: string[], next: string[]) => prev.every((name, i) => next[i] === name)

test("prompt cache: a multi-tool load keeps its order into the next turn (read-only)", async () => {
  const r = bigRegistry(60)
  await saveConfig({ toolSearch: "on" })
  // Model yêu cầu t031 trước t007: không theo thứ tự tên.
  script = [
    { tool: "tool_search", args: { query: "select:t031,t007" } },
    { tool: "mcp__big__t031", args: { symbol: "FPT" } },
  ]
  const first = done(await collect(runAgent({ history: [], input: "giá FPT", skills: [], registry: r })))
  const lastOfTurn = toolNames(bodies.at(-1))
  script = undefined
  bodies.length = 0
  await collect(runAgent({ history: first.messages, input: "còn HPG?", skills: [], registry: r, prevClock: first.clock }))
  expect({ prev: lastOfTurn, next: toolNames(bodies[0]), ok: extendsTools(lastOfTurn, toolNames(bodies[0])) }).toMatchObject({ ok: true })
})

test("prompt cache: in ask mode a tool loaded this turn keeps its place after the write tools next turn", async () => {
  const { Workspace } = await import("../src/core/fs/workspace")
  const { FileState } = await import("../src/core/fs/file-state")
  const { FileHistory } = await import("../src/core/fs/history")
  const { writeFileTool, editFileTool } = await import("../src/core/tools/fs/write")
  const { PermissionGate } = await import("../src/core/permission")
  const { mkdir } = await import("node:fs/promises")
  const project = path.join(home, "du-an-thu-tu")
  await mkdir(project, { recursive: true })
  const r = bigRegistry(60)
  const workspace = new Workspace(project, { data: path.join(home, "data") })
  const deps = { workspace, state: new FileState(), history: new FileHistory(path.join(home, "fh2")) }
  r.workspace = workspace
  r.gate = new PermissionGate({ load: async () => [], save: async () => {} })
  r.register(writeFileTool(deps))
  r.register(editFileTool(deps))
  r.gate.setMode("ask")
  await saveConfig({ toolSearch: "on" })
  script = [
    { tool: "tool_search", args: { query: "select:t007" } },
    { tool: "mcp__big__t007", args: { symbol: "FPT" } },
  ]
  const first = done(await collect(runAgent({ history: [], input: "giá FPT", skills: [], registry: r })))
  const lastOfTurn = toolNames(bodies.at(-1))
  script = undefined
  bodies.length = 0
  await collect(runAgent({ history: first.messages, input: "còn HPG?", skills: [], registry: r, prevClock: first.clock }))
  expect({ prev: lastOfTurn, next: toolNames(bodies[0]), ok: extendsTools(lastOfTurn, toolNames(bodies[0])) }).toMatchObject({ ok: true })
})

test("prompt cache: across turns and steps every request sends the previous request's tools in the same order, new ones last", async () => {
  const { readResultTool } = await import("../src/core/tools/builtin/read-result")
  const r = bigRegistry(60)
  r.register(readResultTool())
  await saveConfig({ toolSearch: "on" })
  toolUsage = { prompt_tokens: 100, completion_tokens: 5 }
  usage = { prompt_tokens: 120, completion_tokens: 5 }
  const reported: string[][] = []
  const turn = async (history: ModelMessage[], input: string, steps: { tool: string; args: object }[]) => {
    script = steps
    const events = await collect(runAgent({ history, input, skills: [], registry: r }))
    for (const e of events) if (e.type === "step-usage" && e.tools) reported.push(e.tools)
    return done(events)
  }
  // Lượt 1: hai lần nạp (lần thứ hai nêu các tool không theo thứ tự tên) và các lời gọi. Lượt 2: người dùng nêu tên
  // read_result, rồi một lần nạp nữa. Lượt 3: một câu trả lời thường.
  const first = await turn([], "giá FPT", [
    { tool: "tool_search", args: { query: "select:t040" } },
    { tool: "mcp__big__t040", args: { symbol: "FPT" } },
    { tool: "tool_search", args: { query: "select:t031,t007" } },
    { tool: "mcp__big__t007", args: { symbol: "FPT" } },
  ])
  const second = await turn(first.messages, "đọc lại bằng read_result rồi so với HPG", [
    { tool: "tool_search", args: { query: "select:t002" } },
    { tool: "mcp__big__t002", args: { symbol: "HPG" } },
  ])
  // TUI giữ lịch sử dưới dạng tin nhắn của mọi lượt được nối thêm vào (done mang tin nhắn của chính lượt đó).
  await turn([...first.messages, ...second.messages], "tóm tắt", [])
  const sent = bodies.filter((b) => (b as { stream?: boolean }).stream).map(toolNames)
  expect(sent.length).toBeGreaterThanOrEqual(9)
  for (let i = 1; i < sent.length; i++) expect({ request: i, extends: extendsTools(sent[i - 1]!, sent[i]!), prev: sent[i - 1]!.slice(-6), next: sent[i]!.slice(-6) }).toMatchObject({ request: i, extends: true })
  // read_result được thêm vào cuối khi được nêu tên, sau mọi tool MCP đã nạp trước nó.
  const last = sent.at(-1)!
  expect(last.indexOf("read_result")).toBeGreaterThan(last.indexOf("mcp__big__t031"))
  expect(last.indexOf("mcp__big__t002")).toBeGreaterThan(last.indexOf("read_result"))
  // step-usage báo những gì mỗi request đã khai báo.
  expect(reported).toEqual(sent.slice(0, reported.length))
  expect(reported.length).toBe(sent.length)
})
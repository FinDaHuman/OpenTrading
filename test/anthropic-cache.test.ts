import { expect, test } from "bun:test"
import { createAnthropic } from "@ai-sdk/anthropic"
import { generateText, jsonSchema, stepCountIs, tool, wrapLanguageModel, type ModelMessage } from "ai"
import { createOpenRouter } from "@openrouter/ai-sdk-provider"
import { anthropicCacheMiddleware, marksCache, withCacheMarks } from "../src/core/agent"
import { languageModel } from "../src/core/providers"

const history: ModelMessage[] = [
  { role: "user", content: "Giá FPT?" },
  { role: "assistant", content: [{ type: "tool-call", toolCallId: "c1", toolName: "quote", input: { s: "FPT" } }] },
  { role: "tool", content: [{ type: "tool-result", toolCallId: "c1", toolName: "quote", output: { type: "text", value: "FPT 120.000" } }] },
]

/** Dấu đánh của một tin nhắn nằm ở đâu: trên tin nhắn, trên một trong các phần của nó (chỉ số), hoặc không ở đâu cả. */
const markOf = (m: ModelMessage) => {
  if ((m.providerOptions?.anthropic as { cacheControl?: unknown } | undefined)?.cacheControl) return "message"
  const parts = Array.isArray(m.content) ? (m.content as { providerOptions?: { anthropic?: { cacheControl?: unknown } } }[]) : []
  const at = parts.findIndex((p) => p.providerOptions?.anthropic?.cacheControl)
  return at >= 0 ? `part ${at}` : "none"
}

test("#333: the last two messages get a cache breakpoint (a tool message on its last result); the history itself is unchanged", () => {
  const marked = withCacheMarks(history)
  expect(marked.map(markOf)).toEqual(["none", "message", "part 0"])
  expect(history.every((m) => m.providerOptions === undefined)).toBe(true)
  expect(JSON.stringify(history)).not.toContain("cacheControl")
})

/** Một bước với các lời gọi song song: một tin nhắn assistant có N lời gọi, một tin nhắn tool có N kết quả. */
const parallel = (n: number): ModelMessage[] => [
  { role: "user", content: "So sánh FPT, CMG, GEE." },
  { role: "assistant", content: Array.from({ length: n }, (_, i) => ({ type: "tool-call" as const, toolCallId: `c${i}`, toolName: "quote", input: { s: `S${i}` } })) },
  { role: "tool", content: Array.from({ length: n }, (_, i) => ({ type: "tool-result" as const, toolCallId: `c${i}`, toolName: "quote", output: { type: "text" as const, value: `kết quả ${i}` } })) },
]

test("parallel tool results: only the last one is marked, and marks from an earlier step come off parts too", () => {
  const marked = withCacheMarks(parallel(7))
  expect(marked.map(markOf)).toEqual(["none", "message", "part 6"])
  // Bước kế tiếp: các tin nhắn đó giờ đã cũ hơn; không còn dấu đánh nào của chúng được giữ lại.
  const next = withCacheMarks<ModelMessage>([...marked, { role: "assistant", content: "Xong." }, { role: "user", content: "Còn HPG?" }])
  expect(next.map(markOf)).toEqual(["none", "none", "none", "message", "message"])
})

const SYSTEM = { role: "system" as const, content: "SYSTEM", providerOptions: { anthropic: { cacheControl: { type: "ephemeral" as const } } } }

test("seven parallel tool results through OpenRouter: 3 cache_control blocks, never more than Anthropic's 4", async () => {
  let body = ""
  const openrouter = createOpenRouter({
    apiKey: "test",
    fetch: (async (_url: string, init: RequestInit) => {
      body = String(init.body)
      return Response.json({ error: { message: "stub" } }, { status: 400 })
    }) as unknown as typeof fetch,
  })
  await generateText({
    model: wrapLanguageModel({ model: openrouter("anthropic/claude-haiku-5.5"), middleware: anthropicCacheMiddleware() }),
    system: SYSTEM,
    messages: parallel(7),
    maxRetries: 0,
  }).catch(() => undefined)
  // Trước đây là 9 (system, tin nhắn assistant, cả 7 kết quả): "A maximum of 4 blocks with cache_control may be provided. Found 9."
  expect(body.match(/"cache_control"/g)?.length).toBe(3)
  const sent = JSON.parse(body) as { messages: { role: string; tool_call_id?: string; cache_control?: unknown }[] }
  const tools = sent.messages.filter((m) => m.role === "tool")
  expect(tools).toHaveLength(7)
  expect(tools.map((m) => m.cache_control !== undefined)).toEqual([false, false, false, false, false, false, true])
})

test("seven parallel tool results through Anthropic: still 3 blocks, the last tool_result marked", async () => {
  let body = ""
  const anthropic = createAnthropic({
    apiKey: "test",
    fetch: (async (_url: string, init: RequestInit) => {
      body = String(init.body)
      return new Response(
        JSON.stringify({ id: "m", type: "message", role: "assistant", model: "claude-test", content: [{ type: "text", text: "ok" }], stop_reason: "end_turn", usage: { input_tokens: 1, output_tokens: 1 } }),
        { headers: { "content-type": "application/json" } },
      )
    }) as typeof fetch,
  })
  await generateText({ model: wrapLanguageModel({ model: anthropic("claude-test"), middleware: anthropicCacheMiddleware() }), system: SYSTEM, messages: parallel(7) })
  expect(body.match(/"cache_control"/g)?.length).toBe(3)
  const sent = JSON.parse(body) as { messages: { role: string; content: { type: string; cache_control?: unknown }[] }[] }
  const results = sent.messages.at(-1)!.content.filter((p) => p.type === "tool_result")
  expect(results).toHaveLength(7)
  expect(results.at(-1)!.cache_control).toEqual({ type: "ephemeral" })
})

test("#333: the Anthropic request carries system + 2 message breakpoints (within the limit of 4)", async () => {
  let body = ""
  const anthropic = createAnthropic({
    apiKey: "test",
    fetch: (async (_url: string, init: RequestInit) => {
      body = String(init.body)
      return new Response(
        JSON.stringify({ id: "m", type: "message", role: "assistant", model: "claude-test", content: [{ type: "text", text: "ok" }], stop_reason: "end_turn", usage: { input_tokens: 1, output_tokens: 1 } }),
        { headers: { "content-type": "application/json" } },
      )
    }) as typeof fetch,
  })
  const result = await generateText({
    model: anthropic("claude-test"),
    system: { role: "system", content: "SYSTEM", providerOptions: { anthropic: { cacheControl: { type: "ephemeral" } } } },
    messages: withCacheMarks(history),
  })
  expect(JSON.stringify(result.warnings ?? [])).not.toContain("cacheControl")
  expect(body.match(/"cache_control"/g)?.length).toBe(3)
  // Tool result (tin nhắn cuối) mang một dấu: bước kế tiếp đọc mọi thứ trước nó từ cache.
  const sent = JSON.parse(body) as { messages: { content: { type: string; cache_control?: unknown }[] }[] }
  expect(sent.messages.at(-1)!.content.at(-1)!.cache_control).toEqual({ type: "ephemeral" })
})

test("#333: across the steps of one turn the breakpoint follows the end of each step's prompt; never more than 4", async () => {
  const bodies: { messages: { role: string; content: { type: string; cache_control?: unknown }[] }[] }[] = []
  const anthropic = createAnthropic({
    apiKey: "test",
    fetch: (async (_url: string, init: RequestInit) => {
      const body = JSON.parse(String(init.body))
      bodies.push(body)
      // Bước 1 gọi tool, bước 2 trả lời.
      const content = bodies.length === 1 ? [{ type: "tool_use", id: `t${bodies.length}`, name: "quote", input: { s: "FPT" } }] : [{ type: "text", text: "FPT 120.000" }]
      return new Response(
        JSON.stringify({ id: "m", type: "message", role: "assistant", model: "claude-test", content, stop_reason: bodies.length === 1 ? "tool_use" : "end_turn", usage: { input_tokens: 1, output_tokens: 1 } }),
        { headers: { "content-type": "application/json" } },
      )
    }) as typeof fetch,
  })
  await generateText({
    model: wrapLanguageModel({ model: anthropic("claude-test"), middleware: anthropicCacheMiddleware() }),
    system: { role: "system", content: "SYSTEM", providerOptions: { anthropic: { cacheControl: { type: "ephemeral" } } } },
    messages: [{ role: "user", content: "Giá FPT?" }],
    tools: { quote: tool({ inputSchema: jsonSchema({ type: "object", properties: { s: { type: "string" } } }), execute: async () => "FPT 120.000" }) },
    stopWhen: stepCountIs(2),
  })
  expect(bodies).toHaveLength(2)
  const marks = (b: (typeof bodies)[number]) => JSON.stringify(b).match(/"cache_control"/g)?.length ?? 0
  for (const b of bodies) expect(marks(b)).toBeLessThanOrEqual(4)
  // Prompt của bước 2 kết thúc bằng tool result: đó là chỗ đặt breakpoint của nó, nên bước 3 sẽ đọc toàn bộ phần đó.
  const last = bodies[1]!.messages.at(-1)!
  expect(last.content.at(-1)!.cache_control).toEqual({ type: "ephemeral" })
  expect(last.content.at(-1)!.type).toBe("tool_result")
})

test("Claude through OpenRouter is marked too; other models and providers are left to cache by prefix", () => {
  const target = (npm: string, model: string, modelNpm?: string) => ({ model, provider: { npm, models: { [model]: modelNpm ? { provider: { npm: modelNpm } } : {} } } })
  expect(marksCache(target("@ai-sdk/anthropic", "claude-haiku-5-5"))).toBe(true)
  expect(marksCache(target("@openrouter/ai-sdk-provider", "anthropic/claude-haiku-5.5"))).toBe(true)
  expect(marksCache(target("@openrouter/ai-sdk-provider", "nvidia/nemotron-3.5-lightning:free"))).toBe(false)
  expect(marksCache(target("@ai-sdk/openai-compatible", "anthropic/claude-haiku-5.5"))).toBe(false)
  // Một model được định tuyến sang một SDK khác bên trong provider của nó (models.dev `provider.npm`).
  expect(marksCache(target("@ai-sdk/openai-compatible", "claude-x", "@ai-sdk/anthropic"))).toBe(true)
})

test("OpenRouter sends the marks on as cache_control: the system prompt and the last two messages", async () => {
  let body = ""
  const openrouter = createOpenRouter({
    apiKey: "test",
    fetch: (async (_url: string, init: RequestInit) => {
      body = String(init.body)
      return Response.json({
        id: "c",
        object: "chat.completion",
        created: 1,
        model: "anthropic/claude-haiku-5.5",
        choices: [{ index: 0, message: { role: "assistant", content: "ok" }, finish_reason: "stop" }],
        usage: { prompt_tokens: 10, completion_tokens: 1, prompt_tokens_details: { cached_tokens: 8 } },
      })
    }) as unknown as typeof fetch,
  })
  await generateText({
    model: wrapLanguageModel({ model: openrouter("anthropic/claude-haiku-5.5"), middleware: anthropicCacheMiddleware() }),
    system: { role: "system", content: "SYSTEM", providerOptions: { anthropic: { cacheControl: { type: "ephemeral" } } } },
    messages: history,
    // Ở đây chỉ body của request là quan trọng: câu trả lời giả không cần qua được schema response của provider.
  }).catch(() => undefined)
  expect(body.match(/"cache_control"/g)?.length).toBe(3)
  const sent = JSON.parse(body) as { messages: { role: string; content: unknown }[] }
  expect(JSON.stringify(sent.messages[0])).toContain('"cache_control":{"type":"ephemeral"}')
  expect(JSON.stringify(sent.messages.at(-1))).toContain('"cache_control":{"type":"ephemeral"}')
})

test("the app's own OpenRouter model (languageModel, as requestFor builds it) sends the marks for Claude", async () => {
  const provider = { id: "openrouter", name: "OpenRouter", env: [], npm: "@openrouter/ai-sdk-provider", api: "https://openrouter.ai/api/v1", models: { "anthropic/claude-haiku-5.5": { id: "anthropic/claude-haiku-5.5", name: "Claude Haiku 5.5" } } }
  expect(marksCache({ model: "anthropic/claude-haiku-5.5", provider: provider as never })).toBe(true)
  let body = ""
  const real = globalThis.fetch
  globalThis.fetch = (async (_url: RequestInfo | URL, init?: RequestInit) => {
    body = String(init?.body)
    return Response.json({ error: { message: "stub" } }, { status: 400 })
  }) as typeof fetch
  try {
    await generateText({
      model: wrapLanguageModel({ model: languageModel(provider as never, "anthropic/claude-haiku-5.5", "test"), middleware: anthropicCacheMiddleware() }),
      system: { role: "system", content: "SYSTEM", providerOptions: { anthropic: { cacheControl: { type: "ephemeral" } } } },
      messages: history,
      maxRetries: 0,
    }).catch(() => undefined)
  } finally {
    globalThis.fetch = real
  }
  expect(body).toContain("anthropic/claude-haiku-5.5")
  expect(body.match(/"cache_control"/g)?.length).toBe(3)
})
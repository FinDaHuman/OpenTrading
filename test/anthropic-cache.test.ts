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

test("#333: the last two messages get a cache breakpoint; the history itself is unchanged", () => {
  const marked = withCacheMarks(history)
  expect(marked.map((m) => Boolean(m.providerOptions?.anthropic))).toEqual([false, true, true])
  expect(history.every((m) => m.providerOptions === undefined)).toBe(true)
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
  // The tool result (last message) carries one: the next step reads everything before it from cache.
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
      // Step 1 calls the tool, step 2 answers.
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
  // Step 2's prompt ends with the tool result: that is where its breakpoint is, so step 3 would read all of it.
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
  // A model routed to another SDK inside its provider (models.dev `provider.npm`).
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
    // Only the request body matters here: the fake answer need not pass the provider's response schema.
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
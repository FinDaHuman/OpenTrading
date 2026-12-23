import { afterAll, afterEach, beforeAll, beforeEach, expect, test } from "bun:test"
import { mkdtemp, rm } from "node:fs/promises"
import os from "node:os"
import path from "node:path"
import { generateText, type ModelMessage } from "ai"
import { z } from "zod"

const home = await mkdtemp(path.join(os.tmpdir(), "ot-or-messages-"))
process.env.OPENTRADING_HOME = home
process.env.OPENTRADING_RETRY_SCALE = "0"

const text = { input: ["text"], output: ["text"] }
const reasoningOptions = [{ type: "effort", values: ["none", "low", "medium", "high", "xhigh", "max"] }]
const OPENROUTER = {
  id: "openrouter",
  name: "OpenRouter",
  env: ["OPENROUTER_API_KEY"],
  npm: "@openrouter/ai-sdk-provider",
  api: "https://openrouter.ai/api/v1",
  models: {
    "anthropic/claude-haiku-5.5": { id: "anthropic/claude-haiku-5.5", name: "Claude Haiku 5.5", tool_call: true, reasoning: true, reasoning_options: reasoningOptions, modalities: text, limit: { context: 200_000, output: 64_000 } },
    "deepseek/deepseek-v4": { id: "deepseek/deepseek-v4", name: "DeepSeek V4", tool_call: true, modalities: text, limit: { context: 128_000, output: 8_000 } },
  },
}
const CATALOG = { openrouter: OPENROUTER }

type Sent = { url: string; headers: Headers; body: Record<string, unknown> & { tools?: { name: string; defer_loading?: boolean }[]; messages: { role: string; content: unknown }[] } }
const sent: Sent[] = []
let script: ({ tool: string; input: object } | { text: string })[] = []

function sse(reply: { tool: string; input: object } | { text: string }, n: number) {
  const events: object[] = [{ type: "message_start", message: { id: `m${n}`, type: "message", role: "assistant", model: "anthropic/claude-haiku-5.5", content: [], stop_reason: null, usage: { input_tokens: 10, output_tokens: 1 } } }]
  if ("tool" in reply) {
    events.push({ type: "content_block_start", index: 0, content_block: { type: "tool_use", id: `toolu_${n}`, name: reply.tool, input: {} } })
    events.push({ type: "content_block_delta", index: 0, delta: { type: "input_json_delta", partial_json: JSON.stringify(reply.input) } })
  } else {
    events.push({ type: "content_block_start", index: 0, content_block: { type: "text", text: "" } })
    events.push({ type: "content_block_delta", index: 0, delta: { type: "text_delta", text: reply.text } })
  }
  events.push({ type: "content_block_stop", index: 0 }, { type: "message_delta", delta: { stop_reason: "tool" in reply ? "tool_use" : "end_turn" }, usage: { output_tokens: 5 } }, { type: "message_stop" })
  const body = events.map((e) => `event: ${(e as { type: string }).type}\ndata: ${JSON.stringify(e)}\n\n`).join("")
  return new Response(body, { headers: { "content-type": "text/event-stream", "x-provider-name": "Claude Platform on AWS" } })
}

const realFetch = globalThis.fetch
globalThis.fetch = (async (input: RequestInfo | URL, init?: RequestInit) => {
  const url = String(input instanceof Request ? input.url : input)
  if (url.endsWith("/api.json")) return Response.json(CATALOG)
  const body = JSON.parse(String(init?.body ?? "{}"))
  sent.push({ url, headers: new Headers(init?.headers), body })
  if (url.endsWith("/messages")) return sse(script[sent.length - 1] ?? { text: "Xong." }, sent.length)
  return Response.json({ error: { message: "stub" } }, { status: 400 })
}) as typeof fetch

const { languageModel, setOpenRouterMessages, sdkOf } = await import("../src/core/providers")
const { setConversation } = await import("../src/core/conversation")
const { runAgent, claudeSummaryOptions, marksCache, nativeDeferral } = await import("../src/core/agent")
const { resolveTarget } = await import("../src/core/chat")
const { ToolRegistry } = await import("../src/core/tools/registry")
const { toolSearchTool } = await import("../src/core/tools/builtin/tool-search")
const { saveConfig } = await import("../src/core/config")
const { setKey } = await import("../src/core/auth")
const { carryReasoningSignatures } = await import("../src/core/reasoning-carry")
type AgentEvent = import("../src/core/events").AgentEvent
type CatalogProvider = import("../src/core/catalog").CatalogProvider

beforeAll(async () => {
  await setKey("openrouter", "sk-or-test")
})
afterAll(async () => {
  globalThis.fetch = realFetch
  setConversation(undefined)
  await rm(home, { recursive: true, force: true })
})
beforeEach(async () => {
  sent.length = 0
  script = []
  setOpenRouterMessages(true)
  // saveConfig merges: set messagesApi back explicitly.
  await saveConfig({ provider: "openrouter", model: "anthropic/claude-haiku-5.5", toolSearch: "on", openrouter: { messagesApi: true } })
})
afterEach(() => setOpenRouterMessages(true))

const provider = OPENROUTER as unknown as CatalogProvider
const ask = (model: string, routing?: object) =>
  generateText({ model: languageModel(provider, model, "sk-or-test", routing ? { routing: routing as never } : {}), prompt: "x", maxRetries: 0 }).catch(() => undefined)

test("Claude on OpenRouter goes to its Messages API: Bearer key, app attribution, session id, routing in the body", async () => {
  setConversation("20261206-120000-ab12")
  await ask("anthropic/claude-haiku-5.5", { order: ["anthropic"], allow_fallbacks: false })
  const r = sent[0]!
  expect(r.url).toBe("https://openrouter.ai/api/v1/messages")
  expect(r.headers.get("authorization")).toBe("Bearer sk-or-test")
  expect(r.headers.get("x-api-key")).toBeNull()
  expect(r.headers.get("x-title")).toBe("OpenTrading")
  expect(r.headers.get("http-referer")).toBe("https://github.com/FinDaHuman/OpenTrading")
  expect(r.headers.get("x-openrouter-categories")).toBe("cli-agent")
  expect(r.headers.get("x-session-id")).toBe("20261206-120000-ab12")
  expect(r.body.model).toBe("anthropic/claude-haiku-5.5")
  expect(r.body.provider).toEqual({ order: ["anthropic"], allow_fallbacks: false })
  // The SDK knows no output limit for a dotted id and would send its 128k default: the catalog's.
  expect(r.body.max_tokens).toBe(64_000)
  expect(sdkOf(provider, "anthropic/claude-haiku-5.5")).toEqual({ npm: "@ai-sdk/anthropic", baseURL: "https://openrouter.ai/api/v1" })
  expect(marksCache({ model: "anthropic/claude-haiku-5.5", provider: provider as never })).toBe(true)
  expect(nativeDeferral({ model: "anthropic/claude-haiku-5.5", provider: provider as never })).toBe(true)
})

test("other OpenRouter models, a gateway reusing the SDK, and messagesApi false stay on Chat Completions", async () => {
  await ask("deepseek/deepseek-v4")
  expect(sent[0]!.url).toBe("https://openrouter.ai/api/v1/chat/completions")
  // An older Claude, without native tool deferral, gains nothing from the switch.
  await ask("anthropic/claude-3.7-sonnet")
  expect(sent.at(-1)!.url).toBe("https://openrouter.ai/api/v1/chat/completions")
  sent.splice(1, 1)
  const gateway = { ...OPENROUTER, id: "standardcompute", api: "https://api.stdcmpt.com/v1" } as unknown as CatalogProvider
  await generateText({ model: languageModel(gateway, "anthropic/claude-haiku-5.5", "k"), prompt: "x", maxRetries: 0 }).catch(() => undefined)
  expect(sent[1]!.url).toBe("https://api.stdcmpt.com/v1/chat/completions")
  setOpenRouterMessages(false)
  await ask("anthropic/claude-haiku-5.5")
  expect(sent[2]!.url).toBe("https://openrouter.ai/api/v1/chat/completions")
  expect(nativeDeferral({ model: "anthropic/claude-haiku-5.5", provider: provider as never })).toBe(false)
})

test("config openrouter.messagesApi false is applied when the target is resolved", async () => {
  await saveConfig({ provider: "openrouter", model: "anthropic/claude-haiku-5.5", openrouter: { messagesApi: false } })
  const target = await resolveTarget()
  expect(sdkOf(target.provider, target.model).npm).toBe("@openrouter/ai-sdk-provider")
  await saveConfig({ provider: "openrouter", model: "anthropic/claude-haiku-5.5", openrouter: { messagesApi: true } })
  const again = await resolveTarget()
  expect(sdkOf(again.provider, again.model).npm).toBe("@ai-sdk/anthropic")
})

function registry() {
  const r = new ToolRegistry()
  r.register({ name: "current_time", description: "Giờ", input: z.object({}), readOnly: true, execute: async () => "10:00" })
  r.register(toolSearchTool(r))
  for (let i = 0; i < 40; i++) {
    const name = `mcp__ot__t${String(i).padStart(3, "0")}`
    r.register({ name, source: "mcp:ot", priority: 0, deferrable: true, description: "x", input: { type: "object", properties: { symbol: { type: "string" } } }, readOnly: true, execute: async (input) => `${name} ${JSON.stringify(input)}` })
  }
  return r
}

test("a turn through OpenRouter's Messages API: native deferral, the tool list never changes, served-by from the response header", async () => {
  const r = registry()
  script = [{ tool: "tool_search", input: { query: "select:t007" } }, { tool: "mcp__ot__t007", input: { symbol: "FPT" } }, { text: "FPT 120.000." }]
  const events: AgentEvent[] = []
  for await (const e of runAgent({ history: [], input: "Giá FPT?", skills: [], registry: r, effort: "medium" })) events.push(e)
  const messages = sent.filter((s) => s.url.endsWith("/messages"))
  expect(messages).toHaveLength(3)
  expect(new Set(messages.map((s) => JSON.stringify(s.body.tools))).size).toBe(1)
  expect(messages[0]!.body.tools!.find((t) => t.name === "mcp__ot__t007")?.defer_loading).toBe(true)
  expect(JSON.stringify(messages[1]!.body.messages)).toContain('"type":"tool_reference","tool_name":"mcp__ot__t007"')
  expect(messages[0]!.body.output_config).toEqual({ effort: "medium" })
  const steps = events.filter((e) => e.type === "step") as Extract<AgentEvent, { type: "step" }>[]
  expect(steps.map((s) => s.servedBy)).toEqual(["Claude Platform on AWS", "Claude Platform on AWS", "Claude Platform on AWS"])
})

test("the chat asks Claude 5 for its reasoning summary; other runs, effort off, Claude 4.x and other gateways do not", async () => {
  const thinkingOf = async (opts: object) => {
    sent.length = 0
    script = [{ text: "Xong." }]
    for await (const _ of runAgent({ history: [], input: "x", skills: [], registry: registry(), ...opts }));
    const { body } = sent.find((s) => s.url.endsWith("/messages"))!
    return { thinking: body.thinking, output_config: body.output_config }
  }
  const summary = { type: "adaptive", display: "summarized" }
  expect(await thinkingOf({ effort: "medium", showThoughts: true })).toEqual({ thinking: summary, output_config: { effort: "medium" } })
  expect(await thinkingOf({ effort: "medium" })).toEqual({ thinking: undefined, output_config: { effort: "medium" } })
  expect(JSON.stringify(await thinkingOf({ effort: "off", showThoughts: true }))).not.toContain("display")

  const target = (model: string, api?: string) => ({ model, provider: { npm: "@ai-sdk/anthropic", ...(api ? { api } : {}), models: { [model]: { id: model } } } as never })
  const asked = (model: string, api?: string) => claudeSummaryOptions(target(model, api), undefined) !== undefined
  for (const id of ["claude-opus-5-6", "claude-sonnet-5", "claude-haiku-5-5", "claude-fable-5-2"]) expect([id, asked(id)]).toEqual([id, true])
  for (const id of ["claude-opus-4-8", "claude-sonnet-4-5-20250929", "claude-haiku-4-5"]) expect([id, asked(id)]).toEqual([id, false])
  expect(asked("claude-opus-5-6", "https://api.anthropic.com/v1")).toBe(true)
  expect(asked("claude-opus-5-6", "https://gateway.example/v1")).toBe(false)
})

test("a session saved on Chat Completions keeps its Claude thinking on the Messages API (signature carried over)", async () => {
  const signature = "CAQSpAkKEAgUGAI4AUIIdGhpbmtpbm"
  const history: ModelMessage[] = [
    { role: "user", content: "Giá FPT?" },
    {
      role: "assistant",
      content: [
        { type: "reasoning", text: "Cần lấy giá.", providerOptions: { openrouter: { reasoning_details: [{ type: "reasoning.text", text: "Cần lấy giá.", format: "anthropic-claude-v1", index: 0, signature }] } } },
        { type: "text", text: "FPT 120.000." },
      ],
    },
  ]
  // The conversion itself.
  const [, assistant] = carryReasoningSignatures(history)
  expect(((assistant!.content as { providerOptions?: { anthropic?: unknown } }[])[0]!.providerOptions!.anthropic)).toEqual({ signature })
  // And what reaches OpenRouter: the thinking block, signed.
  script = [{ text: "HPG 27.000." }]
  for await (const _ of runAgent({ history, input: "Còn HPG?", skills: [], registry: registry() })) {
    // drain
  }
  const body = sent.find((s) => s.url.endsWith("/messages"))!.body
  expect(JSON.stringify(body.messages)).toContain(`"type":"thinking","thinking":"Cần lấy giá.","signature":"${signature}"`)
})

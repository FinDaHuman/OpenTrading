import { afterAll, beforeEach, expect, test } from "bun:test"
import { mkdtemp, rm } from "node:fs/promises"
import os from "node:os"
import path from "node:path"
import { generateText } from "ai"

const home = await mkdtemp(path.join(os.tmpdir(), "ot-orsession-"))
process.env.OPENTRADING_HOME = home

const { setConversation, childConversation } = await import("../src/core/conversation")
const { languageModel, OPENROUTER_SESSION_HEADER, USER_AGENT } = await import("../src/core/providers")
type CatalogProvider = import("../src/core/catalog").CatalogProvider

type Sent = { url: string; session: string | null; opencode: string | null; ua: string | null }
const sent: Sent[] = []

const realFetch = globalThis.fetch
globalThis.fetch = (async (input: RequestInfo | URL, init?: RequestInit) => {
  const headers = new Headers(init?.headers)
  sent.push({ url: String(input instanceof Request ? input.url : input), session: headers.get(OPENROUTER_SESSION_HEADER), opencode: headers.get("x-opencode-session"), ua: headers.get("user-agent") })
  // Ở đây chỉ các header của request là quan trọng; SDK từ chối câu trả lời này cũng không sao.
  return Response.json({ error: { message: "stub" } }, { status: 400 })
}) as typeof fetch

afterAll(async () => {
  globalThis.fetch = realFetch
  setConversation(undefined)
  await rm(home, { recursive: true, force: true })
})

beforeEach(() => {
  sent.length = 0
  setConversation(undefined)
})

const MODEL = "anthropic/claude-haiku-5.5"
const provider = (id: string, npm: string, api?: string) =>
  ({ id, name: id, env: [], npm, ...(api ? { api } : {}), models: { [MODEL]: { id: MODEL, name: "Claude Haiku 5.5" } } }) as unknown as CatalogProvider
const OPENROUTER = provider("openrouter", "@openrouter/ai-sdk-provider", "https://openrouter.ai/api/v1")
const ask = (p: CatalogProvider, conversation?: string) =>
  generateText({ model: languageModel(p, MODEL, "k", { conversation }), prompt: "x", maxRetries: 0 }).catch(() => undefined)

test("OpenRouter gets the conversation as x-session-id, read at request time, so sticky routing keeps the cache warm", async () => {
  const model = languageModel(OPENROUTER, MODEL, "k")
  setConversation("20261205-225500-ab12")
  await generateText({ model, prompt: "x", maxRetries: 0 }).catch(() => undefined)
  // Cùng object model, một cuộc hội thoại sau đó: header đi theo cuộc hội thoại.
  setConversation("20261205-230000-cd34")
  await generateText({ model, prompt: "x", maxRetries: 0 }).catch(() => undefined)
  expect(sent.map((s) => s.session)).toEqual(["20261205-225500-ab12", "20261205-230000-cd34"])
  expect(sent[0]!.url).toStartWith("https://openrouter.ai/")
  // Các header của OpenCode vẫn là của OpenCode: không có x-opencode-session, và dùng user agent riêng của SDK.
  for (const s of sent) {
    expect(s.opencode).toBeNull()
    expect(s.ua).not.toBe(USER_AGENT)
  }
})

test("a subagent's own id wins; no conversation sends no header; an id over 256 characters is cut to OpenRouter's limit", async () => {
  setConversation("s1")
  await ask(OPENROUTER, childConversation("s1", "ag-k3x9q0"))
  setConversation(undefined)
  await ask(OPENROUTER)
  setConversation("x".repeat(300))
  await ask(OPENROUTER)
  expect(sent.map((s) => s.session?.length ?? null)).toEqual([9 + 3, null, 256])
  expect(sent[0]!.session).toBe("s1/ag-k3x9q0")
})

test("only OpenRouter itself: a gateway reusing its SDK and other providers get no session header", async () => {
  setConversation("s1")
  // models.dev liệt kê các gateway (standardcompute) trên SDK OpenRouter với URL riêng của chúng.
  await ask(provider("standardcompute", "@openrouter/ai-sdk-provider", "https://api.standardcompute.com/v1"))
  await ask(provider("lookalike", "@openrouter/ai-sdk-provider", "https://openrouter.ai.evil.example/v1"))
  await ask(provider("groq", "@ai-sdk/groq"))
  await ask(provider("compat", "@ai-sdk/openai-compatible", "https://api.example.com/v1"))
  expect(sent).toHaveLength(4)
  for (const s of sent) expect(s.session).toBeNull()
})

test("an OpenRouter entry without a URL in the catalog goes to openrouter.ai and gets the header too", async () => {
  setConversation("s2")
  await ask(provider("openrouter", "@openrouter/ai-sdk-provider"))
  expect(sent[0]!.url).toStartWith("https://openrouter.ai/")
  expect(sent[0]!.session).toBe("s2")
})

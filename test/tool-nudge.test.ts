import { expect, test } from "bun:test"
import { createAnthropic } from "@ai-sdk/anthropic"
import { createGoogleGenerativeAI } from "@ai-sdk/google"
import { generateText, wrapLanguageModel, type LanguageModel, type ModelMessage } from "ai"
import { TOOL_NUDGE, anthropicCacheMiddleware, nudgeAfterTools } from "../src/core/agent"
import type { CatalogProvider } from "../src/core/catalog"
import { languageModel, mergeGeminiTurns } from "../src/core/providers"

/** Một bước sau tool result trông như thế nào trong request body của từng provider (không dùng mạng). */
const messages: ModelMessage[] = [
  { role: "user", content: "giá FPT" },
  { role: "assistant", content: [{ type: "tool-call", toolCallId: "c1", toolName: "quote", input: {} }] },
  { role: "tool", content: [{ type: "tool-result", toolCallId: "c1", toolName: "quote", output: { type: "text", value: "98.5" } }] },
  { role: "user", content: TOOL_NUDGE },
]

async function body(make: (fetch: typeof globalThis.fetch) => LanguageModel) {
  let sent = ""
  const spy = (async (_url: unknown, init?: RequestInit) => {
    sent = String(init?.body)
    throw new Error("captured")
  }) as unknown as typeof globalThis.fetch
  await generateText({ model: make(spy), messages, maxRetries: 0 }).catch(() => {})
  return JSON.parse(sent)
}

test("anthropic: the nudge joins the tool results in one user turn", async () => {
  const sent = await body((fetch) => createAnthropic({ apiKey: "x", fetch })("claude-sonnet-4-5"))
  const roles = sent.messages.map((m: { role: string }) => m.role)
  expect(roles).toEqual(["user", "assistant", "user"])
  const last = sent.messages.at(-1).content.map((p: { type: string }) => p.type)
  expect(last).toEqual(["tool_result", "text"])
})

test("google: the nudge is merged into the function-response turn, so turns alternate", async () => {
  const realFetch = globalThis.fetch
  let sent: { contents: { role: string; parts: Record<string, unknown>[] }[] } | undefined
  globalThis.fetch = (async (_url: unknown, init?: RequestInit) => {
    sent = JSON.parse(String(init?.body))
    throw new Error("captured")
  }) as unknown as typeof fetch
  try {
    const provider = { id: "google", name: "Google", env: [], npm: "@ai-sdk/google", models: { "gemini-3-flash-preview": { id: "gemini-3-flash-preview", name: "g" } } }
    const model = languageModel(provider as unknown as CatalogProvider, "gemini-3-flash-preview", "x")
    await generateText({ model, messages, maxRetries: 0 }).catch(() => {})
  } finally {
    globalThis.fetch = realFetch
  }
  const turns = sent!.contents.map((c) => [c.role, ...c.parts.map((p) => Object.keys(p)[0])])
  expect(turns).toEqual([
    ["user", "text"],
    ["model", "functionCall"],
    ["user", "functionResponse", "text"],
  ])
})

/** Body mà một route catalog gửi cho `messages`, được bắt tại fetch (không dùng mạng). */
async function routeBody(npm: string, modelId: string, api?: string, cacheMarks = false) {
  const realFetch = globalThis.fetch
  let sent: { messages: { role: string; content: unknown }[] } | undefined
  globalThis.fetch = (async (_url: unknown, init?: RequestInit) => {
    sent = JSON.parse(String(init?.body))
    throw new Error("captured")
  }) as unknown as typeof fetch
  try {
    const provider = { id: "openrouter", name: "OpenRouter", env: [], npm, ...(api ? { api } : {}), models: { [modelId]: { id: modelId, name: "m", tool_call: true } } }
    const raw = languageModel(provider as unknown as CatalogProvider, modelId, "x")
    const model = cacheMarks ? wrapLanguageModel({ model: raw, middleware: anthropicCacheMiddleware() }) : raw
    await generateText({ model, messages, maxRetries: 0 }).catch(() => {})
  } finally {
    globalThis.fetch = realFetch
  }
  return sent!
}

test("openrouter: the nudge is a user message right after the tool message (Chat Completions)", async () => {
  const sent = await routeBody("@openrouter/ai-sdk-provider", "deepseek/deepseek-v4.1-flash")
  expect(sent.messages.map((m) => m.role)).toEqual(["user", "assistant", "tool", "user"])
  expect(sent.messages.at(-1)!.content).toBe(TOOL_NUDGE)
})

test("claude on openrouter (Messages API): the nudge joins the tool results in one user turn", async () => {
  const sent = await routeBody("@openrouter/ai-sdk-provider", "anthropic/claude-sonnet-4.6")
  expect(sent.messages.map((m) => m.role)).toEqual(["user", "assistant", "user"])
  expect((sent.messages.at(-1)!.content as { type: string }[]).map((p) => p.type)).toEqual(["tool_result", "text"])
})

test("claude on openrouter: with the nudge the tool result keeps its cache mark, so the next step reads through it", async () => {
  const sent = await routeBody("@openrouter/ai-sdk-provider", "anthropic/claude-sonnet-4.6", undefined, true)
  const last = sent.messages.at(-1)!.content as { type: string; cache_control?: unknown }[]
  expect(last.map((p) => [p.type, !!p.cache_control])).toEqual([
    ["tool_result", true],
    ["text", true],
  ])
})

test("mergeGeminiTurns only joins neighbours with the same role", () => {
  const merged = mergeGeminiTurns([
    { role: "user", parts: [{ text: "a" }] },
    { role: "user", parts: [{ text: "b" }] },
    { role: "model", parts: [{ text: "c" }] },
    { role: "user", parts: [{ text: "d" }] },
  ])
  expect(merged.map((c) => [c.role, c.parts!.length])).toEqual([
    ["user", 2],
    ["model", 1],
    ["user", 1],
  ])
})

test("the nudge is sent only on routes whose request shape was checked", () => {
  const target = (npm: string, api?: string) => ({ provider: { npm, api, models: { m: {} } }, model: "m" })
  expect(nudgeAfterTools(target("@ai-sdk/anthropic"))).toBe(true)
  expect(nudgeAfterTools(target("@ai-sdk/google"))).toBe(true)
  expect(nudgeAfterTools(target("@ai-sdk/openai"))).toBe(true)
  expect(nudgeAfterTools(target("@ai-sdk/mistral"))).toBe(false)
  expect(nudgeAfterTools(target("@ai-sdk/openai", "https://x.test/v1"))).toBe(false)
  expect(nudgeAfterTools(target("@ai-sdk/openai-compatible", "https://x.test/v1"))).toBe(false)
  expect(nudgeAfterTools(target("@ai-sdk/groq"))).toBe(true)
  // Chính OpenRouter (không có base URL, hoặc host riêng của nó); một gateway dùng lại SDK của nó thì không tính.
  expect(nudgeAfterTools(target("@openrouter/ai-sdk-provider"))).toBe(true)
  expect(nudgeAfterTools(target("@openrouter/ai-sdk-provider", "https://openrouter.ai/api/v1"))).toBe(true)
  expect(nudgeAfterTools(target("@openrouter/ai-sdk-provider", "https://gateway.example/v1"))).toBe(false)
  // DeepSeek trực tiếp giao tiếp qua SDK tương thích OpenAI: không được mở.
  expect(nudgeAfterTools(target("@ai-sdk/openai-compatible", "https://api.deepseek.com/v1"))).toBe(false)
  expect(nudgeAfterTools(undefined)).toBe(false)
})

test("google: after answerAfterTools a past turn's tool result no longer shares a turn with the new question", async () => {
  const { answerAfterTools } = await import("../src/core/loop/history-shape")
  const history: ModelMessage[] = [
    { role: "user", content: "Phân tích 3 mã" },
    {
      role: "assistant",
      content: [
        { type: "text", text: "Phân tích xong." },
        { type: "tool-call", toolCallId: "t1", toolName: "todo_write", input: {}, providerOptions: { google: { thoughtSignature: "sig" } } },
      ],
    },
    { role: "tool", content: [{ type: "tool-result", toolCallId: "t1", toolName: "todo_write", output: { type: "text", value: "ok" } }] },
  ]
  const realFetch = globalThis.fetch
  let sent: { contents: { role: string; parts: Record<string, unknown>[] }[] } | undefined
  globalThis.fetch = (async (_url: unknown, init?: RequestInit) => {
    sent = JSON.parse(String(init?.body))
    throw new Error("captured")
  }) as unknown as typeof fetch
  try {
    const provider = { id: "google", name: "Google", env: [], npm: "@ai-sdk/google", models: { "gemini-3.1-flash-lite": { id: "gemini-3.1-flash-lite", name: "g" } } }
    const model = languageModel(provider as unknown as CatalogProvider, "gemini-3.1-flash-lite", "x")
    await generateText({ model, messages: [...answerAfterTools(history), { role: "user", content: "Đi sâu vào mã VCB" }], maxRetries: 0 }).catch(() => {})
  } finally {
    globalThis.fetch = realFetch
  }
  const turns = sent!.contents.map((c) => [c.role, ...c.parts.map((p) => Object.keys(p)[0])])
  expect(turns).toEqual([
    ["user", "text"],
    ["model", "functionCall"],
    ["user", "functionResponse"],
    ["model", "text"],
    ["user", "text"],
  ])
  // Lời gọi giữ chữ ký riêng của nó: không có sentinel validator-skip nào được chèn vào.
  expect(sent!.contents[1]!.parts[0]!.thoughtSignature).toBe("sig")
})

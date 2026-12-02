import { afterAll, expect, test } from "bun:test"
import { lastWebModelCall, measureWebModelCall, nativeSearch, nativeSearchSetup } from "../src/core/tools/web/side-model"
import type { Target } from "../src/core/chat"

const realFetch = globalThis.fetch
const bodies: { url: string; body: Record<string, unknown> }[] = []
globalThis.fetch = (async (input: RequestInfo | URL, init?: RequestInit) => {
  const url = String(input instanceof Request ? input.url : input)
  bodies.push({ url, body: JSON.parse(String(init?.body ?? "{}")) })
  return Response.json({
    candidates: [
      {
        content: { role: "model", parts: [{ text: "VCB báo lãi quý 3 tăng mạnh." }] },
        finishReason: "STOP",
        groundingMetadata: {
          webSearchQueries: ["VCB lợi nhuận quý 3"],
          groundingChunks: [{ web: { uri: "https://cafef.vn/vcb-q3.chn", title: "cafef.vn" } }, { web: { uri: "https://vneconomy.vn/vcb.htm", title: "vneconomy.vn" } }],
        },
      },
    ],
    usageMetadata: { promptTokenCount: 5, candidatesTokenCount: 5, totalTokenCount: 10 },
  })
}) as typeof fetch

afterAll(() => {
  globalThis.fetch = realFetch
})

const target = (npm: string, baseURL?: string, model = "gemini-3.1-flash-lite"): Target => ({
  provider: { id: "p", name: "P", env: [], npm, ...(baseURL ? { api: baseURL } : {}), models: { [model]: { id: model, name: model } as never } },
  model,
  apiKey: "k",
})

test("Gemini: the side call sends only google_search and returns the grounding sources", async () => {
  const out = await nativeSearch("VCB lợi nhuận quý 3", target("@ai-sdk/google"), {}, new AbortController().signal)
  expect(out?.backend).toBe("gemini-grounding")
  expect(out?.text).toContain("VCB báo lãi")
  expect(out?.sources.map((s) => s.url)).toEqual(["https://cafef.vn/vcb-q3.chn", "https://vneconomy.vn/vcb.htm"])
  const sent = bodies.at(-1)!
  expect(sent.url).toContain("generativelanguage")
  expect(JSON.stringify(sent.body.tools)).toContain("googleSearch")
  expect(JSON.stringify(sent.body.tools)).not.toContain("functionDeclarations")
  expect(lastWebModelCall).toMatchObject({ provider: "p", model: "gemini-3.1-flash-lite" })
})

test("side model timing is recorded for success and timeout", async () => {
  let now = 100
  const model = target("@ai-sdk/google")
  expect(await measureWebModelCall(model, async () => { now += 30_000; return "ok" }, () => now)).toBe("ok")
  expect(lastWebModelCall?.durationMs).toBe(30_000)
  await expect(measureWebModelCall(model, async () => { now += 31_000; throw new Error("timeout") }, () => now)).rejects.toThrow("timeout")
  expect(lastWebModelCall).toEqual({ provider: "p", model: model.model, durationMs: 31_000 })
})

test("which providers get a native search: OpenAI only on its own API; others fall back to keyed search", () => {
  expect(nativeSearchSetup(target("@ai-sdk/anthropic"), { allowed: ["cafef.vn"] })?.backend).toBe("anthropic-web-search")
  expect(nativeSearchSetup(target("@ai-sdk/openai"), {})?.backend).toBe("openai-web-search")
  expect(nativeSearchSetup(target("@ai-sdk/openai", "https://proxy.example/v1"), {})).toBeUndefined()
  expect(nativeSearchSetup(target("@ai-sdk/openai"), { blocked: ["x.vn"] })).toBeUndefined()
  expect(nativeSearchSetup(target("@ai-sdk/groq"), {})).toBeUndefined()
})

test("the search call gets the least reasoning and room for it; a model that does not reason keeps 1500 tokens", async () => {
  const thinking = target("@ai-sdk/google")
  Object.assign(thinking.provider.models["gemini-3.1-flash-lite"]!, { reasoning: true, reasoning_options: [{ type: "effort", values: ["minimal", "low", "medium", "high"] }] })
  await nativeSearch("VCB", thinking, {}, new AbortController().signal)
  const config = bodies.at(-1)!.body.generationConfig as { maxOutputTokens: number; thinkingConfig: unknown }
  expect(config.maxOutputTokens).toBe(1500 + 2048)
  expect(config.thinkingConfig).toEqual({ thinkingLevel: "minimal", includeThoughts: false })

  const plain = target("@ai-sdk/google", undefined, "gemini-2.0-flash")
  Object.assign(plain.provider.models["gemini-2.0-flash"]!, { reasoning: false })
  await nativeSearch("VCB", plain, {}, new AbortController().signal)
  const plainConfig = bodies.at(-1)!.body.generationConfig as { maxOutputTokens: number; thinkingConfig?: unknown }
  expect(plainConfig.maxOutputTokens).toBe(1500)
  expect(plainConfig.thinkingConfig).toBeUndefined()
})

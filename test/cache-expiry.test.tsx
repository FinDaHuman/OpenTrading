import { afterEach, expect, test } from "bun:test"
import { testRender } from "@opentui/solid"
import { cacheTtlMs, DEFAULT_CACHE_TTL_MS } from "../src/core/cache-ttl"
import { cacheExpiryNotice, type RequestCache } from "../src/tui/cache-usage"
import { ModeLine } from "../src/tui/mode-line"
import { flash, resetNotifications } from "../src/tui/notify"
import { NO_COMPACTION, setState } from "../src/tui/state"
import { renderedFrame } from "./helpers/tui"

const MIN = 60_000
const cached: RequestCache = { at: 0, input: 41_036, cacheRead: 38_912, noCache: 2_124 }

test("cache lifetimes only where known: Anthropic, Gemini, OpenRouter by vendor; nothing for the rest", () => {
  expect(cacheTtlMs("@ai-sdk/anthropic", "claude-sonnet-5-5")).toBe(DEFAULT_CACHE_TTL_MS)
  expect(cacheTtlMs("@ai-sdk/google", "gemini-3.5-flash")).toBe(DEFAULT_CACHE_TTL_MS)
  expect(cacheTtlMs("@openrouter/ai-sdk-provider", "anthropic/claude-sonnet-5-5")).toBe(DEFAULT_CACHE_TTL_MS)
  expect(cacheTtlMs("@openrouter/ai-sdk-provider", "google/gemini-3.5-flash")).toBe(DEFAULT_CACHE_TTL_MS)
  expect(cacheTtlMs("@openrouter/ai-sdk-provider", "nvidia/nemotron-3.5-lightning:free")).toBeUndefined()
  expect(cacheTtlMs("@ai-sdk/openai-compatible", "deepseek-v4")).toBeUndefined()
  expect(cacheTtlMs(undefined, undefined)).toBeUndefined()
})

test("the expiry note: after the lifetime, for a provider that cached; never while busy or without evidence", () => {
  const base = { now: 7 * MIN, lastRequest: cached, ttl: 5 * MIN, busy: false, contextTokens: 41_036 }
  expect(cacheExpiryNotice(base)).toBe("Cache có thể đã hết hạn (7 phút không gửi, TTL 5 phút): lượt tới gửi ~41k token uncached · /compact để giảm")
  // Vẫn còn trong thời gian sống.
  expect(cacheExpiryNotice({ ...base, now: 4 * MIN })).toBeUndefined()
  // Một lượt đang chạy thì đang dùng cache ngay lúc này.
  expect(cacheExpiryNotice({ ...base, busy: true })).toBeUndefined()
  // Không biết thời gian sống: không đoán.
  expect(cacheExpiryNotice({ ...base, ttl: undefined })).toBeUndefined()
  // Provider chưa bao giờ đọc hay ghi cache (OpenRouter báo 0 khi nó không nói gì).
  expect(cacheExpiryNotice({ ...base, lastRequest: { at: 0, input: 41_036, cacheRead: 0, noCache: 41_036 } })).toBeUndefined()
  expect(cacheExpiryNotice({ ...base, lastRequest: undefined })).toBeUndefined()
  // Chỉ riêng một lần ghi cache cũng là bằng chứng; khi không có kích thước trên thanh trạng thái thì dùng chính input của request.
  expect(cacheExpiryNotice({ ...base, contextTokens: undefined, lastRequest: { at: 0, input: 9_000, cacheWrite: 8_000 } })).toContain("~9k token uncached")
})

let setup: Awaited<ReturnType<typeof testRender>> | undefined
afterEach(() => {
  setup?.renderer.destroy()
  setup = undefined
  resetNotifications()
  setState({ provider: undefined, model: undefined, catalog: {}, streaming: false, ...NO_COMPACTION })
})

const anthropic = {
  anthropic: { id: "anthropic", name: "Anthropic", env: [], npm: "@ai-sdk/anthropic", models: { c: { id: "c", name: "C", limit: { context: 200_000, output: 8000 } } } },
}

test("the mode line shows the note on its right side once the cache has likely expired; a notification comes first", async () => {
  setState({ catalog: anthropic as never, provider: "anthropic", model: "c", contextTokens: 41_036, lastRequest: { ...cached, at: Date.now() - 7 * MIN } })
  setup = await testRender(() => <ModeLine />, { width: 160, height: 4 })
  const f = await renderedFrame(setup, "Cache có thể đã hết hạn")
  expect(f).toContain("lượt tới gửi ~41k token uncached")
  flash("Đã copy 42 ký tự", 60_000, "success")
  const g = await renderedFrame(setup, "Đã copy 42 ký tự")
  expect(g).not.toContain("Cache có thể đã hết hạn")
})

test("the mode line says nothing about the cache while a turn runs, or for a provider without a known lifetime", async () => {
  setState({ catalog: anthropic as never, provider: "anthropic", model: "c", streaming: true, lastRequest: { ...cached, at: Date.now() - 7 * MIN } })
  setup = await testRender(() => <ModeLine />, { width: 160, height: 4 })
  const f = await renderedFrame(setup, (frame) => frame.includes("chỉ đọc") || frame.trim().length > 0)
  expect(f).not.toContain("Cache có thể đã hết hạn")
  setState({ streaming: false })
  await renderedFrame(setup, "Cache có thể đã hết hạn")
  setState({ catalog: { x: { ...anthropic.anthropic, id: "x", npm: "@ai-sdk/openai-compatible" } } as never, provider: "x" as never })
  const h = await renderedFrame(setup, (frame) => !frame.includes("Cache có thể đã hết hạn"))
  expect(h).not.toContain("Cache có thể đã hết hạn")
})

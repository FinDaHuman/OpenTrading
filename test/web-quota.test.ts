import { afterEach, beforeEach, expect, test } from "bun:test"
import type { Target } from "../src/core/chat"
import { extractWithModel, guardedNative, isQuotaError, NATIVE_PAUSE_MS, nativeSearch, nextPacificMidnight, NOT_IN_PLAN_NOTE, notInPlan, resetNativePause } from "../src/core/tools/web/side-model"
import { runSearch } from "../src/core/tools/web/search"

const realFetch = globalThis.fetch
let calls = 0

beforeEach(() => {
  calls = 0
  resetNativePause()
  // Câu trả lời của Gemini khi đã hết quota.
  globalThis.fetch = (async () => {
    calls++
    return Response.json(
      { error: { code: 429, message: "You exceeded your current quota, please check your plan and billing details.", status: "RESOURCE_EXHAUSTED" } },
      { status: 429 },
    )
  }) as unknown as typeof fetch
})

afterEach(() => {
  globalThis.fetch = realFetch
})

const target: Target = {
  provider: { id: "google", name: "Google", env: [], npm: "@ai-sdk/google", models: { "gemini-3.1-flash-lite": { id: "gemini-3.1-flash-lite", name: "g" } as never } },
  model: "gemini-3.1-flash-lite",
  apiKey: "k",
}

test("a 429 on the side calls is sent once, not three times (no SDK retries)", async () => {
  const error = await nativeSearch("FPT", target, {}, new AbortController().signal).catch((e: unknown) => e)
  expect(calls).toBe(1)
  expect(isQuotaError(error)).toBe(true)
  calls = 0
  await expect(extractWithModel("nội dung", "tóm tắt", "https://cafef.vn/x", target, new AbortController().signal)).rejects.toThrow(
    "Call web_fetch again without prompt",
  )
  expect(calls).toBe(1)
})

test("a model out of quota is skipped for 10 minutes, then tried again; another model is not affected", async () => {
  let now = Date.parse("2026-10-11T14:00:00Z")
  const clock = () => now
  let runs = 0
  const quota = () => {
    runs++
    return Promise.reject(Object.assign(new Error("You exceeded your current quota"), { statusCode: 429 }))
  }
  await expect(guardedNative("google/m", quota, clock)).rejects.toThrow("quota is exhausted or rate-limited (429)")
  await expect(guardedNative("google/m", quota, clock)).rejects.toThrow("skipped until 21:10: the model quota is exhausted (429)")
  expect(runs).toBe(1)
  expect(await guardedNative("google/other", async () => "ok", clock)).toBe("ok")
  now += NATIVE_PAUSE_MS + 1
  expect(await guardedNative("google/m", async () => "ok", clock)).toBe("ok")
  // Các lỗi khác không làm nó tạm dừng.
  await expect(guardedNative("google/x", () => Promise.reject(new Error("mạng lỗi")), clock)).rejects.toThrow("mạng lỗi")
  expect(await guardedNative("google/x", async () => "ok", clock)).toBe("ok")
})

test("web_search reports the quota once in plain words and still answers from a fallback", async () => {
  const out = await runSearch({ query: "FPT tin mới" }, new AbortController().signal, {
    hostedEnabled: async () => false,
    native: () => guardedNative("google/m", () => Promise.reject(Object.assign(new Error("quota"), { statusCode: 429 }))),
    backends: () => [{ name: "duckduckgo", run: async () => [{ title: "FPT", url: "https://cafef.vn/fpt.chn" }] }],
  })
  expect(out).toContain("quota is exhausted or rate-limited (429)")
  expect(out).not.toContain("AI_APICallError")
  expect(out).not.toContain("Failed after")
  expect(out).toContain("cafef.vn")
})

/** Lỗi 429 grounding ngày 30/10 (key miễn phí, gemini-3.1-flash-lite): không có RetryInfo, không có QuotaFailure. */
const NOT_IN_PLAN = JSON.stringify({
  error: {
    code: 429,
    message: "You exceeded your current quota, please check your plan and billing details. For more information on this error, head to: https://ai.google.dev/gemini-api/docs/rate-limits.",
    status: "RESOURCE_EXHAUSTED",
    details: [{ "@type": "type.googleapis.com/google.rpc.Help", links: [{ description: "Learn more about Gemini API quotas", url: "https://ai.google.dev/gemini-api/docs/rate-limits" }] }],
  },
})
const PER_MINUTE = JSON.stringify({
  error: {
    code: 429,
    message: "Resource has been exhausted (e.g. check quota).",
    status: "RESOURCE_EXHAUSTED",
    details: [
      { "@type": "type.googleapis.com/google.rpc.QuotaFailure", violations: [{ quotaMetric: "generativelanguage.googleapis.com/generate_content_free_tier_requests" }] },
      { "@type": "type.googleapis.com/google.rpc.RetryInfo", retryDelay: "21s" },
    ],
  },
})
const rejected = (responseBody: string) => () =>
  Promise.reject(Object.assign(new Error("You exceeded your current quota"), { statusCode: 429, responseBody }))

test("grounding not in the key's plan (30/10 body): skipped until Gemini's quota day ends, said once", async () => {
  expect(notInPlan({ statusCode: 429, responseBody: NOT_IN_PLAN })).toBe(true)
  expect(notInPlan({ statusCode: 429, responseBody: PER_MINUTE })).toBe(false)
  expect(notInPlan(new Error("quota"))).toBe(false)
  // 03:23 ngày 30/10 ở Việt Nam = 13:23 ngày 29/10 theo giờ mùa hè Thái Bình Dương: ngày kết thúc lúc 07:00 UTC ngày 30/10.
  let now = Date.parse("2026-10-29T20:23:00Z")
  expect(nextPacificMidnight(now)).toBe(Date.parse("2026-10-30T07:00:00Z"))
  const clock = () => now
  await expect(guardedNative("google/gemini-3.1-flash-lite", rejected(NOT_IN_PLAN), clock)).rejects.toThrow("free Gemini 3 plan")
  // runSearch giữ 120 ký tự của một lỗi gốc: toàn bộ ghi chú vừa đủ.
  expect(NOT_IN_PLAN_NOTE.length).toBeLessThanOrEqual(120)
  let runs = 0
  const count = () => ((runs += 1), Promise.resolve("ok"))
  now += NATIVE_PAUSE_MS + 1
  await expect(guardedNative("google/gemini-3.1-flash-lite", count, clock)).rejects.toThrow("skipped until 14:00: Google Search grounding is not in this key's plan")
  // #343: một gói không có grounding không phải là quota đã dùng hết.
  await expect(guardedNative("google/gemini-3.1-flash-lite", count, clock)).rejects.not.toThrow("quota is exhausted")
  expect(runs).toBe(0)
  now = Date.parse("2026-10-30T07:00:01Z")
  expect(await guardedNative("google/gemini-3.1-flash-lite", count, clock)).toBe("ok")
})

test("a per-minute 429 (RetryInfo, QuotaFailure) keeps the 10-minute pause", async () => {
  let now = Date.parse("2026-10-11T14:00:00Z")
  const clock = () => now
  await expect(guardedNative("google/m2", rejected(PER_MINUTE), clock)).rejects.toThrow("skipped for 10 minutes")
  now += NATIVE_PAUSE_MS + 1
  expect(await guardedNative("google/m2", async () => "ok", clock)).toBe("ok")
})

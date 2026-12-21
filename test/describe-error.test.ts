import { expect, test } from "bun:test"
import { APICallError } from "ai"
import { describeError } from "../src/core/chat"

const apiError = (statusCode: number, message: string) =>
  new APICallError({ message, url: "https://x.test", requestBodyValues: {}, statusCode, responseBody: JSON.stringify({ error: { message } }) })

test("404 keeps the provider's reason (Google, 30/10: gemini-2.5-flash closed to new users)", () => {
  const google =
    "This model models/gemini-2.5-flash is no longer available to new users. Please update your code to use models/gemini-3.8-flash for the latest features and improvements. We recommend you to use the Interactions API (https://ai.google.dev/gemini-api/docs/get-started)."
  const text = describeError(apiError(404, google))
  expect(text).toStartWith("Model không dùng được với provider này (404): This model models/gemini-2.5-flash is no longer available to new users.")
  expect(text).toContain("gemini-3.8-flash")
  expect(text).toEndWith("get-started). Gõ /model để chọn model khác.")
  expect(text).not.toContain("..")
})

test("404 with an HTML page or no text gives the plain line; a long reason is capped", () => {
  expect(describeError(apiError(404, "<!DOCTYPE html><html><body>Not Found</body></html>"))).toBe(
    "Model không dùng được với provider này (404). Gõ /model để chọn model khác.",
  )
  expect(describeError(apiError(404, ""))).toBe("Model không dùng được với provider này (404). Gõ /model để chọn model khác.")
  const long = describeError(apiError(404, "x".repeat(2000)))
  expect(long).toContain(`${"x".repeat(300)}…`)
  expect(long.length).toBeLessThan(400)
})

test("an AbortSignal.timeout error reads in Vietnamese, not 'The operation timed out.'", () => {
  const timeout = new DOMException("The operation timed out.", "TimeoutError")
  expect(describeError(timeout)).toBe("Hết thời gian chờ phản hồi.")
  // Việc hủy do chính người dùng thực hiện vẫn giữ nguyên.
  expect(describeError(new DOMException("The operation was aborted.", "AbortError"))).toBe("Đã huỷ.")
})

test("OpenRouter 403 for a harness-only model says so instead of blaming the key (32f)", () => {
  const said = "thinkingmachines/inkling-small:free is only available on agentic harnesses. Try plugging it into a coding agent or productivity app listed on https://openrouter.ai/apps"
  const text = describeError(apiError(403, said))
  expect(text).toStartWith("Model này chỉ dùng được qua các app OpenRouter công nhận")
  expect(text).toContain("only available on agentic harnesses")
  expect(text).not.toContain("API key")
  // Một lỗi 403 thông thường vẫn chỉ về phía key.
  expect(describeError(apiError(403, "Forbidden"))).toStartWith("API key không hợp lệ")
})

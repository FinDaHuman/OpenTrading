import { afterEach, expect, test } from "bun:test"
import { clearResults, recallResult, rememberResult, storedResults, useResultSession } from "../src/core/tools/refs"

afterEach(() => clearResults())

test("#336: the 8 MB cap counts rawText too, in UTF-8 bytes", () => {
  useResultSession("s-bytes")
  // 1.5 MB văn bản của model + 1.5 MB câu trả lời thô mỗi kết quả = 3 MB: giới hạn chỉ giữ nhiều nhất hai cái.
  const big = "x".repeat(1_500_000)
  const refs = [0, 1, 2, 3].map(() => rememberResult("t", big, { rawText: big }))
  expect(storedResults().length).toBe(2)
  expect(recallResult(refs[0]!)).toBeUndefined()
  expect(recallResult(refs[3]!)?.text.length).toBe(big.length)
})

test("Vietnamese text counts its UTF-8 bytes, not its length", () => {
  useResultSession("s-utf8")
  // "ữ" chiếm 3 byte: 1M ký tự = 3 MB, nên ba kết quả vượt quá 8 MB.
  const vi = "ữ".repeat(1_000_000)
  ;[0, 1, 2].map(() => rememberResult("t", vi))
  expect(storedResults().length).toBe(2)
})

import { afterAll, expect, test } from "bun:test"
import { testRender } from "@opentui/solid"
import { produce } from "solid-js/store"
import { setState } from "../src/tui/state"
import { Transcript } from "../src/tui/transcript"

// Hồi quy: câu trả lời của assistant từng được vẽ dưới dạng văn bản thuần, nên các ký hiệu markdown (**, *) bị hiện ra.
const ANSWER = [
  "Với hồ sơ của bạn, tôi ghi nhận các ưu tiên sau:",
  "*   **Luôn nêu Bear Case trước Bull Case.**",
  "*   Không đưa ra lời khuyên mua/bán cá nhân hoá.",
  "",
  "| Chỉ tiêu | FPT |",
  "| --- | --- |",
  "| P/E | 18,2 |",
].join("\n")

let setup: Awaited<ReturnType<typeof testRender>> | undefined

// Store của TUI là một singleton cấp module và bun chạy mọi file test trong cùng một tiến trình:
// để nó rỗng, nếu không file kế tiếp (tui.test.tsx) sẽ bắt đầu trên một transcript thay vì màn hình Home.
afterAll(() => {
  setup?.renderer.destroy()
  setState("lines", [])
})

// Một câu trả lời dạng stream có đủ mọi loại block mà các model viết ra.
const STREAMED = [
  "## Kết luận chính",
  "",
  "Doanh thu quý 3 của **FPT** tăng mạnh nhờ mảng công nghệ nước ngoài, biên lợi nhuận gộp cải thiện.",
  "",
  "- Ý một **đậm** và dài hơn một chút",
  "- Ý hai `code` cũng dài",
  "",
  "| Chỉ tiêu | FPT | MWG |",
  "| --- | --- | --- |",
  "| P/E | 18,2 | 15,1 |",
  "| P/B | 4,1 | 3,2 |",
  "",
  "```ts",
  "const x = 1",
  "```",
  "",
  "### Rủi ro",
  "",
  "Đoạn cuối với *nghiêng* nữa, nguồn [vnstock](https://vnstock.site/ho-so) ngày 20/10.",
].join("\n")

// Hồi quy: trong lúc streaming, các frame chuyển qua lại giữa ký hiệu thô và văn bản đã định dạng.
test("a streaming answer never shows raw markdown markers, and never shrinks", async () => {
  setup?.renderer.destroy()
  setState("lines", [{ kind: "assistant", text: "", done: false }])
  setup = await testRender(() => <Transcript />, { width: 100, height: 40 })
  const bad: string[] = []
  let rows = 0
  // Các mẩu 3–7 ký tự, mỗi mẩu một frame mà không chờ tree-sitter.
  for (let i = 0, step = 3; i < STREAMED.length; i += step, step = 3 + (step % 5)) {
    setState(produce((s) => void ((s.lines[0] as { text: string }).text = STREAMED.slice(0, i + step))))
    await setup.renderOnce()
    await new Promise((r) => setTimeout(r, 10))
    await setup.renderOnce()
    rows = check(`@${i + step}`, rows, 0)
  }
  // Cuối stream render lại các block ở dạng không stream: không nhấp nháy, không có ký hiệu thô.
  setState(produce((s) => void ((s.lines[0] as { done: boolean }).done = true)))
  for (let i = 0; i < 5; i++) {
    await setup.renderOnce()
    rows = check(`done+${i}`, rows, 1)
  }
  if (process.env.SHOW_FRAME) console.log(setup.captureCharFrame())
  expect(bad).toEqual([])

  /** Ghi lại các ký hiệu thô, hoặc việc câu trả lời mất nhiều hơn `slack` dòng; trả về số dòng. */
  function check(at: string, rows: number, slack: number) {
    const frame = setup!.captureCharFrame()
    const raw = frame.split("\n").filter((l) => /\*\*|^[●\s]*#|\| -{3}|^[●\s]*\||\]\(|\[vn/.test(l))
    if (raw.length > 0) bad.push(`${at}: ${raw.map((l) => l.trim()).join(" / ")}`)
    const now = frame.split("\n").filter((l) => l.trim()).length
    if (now < rows - slack) bad.push(`${at}: shrank from ${rows} to ${now} rows`)
    return now
  }
})

test("assistant answers render markdown instead of raw markers", async () => {
  setup?.renderer.destroy()
  setState("lines", [{ kind: "assistant", text: ANSWER, done: true }])
  setup = await testRender(() => <Transcript />, { width: 100, height: 20 })
  // Các block văn bản được tree-sitter tô sáng trong một worker: chờ theo đồng hồ, không theo các lượt render.
  let frame = ""
  for (let i = 0; i < 50 && !frame.includes("Luôn nêu Bear Case"); i++) {
    await new Promise((r) => setTimeout(r, 100))
    await setup.renderOnce()
    frame = setup.captureCharFrame()
  }
  if (process.env.SHOW_FRAME) console.log(frame)
  expect(frame).not.toContain("**") // các ký hiệu nhấn mạnh được ẩn đi; văn bản được định dạng in đậm
  expect(frame).toContain("Luôn nêu Bear Case trước Bull Case.")
  expect(frame).toContain("┌") // bảng được vẽ thành lưới…
  expect(frame).not.toContain("| --- |") // …không phải dạng ký tự gạch đứng thô
})

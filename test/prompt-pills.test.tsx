import { afterEach, expect, test } from "bun:test"
import type { TextareaRenderable } from "@opentui/core"
import { testRender } from "@opentui/solid"
import { BURST_GAP_MS, BURST_MIN_KEYS, PasteBurst } from "../src/tui/prompt/burst"
import { PROMPT_KEYS, undoKeyKind } from "../src/tui/prompt/input"
import { offsetWidth, PromptParts } from "../src/tui/prompt/parts"

// #353: một pill là một khối duy nhất (Ctrl+W lấy toàn bộ nó), khi copy thì ra đúng nội dung nó chứa, và một lần dán được gõ
// ra từng phím một không bị gửi đi ở dấu xuống dòng đầu tiên.

let setup: Awaited<ReturnType<typeof testRender>> | undefined
afterEach(() => {
  setup?.renderer.destroy()
  setup = undefined
})

const PASTED = Array.from({ length: 5 }, (_, i) => `dòng ${i + 1}`).join("\n")

/** Một ô prompt trần được nối dây như app.tsx: mỗi thay đổi của ô sẽ dọn các pill bị cắt, trừ thay đổi do undo. */
async function box() {
  let input: TextareaRenderable | undefined
  const parts = new PromptParts(
    () => input,
    () => undefined,
  )
  setup = await testRender(
    () => (
      <textarea
        ref={(r: TextareaRenderable) => (input = r)}
        focused
        width={80}
        height={3}
        keyBindings={PROMPT_KEYS}
        onContentChange={() => parts.sweep()}
      />
    ),
    { width: 80, height: 5 },
  )
  setup.renderer.keyInput.on("keypress", (evt) => (parts.undoing = undoKeyKind(evt) ?? false))
  await setup.renderOnce()
  return { input: () => input!, parts, setup }
}

test("Ctrl+W that reaches into a pill removes the whole pill, never leaves half its label as text", async () => {
  const { input, parts, setup } = await box()
  await setup.mockInput.typeText("Phân tích ")
  const label = parts.insert({ kind: "text", text: PASTED })!
  expect(label).toBe("[Pasted text #1 +4 lines]")
  // Dấu cách sau pill, rồi Ctrl+W: từ đứng trước con trỏ là phần cuối của nhãn.
  setup.mockInput.pressBackspace()
  setup.mockInput.pressKey("w", { ctrl: true })
  await setup.renderOnce()
  expect(input().plainText).toBe("Phân tích ")
  expect(parts.expand().text).toBe("Phân tích ")
  // Một pill thứ hai sau văn bản đã gõ: Ctrl+W với con trỏ ngay sau nó, không có dấu cách.
  parts.insert({ kind: "file", mention: "@src/a.ts" })
  setup.mockInput.pressBackspace()
  setup.mockInput.pressKey("w", { ctrl: true })
  await setup.renderOnce()
  expect(input().plainText).toBe("Phân tích ")
})

test("a selection that takes half a pill takes all of it; text around it stays", async () => {
  const { input, parts, setup } = await box()
  await setup.mockInput.typeText("A ")
  const label = parts.insert({ kind: "text", text: PASTED })!
  await setup.mockInput.typeText("B")
  const start = offsetWidth("A ")
  // Từ giữa nhãn đến hết dấu cách sau nó.
  input().setSelection(start + 5, start + offsetWidth(label) + 1)
  input().deleteSelection()
  await setup.renderOnce()
  expect(input().plainText).toBe("A B")
  expect(parts.expand().text).not.toContain("Pasted")
  expect(parts.expand().text).not.toContain("dòng")
})

test("copy inside the prompt: a whole pill copies as its text or mention; an image as its label; a cut pill as what is visible", async () => {
  const { input, parts, setup } = await box()
  await setup.mockInput.typeText("Xem ")
  parts.insert({ kind: "text", text: PASTED })
  parts.insert({ kind: "file", mention: "@bao-cao.md" })
  parts.insert({ kind: "image", data: "AAAA", mediaType: "image/png" })
  await setup.mockInput.typeText("nhé")
  const text = input().plainText
  const all = parts.copyText(0, offsetWidth(text))
  expect(all).toBe(`Xem ${PASTED} @bao-cao.md [Image #3] nhé`)
  // Một vùng chọn chỉ chứa một nửa pill đầu tiên sẽ giữ nửa đó đúng như nó hiển thị.
  const start = offsetWidth("Xem ")
  expect(parts.copyText(0, start + 7)).toBe("Xem [Pasted")
})

test("paste burst: 16 keys under 8 ms apart make the Enter after them a line break; a typist's or Telex's never", () => {
  let now = 0
  const burst = new PasteBurst(() => now)
  // Một lần dán được terminal gõ ra: mỗi mili giây một phím.
  for (let i = 0; i < BURST_MIN_KEYS; i++) {
    now += 1
    burst.key()
  }
  now += 1
  expect(burst.enterIsPaste()).toBe(true)
  // Dòng tiếp theo giữ cho loạt phím tiếp diễn, nên phím Enter của nó cũng là một phần của lần dán.
  for (let i = 0; i < 5; i++) {
    now += 1
    burst.key()
  }
  now += 1
  expect(burst.enterIsPaste()).toBe(true)
  // Lần dán đã kết thúc: phím Enter của chính người dùng, một lát sau, sẽ gửi đi.
  now += 500
  expect(burst.enterIsPaste()).toBe(false)

  // Một người gõ nhanh: 40 ms giữa các phím, 30 phím, rồi Enter.
  for (let i = 0; i < 30; i++) {
    now += 40
    burst.key()
  }
  now += 40
  expect(burst.enterIsPaste()).toBe(false)

  // Telex "Vieejt Nam": bộ gõ gửi Backspace + chữ cái đã ghép cùng lúc (2 đến 3
  // phím trong vòng một mili giây), người dùng gõ ở nhịp 60 ms. Không bao giờ đạt BURST_MIN_KEYS liên tiếp.
  for (const _ of "Vieejt Nam ddaauf tuw") {
    now += 60
    burst.key()
    now += 1
    burst.key()
    now += 1
    burst.key()
  }
  now += 30
  expect(burst.enterIsPaste()).toBe(false)
  // Một phím Enter ngay sau một loạt phím ngắn của IME vẫn gửi đi.
  now += 1
  burst.key()
  now += 1
  expect(burst.enterIsPaste()).toBe(false)
  expect(BURST_GAP_MS).toBeLessThan(40)
})

test("after a line break and wide characters: copy through the box's own selection, Ctrl+W, then one Ctrl+Z brings the pill back whole", async () => {
  const { input, parts, setup } = await box()
  await setup.mockInput.typeText("Giá 漢字")
  setup.mockInput.pressKey("LINEFEED")
  await setup.mockInput.typeText("dữ liệu ")
  parts.insert({ kind: "text", text: "a\nb\nc\nd" })
  await setup.mockInput.typeText("xong")
  input().selectAll()
  const range = input().getSelection()!
  expect(parts.copyText(range.start, range.end)).toBe("Giá 漢字\ndữ liệu a\nb\nc\nd xong")
  input().clearSelection()
  input().gotoBufferEnd()
  for (let i = 0; i < 5; i++) setup.mockInput.pressBackspace() // "xong" và dấu cách
  setup.mockInput.pressKey("w", { ctrl: true })
  await setup.renderOnce()
  expect(input().plainText).toBe("Giá 漢字\ndữ liệu ")
  // Một lần Ctrl+Z trả lại những gì bước dọn đã lấy và những gì Ctrl+W đã lấy: pill, cùng với văn bản của nó.
  setup.mockInput.pressKey("z", { ctrl: true })
  await setup.renderOnce()
  expect(input().plainText).toBe("Giá 漢字\ndữ liệu [Pasted text #1 +3 lines]")
  expect(parts.expand().text).toBe("Giá 漢字\ndữ liệu a\nb\nc\nd")
})

test("a cut pill: one Ctrl+Z brings it back whole (never half a label), Ctrl+Y removes it whole again, and so on", async () => {
  // Thấy ngày 22/11: sau Ctrl+W, lần Ctrl+Z đầu tiên hiện "[Pasted text #2 +9" (không phải pill: copy không ra gì).
  const { input, parts, setup } = await box()
  await setup.mockInput.typeText("Xem ")
  const label = parts.insert({ kind: "text", text: PASTED })!
  setup.mockInput.pressBackspace()
  setup.mockInput.pressKey("w", { ctrl: true })
  await setup.renderOnce()
  expect(input().plainText).toBe("Xem ")
  for (let round = 0; round < 2; round++) {
    setup.mockInput.pressKey("z", { ctrl: true })
    await setup.renderOnce()
    expect(input().plainText).toBe(`Xem ${label}`)
    expect(parts.copyText(0, offsetWidth(input().plainText))).toBe(`Xem ${PASTED}`)
    setup.mockInput.pressKey("y", { ctrl: true })
    await setup.renderOnce()
    expect(input().plainText).toBe("Xem ")
  }
  // Gõ sau khi pill đã mất là một chỉnh sửa mới: Ctrl+Z khi đó chỉ lấy lại phần gõ đó.
  await setup.mockInput.typeText("x")
  setup.mockInput.pressKey("z", { ctrl: true })
  await setup.renderOnce()
  expect(input().plainText).toBe("Xem ")
})

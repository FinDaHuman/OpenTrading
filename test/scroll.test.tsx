import { afterAll, afterEach, describe, expect, test } from "bun:test"
import { testRender } from "@opentui/solid"
import { createSignal } from "solid-js"
import { Background } from "../src/tui/background"
import { DEFAULT_SCROLL_SPEED, nextScrollSetting, scrollSetting, scrollTranscript } from "../src/tui/scroll"
import { setState, type Line } from "../src/tui/state"
import { Transcript } from "../src/tui/transcript"
import { captureIdle, until } from "./helpers/tui"

let setup: Awaited<ReturnType<typeof testRender>> | undefined

afterEach(() => {
  setup?.renderer.destroy()
  setup = undefined
})
// Store được dùng chung với các file test khác (tui.test.tsx phải bắt đầu ở Home).
afterAll(() => {
  setState("lines", [])
  setState("scroll", { speed: DEFAULT_SCROLL_SPEED, accelerate: false })
})

describe("scroll settings", () => {
  test("default 5 rows a notch; bad values fall back; capped", () => {
    expect(scrollSetting(undefined)).toEqual({ speed: 5, accelerate: false })
    expect(scrollSetting({ scrollSpeed: 0 })).toEqual({ speed: 5, accelerate: false })
    expect(scrollSetting({ scrollSpeed: 3, scrollAcceleration: true })).toEqual({ speed: 3, accelerate: true })
    expect(scrollSetting({ scrollSpeed: 500 }).speed).toBe(50)
  })

  test("/config cycles 3 → 5 → 8 → accelerated → 3", () => {
    let s = { speed: 3, accelerate: false }
    const seen = []
    for (let i = 0; i < 4; i++) seen.push((s = nextScrollSetting(s)))
    expect(seen).toEqual([
      { speed: 5, accelerate: false },
      { speed: 8, accelerate: false },
      { speed: 8, accelerate: true },
      { speed: 3, accelerate: false },
    ])
  })
})

const LINES: Line[] = Array.from({ length: 120 }, (_, i) => ({ kind: "info", text: `dòng-${i + 1}` }))

/** Giá trị "dòng-N" cao nhất trên màn hình. */
const lastShown = (frame: string) => Math.max(0, ...[...frame.matchAll(/dòng-(\d+)/g)].map((m) => Number(m[1])))

/** Một frame, bước kiểm tra chạy ngay sau nó, và frame hiển thị kết quả của nó. */
async function settle(s: NonNullable<typeof setup>) {
  await s.renderOnce()
  await new Promise((r) => setTimeout(r, 0))
  await s.renderOnce()
}

async function chat(speed?: number) {
  setState("lines", LINES)
  setState("scroll", { speed: speed ?? DEFAULT_SCROLL_SPEED, accelerate: false })
  setup = await testRender(() => <Transcript />, { width: 80, height: 20 })
  await setup.renderOnce()
  await setup.renderOnce()
  return setup
}

describe("transcript scrolling", () => {
  test("a wheel notch moves 5 rows (the configured speed)", async () => {
    const s = await chat()
    const bottom = lastShown(s.captureCharFrame())
    expect(bottom).toBe(120)
    await s.mockMouse.scroll(10, 5, "up")
    await s.renderOnce()
    // Các dòng thông tin mỗi dòng chiếm một hàng, với một hàng trống giữa chúng (marginTop 1).
    // 5 hàng = cuộn lên 2 dòng trọn vẹn.
    expect(lastShown(s.captureCharFrame())).toBe(bottom - 2)
    await s.mockMouse.scroll(10, 5, "down")
    await s.renderOnce()
    expect(lastShown(s.captureCharFrame())).toBe(bottom)
  })

  test("the speed follows the setting", async () => {
    const s = await chat(8)
    await s.mockMouse.scroll(10, 5, "up")
    await s.renderOnce()
    // 8 hàng = 4 dòng.
    expect(lastShown(s.captureCharFrame())).toBe(120 - 4)
  })

  test("PageUp/PageDown move half a screen; top and bottom jump", async () => {
    const s = await chat()
    expect(scrollTranscript("page-up")).toBe(true)
    await s.renderOnce()
    const up = lastShown(s.captureCharFrame())
    expect(up).toBeLessThan(120)
    expect(up).toBeGreaterThan(110)
    scrollTranscript("top")
    await s.renderOnce()
    expect(s.captureCharFrame()).toContain("dòng-1 ")
    scrollTranscript("bottom")
    await s.renderOnce()
    expect(lastShown(s.captureCharFrame())).toBe(120)
  })

  test("scrolled up, a chip says how to get back, and that new text came meanwhile", async () => {
    const s = await chat()
    expect(s.captureCharFrame()).not.toContain("ctrl+end")
    await s.mockMouse.scroll(10, 5, "up")
    await settle(s)
    expect(s.captureCharFrame()).toContain("↓ ctrl+end xuống cuối")
    setState("lines", (lines) => [...lines, { kind: "info", text: "dòng-mới" }])
    await settle(s)
    expect(s.captureCharFrame()).toContain("↓ có nội dung mới · ctrl+end")
    // Trở về cuối thì chip biến mất, và khung nhìn lại bám theo văn bản mới.
    scrollTranscript("bottom")
    await settle(s)
    expect(s.captureCharFrame()).not.toContain("ctrl+end")
    setState("lines", (lines) => [...lines, { kind: "info", text: "dòng-cuối-cùng" }])
    await s.renderOnce()
    await s.renderOnce()
    expect(s.captureCharFrame()).toContain("dòng-cuối-cùng")
  })
})

// Khi băng hình đứng yên, không có gì giữ cho renderer tiếp tục vẽ: các spinner phải tự yêu cầu frame của chúng.
test("a running tool's spinner keeps turning on an idle renderer", async () => {
  setState("lines", [{ kind: "tool", callId: "c1", name: "cho_lau", label: "cho_lau()", status: "running" }])
  setup = await testRender(() => <Transcript />, { width: 60, height: 10 })
  await setup.renderOnce()
  expect(setup.renderer.liveRequestCount).toBe(0)
  const first = setup.captureCharFrame()
  // Ở đây không có renderOnce: frame phải đến từ chính yêu cầu render của spinner. Chỉ đọc nó
  // giữa các lần render (captureIdle), và theo thời gian thực: một máy đang bận có thể làm trễ nhịp của spinner.
  const view = setup
  await until(async () => (await captureIdle(view)) !== first, 5_000, "the spinner to turn")
})

test("the background animates on Home only: in a chat nothing keeps the renderer drawing", async () => {
  const [quiet, setQuiet] = createSignal(false)
  setup = await testRender(() => <Background quiet={quiet()} />, { width: 40, height: 10 })
  await setup.renderOnce()
  expect(setup.renderer.liveRequestCount).toBe(1)
  setQuiet(true)
  await setup.renderOnce()
  expect(setup.renderer.liveRequestCount).toBe(0)
  // Băng hình đứng yên giữ frame cuối cùng của nó (các lề không bị xóa trắng).
  expect(setup.captureCharFrame().trim()).not.toBe("")
  setQuiet(false)
  await setup.renderOnce()
  expect(setup.renderer.liveRequestCount).toBe(1)
})

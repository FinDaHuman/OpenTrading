import { beforeAll, expect, test } from "bun:test"
import { z } from "zod"
import { tuiApp, type TuiSetup } from "./helpers/tui-app"

// Các prompt chấp thuận trong một lượt, và Esc khi đang trả lời.
// Tách ra từ tui.test.tsx (#348): file này khởi chạy app riêng trên một home mới (helpers/tui-app.tsx).
const app = await tuiApp({ connected: true })
const { runtime, mock, state, show, waitMcp } = app
let setup: TuiSetup
beforeAll(async () => {
  setup = app.setup
  // Test đầu tiên gọi tool của MCP demo: server của nó phải đang chạy (trong tui.test.tsx các test /mcp chạy trước).
  await waitMcp(() => state.mcp[0]?.state === "connected")
})

test("a write tool asks first: esc denies just that call (the turn goes on), 2 allows for the session", async () => {
  const toolResult = () => {
    const tool = [...state.history].reverse().find((m) => m.role === "tool")
    return JSON.stringify(tool?.content ?? "")
  }
  await setup.mockInput.typeText("GHI-CHÚ giúp tôi")
  setup.mockInput.pressEnter()
  let frame = await setup.waitForFrame((f) => f.includes("Cần xác nhận") && f.includes("Cho phép chạy?"))
  show(frame)
  expect(frame).toContain("demo · ghi_chu")
  expect(frame).toContain("noi_dung: mua VCB khi về 85")
  expect(frame).toMatch(/❯ 1\. Có/)
  expect(frame).toContain("Có, cả phiên này")
  expect(frame).toContain("Luôn cho phép")
  expect(frame).not.toContain("Hỏi về thị trường") // ô nhập prompt bị ẩn trong lúc đó
  // Esc trả lời prompt bằng "no" — nó không được đồng thời dừng lượt.
  setup.mockInput.pressEscape()
  // Lời từ chối hiện dưới dòng tool của chính nó.
  // Nền tĩnh có thể để lại một dấu chấm ở rãnh bên trái của bất kỳ dòng nào: khớp vượt qua nó.
  frame = await setup.waitForFrame((f) => /● demo · ghi_chu.*\n[^\n]*⎿  ✘ Đã từ chối/.test(f))
  await waitMcp(() => !state.streaming)
  expect(toolResult()).toContain("The user declined to run this tool")
  expect(state.approval).toBeUndefined()
  const answer = state.history.at(-1)
  expect(answer?.role).toBe("assistant")
  expect(JSON.stringify(answer?.content)).toContain("HẾT-CÂU-TRẢ-LỜI")
  expect(JSON.stringify(answer?.content)).not.toContain("đã dừng")

  await setup.mockInput.typeText("GHI-CHÚ lần nữa")
  setup.mockInput.pressEnter()
  await setup.waitForFrame((f) => f.includes("Cho phép chạy?"))
  await setup.mockInput.typeText("2")
  await setup.waitForFrame((f) => f.includes("⎿  ✓ Đã cho phép cho cả phiên"))
  await waitMcp(() => !state.streaming)
  expect(toolResult()).toContain("Đã lưu ghi chú #1")

  // Được cho phép trong session: lời gọi thứ ba chạy mà không hỏi.
  let asked = false
  const stop = runtime.permissions.onChange((head) => (asked ||= head !== undefined))
  await setup.mockInput.typeText("GHI-CHÚ lần ba")
  setup.mockInput.pressEnter()
  await waitMcp(() => state.history.length > 0 && toolResult().includes("Đã lưu ghi chú #2"))
  await waitMcp(() => !state.streaming)
  stop()
  expect(asked).toBe(false)
}, 30_000)

test("esc on the approval prompt denies that call without stopping the turn", async () => {
  // Dùng một tên tool mới cho mỗi session thì gọn hơn; quyền cho phép session ở trên bao gồm ghi_chu,
  // nên từ chối trực tiếp qua gate cho một tool chưa được cho phép.
  const { z } = await import("zod")
  runtime.registry.register({
    name: "xoa_du_lieu",
    description: "Xoá dữ liệu (tool thử)",
    input: z.object({}),
    readOnly: false,
    annotations: { destructive: true },
    displayName: "test · xoa_du_lieu",
    execute: async () => "đã xoá",
  })
  const controller = new AbortController()
  const decision = runtime.permissions.check(runtime.registry.get("xoa_du_lieu")!, { bang: "giao_dich" }, controller.signal, "test · xoa_du_lieu")
  const frame = await setup.waitForFrame((f) => f.includes("Cần xác nhận · thay đổi không hoàn tác được"))
  expect(frame).toContain("test · xoa_du_lieu  [không hoàn tác]")
  setup.mockInput.pressEscape()
  expect((await decision).allow).toBe(false)
  expect(controller.signal.aborted).toBe(false)
  runtime.registry.unregister("xoa_du_lieu")
})

test("esc with the '/' list open while answering closes the list, not the answer; a second esc stops it", async () => {
  // Một tool chờ sẽ giữ lượt ở trạng thái streaming đủ lâu để gõ phím trong lúc đó.
  const { z } = await import("zod")
  let release: () => void = () => {}
  runtime.registry.register({
    name: "cho_lau",
    description: "Đợi (tool thử)",
    input: z.object({}),
    readOnly: true,
    execute: (_input, ctx) =>
      new Promise((resolve, reject) => {
        release = () => resolve("xong")
        ctx.signal.addEventListener("abort", () => reject(new Error("aborted")), { once: true })
      }),
  })
  mock.callSlowTool = true
  try {
    await setup.mockInput.typeText("CHẬM nhé")
    setup.mockInput.pressEnter()
    await waitMcp(() => state.lines.some((l) => l.kind === "tool" && l.label.includes("cho_lau") && l.status === "running"))
    await setup.mockInput.typeText("/")
    await setup.waitForFrame((f) => f.includes("enter chạy · tab điền"))
    setup.mockInput.pressEscape()
    await setup.waitForFrame((f) => !f.includes("enter chạy · tab điền"))
    expect(state.streaming).toBe(true) // câu trả lời tiếp tục
    release()
    await waitMcp(() => !state.streaming)
    const answer = state.history.at(-1)
    expect(JSON.stringify(answer?.content)).toContain("HẾT-CÂU-TRẢ-LỜI")
    setup.mockInput.pressBackspace()

    // Khi danh sách đã đóng, esc dừng câu trả lời đang chạy như trước.
    await setup.mockInput.typeText("CHẬM lần nữa")
    setup.mockInput.pressEnter()
    await waitMcp(() => state.lines.filter((l) => l.kind === "tool" && l.label.includes("cho_lau")).length === 2)
    setup.mockInput.pressEscape()
    await waitMcp(() => !state.streaming)
    expect(JSON.stringify(state.history.at(-1)?.content)).toContain("(đã dừng)")
  } finally {
    mock.callSlowTool = false
    runtime.registry.unregister("cho_lau")
  }
}, 30_000)

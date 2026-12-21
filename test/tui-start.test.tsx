import { beforeAll, expect, test } from "bun:test"
import { readdir } from "node:fs/promises"
import { z } from "zod"
import { until } from "./helpers/tui"
import path from "node:path"
import { tuiApp, type TuiSetup } from "./helpers/tui-app"

// Màn hình chính, danh sách lệnh slash, /connect, /model và câu trả lời stream đầu tiên.
// Tách từ tui.test.tsx (#348): file này khởi động app riêng trên một home mới (helpers/tui-app.tsx).
const app = await tuiApp({ connected: false })
const { home, chatCalls, copied, state, say, readJson, setKey, command, show, connect } = app
let setup: TuiSetup
beforeAll(() => {
  setup = app.setup
})

test("home screen shows branding and connect hint", async () => {
  const frame = await setup.waitForFrame((f) => f.includes("/connect để bắt đầu"))
  expect(frame).toContain("▟▀▀▙")
  expect(frame).toContain("Harness AI phân tích chứng khoán Việt Nam")
  show(frame)
})

test("the slash-command list: one line per command, straight columns, wraps with the arrow keys", async () => {
  const { COMMANDS, withPlaybooks } = await import("../src/tui/commands")
  const { PLAYBOOKS } = await import("../src/core/desk/playbooks")
  // Các lệnh playbook nằm ngay sau /desk.
  const listed = withPlaybooks(COMMANDS, PLAYBOOKS.map((p) => ({ name: p.meta.name, description: "" })))
  await setup.mockInput.typeText("/")
  // Các dòng danh sách: sau lề 2 ô (nơi nền động có thể vẽ), " ❯ /x" hoặc
  // "   /x". Các mẹo riêng của màn hình chính thụt vào xa hơn nhiều.
  const listRows = (f: string) =>
    f
      .split("\n")
      .map((line) => line.slice(2))
      .filter((line) => /^ (❯ |  )\/[a-z]/.test(line))
  let frame = await setup.waitForFrame((f) => f.includes("enter chạy · tab điền"))
  show(frame)
  // Regression: các dòng bị ép chung một dòng ("/newsions", "/helpr").
  expect(frame).not.toContain("/newsions")
  expect(frame).not.toContain("/helpr")
  const rows = listRows(frame)
  expect(rows).toHaveLength(8)
  expect(rows.map((r) => r.trim().replace(/^❯ /, "").split(" ")[0])).toEqual(listed.slice(0, 8).map((c) => `/${c.name}`))
  // Cột mô tả bắt đầu tại cùng một ô trên mọi dòng.
  const starts = rows.map((r) => r.search(/\/\S+( \S+)*? {2,}\S/) + (/\/\S+( \S+)*? {2,}/.exec(r)?.[0].length ?? 0))
  expect(new Set(starts).size).toBe(1)
  expect(frame).toMatch(/❯ \/connect/)
  expect(frame).toMatch(/1\/\d+ · còn \d+ lệnh/)

  // ↑ từ dòng đầu quay vòng xuống lệnh cuối.
  setup.mockInput.pressArrow("up")
  frame = await setup.waitForFrame((f) => f.includes("❯ /exit"))
  show(frame)
  setup.mockInput.pressBackspace()
  await setup.waitForFrame((f) => !f.includes("enter chạy · tab điền"))
})

test("'/' + ↓ + enter runs the highlighted command (never sends '/')", async () => {
  const before = chatCalls.length
  await setup.mockInput.typeText("/")
  await setup.waitForFrame((f) => f.includes("❯ /connect"))
  setup.mockInput.pressArrow("down")
  await setup.waitForFrame((f) => f.includes("❯ /model"))
  setup.mockInput.pressEnter()
  await setup.waitFor(() => state.dialog === "model")
  expect(chatCalls.length).toBe(before)
  expect(state.lines.some((l) => l.kind === "user" && l.text === "/")).toBe(false)
  setup.mockInput.pressEscape()
  await setup.waitFor(() => state.dialog === undefined)
})

test("esc closes the '/' list until the draft changes; tab then does nothing", async () => {
  await setup.mockInput.typeText("/mo")
  await setup.waitForFrame((f) => f.includes("❯ /model"))
  setup.mockInput.pressEscape()
  let frame = await setup.waitForFrame((f) => !f.includes("enter chạy · tab điền"))
  expect(frame).toContain("› /mo")
  setup.mockInput.pressTab() // không tự điền khi đã bị đóng
  frame = await setup.waitForFrame((f) => f.includes("› /mo"))
  expect(frame).not.toContain("› /model")
  // Gõ phím sẽ mở lại nó.
  await setup.mockInput.typeText("d")
  await setup.waitForFrame((f) => f.includes("❯ /model") && f.includes("enter chạy · tab điền"))
  for (let i = 0; i < 4; i++) setup.mockInput.pressBackspace()
  await setup.waitForFrame((f) => !f.includes("enter chạy · tab điền"))

  // Đóng chính "/" không được tắt danh sách vĩnh viễn: xóa nó, gõ "/" lần nữa.
  await setup.mockInput.typeText("/")
  await setup.waitForFrame((f) => f.includes("enter chạy · tab điền"))
  setup.mockInput.pressEscape()
  await setup.waitForFrame((f) => !f.includes("enter chạy · tab điền"))
  setup.mockInput.pressBackspace()
  await setup.waitForFrame((f) => f.includes("Hỏi về thị trường"))
  await setup.mockInput.typeText("/")
  await setup.waitForFrame((f) => f.includes("enter chạy · tab điền"))
  setup.mockInput.pressBackspace()
  await setup.waitForFrame((f) => !f.includes("enter chạy · tab điền"))
})

test("an unknown /command is reported and kept for editing, never sent to the model", async () => {
  const before = chatCalls.length
  await setup.mockInput.typeText("/khongco ")
  setup.mockInput.pressEnter()
  const frame = await setup.waitForFrame((f) => f.includes("Không có lệnh /khongco"))
  expect(frame).toContain("› /khongco")
  expect(chatCalls.length).toBe(before)
  for (let i = 0; i < "/khongco ".length; i++) setup.mockInput.pressBackspace()
  await setup.waitForFrame((f) => f.includes("Hỏi về thị trường"))
})

test("another harness's name for a command finds it: /resume lists /sessions, and Enter opens it; a typo gets the nearest", async () => {
  await setup.mockInput.typeText("/resume")
  let frame = await setup.waitForFrame((f) => f.includes("(/resume) Mở lại một phiên trước"))
  expect(frame).toContain("/sessions")
  setup.mockInput.pressEnter()
  frame = await setup.waitForFrame((f) => f.includes("Phiên ·") || f.includes("Phiên đã lưu"))
  expect(frame).not.toContain("Không có lệnh")
  setup.mockInput.pressEscape()
  await setup.waitForFrame((f) => f.includes("Hỏi về thị trường"))
  // Khi có đối số thì danh sách đóng: alias vẫn chạy như lệnh của nó ("/quit" là của /exit, không thử ở đây).
  await setup.mockInput.typeText("/sesion ")
  setup.mockInput.pressEnter()
  frame = await setup.waitForFrame((f) => f.includes("Không có lệnh /sesion"))
  expect(frame).toContain("Có phải /sessions?")
  for (let i = 0; i < "/sesion ".length; i++) setup.mockInput.pressBackspace()
  await setup.waitForFrame((f) => f.includes("Hỏi về thị trường"))
})
test("/save and /export before any turn say there is nothing to save", async () => {
  const copiedBefore = copied.length
  for (const cmd of ["/save", "/export"]) {
    expect(await command(cmd)).toMatchObject({ kind: "notice", text: "Chưa có lượt nào để lưu." })
  }
  expect(copied.length).toBe(copiedBefore)
  await readdir(path.join(home, "exports")).then(
    () => expect.unreachable("no export folder yet"),
    () => {},
  )
})

test("chat before connecting shows a readable error instead of crashing", async () => {
  await setup.mockInput.typeText("Xin chào")
  setup.mockInput.pressEnter()
  await setup.waitForFrame((f) => f.includes("Chưa kết nối provider. Gõ /connect"))
})

test("tab completes a partial command, enter opens it", async () => {
  // "/con" xếp /config lên đầu (cùng tiền tố, tên ngắn hơn — như trong Claude Code); "/conn" là /connect.
  await setup.mockInput.typeText("/conn")
  await setup.waitForFrame((f) => f.includes("❯ /connect"))
  setup.mockInput.pressTab() // điền "/connect " và đóng danh sách, mà không chạy nó
  await setup.waitForFrame((f) => !f.includes("enter chạy · tab điền"))
  expect(state.dialog).toBeUndefined()
  const frame = await setup.waitForFrame((f) => f.includes("› /connect "))
  show(frame)
  setup.mockInput.pressEnter()
  const list = await setup.waitForFrame((f) => f.includes("Kết nối provider"))
  expect(list).toContain("Groq")
  expect(list).toContain("Nvidia")
  expect(list).not.toContain("Azure Hidden") // các provider không được hỗ trợ thì không hiện
  show(list)
  setup.mockInput.pressEscape()
  await setup.waitFor(() => state.dialog === undefined)
})

test("enter on a partial command runs the highlighted suggestion", async () => {
  await setup.mockInput.typeText("/hel")
  setup.mockInput.pressEnter()
  await setup.waitForFrame((f) => f.includes("Trợ giúp") && f.includes("enter chạy lệnh"))
  setup.mockInput.pressEscape()
  await setup.waitFor(() => state.dialog === undefined)
})

test("/connect saves a masked key and lists that provider's chat models", async () => {
  await connect("groq", "gsk_test_1234567890abcd")
  const auth = await readJson<Record<string, unknown>>(path.join(home, "auth.json"), {})
  expect(auth.groq).toEqual({ type: "api", key: "gsk_test_1234567890abcd" }) // gitleaks:allow (key giả)
  const list = await setup.waitForFrame((f) => f.includes("Test Model"))
  expect(list).not.toContain("Whisper X") // các model chỉ có audio bị lọc bỏ
  setup.mockInput.pressEnter()
  await setup.waitFor(() => state.model === "test-model" && state.dialog === undefined)
})

test("/model lists models from every connected provider", async () => {
  await connect("nvidia", "nvapi-test-0987654321")
  expect(state.provider).toBe("groq") // kết nối provider thứ hai vẫn giữ mặc định hiện tại
  setup.mockInput.pressEscape()
  await setup.waitFor(() => state.dialog === undefined)
  await setup.mockInput.typeText("/model")
  setup.mockInput.pressEnter()
  const list = await setup.waitForFrame((f) => f.includes("NV Chat Model") && f.includes("Test Model"))
  expect(list).toContain("2 provider")
  show(list)
  setup.mockInput.pressEscape()
  await setup.waitFor(() => state.dialog === undefined)
})

test("a reply streams into the transcript with wrapping", async () => {
  const before = state.history.length
  await setup.mockInput.typeText("Giải thích T+2.5")
  setup.mockInput.pressEnter()
  // Toàn bộ câu trả lời có thể lâu hơn 20 khung hình của waitForFrame trên một máy bận.
  const answered = () => state.history.length > before && JSON.stringify(state.history.at(-1)?.content ?? "").includes("HẾT-CÂU-TRẢ-LỜI")
  await until(() => !state.streaming && answered(), 15_000, "the answer")
  const frame = await setup.waitForFrame((f) => f.includes("HẾT-CÂU-TRẢ-LỜI"))
  expect(chatCalls.at(-1)).toContain("api.groq.com")
  expect(frame).toContain("T+2.5 là chu kỳ thanh toán.")
  expect(frame).toContain("điểm-cuối-dòng-dài") // dòng dài được xuống dòng, không bị cắt
  expect(frame).toContain("Groq · test-model")
  await setup.waitFor(() => !state.streaming)
})

test("switching to an OpenAI-compatible provider routes to its base URL", async () => {
  await setup.mockInput.typeText("/model")
  setup.mockInput.pressEnter()
  await setup.waitForFrame((f) => f.includes("NV Chat Model"))
  await setup.mockInput.typeText("NV Chat")
  setup.mockInput.pressEnter()
  await setup.waitFor(() => state.provider === "nvidia" && state.model === "nv/model")
  const before = chatCalls.length
  await setup.mockInput.typeText("Chào NVIDIA")
  setup.mockInput.pressEnter()
  // Request tiêu đề của session trước (gửi rồi bỏ mặc, Groq) có thể đến xen giữa.
  const nvidia = "https://integrate.api.nvidia.com/v1/chat/completions"
  await setup.waitFor(() => chatCalls.slice(before).includes(nvidia) && !state.streaming)
  expect(chatCalls.slice(before)).toContain(nvidia)
})

test("an invalid key surfaces as a Vietnamese error line", async () => {
  await setKey("nvidia", "nvapi-bad-key")
  await setup.mockInput.typeText("Lại lần nữa")
  setup.mockInput.pressEnter()
  const frame = await setup.waitForFrame((f) => f.includes("API key không hợp lệ"))
  show(frame)
  await setup.waitFor(() => !state.streaming)
})

test("a new copy of the catalog reaches the running TUI: dropped models go, a new provider with its env var set counts as connected", async () => {
  const { refreshCatalog } = await import("../src/core/catalog")
  const base = JSON.parse(JSON.stringify(state.catalog)) as Record<string, { models: Record<string, unknown> }>
  const { "vision-model": _dropped, ...groqModels } = base.groq!.models
  const next = {
    ...base,
    groq: { ...base.groq, models: groqModels },
    deepinfra: { id: "deepinfra", name: "DeepInfra", env: ["OT_TEST_DEEPINFRA_KEY"], npm: "@ai-sdk/deepinfra", models: {} },
  }
  const realFetch = globalThis.fetch
  globalThis.fetch = (async (input: RequestInfo | URL, init?: RequestInit) =>
    String(input).endsWith("/api.json") ? Response.json(next) : realFetch(input, init)) as typeof fetch
  process.env.OT_TEST_DEEPINFRA_KEY = "key"
  try {
    expect(state.catalog.groq?.models["vision-model"]).toBeDefined()
    expect((await refreshCatalog({ force: true })).ok).toBe(true)
    await setup.waitFor(() => state.connected.includes("deepinfra"))
    // Thay thế, không gộp: model mà bản mới bỏ đi đã biến mất.
    expect(state.catalog.groq?.models["vision-model"]).toBeUndefined()
    expect(state.catalog.deepinfra?.name).toBe("DeepInfra")
  } finally {
    delete process.env.OT_TEST_DEEPINFRA_KEY
    globalThis.fetch = (async (input: RequestInfo | URL, init?: RequestInit) =>
      String(input).endsWith("/api.json") ? Response.json(base) : realFetch(input, init)) as typeof fetch
    await refreshCatalog({ force: true })
    globalThis.fetch = realFetch
  }
  await setup.waitFor(() => !state.connected.includes("deepinfra") && state.catalog.groq?.models["vision-model"] !== undefined)
})

test("ctrl+r in /model reloads the catalog and never opens the prompt's history search", async () => {
  const { catalogStatus } = await import("../src/core/catalog")
  const before = catalogStatus().fetchedAt
  await setup.mockInput.typeText("/model")
  setup.mockInput.pressEnter()
  await setup.waitForFrame((f) => f.includes("Danh mục models.dev"))
  setup.mockInput.pressKey("r", { ctrl: true })
  await setup.waitFor(() => (catalogStatus().fetchedAt ?? 0) > (before ?? 0) && !catalogStatus().refreshing)
  const frame = await setup.waitForFrame((f) => f.includes("Danh mục models.dev · cập nhật"))
  expect(state.dialog).toBe("model")
  expect(frame).not.toContain("ctrl+r cũ hơn")
  setup.mockInput.pressEscape()
  await setup.waitFor(() => state.dialog === undefined)
})

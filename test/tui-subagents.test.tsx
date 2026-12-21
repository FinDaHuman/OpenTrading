import { beforeAll, expect, test } from "bun:test"
import { mkdir, readdir, writeFile } from "node:fs/promises"
import { z } from "zod"
import { until } from "./helpers/tui"
import path from "node:path"
import { tuiApp, type TuiSetup } from "./helpers/tui-app"

// Subagent: các dòng panel, phê duyệt, /agents, các lần chạy nền, /tasks.
// Tách từ tui.test.tsx (#348): file này khởi động app riêng trên một home mới (helpers/tui-app.tsx).
const app = await tuiApp({ connected: true })
const { home, runtime, memory, mock, state, setState, say, reconcile, readJson, saveConfig, currentSession, show, waitMcp, settledPrompt } = app
let setup: TuiSetup
beforeAll(() => {
  setup = app.setup
})

test("subagents: parallel spawns are one line in the transcript and one row each on the panel; over the limit one waits for a slot; ctrl+o shows the tree", async () => {
  await saveConfig({ ...(await readJson<object>(path.join(home, "config.json"), {})), subagents: { maxConcurrent: 1 } })
  runtime.subagents.setMax(1)
  let release!: () => void
  mock.childGate = new Promise((r) => (release = r))
  try {
    await setup.mockInput.typeText("SUBAGENT-SONG-SONG")
    setup.mockInput.pressEnter()
    // Tất cả trong một predicate: các dòng đến qua vài khung hình.
    let frame = await setup.waitForFrame(
      (f) =>
        f.includes("Chạy 2 subagent… · ↓ để quản lý") &&
        f.includes("2 subagent · ↓ quản lý") &&
        /nghien-cuu\s+Định giá FPT/.test(f) &&
        /nghien-cuu\s+Định giá CMG.*chờ slot \(1\/1\)/.test(f),
    )
    show(frame)
    // Transcript giữ một dòng; dưới ô prompt là main và một dòng cho mỗi agent.
    expect(frame).not.toContain("├─")
    const rows = frame.split("\n")
    const below = rows.slice(rows.findIndex((r) => r.includes("› ")))
    expect(below.some((r) => r.includes("● main") || /^ {3}\S main/.test(r))).toBe(true)
    expect(below.some((r) => /nghien-cuu\s+Định giá FPT/.test(r))).toBe(true)
    expect(below.some((r) => /nghien-cuu\s+Định giá CMG.*chờ slot \(1\/1\)/.test(r))).toBe(true)
    expect(frame).toContain("2 subagent · ↓ quản lý")
    expect(frame).toContain("đang trả lời")
    release()
    await waitMcp(() => !state.streaming)
    frame = await setup.waitForFrame((f) => /2 subagent đã xong[\s\S]*HẾT-CÂU-TRẢ-LỜI/.test(f))
    show(frame)
    expect(frame).not.toContain("⎿ Xong (0 tool")
    setState("expandTools", true)
    frame = await setup.waitForFrame((f) => /└─ nghien-cuu \(Định giá CMG\)[^\n]*\n\s*⎿ Xong \(0 tool · /.test(f))
    // Mỗi dòng mở rộng mang toàn bộ brief của nó (nhiều dòng): dòng đầu nằm lên trên một trang.
    setup.mockInput.pressKey("\x1b[5~") // PgUp
    await setup.waitForFrame((f) => /├─ nghien-cuu \(Định giá FPT\)[^\n]*\n\s*│  ⎿ Xong \(0 tool · /.test(f))
    setup.mockInput.pressKey("\x1b[6~") // PgDn: xuống lại
    // Model cha nhận được cả hai báo cáo kèm phần trailer của chúng.
    const results = state.history.filter((m) => m.role === "tool").slice(-2)
    for (const r of results) expect(JSON.stringify(r.content)).toContain("BÁO-CÁO-CON")
    expect(JSON.stringify(results[0]!.content)).toContain("agent_id: ag-")

    frame = await setup.waitForFrame((f) => f.includes("Yêu cầu:") && f.includes("Kết quả:"))
    show(frame)
    expect(frame).toContain("BÁO-CÁO-CON: FPT ổn.")
    expect(frame).not.toContain("subagent_meta")
    // Sidechain nằm cạnh session và không bao giờ tự hiện ra như session.
    const { listSessions } = await import("../src/core/session/store")
    const { currentSession } = await import("../src/tui/session")
    await runtime.subagents.flush()
    const side = await readdir(path.join(currentSession().dir, "subagents"))
    expect(side.filter((f) => f.endsWith(".jsonl"))).toHaveLength(2)
    expect((await listSessions()).every((x) => !x.file.includes("subagents"))).toBe(true)
  } finally {
    setState("expandTools", false)
    release?.()
    mock.childGate = undefined
    await waitMcp(() => !state.streaming)
    runtime.subagents.setMax(10)
    await saveConfig({ subagents: undefined })
  }
}, 30_000)

test("subagents: a child's write tool asks in the main prompt, named after the subagent; the answer shows under its call", async () => {
  let wrote = 0
  runtime.registry.register({
    name: "ghi_tam",
    description: "ghi tạm một mã",
    input: z.object({ ma: z.string() }),
    readOnly: false,
    async execute() {
      wrote++
      return "đã ghi"
    },
  })
  try {
    await setup.mockInput.typeText("SUBAGENT-GHI")
    setup.mockInput.pressEnter()
    let frame = await setup.waitForFrame((f) => f.includes("Cho phép chạy?"))
    show(frame)
    expect(frame).toContain("subagent nghien-cuu (Ghi FPT)")
    expect(frame).toContain("nghien-cuu › ghi_tam")
    expect(frame).not.toContain("1-4 chọn nhanh")
    // Một prompt bật lên giữa lúc đang gõ không bị trả lời nhầm: chữ số không bao giờ trả lời
    // prompt của subagent, và Enter ngay sau khi nó xuất hiện bị bỏ qua.
    setup.mockInput.pressEnter()
    await setup.mockInput.typeText("2")
    await new Promise((r) => setTimeout(r, 450))
    expect(state.approval).toBeDefined()
    setup.mockInput.pressEnter()
    await waitMcp(() => !state.streaming)
    expect(wrote).toBe(1)
    setState("expandTools", true)
    frame = await setup.waitForFrame((f) => f.includes("✓ Đã cho phép lần này"))
    show(frame)
    expect(frame).toContain("● ghi_tam")
  } finally {
    setState("expandTools", false)
    runtime.registry.unregister("ghi_tam")
  }
}, 30_000)

test("/agents lists the subagent types by source; ctrl+r picks up a new file; enter shows the tools it resolves to", async () => {
  const dir = path.join(home, "agents")
  await mkdir(dir, { recursive: true })
  await writeFile(path.join(dir, "rieng-tui.md"), "---\nname: rieng-tui\ndescription: Loại riêng để thử\ntools: [current_time]\nmaxSteps: 3\n---\nCHỈ-DẪN-RIÊNG\n")
  await setup.mockInput.typeText("/agents")
  setup.mockInput.pressEnter()
  // Việc nạp agent lúc khởi động chạy đua với việc tạo rieng-tui.md ở trên: khi mở sẽ hiện
  // 17 hoặc 18. ctrl+r nạp lại một cách tất định (17 bản đóng gói + 1 file của người dùng).
  let frame = await setup.waitForFrame((f) => /Subagent · 1[78] loại/.test(f) && f.includes("Có sẵn"))
  setup.mockInput.pressKey("r", { ctrl: true })
  // NOTE: nhóm "Người dùng" giờ nằm ở trang 2 (18 mục, 10 dòng/trang),
  // nên không thể assert trong cùng khung hình với ghi chú — luồng rieng
  // bên dưới kiểm tra file của người dùng từ đầu đến cuối.
  frame = await setup.waitForFrame((f) => f.includes("Subagent · 18 loại") && f.includes("Đã nạp lại 18 loại"), { maxPasses: 60 })
  // Bộ chọn hiện 10 dòng mỗi trang nên tra-cuu nằm ở trang 2: sự có mặt của nó
  // được assert trên mô tả của spawn (danh sách đầy đủ, không phân trang).
  show(frame)
  expect(runtime.registry.get("spawn_subagent")!.description).toContain("- tra-cuu: a quick lookup")
  expect(runtime.registry.get("spawn_subagent")!.description).toContain("- rieng-tui: Loại riêng để thử\n")
  await setup.mockInput.typeText("rieng")
  setup.mockInput.pressEnter()
  frame = await setup.waitForFrame((f) => f.includes("Subagent · rieng-tui") && f.includes("Tool hiện có (1): current_time"), { maxPasses: 60 })
  show(frame)
  expect(frame).toContain("CHỈ-DẪN-RIÊNG")
  expect(frame).toContain("tối đa 3 bước")
  setup.mockInput.pressEscape()
  await setup.waitForFrame((f) => f.includes("Subagent · 18 loại"))
  setup.mockInput.pressEscape()
  await setup.waitFor(() => state.dialog === undefined)
})

test("background subagent: the answer ends at once; /tasks and the mode line show it running; when done its result is sent to the model on its own turn", async () => {
  let release!: () => void
  mock.childGate = new Promise((r) => (release = r))
  try {
    await setup.mockInput.typeText("SUBAGENT-NEN")
    setup.mockInput.pressEnter()
    await waitMcp(() => !state.streaming && state.history.some((m) => m.role === "tool" && JSON.stringify(m.content).includes("started in the background")))
    let frame = await setup.waitForFrame((f) => f.includes("1 subagent · 1 nền · ↓ quản lý") && f.includes("nghien-cuu (Nền FPT) · chạy nền"))
    show(frame)
    const id = Object.values(state.agents).find((a) => a.background && a.status !== "completed")!.id

    await setup.mockInput.typeText("/tasks")
    setup.mockInput.pressEnter()
    frame = await setup.waitForFrame((f) => f.includes("Subagent của phiên") && f.includes("Đang chạy") && f.includes(id))
    show(frame)
    setup.mockInput.pressEscape()
    await setup.waitFor(() => state.dialog === undefined)

    const before = state.history.length
    release()
    frame = await setup.waitForFrame((f) => f.includes("◆ Subagent nền nghien-cuu (Nền FPT) · xong"))
    await waitMcp(() => !state.streaming && state.history.length > before + 1)
    frame = await setup.waitForFrame((f) => !f.includes("1 subagent · 1 nền") && f.includes("HẾT-CÂU-TRẢ-LỜI"))
    show(frame)
    const notice = state.history.slice(before).find((m) => m.role === "user")
    expect(JSON.stringify(notice?.content)).toContain("<thong_bao_subagent>")
    expect(JSON.stringify(notice?.content)).toContain("BÁO-CÁO-CON")
    expect(frame).not.toContain("❯ <thong_bao_subagent>")
    expect(state.notices).toEqual([])

    // Như sau một lần resume: trong bộ nhớ không có gì, /tasks vẫn liệt kê nó từ .meta.json của nó.
    await runtime.subagents.flush()
    setState("agents", reconcile({}))
    await setup.mockInput.typeText("/tasks")
    setup.mockInput.pressEnter()
    frame = await setup.waitForFrame((f) => f.includes("Đã xong") && f.includes(id))
    show(frame)
    setup.mockInput.pressEnter()
    await setup.waitForFrame((f) => f.includes(`Subagent ${id}`) && f.includes("Từ phiên trước"))
    setup.mockInput.pressEscape()
    await setup.waitForFrame((f) => f.includes("Subagent của phiên"))
    setup.mockInput.pressEscape()
    await setup.waitFor(() => state.dialog === undefined)
  } finally {
    release?.()
    mock.childGate = undefined
    await waitMcp(() => !state.streaming)
  }
}, 30_000)

test("subagent panel: between two model steps the row shows the last tool, not 'Đang khởi động…'", async () => {
  let release!: () => void
  mock.childAfterTool = new Promise((r) => (release = r))
  try {
    await setup.mockInput.typeText("SUBAGENT-DOC")
    setup.mockInput.pressEnter()
    const frame = await setup.waitForFrame((f) => /nghien-cuu\s+Đọc FPT · current_time/.test(f))
    show(frame)
    expect(frame).not.toContain("Đang khởi động…")
  } finally {
    // Kể cả khi một assertion thất bại, để test tiếp theo không bắt đầu giữa turn.
    release()
    await waitMcp(() => !state.streaming)
    mock.childAfterTool = undefined
  }
}, 30_000)

test("subagent panel: ↓ at the end of the prompt selects a row; enter opens it in /tasks; x twice stops it; typing goes back", async () => {
  // Agent của các test trước vừa xong một lúc trước vẫn sẽ còn lưu lại trên panel.
  setState("agents", reconcile({}))
  let release!: () => void
  mock.childGate = new Promise((r) => (release = r))
  try {
    await setup.mockInput.typeText("SUBAGENT-SONG-SONG")
    setup.mockInput.pressEnter()
    await setup.waitForFrame((f) => /nghien-cuu\s+Định giá FPT/.test(f) && /nghien-cuu\s+Định giá CMG/.test(f))

    // Trong bản nháp hai dòng, ↓ trước hết chuyển xuống dòng hai: không vào panel.
    await setup.mockInput.typeText("dòng một\\")
    setup.mockInput.pressEnter()
    await setup.mockInput.typeText("dòng hai")
    setup.mockInput.pressArrow("up")
    setup.mockInput.pressArrow("down")
    await new Promise((r) => setTimeout(r, 50))
    expect(state.panelFocus).toBeUndefined()
    // Esc sẽ dừng turn đang chạy: làm trống bản nháp bằng Backspace.
    for (let i = 0; i < "dòng một\ndòng hai".length + 2; i++) setup.mockInput.pressBackspace()
    await setup.waitForFrame((f) => f.includes("đang trả lời… esc để dừng"))

    setup.mockInput.pressArrow("down")
    await setup.waitFor(() => state.panelFocus === 0)
    let frame = await setup.waitForFrame((f) => f.includes("↑↓ chọn · enter xem · x ×2 dừng · esc về ô nhập") && /❯ nghien-cuu\s+Định giá FPT/.test(f))
    show(frame)
    setup.mockInput.pressArrow("down")
    await setup.waitFor(() => state.panelFocus === 1)
    setup.mockInput.pressArrow("up")
    setup.mockInput.pressArrow("up")
    await setup.waitFor(() => state.panelFocus === undefined)

    // Enter: agent đó trong /tasks.
    setup.mockInput.pressArrow("down")
    await setup.waitFor(() => state.panelFocus === 0)
    const [first] = Object.values(state.agents).sort((a, b) => a.createdAt - b.createdAt)
    setup.mockInput.pressEnter()
    frame = await setup.waitForFrame((f) => f.includes(`Subagent ${first!.id}`) && f.includes("Định giá FPT"))
    // Esc: quay lại danh sách, rồi đóng (hai lần bấm trong một lần đọc sẽ thành một alt+escape).
    setup.mockInput.pressEscape()
    await setup.waitForFrame((f) => f.includes("Subagent của phiên"))
    setup.mockInput.pressEscape()
    await setup.waitFor(() => state.dialog === undefined)

    // Một lần x chỉ hỏi (một chữ gõ sau một lần ↓ lạc không được dừng gì); một phím khác
    // xen giữa sẽ hủy kích hoạt; x hai lần thì dừng nó.
    setup.mockInput.pressArrow("down")
    await setup.waitFor(() => state.panelFocus === 0)
    setup.mockInput.pressKey("x")
    await setup.waitFor(() => state.notification?.text.includes("Nhấn x lần nữa để dừng nghien-cuu (Định giá FPT)") === true)
    setup.mockInput.pressArrow("down")
    setup.mockInput.pressArrow("up")
    setup.mockInput.pressKey("x")
    await new Promise((r) => setTimeout(r, 50))
    expect(state.notification?.text).toContain("Nhấn x lần nữa")
    setup.mockInput.pressKey("x")
    await setup.waitFor(() => state.notification?.text.includes("Đã dừng subagent nghien-cuu (Định giá FPT)") === true)
    setup.mockInput.pressKey("a")
    await setup.waitFor(() => state.panelFocus === undefined)
    // Đúng một lần: panel chuyển chữ cái sang và textarea không được gõ lại chữ đó.
    expect(await settledPrompt()).toBe("a")
    // Model giả giữ agent con cho tới khi cổng mở; rồi việc dừng hiện ra.
    release()
    await waitMcp(() => state.agents[first!.id]?.status === "stopped")
  } finally {
    release()
    mock.childGate = undefined
    setState("panelFocus", undefined)
    await waitMcp(() => !state.streaming)
    for (let i = 0; i < 3; i++) setup.mockInput.pressBackspace()
  }
}, 30_000)

test("background subagent: /clear stops it and its result never reaches the new conversation", async () => {
  mock.childGate = new Promise(() => {})
  try {
    await setup.mockInput.typeText("SUBAGENT-NEN")
    setup.mockInput.pressEnter()
    await waitMcp(() => !state.streaming && Object.values(state.agents).some((a) => a.background && a.status !== "completed" && a.status !== "stopped"))
    const id = Object.values(state.agents).find((a) => a.background && (a.status === "running" || a.status === "queued"))!.id
    const old = currentSession().id
    await setup.mockInput.typeText("/clear")
    setup.mockInput.pressEnter()
    await waitMcp(() => runtime.subagents.get(id)?.status === "stopped")
    // /clear đã chuyển sang cuộc hội thoại mới (lần chạy của nó bị dừng trên đường ra): chỉ khi đó
    // các kiểm tra bên dưới mới có ý nghĩa. Khi CPU đầy tải, 50 ms sau lần dừng là không đủ.
    await until(() => currentSession().id !== old, 10_000, "/clear to start the new conversation")
    await new Promise((r) => setTimeout(r, 50))
    expect(state.notices).toEqual([])
    expect(state.lines.some((l) => l.kind === "agent-notice")).toBe(false)
    expect(state.streaming).toBe(false)
    // Lần chạy đã dừng của session cũ không xuất hiện lại trong session mới (/tasks, /context).
    expect(Object.keys(state.agents)).toHaveLength(0)
  } finally {
    mock.childGate = undefined
  }
}, 30_000)

test("/agents lists exactly the tools a subagent gets: never the main agent's own (session history)", async () => {
  const { resolvedTools } = await import("../src/tui/dialogs/agents")
  const { childRegistry } = await import("../src/core/subagents/manager")
  const def = { name: "tat-ca", description: "x", tools: undefined, disallowedTools: undefined }
  const listed = resolvedTools(runtime, def as never)
  expect(listed).not.toContain("session_list")
  expect(listed).not.toContain("session_get")
  const child = childRegistry(runtime.registry, { id: "ag-x", type: "tat-ca", description: "x" })
    .list()
    .map((t) => t.name)
    .filter((n) => n !== "tool_search")
  expect([...listed].sort()).toEqual([...child].sort())
})

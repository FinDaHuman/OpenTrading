import { beforeAll, expect, test } from "bun:test"
import { mkdir, rm, writeFile } from "node:fs/promises"
import { createEffect, createRoot } from "solid-js"
import { until } from "./helpers/tui"
import path from "node:path"
import { tuiApp, type TuiSetup } from "./helpers/tui-app"
import { activityVerb } from "../src/tui/activity"

// Một turn trên màn hình: dòng tool, retry, cổng dừng, markup của harness, streaming; tin cậy thư mục; chốt chặn vòng lặp.
// Tách từ tui.test.tsx (#348): file này khởi động app riêng trên một home mới (helpers/tui-app.tsx).
const app = await tuiApp({ connected: true })
const { home, cwd, runtime, mock, state, setState, LOADED_PREFIX, SOURCE_FAILED_PREFIX, setKey, currentSession, show, waitMcp, lastTurnAnswers, turnEnded } = app
let setup: TuiSetup
beforeAll(async () => {
  setup = app.setup
  // Một turn đầu, có tiêu đề, trước các test kiểm tra các dòng của một turn (trong tui.test.tsx các test trước đã
  // chat). Biên nhận của chính turn đầu có thể nói "chưa cập nhật được danh sách phiên" khi
  // tiêu đề được tạo đến đúng lúc dòng index của nó đang được ghi (một race riêng, #396).
  await setup.mockInput.typeText("Chào")
  setup.mockInput.pressEnter()
  await until(() => !state.streaming && state.lines.some((l) => l.kind === "assistant" && l.text.includes("HẾT-CÂU-TRẢ-LỜI")), 15_000, "the first turn")
  await until(() => currentSession().title !== "Chào" && !currentSession().hasPending, 15_000, "the first turn's title")
})

test("/profile creates INVESTOR.md from a template", async () => {
  await setup.mockInput.typeText("/profile")
  setup.mockInput.pressEnter()
  await setup.waitForFrame((f) => f.includes("Đã tạo hồ sơ nhà đầu tư mẫu"))
  expect(await Bun.file(path.join(home, "INVESTOR.md")).text()).toContain("# Hồ sơ nhà đầu tư")
})

test("/context shows each prompt layer with its token estimate", async () => {
  await setup.mockInput.typeText("/context")
  setup.mockInput.pressEnter()
  // Tổng quan trước: dòng model và cửa sổ; → hiện các khối theo thứ tự gửi.
  const overview = await setup.waitForFrame((f) => f.includes("Lượt tới gồm"))
  expect(overview).toContain("hạng B")
  setup.mockInput.pressArrow("right")
  const frame = await setup.waitForFrame((f) => f.includes("Danh tính & bất biến") && f.includes("Danh sách skill"))
  // INVESTOR.md vẫn là template nguyên vẹn mà /profile đã ghi: ví dụ của nó là comment, không có gì được gửi.
  expect(frame).not.toContain("Hồ sơ nhà đầu tư")
  show(frame)
  setup.mockInput.pressEscape()
  await setup.waitFor(() => state.dialog === undefined)
})

test("/context shows the investor profile layer once INVESTOR.md has real content", async () => {
  const file = path.join(home, "INVESTOR.md")
  const template = await Bun.file(file).text()
  try {
    await Bun.write(file, "# Hồ sơ nhà đầu tư\n\nKhẩu vị rủi ro: thấp. Chỉ mua cổ phiếu ngân hàng, giữ trên 1 năm.\n")
    await setup.mockInput.typeText("/context")
    setup.mockInput.pressEnter()
    await setup.waitForFrame((f) => f.includes("Lượt tới gồm"))
    setup.mockInput.pressArrow("right")
    const frame = await setup.waitForFrame((f) => f.includes("Danh tính & bất biến") && f.includes("Hồ sơ nhà đầu tư"))
    expect(frame).toContain("Hồ sơ nhà đầu tư")
    setup.mockInput.pressEscape()
    await setup.waitFor(() => state.dialog === undefined)
  } finally {
    await Bun.write(file, template)
  }
})

test("a retried request waits on the working row (with its deadline) and leaves nothing in the transcript", async () => {
  await setKey("nvidia", "nvapi-good-key")
  mock.overloaded = 2
  // Mọi lần retry mà dòng đang chạy thấy, theo thứ tự.
  const seen: { attempt: number; until: number; label: string }[] = []
  const stop = createRoot((dispose) => {
    createEffect(() => {
      const retry = state.activity?.retry
      if (retry) seen.push({ attempt: retry.attempt, until: retry.until, label: retry.label })
    })
    return dispose
  })
  try {
    const before = state.lines.length
    await setup.mockInput.typeText("QUÁ-TẢI thử")
    setup.mockInput.pressEnter()
    await setup.waitFor(() => state.lines.slice(before).some((l) => l.kind === "user" && l.text === "QUÁ-TẢI thử"))
    await setup.waitFor(() => !state.streaming)
    const turn = state.lines.slice(before)
    expect(turn.some((l) => l.kind === "assistant" && l.text.includes("HẾT-CÂU-TRẢ-LỜI"))).toBe(true)
    expect(turn.filter((l) => "text" in l && /thử lại|lỗi tạm thời/.test(l.text))).toEqual([])
    expect(seen.map((r) => r.attempt)).toEqual([1, 2])
    expect(seen[0]!.label).toBe("provider lỗi tạm thời (503)")
    // OPENTRADING_RETRY_SCALE=0: hạn chót là thời gian chờ thực (bằng không), không phải độ trễ danh nghĩa.
    expect(seen[0]!.until).toBeLessThanOrEqual(Date.now())
    expect(state.activity).toBeUndefined()
  } finally {
    stop()
  }
})

test("a real retry wait counts down on the working row above the prompt, then is gone", async () => {
  await setKey("nvidia", "nvapi-good-key")
  const saved = process.env.OPENTRADING_RETRY_SCALE
  // Lần backoff đầu (2–2.5 s) thực sự chờ một nửa số đó: đủ lâu để thấy dòng.
  process.env.OPENTRADING_RETRY_SCALE = "0.5"
  mock.overloaded = 1
  try {
    await setup.mockInput.typeText("QUÁ-TẢI đếm ngược")
    setup.mockInput.pressEnter()
    let frame = ""
    for (let i = 0; i < 100 && !frame.includes("thử lại sau"); i++) {
      await new Promise((r) => setTimeout(r, 20))
      await setup.renderOnce()
      frame = setup.captureCharFrame()
    }
    show(frame)
    expect(frame).toMatch(/△ Provider lỗi tạm thời \(503\) · thử lại sau [12]s \(lần 1\/4\) · esc dừng/)
    const rows = frame.split("\n")
    expect(rows.findIndex((r) => r.includes("thử lại sau"))).toBeLessThan(rows.findIndex((r) => r.includes("› ")))
    await waitMcp(() => !state.streaming)
    const answered = state.lines.findIndex((l) => l.kind === "user" && l.text === "QUÁ-TẢI đếm ngược")
    expect(state.lines.slice(answered).some((l) => l.kind === "assistant" && l.text.includes("HẾT-CÂU-TRẢ-LỜI"))).toBe(true)
    frame = await setup.waitForFrame((f) => f.includes("QUÁ-TẢI đếm ngược") && !f.includes("đang trả lời…"))
    expect(frame).not.toContain("thử lại sau")
    expect(frame).not.toContain("lỗi tạm thời")
  } finally {
    if (saved === undefined) delete process.env.OPENTRADING_RETRY_SCALE
    else process.env.OPENTRADING_RETRY_SCALE = saved
    mock.overloaded = 0
  }
})

test("a tool call renders as a ● row with its result under ⎿, then the answer; the working row names the tool while it runs", async () => {
  await setKey("nvidia", "nvapi-good-key")
  // Những gì dòng đang chạy hiển thị, mỗi thay đổi một lần (demo 14/12: có lúc nó hiện "Đang đọc BCTC" suốt một phân tích kỹ thuật).
  const seen: string[] = []
  const stop = createRoot((dispose) => {
    createEffect(() => {
      const a = state.activity
      const verb = a && activityVerb(a)
      if (verb && seen.at(-1) !== verb) seen.push(verb)
    })
    return dispose
  })
  await setup.mockInput.typeText("MẤY-GIỜ rồi?")
  setup.mockInput.pressEnter()
  const frame = await setup.waitForFrame((f) => f.includes("HẾT-CÂU-TRẢ-LỜI") && f.includes("● current_time()"))
  // Phong cách Claude Code: ❯ cho người dùng, ● cho câu trả lời và lời gọi, ⎿ cho kết quả.
  expect(frame).toContain("  ⎿  ")
  expect(frame).toContain("❯ MẤY-GIỜ rồi?")
  expect(frame).not.toContain("◆ OpenTrading")
  expect(frame).toContain("Vietnam time")
  show(frame)
  await setup.waitFor(() => !state.streaming)
  stop()
  const roles = state.history.map((m) => m.role)
  expect(roles.slice(-4)).toEqual(["user", "assistant", "tool", "assistant"])
  const called = seen.indexOf("Đang gọi current_time")
  expect(called).toBeGreaterThanOrEqual(0)
  // Khi tool kết thúc, tên nó bị gỡ khỏi dòng; câu trả lời sau đó nói rằng nó đang được viết.
  expect(seen.slice(called + 1)).toContain("Đang viết câu trả lời")
  expect(seen.at(-1)).not.toStartWith("Đang gọi")
})

test("a promise the stop gate sends back leaves the screen: the notice stays, the answer shows once (13/11 m3)", async () => {
  const prompt = "HỨA-GIỜ bây giờ?"
  await setup.mockInput.typeText(prompt)
  setup.mockInput.pressEnter()
  const frame = await turnEnded(prompt)
  show(frame)
  expect(frame).not.toContain("Mình sẽ lấy giờ hiện tại")
  expect(frame).toContain("Model nói sẽ lấy thêm dữ liệu")
  expect(frame).toContain("● current_time()")
  // Màn hình chứa những gì một session được mở lại hiển thị.
  const { shown, stored } = lastTurnAnswers(prompt)
  expect(shown).toEqual(stored)
  expect(shown).toHaveLength(1)
})

test("an answer cut by a dropped connection leaves the screen; the turn goes on and the answer shows once", async () => {
  const prompt = "ĐỨT-GIỮA mấy giờ?"
  await setup.mockInput.typeText(prompt)
  setup.mockInput.pressEnter()
  const frame = await turnEnded(prompt)
  show(frame)
  expect(frame).not.toContain("CÂU-BỊ-CẮT")
  expect(frame).toContain("CÂU-ĐẦY-ĐỦ")
  expect(frame).not.toContain("Lỗi 200")
  const { shown, stored } = lastTurnAnswers(prompt)
  expect(shown).toEqual(stored)
  expect(shown).toHaveLength(1)
})

test("an answer cut on the turn's first request leaves the screen; the prompt above it stays", async () => {
  const prompt = "ĐỨT-ĐẦU chào"
  await setup.mockInput.typeText(prompt)
  setup.mockInput.pressEnter()
  const frame = await turnEnded(prompt)
  show(frame)
  expect(frame).not.toContain("ĐẦU-BỊ-CẮT")
  expect(frame).toContain(`❯ ${prompt}`)
  const { shown, stored } = lastTurnAnswers(prompt)
  expect(shown).toEqual(stored)
  expect(shown).toHaveLength(1)
})

test("a preamble beside a tool call, then an empty step: the preamble leaves the screen as it leaves history", async () => {
  const prompt = "DẠO-ĐẦU mấy giờ?"
  await setup.mockInput.typeText(prompt)
  setup.mockInput.pressEnter()
  const frame = await turnEnded(prompt)
  show(frame)
  // Lịch sử đã bỏ phần mở đầu cùng bước rỗng (dropFinalText); trước đây màn hình vẫn giữ nó.
  expect(frame).not.toContain("LỜI-DẠO-ĐẦU")
  expect(frame).toContain("● current_time()")
  const { shown, stored } = lastTurnAnswers(prompt)
  expect(stored.join(" ")).not.toContain("LỜI-DẠO-ĐẦU")
  expect(shown).toEqual(stored)
})

test("a draft beside a closing todo_write is taken off the screen; its todo row stays", async () => {
  const prompt = "NHÁP-TODO phân tích FPT"
  await setup.mockInput.typeText(prompt)
  setup.mockInput.pressEnter()
  const frame = await turnEnded(prompt)
  show(frame)
  expect(frame).not.toContain("Kết quả đã lấy")
  expect(frame).toContain("bản nháp")
  const from = state.lines.findLastIndex((l) => l.kind === "user" && l.text === prompt)
  expect(state.lines.slice(from).some((l) => l.kind === "tool" && l.callId === "call_draft_todo")).toBe(true)
  const { shown, stored } = lastTurnAnswers(prompt)
  expect(shown).toEqual(stored)
})

test("ctrl+o wraps a long error line instead of cutting it with …", async () => {
  const long = "Lỗi máy chủ MCP: " + "kết nối bị đóng giữa chừng ".repeat(8) + "ĐUÔI-LỖI-CUỐI"
  const before = state.lines.length
  setState("lines", (lines) => [...lines, { kind: "tool", callId: "c-wrap", name: "demo", label: "demo_loi()", status: "error", output: `${long}\ndòng hai` }])
  try {
    let frame = await setup.waitForFrame((f) => f.includes("● demo_loi()") && f.includes("dòng hai"))
    // Thu gọn: mỗi dòng một hàng, cắt theo chiều rộng.
    expect(frame).not.toContain("ĐUÔI-LỖI-CUỐI")
    setState("expandTools", true)
    frame = await setup.waitForFrame((f) => f.includes("ĐUÔI-LỖI-CUỐI"))
    show(frame)
    // Các hàng tiếp nối treo dưới phần văn bản, không phải dưới ⎿.
    const rows = frame.split("\n")
    const head = rows.findIndex((r) => r.includes("⎿  Lỗi máy chủ MCP"))
    expect(head).toBeGreaterThanOrEqual(0)
    // Cột 0–1 có thể chứa nền động; so sánh từ phần gutter trở đi.
    const col = rows[head]!.indexOf("Lỗi máy chủ")
    const next = rows[head + 1]!
    expect(next.slice(2, col).trim()).toBe("")
    expect(next[col]).not.toBe(" ")
  } finally {
    setState("expandTools", false)
    setState("lines", (lines) => lines.slice(0, before))
  }
})

test("ctrl+o shows a tool row's whole label, wrapped under itself; collapsed it ends in …", async () => {
  const label = `opentrading · financial_statements(${JSON.stringify({ symbol: "FPT", period: "quarter", statement: "all", periods: 8, extra: "a".repeat(60), tail: "ĐUÔI-NHÃN" })})`
  const before = state.lines.length
  setState("lines", (lines) => [...lines, { kind: "tool", callId: "c-label", name: "financial_statements", label, status: "ok", output: "kết quả", durationMs: 5900 }])
  try {
    let frame = await setup.waitForFrame((f) => f.includes("● opentrading · financial_statements(") && f.includes("kết quả"))
    expect(frame).not.toContain("ĐUÔI-NHÃN")
    expect(frame.split("\n").find((r) => r.includes("financial_statements("))).toContain("…")
    setState("expandTools", true)
    frame = await setup.waitForFrame((f) => f.includes("ĐUÔI-NHÃN"))
    show(frame)
    const rows = frame.split("\n")
    const head = rows.findIndex((r) => r.includes("● opentrading · financial_statements("))
    expect(head).toBeGreaterThanOrEqual(0)
    // Các hàng sau hàng đầu treo dưới nhãn, qua khỏi dấu chấm; thời lượng kết thúc nhãn.
    const col = rows[head]!.indexOf("opentrading")
    const next = rows[head + 1]!
    expect(next.slice(2, col).trim()).toBe("")
    expect(next[col]).not.toBe(" ")
    const tail = rows.findIndex((r) => r.includes("ĐUÔI-NHÃN"))
    expect(rows[tail]).toContain("· 5.9s")
    expect(rows[tail + 1]).toContain("⎿  kết quả")
  } finally {
    setState("expandTools", false)
    setState("lines", (lines) => lines.slice(0, before))
  }
})

test("ctrl+o wraps a label token wider than the row (a URL with no break) and shows its end", async () => {
  const label = `web_fetch https://example.com/?q=${"abcdefghij".repeat(25)}CUỐI-URL`
  const before = state.lines.length
  setState("lines", (lines) => [...lines, { kind: "tool", callId: "c-url", name: "web_fetch", label, status: "ok", output: "trang", durationMs: 1200 }])
  try {
    await setup.waitForFrame((f) => f.includes("● web_fetch https://example.com/"))
    setState("expandTools", true)
    const frame = await setup.waitForFrame((f) => f.includes("CUỐI-URL"))
    show(frame)
    expect(frame).toContain("· 1.2s")
  } finally {
    setState("expandTools", false)
    setState("lines", (lines) => lines.slice(0, before))
  }
})

test("a deferred tool loaded by its first call reads as a grey note, wrapped, not a red error", async () => {
  const output = `${LOADED_PREFIX}mcp__opentrading__market_movers\nTool mcp__opentrading__market_movers chưa có trong bước này nên chưa chạy; đã nạp xong — gọi lại đúng lệnh với tên mcp__opentrading__market_movers. CUỐI-CÂU`
  const before = state.lines.length
  setState("lines", (lines) => [...lines, { kind: "tool", callId: "c-loaded", name: "market_movers", label: "market_movers()", status: "error", output }])
  try {
    const frame = await setup.waitForFrame((f) => f.includes("● market_movers()") && f.includes("CUỐI-CÂU"))
    show(frame)
  } finally {
    setState("lines", (lines) => lines.slice(0, before))
  }
})

test("a session saved before the English runtime text (20/11/2026) still shows its blocks, refusals and loaded tools as such", async () => {
  // Các đoạn văn bản đúng như denial.ts và bộ nạp tool đã viết bằng tiếng Việt.
  const blocked = "Auto mode chặn shell [Git phá huỷ]: Xoá nhánh remote khi người dùng chưa nêu tên NHÁNH-CŨ.\n\nĐừng làm đúng việc này bằng tool hay lệnh khác (write_file, edit_file, tool MCP, subagent, script, lệnh viết lại): HƯỚNG-DẪN-CŨ."
  const refused =
    "Người dùng từ chối chạy tool này (auto mode đã chặn [Gửi dữ liệu ra ngoài]: Gửi file ra HOST-CŨ). Lời nhắn của người dùng: SAU\n\nĐừng làm đúng việc này bằng tool hay lệnh khác."
  const loaded = "Đã nạp tool: mcp__opentrading__market_movers\nTool mcp__opentrading__market_movers chưa có trong bước này nên chưa chạy. NẠP-CŨ"
  const before = state.lines.length
  setState("lines", (lines) => [
    ...lines,
    { kind: "tool", callId: "c-old-block", name: "shell", label: "shell git push origin --delete x", status: "error", output: blocked },
    { kind: "tool", callId: "c-old-refused", name: "mcp__x__create", label: "x · create", status: "error", output: refused },
    { kind: "tool", callId: "c-old-loaded", name: "market_movers", label: "market_movers()", status: "error", output: loaded },
  ])
  try {
    const frame = await setup.waitForFrame((f) => f.includes("NHÁNH-CŨ") && f.includes("HOST-CŨ") && f.includes("NẠP-CŨ"))
    show(frame)
    expect(frame).toContain("✘ Auto mode chặn shell [Git phá huỷ]")
    expect(frame).toContain("/permissions để cho thử lại")
    expect(frame).toContain('✘ Đã từ chối (auto mode đã chặn [Gửi dữ liệu ra ngoài]: Gửi file ra HOST-CŨ) — "SAU"')
    // Tool hoãn nạp mà lời gọi đầu tiên của nó đã nạp: ghi chú xám một dòng, không phải dòng của bộ nạp.
    expect(frame).not.toContain("Đã nạp tool:")
    // Thu gọn như một session mới: hướng dẫn cũ cho model nằm ngoài tầm nhìn.
    expect(frame).not.toContain("HƯỚNG-DẪN-CŨ")
  } finally {
    setState("lines", (lines) => lines.slice(0, before))
  }
})

test("a source that failed shows its notice, not the envelope, and no green dot", async () => {
  const notice = `${SOURCE_FAILED_PREFIX} vn_fundamentals: nguồn quá thời gian. Có thể thử lại một lần ở bước sau. CUỐI-CÂU`
  const output = `${notice}\n{"availability":"unavailable","ENVELOPE":1}`
  const before = state.lines.length
  setState("lines", (lines) => [...lines, { kind: "tool", callId: "c-source", name: "vn_fundamentals", label: "vn_fundamentals()", status: "ok", output }])
  try {
    const frame = await setup.waitForFrame((f) => f.includes("● vn_fundamentals()") && f.includes("CUỐI-CÂU"))
    expect(frame).not.toContain("ENVELOPE")
  } finally {
    setState("lines", (lines) => lines.slice(0, before))
  }
})

test("an auto-mode block reads as one line with its rule and reason; ctrl+o shows what the model was told", async () => {
  const { blockedMessage, deniedMessage } = await import("../src/core/permission")
  const blocked = blockedMessage("shell", { label: "Git phá huỷ", reason: "Xoá nhánh remote khi người dùng chưa nêu tên NHÁNH-X" })
  const refused = deniedMessage({ reason: "user", auto: { label: "Gửi dữ liệu ra ngoài", reason: "Gửi file ra HOST-LẠ" } }, { tool: "mcp__x__create" })
  const before = state.lines.length
  setState("lines", (lines) => [
    ...lines,
    { kind: "tool", callId: "c-block", name: "shell", label: "shell git push origin --delete x", status: "error", output: blocked },
    { kind: "tool", callId: "c-refused", name: "mcp__x__create", label: "x · create", status: "error", output: refused },
  ])
  try {
    let frame = await setup.waitForFrame((f) => f.includes("NHÁNH-X") && f.includes("HOST-LẠ"))
    show(frame)
    expect(frame).toContain("✘ Auto mode blocked shell [Git phá huỷ]")
    expect(frame).toContain("/permissions để cho thử lại")
    expect(frame).toContain("✘ Đã từ chối (auto mode had blocked it [Gửi dữ liệu ra ngoài]")
    // Hướng dẫn cho model nằm ngoài view thu gọn.
    expect(frame).not.toContain("Do not do this same thing")
    setState("expandTools", true)
    frame = await setup.waitForFrame((f) => f.includes("Do not do this same thing"))
    show(frame)
  } finally {
    setState("expandTools", false)
    setState("lines", (lines) => lines.slice(0, before))
  }
})

test("a new auto-mode block raises one toast; a block handed to the user, or a count change, does not", async () => {
  const { watchAutoBlocks, AUTO_BLOCK_KEY } = await import("../src/tui/auto-notice")
  const listeners = new Set<() => void>()
  const auto = {
    recent: [] as { tool: string }[],
    consecutive: 0,
    total: 0,
    onChange: (l: () => void) => (listeners.add(l), () => listeners.delete(l)),
  }
  const seen: { key: string; text: string }[] = []
  const off = watchAutoBlocks(auto as never, (n) => seen.push(n))
  const fire = () => listeners.forEach((l) => l())
  fire() // chỉ bộ đếm request
  auto.recent.unshift({ tool: "shell" })
  auto.consecutive = 1
  fire()
  fire() // lại cùng khối đó (ví dụ một thông báo tạm dừng)
  auto.recent.unshift({ tool: "write_file" })
  auto.consecutive = 3 // đã chạm giới hạn: hộp thoại phê duyệt nói điều đó
  fire()
  off()
  expect(seen).toEqual([expect.objectContaining({ key: AUTO_BLOCK_KEY, text: "shell bị auto mode chặn · /permissions" })])
})

test("the context size follows each step's usage while a turn is still running", async () => {
  await setKey("nvidia", "nvapi-good-key")
  let release = () => {}
  mock.usageGate = new Promise<void>((resolve) => (release = resolve))
  try {
    await setup.mockInput.typeText("ĐẾM-TOKEN đi")
    setup.mockInput.pressEnter()
    // Bước tool báo 50000 vào + 10 ra; câu trả lời vẫn đang bị giữ.
    await setup.waitFor(() => state.contextTokens === 50_010)
    expect(state.streaming).toBe(true)
  } finally {
    release()
    mock.usageGate = undefined
  }
  await setup.waitFor(() => !state.streaming)
})

test("harness markup a model writes never shows, not even half a tag while it streams (13/11)", async () => {
  await setKey("nvidia", "nvapi-good-key")
  // Mọi đoạn văn bản dòng câu trả lời đã chứa trong lúc nó stream.
  const seen = new Set<string>()
  const stop = createRoot((dispose) => {
    createEffect(() => {
      const last = state.lines.at(-1)
      if (last?.kind === "assistant") seen.add(last.text)
    })
    return dispose
  })
  const before = state.lines.length
  try {
    await setup.mockInput.typeText("MARKUP-GIẢ nhé")
    setup.mockInput.pressEnter()
    await waitMcp(() => !state.streaming && state.lines.slice(before).some((l) => l.kind === "assistant" && l.text.includes("HPG-ĐÃ-XONG")))
  } finally {
    stop()
  }
  const frame = await setup.waitForFrame((f) => f.includes("HPG-ĐÃ-XONG"))
  show(frame)
  for (const text of [...seen, frame]) {
    expect(text).not.toContain("BÍ-MẬT-NHẮC-VIỆC")
    expect(text).not.toContain("todo_write")
    expect(text).not.toMatch(/<\/?nhac_n/)
  }
  expect(frame).toContain("Mở đầu.")
  const answer = state.lines.findLast((l) => l.kind === "assistant")
  expect(answer?.kind === "assistant" && answer.text).toBe("Mở đầu.\nHPG-ĐÃ-XONG, xem `<bat_bien>` trong code.")
  expect(JSON.stringify(state.history.at(-1))).not.toContain("BÍ-MẬT")
})

// Regression: mỗi token là một lần ghi store riêng, nên câu trả lời bị bố trí lại theo từng token.
test("streamed text reaches the transcript in batches, whole and in order", async () => {
  await setKey("nvidia", "nvapi-good-key")
  const seen = new Set<string>()
  const stop = createRoot((dispose) => {
    createEffect(() => {
      const last = state.lines.at(-1)
      if (last?.kind === "assistant") seen.add(last.text)
    })
    return dispose
  })
  const before = state.lines.length
  try {
    await setup.mockInput.typeText("NHIỀU-MẨU nhé")
    setup.mockInput.pressEnter()
    await waitMcp(() => !state.streaming && state.lines.slice(before).some((l) => l.kind === "assistant" && l.text.includes("HẾT-CÂU-TRẢ-LỜI")))
  } finally {
    stop()
  }
  const answer = state.lines.findLast((l) => l.kind === "assistant")
  expect(answer?.kind === "assistant" && answer.text).toBe(Array.from({ length: 60 }, (_, i) => `m${i} `).join("") + "HẾT-CÂU-TRẢ-LỜI")
  // 61 delta, chỉ một ít lần ghi.
  expect(seen.size).toBeLessThan(10)
})

test("a folder with its own skills/agents asks for trust first; skip leaves them out, trust loads them", async () => {
  const { projectExtras } = await import("../src/core/folder-trust")
  const { reloadAgents } = await import("../src/tui/dialogs/agents")
  const own = path.join(cwd, ".opentrading")
  await mkdir(path.join(own, "skills", "ky-nang-thu-muc"), { recursive: true })
  await writeFile(path.join(own, "skills", "ky-nang-thu-muc", "SKILL.md"), "---\nname: ky-nang-thu-muc\ndescription: Skill của thư mục\n---\nThân\n")
  await mkdir(path.join(own, "agents"), { recursive: true })
  await writeFile(path.join(own, "agents", "agent-thu-muc.md"), "---\nname: agent-thu-muc\ndescription: Agent của thư mục\n---\nChỉ dẫn.\n")
  const saved = { skills: state.skills, skillProblems: state.skillProblems }
  try {
    const extras = (await projectExtras(cwd))!
    expect(extras).toMatchObject({ skills: 1, agents: 1 })
    // Những gì phần khởi động làm cho một thư mục không được tin cậy (app được mount một lần cho cả file).
    setState({ projectAllowed: false, folderTrust: extras })
    // Dấu cách được gộp: đường dẫn thư mục đứng đầu dòng đó, và một đường dẫn dài sẽ đẩy "1 skill, 1 agent" xuống dòng.
    let frame = await setup.waitForFrame((f) => f.includes("Thư mục này có skill/agent riêng") && f.replace(/\s+/g, " ").includes("1 skill, 1 agent"))
    show(frame)
    expect(frame).toContain("Tin cậy và nạp")
    expect(frame).not.toContain("Hỏi về thị trường") // prompt chờ

    // Bỏ qua: không có gì của thư mục được nạp, /skills nói lý do; nạp lại agent vẫn loại chúng ra.
    setup.mockInput.pressEscape()
    await setup.waitFor(() => state.folderTrust === undefined && state.projectSkipped !== undefined)
    await reloadAgents(runtime)
    expect(state.agentDefs.some((a) => a.name === "agent-thu-muc")).toBe(false)
    expect(state.skills.some((s) => s.name === "ky-nang-thu-muc")).toBe(false)
    await setup.mockInput.typeText("/skills")
    setup.mockInput.pressEnter()
    frame = await setup.waitForFrame((f) => f.includes("1 skill của thư mục (.opentrading/skills) chưa nạp"))
    setup.mockInput.pressEscape()
    await setup.waitFor(() => state.dialog === undefined)

    // Tin cậy: được lưu cho lần sau, cả hai được nạp cùng lúc.
    setState({ folderTrust: extras })
    await setup.waitForFrame((f) => f.includes("Thư mục này có skill/agent riêng"))
    setup.mockInput.pressEnter()
    await setup.waitFor(() => state.skills.some((s) => s.name === "ky-nang-thu-muc" && s.source === "project"))
    await setup.waitFor(() => state.agentDefs.some((a) => a.name === "agent-thu-muc"))
    expect(state.projectAllowed).toBe(true)
    expect(state.projectSkipped).toBeUndefined()
    const { FolderTrust } = await import("../src/core/folder-trust")
    expect(await new FolderTrust().isTrusted(cwd)).toBe(true)
  } finally {
    await rm(own, { recursive: true, force: true })
    setState({ ...saved, folderTrust: undefined, projectAllowed: true, projectSkipped: undefined })
    await reloadAgents(runtime)
  }
})

// Cuối cùng: transcript của nó (dòng tool + câu trả lời có sẵn) sẽ thỏa mãn các lần chờ khung hình của các test sau.
test("the third identical call asks before it runs; esc stops the loop and the turn answers", async () => {
  await setKey("nvidia", "nvapi-good-key")
  const before = state.lines.length
  await setup.mockInput.typeText("LẶP-LẠI giờ")
  setup.mockInput.pressEnter()
  const frame = await setup.waitForFrame((f) => f.includes("cùng tham số 3 lần liên tiếp"))
  show(frame)
  expect(frame).toContain("Cho phép chạy?")
  setup.mockInput.pressEscape()
  await setup.waitFor(() => !state.streaming)
  const turn = state.lines.slice(before)
  const rows = turn.filter((l) => l.kind === "tool")
  expect(rows).toHaveLength(3)
  expect(rows.map((l) => l.kind === "tool" && l.status)).toEqual(["ok", "ok", "error"])
  expect(turn.some((l) => l.kind === "assistant" && l.text.includes("HẾT-CÂU-TRẢ-LỜI"))).toBe(true)
})

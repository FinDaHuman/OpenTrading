import { afterAll, afterEach, beforeAll, expect, test } from "bun:test"
import { mkdtemp, readFile, rm, writeFile } from "node:fs/promises"
import os from "node:os"
import path from "node:path"
import { testRender } from "@opentui/solid"
import { renderedFrame, until } from "./helpers/tui"

// Preferences và config được ghi vào một thư mục home tạm, không bao giờ vào ~/.opentrading.
const home = await mkdtemp(path.join(os.tmpdir(), "ot-model-picker-"))
const savedHome = process.env.OPENTRADING_HOME
process.env.OPENTRADING_HOME = home

const { loadModelPrefs, MAX_RECENT, modelPrefsFile, toggleFavorite, withRecent } = await import("../src/core/model-prefs")
const { ModelDialog, modelPrefsSaved } = await import("../src/tui/dialogs/model")
const { resetNotifications } = await import("../src/tui/notify")
const { onCatalogChange } = await import("../src/core/catalog")
const { setState, state } = await import("../src/tui/state")

const model = (id: string, name: string, context = 1_000_000) => ({ id, name, limit: { context, output: 8000 } })
const catalog = {
  google: {
    id: "google",
    name: "Google",
    env: [],
    npm: "@ai-sdk/google",
    models: {
      "gemini-3.5-flash-lite": model("gemini-3.5-flash-lite", "Gemini 3.5 Flash Lite"),
      "gemini-3.1-pro": model("gemini-3.1-pro", "Gemini 3.1 Pro"),
    },
  },
  groq: { id: "groq", name: "Groq", env: [], npm: "@ai-sdk/groq", models: { "llama-4": model("llama-4", "Llama 4", 131_072) } },
  anthropic: { id: "anthropic", name: "Anthropic", env: [], npm: "@ai-sdk/anthropic", models: { "claude-sonnet-5-5": model("claude-sonnet-5-5", "Claude Sonnet 5.5") } },
}

// /model cập nhật catalog khi nó mở và khi nhấn ctrl+r: models.dev được giả lập ở đây.
const realFetch = globalThis.fetch
let served: object | Error = catalog
let catalogFetches = 0

let setup: Awaited<ReturnType<typeof testRender>> | undefined
beforeAll(() => {
  setState({ catalog: catalog as never, connected: ["google", "groq"] })
  globalThis.fetch = (async () => {
    catalogFetches++
    if (served instanceof Error) throw served
    return Response.json(served)
  }) as unknown as typeof fetch
})
afterEach(async () => {
  setup?.renderer.destroy()
  setup = undefined
  // Một thao tác ghi còn đang dở sẽ thất bại khi thư mục home tạm đã mất, và cảnh báo của nó
  // sẽ rơi vào phần thông báo của file test kế tiếp.
  await modelPrefsSaved()
  // Mỗi test bắt đầu từ prefs mà nó truyền cho open(): một test chạy sau test đã lưu một model gần đây đã đọc
  // lại model đó từ model.json (thấy được với --randomize, seed 101).
  await rm(modelPrefsFile(), { force: true })
  resetNotifications()
  setState({ dialog: undefined, modelPrefs: { favorite: [], recent: [] }, provider: undefined, model: undefined, effort: undefined, effortSettings: {}, askEffort: true })
})
afterAll(async () => {
  globalThis.fetch = realFetch
  setState({ catalog: {}, connected: [] })
  if (savedHome === undefined) delete process.env.OPENTRADING_HOME
  else process.env.OPENTRADING_HOME = savedHome
  await rm(home, { recursive: true, force: true })
})

async function open(prefs = { favorite: [] as { provider: string; model: string }[], recent: [] as { provider: string; model: string }[] }) {
  setState({ provider: "google", model: "gemini-3.5-flash-lite", modelPrefs: prefs, dialog: "model" })
  setup = await testRender(() => <ModelDialog />, { width: 100, height: 40 })
  return frameWith("Chọn model")
}
const frameWith = (text: string) => renderedFrame(setup!, text)
const rows = (f: string) => f.split("\n").map((r) => r.trimEnd())
const selected = (f: string) => rows(f).find((r) => r.includes("❯ ")) ?? ""

test("groups: ★ favourites, recent (without the favourites), then each provider, the current one first", async () => {
  const f = await open({
    favorite: [{ provider: "groq", model: "llama-4" }],
    recent: [
      { provider: "groq", model: "llama-4" },
      { provider: "google", model: "gemini-3.1-pro" },
    ],
  })
  if (process.env.SHOW_FRAME) console.log(f)
  const order = ["★ Yêu thích", "Llama 4", "Gần đây", "Gemini 3.1 Pro", "Google", "Gemini 3.1 Pro", "Gemini 3.5 Flash Lite", "Groq", "Khác"]
  let at = -1
  const lines = rows(f)
  for (const text of order) {
    const next = lines.findIndex((r, i) => i > at && r.includes(text))
    expect({ text, found: next > at }).toEqual({ text, found: true })
    at = next
  }
  // Model hiện tại là ●, một model yêu thích dưới provider của nó là ★; các dòng phím tắt ghi tên provider.
  expect(f).toMatch(/● Gemini 3\.5 Flash Lite\s+Google · 1M/)
  expect(f).toMatch(/★ Llama 4\s+Groq · 131k/)
  expect(f).toMatch(/Llama 4\s+Groq · 131k/)
})

test("ctrl+f stars the highlighted model and keeps the highlight on it; it is saved to model.json", async () => {
  await open()
  // Xuống tới "Gemini 3.1 Pro" dưới Google (mục đầu tiên là Gemini 3.1 Pro: sắp xếp theo tên).
  let f = await frameWith("Gemini 3.1 Pro")
  expect(selected(f)).toContain("Gemini 3.1 Pro")
  setup!.mockInput.pressKey("f", { ctrl: true })
  f = await frameWith("★ Yêu thích")
  // Dòng không di chuyển đi đâu: vẫn là dòng Google, giờ đã gắn sao; model yêu thích cũng nằm ở trên cùng.
  expect(selected(f)).toMatch(/❯ ★ Gemini 3\.1 Pro/)
  expect(state.modelPrefs.favorite).toEqual([{ provider: "google", model: "gemini-3.1-pro" }])
  await until(async () => (await loadModelPrefs()).favorite.some((f) => f.model === "gemini-3.1-pro"), 5_000, "the favourite in model.json")
  expect(await loadModelPrefs()).toEqual({ favorite: [{ provider: "google", model: "gemini-3.1-pro" }], recent: [] })
  expect(state.notification?.text).toContain("Đã thêm gemini-3.1-pro vào yêu thích")
  // Bộ lọc không thay đổi: ở đây ctrl+f không phải là phím tiến-một-ký-tự của ô nhập.
  setup!.mockInput.pressKey("f", { ctrl: true })
  // Lời xác nhận là một thông báo: test này render riêng hộp thoại, không có các toast.
  await until(() => state.notification?.text.includes("Đã bỏ gemini-3.1-pro khỏi yêu thích") === true, 5_000, "the unstar notice")
  expect(state.modelPrefs.favorite).toEqual([])
})

test("←/→ jump between groups while the filter is empty; typing filters into one flat list", async () => {
  await open({ favorite: [{ provider: "groq", model: "llama-4" }], recent: [] })
  let f = await frameWith("★ Yêu thích")
  expect(selected(f)).toContain("Llama 4") // model yêu thích
  setup!.mockInput.pressArrow("right")
  f = await frameWith("Google")
  await setup!.renderOnce()
  expect(selected(setup!.captureCharFrame())).toContain("Gemini 3.1 Pro")
  setup!.mockInput.pressArrow("right")
  await setup!.renderOnce()
  expect(selected(setup!.captureCharFrame())).toContain("Llama 4")
  setup!.mockInput.pressArrow("left")
  setup!.mockInput.pressArrow("left")
  await setup!.renderOnce()
  expect(selected(setup!.captureCharFrame())).toMatch(/❯ \s*Llama 4\s+Groq/)

  await setup!.mockInput.typeText("llama")
  f = await frameWith("› llama")
  await setup!.renderOnce()
  f = setup!.captureCharFrame()
  expect(f).not.toContain("★ Yêu thích")
  expect(rows(f).filter((r) => r.includes("Llama 4"))).toHaveLength(1)
  setup!.mockInput.pressArrow("left") // di chuyển con trỏ trong bộ lọc, không phải trong danh sách
  await setup!.renderOnce()
  expect(selected(setup!.captureCharFrame())).toContain("Llama 4")
})

test("a favourite that cannot be used now is greyed with the reason; enter says why and changes nothing", async () => {
  await open({ favorite: [{ provider: "anthropic", model: "claude-sonnet-5-5" }], recent: [] })
  const f = await frameWith("[provider chưa kết nối]")
  expect(f).toMatch(/Claude Sonnet 5\.5.*\[provider chưa kết nối\]/)
  setup!.mockInput.pressEnter()
  // Một thông báo, không được vẽ ở đây (hộp thoại được render không có các toast).
  await until(() => state.notification?.text.includes("Không dùng được claude-sonnet-5-5") === true, 5_000, "the reason")
  expect(state.notification).toMatchObject({ level: "error" })
  expect(state.notification?.text).toContain("provider chưa kết nối")
  expect(state.model).toBe("gemini-3.5-flash-lite")
  expect(state.dialog).toBe("model")
})

test("enter switches the model and puts it first in recent", async () => {
  await writeFile(path.join(home, "config.json"), "{}\n")
  await open({ favorite: [], recent: [{ provider: "google", model: "gemini-3.5-flash-lite" }] })
  setup!.mockInput.pressArrow("right") // tới Google
  setup!.mockInput.pressArrow("right") // tới Groq
  setup!.mockInput.pressEnter()
  await until(() => state.model === "llama-4", 5_000, "the model switch")
  expect({ provider: state.provider, model: state.model }).toEqual({ provider: "groq", model: "llama-4" })
  expect(state.modelPrefs.recent[0]).toEqual({ provider: "groq", model: "llama-4" })
  expect(state.dialog).toBeUndefined()
})

const configJson = async () => JSON.parse(await readFile(path.join(home, "config.json"), "utf8"))
const settle = async () => {
  for (let i = 0; i < 5; i++) {
    await new Promise((r) => setTimeout(r, 10))
    await setup!.renderOnce()
  }
}

test("enter on a model with effort levels goes on to the effort step; nothing is saved until a level is picked", async () => {
  await writeFile(path.join(home, "config.json"), "{}\n")
  await open()
  // Dòng đầu tiên là Gemini 3.1 Pro: chỉ có low và high.
  setup!.mockInput.pressEnter()
  let f = await frameWith("Effort cho gemini-3.1-pro")
  if (process.env.SHOW_FRAME) console.log(f)
  expect(f).toMatch(/❯\s+auto\s+đã lưu cho model này · để provider tự chọn\s+mặc định của model/)
  expect(f).toMatch(/○ low\s+thinkingLevel low/)
  expect(f).toMatch(/● high\s+thinkingLevel high/)
  expect(f).not.toContain("medium")
  // Cùng phím enter đó không chọn một mức ở bước mà nó vừa mở.
  await settle()
  expect(state.dialog).toBe("model")
  expect(state.model).toBe("gemini-3.5-flash-lite")
  expect(await readFile(path.join(home, "config.json"), "utf8")).toBe("{}\n")

  setup!.mockInput.pressArrow("down")
  setup!.mockInput.pressEnter()
  await until(() => state.dialog === undefined, 5_000, "the dialog to close")
  expect({ provider: state.provider, model: state.model, effort: state.effort }).toEqual({ provider: "google", model: "gemini-3.1-pro", effort: "low" })
  expect(await configJson()).toEqual({ provider: "google", model: "gemini-3.1-pro", efforts: { google: { "gemini-3.1-pro": "low" } } })
  expect(state.modelPrefs.recent[0]).toEqual({ provider: "google", model: "gemini-3.1-pro" })
  expect(state.notification?.text).toContain("Model: Google · gemini-3.1-pro · effort low")
})

test("esc on the effort step goes back to the list on the same row and filter; nothing changes", async () => {
  await writeFile(path.join(home, "config.json"), "{}\n")
  await open()
  setup!.mockInput.pressArrow("down") // Gemini 3.5 Flash Lite
  setup!.mockInput.pressEnter()
  let f = await frameWith("Effort cho gemini-3.5-flash-lite")
  expect(f).toMatch(/◐ medium\s+thinkingLevel medium/)
  setup!.mockInput.pressEscape()
  f = await frameWith("Chọn model")
  expect(selected(f)).toContain("Gemini 3.5 Flash Lite")

  await setup!.mockInput.typeText("pro")
  await frameWith("› pro")
  setup!.mockInput.pressEnter()
  await frameWith("Effort cho gemini-3.1-pro")
  setup!.mockInput.pressEscape()
  f = await frameWith("Chọn model")
  expect(f).toContain("› pro")
  expect(selected(f)).toContain("Gemini 3.1 Pro")
  expect(state.dialog).toBe("model")
  expect(state.model).toBe("gemini-3.5-flash-lite")
  expect(await readFile(path.join(home, "config.json"), "utf8")).toBe("{}\n")
})

test("each model's own saved level is highlighted; another model's level never shows up stepped down", async () => {
  const efforts = { google: { "gemini-3.1-pro": "high" } }
  await writeFile(path.join(home, "config.json"), JSON.stringify({ effort: "max", efforts }) + "\n")
  setState({ effortSettings: { effort: "max", efforts: efforts as never } })
  await open()
  setup!.mockInput.pressArrow("down") // Gemini 3.5 Flash Lite: tối đa là high, không có gì được lưu cho nó
  setup!.mockInput.pressEnter()
  let f = await frameWith("Effort cho gemini-3.5-flash-lite")
  // Mức max đơn lẻ cũ không phải là một mức nó có: auto, không phải "max chạy như high".
  expect(selected(f)).toMatch(/auto\s+đã lưu cho model này/)
  expect(f).not.toContain("chạy như")
  setup!.mockInput.pressEnter()
  await until(() => state.dialog === undefined, 5_000, "the dialog to close")
  expect(state.effort).toBeUndefined()
  expect(state.notification?.text).toContain("effort auto")
  // Gemini 3.1 Pro có mức high riêng của nó.
  await open()
  setup!.mockInput.pressEnter()
  f = await frameWith("Effort cho gemini-3.1-pro")
  expect(selected(f)).toMatch(/● high\s+đã lưu cho model này/)
  setup!.mockInput.pressEnter()
  await until(() => state.dialog === undefined, 5_000, "the dialog to close")
  expect(state.effort).toBe("high")
  expect(await configJson()).toEqual({ effort: "max", efforts, provider: "google", model: "gemini-3.1-pro" })
})

test("moving off the highlighted row and back, then enter, saves that row's level for that model only", async () => {
  await writeFile(path.join(home, "config.json"), JSON.stringify({ efforts: { google: { "gemini-3.5-flash-lite": "high", "gemini-3.1-pro": "low" } } }) + "\n")
  setState({ effortSettings: { efforts: { google: { "gemini-3.5-flash-lite": "high", "gemini-3.1-pro": "low" } } } })
  await open()
  setup!.mockInput.pressArrow("down") // Gemini 3.5 Flash Lite
  setup!.mockInput.pressEnter()
  await frameWith("Effort cho gemini-3.5-flash-lite")
  setup!.mockInput.pressArrow("down") // high → auto (quay vòng)
  setup!.mockInput.pressArrow("up") // quay lại high
  setup!.mockInput.pressEnter()
  await until(() => state.dialog === undefined, 5_000, "the dialog to close")
  expect(await configJson()).toEqual({ efforts: { google: { "gemini-3.5-flash-lite": "high", "gemini-3.1-pro": "low" } }, provider: "google", model: "gemini-3.5-flash-lite" })
  expect(state.effort).toBe("high")
})

test("auto is saved for the model, over the older single effort", async () => {
  await writeFile(path.join(home, "config.json"), '{"effort":"high"}\n')
  setState({ effortSettings: { effort: "high" } })
  await open()
  setup!.mockInput.pressEnter() // Gemini 3.1 Pro: mức high cũ là một mức nó có
  const f = await frameWith("Effort cho gemini-3.1-pro")
  expect(selected(f)).toMatch(/● high\s+đã lưu cho model này/)
  setup!.mockInput.pressArrow("down") // high → auto (quay vòng)
  setup!.mockInput.pressEnter()
  await until(() => state.dialog === undefined, 5_000, "the dialog to close")
  expect(await configJson()).toEqual({ effort: "high", efforts: { google: { "gemini-3.1-pro": "auto" } }, provider: "google", model: "gemini-3.1-pro" })
  expect(state.effort).toBeUndefined()
})

test("with ui.askEffort off, a model with levels switches at once and the effort stays", async () => {
  await writeFile(path.join(home, "config.json"), '{"effort":"high"}\n')
  setState({ askEffort: false, effort: "high" })
  await open()
  setup!.mockInput.pressEnter() // Gemini 3.1 Pro
  await until(() => state.dialog === undefined, 5_000, "the dialog to close")
  expect(state.model).toBe("gemini-3.1-pro")
  expect(await configJson()).toEqual({ effort: "high", provider: "google", model: "gemini-3.1-pro" })
})

test("an OpenRouter model gets the effort step with the levels its catalog entry lists", async () => {
  await writeFile(path.join(home, "config.json"), "{}\n")
  const openrouter = {
    id: "openrouter",
    name: "OpenRouter",
    env: [],
    npm: "@openrouter/ai-sdk-provider",
    api: "https://openrouter.ai/api/v1",
    models: {
      "anthropic/claude-sonnet-4.6": {
        ...model("anthropic/claude-sonnet-4.6", "Anthropic: Claude Sonnet 4.6"),
        reasoning: true,
        reasoning_options: [{ type: "effort", values: ["none", "low", "medium", "high", "max"] }],
      },
    },
  }
  setState({ catalog: { ...catalog, openrouter } as never, connected: ["google", "groq", "openrouter"] })
  try {
    await open()
    await setup!.mockInput.typeText("sonnet 4.6")
    await frameWith("Claude Sonnet 4.6")
    setup!.mockInput.pressEnter()
    const f = await frameWith("Effort cho anthropic/claude-sonnet-4.6")
    if (process.env.SHOW_FRAME) console.log(f)
    // Claude trên OpenRouter đi qua Messages API của nó: effort là output_config.effort, off sẽ tắt thinking.
    expect(f).toMatch(/○ low\s+effort low/)
    expect(f).toMatch(/◐ medium\s+effort medium/)
    expect(f).toMatch(/● high\s+(đã lưu cho model này\s+)?effort high/)
    expect(f).toMatch(/◉ max\s.*effort max/)
    expect(f).not.toContain("xhigh")
    expect(f).not.toContain("none")
    expect(f).toMatch(/⊘ off\s+tắt suy luận\s+thinking disabled/)
    setup!.mockInput.pressArrow("down") // off (tắt)
    setup!.mockInput.pressArrow("down") // low (thấp)
    setup!.mockInput.pressArrow("down") // medium (trung bình)
    setup!.mockInput.pressArrow("down") // high (cao)
    setup!.mockInput.pressEnter()
    await until(() => state.dialog === undefined, 5_000, "the dialog to close")
    expect(await configJson()).toEqual({ provider: "openrouter", model: "anthropic/claude-sonnet-4.6", efforts: { openrouter: { "anthropic/claude-sonnet-4.6": "high" } } })
  } finally {
    setState({ catalog: catalog as never, connected: ["google", "groq"] })
  }
})

test("manual entry of a model with levels goes on to the effort step too; esc comes back to the entry", async () => {
  await writeFile(path.join(home, "config.json"), "{}\n")
  await open()
  await setup!.mockInput.typeText("thủ công")
  await frameWith("+ Nhập model id thủ công")
  setup!.mockInput.pressEnter()
  await frameWith("Nhập model id")
  await setup!.mockInput.typeText("google/gemini-3.1-pro")
  setup!.mockInput.pressEnter()
  await frameWith("Effort cho gemini-3.1-pro")
  setup!.mockInput.pressEscape()
  const f = await frameWith("Nhập model id")
  expect(f).toContain("Nhập model id")
  expect(state.model).toBe("gemini-3.5-flash-lite")
})

test("manual entry with no model id ('groq/', '/', blank) keeps the dialog open with the reason and saves nothing", async () => {
  await writeFile(path.join(home, "config.json"), "{}\n")
  await open()
  await setup!.mockInput.typeText("thủ công")
  await frameWith("+ Nhập model id thủ công")
  setup!.mockInput.pressEnter()
  await frameWith("Nhập model id")
  for (const [typed, reason] of [
    ["groq/", 'Thiếu model id sau "groq/"'],
    ["/", "Thiếu model id"],
    ["groq/   ", 'Thiếu model id sau "groq/"'],
  ] as const) {
    await setup!.mockInput.typeText(typed)
    setup!.mockInput.pressEnter()
    const f = await frameWith(reason)
    expect(f).toContain(reason)
    expect(state.dialog).toBe("model")
    expect({ provider: state.provider, model: state.model }).toEqual({ provider: "google", model: "gemini-3.5-flash-lite" })
    for (let i = 0; i < typed.length; i++) setup!.mockInput.pressBackspace()
  }
  expect(await readFile(path.join(home, "config.json"), "utf8")).toBe("{}\n")
  await setup!.mockInput.typeText("groq/llama-moi")
  setup!.mockInput.pressEnter()
  await until(() => state.model === "llama-moi", 5_000, "the model switch")
  expect({ provider: state.provider, model: state.model }).toEqual({ provider: "groq", model: "llama-moi" })
})

test("model.json: recent is capped and de-duplicated; junk entries are dropped", async () => {
  let prefs = { favorite: [], recent: [] } as { favorite: { provider: string; model: string }[]; recent: { provider: string; model: string }[] }
  for (let i = 0; i < 15; i++) prefs = withRecent(prefs, { provider: "p", model: `m${i % 12}` })
  expect(prefs.recent).toHaveLength(MAX_RECENT)
  expect(prefs.recent[0]).toEqual({ provider: "p", model: "m2" })
  expect(new Set(prefs.recent.map((r) => r.model)).size).toBe(MAX_RECENT)
  expect(toggleFavorite(toggleFavorite(prefs, { provider: "p", model: "x" }), { provider: "p", model: "x" }).favorite).toEqual([])
  await writeFile(modelPrefsFile(), JSON.stringify({ favorite: [{ provider: "g", model: "a" }, { nope: 1 }, "x"], recent: "bad" }))
  expect(await loadModelPrefs()).toEqual({ favorite: [{ provider: "g", model: "a" }], recent: [] })
})


test("ctrl+r reloads the catalog: a new model shows up under its provider, the highlight stays, and it is announced", async () => {
  // Như app.tsx làm: mỗi bản catalog mới sẽ thay thế bản trong TUI.
  const off = onCatalogChange((c) => setState({ catalog: c as never }))
  try {
    await open()
    let f = await frameWith("Danh mục models.dev · cập nhật")
    expect(f).toContain("cập nhật")
    const before = selected(f)
    const google = catalog.google
    // Một model Google mới, và một model của provider chưa kết nối (không được tính).
    served = {
      ...catalog,
      google: { ...google, models: { ...google.models, "gemini-4-flash": model("gemini-4-flash", "Gemini 4 Flash") } },
      anthropic: { ...catalog.anthropic, models: { ...catalog.anthropic.models, "claude-x": model("claude-x", "Claude X") } },
    }
    const fetches = catalogFetches
    setup!.mockInput.pressKey("r", { ctrl: true })
    f = await frameWith("Gemini 4 Flash")
    expect(catalogFetches).toBe(fetches + 1)
    expect(selected(f)).toBe(before)
    await until(async () => state.notification?.text.includes("model mới") === true, 2_000, "the announcement")
    expect(state.notification?.text).toBe("Danh mục đã cập nhật: +1 model mới (Gemini 4 Flash)")
    // Nhấn lại khi không có gì mới.
    setup!.mockInput.pressKey("r", { ctrl: true })
    await until(async () => state.notification?.text === "Đã tải lại danh mục, không có model mới.", 2_000, "no new models")
  } finally {
    off()
    served = catalog
    setState({ catalog: catalog as never })
  }
})

test("ctrl+r offline says so and keeps the list; the line under it shows why", async () => {
  served = new Error("offline")
  try {
    await open()
    setup!.mockInput.pressKey("r", { ctrl: true })
    const f = await frameWith("Không tải được danh mục (không kết nối được models.dev)")
    expect(f).toContain("Gemini 3.1 Pro")
    expect(state.notification?.text).toBe("Không tải được danh mục model: không kết nối được models.dev. Vẫn dùng bản đang có.")
  } finally {
    served = catalog
  }
})

// ctrl+r được ghi tên trên dòng catalog, không phải trong gợi ý: ở đó nó đã cắt mất "esc đóng" tại 80 cột.
test("at 80 columns the hint still ends with esc đóng", async () => {
  setState({ provider: "google", model: "gemini-3.5-flash-lite", dialog: "model" })
  setup = await testRender(() => <ModelDialog />, { width: 80, height: 40 })
  // Một trong hai dòng catalog (test offline ở trên để lỗi của nó hiển thị trong năm phút).
  const f = await frameWith("ctrl+r")
  if (process.env.SHOW_FRAME) console.log(f)
  expect(f).toContain("esc đóng")
})

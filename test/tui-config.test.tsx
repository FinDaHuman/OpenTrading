import { beforeAll, expect, test } from "bun:test"
import path from "node:path"
import { tuiApp, type TuiSetup } from "./helpers/tui-app"

// /config, /effort và bước effort của /model.
// Tách từ tui.test.tsx (#348): file này khởi động app riêng trên một home mới (helpers/tui-app.tsx).
const app = await tuiApp({ connected: true })
const { home, runtime, memory, CATALOG, state, setState, unwrap, loadConfig, saveConfig, show, connect } = app
let setup: TuiSetup
beforeAll(() => {
  setup = app.setup
})

test("/config turns memory on and off without a restart", async () => {
  expect(runtime.memory.id).toBe("none")
  await setup.mockInput.typeText("/config")
  setup.mockInput.pressEnter()
  await setup.waitForFrame((f) => f.includes("Cài đặt") && f.includes("Memory"))
  // Bộ nhớ có hai lựa chọn (tắt, notebook): enter mở chúng, gõ để chọn.
  setup.mockInput.pressEnter()
  await setup.waitForFrame((f) => f.includes("Sổ ghi nhớ"))
  await setup.mockInput.typeText("so ghi")
  await setup.waitForFrame((f) => !f.includes("không dùng memory"))
  setup.mockInput.pressEnter()
  await setup.waitFor(() => runtime.memory.id === "notebook")
  expect(runtime.registry.get("memory_read")).toBeDefined()
  expect(runtime.registry.get("propose_memory")).toBeUndefined()
  expect((await Bun.file(path.join(home, "config.json")).json()).memory).toEqual({ provider: "notebook" })
  await setup.waitForFrame((f) => f.includes("Cài đặt"))
  setup.mockInput.pressEnter()
  await setup.waitForFrame((f) => f.includes("Cho phép thẻ gợi ý"))
  await setup.mockInput.typeText("tat")
  await setup.waitForFrame((f) => !f.includes("ràng buộc, luận điểm, bài học"))
  setup.mockInput.pressEnter()
  await setup.waitFor(() => runtime.memory.id === "none")
  expect(runtime.registry.get("memory_read")).toBeUndefined()
  setup.mockInput.pressEscape()
  await setup.waitFor(() => state.dialog === undefined)
})

test("/config turns the effort step of /model off and on", async () => {
  await setup.mockInput.typeText("/config")
  setup.mockInput.pressEnter()
  await setup.waitForFrame((f) => f.includes("Cài đặt") && f.includes("Hỏi effort khi chọn model"))
  await setup.mockInput.typeText("hoi effort")
  setup.mockInput.pressEnter()
  await setup.waitFor(() => !state.askEffort)
  expect((await Bun.file(path.join(home, "config.json")).json()).ui?.askEffort).toBe(false)
  setup.mockInput.pressEnter()
  await setup.waitFor(() => state.askEffort)
  expect((await Bun.file(path.join(home, "config.json")).json()).ui?.askEffort).toBe(true)
  setup.mockInput.pressEscape()
  await setup.waitFor(() => state.dialog === undefined)
})

test("/config lets the user enable and disable hosted web search", async () => {
  await setup.mockInput.typeText("/config")
  setup.mockInput.pressEnter()
  await setup.waitForFrame((frame) => frame.includes("Cài đặt"))
  await setup.mockInput.typeText("Exa / Parallel MCP")
  await setup.waitForFrame((frame) => frame.includes("Tìm web qua Exa"))
  setup.mockInput.pressEnter()
  await setup.waitFor(async () => (await loadConfig()).webSearchHostedMcp === true)
  setup.mockInput.pressEnter()
  await setup.waitFor(async () => (await loadConfig()).webSearchHostedMcp === false)
  setup.mockInput.pressEscape()
  await setup.waitFor(() => state.dialog === undefined)
})

test("/config: the auto-compaction threshold is a preset % and an optional token cap, applied live", async () => {
  const configJson = async () => Bun.file(path.join(home, "config.json")).json()
  await setup.mockInput.typeText("/config")
  setup.mockInput.pressEnter()
  let frame = await setup.waitForFrame((f) => f.includes("Ngưỡng tự nén") && f.includes("hết cửa sổ của model"))
  show(frame)
  await setup.mockInput.typeText("nguong")
  setup.mockInput.pressEnter()
  frame = await setup.waitForFrame((f) => f.includes("95% (mặc định)") && f.includes("Trần theo token…"))
  setup.mockInput.pressArrow("down")
  setup.mockInput.pressEnter()
  await setup.waitForFrame((f) => f.includes("Cài đặt") && f.includes("90% · hết cửa sổ của model"))
  expect(state.compactPercent).toBe(90)
  expect((await configJson()).autoCompactPercent).toBe(90)

  await setup.mockInput.typeText("nguong")
  setup.mockInput.pressEnter()
  await setup.waitForFrame((f) => f.includes("Trần theo token…"))
  await setup.mockInput.typeText("tran theo")
  setup.mockInput.pressEnter()
  await setup.waitForFrame((f) => f.includes("Trần cửa sổ context") && f.includes("250K token"))
  await setup.mockInput.typeText("1000")
  setup.mockInput.pressEnter()
  await setup.waitForFrame((f) => f.includes("Nhập số token từ 20.000 trở lên"))
  for (let i = 0; i < 4; i++) setup.mockInput.pressBackspace()
  await setup.mockInput.typeText("200.000")
  setup.mockInput.pressEnter()
  await setup.waitForFrame((f) => f.includes("Cài đặt") && f.includes("90% · trần 200k token"))
  expect(state.compactCap).toBe(200_000)
  expect((await configJson()).compactWindow).toBe(200_000)

  // "Bỏ trần token" xuất hiện khi đã đặt mức trần và đưa về toàn bộ cửa sổ của model.
  await setup.mockInput.typeText("nguong")
  setup.mockInput.pressEnter()
  await setup.waitForFrame((f) => f.includes("Bỏ trần token"))
  await setup.mockInput.typeText("bo tran")
  setup.mockInput.pressEnter()
  await setup.waitForFrame((f) => f.includes("Cài đặt") && f.includes("90% · hết cửa sổ của model"))
  expect(state.compactCap).toBeUndefined()
  expect((await configJson()).compactWindow).toBeUndefined()
  await saveConfig({ autoCompactPercent: undefined })
  setState("compactPercent", 95)
  setup.mockInput.pressEscape()
  await setup.waitFor(() => state.dialog === undefined)
})

test("/config: subagent limit is a number ≥ 1 applied live; subagent model lists tool-capable models and can go back to the session's", async () => {
  await setup.mockInput.typeText("/config")
  setup.mockInput.pressEnter()
  let frame = await setup.waitForFrame((f) => f.includes("Subagent chạy song song") && f.includes("Model cho subagent"))
  show(frame)
  expect(frame).toContain("10 cùng lúc")
  await setup.mockInput.typeText("song song")
  setup.mockInput.pressEnter()
  await setup.waitForFrame((f) => f.includes("Số subagent chạy cùng lúc"))
  await setup.mockInput.typeText("0")
  setup.mockInput.pressEnter()
  await setup.waitForFrame((f) => f.includes("Nhập một số nguyên từ 1 trở lên."))
  setup.mockInput.pressBackspace()
  await setup.mockInput.typeText("3")
  setup.mockInput.pressEnter()
  await setup.waitForFrame((f) => f.includes("3 cùng lúc"))
  expect((await Bun.file(path.join(home, "config.json")).json()).subagents).toEqual({ maxConcurrent: 3 })
  expect(runtime.subagents.limiter.stats().max).toBe(3)

  await setup.mockInput.typeText("model cho subagent")
  setup.mockInput.pressEnter()
  frame = await setup.waitForFrame((f) => f.includes("Theo model của phiên (mặc định)") && f.includes("Tự động (chọn model lite rẻ)"))
  show(frame)
  // Dòng 2 là "auto": harness chọn một model lite cho mỗi lần chạy.
  setup.mockInput.pressArrow("down")
  setup.mockInput.pressEnter()
  // Chờ danh sách hiện lựa chọn, rồi đọc file một lần (đọc trong lúc file đang
  // bị thay thế là điều Windows từ chối).
  await setup.waitForFrame((f) => f.includes("Cài đặt") && /Model cho subagent\s+Tự động/.test(f))
  expect((await Bun.file(path.join(home, "config.json")).json()).subagents).toEqual({ maxConcurrent: 3, model: "auto" })
  // Từ dòng 3 trở đi là các model hỗ trợ tool của các provider đã kết nối (groq, được kết nối bởi
  // test /connect ở trên); chọn một model sẽ thay cho "auto".
  await setup.mockInput.typeText("model cho subagent")
  setup.mockInput.pressEnter()
  frame = await setup.waitForFrame((f) => f.includes("Theo model của phiên (mặc định)") && f.includes("● Tự động"))
  show(frame)
  setup.mockInput.pressArrow("down")
  setup.mockInput.pressArrow("down")
  setup.mockInput.pressEnter()
  await setup.waitForFrame((f) => f.includes("Cài đặt") && f.includes("Model cho subagent") && !f.includes("Theo model của phiên · enter") && !/Model cho subagent\s+Tự động/.test(f))
  const saved = (await Bun.file(path.join(home, "config.json")).json()).subagents
  expect(saved.maxConcurrent).toBe(3)
  expect(saved.model).not.toBe("auto")
  expect(state.catalog[saved.provider]?.models[saved.model]).toBeDefined()
  expect(state.catalog[saved.provider]?.models[saved.model]?.tool_call).not.toBe(false)
  await setup.waitForFrame((f) => f.includes("Cài đặt"))
  await setup.mockInput.typeText("model cho subagent")
  setup.mockInput.pressEnter()
  await setup.waitForFrame((f) => f.includes("Theo model của phiên (mặc định)"))
  setup.mockInput.pressEnter()
  // Quay lại danh sách thiết lập (view con đóng sau khi lưu) trước khi Esc đóng hộp thoại.
  await setup.waitForFrame((f) => f.includes("Cài đặt") && f.includes("Theo model của phiên · enter"))
  expect((await Bun.file(path.join(home, "config.json")).json()).subagents?.model).toBeUndefined()
  setup.mockInput.pressEscape()
  await setup.waitFor(() => state.dialog === undefined)
  await saveConfig({ subagents: undefined })
  runtime.subagents.setMax(10)
})

test("/effort: ←→ offer only the model's levels and save at once; /effort <level> refuses one it lacks; ctrl+t steps through them", async () => {
  // Phần khởi động của app (catalog, config) không được ghi đè những gì test này đặt.
  await setup.waitFor(() => Object.keys(state.catalog).length > 0)
  const saved = { provider: state.provider, model: state.model }
  const groq = state.catalog.groq ? structuredClone(unwrap(state.catalog.groq)) : undefined
  // Một model có núm effort (gpt-oss trên Groq nhận low/medium/high).
  const gptOss = { id: "openai/gpt-oss-120b", name: "GPT-OSS 120B", reasoning: true, tool_call: true, modalities: { input: ["text"], output: ["text"] }, limit: { context: 131072 } }
  setState("catalog", "groq", { ...(groq ?? CATALOG.groq), models: { ...(groq ?? CATALOG.groq).models, "openai/gpt-oss-120b": gptOss } } as never)
  setState({ provider: "groq", model: "openai/gpt-oss-120b", effort: undefined, effortSettings: {} })
  await saveConfig({ effort: undefined, efforts: undefined, subagents: {}, desk: {} })
  try {
    await setup.mockInput.typeText("/effort")
    setup.mockInput.pressEnter()
    let frame = await setup.waitForFrame((f) => f.includes("Effort · Groq · openai/gpt-oss-120b") && f.includes("Quy mô ultradesk"))
    show(frame)
    expect(frame).toMatch(/❯ Phiên chính\s+◂ auto ▸\s+model nhận: low · medium · high · lưu riêng cho model này/)
    // gpt-oss không thể tắt suy luận: → đi từ auto thẳng tới low, không bao giờ tới off.
    setup.mockInput.pressArrow("right")
    await setup.waitFor(() => state.effort === "low")
    frame = await setup.waitForFrame((f) => /Phiên chính\s+◂ ○ low ▸/.test(f))
    expect(frame).not.toContain("chạy như")
    // Dòng subagent ở đây theo model của session: chỉ các mức của nó.
    expect(frame).toMatch(/Subagent\s+◂ theo model ▸\s+mức của openai\/gpt-oss-120b: low · medium · high/)
    // Xuống tới Ultradesk: ← từ "như subagent" quay vòng tới high, mức cao nhất của model (không phải max).
    setup.mockInput.pressArrow("down")
    setup.mockInput.pressArrow("down")
    setup.mockInput.pressArrow("left")
    await setup.waitFor(async () => (await loadConfig()).desk?.effort === "high")
    setup.mockInput.pressArrow("down")
    setup.mockInput.pressArrow("right")
    await setup.waitFor(async () => (await loadConfig()).desk?.size === "medium")
    frame = await setup.waitForFrame((f) => /Ultradesk\s+◂ ● high ▸/.test(f) && /Quy mô ultradesk\s+◂ medium ▸/.test(f))
    show(frame)
    setup.mockInput.pressEscape()
    await setup.waitFor(() => state.dialog === undefined)
    const config = await loadConfig()
    expect(config.efforts).toEqual({ groq: { "openai/gpt-oss-120b": "low" } })
    expect(config.effort).toBeUndefined()
    await setup.waitForFrame((f) => /gpt-oss-120b ○ low/.test(f))

    // /effort xhigh: một mức gpt-oss không có bị từ chối, kèm các mức nó nhận; không có gì thay đổi.
    await setup.mockInput.typeText("/effort xhigh")
    setup.mockInput.pressEnter()
    await setup.waitFor(() => state.notification?.level === "error")
    expect(state.notification?.text).toContain("openai/gpt-oss-120b nhận: low, medium, high")
    expect(state.effort).toBe("low")
    expect((await loadConfig()).efforts).toEqual({ groq: { "openai/gpt-oss-120b": "low" } })
    await setup.mockInput.typeText("/effort high")
    setup.mockInput.pressEnter()
    await setup.waitFor(() => state.effort === "high")
    await setup.waitForFrame((f) => /gpt-oss-120b ● high/.test(f))

    // ctrl+t: high → auto → low.
    setup.mockInput.pressKey("t", { ctrl: true })
    await setup.waitFor(() => state.effort === undefined)
    setup.mockInput.pressKey("t", { ctrl: true })
    await setup.waitFor(() => state.effort === "low")
    expect((await loadConfig()).efforts).toEqual({ groq: { "openai/gpt-oss-120b": "low" } })

    // Một model không có núm: ctrl+t báo như vậy và không thay đổi gì.
    setState({ model: "test-model" })
    setup.mockInput.pressKey("t", { ctrl: true })
    await setup.waitFor(() => state.notification?.text.includes("không có mức effort") === true)
    expect(state.effort).toBe("low")
  } finally {
    await saveConfig({ effort: undefined, efforts: undefined, subagents: {}, desk: {} })
    setState({ ...saved, effort: undefined, effortSettings: {} })
    setState("catalog", "groq", groq as never)
  }
})

test("ctrl+t on an OpenRouter model steps through the levels its catalog entry lists; the status bar shows them", async () => {
  await setup.waitFor(() => Object.keys(state.catalog).length > 0)
  const saved = { provider: state.provider, model: state.model }
  const before = state.catalog.openrouter ? structuredClone(unwrap(state.catalog.openrouter)) : undefined
  // z-ai/glm-5.3 liệt kê low/high/max (ở đây mức cao nhất trước, giống API của chính OpenRouter).
  const glm = {
    id: "z-ai/glm-5.3",
    name: "Z.ai: GLM 5.3",
    reasoning: true,
    reasoning_options: [{ type: "effort", values: ["max", "high", "low"] }],
    tool_call: true,
    modalities: { input: ["text"], output: ["text"] },
    limit: { context: 200000 },
  }
  setState("catalog", "openrouter", { id: "openrouter", name: "OpenRouter", env: [], npm: "@openrouter/ai-sdk-provider", api: "https://openrouter.ai/api/v1", models: { "z-ai/glm-5.3": glm } } as never)
  setState({ provider: "openrouter", model: "z-ai/glm-5.3", effort: undefined, effortSettings: {} })
  await saveConfig({ effort: undefined, efforts: undefined })
  try {
    const seen: (string | undefined)[] = []
    for (const want of ["low", "high", "max", undefined]) {
      setup.mockInput.pressKey("t", { ctrl: true })
      await setup.waitFor(() => state.effort === want)
      seen.push(state.effort)
    }
    expect(seen).toEqual(["low", "high", "max", undefined])
    setup.mockInput.pressKey("t", { ctrl: true })
    await setup.waitForFrame((f) => /glm-5\.3 ○ low/.test(f))
    // medium không phải một mức của GLM 5.3: bị từ chối, không bao giờ lưu là medium rồi gửi đi là low.
    await setup.mockInput.typeText("/effort medium")
    setup.mockInput.pressEnter()
    await setup.waitFor(() => state.notification?.level === "error")
    expect(state.notification?.text).toContain("z-ai/glm-5.3 nhận: low, high, max")
    expect(state.effort).toBe("low")
  } finally {
    await saveConfig({ effort: undefined, efforts: undefined })
    setState({ ...saved, effort: undefined, effortSettings: {} })
    setState("catalog", "openrouter", before as never)
  }
})

test("ctrl+t goes through off where the model can stop reasoning; a model with only an on/off switch toggles auto ↔ off", async () => {
  await setup.waitFor(() => Object.keys(state.catalog).length > 0)
  const saved = { provider: state.provider, model: state.model }
  const before = state.catalog.openrouter ? structuredClone(unwrap(state.catalog.openrouter)) : undefined
  const entry = (id: string, reasoning_options: unknown[]) => ({ id, name: id, reasoning: true, reasoning_options, tool_call: true, modalities: { input: ["text"], output: ["text"] }, limit: { context: 200000 } })
  setState("catalog", "openrouter", {
    id: "openrouter",
    name: "OpenRouter",
    env: [],
    npm: "@openrouter/ai-sdk-provider",
    api: "https://openrouter.ai/api/v1",
    models: {
      "openai/gpt-5.5": entry("openai/gpt-5.5", [{ type: "effort", values: ["xhigh", "high", "medium", "low", "none"] }]),
      "nvidia/nemotron-3.5-lightning:free": entry("nvidia/nemotron-3.5-lightning:free", [{ type: "toggle" }]),
    },
  } as never)
  setState({ provider: "openrouter", model: "openai/gpt-5.5", effort: undefined, effortSettings: {} })
  await saveConfig({ effort: undefined, efforts: undefined })
  try {
    setup.mockInput.pressKey("t", { ctrl: true })
    await setup.waitFor(() => state.effort === "off")
    await setup.waitForFrame((f) => /gpt-5\.5 ⊘ off/.test(f))
    setup.mockInput.pressKey("t", { ctrl: true })
    await setup.waitFor(() => state.effort === "low")
    expect((await loadConfig()).efforts).toEqual({ openrouter: { "openai/gpt-5.5": "low" } })

    const { rememberedEffort } = await import("../src/tui/dialogs/effort")
    // nemotron chưa lưu gì: nó mở ở auto (low của gpt-5.5 không được mang sang); ctrl+t chuyển auto ↔ off.
    setState({ model: "nvidia/nemotron-3.5-lightning:free" })
    setState("effort", rememberedEffort(state.provider, state.model))
    expect(state.effort).toBeUndefined()
    setup.mockInput.pressKey("t", { ctrl: true })
    await setup.waitFor(() => state.effort === "off")
    await setup.waitForFrame((f) => /lightning:free ⊘ off/.test(f))
    setup.mockInput.pressKey("t", { ctrl: true })
    await setup.waitFor(() => state.effort === undefined)
    // Quay lại gpt-5.5: lại là low của chính nó.
    expect(rememberedEffort("openrouter", "openai/gpt-5.5")).toBe("low")
    expect((await loadConfig()).efforts).toEqual({ openrouter: { "openai/gpt-5.5": "low", "nvidia/nemotron-3.5-lightning:free": "auto" } })
  } finally {
    await saveConfig({ effort: undefined, efforts: undefined })
    setState({ ...saved, effort: undefined, effortSettings: {} })
    setState("catalog", "openrouter", before as never)
  }
})

test("/model → a model with effort levels → the effort step; esc goes back, enter saves both", async () => {
  await setup.waitFor(() => Object.keys(state.catalog).length > 0)
  const saved = { provider: state.provider, model: state.model }
  const prefs = structuredClone(unwrap(state.modelPrefs))
  const groq = state.catalog.groq ? structuredClone(unwrap(state.catalog.groq)) : undefined
  const gptOss = { id: "openai/gpt-oss-120b", name: "GPT-OSS 120B", reasoning: true, tool_call: true, modalities: { input: ["text"], output: ["text"] }, limit: { context: 131072 } }
  setState("catalog", "groq", { ...(groq ?? CATALOG.groq), models: { ...(groq ?? CATALOG.groq).models, "openai/gpt-oss-120b": gptOss } } as never)
  setState({ effort: undefined, effortSettings: {} })
  await saveConfig({ effort: undefined, efforts: undefined })
  try {
    await setup.mockInput.typeText("/model")
    setup.mockInput.pressEnter()
    await setup.waitForFrame((f) => f.includes("Chọn model"))
    await setup.mockInput.typeText("gpt-oss")
    setup.mockInput.pressEnter()
    let frame = await setup.waitForFrame((f) => f.includes("Effort cho openai/gpt-oss-120b"))
    show(frame)
    expect(frame).toMatch(/❯\s+auto\s+đã lưu cho model này/)
    expect(frame).toMatch(/◐ medium\s+reasoningEffort medium/)
    setup.mockInput.pressEscape()
    frame = await setup.waitForFrame((f) => f.includes("Chọn model") && f.includes("› gpt-oss"))
    expect(state.model).toBe(saved.model)
    setup.mockInput.pressEnter()
    await setup.waitForFrame((f) => f.includes("Effort cho openai/gpt-oss-120b"))
    setup.mockInput.pressArrow("up") // auto → high (quay vòng)
    setup.mockInput.pressEnter()
    await setup.waitFor(() => state.dialog === undefined)
    expect({ provider: state.provider, model: state.model, effort: state.effort }).toEqual({ provider: "groq", model: "openai/gpt-oss-120b", effort: "high" })
    const config = await loadConfig()
    expect({ provider: config.provider, model: config.model, efforts: config.efforts }).toEqual({ provider: "groq", model: "openai/gpt-oss-120b", efforts: { groq: { "openai/gpt-oss-120b": "high" } } })
    await setup.waitForFrame((f) => /gpt-oss-120b ● high/.test(f))
  } finally {
    await saveConfig({ ...saved, effort: undefined, efforts: undefined } as never)
    setState({ ...saved, effort: undefined, effortSettings: {}, modelPrefs: prefs })
    setState("catalog", "groq", groq as never)
  }
})

test("/config suggests a faster web model only after a slow call for the selected model", async () => {
  const { measureWebModelCall } = await import("../src/core/tools/web/side-model")
  const provider = state.catalog[state.provider!]
  const model = state.model!
  let now = 0
  await measureWebModelCall({ provider: provider!, model }, async () => { now += 31_000 }, () => now)
  await setup.mockInput.typeText("/config")
  setup.mockInput.pressEnter()
  await setup.waitForFrame((frame) => frame.includes("Cài đặt"))
  await setup.mockInput.typeText("model cho tim kiem")
  setup.mockInput.pressEnter()
  await setup.waitForFrame((frame) => frame.includes("gõ tên model"))
  await setup.waitForFrame((frame) => frame.includes("Lần gọi web gần nhất mất 31 giây"))
  setup.mockInput.pressEscape()
  await setup.waitForFrame((frame) => frame.includes("Cài đặt"))
  setup.mockInput.pressEscape()
  await setup.waitFor(() => state.dialog === undefined)
  await measureWebModelCall({ provider: provider!, model }, async () => { now += 30_000 }, () => now)
  await setup.mockInput.typeText("/config")
  setup.mockInput.pressEnter()
  await setup.waitForFrame((frame) => frame.includes("Cài đặt"))
  await setup.mockInput.typeText("model cho tim kiem")
  setup.mockInput.pressEnter()
  const fastFrame = await setup.waitForFrame((frame) => frame.includes("gõ tên model"))
  expect(fastFrame).not.toContain("Lần gọi web gần nhất")
  setup.mockInput.pressEscape()
  await setup.waitForFrame((frame) => frame.includes("Cài đặt"))
  setup.mockInput.pressEscape()
  await setup.waitFor(() => state.dialog === undefined)
  await measureWebModelCall({ provider: provider!, model }, async () => { now += 31_000 }, () => now)
  setState("model", "another-model")
  await setup.mockInput.typeText("/config")
  setup.mockInput.pressEnter()
  await setup.waitForFrame((frame) => frame.includes("Cài đặt"))
  await setup.mockInput.typeText("model cho tim kiem")
  setup.mockInput.pressEnter()
  const otherFrame = await setup.waitForFrame((frame) => frame.includes("gõ tên model"))
  expect(otherFrame).not.toContain("Lần gọi web gần nhất")
  setup.mockInput.pressEscape()
  await setup.waitForFrame((frame) => frame.includes("Cài đặt"))
  setup.mockInput.pressEscape()
  await setup.waitFor(() => state.dialog === undefined)
  setState("model", model)
})

test("/config names the newest Flash-Lite for a slow Gemini model, beside the current model; a slow Flash-Lite gets no name", async () => {
  const { measureWebModelCall } = await import("../src/core/tools/web/side-model")
  const saved = { provider: state.provider, model: state.model, connected: [...state.connected] }
  const text = { input: ["text"], output: ["text"] }
  const google = {
    id: "google", name: "Google", env: ["GEMINI_API_KEY"], npm: "@ai-sdk/google",
    models: Object.fromEntries(
      [["gemini-2.5-flash-lite", "Gemini 2.5 Flash-Lite"], ["gemini-3.5-flash", "Gemini 3.5 Flash"], ["gemini-3.5-flash-lite", "Gemini 3.5 Flash-Lite"]].map(([id, name]) => [id, { id, name, tool_call: true, modalities: text }]),
    ),
  }
  setState("catalog", "google", google as never)
  setState("connected", [...saved.connected, "google"])
  const frameFor = async (model: string) => {
    setState({ provider: "google", model })
    let now = 0
    await measureWebModelCall({ provider: google as never, model }, async () => { now += 95_000 }, () => now)
    await setup.mockInput.typeText("/config")
    setup.mockInput.pressEnter()
    await setup.waitForFrame((frame) => frame.includes("Cài đặt"))
    await setup.mockInput.typeText("model cho tim kiem")
    const row = await setup.waitForFrame((frame) => frame.includes("Chậm (95 giây)"))
    setup.mockInput.pressEnter()
    const frame = await setup.waitForFrame((f) => f.includes("gõ tên model") && f.includes("mất 95 giây"))
    setup.mockInput.pressEscape()
    await setup.waitForFrame((f) => f.includes("Cài đặt"))
    setup.mockInput.pressEscape()
    await setup.waitFor(() => state.dialog === undefined)
    return { row, frame }
  }
  try {
    const slow = await frameFor("gemini-3.5-flash")
    expect(slow.row).toContain("Chậm (95 giây) · Mặc định: model của phiên")
    expect(slow.frame).toContain("Có thể chọn Gemini 3.5 Flash-Lite")
    const lite = await frameFor("gemini-3.5-flash-lite")
    expect(lite.frame).toContain("Có thể chọn model nhanh hơn")
  } finally {
    setState({ provider: saved.provider, model: saved.model, connected: saved.connected })
    setState("catalog", "google", undefined as never)
  }
})

import { beforeEach, expect, test } from "bun:test"
import { z } from "zod"
import { chartCompareTool } from "../src/core/tools/chart/compare"
import { chartRenderTool } from "../src/core/tools/chart/render"
import { clearResults, recallResult } from "../src/core/tools/refs"
import { RwLock, runTool } from "../src/core/tools/wrap"
import type { ToolDef, ToolResult } from "../src/core/tools/types"
import { buildChart, resampleBars } from "../src/tui/ui/chart-box"

const ctx = () => ({ signal: new AbortController().signal, callId: "c1" })

/** Một tool nến MCP giả: envelope với các hàng mới nhất trước, như một số nguồn upstream gửi. */
function candleTool(symbol: string, closes: number[]): ToolDef {
  const rows = closes
    .map((c, i) => ({ time: `2026-09-${String(i + 1).padStart(2, "0")}`, open: c - 0.5, high: c + 1, low: c - 1, close: c, volume: 1000 * (i + 1) }))
    .reverse()
  return {
    name: `mcp__ot__${symbol.toLowerCase()}_history`,
    source: "mcp:ot",
    description: "candles",
    input: z.object({}),
    readOnly: true,
    execute: async () => JSON.stringify({ data: { symbol, candles: rows }, provenance: { source: "vnstock" } }),
  }
}

const callTool = async (def: ToolDef) => (await runTool(def, {}, ctx(), new RwLock())).output
const refOf = (output: string) => output.match(/^\[ref (r\d+)\]/)?.[1]

beforeEach(() => clearResults())

test("an MCP result with a data array is stamped [ref rN] and kept whole; plain text is not", async () => {
  const out = await callTool(candleTool("FPT", [100, 101, 102, 103, 104, 105]))
  const ref = refOf(out)
  expect(ref).toBe("r1")
  expect(recallResult(ref!)!.text.startsWith("{")).toBe(true)
  const plain: ToolDef = { name: "mcp__ot__note", source: "mcp:ot", description: "", input: z.object({}), readOnly: true, execute: async () => "Không có dữ liệu." }
  expect(refOf(await callTool(plain))).toBeUndefined()
  const local: ToolDef = { ...plain, name: "local_json", source: "local", execute: async () => JSON.stringify([1, 2, 3, 4]) }
  expect(refOf(await callTool(local))).toBeUndefined()
})

test("chart_render from_call draws candles from the stored result, oldest first, without the model typing numbers", async () => {
  const ref = refOf(await callTool(candleTool("FPT", [100, 101, 102, 103, 104, 106])))!
  const res = (await chartRenderTool().execute({ kind: "candlestick", from_call: ref }, ctx())) as ToolResult
  expect(res.chart).toMatchObject({ kind: "candlestick", symbol: "FPT" })
  const chart = res.chart as { bars: { c: number; v?: number }[]; times: string[] }
  expect(chart.bars.map((b) => b.c)).toEqual([100, 101, 102, 103, 104, 106])
  expect(chart.times[0]).toBe("2026-09-01")
  expect(res.output).toContain(`Drew candles FPT 6 sessions 2026-09-01→2026-09-06 (numbers taken from ${ref})`)
  expect(res.output).toContain("last close 106")

  const vol = (await chartRenderTool().execute({ kind: "sparkcolumn", from_call: ref, field: "volume" }, ctx())) as ToolResult
  expect(vol.chart).toMatchObject({ kind: "sparkcolumn", series: [1000, 2000, 3000, 4000, 5000, 6000], dirs: [true, true, true, true, true, true] })

  await expect(chartRenderTool().execute({ kind: "line", from_call: ref, field: "eps" }, ctx())).rejects.toThrow("Numeric fields")
  await expect(chartRenderTool().execute({ kind: "heatmap", from_call: ref }, ctx())).rejects.toThrow("does not support from_call")
  await expect(chartRenderTool().execute({ kind: "line", from_call: "r99" }, ctx())).rejects.toThrow("is no longer in the open session")
})

test("chart_compare from_calls compares the close series of two results", async () => {
  const a = refOf(await callTool(candleTool("FPT", [100, 110])))!
  const b = refOf(await callTool(candleTool("CMG", [50, 45, 40])))!
  const res = (await chartCompareTool().execute({ from_calls: [a, b] }, ctx())) as ToolResult
  expect(res.output).toContain("FPT +10%, CMG -20%")
  await expect(chartCompareTool().execute({ from_calls: [a, b], ymin: 5 }, ctx())).rejects.toThrow("go together")
})

test("input checks: OHLC must be consistent, times must match the points, multiline takes 60 points", async () => {
  const bad = [{ o: 10, h: 9, l: 8, c: 9.5 }, ...Array.from({ length: 4 }, () => ({ o: 10, h: 11, l: 9, c: 10 }))]
  expect(chartRenderTool().input.safeParse({ kind: "candlestick", bars: bad }).success).toBe(false)
  await expect(chartRenderTool().execute({ kind: "line", series: [1, 2, 3], times: ["a", "b"] }, ctx())).rejects.toThrow("times has 2 labels")
  const long = Array.from({ length: 60 }, (_, i) => i + 1)
  expect(chartRenderTool().input.safeParse({ kind: "multiline", matrix: [long, long.map((v) => v * 2)] }).success).toBe(true)
  const res = (await chartRenderTool().execute({ kind: "sparkcolumn", series: [3, 1, 2], dirs: [true, false, true] }, ctx())) as ToolResult
  expect(res.chart).toMatchObject({ dirs: [true, false, true] })
})

test("candles: resampling merges OHLC (keeps the extremes), the title counts every session, the axis labels the drawn range", () => {
  const bars = Array.from({ length: 90 }, (_, i) => ({ o: 50, h: i === 37 ? 80 : 51, l: i === 61 ? 20 : 49, c: 50.5, v: 10 }))
  const merged = resampleBars(bars, [], 30)
  expect(merged).toHaveLength(30)
  expect(Math.max(...merged.map((m) => m.b.h))).toBe(80)
  expect(Math.min(...merged.map((m) => m.b.l))).toBe(20)
  expect(merged.reduce((a, m) => a + (m.b.v ?? 0), 0)).toBe(900)
  const built = buildChart({ kind: "candlestick", symbol: "VCB", bars }, 80)
  const title = built.title.map((r) => r.text).join("")
  expect(title).toContain("nến 90 phiên")
  expect(title).toContain("Vol 900")
  // Khoảng đã đệm: 20 - 0.1*60 = 14 ở đáy, 80 + 0.2*60 = 92 ở đỉnh.
  const rows = built.grid.map((r) => r.map((c) => c.ch).join(""))
  expect(rows[0]).toContain("92┤")
  expect(rows[11]).toContain("14┤")
})

test("compare: a shorter series is right-aligned; heatmap with ± values is centred on 0", () => {
  const built = buildChart({ kind: "compare", series: [{ label: "A", values: [10, 11, 12, 13, 14, 15, 16, 17, 18, 20] }, { label: "B", values: [10, 12] }] }, 80)
  const rows = built.grid.map((r) => r.map((c) => c.ch).join(""))
  const bRows = rows.slice(rows.findIndex((r) => r.includes("B +20")))
  const firstMark = (r: string) => r.slice(8).search(/[^\s│┤]/)
  const marks = bRows.slice(1, 10).map(firstMark).filter((i) => i >= 0)
  expect(Math.min(...marks)).toBeGreaterThan(20)
  const heat = buildChart({ kind: "heatmap", matrix: [[1, -1], [0, 0.5]] }, 80)
  const zero = heat.grid[1]!.find((c) => c.ch === "0")!
  const neg = heat.grid[0]!.find((c) => c.ch === "-")!
  expect(String(zero.bg)).not.toBe(String(neg.bg))
})

/** Một tool batch giả có dạng như market_candles_batch: mỗi mã một mục dưới data.series. */
function batchTool(series: Record<string, number[]>): ToolDef {
  const entries = Object.entries(series).map(([symbol, closes]) => ({
    symbol,
    candles: closes.map((c, i) => ({ t: `2026-06-${String(i + 1).padStart(2, "0")}`, o: c + 1, h: c + 2, l: c - 2, c, v: 100 * (i + 1) })),
  }))
  return {
    name: "mcp__ot__market_candles_batch",
    source: "mcp:ot",
    description: "batch",
    input: z.object({}),
    readOnly: true,
    execute: async () => JSON.stringify({ data: { series: entries } }),
  }
}

const five = (start: number, step: number) => Array.from({ length: 5 }, (_, i) => start + i * step)
const render = (input: Parameters<ReturnType<typeof chartRenderTool>["execute"]>[0]) => chartRenderTool().execute(input, ctx()) as Promise<ToolResult>

test("batch ref: chart_compare splits one result into one labelled series per symbol", async () => {
  const ref = refOf(await callTool(batchTool({ FPT: [100, 110], SHB: [10, 8], NVL: [20, 25] })))!
  const res = (await chartCompareTool().execute({ from_calls: [ref] }, ctx())) as ToolResult
  expect(res.output).toContain("FPT +10%, SHB -20%, NVL +25%")
  expect((res.chart as { series: { label: string }[] }).series.map((s) => s.label)).toEqual(["FPT", "SHB", "NVL"])
  const two = (await chartCompareTool().execute({ from_calls: [ref], symbols: ["nvl", "FPT"] }, ctx())) as ToolResult
  expect(two.output).toContain("FPT +10%, NVL +25%")
  await expect(chartCompareTool().execute({ from_calls: [ref], symbols: ["VCB"] }, ctx())).rejects.toThrow("no ticker VCB")
  // Một chuỗi kết quả bắt đầu từ 0 (#331): không khuyên truyền percent, thứ mà from_calls bỏ qua.
  const zero = refOf(await callTool(batchTool({ AAA: [0, 5], BBB: [10, 8] })))!
  const refused = await chartCompareTool().execute({ from_calls: [zero] }, ctx()).then(() => "", (e: Error) => e.message)
  expect(refused).toContain("Series AAA")
  expect(refused).toContain('field: "close"')
  expect(refused).not.toContain("percent")
  await expect(chartCompareTool().execute({ from_calls: [ref], symbols: ["FPT"] }, ctx())).rejects.toThrow("2–5 are needed")
})

test("single-symbol results in the batch shape are labelled by their symbol, not the ref", async () => {
  const a = refOf(await callTool(batchTool({ FPT: [100, 110] })))!
  const b = refOf(await callTool(batchTool({ SHB: [10, 8] })))!
  const res = (await chartCompareTool().execute({ from_calls: [a, b] }, ctx())) as ToolResult
  expect(res.output).toContain("FPT +10%, SHB -20%")
  expect(res.output).not.toContain(`${a} +`)
})

test("batch ref: chart_render never draws the first symbol by default; from_symbol or a leading ticker picks one", async () => {
  const ref = refOf(await callTool(batchTool({ FPT: five(100, 1), SHB: five(10, -1), NVL: five(20, 1) })))!
  await expect(render({ kind: "candlestick", from_call: ref })).rejects.toThrow("several tickers: FPT, SHB, NVL")
  const byName = await render({ kind: "candlestick", from_call: ref, symbol: "SHB — 90 ngày" })
  expect((byName.chart as { bars: { c: number }[] }).bars.map((b) => b.c)).toEqual(five(10, -1))
  expect(byName.output).toContain("Drew candles SHB — 90 ngày")
  const explicit = await render({ kind: "line", from_call: ref, from_symbol: "nvl" })
  expect(explicit.chart).toMatchObject({ symbol: "NVL", series: five(20, 1) })
  await expect(render({ kind: "line", from_call: ref, from_symbol: "VCB" })).rejects.toThrow("Tickers in the result: FPT, SHB, NVL")
})

test("a single-symbol ref refuses a display name naming another stored result's symbol, or another from_symbol", async () => {
  const ref = refOf(await callTool(batchTool({ FPT: five(100, 1) })))!
  // Tiêu đề bắt đầu bằng một từ viết tắt, không phải mã cổ phiếu, thì vẫn vẽ.
  for (const symbol of ["KLGD FPT 20 phiên", "LNST FPT theo quý", "ROE FPT", "SHB — 90 ngày", "Giá đóng cửa 2026"]) {
    expect((await render({ kind: "line", from_call: ref, symbol })).chart).toMatchObject({ kind: "line" })
  }
  await expect(render({ kind: "candlestick", from_call: ref, from_symbol: "SHB" })).rejects.toThrow("has no data for SHB")
  // Khi dữ liệu của SHB đã được lưu, "SHB — …" trên ref của FPT chính là lỗi lẫn r38/r39: bị từ chối.
  refOf(await callTool(batchTool({ SHB: five(10, 1) })))
  await expect(render({ kind: "candlestick", from_call: ref, symbol: "SHB — 90 ngày" })).rejects.toThrow(`${ref} holds FPT data`)
  expect((await render({ kind: "candlestick", from_call: ref, symbol: "FPT — 90 ngày" })).chart).toMatchObject({ kind: "candlestick" })
  expect((await render({ kind: "line", from_call: ref, symbol: "SHB so với", from_symbol: "FPT" })).chart).toMatchObject({ kind: "line" })
})

test("a batch of more than five symbols is fully seen; a large nested result is walked quickly", async () => {
  const many = Object.fromEntries(["AAA", "BBB", "CCC", "DDD", "EEE", "FFF"].map((s, i) => [s, five(10 + i, 1)]))
  const ref = refOf(await callTool(batchTool(many)))!
  expect((await render({ kind: "line", from_call: ref, from_symbol: "FFF" })).chart).toMatchObject({ series: five(15, 1) })

  const nest = (depth: number): unknown => (depth === 0 ? [1, 2, 3] : Array.from({ length: 30 }, () => ({ x: 1, child: nest(depth - 1) })))
  const huge: ToolDef = { ...batchTool({}), execute: async () => JSON.stringify({ data: nest(3) }) }
  const deep = refOf(await callTool(huge))!
  const started = Date.now()
  await render({ kind: "line", from_call: deep }).catch(() => undefined)
  expect(Date.now() - started).toBeLessThan(3000)
})

test("% over the period is close to close everywhere: candle summary, candle header and chart_compare agree", async () => {
  // Thanh đầu mở cửa ở 101 nhưng đóng cửa ở 100; giá đóng cửa cuối là 110 → +10%, không phải +8.91%.
  const ref = refOf(await callTool(batchTool({ FPT: [100, 102, 104, 106, 110] })))!
  const candle = await render({ kind: "candlestick", from_call: ref })
  expect(candle.output).toContain("(+10% over the period)")
  const title = buildChart(candle.chart as Parameters<typeof buildChart>[0], 80).title.map((r) => r.text).join("")
  expect(title).toContain("+10.0%")
  const other = refOf(await callTool(batchTool({ SHB: [10, 10, 10, 10, 10] })))!
  expect(((await chartCompareTool().execute({ from_calls: [ref, other] }, ctx())) as ToolResult).output).toContain("FPT +10%")
})

test("bar with a matrix (grouped bars) says which kinds draw several series", async () => {
  await expect(render({ kind: "bar", labels: ["a", "b"], matrix: [[1, 2], [3, 4]] })).rejects.toThrow("takes no matrix. Several tickers over time: kind=multiline")
  await expect(render({ kind: "bar", series: [] })).rejects.toThrow("needs a series of at least 1 columns")
})

test("chart_compare symbols filter the union of refs: r1 holds FPT, r2 holds HPG", async () => {
  const a = refOf(await callTool(batchTool({ FPT: [100, 110] })))!
  const b = refOf(await callTool(batchTool({ HPG: [20, 25] })))!
  const res = (await chartCompareTool().execute({ from_calls: [a, b], symbols: ["FPT", "HPG"] }, ctx())) as ToolResult
  expect(res.output).toContain("FPT +10%, HPG +25%")
  // Chỉ báo những mã mà không ref nào giữ.
  const err = await chartCompareTool()
    .execute({ from_calls: [a, b], symbols: ["FPT", "VCB"] }, ctx())
    .catch((e: Error) => e.message)
  expect(err).toContain("no ticker VCB")
  expect(err).not.toContain("không có mã FPT")
})

test("bar from_call over 200 rows keeps each label with its own value (the last 200)", async () => {
  for (const n of [199, 200, 201, 202, 500]) {
    clearResults()
    const rows = Array.from({ length: n }, (_, i) => ({ ten: `Muc-${String(i + 1).padStart(3, "0")}`, gia_tri: i + 1 }))
    const tool: ToolDef = { ...batchTool({}), execute: async () => JSON.stringify({ data: rows }) }
    const ref = refOf(await callTool(tool))!
    const res = await render({ kind: "bar", from_call: ref, label_field: "ten", field: "gia_tri" })
    const chart = res.chart as { series: number[]; labels: string[] }
    expect(chart.series).toHaveLength(Math.min(n, 200))
    expect(chart.labels).toHaveLength(chart.series.length)
    chart.labels.forEach((label, i) => expect(Number(label.slice(4))).toBe(chart.series[i]!))
    expect(chart.labels.at(-1)).toBe(`Muc-${String(n).padStart(3, "0")}`)
  }
})

test("refs belong to the session they were fetched in; a resumed session never reuses its refs", async () => {
  const { useResultSession } = await import("../src/core/tools/refs")
  try {
    // Session A đã lấy FPT dưới dạng r1 trong một process trước; process này mở B trước.
    useResultSession("B")
    const vcb = refOf(await callTool(candleTool("VCB", [56, 57, 58])))!
    expect(vcb).toBe("r1")
    // Tiếp tục A, có lịch sử nêu r1 (FPT) và r4.
    useResultSession("A", JSON.stringify([{ content: "FPT [ref r1] … [ref r4]" }]))
    await expect(render({ kind: "line", from_call: "r1" })).rejects.toThrow("is no longer in the open session")
    expect(recallResult("r1")).toBeUndefined()
    const next = refOf(await callTool(candleTool("FPT", [100, 101, 102])))!
    expect(next).toBe("r5")
    // Quay lại B, r1 riêng của nó vẫn phân giải được.
    useResultSession("B")
    expect(recallResult("r1")!.text).toContain("VCB")
  } finally {
    clearResults()
  }
})

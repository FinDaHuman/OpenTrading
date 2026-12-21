import { unitsOf } from "../envelope"
import { parseResult, recallResult, storedResults } from "../refs"
import type { ChartBar } from "./data"

/**
 * Lấy dữ liệu biểu đồ ra khỏi một tool result đã lưu (xem refs.ts). Tên trường khác nhau giữa
 * các nguồn upstream (vnstock, Vietstock, DNSE, yfinance), nên mỗi vai trò được tra theo nhiều
 * tên. Không đoán gì cả: khi không có mảng nào phù hợp, lỗi sẽ nói những gì đã tìm thấy.
 */

const ALIASES = {
  open: ["o", "open", "open_price", "openprice", "opening_price"],
  high: ["h", "high", "high_price", "highprice", "highest_price"],
  low: ["l", "low", "low_price", "lowprice", "lowest_price"],
  close: ["c", "close", "close_price", "closeprice", "closing_price", "adj_close", "price", "match_price", "last", "value"],
  volume: ["v", "volume", "vol", "volume_accumulated", "total_volume", "nmvolume", "match_volume"],
  time: ["t", "time", "date", "trading_date", "tradingdate", "d", "datetime", "timestamp", "period", "month", "year"],
  label: ["symbol", "ticker", "code", "name", "label", "organ_name", "industry", "sector", "group", "basket", "asset"],
}

type Row = Record<string, unknown>

const num = (v: unknown) => {
  if (typeof v === "number" && Number.isFinite(v)) return v
  if (typeof v === "string" && v.trim() !== "" && Number.isFinite(Number(v))) return Number(v)
  return undefined
}

function keyOf(row: Row, names: string[], wanted?: string) {
  const keys = Object.keys(row)
  const lower = new Map(keys.map((k) => [k.toLowerCase(), k]))
  if (wanted) return lower.get(wanted.toLowerCase())
  for (const n of names) {
    const k = lower.get(n)
    if (k !== undefined) return k
  }
  return undefined
}

interface Candidate {
  path: string
  rows: Row[] | number[]
  /** Mã của object chứa mảng hoặc của một tổ tiên (`series[i].symbol`, `data.symbol`). */
  symbol?: string
}

/** Các object có thể đặt tên cho các mảng bên dưới chúng; được kiểm tra theo thứ tự này. */
const OWNER_KEYS = ["symbol", "ticker", "code"]
/** Số node được duyệt mỗi kết quả: kết quả sâu, rộng sẽ dừng ở đây thay vì bùng nổ. */
const VISIT_BUDGET = 5000
/** Số phần tử của một mảng được đi vào (một batch có tới chừng này mã sẽ được thấy đầy đủ). */
const WALK_ELEMENTS = 50

/** Có dạng mã chứng khoán (FPT, VN30, BTC-USD), để một `code` ICB dạng số hoặc một chuỗi trạng thái không bao giờ đặt tên cho dữ liệu. */
const TICKER = /^(?=.*[A-Z])[A-Z0-9._-]{2,15}$/i

function ownerSymbol(value: Row, inherited: string | undefined) {
  const k = keyOf(value, OWNER_KEYS)
  const v = k ? value[k] : undefined
  return typeof v === "string" && TICKER.test(v.trim()) ? v.trim().toUpperCase() : inherited
}

/** Mọi mảng object (có chứa số) hoặc mảng số, kèm đường dẫn và mã sở hữu của nó. */
function candidates(value: unknown, path = "", out: Candidate[] = [], depth = 0, symbol?: string, budget = { left: VISIT_BUDGET }): Candidate[] {
  if (depth > 6 || value === null || typeof value !== "object" || budget.left <= 0) return out
  budget.left--
  if (Array.isArray(value)) {
    if (value.length >= 2 && value.every((v) => typeof v === "number")) out.push({ path, rows: value as number[], symbol })
    else {
      const rows = value.filter((v): v is Row => !!v && typeof v === "object" && !Array.isArray(v))
      if (rows.length >= 2 && rows.some((r) => Object.values(r).some((x) => num(x) !== undefined))) out.push({ path, rows, symbol })
      value.slice(0, WALK_ELEMENTS).forEach((v, i) => candidates(v, `${path}[${i}]`, out, depth + 1, symbol, budget))
    }
    return out
  }
  const own = ownerSymbol(value as Row, symbol)
  for (const [k, v] of Object.entries(value)) candidates(v, path ? `${path}.${k}` : k, out, depth + 1, own, budget)
  return out
}

/** Đường dẫn kiểu `a.b[1].c`. */
function at(value: unknown, path: string): unknown {
  let cur = value
  for (const part of path.match(/[^.[\]]+/g) ?? []) {
    if (cur === null || typeof cur !== "object") return undefined
    cur = Array.isArray(cur) && /^\d+$/.test(part) ? cur[Number(part)] : (cur as Record<string, unknown>)[part]
  }
  return cur
}

const isoDay = (v: unknown) => {
  if (typeof v === "number") {
    const ms = v > 1e12 ? v : v > 1e9 ? v * 1000 : undefined
    return ms ? new Date(ms).toISOString().slice(0, 10) : String(v)
  }
  const s = String(v ?? "").trim()
  return /^\d{4}-\d{2}-\d{2}/.test(s) ? s.slice(0, 10) : s
}

export interface Extracted {
  ref: string
  tool: string
  path: string
  /** Mã được nêu trong kết quả, nếu có (data.symbol, symbol của một hàng…). */
  symbol?: string
  bars?: ChartBar[]
  series?: number[]
  times?: string[]
  labels?: string[]
  /** Giá đóng cửa tăng so với hàng trước (cột khối lượng đỏ/xanh). */
  dirs?: boolean[]
  /** Trường mà chuỗi được lấy từ đó. */
  field?: string
  /** Đơn vị của trường được vẽ (close đối với nến) theo cách diễn đạt của server, lấy từ `units` của envelope (#329). */
  unit?: string
}

export interface ExtractOptions {
  /** Đường dẫn dạng chấm của mảng bên trong kết quả (khi kết quả chứa nhiều mảng). */
  path?: string
  /** Trường số cho biểu đồ một chuỗi (mặc định: trường close/price/value). */
  field?: string
  /** Trường văn bản đặt tên cho mỗi hàng (nhãn của bar/pie). */
  labelField?: string
  /** Cần OHLC (biểu đồ nến). */
  ohlc?: boolean
  /** Mã cần đọc từ một kết quả chứa nhiều mã (một batch); được đối chiếu với dữ liệu. */
  symbol?: string
  /**
   * Tên hiển thị mà model đặt cho biểu đồ ("SHB — 90 ngày"). Một mã ở đầu sẽ chọn
   * mã đó từ một batch, và không được nêu một mã khác với mã của dữ liệu.
   */
  hint?: string
}

function symbolOf(value: unknown, rows: Row[]) {
  const top = value as { symbol?: unknown; data?: { symbol?: unknown } } | undefined
  const direct = top?.data?.symbol ?? top?.symbol
  if (typeof direct === "string") return direct.toUpperCase()
  const k = rows[0] ? keyOf(rows[0], ["symbol", "ticker"]) : undefined
  const first = k ? rows[0]![k] : undefined
  return typeof first === "string" && rows.every((r) => r[k!] === first) ? first.toUpperCase() : undefined
}

/** Từ đầu tiên có dạng mã chứng khoán của một tên hiển thị ("SHB — 90 ngày" → SHB). */
export function leadingTicker(hint: string | undefined) {
  const m = /^\s*((?=[A-Z0-9]*[A-Z])[A-Z0-9]{3,10})(?![\p{L}\p{N}])/u.exec(hint ?? "")
  return m?.[1]
}

interface Located {
  stored: { tool: string; text: string }
  value: unknown
  all: Candidate[]
  /** Các mảng phù hợp cho biểu đồ, dài nhất trước. */
  pool: Candidate[]
}

function locate(ref: string, ohlc: boolean | undefined): Located {
  const stored = recallResult(ref)
  if (!stored) {
    throw new Error(`Result "${ref}" is no longer in the open session. Call the data tool again and use the new ref.`)
  }
  const value = parseResult(stored.text)
  if (value === undefined) throw new Error(`Result ${ref} (${stored.tool}) is not JSON; no numbers can be extracted.`)
  const all = candidates(value)
  const objectArrays = all.filter((c) => typeof c.rows[0] === "object")
  const withOhlc = objectArrays.filter((c) => {
    const r = c.rows[0] as Row
    return keyOf(r, ALIASES.open) && keyOf(r, ALIASES.high) && keyOf(r, ALIASES.low) && keyOf(r, ALIASES.close)
  })
  const pool = (ohlc ? withOhlc : withOhlc.length > 0 ? withOhlc : all).slice().sort((a, b) => b.rows.length - a.rows.length)
  return { stored, value, all, pool }
}

/** Các mã riêng biệt sở hữu các mảng ứng viên, theo thứ tự trong kết quả. */
function symbolsIn(pool: Candidate[]) {
  return [...new Set(pool.map((c) => c.symbol).filter((s): s is string => !!s))]
}

/** Các mã mà một kết quả đã lưu có dữ liệu (nhiều mã = một batch). */
export function refSymbols(ref: string, opts: { ohlc?: boolean } = {}): string[] {
  const { pool } = locate(ref, opts.ohlc)
  return symbolsIn(pool.slice().sort((a, b) => a.path.localeCompare(b.path, undefined, { numeric: true })))
}

/** Đơn vị mà `units` gán cho một trường; key "bid_price_N" đại diện cho bid_price_1, bid_price_2… */
function unitFor(units: Map<string, string>, field: string | undefined) {
  if (!field) return undefined
  // Key của hàng được so khớp không phân biệt hoa thường (keyOf), nên đơn vị cũng vậy: "Close" là "close".
  field = field.toLowerCase()
  const exact = units.get(field)
  if (exact !== undefined) return exact
  for (const [name, unit] of units) {
    const stem = name.endsWith("_n") ? name.slice(0, -1) : undefined
    if (stem && field.startsWith(stem) && /^\d+$/.test(field.slice(stem.length))) return unit
  }
  return undefined
}

/** Resolve `ref` và đọc mảng mà biểu đồ cần. Nếu không được thì throw một lỗi dễ đọc. */
export function extractFromRef(ref: string, opts: ExtractOptions = {}): Extracted {
  const { stored, value, all, pool } = locate(ref, opts.ohlc)
  let chosen: Candidate | undefined
  if (opts.path) {
    const picked = at(value, opts.path)
    chosen = all.find((c) => c.path === opts.path) ?? (Array.isArray(picked) ? candidates(picked, opts.path)[0] : undefined)
    if (!chosen) throw new Error(`No data array at "${opts.path}" in ${ref}. Present: ${all.map((c) => `${c.path || "(root)"} (${c.rows.length})`).join(", ") || "none"}.`)
  } else {
    const known = symbolsIn(pool)
    // Trong một batch, một tên hiển thị bắt đầu bằng một trong các mã của nó sẽ chọn mã đó ("SHB — 90 ngày").
    const lead = leadingTicker(opts.hint)
    const wanted = opts.symbol?.trim().toUpperCase() || (known.length > 1 && lead && known.includes(lead) ? lead : undefined)
    if (wanted && known.length > 0) {
      chosen = pool.find((c) => c.symbol === wanted)
      if (!chosen) {
        throw new Error(`Result ${ref} has no data for ${wanted}. Tickers in the result: ${known.join(", ")} — choose with from_symbol.`)
      }
    } else if (known.length > 1) {
      // Một batch: lấy mảng dài nhất sẽ âm thầm vẽ mã đầu tiên.
      throw new Error(`Result ${ref} holds several tickers: ${known.join(", ")}. Choose one with from_symbol (e.g. from_symbol: "${known[0]}").`)
    } else chosen = pool[0]
  }
  if (!chosen) {
    throw new Error(
      opts.ohlc
        ? `Result ${ref} (${stored.tool}) has no open/high/low/close candle array. Use another kind (line) or call a candle tool.`
        : `Result ${ref} (${stored.tool}) has no numeric array to draw.`,
    )
  }
  const base = { ref, tool: stored.tool, path: chosen.path || "(root)" }
  if (typeof chosen.rows[0] === "number") {
    // Một cột số được đặt tên theo key của nó: "data.close" → close.
    const unit = unitFor(unitsOf(value), chosen.path.match(/([^.[\]]+)$/)?.[1])
    return { ...base, series: chosen.rows as number[], ...(unit !== undefined ? { unit } : {}) }
  }

  let rows = chosen.rows as Row[]
  const sample = rows[0]!
  const timeKey = keyOf(sample, ALIASES.time)
  // Một số nguồn liệt kê mới nhất trước: biểu đồ đọc từ trái (cũ) sang phải (mới).
  if (timeKey && rows.length > 1 && String(rows[0]![timeKey]) > String(rows[rows.length - 1]![timeKey])) rows = [...rows].reverse()
  const times = timeKey ? rows.map((r) => isoDay(r[timeKey])) : undefined
  const symbol = chosen.symbol ?? symbolOf(value, rows)
  checkSymbol(ref, symbol, opts)
  const units = unitsOf(value)

  if (opts.ohlc) {
    const [o, h, l, c] = [ALIASES.open, ALIASES.high, ALIASES.low, ALIASES.close].map((a) => keyOf(sample, a)!)
    const v = keyOf(sample, ALIASES.volume)
    const bars: ChartBar[] = []
    const barTimes: string[] = []
    rows.forEach((r, i) => {
      const bar = { o: num(r[o!]), h: num(r[h!]), l: num(r[l!]), c: num(r[c!]) }
      if (bar.o === undefined || bar.h === undefined || bar.l === undefined || bar.c === undefined) return
      const vol = v ? num(r[v]) : undefined
      bars.push({ o: bar.o, h: bar.h, l: bar.l, c: bar.c, ...(vol !== undefined ? { v: vol } : {}) })
      if (times) barTimes.push(times[i]!)
    })
    const unit = unitFor(units, c)
    return { ...base, symbol, bars, ...(times ? { times: barTimes } : {}), ...(unit !== undefined ? { unit } : {}) }
  }

  const fieldKey = keyOf(sample, ALIASES.close, opts.field) ?? (opts.field ? undefined : Object.keys(sample).find((k) => k !== timeKey && num(sample[k]) !== undefined))
  if (!fieldKey) {
    const numeric = Object.keys(sample).filter((k) => num(sample[k]) !== undefined)
    throw new Error(`No field "${opts.field}" in ${ref}. Numeric fields: ${numeric.join(", ") || "none"}.`)
  }
  const labelKey = keyOf(sample, ALIASES.label, opts.labelField)
  const series: number[] = []
  const labels: string[] = []
  const kept: string[] = []
  const closeKey = keyOf(sample, ALIASES.close)
  const closes: number[] = []
  rows.forEach((r, i) => {
    const y = num(r[fieldKey])
    if (y === undefined) return
    series.push(y)
    if (labelKey) labels.push(String(r[labelKey] ?? ""))
    if (times) kept.push(times[i]!)
    if (closeKey) closes.push(num(r[closeKey]) ?? NaN)
  })
  const dirs = closes.length === series.length && closes.every(Number.isFinite) ? closes.map((c, i) => i === 0 || c >= closes[i - 1]!) : undefined
  const unit = unitFor(units, fieldKey)
  return {
    ...base,
    symbol,
    series,
    field: fieldKey,
    ...(times ? { times: kept } : {}),
    ...(labelKey ? { labels } : {}),
    ...(dirs ? { dirs } : {}),
    ...(unit !== undefined ? { unit } : {}),
  }
}

/**
 * Mã của dữ liệu phải là mã mà model đã nêu: `from_symbol`, hoặc một mã đứng đầu
 * tên hiển thị. Không khớp nghĩa là biểu đồ sẽ hiển thị số liệu của mã này dưới tên của mã khác.
 */
function checkSymbol(ref: string, symbol: string | undefined, opts: ExtractOptions) {
  if (!symbol) return
  const named = opts.symbol?.trim().toUpperCase()
  if (named) {
    if (named !== symbol) throw new Error(`Result ${ref} holds ${symbol} data, not ${named}. Use the ref of the call that fetched ${named}.`)
    return
  }
  // Chỉ một token là mã của một kết quả đã lưu khác mới được tính: tiêu đề biểu đồ thường bắt đầu
  // bằng KLGD, LNST, ROE, EPS…, vốn không phải mã chứng khoán.
  const lead = leadingTicker(opts.hint)
  if (lead && lead !== symbol && otherRefHolds(lead, ref)) {
    throw new Error(
      `The chart title starts with "${lead}" but ${ref} holds ${symbol} data. Use the ref for ${lead}, or if "${lead}" is not a ticker, pass from_symbol: "${symbol}".`,
    )
  }
}

/**
 * Mọi chuỗi mà một kết quả chứa, mỗi mã một chuỗi (một batch cho nhiều chuỗi), để so sánh.
 * `symbols` chỉ giữ những mã đó; một kết quả không có mã sẽ cho đúng một chuỗi của nó.
 */
export function extractAllFromRef(ref: string, opts: { field?: string; symbols?: string[] } = {}): Extracted[] {
  const known = refSymbols(ref)
  const wanted = opts.symbols?.map((s) => s.trim().toUpperCase()).filter(Boolean)
  if (known.length <= 1) {
    const one = extractFromRef(ref, { field: opts.field })
    if (wanted?.length && one.symbol && !wanted.includes(one.symbol)) {
      throw new Error(`Result ${ref} holds ${one.symbol} data and has no ${wanted.join(", ")}.`)
    }
    return [one]
  }
  const picked = wanted?.length ? known.filter((s) => wanted.includes(s)) : known
  const missing = wanted?.filter((s) => !known.includes(s)) ?? []
  if (missing.length > 0) throw new Error(`Result ${ref} has no ticker ${missing.join(", ")}. Tickers present: ${known.join(", ")}.`)
  return picked.map((symbol) => extractFromRef(ref, { field: opts.field, symbol }))
}

/** Các mã của mỗi kết quả đã lưu, được parse một lần cho mỗi kết quả. */
const symbolCache = new Map<string, string[]>()

/** Liệu một kết quả đã lưu khác `ref` có chứa dữ liệu cho `symbol` hay không. */
function otherRefHolds(symbol: string, ref: string) {
  for (const stored of storedResults()) {
    if (stored.ref === ref) continue
    const key = `${stored.ref}@${stored.at}:${stored.text.length}`
    let symbols = symbolCache.get(key)
    if (!symbols) {
      const value = parseResult(stored.text)
      symbols = value === undefined ? [] : symbolsIn(candidates(value))
      if (symbolCache.size > 200) symbolCache.clear()
      symbolCache.set(key, symbols)
    }
    if (symbols.includes(symbol)) return true
  }
  return false
}

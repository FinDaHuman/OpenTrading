/**
 * Đơn vị cho các nguồn tài chính (financial-source.ts): một giá trị là một số theo đơn vị cơ sở kèm các chiều (dimension) mà nó mang
 * ({đồng: 1, "cổ phiếu": -1} cho một mức giá). Cộng hai giá trị khác chiều, hoặc
 * quy đổi sang một đơn vị thuộc chiều khác, là lỗi: đó chính là lỗi "lệch đơn vị"
 * mà model mắc phải khi tính tay (giá theo nghìn đồng đặt cạnh EPS theo đồng, tỷ đặt cạnh nghìn tỷ).
 *
 * Chuỗi đơn vị là các chuỗi do data server công bố (`units` trong envelope, units.py):
 * "nghìn đồng/cổ phiếu (64,27 = 64.270 đ)", "đồng", "cổ phiếu", "điểm", "%". Phần ghi chú trong ngoặc bị
 * bỏ đi; "A/B" là phép chia; "A*B" hoặc "A·B" là phép nhân; một từ chỉ độ lớn đứng đầu sẽ nhân hệ số.
 */

export type Dims = Record<string, number>

export interface Unit {
  /** Số đơn vị cơ sở trong một đơn vị này: 1 tỷ đồng = 1e9 đồng. */
  factor: number
  dims: Dims
}

/** Dài nhất đứng trước, để "nghìn tỷ" không bị đọc thành "nghìn". */
const MAGNITUDES: [string, number][] = [
  ["nghìn tỷ", 1e12],
  ["ngàn tỷ", 1e12],
  ["triệu tỷ", 1e15],
  ["nghìn", 1e3],
  ["ngàn", 1e3],
  ["triệu", 1e6],
  ["tỷ", 1e9],
  ["tỉ", 1e9],
  ["trăm", 1e2],
  ["k", 1e3],
  ["m", 1e6],
  ["bn", 1e9],
]

/** Các tên của một đơn vị cơ sở, tất cả đều được đọc như tên đầu tiên. */
const BASES: [string, string[]][] = [
  ["đồng", ["đồng", "đ", "₫", "vnd", "vnđ", "dong"]],
  ["cổ phiếu", ["cổ phiếu", "cp", "cổ", "share", "shares"]],
  ["điểm", ["điểm", "point", "points", "pt", "pts"]],
  ["usd", ["usd", "$", "đô", "đô la"]],
  ["ngày", ["ngày", "day", "days"]],
  ["năm", ["năm", "year", "years"]],
  ["quý", ["quý", "quarter", "quarters"]],
  ["tháng", ["tháng", "month", "months"]],
]

/** Số thuần: "lần" là bội số (P/E 12 lần), "%" là một phần trăm. */
const DIMENSIONLESS: Record<string, number> = { "": 1, lần: 1, "tỷ lệ": 1, "tỉ lệ": 1, dimensionless: 1, unitless: 1, ratio: 1, fraction: 1, x: 1, "%": 0.01, "điểm %": 0.01, "điểm phần trăm": 0.01, "phần trăm": 0.01, bps: 0.0001 }

const norm = (s: string) => s.normalize("NFC").toLowerCase().replace(/\s+/g, " ").trim()

function baseOf(word: string): string | undefined {
  for (const [base, names] of BASES) if (names.includes(word)) return base
  return undefined
}

/** Một thừa số của đơn vị: "tỷ đồng", "cổ phiếu", "%". */
function term(raw: string): Unit {
  const aliases: Record<string, string> = {
    vndbn: "tỷ đồng",
    vndmn: "triệu đồng",
    vndk: "nghìn đồng",
    kvnd: "nghìn đồng",
    "kđ": "nghìn đồng",
    "vnd/share": "đồng/cổ phiếu",
    "vnd/cổ phiếu": "đồng/cổ phiếu",
    "billion vnd": "tỷ đồng",
    "million vnd": "triệu đồng",
  }
  const text = aliases[norm(raw)] ?? norm(raw)
  if (text in DIMENSIONLESS) return { factor: DIMENSIONLESS[text]!, dims: {} }
  for (const [word, scale] of MAGNITUDES) {
    if (text === word) return { factor: scale, dims: {} }
    if (text.startsWith(`${word} `)) {
      const rest = term(text.slice(word.length + 1))
      return { factor: rest.factor * scale, dims: rest.dims }
    }
  }
  const base = baseOf(text)
  if (base) return { factor: 1, dims: { [base]: 1 } }
  // Một đơn vị mà file này không biết vẫn phải khớp với chính nó: "lượt", "hợp đồng".
  return { factor: 1, dims: { [text]: 1 } }
}

const combine = (a: Dims, b: Dims, sign: 1 | -1): Dims => {
  const out: Dims = { ...a }
  for (const [k, v] of Object.entries(b)) {
    out[k] = (out[k] ?? 0) + sign * v
    if (out[k] === 0) delete out[k]
  }
  return out
}

export function parseUnit(raw: string | undefined): Unit {
  if (raw === undefined) return { factor: 1, dims: {} }
  // "nghìn đồng/cổ phiếu (64,27 = 64.270 đ)": phần ghi chú chỉ để giải thích, không thuộc về đơn vị.
  const text = raw.replace(/\([^)]*\)/g, " ").trim()
  const [top = "", ...below] = text.split("/")
  let unit: Unit = { factor: 1, dims: {} }
  for (const part of top.split(/[*·×]/)) {
    const t = term(part)
    unit = { factor: unit.factor * t.factor, dims: combine(unit.dims, t.dims, 1) }
  }
  for (const part of below) {
    const t = term(part)
    unit = { factor: unit.factor / t.factor, dims: combine(unit.dims, t.dims, -1) }
  }
  return unit
}

export const sameDims = (a: Dims, b: Dims) => {
  const keys = new Set([...Object.keys(a), ...Object.keys(b)])
  for (const k of keys) if ((a[k] ?? 0) !== (b[k] ?? 0)) return false
  return true
}

export const mulDims = (a: Dims, b: Dims) => combine(a, b, 1)
export const divDims = (a: Dims, b: Dims) => combine(a, b, -1)
export const powDims = (a: Dims, n: number): Dims => Object.fromEntries(Object.entries(a).map(([k, v]) => [k, v * n]))

/** "đồng/cổ phiếu", "đồng·cổ phiếu", "" cho số thuần. */
export function describeDims(dims: Dims): string {
  const fmt = (k: string, v: number) => (Math.abs(v) === 1 ? k : `${k}^${Math.abs(v)}`)
  const top = Object.entries(dims).filter(([, v]) => v > 0).map(([k, v]) => fmt(k, v))
  const bottom = Object.entries(dims).filter(([, v]) => v < 0).map(([k, v]) => fmt(k, v))
  if (top.length === 0 && bottom.length === 0) return ""
  return `${top.join("·") || "1"}${bottom.length ? `/${bottom.join("/")}` : ""}`
}

/** Cùng chiều khi bỏ qua mẫu số theo cổ phiếu ("nghìn đồng" so với "nghìn đồng/cổ phiếu" cho một mức giá). */
export const samePerShare = (a: Dims, b: Dims) => {
  const x = { ...a }, y = { ...b }
  delete x["cổ phiếu"]
  delete y["cổ phiếu"]
  return sameDims(x, y)
}

/** Chỉ một từ chỉ độ lớn ("k", "nghìn", "tỷ"): một hệ số không có đơn vị. */
export const isMagnitude = (raw: string) => MAGNITUDES.some(([word]) => word === norm(raw))

/** Đơn vị dài nhất mà biểu đồ hiển thị (schema `unit` của chart_render). */
const MAX_CHART_UNIT = 10

/**
 * Một đơn vị của server đủ ngắn cho tiêu đề và phần tóm tắt của biểu đồ (#329): "nghìn đồng/cổ phiếu
 * (64,27 = 64.270 đ)" → "nghìn đ", "cổ phiếu" → "cp". Mẫu số theo cổ phiếu bị bỏ (biểu đồ
 * giá không cần "/cp"). Là undefined khi chuỗi chứa nhiều đơn vị ("…; chỉ số (VNINDEX): điểm") hoặc
 * vẫn quá dài: không có đơn vị còn tốt hơn một đơn vị bị cắt cụt.
 */
export function shortUnit(raw: string): string | undefined {
  if (raw.includes(";")) return undefined
  // So khớp không phân biệt hoa thường, hiển thị theo chữ hoa của server ("USD" vẫn là "USD").
  const text = raw
    .replace(/\([^)]*\)/g, " ")
    .normalize("NFC")
    .replace(/\s+/g, " ")
    .trim()
    .replace(/\s*\/\s*cổ phiếu$/iu, "")
    .replace(/cổ phiếu/giu, "cp")
    .replace(/(^|[\s/])đồng(?=[\s/]|$)/giu, "$1đ")
    .trim()
  return text && text.length <= MAX_CHART_UNIT ? text : undefined
}

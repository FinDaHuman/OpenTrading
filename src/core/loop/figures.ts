/**
 * Các con số của một câu trả lời và các số liệu harness đã lấy về: bộ chấm điểm eval, stop
 * gate và phép đo theo từng lượt đều đọc chúng theo cùng một cách.
 */

export interface Figure {
  /** Như khi được viết. */
  text: string
  /** Mọi giá trị nó có thể mang nghĩa: "16.800" là 16800 trong tiếng Việt và 16.8 trong JSON. */
  values: number[]
  /** Số chữ số thập phân của mỗi cách đọc, theo thứ tự `values`: "57.000" đọc là 57 nghĩa là được viết tới 3 chữ số. */
  decimals: number[]
  /** Số mà con số được viết đã được nhân với để ra `values` ("nghìn tỷ" được đọc theo đơn vị tỷ: 1000). */
  scale?: number
  unit?: "%" | "đ" | "tỷ" | "triệu" | "nghìn" | "lần"
  /** Được đánh dấu là phép tính của chính model (prompts/citations.md). */
  derived: boolean
  /** Dòng chứa nó: một nhãn có thể yêu cầu con số của một hàng cụ thể. */
  line: string
}

const B = String.raw`(?<![\p{L}\p{N}])`
const E = String.raw`(?![\p{L}\p{N}])`
/** "tính từ đầu năm" nghĩa là "since": một khoảng thời gian, không phải phép tính. */
export const DERIVED = new RegExp(String.raw`${B}(tự tính|tính từ(?!\s+(đầu|đáy|đỉnh|cuối|ngày|năm|tháng|quý|phiên|lúc|khi|thời|\d{1,2}\/)))${E}`, "iu")
const DATES = /(?<![\d.,/-])\d{1,2}[/.-]\d{1,2}[/.-]\d{2,4}(?![\d/-])|(?<![\d.,/])\d{1,2}\/\d{4}(?!\d)|(?<![\d.,:])\d{1,2}:\d{2}(?![\d:])/g
const PERIODS = /\b[QH]\d(?:\/\d{2,4})?\b|\b(?:quý|năm|tháng|phiên|ngày)\s+\d+/giu
/**
 * Một con số và đơn vị của nó. "2,49T" là một nghìn tỷ đồng ("nghìn tỷ") theo cách người viết tài chính viết tắt:
 * chỉ ngay sau một số thập phân và không đứng trước chữ cái, chữ số hay "+" nào ("T+2", "T3" thì không phải).
 */
const FIGURE = /(?<![\p{L}\d.,])(\d{1,3}(?:[.,]\d{3})+(?!\d)(?:[.,]\d+)?|\d+[.,]\d+|\d+)(?:\s*(%|đồng|đ(?!\p{L})|nghìn tỷ|tỷ|triệu|nghìn|lần)|(?<=[.,]\d+)(T)(?![\p{L}\p{N}+]))?/gu
/** Một số nguyên không có đơn vị thường là số đếm hoặc tiêu đề, không phải dữ liệu thị trường. */
const isFigure = (token: string, unit: string | undefined) => unit !== undefined || /[.,]/.test(token)

function readings(token: string) {
  const groups = token.split(/[.,]/)
  const tail = groups.at(-1) ?? ""
  if (groups.length === 1) return { values: [Number(token)], decimals: [0] }
  const decimal = Number(`${groups.slice(0, -1).join("")}.${tail}`)
  const grouped = groups.slice(1).every((g) => g.length === 3)
  return grouped ? { values: [Number(groups.join("")), decimal], decimals: [0, tail.length] } : { values: [decimal], decimals: [tail.length] }
}

const unitOf = (raw: string | undefined): Figure["unit"] => {
  if (!raw) return undefined
  if (raw === "đồng" || raw === "đ") return "đ"
  return (raw === "nghìn tỷ" ? "tỷ" : raw) as Figure["unit"]
}

export function answerFigures(text: string): Figure[] {
  const figures: Figure[] = []
  for (const line of text.normalize("NFC").split("\n")) {
    const derived = DERIVED.test(line)
    const plain = line.replace(DATES, " ").replace(PERIODS, " ")
    for (const match of plain.matchAll(FIGURE)) {
      const [whole, token, written, trillion] = match
      const unit = trillion ? "nghìn tỷ" : written
      if (!token || !isFigure(token, unit)) continue
      const { values, decimals } = readings(token)
      // Đọc theo đơn vị tỷ, nên phần làm tròn mà câu trả lời viết ("95,8") cũng rộng hơn 1000 lần.
      const scale = unit === "nghìn tỷ" ? 1000 : 1
      figures.push({ text: whole.trim(), values: values.map((v) => v * scale), decimals, scale, unit: unitOf(unit), derived, line })
    }
  }
  return figures
}

const REF = /^\[ref r\d+\]\s*/
/** Các dòng thông báo mà harness đặt trước một kết quả: `[Dữ liệu một phần] …`. */
const NOTICES = /^(?:\[[^\]\n]*\p{L}[^\n]*\n)+(?=\[ref |[[{])/u
/** Dòng nguồn sau một kết quả web hoặc MCP (`provenanceOf`): có nó thì JSON không parse được. */
const SOURCE_LINE = /\n\[(?:Source|Nguồn): [^\n]*\]\s*$/u
/** Các con số của JSON quá dài để parse toàn bộ, hoặc của văn bản thường. */
const JSON_NUMBER = /-?\d+(?:\.\d+)?(?:[eE][+-]?\d+)?/g
/**
 * Các con số theo cách một trang web tiếng Việt viết: 1.234,5 và 24,1. Báo cáo của subagent cũng
 * nhóm bằng dấu phẩy ("90,300đ", "53,442 tỷ"): giữ cả hai cách đọc, như với một câu trả lời. Một nhóm ba
 * chữ số phải kết thúc ở đó: "6,9034" là số thập phân, không phải 6,903 và một số 4 lạc (MyToDoList 43j).
 */
const VIETNAMESE_NUMBER = /\d{1,3}(?:\.\d{3})+(?!\d)(?:,\d+)?|\d{1,3}(?:,\d{3})+(?!\d)(?:\.\d+)?|\d+,\d{1,2}(?!\d)|(?<![\d.,])\d{1,3},\d{4,}(?![\d.,])/g

/** Nội dung của một chuỗi literal JSON, chuỗi cuối có thể bị cắt trước dấu ngoặc kép đóng. */
const JSON_STRING = /"((?:[^"\\]|\\.)*)(?:"|$)/g

function scan(text: string, out: Set<number>) {
  for (const match of text.matchAll(JSON_NUMBER)) out.add(Number(match[0]))
  for (const match of text.matchAll(VIETNAMESE_NUMBER)) for (const value of readings(match[0]).values) out.add(value)
}

function walk(value: unknown, out: Set<number>) {
  if (typeof value === "number") out.add(value)
  // Số viết bằng chữ cũng được tính: văn bản của một message, một ghi chú trong kết quả.
  else if (typeof value === "string") scan(value, out)
  else if (Array.isArray(value)) for (const item of value) walk(item, out)
  else if (value && typeof value === "object") for (const item of Object.values(value)) walk(item, out)
}

/** Các con số của một tool result. JSON được đọc như JSON, nên `[64.27,64.5]` vẫn là hai số. */
export function sourceNumbers(text: string): Set<number> {
  const out = new Set<number>()
  // Dòng nguồn được xử lý trước: nếu không, một dòng "[ref r2] {…}" cũng bị đọc như một dòng thông báo.
  const body = text.replace(SOURCE_LINE, "").replace(NOTICES, "").replace(REF, "")
  try {
    walk(JSON.parse(body), out)
    return out
  } catch {}
  // Kết quả bị cắt thì không parse được. Nó vẫn là văn bản JSON, trong đó "64.27,64.5" là hai số
  // và không được đọc thêm thành số tiếng Việt 6.427,64.
  if (/^\s*[[{]/.test(body)) {
    for (const match of body.matchAll(JSON_NUMBER)) out.add(Number(match[0]))
    // Tuy vậy các giá trị chuỗi của nó vẫn là văn bản: một kết quả web_search bị cắt chứa "23,1%" trong một
    // chuỗi, và chỉ đọc số JSON khiến nó thành 23 và 1 (08/11, lần chạy thật). Chuỗi cuối cùng
    // có thể bị cắt trước dấu ngoặc kép đóng.
    for (const match of body.matchAll(JSON_STRING)) scan(match[1]!, out)
  } else scan(body, out)
  return out
}

/** Các con số được nêu mà không có trong `numbers`: thứ mà lượt không thể đọc được ở bất cứ đâu. */
export const ungroundedFigures = (text: string, numbers: Set<number>) =>
  answerFigures(text)
    .filter((f) => !f.derived && !tracesTo(f, numbers))
    .map((f) => f.text)

/** Một tool có thể đưa ra tỷ lệ hoặc hàng nghìn trong khi câu trả lời viết phần trăm hoặc đồng. */
const SCALES = [1, 100, 0.01, 1e3, 1e-3, 1e6, 1e-6, 1e9, 1e-9]

/** `value` có phải là một trong `numbers` ở một thang đo thông dụng hay không, trong phạm vi `near`. */
export function valueTracesTo(value: number, near: number, numbers: Set<number>, scales: readonly number[] = SCALES) {
  for (const number of numbers) {
    // "giảm 3,2%" viết dấu bằng chữ.
    if (scales.some((scale) => Math.abs(Math.abs(number) * scale - value) <= near)) return true
  }
  return false
}

/** `figure` có phải là một trong `numbers` ở một thang đo thông dụng hay không, làm tròn theo cách câu trả lời viết. */
export function tracesTo(figure: Figure, numbers: Set<number>) {
  return figure.values.some((value, i) => valueTracesTo(value, 0.5 * 10 ** -(figure.decimals[i] ?? 0) * (figure.scale ?? 1) + 1e-9, numbers))
}

const UNIT_VALUE: Partial<Record<NonNullable<Figure["unit"]>, number>> = { tỷ: 1e9, triệu: 1e6, nghìn: 1e3 }

/** Mọi giá trị thuần mà một con số có thể mang nghĩa, đã áp đơn vị: "2,5 tỷ" là 2.5e9. */
export const plainValues = (figure: Figure) => figure.values.map((v) => v * (figure.unit ? (UNIT_VALUE[figure.unit] ?? 1) : 1))

/** Các mức giá của một kết quả mà `units` nói là tính bằng nghìn đồng. */
export function thousandDongPrices(text: string): Set<number> {
  const out = new Set<number>()
  let parsed: unknown
  try {
    parsed = JSON.parse(text.replace(REF, ""))
  } catch {
    return out
  }
  const units = (parsed as { units?: Record<string, unknown> } | null)?.units
  if (!units || typeof units !== "object") return out
  const fields = new Set(
    Object.entries(units)
      .filter(([, unit]) => typeof unit === "string" && unit.startsWith("nghìn đồng"))
      .flatMap(([names]) => names.split(",").map((name) => name.trim())),
  )
  const visit = (value: unknown) => {
    if (Array.isArray(value)) value.forEach(visit)
    else if (value && typeof value === "object") {
      for (const [key, item] of Object.entries(value)) {
        if (fields.has(key) && typeof item === "number") out.add(item)
        else visit(item)
      }
    }
  }
  visit((parsed as { data?: unknown }).data)
  return out
}

/**
 * Một mức giá chép theo đơn vị nghìn đồng nhưng viết thành đồng: "62,2 đ" thay cho 62,200 đ, lỗi 1000×
 * mà bước kiểm tra thang đo không thấy được, vì cả hai cách đọc đều khớp.
 */
export function wrongDong(figures: Figure[], prices: Set<number>) {
  // Cách đọc đầu tiên là cách một câu trả lời tiếng Việt muốn nói: "62.200 đ" không phải là 62.2.
  return figures.filter((f) => f.unit === "đ" && f.values[0]! < 1000 && prices.has(f.values[0]!))
}

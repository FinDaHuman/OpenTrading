/**
 * Các thanh vẽ bằng ký tự khối, dưới dạng các span mà một <text> render: thuần (pure), nên được test riêng.
 *
 *   stacked   ███████▇▇▇▇▇▇▅▅▅▅▅▅▅▅▅   các phần của một tổng thể, mỗi phần một màu (mọi phần khác 0 có một ô)
 *   gauge     ███░░░░░░░░░░░░│░░░▒▒   đã dùng / còn trống / một vạch đánh dấu / một đoạn đuôi dành riêng
 *   mini      ████▋                  một giá trị so với giá trị lớn nhất, theo phần tám của một ô
 */

export interface Span {
  text: string
  fg: string
}

export interface Part {
  value: number
  fg: string
  /** Ký tự tô (mặc định █). */
  ch?: string
}

/**
 * Số ô cho mỗi phần theo phương pháp phần dư lớn nhất, tổng bằng `cells`; một phần lớn hơn 0 có ít nhất một ô
 * khi còn ô để chia (một system prompt 13k vẫn được thấy bên cạnh 900k lịch sử).
 */
export function allocate(values: number[], cells: number): number[] {
  const total = values.reduce((n, v) => n + Math.max(0, v), 0)
  if (cells <= 0 || total <= 0) return values.map(() => 0)
  const exact = values.map((v) => (Math.max(0, v) / total) * cells)
  const out = exact.map(Math.floor)
  // Các phần nhỏ nhất trước: mọi phần khác 0 đều hiện ra.
  for (const i of values.map((_, i) => i).sort((a, b) => exact[a]! - exact[b]!)) {
    if (values[i]! > 0 && out[i] === 0 && out.reduce((n, c) => n + c, 0) < cells) out[i] = 1
  }
  let left = cells - out.reduce((n, c) => n + c, 0)
  // Các ô mà làm tròn còn dư được chia cho các phần dư lớn nhất…
  while (left > 0) {
    let best = 0
    for (let i = 1; i < out.length; i++) if (exact[i]! - out[i]! > exact[best]! - out[best]!) best = i
    out[best]!++
    left--
  }
  // …và các ô mà mức sàn một ô đã lấy được trả lại từ các phần rộng nhất.
  while (left < 0) {
    let widest = 0
    for (let i = 1; i < out.length; i++) if (out[i]! > out[widest]!) widest = i
    if (out[widest]! <= 1) break
    out[widest]!--
    left++
  }
  return out
}

/** Gộp các phần tử kề nhau cùng màu để một <text> có ít span. */
function merge(spans: Span[]): Span[] {
  const out: Span[] = []
  for (const s of spans) {
    if (!s.text) continue
    const last = out.at(-1)
    if (last && last.fg === s.fg) last.text += s.text
    else out.push({ ...s })
  }
  return out
}

/** Các phần của một tổng thể trải trên `cells`. */
export function stacked(parts: Part[], cells: number): Span[] {
  const widths = allocate(
    parts.map((p) => p.value),
    cells,
  )
  return merge(parts.map((p, i) => ({ text: (p.ch ?? "█").repeat(widths[i]!), fg: p.fg })))
}

export interface GaugeInput {
  total: number
  used: number
  /** Một vạch đánh dấu (ngưỡng auto-compaction) vẽ bằng │ trong ô của nó. */
  marker?: number
  /** Giữ trống ở cuối (phần reserve cho câu trả lời), vẽ bằng ▒. */
  reserve?: number
  colors: { used: string; free: string; marker: string; reserve: string }
}

/** Một gauge cửa sổ: các ô đã dùng, ô còn trống, phần reserve ở cuối và một vạch đánh dấu; ít nhất một ô đã dùng khi used > 0. */
export function gauge(input: GaugeInput, cells: number): Span[] {
  if (cells <= 0 || input.total <= 0) return []
  const cell = (n: number) => Math.min(cells, Math.max(0, Math.round((n / input.total) * cells)))
  const used = input.used > 0 ? Math.max(1, cell(input.used)) : 0
  const reserveFrom = input.reserve ? cells - Math.max(1, cell(input.reserve)) : cells
  const marker = input.marker !== undefined ? Math.min(cells - 1, cell(input.marker)) : undefined
  const spans: Span[] = []
  for (let i = 0; i < cells; i++) {
    if (i === marker && i >= used) spans.push({ text: "│", fg: input.colors.marker })
    else if (i < used) spans.push({ text: "█", fg: input.colors.used })
    else if (i >= reserveFrom) spans.push({ text: "▒", fg: input.colors.reserve })
    else spans.push({ text: "░", fg: input.colors.free })
  }
  return merge(spans)
}

const EIGHTHS = ["", "▏", "▎", "▍", "▌", "▋", "▊", "▉"]

/** `value` so với `max` trong tối đa `cells` ô, chính xác đến một phần tám ô; một giá trị lớn hơn 0 hiển thị ít nhất ▏. */
export function mini(value: number, max: number, cells: number): string {
  if (value <= 0 || max <= 0 || cells <= 0) return ""
  const eighths = Math.max(1, Math.round((Math.min(value, max) / max) * cells * 8))
  return "█".repeat(Math.floor(eighths / 8)) + EIGHTHS[eighths % 8]
}

/** Tỉ lệ của một phần trong tổng thể dưới dạng phần trăm nguyên; "<1%" cho một phần nhỏ khác 0. */
export function percent(value: number, total: number): string {
  if (total <= 0 || value <= 0) return "0%"
  const p = (value / total) * 100
  return p < 1 ? "<1%" : `${Math.round(p)}%`
}

/** 41_036 → "41k", 931_000 → "931k", 1_000_000 → "1M", 950 → "950". */
export function short(n: number): string {
  if (n >= 1_000_000) return `${+(n / 1_000_000).toFixed(n % 1_000_000 === 0 ? 0 : 1)}M`
  if (n >= 10_000) return `${Math.round(n / 1000)}k`
  if (n >= 1000) return `${+(n / 1000).toFixed(1)}k`
  return String(Math.round(n))
}

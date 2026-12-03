/**
 * Bars drawn with block characters, as spans a <text> renders: pure, so they are tested apart.
 *
 *   stacked   ███████▇▇▇▇▇▇▅▅▅▅▅▅▅▅▅   parts of a whole, each a colour (every non-zero part gets a cell)
 *   gauge     ███░░░░░░░░░░░░│░░░▒▒   used / free / a marker / a reserved tail
 *   mini      ████▋                  one value against the largest, in eighths of a cell
 */

export interface Span {
  text: string
  fg: string
}

export interface Part {
  value: number
  fg: string
  /** Fill character (default █). */
  ch?: string
}

/**
 * Cells per part by largest remainder, summing to `cells`; a part above zero gets at least one cell
 * while there are cells to give (a 13k system prompt is still seen next to 900k of history).
 */
export function allocate(values: number[], cells: number): number[] {
  const total = values.reduce((n, v) => n + Math.max(0, v), 0)
  if (cells <= 0 || total <= 0) return values.map(() => 0)
  const exact = values.map((v) => (Math.max(0, v) / total) * cells)
  const out = exact.map(Math.floor)
  // The smallest parts first: each non-zero part shows.
  for (const i of values.map((_, i) => i).sort((a, b) => exact[a]! - exact[b]!)) {
    if (values[i]! > 0 && out[i] === 0 && out.reduce((n, c) => n + c, 0) < cells) out[i] = 1
  }
  let left = cells - out.reduce((n, c) => n + c, 0)
  // Cells the rounding left over go to the largest remainders…
  while (left > 0) {
    let best = 0
    for (let i = 1; i < out.length; i++) if (exact[i]! - out[i]! > exact[best]! - out[best]!) best = i
    out[best]!++
    left--
  }
  // …and cells the one-cell floor took come back from the widest parts.
  while (left < 0) {
    let widest = 0
    for (let i = 1; i < out.length; i++) if (out[i]! > out[widest]!) widest = i
    if (out[widest]! <= 1) break
    out[widest]!--
    left++
  }
  return out
}

/** Merge neighbours of one colour so a <text> gets few spans. */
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

/** Parts of a whole across `cells`. */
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
  /** A marker (the auto-compaction threshold) drawn as │ in its cell. */
  marker?: number
  /** Kept free at the end (the answer reserve), drawn ▒. */
  reserve?: number
  colors: { used: string; free: string; marker: string; reserve: string }
}

/** A window gauge: used cells, free cells, the reserve at the end and a marker; at least one used cell when used > 0. */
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

/** `value` against `max` in up to `cells`, to an eighth of a cell; a value above zero shows at least ▏. */
export function mini(value: number, max: number, cells: number): string {
  if (value <= 0 || max <= 0 || cells <= 0) return ""
  const eighths = Math.max(1, Math.round((Math.min(value, max) / max) * cells * 8))
  return "█".repeat(Math.floor(eighths / 8)) + EIGHTHS[eighths % 8]
}

/** Share of a whole as a whole percent; "<1%" for a small part that is not zero. */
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

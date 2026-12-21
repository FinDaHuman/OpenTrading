import { parseResult } from "./refs"

/**
 * Những gì envelope của một data server nói về các con số của nó, để code xử lý. `as_of` bị bỏ ra
 * có chủ đích: đó là lúc kết quả được lấy về, và một model trích dẫn nó sẽ ghi sai ngày của dữ liệu
 * (net-dates.ts). `data_time` là điểm dữ liệu mới nhất, nhưng server chỉ gửi nó cho một số tool,
 * và có thể gửi thời điểm cache thay vào đó.
 */
export interface EnvelopeFacts {
  /** Tên trường (chữ thường) → đơn vị, theo cách diễn đạt của server. */
  units: Map<string, string>
  source?: string
  dataTime?: string
}

const MAX_FACT_CHARS = 40

/** Chỉ văn bản thuần ngắn: giá trị này đi vào một dòng mà harness viết. */
const fact = (value: unknown) => (typeof value === "string" && value && value.length <= MAX_FACT_CHARS && !/[\n[\]]/.test(value) ? value : undefined)

const MAX_UNIT_CHARS = 80

/**
 * `units` của envelope của một kết quả đã parse. Một đơn vị có thể đi vào một dòng mà harness viết
 * (ghi chú đơn vị của chart_render, #329), nên chỉ giữ văn bản thuần ngắn, như `fact` làm.
 */
export function unitsOf(parsed: unknown): Map<string, string> {
  const units = new Map<string, string>()
  const raw = parsed && typeof parsed === "object" && !Array.isArray(parsed) ? (parsed as { units?: unknown }).units : undefined
  // Key chứa nhiều trường: "o, h, l, c": "nghìn đồng/cổ phiếu (64,27 = 64.270 đ)".
  for (const [names, unit] of Object.entries(raw && typeof raw === "object" ? raw : {})) {
    if (typeof unit !== "string" || !unit.trim() || unit.length > MAX_UNIT_CHARS || /[\p{Cc}\p{Cf}[\]"`]/u.test(unit)) continue
    for (const name of names.split(",")) units.set(name.trim().toLowerCase(), unit)
  }
  return units
}

export function readEnvelope(text: string): EnvelopeFacts | undefined {
  const parsed = parseResult(text)
  if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) return undefined
  const env = parsed as { provenance?: { source?: unknown; data_time?: unknown } | null }
  const units = unitsOf(parsed)
  const source = fact(env.provenance?.source)
  const dataTime = fact(env.provenance?.data_time)
  return { units, ...(source ? { source } : {}), ...(dataTime ? { dataTime } : {}) }
}

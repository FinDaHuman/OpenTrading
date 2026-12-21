import type { JSONSchema7 } from "@ai-sdk/provider"
import { sanitize, serverPrefix } from "../mcp/naming"
import { fold } from "../skills/catalog"
import type { ToolRegistry } from "./registry"
import type { ToolDef } from "./types"

/**
 * Tool search trên các tool bị hoãn (ToolSearch của Claude Code, làm cho không phụ thuộc provider):
 * `select:a,b` chọn theo tên, nếu không thì từ khóa được chấm điểm theo các phần của tên, gợi ý
 * tìm kiếm, mô tả và tên tham số (Codex cũng đánh chỉ mục những thứ đó). Việc so khớp bỏ qua
 * dấu tiếng Việt.
 */

/** Dòng đầu tiên của mọi kết quả tool_search / load_skill đã làm cho tool gọi được. */
export const LOADED_PREFIX = "Tools loaded: "
/** Cùng dòng đó trước ngày 20/11/2026: các session đã lưu và dấu mốc compact vẫn còn giữ nó. */
export const LEGACY_LOADED_PREFIX = "Đã nạp tool: "

/** Tiền tố tool-đã-nạp mà `line` bắt đầu bằng, ở một trong hai ngôn ngữ, hoặc undefined. */
export function loadedPrefixOf(line: string | undefined): string | undefined {
  if (line === undefined) return undefined
  return line.startsWith(LOADED_PREFIX) ? LOADED_PREFIX : line.startsWith(LEGACY_LOADED_PREFIX) ? LEGACY_LOADED_PREFIX : undefined
}

const words = (text: string) => fold(text).split(/[^a-z0-9]+/).filter(Boolean)

/** `mcp__server__vn_quote_history` → [server, vn, quote, history] (tách thành các phần). */
function nameParts(name: string) {
  return words(name.replace(/^mcp__/, "").replace(/__/g, " ").replace(/[_-]/g, " "))
}

function paramNames(schema: JSONSchema7): string[] {
  const props = schema.properties ?? {}
  return Object.keys(props).flatMap((k) => [k, ...words(k.replace(/[_-]/g, " "))])
}

/** Một số model viết `::` làm dấu phân cách: `mcp__server::tool`, `server::tool`. */
function normalizeSeparator(name: string) {
  if (!name.includes("::")) return name
  return name.replaceAll("::", name.startsWith("mcp__") ? "__" : "/")
}

/**
 * Tên đầy đủ cho những gì model đã viết: chính tên đầy đủ, `server/tool`, hoặc chỉ tên tool
 * mà server MCP dùng (như được liệt kê trong <tool_hoan>). Nhiều kết quả khớp = mơ hồ.
 */
export function resolveToolName(registry: ToolRegistry, raw: string): string[] {
  const name = normalizeSeparator(raw.trim())
  if (!name) return []
  if (registry.get(name)) return [name]
  const slash = name.indexOf("/")
  if (slash > 0) {
    const full = serverPrefix(name.slice(0, slash)) + sanitize(name.slice(slash + 1))
    return registry.get(full) ? [full] : []
  }
  const suffix = `__${sanitize(name)}`
  return registry
    .list()
    .filter((d) => d.name.startsWith("mcp__") && d.name.endsWith(suffix))
    .map((d) => d.name)
}

export interface SearchHit {
  def: ToolDef
  score: number
}

/**
 * Thuật ngữ thị trường tiếng Việt (không dấu) → các từ tiếng Anh thường dùng để mô tả
 * tool MCP, để "lịch sử giá" tìm ra các tool `*_history`. Cụm dài nhất được ưu tiên.
 */
const SYNONYMS: Record<string, string[]> = {
  "lich su gia": ["price", "history", "ohlcv"],
  "lich su": ["history"],
  "gia": ["price", "quote"],
  "nen": ["candles", "ohlcv"],
  "khoi ngoai": ["foreign"],
  "nuoc ngoai": ["foreign"],
  "tu doanh": ["proprietary", "selftrading"],
  "dong tien": ["flow", "money"],
  "bao cao tai chinh": ["financial", "statements"],
  "bctc": ["financial", "statements"],
  "tai chinh": ["financial"],
  "chi so tai chinh": ["ratios"],
  "co tuc": ["dividends"],
  "tin tuc": ["news"],
  "tin": ["news"],
  "vang": ["gold"],
  "ty gia": ["fx", "currency"],
  "chi so": ["index", "indices"],
  "nganh": ["sector", "industry"],
  "loc co phieu": ["screener"],
  "loc": ["screener", "screen"],
  "ky thuat": ["technical", "signals"],
  "dinh gia": ["valuation"],
  "co dong": ["holders"],
  "phai sinh": ["futures", "derivative"],
  "vi mo": ["macro"],
  "lai suat": ["rates"],
  "su kien": ["events", "calendar"],
  "lich": ["calendar"],
  "so lenh": ["orderbook"],
  "danh muc": ["portfolio", "watchlist"],
  "canh bao": ["alert"],
  "doanh nghiep": ["company"],
  "cong ty": ["company"],
  "the gioi": ["world", "global"],
  "tien so": ["crypto"],
  "xep hang": ["rank", "ranking", "top"],
  "phien phan phoi": ["distribution"],
}
const PHRASES = Object.keys(SYNONYMS).sort((a, b) => b.split(" ").length - a.split(" ").length)

/** Các từ tiếng Anh tương đương cho cụm tiếng Việt trong một truy vấn (đã bỏ dấu). */
export function expandQuery(folded: string[]): string[] {
  const extra: string[] = []
  let text = ` ${folded.join(" ")} `
  for (const phrase of PHRASES) {
    if (!text.includes(` ${phrase} `)) continue
    extra.push(...SYNONYMS[phrase]!)
    text = text.replace(` ${phrase} `, " ")
  }
  return extra
}

/** Xếp hạng `candidates` cho một truy vấn từ khóa; `+term` phải khớp ở đâu đó. */
export function scoreTools(registry: ToolRegistry, candidates: ToolDef[], query: string): SearchHit[] {
  const terms = query.trim().split(/\s+/).filter(Boolean)
  const required = terms.filter((t) => t.startsWith("+") && t.length > 1).flatMap((t) => words(t.slice(1)))
  const plain = terms.filter((t) => !t.startsWith("+")).flatMap(words)
  const optional = [...plain, ...expandQuery([...required, ...plain])]
  const all = [...required, ...optional]
  if (all.length === 0) return []

  const hits: SearchHit[] = []
  for (const def of candidates) {
    const parts = nameParts(def.name)
    const hint = new Set(words(def.searchHint ?? ""))
    const desc = new Set(words(def.description))
    const params = new Set(paramNames(registry.jsonSchemaFor(def)))
    const termScore = (term: string) => {
      let s = 0
      if (parts.includes(term)) s += 12
      // Chỉ khớp một phần với từ từ 3 chữ cái trở lên: "co"/"gia" sẽ trúng nửa danh mục.
      else if (term.length >= 3 && parts.some((p) => p.includes(term) || (p.length >= 3 && term.startsWith(p)))) s += 6
      if (hint.has(term)) s += 4
      if (desc.has(term)) s += 2
      if (params.has(term)) s += 2
      return s
    }
    if (required.some((t) => termScore(t) === 0)) continue
    const score = all.reduce((sum, t) => sum + termScore(t), 0)
    if (score > 0) hits.push({ def, score })
  }
  return hits.sort((a, b) => b.score - a.score || a.def.name.localeCompare(b.def.name))
}

const clip = (text: string, max: number) => {
  const one = text.replace(/\s+/g, " ").trim()
  return one.length > max ? one.slice(0, max - 1) + "…" : one
}

function typeOf(schema: JSONSchema7): string {
  if (Array.isArray(schema.enum) && schema.enum.length > 0) {
    const values = schema.enum.slice(0, 8).map((v: unknown) => JSON.stringify(v))
    return values.join("|") + (schema.enum.length > 8 ? "|…" : "")
  }
  if (Array.isArray(schema.type)) return schema.type.join("|")
  if (schema.type === "array" && schema.items && typeof schema.items === "object" && !Array.isArray(schema.items)) {
    return `${typeOf(schema.items as JSONSchema7)}[]`
  }
  if (schema.type) return String(schema.type)
  const union = (schema.anyOf ?? schema.oneOf) as JSONSchema7[] | undefined
  if (union) return union.map((s) => (typeof s === "object" ? typeOf(s) : "?")).join("|")
  return "any"
}

/** Tên, mô tả và danh sách tham số gọn: đủ để model gọi tool. */
export function describeTool(registry: ToolRegistry, def: ToolDef) {
  const schema = registry.jsonSchemaFor(def)
  const required = new Set(schema.required ?? [])
  const params = Object.entries(schema.properties ?? {}).map(([name, raw]) => {
    const p = (typeof raw === "object" ? raw : {}) as JSONSchema7
    const bits = [typeOf(p), required.has(name) ? "required" : undefined, p.default !== undefined ? `default ${JSON.stringify(p.default)}` : undefined]
    const note = p.description ? ` — ${clip(p.description, 80)}` : ""
    return `- ${name} (${bits.filter(Boolean).join(", ")})${note}`
  })
  // Văn bản mà request khai báo cho chế độ này (toToolSet cũng làm vậy): ở chế độ bypass ▸▸▸, mô tả tĩnh
  // nói lệnh phải chờ phê duyệt, điều này mâu thuẫn với mô tả đã khai báo.
  const present = new Set(registry.list().map((d) => d.name))
  const description = def.descriptionFor?.(present, registry.gate?.mode) ?? def.description
  return [`## ${def.name}`, clip(description, 400), params.length > 0 ? `Parameters:\n${params.join("\n")}` : "No parameters."].join("\n")
}

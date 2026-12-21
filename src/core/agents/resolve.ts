import { matchToolPattern } from "../tools/patterns"
import { renamedToolNames } from "../tools/renamed"
import type { ToolDef } from "../tools/types"
import type { AgentDefinition } from "./schema"

export const READ_ONLY = "@chi-doc"

const matches = (patterns: string[] | undefined, name: string) => !!patterns?.some((p) => matchToolPattern(p, [name]).length > 0)
/**
 * Các tên cũ (renamed.ts) trong file agent viết trước #278 không bao giờ cấp nhiều hơn trước đây.
 * `tools`: chỉ cấp tool đầy đủ khi mọi tên cũ đều được liệt kê (một wildcard); nếu không thì cấp biến thể
 * chỉ đọc (watchlist_local list/get) khi có liệt kê một tên đọc, để `watchlist_local_list` không bao giờ
 * kéo theo `delete`. Một tập tên ghi không đầy đủ thì không được quyền ghi nào: hẹp hơn, không bao giờ rộng hơn.
 */
function grantedByOld(patterns: string[], tool: ToolDef) {
  const { matched, all } = renamedToolNames((old) => matches(patterns, old), tool.name)
  if (matched.length === 0) return false
  return all || (tool.readOnly && matched.some((r) => !r.writes))
}

/**
 * `disallowedTools`: bất kỳ tên cũ nào cũng loại bỏ tool đầy đủ; một tập chỉ gồm tên ghi (`watchlist_local_delete`)
 * vẫn giữ biến thể chỉ đọc, còn một tên đọc thì loại bỏ cả biến thể đó.
 */
function deniedByOld(patterns: string[] | undefined, tool: ToolDef) {
  if (!patterns?.length) return false
  const { matched } = renamedToolNames((old) => matches(patterns, old), tool.name)
  if (matched.length === 0) return false
  return !tool.readOnly || matched.some((r) => !r.writes)
}

/**
 * Loại agent này được dùng những tool nào trong số các tool hợp lệ cho subagent (manager đã
 * loại bỏ các tool bị loại trừ; không pattern nào có thể đưa chúng trở lại).
 */
export function toolFilter(def: Pick<AgentDefinition, "tools" | "disallowedTools">): (tool: ToolDef) => boolean {
  const listed = def.tools ?? ["*"]
  const readOnly = listed.includes(READ_ONLY)
  const patterns = listed.filter((p) => p !== READ_ONLY)
  const all = patterns.length === 0 || patterns.includes("*")
  return (tool) => {
    if (matches(def.disallowedTools, tool.name) || deniedByOld(def.disallowedTools, tool)) return false
    if (readOnly && !tool.readOnly) return false
    return all || matches(patterns, tool.name) || grantedByOld(patterns, tool)
  }
}

const SUMMARY_WORDS = {
  vi: { all: "tất cả", readOnly: "chỉ đọc", except: "trừ" },
  en: { all: "all", readOnly: "read-only", except: "except" },
}

/** "tất cả", "chỉ đọc", hoặc các pattern — tiếng Việt cho /agents, tiếng Anh (`en`) cho phần mô tả tool mà model đọc. */
export function toolSummary(def: Pick<AgentDefinition, "tools" | "disallowedTools">, lang: "vi" | "en" = "vi") {
  const w = SUMMARY_WORDS[lang]
  const listed = def.tools ?? ["*"]
  const readOnly = listed.includes(READ_ONLY)
  const patterns = listed.filter((p) => p !== READ_ONLY && p !== "*")
  const base = patterns.length > 0 ? patterns.join(", ") + (readOnly ? ` (${w.readOnly})` : "") : readOnly ? w.readOnly : w.all
  return def.disallowedTools?.length ? `${base}, ${w.except} ${def.disallowedTools.join(", ")}` : base
}

import { mkdtemp, readFile } from "node:fs/promises"
import os from "node:os"
import path from "node:path"
import type { JSONSchema7 } from "@ai-sdk/provider"
import { mcpToolFields } from "../../src/core/mcp/manager"
import { toolName } from "../../src/core/mcp/naming"
import { assemble } from "../../src/core/prompt/assemble"
import { initRuntime } from "../../src/core/runtime"
import { loadSkills, skillRoots } from "../../src/core/skills/loader"
import type { ToolRegistry } from "../../src/core/tools/registry"
import { LOADED_PREFIX } from "../../src/core/tools/search"
import { RwLock, runTool } from "../../src/core/tools/wrap"

/**
 * Eval định tuyến offline (test/routing-eval.test.ts; `bun scripts/dev/routing-eval.ts` in ra
 * báo cáo theo từng ca). Không có model và không có mạng: nó đo hai lớp tất định
 * quyết định việc model có thấy được đúng tool hay skill hay không.
 *
 * - tools: câu hỏi, dưới dạng một truy vấn từ khóa, đi qua tool_search thật trên catalog
 *   MCP đã chụp lại (test/fixtures/mcp-catalog) cộng với các tool cục bộ có thể hoãn nạp (deferrable).
 * - skills: lời nhắc `goi_y_skill` mà bước lắp ráp prompt gắn vào tin nhắn của người dùng.
 *
 * Model tự viết truy vấn tool_search của mình, nên các con số về tool chỉ là đại diện gần đúng; chúng vẫn thay đổi
 * theo gợi ý, mô tả và từ đồng nghĩa giống như các lần tìm kiếm thật.
 */

export interface RoutingCase {
  id: number
  split: "dev" | "heldout"
  q: string
  /** Bất kỳ skill nào trong số này đều tính là trúng; [] = không nên gợi ý skill nào; không có = không chấm điểm. */
  skills?: string[]
  /** Tên tool MCP trần; bất kỳ tool nào được nạp đều tính là trúng. */
  tools?: string[]
  note?: string
}

export interface CaseResult {
  case: RoutingCase
  loaded: string[]
  toolHit?: boolean
  suggested: string[]
  skillHit?: boolean
  /** Các skill được gợi ý mà không nằm trong số được kỳ vọng (chỉ các ca có chấm điểm). */
  wrongSkills: string[]
}

export interface Summary {
  toolCases: number
  toolHits: number
  skillPositives: number
  skillHits: number
  /** Các ca được gán nhãn "no skill" nhưng vẫn nhận được gợi ý. */
  skillNegatives: number
  negativesSuggested: number
  /** Các gợi ý trên những ca có chấm điểm, và bao nhiêu trong số đó là đúng. */
  suggestions: number
  rightSuggestions: number
}

const SERVER = "opentrading"
const bare = (name: string) => name.replace(/^mcp__.+?__/, "")

export async function loadCases(root: string): Promise<RoutingCase[]> {
  return (JSON.parse(await readFile(path.join(root, "test/fixtures/eval-routing.json"), "utf8")) as { cases: RoutingCase[] }).cases
}

/** Các tool cục bộ như initRuntime đăng ký chúng, cộng với catalog MCP đã chụp lại được đăng ký theo cách McpManager làm. */
/** `home`: thư mục state cho runtime; một thư mục tạm mới (để lại sau khi chạy) khi không được truyền vào. */
export async function catalogRegistry(root: string, home?: string): Promise<ToolRegistry> {
  const catalog = JSON.parse(await readFile(path.join(root, "test/fixtures/mcp-catalog/opentrading.json"), "utf8")) as {
    tools: { name: string; description?: string; inputSchema?: JSONSchema7; _meta?: Record<string, unknown> }[]
  }
  home ??= await mkdtemp(path.join(os.tmpdir(), "ot-routing-"))
  const { registry } = initRuntime({ home, cwd: home, skills: () => [] })
  const taken = new Set(registry.list().map((t) => t.name))
  for (const tool of catalog.tools) {
    const name = toolName(SERVER, tool.name, taken)
    taken.add(name)
    registry.register({
      name,
      source: `mcp:${SERVER}`,
      ...mcpToolFields(SERVER, tool),
      input: tool.inputSchema ?? { type: "object", properties: {} },
      readOnly: true,
      execute: async () => "",
    })
  }
  return registry
}

/** Các tool mà một tool_search theo từ khóa cho `query` sẽ nạp (dòng đầu tiên trong kết quả của nó). */
export async function searchLoads(registry: ToolRegistry, query: string): Promise<string[]> {
  const ctx = { signal: new AbortController().signal, callId: "eval" }
  const out = (await runTool(registry.get("tool_search")!, { query }, ctx, new RwLock())).output
  const first = out.split("\n", 1)[0] ?? ""
  return first.startsWith(LOADED_PREFIX) ? first.slice(LOADED_PREFIX.length).split(", ") : []
}

/** Các skill được nêu tên trong lời nhắc goi_y_skill cho `input`. */
export function suggestedSkills(input: string, skills: Awaited<ReturnType<typeof loadSkills>>["skills"], declared: string[]): string[] {
  const assembled = assemble({
    tier: "A",
    tools: ["load_skill", "tool_search"],
    declaredTools: declared,
    skills,
    sticky: [],
    input,
    now: new Date("2026-10-13T03:00:00Z"),
  })
  const hint = assembled.reminders.find((r) => r.startsWith("<goi_y_skill>"))
  const match = hint?.match(/skill(?:\(s\))?: ([^.]+)\./)
  return match ? match[1]!.split(", ").map((s) => s.trim()) : []
}

export async function evalRouting(root: string, home?: string) {
  const cases = await loadCases(root)
  const registry = await catalogRegistry(root, home)
  const { skills } = await loadSkills(skillRoots(root).filter((r) => r.source === "bundled"))
  const declared = registry.list().map((t) => t.name)
  const results: CaseResult[] = []
  for (const c of cases) {
    const loaded = (await searchLoads(registry, c.q)).map(bare)
    const suggested = suggestedSkills(c.q, skills, declared)
    const scored = c.skills !== undefined
    results.push({
      case: c,
      loaded,
      toolHit: c.tools ? c.tools.some((t) => loaded.includes(t)) : undefined,
      suggested,
      skillHit: c.skills && c.skills.length > 0 ? c.skills.some((s) => suggested.includes(s)) : undefined,
      wrongSkills: scored ? suggested.filter((s) => !c.skills!.includes(s)) : [],
    })
  }
  return { results, summary: { dev: summarize(results, "dev"), heldout: summarize(results, "heldout"), all: summarize(results) } }
}

export function summarize(results: CaseResult[], split?: RoutingCase["split"]): Summary {
  const rs = results.filter((r) => !split || r.case.split === split)
  const scored = rs.filter((r) => r.case.skills !== undefined)
  return {
    toolCases: rs.filter((r) => r.toolHit !== undefined).length,
    toolHits: rs.filter((r) => r.toolHit).length,
    skillPositives: rs.filter((r) => r.skillHit !== undefined).length,
    skillHits: rs.filter((r) => r.skillHit).length,
    skillNegatives: scored.filter((r) => r.case.skills!.length === 0).length,
    negativesSuggested: scored.filter((r) => r.case.skills!.length === 0 && r.suggested.length > 0).length,
    suggestions: scored.reduce((n, r) => n + r.suggested.length, 0),
    rightSuggestions: scored.reduce((n, r) => n + r.suggested.length - r.wrongSkills.length, 0),
  }
}

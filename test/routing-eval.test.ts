import { expect, test } from "bun:test"
import path from "node:path"
import { loadSkills, skillRoots } from "../src/core/skills/loader"
import { catalogRegistry, evalRouting, loadCases, suggestedSkills } from "./helpers/routing-eval"
import { tempDirs } from "./helpers/temp"

const temp = tempDirs()

/**
 * Bánh cóc (chỉ tăng không giảm) trên eval routing offline (test/helpers/routing-eval.ts). Các mức sàn là
 * các con số đo được khi chúng được nâng lần gần nhất; một thay đổi làm giảm một mức sẽ fail ở đây. Hãy nâng
 * chúng khi một thay đổi cải thiện routing. Báo cáo theo từng case: `bun scripts/dev/routing-eval.ts`.
 */
const FLOOR = {
  /** Các case mà tool MCP mong đợi được nạp bởi một lần tool_search theo từ khóa trên câu hỏi. */
  toolHits: 51, // trên 70 (2026-10-14: +distribution_count, trúng 2/2 case mới)
  /** Các case hiện có và các case hồi quy từ review; độ phủ tool không đổi. */
  skillHits: 86, // mức tối thiểu được giữ lại từ bản sửa trong review PR song song
  /** Giữ bánh cóc remote chặt hơn; các loại trừ giao dịch vĩ mô bỏ phần trùng lặp Q267/Q268. */
  maxWrongSuggestions: 18, // 2026-11-08: "phân tích cơ bản" không còn thêm phan-tich-chuyen-sau-1-ma (Q301)
  /** Các case "không có skill" nhưng vẫn nhận được một gợi ý. */
  maxNegativesSuggested: 5,

}

const root = path.resolve(import.meta.dir, "..")

test("labels name real catalog tools and bundled auto skills", async () => {
  const cases = await loadCases(root)
  const registry = await catalogRegistry(root, await temp.make("ot-routing-"))
  const tools = new Set(registry.list().map((t) => t.name.replace(/^mcp__opentrading__/, "")))
  const { skills } = await loadSkills(skillRoots(root).filter((r) => r.source === "bundled"))
  const auto = new Set(skills.filter((s) => s.activation === "auto").map((s) => s.name))
  for (const c of cases) {
    for (const t of c.tools ?? []) expect(tools.has(t), `Q${c.id}: ${t}`).toBe(true)
    for (const s of c.skills ?? []) expect(auto.has(s), `Q${c.id}: ${s}`).toBe(true)
  }
  expect(new Set(cases.map((c) => c.id)).size).toBe(cases.length)
})

test("routing does not regress below the recorded floors", async () => {
  const { summary } = await evalRouting(root, await temp.make("ot-routing-"))
  const all = summary.all
  console.log(JSON.stringify(summary))
  expect(all.toolHits).toBeGreaterThanOrEqual(FLOOR.toolHits)
  expect(all.skillHits).toBeGreaterThanOrEqual(FLOOR.skillHits)
  expect(all.suggestions - all.rightSuggestions).toBeLessThanOrEqual(FLOOR.maxWrongSuggestions)
  expect(all.negativesSuggested).toBeLessThanOrEqual(FLOOR.maxNegativesSuggested)
}, 30_000)


test("PR116 regressions produce the exact expected suggestions", async () => {
  const cases = (await loadCases(root)).filter((c) => c.note === "PR116 exact suggestions regression" || c.note === "PR116 reconciled remote exact regression")
  const registry = await catalogRegistry(root, await temp.make("ot-routing-"))
  const { skills } = await loadSkills(skillRoots(root).filter((r) => r.source === "bundled"))
  const declared = registry.list().map((tool) => tool.name)
  expect(cases.length).toBeGreaterThanOrEqual(14)
  for (const c of cases) {
    expect(suggestedSkills(c.q, skills, declared).sort(), `Q${c.id}: ${c.q}`).toEqual([...c.skills!].sort())
  }
})

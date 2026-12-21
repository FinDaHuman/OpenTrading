import { afterAll, expect, test } from "bun:test"
import { mkdtemp, rm } from "node:fs/promises"
import os from "node:os"
import path from "node:path"
import { z } from "zod"

// Thư mục state cô lập, tạo trước khi các module core đọc nó (session store resolve nó khi import).
const home = await mkdtemp(path.join(os.tmpdir(), "ot-subagent-session-"))
process.env.OPENTRADING_HOME = home
afterAll(() => rm(home, { recursive: true, force: true }))

const { agentRoots, loadAgents } = await import("../src/core/agents/loader")
const { toolFilter } = await import("../src/core/agents/resolve")
const { childRegistry, SubagentManager } = await import("../src/core/subagents/manager")
const { ToolRegistry } = await import("../src/core/tools/registry")
const { sessionHistoryTools } = await import("../src/core/tools/session/history")
type ToolDef = import("../src/core/tools/types").ToolDef

const tool = (name: string, readOnly: boolean): ToolDef => ({ name, description: name, input: z.object({}), readOnly, execute: async () => name })

const historyNames = sessionHistoryTools().map((t) => t.name)

function parentWithHistory() {
  const parent = new ToolRegistry()
  for (const def of [...sessionHistoryTools(), tool("current_time", true), tool("web_search", true), tool("watchlist_local_add", false)]) parent.register(def)
  return parent
}

const origin = { id: "ag-1", type: "x", description: "x" }

/** Tên các tool của child, hoặc [] khi bộ lọc không để lại gì (lúc đó childRegistry throw). */
function childNames(parent: InstanceType<typeof ToolRegistry>, filter?: (def: ToolDef) => boolean) {
  try {
    return childRegistry(parent, origin, filter)
      .list()
      .map((t) => t.name)
  } catch (error) {
    expect(String(error)).toContain("has no tools to use")
    return []
  }
}

test("TC-007: every session history tool is marked main-agent-only", () => {
  const tools = sessionHistoryTools()
  expect(tools.length).toBeGreaterThan(0)
  for (const def of tools) expect(def.mainAgentOnly).toBe(true)
})

test("no bundled agent type, nor one naming the history tools outright, gets them; the parent keeps them (TC-006)", async () => {
  const parent = parentWithHistory()
  const { agents, problems } = await loadAgents(agentRoots(home).filter((r) => r.source === "bundled"))
  expect(problems).toEqual([])
  expect(agents).toHaveLength(17)
  const custom = { tools: ["session_get", "session_list", "@chi-doc"] }
  for (const def of [...agents, custom, {}]) {
    const names = childNames(parent, toolFilter(def))
    for (const name of historyNames) expect(names).not.toContain(name)
  }
  // Loại được đặt tên vẫn nhận các tool chỉ-đọc mà "@chi-doc" của nó cho phép.
  expect(childNames(parent, toolFilter(custom))).toEqual([])
  expect(childNames(parent, toolFilter({ tools: ["@chi-doc"] }))).toEqual(["current_time", "web_search"])
  // Registry của agent chính không bị đụng tới.
  const parentNames = parent.list().map((t) => t.name)
  for (const name of historyNames) expect(parentNames).toContain(name)
})

// SubagentManager.start (và ultradesk, vốn khởi chạy các agent của nó qua start của manager,
// runtime.ts) dựng child registry trước mọi lời gọi model và throw ngay khi
// nó rỗng: một parent chỉ giữ các tool lịch sử phải để subagent không có gì.
// Đường resume (continue) cần một file sidechain thật; nó gọi cùng childRegistry,
// nên các test childRegistry ở trên đã bao phủ nó.
test("SubagentManager.start never hands a subagent the history tools", () => {
  const parent = new ToolRegistry()
  for (const def of sessionHistoryTools()) parent.register(def)
  const manager = new SubagentManager({ parent })
  expect(() => manager.start({ description: "x", prompt: "đọc phiên cũ" })).toThrow("has no tools to use")
  expect(() => manager.start({ description: "x", prompt: "đọc phiên cũ", toolFilter: toolFilter({ tools: ["session_*"] }) })).toThrow(
    "has no tools to use",
  )
})

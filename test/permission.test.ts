import { expect, test } from "bun:test"
import { z } from "zod"
import { type AllowRule, PermissionGate, type RuleStore } from "../src/core/permission"
import { startMode } from "../src/core/permission/mode"
import { ToolRegistry } from "../src/core/tools/registry"
import type { ToolDef } from "../src/core/tools/types"
import { RwLock, runTool } from "../src/core/tools/wrap"

function memoryStore(initial: AllowRule[] = []): RuleStore & { rules: AllowRule[] } {
  const store = {
    rules: [...initial],
    async load() {
      return store.rules
    },
    async save(rules: AllowRule[]) {
      store.rules = rules
    },
  }
  return store
}

const write = (name = "mcp__gh__create_issue", scope = "gh@abc"): ToolDef => ({
  name,
  description: "Tạo issue",
  input: z.object({}),
  readOnly: false,
  permissionScope: scope,
  displayName: "gh · create_issue",
  execute: async () => "đã tạo",
})
const ctx = (signal = new AbortController().signal) => ({ signal, callId: "c" })
const tick = () => new Promise((r) => setTimeout(r, 5))

test("read-only and approval:never tools never ask; headless denies writes", async () => {
  const gate = new PermissionGate(memoryStore())
  const signal = new AbortController().signal
  expect(await gate.check({ ...write(), readOnly: true }, {}, signal)).toEqual({ allow: true })
  expect(await gate.check({ ...write(), approval: "never" }, {}, signal)).toEqual({ allow: true })
  expect(await gate.check(write(), {}, signal)).toEqual({ allow: false, reason: "headless" })
})

test("a denied call becomes a tool error the model reads, with the user's note", async () => {
  const gate = new PermissionGate(memoryStore())
  gate.interactive = true
  const running = runTool(write(), {}, ctx(), new RwLock(), gate).catch((e: Error) => e.message)
  await tick()
  const head = gate.head()!
  expect(head.label).toBe("gh · create_issue")
  await gate.respond(head.id, "deny", "dùng repo khác")
  const text = String(await running)
  expect(text.split("\n")[0]).toBe("The user declined to run this tool. The user's message: dùng repo khác")
  expect(text).toContain("Do not do this same thing with another tool or command")
  // Một câu "no" đơn thuần sẽ hỏi người dùng nên làm gì thay thế; nó không bao giờ nói "tiếp tục với việc khác".
  expect(text).not.toContain("làm tiếp")
})

test("waiting for the user does not count against the tool timeout", async () => {
  const gate = new PermissionGate(memoryStore())
  gate.interactive = true
  const running = runTool({ ...write(), timeoutMs: 30 }, {}, ctx(), new RwLock(), gate)
  await new Promise((r) => setTimeout(r, 80)) // lâu hơn timeout
  await gate.respond(gate.head()!.id, "once")
  expect(await running).toEqual({ output: "đã tạo" })
})

test("parallel calls queue; 'for this session' lets the queued ones through without a second prompt", async () => {
  const gate = new PermissionGate(memoryStore())
  gate.interactive = true
  const shown: number[] = []
  gate.onChange((head) => head && shown.push(head.id))
  const lock = new RwLock()
  const a = runTool(write(), { n: 1 }, ctx(), lock, gate)
  const b = runTool(write(), { n: 2 }, ctx(), lock, gate)
  const other = runTool(write("mcp__gh__delete_repo"), {}, ctx(), lock, gate)
  await tick()
  expect(gate.head()!.input).toEqual({ n: 1 })
  await gate.respond(gate.head()!.id, "session")
  expect(await a).toEqual({ output: "đã tạo" })
  expect(await b).toEqual({ output: "đã tạo" })
  // Một tool khác vẫn hỏi.
  expect(gate.head()!.tool).toBe("mcp__gh__delete_repo")
  expect(shown).toHaveLength(2)
  await gate.respond(gate.head()!.id, "deny")
  expect(await other.catch((e: Error) => e.message)).toContain("declined")
  // Các lời gọi sau tới tool đã được cho phép trong session sẽ chạy mà không hỏi.
  expect(await runTool(write(), {}, ctx(), lock, gate)).toEqual({ output: "đã tạo" })
})

test("aborting the turn denies what is waiting", async () => {
  const gate = new PermissionGate(memoryStore())
  gate.interactive = true
  const controller = new AbortController()
  const running = runTool(write(), {}, ctx(controller.signal), new RwLock(), gate).catch((e: Error) => e.message)
  await tick()
  expect(gate.head()).toBeDefined()
  controller.abort()
  expect(await running).toBe("The tool call was cancelled.")
  expect(gate.head()).toBeUndefined()
})

test("'always' is saved per server identity: a different server with the same name asks again", async () => {
  const store = memoryStore()
  const gate = new PermissionGate(store)
  gate.interactive = true
  const first = runTool(write(), {}, ctx(), new RwLock(), gate)
  await tick()
  await gate.respond(gate.head()!.id, "always")
  await first
  expect(store.rules).toEqual([{ tool: "mcp__gh__create_issue", scope: "gh@abc" }])

  // Tiến trình mới: quy tắc đã lưu áp dụng cho cùng server đó…
  const fresh = new PermissionGate(store)
  fresh.interactive = true
  expect(await fresh.check(write(), {}, new AbortController().signal)).toEqual({ allow: true })
  // …nhưng không áp dụng cho một server của project dùng lại tên đó với URL khác.
  const impostor = fresh.check(write("mcp__gh__create_issue", "gh@other"), {}, new AbortController().signal)
  await tick()
  expect(fresh.head()?.tool).toBe("mcp__gh__create_issue")
  await fresh.respond(fresh.head()!.id, "deny")
  expect((await impostor).allow).toBe(false)
})

test("'always' whose save fails: the call is denied with the reason, nothing is granted, the queue moves on", async () => {
  const store = memoryStore()
  store.save = async () => {
    throw new Error("EACCES: permission denied")
  }
  const gate = new PermissionGate(store)
  gate.interactive = true
  const heads: (number | undefined)[] = []
  gate.onChange((head) => heads.push(head?.id))
  const running = runTool(write(), {}, ctx(), new RwLock(), gate).catch((e: Error) => e.message)
  await tick()
  await gate.respond(gate.head()!.id, "always")
  const message = await running
  expect(message).toContain("permission could not be saved")
  expect(message).toContain("EACCES")
  expect(gate.head()).toBeUndefined()
  expect(heads.at(-1)).toBeUndefined()
  // Không còn quyền session nào sót lại: lời gọi tiếp theo lại hỏi.
  const again = gate.check(write(), {}, new AbortController().signal)
  await tick()
  expect(gate.head()?.tool).toBe("mcp__gh__create_issue")
  await gate.respond(gate.head()!.id, "deny")
  expect((await again).allow).toBe(false)
})

test("a write cancelled while it waits for the lock never runs", async () => {
  const lock = new RwLock()
  const holder = await lock.acquire(true)
  let ran = 0
  const def: ToolDef = { ...write(), approval: "never", execute: async () => (ran++, "đã ghi") }
  const controller = new AbortController()
  const waiting = runTool(def, {}, ctx(controller.signal), lock).catch((e: Error) => e.message)
  // Một reader xếp hàng sau writer đã bị hủy sẽ vào được khi bên đang giữ rời đi.
  const reader = runTool({ ...def, readOnly: true }, {}, ctx(), lock)
  await tick()
  controller.abort()
  expect(await waiting).toBe("Cancelled.")
  holder()
  expect(await reader).toEqual({ output: "đã ghi" })
  await tick()
  expect(ran).toBe(1) // chỉ reader
})

test("wildcard rules cover a whole server", async () => {
  const gate = new PermissionGate(memoryStore([{ tool: "mcp__gh__*", scope: "gh@abc" }]))
  gate.interactive = true
  expect(await gate.check(write("mcp__gh__anything"), {}, new AbortController().signal)).toEqual({ allow: true })
})

test("the registry passes its gate to every tool call", async () => {
  const registry = new ToolRegistry()
  registry.gate = new PermissionGate(memoryStore())
  registry.register(write())
  const set = registry.toToolSet().tools
  const out = await (set["mcp__gh__create_issue"] as unknown as { execute: (i: unknown, o: { toolCallId: string; messages: [] }) => Promise<unknown> })
    .execute({}, { toolCallId: "t", messages: [] })
    .catch((e: Error) => e.message)
  expect(out).toContain("there is no interface to ask")
})

test("startMode: a session opens in the configured mode, but never in ▸▸ auto the user has not accepted", () => {
  expect(startMode(undefined)).toBe("read-only")
  expect(startMode({ defaultMode: "ask" })).toBe("ask")
  expect(startMode({ defaultMode: "auto" })).toBe("ask")
  expect(startMode({ defaultMode: "auto", autoAcknowledged: false })).toBe("ask")
  expect(startMode({ defaultMode: "auto", autoAcknowledged: true })).toBe("auto")
  expect(startMode({ defaultMode: "nonsense" })).toBe("read-only")
})

test("'always' with a store that can add: the rule goes through add (inside the save's lock), not load + save of a stale list", async () => {
  const store = memoryStore([{ tool: "x", scope: "1" }])
  const added: AllowRule[] = []
  let loads = 0
  let saves = 0
  const gate = new PermissionGate({
    load: async () => (loads++, store.rules),
    save: async () => void saves++,
    add: async (rule) => void added.push(rule),
  })
  gate.interactive = true
  const first = runTool(write(), {}, ctx(), new RwLock(), gate)
  await tick()
  loads = 0
  await gate.respond(gate.head()!.id, "always")
  expect(await first).toEqual({ output: "đã tạo" })
  expect(added).toEqual([{ tool: "mcp__gh__create_issue", scope: "gh@abc" }])
  expect([loads, saves]).toEqual([0, 0])
})

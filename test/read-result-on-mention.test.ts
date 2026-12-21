import { expect, test } from "bun:test"
import type { ModelMessage } from "ai"
import { sendOrder, toolPlan } from "../src/core/agent"
import { readResultTool } from "../src/core/tools/builtin/read-result"
import { ToolRegistry } from "../src/core/tools/registry"
import { prunedEvidence } from "../src/core/compact"

/** Issue #309 B2: read_result chỉ được cung cấp khi có một message nhắc tên nó (một kết quả bị cắt tỉa, một bản tóm tắt, một bảng bị giới hạn). */

const registry = new ToolRegistry()
registry.register({ name: "vn_quote", description: "Giá", input: { type: "object", properties: {} }, execute: async () => "{}" } as never)
registry.register(readResultTool())
const built = registry.toToolSet({})
const user = (text: string): ModelMessage => ({ role: "user", content: text })
/** Các tool mà một request gửi đi (agent.ts sendOrder). */
const callable = (messages: ModelMessage[]) => sendOrder(built, toolPlan(built), messages)

test("declared, but not offered while nothing names it", () => {
  expect(Object.keys(built.tools)).toContain("read_result")
  expect(callable([user("Giá HPG?")])).toEqual(["vn_quote"])
})

test("offered as soon as a message names it: a pruned result's line, a capped table's note", () => {
  const pruned: ModelMessage = { role: "tool", content: [{ type: "tool-result", toolCallId: "c1", toolName: "vn_quote", output: { type: "text", value: prunedEvidence("c1") } }] }
  expect(callable([user("Giá HPG?"), pruned])).toContain("read_result")
  expect(callable([user("[ref r3] bảng 50 dòng, đủ ở ref r3: chart đọc thẳng, read_result đọc nguyên văn")])).toContain("read_result")
})

test("a tool set without read_result is unchanged (every tool callable)", () => {
  const plain = new ToolRegistry()
  plain.register({ name: "vn_quote", description: "Giá", input: { type: "object", properties: {} }, execute: async () => "{}" } as never)
  const set = plain.toToolSet({})
  expect(sendOrder(set, toolPlan(set), [user("Giá HPG?")])).toEqual(Object.keys(set.tools))
})

test("named mid-conversation, read_result joins at the end: the tools already sent keep their place", () => {
  const reg = new ToolRegistry()
  for (const name of ["a_tool", "z_tool"]) reg.register({ name, description: "x", input: { type: "object", properties: {} }, execute: async () => "{}" } as never)
  reg.register(readResultTool())
  const set = reg.toToolSet({})
  const before = sendOrder(set, toolPlan(set), [user("Giá HPG?")])
  const after = sendOrder(set, toolPlan(set), [user("Giá HPG?"), user("đủ ở ref r3, read_result đọc nguyên văn")])
  // Nếu xếp theo tên thì nó sẽ nằm giữa a_tool và z_tool, làm z_tool bị dời chỗ và phá vỡ danh sách tool đã cache.
  expect(after).toEqual([...before, "read_result"])
})

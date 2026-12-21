import { expect, test } from "bun:test"
import type { ModelMessage } from "ai"
import { isCompactMarker } from "../src/core/compact-marker"
import {
  type ContextLimits,
  contextLimits,
  isContextOverflow,
  MAX_AUTO_FAILURES,
  PRUNED_ERROR_TEXT,
  PRUNED_TEXT,
  prunedEvidence,
  formatCompactSummary,
  compactHistory,
  compactPrompt,
  pruneToolResults,
  shrinkRecentResults,
  TAIL_RESULT_MAX_CHARS,
  shouldAutoCompact,
  splitTurns,
} from "../src/core/compact"
import { loadedTools } from "../src/core/tools/loaded"
import { currentTodos } from "../src/core/tools/todos"
import { transcriptFromMessages } from "../src/core/session/transcript"

const BIG = "x".repeat(2_000)

/** Các giới hạn với một ngưỡng tròn, không phụ thuộc vào các quy tắc dự trữ (được test riêng). */
const limits = (window: number, threshold = window * 0.8): ContextLimits => ({ window, reserve: 0, threshold, capped: false })

/** Một lượt: một câu hỏi, một tool call và kết quả (lớn) của nó, một câu trả lời. */
function turn(n: number, tool = "mcp__ot__quote", output = `${BIG}${n}`): ModelMessage[] {
  return [
    { role: "user", content: `câu ${n}` },
    { role: "assistant", content: [{ type: "tool-call", toolCallId: `c${n}`, toolName: tool, input: { n } }] },
    { role: "tool", content: [{ type: "tool-result", toolCallId: `c${n}`, toolName: tool, output: { type: "text", value: output } }] },
    { role: "assistant", content: `trả lời ${n}` },
  ]
}

const outputOf = (messages: ModelMessage[], callId: string) => {
  for (const m of messages) {
    if (m.role !== "tool") continue
    for (const p of m.content) if (p.type === "tool-result" && p.toolCallId === callId) return (p.output as { value: string }).value
  }
  return undefined
}

test("turns start at user messages and keep each tool call with its result", () => {
  const turns = splitTurns([...turn(1), ...turn(2)])
  expect(turns).toHaveLength(2)
  expect(turns[0]!.map((m) => m.role)).toEqual(["user", "assistant", "tool", "assistant"])
})

test("pruning empties large old tool results, keeps the last two turns and the loaded-tools line", () => {
  const search = turn(1, "tool_search", `Đã nạp tool: mcp__ot__quote, mcp__ot__bctc\n\n## mcp__ot__quote\n${BIG}`)
  const todo = turn(2, "todo_write", BIG)
  const small = turn(3, "mcp__ot__quote", "98.500")
  const history = [...search, ...todo, ...small, ...turn(4), ...turn(5), ...turn(6)]
  const { messages, pruned } = pruneToolResults(history)
  expect(outputOf(messages, "c1")).toBe(`Đã nạp tool: mcp__ot__quote, mcp__ot__bctc\n${PRUNED_TEXT}`)
  expect(outputOf(messages, "c2")).toBe(BIG) // todo_write được bảo vệ
  expect(outputOf(messages, "c3")).toBe("98.500") // kết quả nhỏ được giữ lại
  expect(outputOf(messages, "c4")).toBe(prunedEvidence("c4")) // một kết quả dữ liệu: bằng chứng của nó là đường để lấy lại
  expect(outputOf(messages, "c5")).toBe(`${BIG}5`) // hai lượt cuối giữ nguyên văn
  expect(outputOf(messages, "c6")).toBe(`${BIG}6`)
  expect(pruned).toBe(2)
  // Các tool đã nạp vẫn được suy ra đúng, và cắt tỉa hai lần không thay đổi gì.
  expect(loadedTools(messages)).toEqual(loadedTools(history))
  expect(pruneToolResults(messages).pruned).toBe(0)
})

test("a pruned failed call keeps its error line and does not invite calling for its data again", () => {
  const failed = turn(1)
  const tool = failed[2] as Extract<ModelMessage, { role: "tool" }>
  const part = tool.content[0] as { output: unknown }
  part.output = { type: "error-text", value: `MCP server "ot" lỗi tạm thời (HTTP 502).\n${BIG}` }
  const { messages } = pruneToolResults([...failed, ...turn(2), ...turn(3)])
  expect(outputOf(messages, "c1")).toBe(`MCP server "ot" lỗi tạm thời (HTTP 502).\n${PRUNED_ERROR_TEXT}`)
  expect(outputOf(messages, "c1")).not.toContain(PRUNED_TEXT)
  const pruned = messages.find((m) => m.role === "tool") as Extract<ModelMessage, { role: "tool" }>
  expect((pruned.content[0] as { output: { type: string } }).output.type).toBe("error-text")
  // Lần chạy thứ hai để yên nó.
  expect(pruneToolResults(messages).pruned).toBe(0)
})

test("a pruned failed call with a very long first line keeps only its start", () => {
  const failed = turn(1)
  const tool = failed[2] as Extract<ModelMessage, { role: "tool" }>
  ;(tool.content[0] as { output: unknown }).output = { type: "error-text", value: BIG }
  const { messages } = pruneToolResults([...failed, ...turn(2), ...turn(3)])
  expect(outputOf(messages, "c1")).toBe(`${"x".repeat(200)}\n${PRUNED_ERROR_TEXT}`)
})

const neverSummarize = async () => {
  throw new Error("should not summarize")
}

test("auto: pruning alone is enough below the threshold (no request)", async () => {
  const history = [...turn(1), ...turn(2), ...turn(3), ...turn(4)]
  const result = await compactHistory(history, { contextTokens: 8_400, limits: limits(10_000), summarize: neverSummarize })
  expect(result.summary).toBeUndefined()
  expect(result.error).toBeUndefined()
  expect(result.pruned).toBe(2)
  expect(result.after).toBeLessThan(result.before)
  expect(result.after).toBeLessThan(8_000)
})

test("manual: the head is summarized; marker + summary + kept turns, and the harness state is carried", async () => {
  const todos = [
    { content: "Lấy giá", status: "completed" },
    { content: "So sánh ngành", status: "in_progress" },
  ] as const
  const history: ModelMessage[] = [
    ...turn(1, "tool_search", `Đã nạp tool: mcp__ot__quote\n${BIG}`),
    { role: "user", content: "phân tích FPT" },
    { role: "assistant", content: [{ type: "tool-call", toolCallId: "s1", toolName: "load_skill", input: { name: "devil-advocate" } }] },
    { role: "tool", content: [{ type: "tool-result", toolCallId: "s1", toolName: "load_skill", output: { type: "text", value: "BODY" } }] },
    { role: "assistant", content: [{ type: "tool-call", toolCallId: "t1", toolName: "todo_write", input: { todos } }] },
    { role: "tool", content: [{ type: "tool-result", toolCallId: "t1", toolName: "todo_write", output: { type: "text", value: "ok" } }] },
    { role: "assistant", content: "đang làm" },
    ...turn(4),
  ]
  let head: ModelMessage[] = []
  let extra: string | undefined
  // Một cửa sổ nhỏ: hai lượt cuối vượt quá một phần tư cửa sổ, nên chỉ giữ lượt cuối cùng.
  const result = await compactHistory(history, {
    manual: true,
    limits: limits(2_000),
    instructions: "giữ số liệu FPT",
    summarize: async (h, instructions) => {
      head = h
      extra = instructions
      return "## Yêu cầu của người dùng\nphân tích FPT"
    },
  })
  expect(extra).toBe("giữ số liệu FPT")
  expect(head.filter((m) => m.role === "user")).toHaveLength(2) // lượt 1-2; lượt 4 giữ nguyên văn
  expect(isCompactMarker(result.messages[0]!)).toBe(true)
  expect(result.messages[1]).toEqual({ role: "assistant", content: "## Yêu cầu của người dùng\nphân tích FPT" })
  expect(result.messages.slice(2)).toEqual(turn(4))
  // Những gì phần đầu bị bỏ đã nạp vẫn được biết.
  expect(loadedTools(result.messages)).toEqual(expect.arrayContaining(["mcp__ot__quote", "tool_search", "load_skill", "todo_write"]))
  // Danh sách todo được viết trong phần đầu đã tóm tắt và vẫn còn hiệu lực: nó được mang theo.
  expect(currentTodos(history)).toEqual([...todos])
  expect(currentTodos(result.messages)).toEqual([...todos])
  expect(JSON.stringify(result.messages[0])).toContain("Skills loaded: devil-advocate")
  // Transcript hiển thị một mục nén cho dấu mốc + bản tóm tắt.
  expect(transcriptFromMessages(result.messages)[0]).toEqual({ kind: "compact", text: "## Yêu cầu của người dùng\nphân tích FPT" })
})

test("a failed or empty summary leaves the history pruned but otherwise unchanged", async () => {
  const history = [...turn(1), ...turn(2), ...turn(3)]
  const failed = await compactHistory(history, {
    manual: true,
    summarize: async () => {
      throw new Error("429 quota")
    },
  })
  expect(failed.error).toContain("429")
  expect(failed.summary).toBeUndefined()
  expect(failed.messages).toEqual(pruneToolResults(history).messages)
  const empty = await compactHistory(history, { manual: true, summarize: async () => "  " })
  expect(empty.error).toContain("rỗng")
  // Quá ngắn để tóm tắt: không có gì xảy ra ngoài việc cắt tỉa.
  const short = await compactHistory(turn(1), { manual: true, summarize: neverSummarize })
  expect(short.error).toContain("quá ngắn")
})

test("a second compaction folds the earlier summary in and keeps the carried state", async () => {
  const first = await compactHistory([...turn(1, "tool_search", `Đã nạp tool: mcp__ot__quote\n${BIG}`), ...turn(2), ...turn(3)], {
    manual: true,
    summarize: async () => "tóm tắt 1",
  })
  let head: ModelMessage[] = []
  const second = await compactHistory([...first.messages, ...turn(4), ...turn(5)], {
    manual: true,
    summarize: async (h) => {
      head = h
      return "tóm tắt 2"
    },
  })
  expect(JSON.stringify(head)).toContain("tóm tắt 1")
  expect(second.messages.filter(isCompactMarker)).toHaveLength(1)
  expect(loadedTools(second.messages)).toContain("mcp__ot__quote")
})

test("auto-compaction triggers at the threshold, waits for growth after a compaction that stayed large, and stops after 3 failures", () => {
  const base = { limits: limits(100_000), failures: 0, disabled: false }
  expect(shouldAutoCompact({ ...base, contextTokens: 79_000 })).toBe(false)
  expect(shouldAutoCompact({ ...base, contextTokens: 81_000 })).toBe(true)
  expect(shouldAutoCompact({ ...base, contextTokens: 81_000, disabled: true })).toBe(false)
  expect(shouldAutoCompact({ ...base, contextTokens: 81_000, limits: undefined })).toBe(false)
  expect(shouldAutoCompact({ ...base, contextTokens: 81_000, failures: MAX_AUTO_FAILURES })).toBe(false)
  // Đã nén xuống 85k (vẫn trên 80%): không nén lại cho đến khi vượt 95k.
  expect(shouldAutoCompact({ ...base, contextTokens: 90_000, floor: 85_000 })).toBe(false)
  expect(shouldAutoCompact({ ...base, contextTokens: 96_000, floor: 85_000 })).toBe(true)
})

test("the summary prompt asks for verbatim sourced figures and carries the user's extra instructions", () => {
  const prompt = compactPrompt("tập trung vào ngân hàng")
  expect(prompt).toContain("## Số liệu đã xác minh")
  expect(prompt).toContain("no rounding")
  expect(prompt).toContain("no tool calls")
  expect(prompt).toContain("tập trung vào ngân hàng")
  expect(compactPrompt()).not.toContain("Yêu cầu thêm")
})

// #420: sau /compact và --continue, model đã coi các lượt được giữ là phần mở đầu của cuộc hội thoại.
test("both variants keep the requests in order with a one-sentence answer each, and the marker says the summary comes first", async () => {
  for (const prompt of [compactPrompt(), compactPrompt(undefined, "lean")]) {
    expect(prompt).toContain("The overall goal.")
    expect(prompt).toContain("in chronological order from the first")
    expect(prompt).toContain("one short sentence with its key figures")
    expect(prompt).toContain("Label figures the user provided or assumed")
  }
  const history: ModelMessage[] = [1, 2, 3, 4].flatMap((n): ModelMessage[] => [{ role: "user", content: `câu ${n}` }, { role: "assistant", content: `trả lời ${n}` }])
  const out = await compactHistory(history, { manual: true, summarize: async () => "## Yêu cầu của người dùng" })
  const marker = out.messages[0]!
  expect(isCompactMarker(marker)).toBe(true)
  expect(JSON.stringify(marker)).toContain("the messages after it came later")
  expect(JSON.stringify(out.messages.slice(2))).toContain("câu 3")
})

test("one request: an <analysis> scratchpad then the <summary>; lean drops the analysis section, keeps preferences", () => {
  const full = compactPrompt()
  expect(full).toContain("<analysis>")
  expect(full).toContain("<summary>")
  expect(full).toContain("no tool calls")
  expect(full).toContain("## Phân tích và kết luận đã đưa ra")
  const lean = compactPrompt(undefined, "lean")
  expect(lean).toContain("## Số liệu đã xác minh")
  expect(lean).toContain("## Lỗi và dữ liệu còn thiếu")
  expect(full).toContain("## Lỗi và dữ liệu còn thiếu")
  expect(lean).not.toContain("## Phân tích và kết luận đã đưa ra")
  // Spec 007 (design.md L7): biến thể gọn cũng giữ những gì người dùng đã nói về rủi ro, khung thời gian và phong cách.
  for (const prompt of [full, lean]) {
    expect(prompt).toContain("## Ràng buộc và sở thích")
    expect(prompt).toContain("What the user said in this conversation")
    // Memory, các ràng buộc đã lưu và hồ sơ được gửi lại cùng mọi request: chỉ nhãn.
    expect(prompt).toContain('Do not copy the content of memory blocks ("[Memory · …]"), saved constraints or the investor profile')
    expect(prompt).toContain('"bài học #7"')
  }
  for (const prompt of [full, lean]) {
    const figures = prompt.split("## Số liệu đã xác minh\n")[1]!.split("\n## ")[0]!
    expect(figures).toContain("only figures supported by a tool result with a source and time")
    // Một con số không có tool nào đứng sau thì không được gán nguồn cho tool nào (30/10, AAA "LNTT +29,3%") và không bị mất.
    expect(figures).toContain("The answer of a turn without a tool call supports no figure.")
    expect(figures).toContain("Never enter user-provided, hypothetical or earlier-answer-only figures in this table")
    expect(figures).toContain('keep them under "Yêu cầu của người dùng" with their actual origin, never a tool name')
    expect(prompt).toContain("## Yêu cầu của người dùng\n")
    // Một con số của một kết quả đã cắt tỉa, hoặc của một bản tóm tắt trước đó, giữ nguyên hàng của nó và id read_result của nó.
    expect(figures).toContain("enter every figure the answer of that same turn took from it, with its read_result id in the source column")
    expect(figures).toContain("Rows of an earlier summary's table that name a tool, a link or a read_result id stay as they are")
  }
})

// Lý do bảng phải nhận các con số mà kết quả của chúng không còn hiển thị (VERIFIED_FIGURES).
test("the summarizer sees old data results only as a read_result id, and an earlier summary only as an answer", async () => {
  const turn = (n: number): ModelMessage[] => [
    { role: "user", content: `P/E FPT lần ${n}` },
    { role: "assistant", content: [{ type: "tool-call", toolCallId: `call_${n}`, toolName: "mcp__opentrading__ratios", input: {} }] },
    { role: "tool", content: [{ type: "tool-result", toolCallId: `call_${n}`, toolName: "mcp__opentrading__ratios", output: { type: "text", value: `pe 14.7${n} `.repeat(100) } }] },
    { role: "assistant", content: `P/E FPT là 14,7${n} lần.` },
  ]
  const heads: ModelMessage[][] = []
  const summarize = async (head: ModelMessage[]) => {
    heads.push(head)
    return "## Số liệu đã xác minh\n| P/E FPT | 14,71 | lần | ratios, read_result call_1 | 2026-11-20 |"
  }
  const first = await compactHistory([1, 2, 3, 4].flatMap(turn), { manual: true, summarize })
  const results = JSON.stringify(heads[0]!.filter((m) => m.role === "tool"))
  expect(results).toContain('read_result id=\\"call_1\\"')
  expect(results).not.toContain("14.71")
  expect(JSON.stringify(heads[0])).toContain("14,71")
  await compactHistory([...first.messages, ...[5, 6].flatMap(turn)], { manual: true, summarize })
  const table = heads[1]!.find((m) => JSON.stringify(m).includes("read_result call_1 |"))
  expect(table?.role).toBe("assistant")
})

test("the stored summary drops the scratchpad; a cut-off analysis is no summary", () => {
  const reply = "<analysis>\ntool: vn_quote_history x3\n</analysis>\n\n<summary>\n## Yêu cầu của người dùng\nĐịnh giá FPT\n</summary>"
  expect(formatCompactSummary(reply)).toBe("## Yêu cầu của người dùng\nĐịnh giá FPT")
  // Các model bỏ qua thẻ: câu trả lời chính là bản tóm tắt.
  expect(formatCompactSummary("## Yêu cầu của người dùng\nX")).toBe("## Yêu cầu của người dùng\nX")
  // Một </summary> chưa đóng (bị cắt ở ngay cuối) vẫn cho ra những gì đã được viết.
  expect(formatCompactSummary("<analysis>a</analysis><summary>## Mục\nY")).toBe("## Mục\nY")
  expect(formatCompactSummary("<analysis>\ntool: x")).toBeUndefined()
  expect(formatCompactSummary("<analysis>a</analysis>")).toBeUndefined()
})

test("the whole window of the model by default: input limit first, a reserve for the answer, 95% of the rest", () => {
  // Gemini 3.5 Flash: context 1M, output 65k → dự trữ 20k, nén ở khoảng ~977k.
  expect(contextLimits({ context: 1_048_576, output: 65_536 })).toEqual({ window: 1_048_576, reserve: 20_000, threshold: 977_147, capped: false })
  // GPT-5.x: context 400k nhưng input 272k; giới hạn input mới là thứ một request phải vừa.
  expect(contextLimits({ context: 400_000, input: 272_000, output: 128_000 })).toEqual({ window: 272_000, reserve: 20_000, threshold: 239_400, capped: false })
  // Một model 200k (Claude Code nén ở 167k).
  expect(contextLimits({ context: 200_000, output: 64_000 })?.threshold).toBe(171_000)
  // Giới hạn output nhỏ chính là phần dự trữ; cửa sổ nhỏ chỉ giữ tối đa một phần tư của nó.
  expect(contextLimits({ context: 131_072, output: 8_192 })?.reserve).toBe(8_192)
  expect(contextLimits({ context: 32_768, output: 32_768 })).toEqual({ window: 32_768, reserve: 8_192, threshold: 23_347, capped: false })
  expect(contextLimits(undefined)).toBeUndefined()
  expect(contextLimits({ output: 8_192 })).toBeUndefined()
})

test("with a threshold near a 1M window, a compaction that stayed large is retried before the window is full", () => {
  const gemini = contextLimits({ context: 1_048_576, output: 65_536 })!
  const base = { limits: gemini, failures: 0, disabled: false }
  // Đã nén xuống 990k (trên ngưỡng 977k): chờ thêm 10% cửa sổ sẽ phải đợi đến 1.09M,
  // vượt quá cửa sổ; một nửa khoảng trống còn lại dưới mức cửa sổ − dự trữ là 19,288 token.
  expect(shouldAutoCompact({ ...base, contextTokens: 1_000_000, floor: 990_000 })).toBe(false)
  expect(shouldAutoCompact({ ...base, contextTokens: 1_009_300, floor: 990_000 })).toBe(true)
  // Đã vượt mức cửa sổ − dự trữ: hoàn toàn không chờ.
  expect(shouldAutoCompact({ ...base, contextTokens: 1_030_000, floor: 1_030_000 })).toBe(true)
})

test("compactWindow caps the window (only when lower); autoCompactPercent is kept within 50–95", () => {
  const gemini = { context: 1_048_576, output: 65_536 }
  expect(contextLimits(gemini, { cap: 200_000 })).toEqual({ window: 200_000, reserve: 20_000, threshold: 171_000, capped: true })
  expect(contextLimits({ context: 131_072 }, { cap: 200_000 })?.capped).toBe(false)
  expect(contextLimits(gemini, { percent: 80 })?.threshold).toBe(822_860)
  expect(contextLimits(gemini, { percent: 100 })?.threshold).toBe(977_147)
  expect(contextLimits(gemini, { percent: 10 })?.threshold).toBe(514_288)
})

test("context-overflow wording is told apart from quota and auth errors", () => {
  expect(isContextOverflow("This model's maximum context length is 8192 tokens")).toBe(true)
  expect(isContextOverflow("prompt is too long: 210000 tokens > 200000 maximum")).toBe(true)
  // Cách diễn đạt của Gemini, Bedrock, llama.cpp/LM Studio (danh sách của opencode).
  expect(isContextOverflow("Lỗi 400: The input token count (1100000) exceeds the maximum number of tokens allowed (1048576).")).toBe(true)
  expect(isContextOverflow("Input is too long for requested model.")).toBe(true)
  expect(isContextOverflow("request (40000 tokens) exceeds the available context size (32768 tokens)")).toBe(true)
  expect(isContextOverflow("Too many requests, please wait")).toBe(false)
  expect(isContextOverflow("Lỗi 429: Resource exhausted: input token count per minute")).toBe(false)
  expect(isContextOverflow("You exceeded your current quota")).toBe(false)
  expect(isContextOverflow("Invalid API key")).toBe(false)
})

test("a short history is no error for auto-compaction (only for /compact)", async () => {
  const auto = await compactHistory(turn(1), { contextTokens: 9_000, limits: limits(10_000), summarize: neverSummarize })
  expect(auto.error).toBeUndefined()
})

test("loaded skills survive a second compaction (read back from the first marker)", async () => {
  const skillTurn: ModelMessage[] = [
    { role: "user", content: "phản biện FPT" },
    { role: "assistant", content: [{ type: "tool-call", toolCallId: "s1", toolName: "load_skill", input: { name: "devil-advocate" } }] },
    { role: "tool", content: [{ type: "tool-result", toolCallId: "s1", toolName: "load_skill", output: { type: "text", value: "BODY" } }] },
    { role: "assistant", content: "ok" },
  ]
  const first = await compactHistory([...skillTurn, ...turn(2), ...turn(3)], { manual: true, summarize: async () => "t1" })
  expect(JSON.stringify(first.messages[0])).toContain("Skills loaded: devil-advocate")
  const second = await compactHistory([...first.messages, ...turn(4), ...turn(5)], { manual: true, summarize: async () => "t2" })
  expect(JSON.stringify(second.messages[0])).toContain("Skills loaded: devil-advocate")
})

test("tokensOf counts an image as IMAGE_TOKENS, but a long non-image `data` string as text", async () => {
  const { tokensOf, IMAGE_TOKENS } = await import("../src/core/compact")
  const base64 = "A".repeat(400_000)
  const withImage: ModelMessage[] = [{ role: "user", content: [{ type: "text", text: "xem" }, { type: "file", data: base64, mediaType: "image/png" }] }]
  expect(tokensOf(withImage)).toBeLessThan(IMAGE_TOKENS + 100)
  expect(tokensOf(withImage)).toBeGreaterThanOrEqual(IMAGE_TOKENS)
  const toolImage: ModelMessage[] = [
    {
      role: "tool",
      content: [
        {
          type: "tool-result",
          toolCallId: "1",
          toolName: "read_file",
          output: { type: "content", value: [{ type: "text", text: "ảnh" }, { type: "file", mediaType: "image/png", data: { type: "data", data: base64 } }] },
        },
      ],
    },
  ]
  expect(tokensOf(toolImage)).toBeLessThan(IMAGE_TOKENS + 100)
  expect(tokensOf(toolImage)).toBeGreaterThanOrEqual(IMAGE_TOKENS)
  const csv = "x".repeat(40_000)
  const withData: ModelMessage[] = [
    { role: "tool", content: [{ type: "tool-result", toolCallId: "1", toolName: "t", output: { type: "json", value: { data: csv } } }] },
  ]
  expect(tokensOf(withData)).toBeGreaterThan(10_000)
})

test("a harness reminder sent as the whole user message (continue after an overflow) is not shown as typed by the user", async () => {
  const { visibleUserText } = await import("../src/core/agent")
  const reminder = { role: "user", content: "<nhac_nho>\nTiếp tục.\n</nhac_nho>" } as ModelMessage
  expect(transcriptFromMessages([reminder, { role: "assistant", content: "xong" }])).toEqual([{ kind: "assistant", text: "xong" }])
  expect(visibleUserText(reminder)).toBe("")
  expect(transcriptFromMessages([{ role: "user", content: "hỏi" }])).toEqual([{ kind: "user", text: "hỏi" }])
})

test("idle (summarizeAbove): 200k on a 1M window is summarized though far below the auto threshold (33d)", async () => {
  // Tool result nhỏ (không có gì để cắt tỉa): chính cuộc hội thoại mới là thứ lớn.
  const history = [...turn(1, "x", "1"), ...turn(2, "x", "2"), ...turn(3, "x", "3"), ...turn(4, "x", "4")]
  let asked = 0
  const result = await compactHistory(history, {
    contextTokens: 210_000,
    limits: limits(1_000_000, 900_000),
    summarizeAbove: 200_000,
    summarize: async () => (asked++, "## Yêu cầu của người dùng\nTÓM-TẮT"),
  })
  expect(asked).toBe(1)
  expect(result.summary).toContain("TÓM-TẮT")
  // Cùng lịch sử đó chỉ với ngưỡng tự động: không có request.
  const auto = await compactHistory(history, { contextTokens: 210_000, limits: limits(1_000_000, 900_000), summarize: neverSummarize })
  expect(auto.summary).toBeUndefined()
})

test("idle: pruning alone brings it under summarizeAbove → no request; too short to summarize → nothing, no error", async () => {
  const history = [...turn(1), ...turn(2), ...turn(3), ...turn(4)]
  // Hai kết quả cũ 2 000 ký tự bị xóa (~1k token): vừa đủ để xuống dưới 200k.
  const pruned = await compactHistory(history, { contextTokens: 200_400, limits: limits(1_000_000, 900_000), summarizeAbove: 200_000, summarize: neverSummarize })
  expect(pruned.summary).toBeUndefined()
  expect(pruned.error).toBeUndefined()
  expect(pruned.after).toBeLessThan(200_000)
  // Một lượt khổng lồ: không có gì để tóm tắt, và đó không phải là thất bại (chỉ /compact thủ công mới báo như vậy).
  const one = await compactHistory(turn(1, "x", "1"), { contextTokens: 250_000, limits: limits(1_000_000, 900_000), summarizeAbove: 200_000, summarize: neverSummarize })
  expect(one.summary).toBeUndefined()
  expect(one.error).toBeUndefined()
})

// --- #335: riêng lượt được giữ đã quá lớn ---

test("#335: a 27k result in the only turn keeps its start and its end, with a read_result way back, without a summary", async () => {
  const huge = `DAU-BANG\n${"d".repeat(26_981)}\nTONG-CUOI`
  expect(huge).toHaveLength(27_000)
  const history = turn(1, "mcp__ot__financials", huge)
  const result = await compactHistory(history, { manual: false, limits: limits(8_000), summarize: neverSummarize })
  const out = outputOf(result.messages, "c1")!
  expect(out.length).toBeLessThan(TAIL_RESULT_MAX_CHARS + 300)
  expect(out).toContain(`read_result id="c1"`)
  expect(out).toContain(`kept the first 6000 and the last 2000 of 27000 characters`)
  // Phần đầu của một bảng và các dòng tổng ở cuối đều vẫn còn.
  expect(out).toContain("DAU-BANG")
  expect(out).toContain("TONG-CUOI")
  expect(out).toContain("[… middle cut …]")
  // Việc ghép cặp và phần còn lại của lượt vẫn nguyên vẹn.
  expect(result.messages.map((m) => m.role)).toEqual(["user", "assistant", "tool", "assistant"])
  expect(result.after).toBeLessThan(result.before)
  expect(result.pruned).toBe(1)
})

test("#335: with older turns, the summarized head is dropped and the kept turn's large result is cut too", async () => {
  const history = [...turn(1), ...turn(2), ...turn(3, "mcp__ot__financials", "d".repeat(27_000))]
  const result = await compactHistory(history, { manual: false, limits: limits(8_000), summarize: async () => "tóm tắt" })
  expect(isCompactMarker(result.messages[0]!)).toBe(true)
  expect(outputOf(result.messages, "c3")).toContain(`read_result id="c3"`)
})

test("#335: read_result output, a cut result, subagent metadata and the loaded-tools line are never cut", () => {
  const big = "z".repeat(20_000)
  const read = turn(1, "read_result", big)
  const { messages: once } = shrinkRecentResults(turn(2, "mcp__ot__x", big))
  expect(shrinkRecentResults(read).shrunk).toBe(0)
  expect(shrinkRecentResults(once).shrunk).toBe(0)
  expect(shrinkRecentResults(turn(3, "spawn_agent", `${big}\n<subagent_meta>id=a1</subagent_meta>`)).shrunk).toBe(0)
  // Một tool không phải MCP không có bản sao bằng chứng: ghi chú nói rõ điều đó thay vì đề xuất read_result.
  const local = shrinkRecentResults(turn(4, "shell", big)).messages
  expect(outputOf(local, "c4")).toContain("the middle is no longer in context")
})

test("#335: the model reads the full result back right after: the next compaction neither cuts it again nor asks for a summary", async () => {
  const huge = "d".repeat(27_000)
  const first = await compactHistory(turn(1, "mcp__ot__financials", huge), { manual: false, limits: limits(8_000), summarize: neverSummarize })
  // Cùng lượt đó, rồi read_result mang lại đủ 27k.
  const readBack: ModelMessage[] = [
    { role: "assistant", content: [{ type: "tool-call", toolCallId: "r1", toolName: "read_result", input: { id: "c1" } }] },
    { role: "tool", content: [{ type: "tool-result", toolCallId: "r1", toolName: "read_result", output: { type: "text", value: huge } }] },
  ]
  const again = await compactHistory([...first.messages, ...readBack], { manual: false, limits: limits(8_000), summarize: neverSummarize })
  expect(outputOf(again.messages, "r1")).toBe(huge)
  expect(outputOf(again.messages, "c1")).toBe(outputOf(first.messages, "c1"))
})

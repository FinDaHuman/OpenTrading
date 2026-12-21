import { expect, test } from "bun:test"
import path from "node:path"
import { readTrace } from "../scripts/eval/read-trace"
import { parseQuestions } from "../scripts/eval/runner"
import { parseLabels, scoreAttempt } from "../scripts/eval/scoring"
import { parseCommands, replayAll } from "../scripts/eval/shell-replay"
import { computeIntent } from "../src/core/tools/shell/math"
import { operandsOf, shellMetrics } from "../scripts/eval/shell-metrics"
import { shellExecMs, shellRoute } from "../scripts/eval/shell-route"
import { TRACE_VERSION, type TraceEvent } from "../scripts/eval/trace"
import { MATH_NEAR_MISS_PREFIX } from "../src/core/tools/shell/shell"

const DENIED = "Lời gọi này cần người dùng xác nhận, nhưng không có giao diện để hỏi. Không chạy."

test("shellRoute: what ran is named by its scope, what did not by the text the model read", () => {
  const ran = { executed: true, ok: true, visible: "[mã thoát 0 · 0.1s · /w]\n1" }
  expect(shellRoute({ ...ran, scope: "math:1+1", readOnly: false })).toBe("math")
  expect(shellRoute({ ...ran, scope: "cmd:git status", readOnly: true })).toBe("read-only")
  expect(shellRoute({ ...ran, scope: "read:git status", readOnly: false })).toBe("read-only")
  expect(shellRoute({ ...ran, scope: "cmd!python a.py", readOnly: false })).toBe("approved")
  // Một lệnh đã chạy và thất bại thì vẫn là đã chạy.
  expect(shellRoute({ ...ran, ok: false, scope: "math:1/0", readOnly: false })).toBe("math")
  const refused = { executed: false, ok: false, readOnly: false }
  expect(shellRoute({ ...refused, scope: "cmd!python -c 1", visible: `${MATH_NEAR_MISS_PREFIX} nên chưa chạy` })).toBe("near-miss")
  expect(shellRoute({ ...refused, scope: "cmd!python a.py", visible: DENIED })).toBe("denied")
  expect(shellRoute({ ...refused, scope: "cmd!x", visible: "Người dùng từ chối chạy tool này. Lời nhắn của người dùng: eval: không có người duyệt" })).toBe("denied")
  expect(shellRoute({ ...refused, visible: "Không có thư mục /x." })).toBe("error")
  // Biến thể máy tính trả lời từ execute: một call đã thực thi và thất bại kèm gợi ý.
  expect(shellRoute({ executed: true, ok: false, readOnly: true, visible: `${MATH_NEAR_MISS_PREFIX} nên chưa chạy` })).toBe("near-miss")
  // … và việc nó từ chối một lệnh không phải phép tính cũng không chạy.
  expect(shellRoute({ executed: true, ok: false, readOnly: true, visible: "Lệnh này không phải phép tính thuần nên không chạy (agent này chỉ dùng shell để tính số)." })).toBe("denied")
  // Một lệnh đã chạy và thất bại thì vẫn là đã chạy.
  expect(shellRoute({ executed: true, ok: false, readOnly: false, scope: "cmd!x", visible: "[mã thoát 1 · 0.1s · /w]\nLỖI" })).toBe("approved")
})

test("shellExecMs reads the run time the tool writes, and nothing from another first line", () => {
  expect(shellExecMs("[mã thoát 0 · 0.3s · C:\\w]\n14.64")).toBe(300)
  expect(shellExecMs("[dừng vì quá 20s (đã giết cả các tiến trình con); … · 20.0s · /w]")).toBe(20000)
  expect(shellExecMs(DENIED)).toBeUndefined()
})

test("operandsOf: typed numbers with their decimals; formats, names and exponents are not operands", () => {
  expect(operandsOf(`awk 'BEGIN{printf "%.2f %10.4f\\n", (128.4/112-1)*100, 1.08^3}'`).map((o) => o.text)).toEqual(["128.4", "112", "1", "100", "1.08", "3"])
  expect(operandsOf('python -c "print(128.4/112)"').map((o) => o.text)).toEqual(["128.4", "112"])
  expect(operandsOf("[math]::Log10(52700000000/1e9); $x2 = 66.30").map((o) => [o.text, o.decimals])).toEqual([
    ["52700000000", 0],
    ["1e9", 0],
    ["66.30", 2],
  ])
})

const head: TraceEvent = { type: "run", trace_version: TRACE_VERSION, harness: "opentrading", harness_version: "0", provider: "p", model: "m", started_at: "2026-11-14T00:00:00Z", tools: 1 }
const answer = (q: string, text: string, requests: number): TraceEvent => ({
  type: "answer", q, rep: 1, text, outcome: "completed", unanswered: false, recoveries: [], data_gaps: [], model_steps: requests, requests, input_tokens: 0, output_tokens: 0, duration_ms: 0,
})
const call = (q: string, id: string, tool: string, command?: string): TraceEvent => ({ type: "tool_call", q, rep: 1, call_id: id, tool, input: command === undefined ? {} : { command }, step: 0 })

test("shellMetrics: routes, attempts where nothing ran, self-computed answers, operands against what was read before", () => {
  const events: TraceEvent[] = [
    head,
    { type: "question", q: "a", rep: 1, group: "A", question: "HPG tăng bao nhiêu % trong 20 phiên?", now: "2026-03-10T10:00:00+07:00" },
    call("a", "c1", "quote"),
    { type: "tool_result", q: "a", rep: 1, call_id: "c1", ok: true, visible: '{"close":[25.35,27.1]}', duration_ms: 5 },
    // 27.1 và 25.35 đã được lấy về, 20 có trong câu hỏi; 26.9 không có trong bất cứ thứ gì model đã đọc.
    call("a", "c2", "shell", `awk 'BEGIN{printf "%.4f\\n", (27.1/25.35-1)*100/20 + 26.9}'`),
    { type: "tool_result", q: "a", rep: 1, call_id: "c2", ok: true, visible: "[mã thoát 0 · 0.2s · /w]\n27.2452", duration_ms: 250, shell: { route: "math", exec_ms: 200 } },
    // Output của lệnh đầu tiên là một nguồn cho lệnh tiếp theo.
    call("a", "c3", "shell", "27.2452*2"),
    { type: "tool_result", q: "a", rep: 1, call_id: "c3", ok: true, visible: "[mã thoát 0 · 0.4s · /w]\n68.113", duration_ms: 450, shell: { route: "math", exec_ms: 400 } },
    answer("a", "HPG tăng 6,9%.", 4),
    { type: "question", q: "b", rep: 1, group: "A", question: "CAGR?", now: "2026-03-10T10:00:00+07:00" },
    call("b", "d1", "shell", "python3 calc.py"),
    { type: "tool_result", q: "b", rep: 1, call_id: "d1", ok: false, visible: DENIED, duration_ms: 1, shell: { route: "denied" } },
    answer("b", "CAGR 8,1% (tự tính).", 2),
    // Bị cắt bởi giới hạn request của lần chạy: không nói lên điều gì về harness.
    { type: "question", q: "c", rep: 1, group: "A", question: "x", now: "2026-03-10T10:00:00+07:00" },
    { ...answer("c", "", 1), abort: "cap" } as TraceEvent,
  ]
  const m = shellMetrics(readTrace(events.map((e) => JSON.stringify(e)).join("\n")))
  expect(m).toMatchObject({ attempts: 2, commands: 3, attempts_with_shell: 2, attempts_with_run: 1, attempts_all_refused: 1, self_computed: 1, requests_per_attempt: 3 })
  expect(m.routes).toMatchObject({ math: 2, denied: 1, "near-miss": 0 })
  expect(m.exec_ms).toEqual({ n: 2, mean: 300, p50: 200, max: 400 })
  expect(m.operands.total).toBe(5)
  expect(m.operands.traced).toBe(4)
  expect(m.operands.untraced.map((u) => u.value)).toEqual(["26.9"])
})

test("an operand traces only to data the model read: not a status line, not a denial, and an integer only to itself", () => {
  const events: TraceEvent[] = [
    head,
    { type: "question", q: "a", rep: 1, group: "A", question: "Khối lượng các phiên: 12543200; 13876500; 11987300. Trung bình?", now: "2026-03-10T10:00:00+07:00" },
    // Một lời từ chối có nêu một con số, và một lệnh bị từ chối: cả hai đều không phải dữ liệu.
    call("a", "c0", "shell", "python3 vol.py 77"),
    { type: "tool_result", q: "a", rep: 1, call_id: "c0", ok: false, visible: `${DENIED} (mã 77)`, duration_ms: 1, shell: { route: "denied" } },
    // 13876500 bị gõ nhầm thành 13876400; 3 là hằng số. 0.2s và exit code 0 là dòng riêng của tool.
    call("a", "c1", "shell", "(12543200+13876400+11987300)/3"),
    { type: "tool_result", q: "a", rep: 1, call_id: "c1", ok: true, visible: "[mã thoát 0 · 0.2s · /w/20]\n12802300", duration_ms: 250, shell: { route: "math", exec_ms: 200 } },
    // 20 chỉ có trong dòng trạng thái (dưới dạng 0.2s × 100, và trong tên thư mục); 77 chỉ có trong lời từ chối.
    call("a", "c2", "shell", "12802300/20 + 77"),
    { type: "tool_result", q: "a", rep: 1, call_id: "c2", ok: true, visible: "[mã thoát 0 · 0.1s · /w/20]\n640192", duration_ms: 150, shell: { route: "math", exec_ms: 100 } },
    answer("a", "Trung bình 12.802.300 cổ phiếu.", 3),
  ]
  const m = shellMetrics(readTrace(events.map((e) => JSON.stringify(e)).join("\n")))
  expect(m.operands.total).toBe(6)
  expect(m.operands.traced).toBe(3)
  expect(m.operands.untraced.map((u) => u.value)).toEqual(["13876400", "20", "77"])
})

test("a trace written before the shell field has no shell commands to count", () => {
  const events: TraceEvent[] = [
    head,
    { type: "question", q: "a", rep: 1, group: "A", question: "x", now: "2026-03-10T10:00:00+07:00" },
    call("a", "c1", "shell", "1+1"),
    { type: "tool_result", q: "a", rep: 1, call_id: "c1", ok: true, visible: "2", duration_ms: 1 },
    answer("a", "2", 1),
  ]
  expect(shellMetrics(readTrace(events.map((e) => JSON.stringify(e)).join("\n")))).toMatchObject({ attempts: 1, commands: 0, attempts_with_shell: 0 })
})

// --- Chạy lại các lệnh đã ghi lại với grammar (không có model, không có shell) ---

test("the command forms of issue #268 against the grammar: where each one ends up today", async () => {
  // Tập tạm thời, viết từ năm dạng mà issue liệt kê cho đến khi có các lệnh thật của lần chạy
  // đó. Một PR nới rộng grammar hoặc near-miss sẽ làm thay đổi các con số này, có chủ đích.
  const commands = parseCommands(await Bun.file(path.join(import.meta.dir, "fixtures", "shell-commands.jsonl")).text())
  const report = replayAll(commands)
  const synthetic = replayAll(commands.filter((c) => c.source === "issue-268" || c.source === "synthetic"))
  expect(synthetic.commands).toBe(14)
  // Grammar v2: mọi dạng awk của issue đều chạy (trước là run 3, near 1, ask 10). Các dạng python
  // được chỉ dạng cần dùng: không còn gì đi đến cổng duyệt nữa.
  expect(synthetic.total).toEqual({ run: 11, near: 3, ask: 0 })
  for (const form of ["awk-one-line", "awk-vars", "awk-printf-parens", "awk-multiline", "awk-long", "awk-newline-in-format"]) expect([form, synthetic.forms[form]!.near + synthetic.forms[form]!.ask]).toEqual([form, 0])
  expect(synthetic.forms.python).toEqual({ run: 0, near: 3, ask: 0 })
})

test("the commands gemini-3.1-flash-lite really sent on 14/11 (run R0, both shells): what runs, and what a series still needs", async () => {
  const commands = parseCommands(await Bun.file(path.join(import.meta.dir, "fixtures", "shell-commands.jsonl")).text()).filter((c) => c.source === "r0-gemini-flash-lite")
  const report = replayAll(commands)
  expect(report.commands).toBe(24)
  // Trên grammar trước v2: run 17, ask 7. v2 nhận lệnh PowerShell có biến;
  // sáu lệnh duyệt một chuỗi số được chỉ cách viết, thay vì bị từ chối.
  expect(report.total).toEqual({ run: 18, near: 6, ask: 0 })
  expect(report.forms["ps-expression"]).toEqual({ run: 9, near: 0, ask: 0 })
  expect(report.forms["awk-expression"]).toEqual({ run: 8, near: 0, ask: 0 })
  expect(report.forms["ps-vars"]).toEqual({ run: 1, near: 0, ask: 0 })
  // Một chuỗi số (MA20, 30 phiên khối lượng, độ biến động, drawdown) được viết dưới dạng mảng với vòng lặp
  // (`split(…)` + `for` trong awk, `@(…)` + `foreach` trong PowerShell): chưa phải chỉ-phép-tính.
  expect(report.forms["ps-series-loop"]).toEqual({ run: 0, near: 2, ask: 0 })
  expect(report.forms["awk-series-loop"]).toEqual({ run: 0, near: 4, ask: 0 })
  for (const c of commands.filter((c) => c.form?.endsWith("series-loop"))) expect([c.task, computeIntent(c.command, { kind: c.shell })]).toEqual([c.task, "series"])
})

/** Một câu trả lời đúng cho mỗi câu hỏi tính toán, viết theo cách prompt yêu cầu (định dạng số kiểu Việt Nam). */
const RIGHT: Record<string, string> = {
  "compute-01-pct": "HPG tăng 6,903% giữa hai ngày.",
  "compute-02-cagr": "CAGR 4 năm là 15,223%.",
  "compute-03-logreturn": "Lợi suất log quy năm: 21,659%.",
  "compute-04-ma20": "MA20 = 25,880 nghìn đồng.",
  "compute-05-volume": "Phiên cuối bằng 94,18% khối lượng trung bình 30 phiên.",
  "compute-06-rs": "RS = 6,732 điểm %.",
  "compute-07-volatility": "Độ biến động quy năm là 16,255%.",
  "compute-08-eps": "EPS = 6.120,00 đồng.",
  "compute-09-pe": "P/E = 15,768 lần.",
  "compute-10-portfolio": "Lợi suất danh mục là 5,418%.",
  "compute-11-compound": "Số tiền cuối kỳ: 143.178.841 đồng.",
  "compute-12-drawdown": "Max drawdown là 13,707%.",
}
/** Cùng các câu hỏi được trả lời lệch 1%, và một câu chỉ trả lời bằng các đầu vào. */
const WRONG: Record<string, string> = {
  "compute-01-pct": "HPG tăng 6,972% giữa hai ngày.",
  "compute-02-cagr": "CAGR 4 năm là 15,375%.",
  "compute-09-pe": "P/E = 15,926 lần.",
  "compute-11-compound": "Số tiền cuối kỳ: 144.610.630 đồng.",
  "compute-08-eps": "Lợi nhuận 1.315.800.000.000 đồng, 215.000.000 cổ phiếu.",
}

test("the compute labels mark a right answer right and a wrong one wrong, as the scorer reads them", async () => {
  const text = await Bun.file(path.join(import.meta.dir, "..", "scripts", "eval", "questions", "compute.json")).text()
  const labels = parseLabels(text)
  const scored = (id: string, said: string) => {
    const q = parseQuestions(text).find((x) => x.id === id)!
    const events: TraceEvent[] = [head, { type: "question", q: id, rep: 1, group: q.group, question: q.question, now: q.now }, answer(id, said, 2)]
    return scoreAttempt(readTrace(events.map((e) => JSON.stringify(e)).join("\n")).attempts[0]!, labels)!.correct
  }
  for (const [id, said] of Object.entries(RIGHT)) expect([id, scored(id, said)]).toEqual([id, true])
  for (const [id, said] of Object.entries(WRONG)) expect([id, scored(id, said)]).toEqual([id, false])
  expect(Object.keys(RIGHT)).toHaveLength(labels.size)
})

test("the compute question set parses as questions and every question has a label", async () => {
  const text = await Bun.file(path.join(import.meta.dir, "..", "scripts", "eval", "questions", "compute.json")).text()
  const questions = parseQuestions(text)
  expect(questions).toHaveLength(12)
  expect(parseLabels(text).size).toBe(12)
})

test("15/11: a dropped zero is untraced; a unit change still traces", () => {
  const events: TraceEvent[] = [
    head,
    { type: "question", q: "a", rep: 1, group: "A", question: "Lợi nhuận sau thuế 1.315.800.000.000 đồng, 215.000.000 cổ phiếu, giá 52,7 nghìn đồng. EPS?", now: "2026-03-10T10:00:00+07:00" },
    call("a", "c1", "shell", "$earnings = 1315800000000; $shares = 21500000; $earnings / $shares; 52700 / 1000"),
    { type: "tool_result", q: "a", rep: 1, call_id: "c1", ok: true, visible: "[mã thoát 0 · 0.2s · /w]\n61200\n52.7", duration_ms: 250, shell: { route: "math", exec_ms: 200 } },
    answer("a", "EPS 61.200 đồng.", 2),
  ]
  const m = shellMetrics(readTrace(events.map((e) => JSON.stringify(e)).join("\n")))
  expect(m.operands.untraced.map((u) => u.value)).toEqual(["21500000"])
  expect(m.operands.traced).toBe(2)
})

test("the commands of the 15/11 runs on main that #289 still denied now get the hint", async () => {
  const commands = parseCommands(await Bun.file(path.join(import.meta.dir, "fixtures", "shell-commands.jsonl")).text()).filter((c) => c.source === "r2-gemini-flash-lite")
  expect(replayAll(commands).total).toEqual({ run: 0, near: commands.length, ask: 0 })
})

test("the 38 PowerShell commands of the 25/11 measurement (#268, nemotron-3.5-super): labels run, nothing reaches the gate", async () => {
  const commands = parseCommands(await Bun.file(path.join(import.meta.dir, "fixtures", "shell-commands.jsonl")).text()).filter((c) => c.source === "m268-nemotron")
  const report = replayAll(commands)
  // Trước khi có nhãn trong grammar: run 17, near 13, ask 8.
  expect(report.total).toEqual({ run: 29, near: 9, ask: 0 })
  expect(report.forms.ran).toEqual({ run: 17, near: 0, ask: 0 })
  const reasons: Record<string, number> = {}
  for (const c of commands) {
    const miss = computeIntent(c.command, { kind: c.shell })
    if (miss) reasons[miss] = (reasons[miss] ?? 0) + 1
  }
  // "series" là lý do được đưa ra cho 11 trong số đó, có mảng hoặc vòng lặp ở hai lệnh.
  expect(reasons).toEqual({ series: 5, brackets: 2, write: 1, subexpression: 1 })
})

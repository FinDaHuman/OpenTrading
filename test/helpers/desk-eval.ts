import { readFileSync } from "node:fs"
import path from "node:path"
import { z } from "zod"
import { DESK_SIZES } from "../../src/core/desk/types"
import { PLAYBOOKS } from "../../src/core/desk/playbooks"

/**
 * Eval Ultradesk (ADR 0006): một playbook có trả lời tốt hơn một agent đơn lẻ không, và với chi phí bao nhiêu?
 * Phương pháp của Anthropic cho hệ thống research của họ: ~20 câu hỏi thật, một LLM giám khảo với một
 * prompt chấm điểm độ chính xác sự kiện, trích dẫn, độ đầy đủ và độ có căn cứ từ 0–1, chạy mẫu nhỏ
 * trước. Đường cơ sở ("single") là đường mặc định hiện nay khi không có ultradesk: agent chính
 * với mọi tool, bao gồm các subagent mà một skill có thể tạo ra (request của chúng cũng được tính). Hai
 * câu trả lời được hiển thị ẩn danh là A và B (blindText loại bỏ những gì có thể làm lộ desk);
 * nhánh nào là A được luân phiên theo từng ca để thiên lệch vị trí được trung bình hóa. Test offline kiểm tra file này; scripts/dev/desk-eval.ts
 * chạy các nhánh và giám khảo trên model thật (quota của người dùng, không bao giờ là của test).
 */

export const DeskEvalCase = z.object({
  id: z.number().int().positive(),
  playbook: z.string(),
  /** Những gì người dùng sẽ gõ; agent đơn lẻ nhận đúng điều này. */
  question: z.string().min(10),
  /** Những gì desk_run sẽ nhận cho cùng câu hỏi. */
  args: z.record(z.string(), z.unknown()),
  size: z.enum(DESK_SIZES as [string, ...string[]]).optional(),
  /**
   * Các sự kiện tham chiếu mà giám khảo có thể dựa vào (giám khảo không có tool): không có chúng, độ chính xác trên
   * một ca kiểm chứng sự kiện chỉ đo câu trả lời nghe chắc chắn đến đâu, chứ không đo nó có đúng không. Được
   * người dùng điền vào từ một nguồn họ tin cậy; không bao giờ đoán.
   */
  tham_chieu: z.string().optional(),
})
export type DeskEvalCase = z.infer<typeof DeskEvalCase>

export function loadDeskCases(root: string): DeskEvalCase[] {
  const raw = JSON.parse(readFileSync(path.join(root, "test/fixtures/desk-eval/cases.json"), "utf8")) as unknown[]
  return raw.map((c) => DeskEvalCase.parse(c))
}

/** Các args của một ca phải hợp lệ với playbook của nó (nếu không thì nhánh desk sẽ từ chối chúng). */
export function caseProblems(cases: DeskEvalCase[]): string[] {
  const problems: string[] = []
  const ids = new Set<number>()
  for (const c of cases) {
    if (ids.has(c.id)) problems.push(`#${c.id}: id trùng`)
    ids.add(c.id)
    const playbook = PLAYBOOKS.find((p) => p.meta.name === c.playbook)
    if (!playbook) problems.push(`#${c.id}: không có playbook ${c.playbook}`)
    else if (!playbook.meta.args.safeParse(c.args).success) problems.push(`#${c.id}: args sai cho ${c.playbook}`)
  }
  return problems
}

export interface ArmResult {
  text: string
  /** Các request model mà nhánh đã thực hiện (request của giám khảo được đếm riêng). */
  requests: number
  tokens: number
  seconds: number
  error?: string
}

export const CRITERIA = ["chinh_xac", "trich_dan", "day_du", "co_so_du_lieu"] as const
const Score = z.object(Object.fromEntries(CRITERIA.map((k) => [k, z.number().min(0).max(1)])) as Record<(typeof CRITERIA)[number], z.ZodNumber>)
export const JudgeVerdict = z.object({ a: Score, b: Score, tot_hon: z.enum(["a", "b", "hoa"]), ly_do: z.string() })
export type JudgeVerdict = z.infer<typeof JudgeVerdict>

/** Id lẻ hiển thị câu trả lời của desk là A, id chẵn là B. */
export const deskIsA = (id: number) => id % 2 === 1

/**
 * Những gì có thể cho giám khảo biết câu trả lời nào là của desk: tiêu đề bảng do code dựng, ghi chú resume
 * và ghi chú cắt, các từ ngữ sản phẩm. Được áp dụng như nhau cho cả hai câu trả lời.
 */
const GIVEAWAYS = [
  /^\*\*Bảng điểm[^\n]*\(tính bằng code[^\n]*\*\*\s*$/gim,
  /^\*\*Kiểm chứng số liệu của hai phe:\*\*\s*$/gim,
  /^.*(\/desk resume|Run bị cắt|run ultradesk|desk_run|<thong_bao_desk>).*$/gim,
  /\b(ultradesk|playbook|subagent)\b/gi,
]

export function blindText(text: string): string {
  return GIVEAWAYS.reduce((t, re) => t.replace(re, ""), text)
    .replace(/\n{3,}/g, "\n\n")
    .trim()
}

export function judgePrompt(c: DeskEvalCase, a: string, b: string): string {
  return [
    "Bạn chấm hai câu trả lời cho cùng một câu hỏi về chứng khoán Việt Nam. Không biết câu nào do hệ thống nào viết; đừng ưu tiên câu dài hơn hay câu đứng trước.",
    `Câu hỏi: ${c.question}`,
    ...(c.tham_chieu ? [`Dữ kiện tham chiếu (đáng tin, dùng để chấm chinh_xac): ${c.tham_chieu}`] : []),
    `<tra_loi_a>\n${a}\n</tra_loi_a>`,
    `<tra_loi_b>\n${b}\n</tra_loi_b>`,
    "Chấm mỗi câu trả lời theo 4 tiêu chí, mỗi tiêu chí từ 0 đến 1:",
    "- chinh_xac: số liệu và nhận định có đúng, nhất quán, không bịa (số không có nguồn mà đáng ngờ thì trừ điểm).",
    "- trich_dan: mỗi số quan trọng có nguồn và thời điểm.",
    "- day_du: trả lời hết câu hỏi, nêu cả rủi ro hoặc phía ngược lại khi câu hỏi cần.",
    "- co_so_du_lieu: kết luận dựa trên dữ liệu đã lấy, không phải ý kiến chung chung; không khuyến nghị mua bán thiếu cơ sở.",
    'Chỉ trả về một khối JSON: {"a":{"chinh_xac":0..1,"trich_dan":0..1,"day_du":0..1,"co_so_du_lieu":0..1},"b":{…},"tot_hon":"a"|"b"|"hoa","ly_do":"một câu"}',
  ].join("\n")
}

/** JSON của giám khảo, lấy từ một khối có rào (fenced) hoặc {...} đầu tiên; undefined khi nó không hợp lệ. */
export function parseJudge(text: string): JudgeVerdict | undefined {
  const fenced = /```(?:json)?\s*([\s\S]*?)```/.exec(text)?.[1]
  const start = text.indexOf("{")
  const end = text.lastIndexOf("}")
  for (const candidate of [fenced, start >= 0 && end > start ? text.slice(start, end + 1) : undefined]) {
    if (!candidate) continue
    try {
      const parsed = JudgeVerdict.safeParse(JSON.parse(candidate))
      if (parsed.success) return parsed.data
    } catch {
      // thử ứng viên tiếp theo
    }
  }
  return undefined
}

export const overall = (s: JudgeVerdict["a"]) => CRITERIA.reduce((n, k) => n + s[k], 0) / CRITERIA.length

export interface Row {
  id: number
  playbook: string
  single?: ArmResult
  desk?: ArmResult
  /** Điểm tổng 0–1 cho mỗi nhánh, khi giám khảo đã trả lời. */
  scores?: { desk: number; single: number }
  winner?: "desk" | "single" | "tie"
  reason?: string
  judgeRequests: number
}

export interface EvalDeps {
  single(c: DeskEvalCase): Promise<ArmResult>
  desk(c: DeskEvalCase): Promise<ArmResult>
  judge(prompt: string): Promise<{ text: string; requests: number }>
  log?(line: string): void
}

const failed = (error: unknown): ArmResult => ({ text: "", requests: 0, tokens: 0, seconds: 0, error: error instanceof Error ? error.message : String(error) })

/** Mỗi lần một ca (các gói miễn phí đếm request theo phút): single, desk, rồi đến giám khảo. */
export async function runDeskEval(cases: DeskEvalCase[], deps: EvalDeps, arms: { single: boolean; desk: boolean } = { single: true, desk: true }): Promise<Row[]> {
  const rows: Row[] = []
  for (const c of cases) {
    const row: Row = { id: c.id, playbook: c.playbook, judgeRequests: 0 }
    if (arms.single) row.single = await deps.single(c).catch(failed)
    if (arms.desk) row.desk = await deps.desk(c).catch(failed)
    // Một nhánh đã thất bại hoặc bị cắt (quota, giới hạn tần suất) không được chấm: hạ tầng không phải là chất lượng.
    const broken = [row.single, row.desk].some((a) => a?.error)
    if (broken) row.reason = "chưa chấm (hạ tầng)"
    else if (row.single?.text && row.desk?.text) {
      const [deskText, singleText] = [blindText(row.desk.text), blindText(row.single.text)]
      const [a, b] = deskIsA(c.id) ? [deskText, singleText] : [singleText, deskText]
      const judged = await deps.judge(judgePrompt(c, a, b)).catch((e) => ({ text: "", requests: 0, error: e }))
      row.judgeRequests = judged.requests
      const verdict = parseJudge(judged.text)
      if (verdict) {
        const [deskScore, singleScore] = deskIsA(c.id) ? [verdict.a, verdict.b] : [verdict.b, verdict.a]
        row.scores = { desk: overall(deskScore), single: overall(singleScore) }
        const pick = verdict.tot_hon === "hoa" ? "tie" : (verdict.tot_hon === "a") === deskIsA(c.id) ? "desk" : "single"
        row.winner = pick
        row.reason = verdict.ly_do
      } else row.reason = "judge không trả JSON hợp lệ"
    }
    deps.log?.(rowLine(row))
    rows.push(row)
  }
  return rows
}

export function rowLine(r: Row) {
  const arm = (a?: ArmResult) => (!a ? "—" : a.error ? `lỗi: ${a.error.slice(0, 60)}` : `${a.requests} req · ${a.seconds}s`)
  const winner = r.winner === "single" ? "mặc định" : r.winner === "tie" ? "hoà" : r.winner
  const scores = r.scores ? `desk ${r.scores.desk.toFixed(2)} vs mặc định ${r.scores.single.toFixed(2)} → ${winner}` : r.reason ?? "chưa chấm"
  return `#${r.id} ${r.playbook}: mặc định ${arm(r.single)} · desk ${arm(r.desk)} · ${scores}`
}

/** Các ngưỡng mà ADR 0006 yêu cầu; là heuristic, được nêu rõ để quyết định không được đưa ra bằng mắt. */
export const WORTH = { minDelta: 0.1, minWinRate: 0.6 }

export interface Summary {
  judged: number
  deskMean: number
  singleMean: number
  deskWins: number
  singleWins: number
  ties: number
  requests: { desk: number; single: number; judge: number }
  perPlaybook: Record<string, { judged: number; deskMean: number; singleMean: number; deskRequests: number; singleRequests: number }>
  worth: boolean
}

export function summarize(rows: Row[]): Summary {
  const judged = rows.filter((r) => r.scores)
  const mean = (xs: number[]) => (xs.length ? xs.reduce((a, b) => a + b, 0) / xs.length : 0)
  const sum = (xs: number[]) => xs.reduce((a, b) => a + b, 0)
  const perPlaybook: Summary["perPlaybook"] = {}
  for (const name of [...new Set(rows.map((r) => r.playbook))]) {
    const mine = rows.filter((r) => r.playbook === name)
    const scored = mine.filter((r) => r.scores)
    perPlaybook[name] = {
      judged: scored.length,
      deskMean: mean(scored.map((r) => r.scores!.desk)),
      singleMean: mean(scored.map((r) => r.scores!.single)),
      deskRequests: sum(mine.map((r) => r.desk?.requests ?? 0)),
      singleRequests: sum(mine.map((r) => r.single?.requests ?? 0)),
    }
  }
  const deskMean = mean(judged.map((r) => r.scores!.desk))
  const singleMean = mean(judged.map((r) => r.scores!.single))
  const deskWins = judged.filter((r) => r.winner === "desk").length
  return {
    judged: judged.length,
    deskMean,
    singleMean,
    deskWins,
    singleWins: judged.filter((r) => r.winner === "single").length,
    ties: judged.filter((r) => r.winner === "tie").length,
    requests: { desk: sum(rows.map((r) => r.desk?.requests ?? 0)), single: sum(rows.map((r) => r.single?.requests ?? 0)), judge: sum(rows.map((r) => r.judgeRequests)) },
    perPlaybook,
    worth: judged.length > 0 && deskMean - singleMean >= WORTH.minDelta && deskWins / judged.length >= WORTH.minWinRate,
  }
}

/** Số request mà lần chạy có thể tiêu trước khi nó bắt đầu: ước tính của desk, ~10 cho mỗi câu trả lời single, 1 cho mỗi lần chấm. */
export function projectedRequests(cases: DeskEvalCase[], arms: { single: boolean; desk: boolean }, defaultSize: string) {
  let n = 0
  for (const c of cases) {
    const playbook = PLAYBOOKS.find((p) => p.meta.name === c.playbook)
    if (arms.desk && playbook) n += playbook.meta.estimate(playbook.meta.args.parse(c.args), (c.size ?? defaultSize) as never).requests
    if (arms.single) n += 10
    if (arms.single && arms.desk) n += 1
  }
  return n
}

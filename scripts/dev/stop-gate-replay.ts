import { readFileSync } from "node:fs"
import path from "node:path"
import type { ModelMessage } from "ai"
import {
  claimsFetch,
  figureSources,
  FRAGMENT_MAX_CHARS,
  isEmptyAnswer,
  isFragment,
  isPromise,
  PROMISE_MAX_CHARS,
  ranDataTool,
  stripEchoes,
  ungroundedInTurn,
  UNFETCHED_MIN_FIGURES,
  unfetchedFigures,
} from "../../src/core/loop/stop-gate"
import { stripMarkup } from "../../src/core/loop/markup"
import { sessionsDir } from "../../src/core/session/store"
import { sessionFiles } from "./session-files"

/**
 * Chạy các kiểm tra văn bản của stop gate trên câu trả lời cuối của mọi lượt đã lưu, offline: không cần model, không
 * key, không tốn quota. Cho thấy những câu trả lời cũ nào gate sẽ trả lại (chỉ lặp lại các dòng todo,
 * hoặc không có gì) và những câu trả lời thật nào bị stripEchoes cắt mất dòng, để một pattern bắn nhầm trên
 * câu trả lời thật được phát hiện trước khi được phát hành.
 *
 * Kiểm tra số liệu-chưa-fetch được đo theo ba cách. Các lượt thật mà không có data tool nào chạy là những gì
 * nó sẽ trả lại. Hai hàng stress dùng lại câu trả lời từ các lượt mà có tool đã chạy:
 * khi không kèm tool result, chúng đóng vai một câu trả lời bịa (đo xem nó bắt được bao nhiêu), và
 * khi có kèm, chúng đóng vai một câu hỏi nối tiếp lặp lại số liệu đã fetch (đo xem nó bắn nhầm bao thường xuyên,
 * là cận trên: một câu hỏi nối tiếp thật còn có câu trả lời trước đó trong lịch sử).
 *
 * Cách chạy: bun scripts/dev/stop-gate-replay.ts [--dir <thư mục sessions>] [--show 20]
 */

const args = process.argv.slice(2)
const flag = (name: string) => {
  const i = args.indexOf(name)
  return i >= 0 ? args[i + 1] : undefined
}
const dir = flag("--dir") ?? sessionsDir()
const show = Number(flag("--show") ?? 20)

const textOf = (message: ModelMessage) =>
  typeof message.content === "string"
    ? message.content
    : message.content.flatMap((part) => (part.type === "text" ? [part.text] : [])).join("")

let turns = 0
const empty: string[] = []
const stripped: string[] = []
const promises: string[] = []
/** Các câu trả lời cuối mà kiểm tra lời hứa (promise check) có thể bắn nhầm: ngắn, không có tool call. */
let short = 0
/** Các đoạn mở đầu thật (text đi kèm một tool call): kiểm tra lời hứa nhận ra được bao nhiêu. */
let preambles = 0
const missed: string[] = []
const fragments: string[] = []
const unfetched: string[] = []
/** Các lượt không có data tool nào chạy, và những lượt trong số đó tự nhận là đã fetch dữ liệu. */
let noData = 0
let claiming = 0
/** Các câu trả lời có lời khẳng định và số liệu từ các lượt có data tool: các hàng stress. */
let cited = 0
let caught = 0
const misfired: string[] = []
/** Câu trả lời cuối của các lượt không có tool call nào: nhóm mà kiểm tra fragment đánh giá. */
let toolless = 0
/** Câu trả lời của các lượt có tool result, và những câu chứa số liệu không có trong result hay lượt trước nào. */
let judged = 0
const ungrounded: string[] = []
for (const file of sessionFiles(dir)) {
  let last: ModelMessage | undefined
  let toolsInTurn = false
  /** Các lượt trước, rồi đến các message của lượt này tính đến hiện tại. */
  const history: ModelMessage[] = []
  let turn: ModelMessage[] = []
  for (const line of readFileSync(file, "utf8").split("\n")) {
    if (!line.trim()) continue
    let entry: { type?: string; message?: ModelMessage }
    try {
      entry = JSON.parse(line)
    } catch {
      continue
    }
    if (entry.type === "message" && entry.message) turn.push(entry.message)
    if (entry.type === "message" && entry.message?.role === "tool") toolsInTurn = true
    if (entry.type === "message" && entry.message?.role === "assistant") {
      last = entry.message
      const said = textOf(last).trim()
      if (said && typeof last.content !== "string" && last.content.some((p) => p.type === "tool-call")) {
        preambles++
        if (!isPromise(said)) missed.push(`${path.relative(dir, file)}: ${said.replace(/\s+/g, " ").slice(0, 100)}`)
      }
    }
    if (entry.type !== "turn_end") continue
    if (!last) {
      history.push(...turn)
      turn = []
      continue
    }
    turns++
    const text = textOf(last)
    const where = `${path.relative(dir, file)}: ${text.replace(/\s+/g, " ").trim().slice(0, 100)}`
    // Chỉ một bước cuối không có tool call mới bị đánh giá là lời hứa (quy tắc của gate).
    const calls = typeof last.content !== "string" && last.content.some((p) => p.type === "tool-call")
    if (isEmptyAnswer(text)) empty.push(where)
    else {
      if (stripEchoes(text) !== text) stripped.push(where)
      if (!calls && text.trim().length <= PROMISE_MAX_CHARS) short++
      if (!calls && isPromise(text)) promises.push(where)
      if (!calls && !toolsInTurn) {
        toolless++
        if (isFragment(text)) fragments.push(where)
      }
      if (!calls) {
        // Lượt đó như gate nhìn thấy: lịch sử và tin nhắn của người dùng, không có tool result của chính nó.
        const asked = figureSources([...history, ...turn.filter((m) => m.role === "user")])
        const missing = asked === undefined ? [] : unfetchedFigures(text, asked)
        if (!ranDataTool(turn)) {
          noData++
          if (claimsFetch(text)) claiming++
          if (missing.length >= UNFETCHED_MIN_FIGURES) unfetched.push(`${where} [${missing.join(" ")}]`)
        } else if (claimsFetch(text) && asked !== undefined && unfetchedFigures(text, "").length > 0) {
          cited++
          if (missing.length >= UNFETCHED_MIN_FIGURES) caught++
          const left = unfetchedFigures(text, figureSources([...history, ...turn.slice(0, -1)]) ?? "")
          if (left.length >= UNFETCHED_MIN_FIGURES) misfired.push(`${where} [${left.join(" ")}]`)
        }
      }
    }
    const figures = ungroundedInTurn([...history, ...turn.filter((m) => m.role === "user")], turn)
    if (figures) {
      judged++
      if (figures.length > 0) ungrounded.push(`${where} [${figures.join(" ")}]`)
    }
    history.push(...turn)
    turn = []
    last = undefined
    toolsInTurn = false
  }
}

console.log(`${turns} lượt đã lưu trong ${dir}`)
console.log(`\nCổng dừng sẽ gửi lại model (rỗng hoặc chỉ có dòng todo): ${empty.length}`)
for (const line of empty.slice(0, show)) console.log(`  ${line}`)
console.log(`\nCâu trả lời thật bị cắt dòng chép todo: ${stripped.length}`)
for (const line of stripped.slice(0, show)) console.log(`  ${line}`)
console.log(`\nBị coi là "hứa mà không làm" (sẽ gửi lại model): ${promises.length}`)
for (const line of promises.slice(0, show)) console.log(`  ${line}`)
console.log(`  (trên ${short} câu trả lời cuối ngắn ≤${PROMISE_MAX_CHARS} ký tự, không gọi tool — nhóm dễ báo nhầm nhất)`)
console.log(`
Bị coi là "mẩu câu nối tiếp" (sẽ gửi lại model): ${fragments.length}`)
for (const line of fragments.slice(0, show)) console.log(`  ${line}`)
console.log(`  (trên ${toolless} câu trả lời cuối của lượt không gọi tool; chỉ xét câu ≤${FRAGMENT_MAX_CHARS} ký tự)`)
console.log(`
Bị coi là "số liệu không có tool nào lấy" (sẽ gửi lại model): ${unfetched.length}`)
for (const line of unfetched.slice(0, show)) console.log(`  ${line}`)
console.log(`  (trên ${noData} câu trả lời cuối của lượt không có tool dữ liệu; ${claiming} câu trong đó nêu nguồn hoặc nói đã lấy dữ liệu)`)
console.log(`  Thử tải, trên ${cited} câu trả lời có nguồn và số của lượt có tool:`)
console.log(`  - bỏ kết quả tool đi (giống số bịa): bắt được ${caught}/${cited}`)
console.log(`  - giữ kết quả tool (giống lượt sau nhắc lại số đã lấy): báo nhầm ${misfired.length}/${cited}`)
for (const line of misfired.slice(0, show)) console.log(`    ${line}`)
console.log(`
Số không có trong kết quả tool (lượt có tool, chỉ đo, chưa gửi lại model): ${ungrounded.length}/${judged}`)
for (const line of ungrounded.slice(0, show)) console.log(`  ${line}`)
console.log(`
Câu dạo đầu thật (kèm gọi tool) nhận ra là lời hứa: ${preambles - missed.length}/${preambles}`)
for (const line of missed.slice(0, show)) console.log(`  sót: ${line}`)

// Markup của harness (loop/markup.ts) trên mọi text của assistant ở mọi bước, kể cả subagents:
// những gì nó cắt bỏ, để một câu trả lời thật bị mất text hiện ra ở đây trước khi bộ lọc được phát hành.
const markupHits: string[] = []
let assistantTexts = 0
for (const file of sessionFiles(dir)) {
  for (const line of readFileSync(file, "utf8").split("\n")) {
    if (!line.trim()) continue
    let entry: { type?: string; message?: ModelMessage }
    try {
      entry = JSON.parse(line)
    } catch {
      continue
    }
    if (entry.type !== "message" || entry.message?.role !== "assistant") continue
    const text = textOf(entry.message)
    if (!text.trim()) continue
    assistantTexts++
    const { text: kept, tags } = stripMarkup(text)
    if (tags.length === 0) continue
    const lost = text.length - kept.length
    markupHits.push(
      `${path.relative(dir, file)} [${tags.join(",")}] −${lost} ký tự, còn ${kept.length}: ${kept.replace(/\s+/g, " ").slice(0, 80) || "(rỗng)"}`,
    )
  }
}
console.log(`\nMarkup harness bị bỏ (mọi bước, cả subagent): ${markupHits.length}/${assistantTexts} đoạn`)
for (const line of markupHits.slice(0, show)) console.log(`  ${line}`)

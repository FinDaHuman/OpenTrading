import type { Ablations } from "../ablation"
import { isCallTag, stripMarkup } from "./markup"
import { answerFigures, sourceNumbers, tracesTo, ungroundedFigures } from "./figures"
import type { ModelMessage, StepResult, ToolSet } from "ai"
import { hasOpenTodos, LEGACY_TODO_PREFIX, TODO_PREFIX, TODO_WRITE, VI_TODO_PREFIX, type Todo } from "../tools/todos"

/**
 * Khi nào một lượt được phép kết thúc. Mọi harness đã đọc (Claude Code, Codex, opencode, Gemini CLI) đều kết thúc
 * một lượt khi model không gọi tool nào; khác nhau ở cổng kiểm tra tại thời điểm đó. Cổng này chỉ là code
 * — không có lời gọi model nào chấm câu trả lời (quota) — và chỉ tốn một request cho bước cuối
 * vốn đã hỏng, không bao giờ cho một câu trả lời hợp lệ.
 *
 * Gặp ngày 29/10 với gemini-3.1-flash-lite: một lượt mà toàn bộ câu trả lời là
 * "*(Đã hoàn thành các việc cần làm)*" (model lặp lại trạng thái todo của chính nó) đã kết thúc như là xong.
 */

/** Số request phục hồi tối đa một lượt được dùng: cổng không bao giờ lặp vô hạn. */
export const MAX_RECOVERIES = 2

export type RecoveryKind = "malformed" | "text-call" | "length" | "empty" | "promise" | "fragment" | "unfetched" | "draft" | "question-echo" | "nudge-echo"

/** Những gì bước cuối của request gần nhất tạo ra. */
export interface LastStep {
  /** Văn bản của riêng bước đó (phần mở đầu của bước trước không phải câu trả lời). */
  text: string
  /** Những gì người dùng gõ ở lượt này, để phát hiện câu trả lời chỉ lặp lại nó. */
  userText?: string
  /** Các tool nó đã gọi. */
  toolNames: string[]
  /** Finish reason thống nhất của SDK (stop, length, content-filter…). */
  finish?: string
  /** Finish reason riêng của provider (Gemini: MALFORMED_FUNCTION_CALL, SAFETY…). */
  rawFinish?: string
  /** Nó đã stream phần reasoning. */
  reasoned?: boolean
  /** Bước này đến ngay sau các tool result. */
  afterTools?: boolean
  /** Một tool đã chạy trong lượt này (một mẩu dở dang chỉ bị đánh giá ở lượt không có tool nào). */
  toolsInTurn?: boolean
  /** Một tool khác todo_write đã chạy trong lượt này: có dữ liệu để trả lời. */
  dataInTurn?: boolean
  /**
   * Các data tool mà lượt này thiếu dữ liệu (loop/failures.ts), và liệu có tool nào ngoài các tool
   * của harness trả về thứ gì đó không. Undefined = chưa đo (đánh giá như trước).
   */
  gaps?: readonly string[]
  usableData?: boolean
  /** Một data tool (MCP, web) đã trả về dữ liệu trong lượt này. */
  fetchedData?: boolean
  /** Các data tool đã trả về lỗi của chính chúng trong lượt này (loop/failures.ts errored). */
  errored?: readonly string[]
  /** Các số liệu được trình bày như dữ liệu đã lấy về nhưng không có gì đứng sau (xem unfetchedFigures). */
  unfetched?: number
}

export type Verdict =
  | { action: "accept" }
  | { action: "continue"; kind: RecoveryKind; nudge: string; toolChoice: "auto" | "none" }
  /** Hỏng và không còn lượt phục hồi (hoặc phục hồi cũng không giúp được): kết thúc lượt và nói rõ điều đó. */
  | { action: "give-up"; kind: RecoveryKind | "blocked" }

/** Một lời gọi model định gửi nhưng bị sai định dạng, hoặc một lời gọi ở chỗ không được phép gọi. */
const MALFORMED = /^(MALFORMED_FUNCTION_CALL|UNEXPECTED_TOOL_CALL)$/i
/** Bị bộ lọc của provider chặn: hỏi lại cũng nhận cùng câu trả lời. */
const BLOCKED = /^(SAFETY|RECITATION|BLOCKLIST|PROHIBITED_CONTENT|SPII|IMAGE_SAFETY|LANGUAGE)$/i

export const RESCUE_MALFORMED =
  "<nhac_nho>\nThe last tool call was malformed, so it did not run. Call the tool again with valid arguments, or answer the user if you have enough data.\n</nhac_nho>"
/**
 * Bước này chỉ là một tool call viết dạng văn bản (DSML của DeepSeek trong issues #268 và #278, một
 * khối `<tool_call>`): markup.ts đã gỡ nó ra và không có gì chạy. Tools vẫn bật. Cơ chế cứu câu trả lời rỗng
 * sẽ tắt chúng ngay sau các tool result, và khi đó model sẽ tự nhẩm phép tính
 * mà nó định chạy.
 */
export const RESCUE_TEXT_CALL =
  "<nhac_nho>\nThe last tool call was written out as text in the answer, so it did not run. Make that call as a real tool call in this step, or answer the user if you have enough data. Never write tool-call tags as text.\n</nhac_nho>"
export const RESCUE_LENGTH =
  "<nhac_nho>\nThe answer was cut off at the output length limit. Continue right where it stopped: no apology, no recap of what was written.\n</nhac_nho>"
/** Lời nhắc của Gemini CLI sau một câu trả lời rỗng: đưa ra câu trả lời, hoặc gọi tool khi thiếu dữ liệu. */
export const RESCUE_EMPTY =
  "<nhac_nho>\nYou have not written any answer for the user. Answer now from the data you have, or call a tool if data is missing. Do not write a task-status line.\n</nhac_nho>"
export const RESCUE_PROMISE =
  "<nhac_nho>\nThe last step ended without any tool call. If data is missing, call a tool in this step; if you have enough, answer the user.\n</nhac_nho>"
export const RESCUE_FRAGMENT =
  "<nhac_nho>\nAnswer the user's latest message above directly; call tools if you need data.\n</nhac_nho>"
export const RESCUE_UNFETCHED =
  "<nhac_nho>\nNo tool has run in this turn. Call a tool for the data in this step before writing any figures; if it cannot be fetched, say the data is missing and write no numbers.\n</nhac_nho>"
export const RESCUE_DRAFT =
  "<nhac_nho>\nYou have not written the answer for the user. Write the complete answer now from the tool results above, following the loaded skill's structure; mark any section without data as missing. Do not write an outline, a plan or tool names.\n</nhac_nho>"
/** Một bản nháp viết trước khi có dữ liệu: lấy dữ liệu trước, hoặc trả lời. */
export const RESCUE_DRAFT_FETCH =
  "<nhac_nho>\nYou have not written the answer for the user and no data was fetched this turn. Call tools for the data in this step, then answer; do not write an outline, a plan or tool names.\n</nhac_nho>"
/**
 * Phép tính trong các bước tắt tool (#327): ở đây không có `shell`, nên một số liệu còn thiếu được tính
 * ngay trong câu trả lời, ghi rõ mọi đầu vào và đánh dấu kết quả là ước tính của chính
 * model. "tự tính" giữ cho DERIVED của figures.ts và kiểm tra nguồn NOT_FETCHED đọc được nó.
 */
export const ESTIMATE_RULE = 'If a figure still has to be computed, work it out from exactly the numbers the tools returned: write the formula with every input number, and mark the result "tự tính, ước tính".'
/** Tắt tool (cách này đã khắc phục các câu trả lời rỗng của 2.5-flash-lite). */
export const RESCUE_EMPTY_FINAL = `Answer the user's question from the tool results above. Call no more tools. ${ESTIMATE_RULE}`

/** Những gì một lượt không lấy được dữ liệu đang thiếu: các nguồn bị lỗi, và các data tool đã trả về lỗi. */
export interface NoData {
  gaps: string[]
  errored: string[]
}

/**
 * Các data tool mà một lượt đã gọi nhưng không thu được gì; undefined khi có dữ liệu trả về.
 * Các nguồn lỗi được tính khi không data tool nào mang về dữ liệu (một tool đồng hồ hay file vẫn có thể đã chạy),
 * như trước đây. Các tool trả về lỗi của chính chúng chỉ được tính khi không có gì khác cho thứ để
 * trả lời (#414: khi chỉ có lỗi MCP, cơ chế cứu yêu cầu một câu trả lời "from the tool results
 * above", model không có gì để viết và lặp lại nguyên chỉ dẫn).
 */
export function noDataFrom(last: Pick<LastStep, "gaps" | "errored" | "fetchedData" | "usableData">): NoData | undefined {
  if (last.fetchedData !== false) return undefined
  const gaps = [...(last.gaps ?? [])]
  const errored = last.usableData ? [] : (last.errored ?? []).filter((name) => !gaps.includes(name))
  return gaps.length > 0 || errored.length > 0 ? { gaps, errored } : undefined
}

/** Cách cơ chế cứu thiếu dữ liệu bắt đầu: vòng lặp bỏ lời nhắc lỗi đi kèm bên cạnh nó (cùng các chỗ thiếu). */
export const GAPS_RESCUE_START = "<nhac_nho>\nThese sources returned no data this turn:"

/**
 * Một câu trả lời rỗng khi mọi nguồn dữ liệu của lượt đều lỗi: trả lời về những gì còn thiếu. 13/11
 * eval m6: sau cơ chế cứu này model viết "Mình đang thực hiện các bước khắc phục để kết nối
 * lại với nguồn dữ liệu mới", một việc mà harness không hề làm, vì thế có thêm mệnh đề chống lại điều đó.
 *
 * Các tool trả về lỗi của chính chúng (#414) không được gọi là sự cố mất nguồn: lỗi có thể đến từ
 * đối số của lời gọi, nên câu trả lời trích lại điều tool đã nói, và khi tool bật (`retry`) thì được phép
 * gọi lại với đối số đã sửa.
 */
export function rescueGaps(gaps: readonly string[], errored: readonly string[] = [], { retry = false } = {}): string {
  const names = [...new Set([...gaps, ...errored])].join(", ")
  if (errored.length === 0)
    return `${GAPS_RESCUE_START} ${names}. Write the answer for the user now: say which parts could not be fetched and why (source error, timeout), use the other data you have, never fill in numbers for the missing parts, suggest trying again later. Do not say you are fixing or reconnecting the source. Do not write reminder lines or system tags.\n</nhac_nho>`
  const fix = retry ? " If an error came from your call's arguments, call the tool again with corrected arguments instead." : ""
  return `${GAPS_RESCUE_START} ${names}.${fix} Write the answer for the user now, in the user's language: say which parts could not be fetched and what the tool's error said, use the other data you have, never fill in numbers for the missing parts. Do not call a source down unless its error says so. Do not say you are fixing or reconnecting the source. Do not write reminder lines or system tags.\n</nhac_nho>`
}

/** Câu trả lời chỉ nhắc lại một chỉ dẫn của harness (#414), trong một lượt có thứ để trả lời. */
export const RESCUE_NUDGE_ECHO =
  "<nhac_nho>\nYour last reply repeated an instruction instead of answering. Write the answer for the user now, in the user's language, from the tool results above; say which parts are missing and write no figures for them. Do not write instructions.\n</nhac_nho>"

/** Cơ chế cứu câu trả lời rỗng cuối cùng: dữ liệu đã có trong lượt, viết câu trả lời cuối cùng ngay. */
export const RESCUE_ANSWER_NOW =
  `Write the final answer for the user NOW, in the requested format, using only the numbers the tools returned above. ${ESTIMATE_RULE} No long reasoning, no tool calls, no empty answer.`

/** Hỏi lại người dùng: "bạn muốn…", "anh/chị cần…", một lựa chọn ("… hay …"), "do you mean". */
const ASKS_USER = /(?<![\p{L}\p{N}])((bạn|anh|chị|quý khách)\s+(\p{L}+\s+)?(muốn|cần|định|đang|hỏi|nói|ý|quan tâm)|hay(?!\p{L})|hoặc|(do|did|would|should)\s+(you|i))(?![\p{L}\p{N}])/iu
/** Tỷ lệ số từ của một câu bị lặp lại phải đến từ câu hỏi. */
const ECHO_OVERLAP = 0.7

/**
 * Toàn bộ câu trả lời lại chính là câu hỏi của người dùng (#415: gemini-2.5-flash-lite, sau một web_fetch).
 * Chỉ tính các câu hỏi trần. Câu nào thêm một số liệu mà câu hỏi không có, đưa ra lựa chọn hoặc nói
 * với người dùng thì là câu hỏi làm rõ, và người dùng phải thấy nó.
 */
function echoesQuestion(answer: string, question: string): boolean {
  const trimmed = answer.trim()
  // Các ký hiệu đánh số của danh sách câu hỏi không phải là từ của nó. Các phương án để chọn có
  // những dòng không hỏi gì (một câu giới thiệu, mọi phương án trừ cái cuối) và giữ nguyên ký hiệu, một
  // số dài hơn cũng vậy: "2025. " là nội dung.
  const questions = trimmed.split("\n").every((line) => !line.trim() || line.trimEnd().endsWith("?"))
  const text = questions ? trimmed.replace(/^[\t ]*\d{1,2}[.)][\t ]+/gm, "") : trimmed
  if (!text.endsWith("?") || /[.!。！？]/u.test(text) || ASKS_USER.test(text.normalize("NFC"))) return false
  const words = (value: string) => value.normalize("NFC").toLocaleLowerCase().match(/[\p{L}\p{N}]+/gu) ?? []
  const original = new Set(words(question.replace(/https?:\/\/\S+/g, "")))
  const parts = text.split("?").map(words).filter((part) => part.length > 0)
  return original.size >= 4 && parts.length > 0 && parts.every((part) => {
    const distinct = new Set(part)
    if ([...distinct].some((word) => /\p{N}/u.test(word) && !original.has(word))) return false
    const overlap = [...distinct].filter((word) => original.has(word)).length
    return overlap >= 4 && overlap / distinct.size >= ECHO_OVERLAP
  })
}

/**
 * Các động từ tường thuật mà một chỉ dẫn mở đầu bằng. Các động từ cũng mở đầu lời khuyên cho người dùng ("use",
 * "call", "provide", "keep") bị loại ra. Phần lớn cũng là danh từ ("State Bank…", "Report date…",
 * "Answer:"), vì thế cần từ mà một mệnh lệnh nối tiếp theo (REPORT_TO).
 */
const REPORT = "state|say|report|write|answer|mention|reply|respond|explain|indicate|tell|inform"
const REPORT_TO = "clearly|plainly|explicitly|briefly|which|what|that|whether|the|an?|this|no|now|only|any|all|each|it|in|from|with"
/** Điều một chỉ dẫn cấm: tự điền vào, bịa ra. "Do not buy…" là lời khuyên. */
const FORBID = "write|fill|invent|guess|estimate|make up|fabricate|repeat|include|mention|state|report|claim|call|use"
/** Một câu ở thể mệnh lệnh, có thể sau một điều kiện: "If no data is available…, state…". */
const IMPERATIVE = new RegExp(String.raw`^((if|when|where|for)\s[^.;:!?]{1,160}?,\s*(then\s+)?)?((do not|don['’]t|never)\s+(${FORBID})|(clearly\s+)?(${REPORT})\s+(${REPORT_TO}))(?![\p{L}\p{N}])`, "iu")
/** Chủ đề của các chỉ dẫn harness: chỉ "data" hay "results" thì cũng hợp với lời khuyên cho người dùng. */
const HARNESS_TOPIC = /(?<![\p{L}\p{N}])(no data|missing|unavailable|not available|tools?|the user|the answer)(?![\p{L}\p{N}])/iu
/** Model nói về chính nó: là một câu trả lời, không phải mệnh lệnh dành cho nó. */
const FIRST_PERSON = /(?<![\p{L}\p{N}])(I|me|my|we|our)(?![\p{L}\p{N}])/u
/** Vượt quá ngưỡng này, văn bản là một câu trả lời thực thụ. */
export const INSTRUCTION_MAX_CHARS = 400

const sentencesOf = (text: string) =>
  text
    .split(/(?<=[.!?])\s+|\n+/)
    // Ký hiệu danh sách ("1.", "-") còn sót lại riêng sau khi tách không phải là một câu.
    .map((s) => s.replace(/^[\s>*_•-]+|^\d+[.)]\s*/g, "").trim())
    .filter(Boolean)

/**
 * Toàn bộ câu trả lời đọc như một chỉ dẫn cho model về một câu trả lời còn thiếu, không phải là câu trả lời
 * (#414: "If no data is available for any part, state clearly what is missing."): mọi câu đều là
 * một mệnh lệnh tiếng Anh yêu cầu báo cáo. Văn bản trong dấu nháy bị bỏ qua (một chỉ dẫn có thể trích câu cần
 * viết). Bất kỳ câu nào khác, một số liệu hay ngôi thứ nhất đều làm nó thành câu trả lời.
 */
export function echoesInstruction(text: string): boolean {
  const body = stripEchoes(invisible(text)).normalize("NFC").trim().replace(/^["“]([^"“”]*)["”]$/, "$1")
  if (!body || body.length > INSTRUCTION_MAX_CHARS) return false
  const unquoted = body.replace(/"[^"\n]*"|“[^”\n]*”/g, "")
  if (!HARNESS_TOPIC.test(unquoted) || FIRST_PERSON.test(unquoted) || answerFigures(unquoted).length > 0) return false
  const sentences = sentencesOf(unquoted)
  return sentences.length > 0 && sentences.every((sentence) => IMPERATIVE.test(sentence))
}

const words = (text: string) => (text.toLowerCase().match(/[\p{L}\p{N}]+/gu) ?? []).join(" ")
/** Mọi câu tạo nên các cơ chế cứu. */
const RESCUE_SENTENCES =
  [RESCUE_EMPTY, RESCUE_PROMISE, RESCUE_FRAGMENT, RESCUE_UNFETCHED, RESCUE_DRAFT, RESCUE_DRAFT_FETCH, RESCUE_EMPTY_FINAL, RESCUE_NUDGE_ECHO, RESCUE_ANSWER_NOW, RESCUE_MALFORMED, RESCUE_TEXT_CALL, rescueGaps([]), rescueGaps([], ["x"], { retry: true })]
    .flatMap((nudge) => sentencesOf(nudge.replace(/<\/?nhac_nho>/g, "")))
    .map(words)

/** Toàn bộ câu trả lời là các câu của chính các cơ chế cứu của harness, nguyên văn từng chữ, có thể bị cắt ngắn (#414). */
export function copiesRescue(text: string): boolean {
  const body = stripEchoes(invisible(text)).normalize("NFC").replace(/^\s*These sources returned no data this turn:[^.\n]*\./, "")
  const sentences = sentencesOf(body).map(words).filter(Boolean)
  return sentences.length > 0 && sentences.every((sentence) => sentence.split(" ").length >= 4 && RESCUE_SENTENCES.some((rescue) => `${rescue} `.startsWith(`${sentence} `)))
}

export function judgeStop(last: LastStep, done: readonly RecoveryKind[], disabled?: Ablations): Verdict {
  // Vẫn đang gọi tool: giới hạn số bước đã kết thúc lần chạy, và bước tóm tắt của nó có quy tắc riêng.
  if (last.toolNames.some((name) => name !== TODO_WRITE)) return { action: "accept" }
  const raw = last.rawFinish ?? ""
  const empty = isEmptyAnswer(last.text)
  const left = MAX_RECOVERIES - done.length
  const used = (kind: RecoveryKind) => done.filter((k) => k === kind).length
  const once = (kind: Extract<RecoveryKind, "malformed" | "text-call" | "promise" | "unfetched" | "fragment" | "draft">) => left > 0 && used(kind) === 0 && !disabled?.has(`gate-${kind}`)

  if (empty && (BLOCKED.test(raw) || last.finish === "content-filter")) return { action: "give-up", kind: "blocked" }
  if (MALFORMED.test(raw) && empty) {
    if (once("malformed")) return { action: "continue", kind: "malformed", nudge: RESCUE_MALFORMED, toolChoice: "auto" }
    return { action: "give-up", kind: "malformed" }
  }
  // Chỉ có một lời gọi viết dạng văn bản: yêu cầu lời gọi thật một lần. Lần thứ hai được coi là câu trả lời rỗng.
  if (empty && isTextCall(last.text) && once("text-call")) return { action: "continue", kind: "text-call", nudge: RESCUE_TEXT_CALL, toolChoice: "auto" }
  if (!empty && last.finish === "length") {
    // Câu trả lời bị cắt vẫn là câu trả lời: hết ngân sách, giữ nguyên như vậy.
    if (left > 0 && !disabled?.has("gate-length")) return { action: "continue", kind: "length", nudge: RESCUE_LENGTH, toolChoice: "auto" }
    return { action: "accept" }
  }
  if (empty) {
    // Mọi nguồn đều lỗi (13/11 eval m6, m3): "answer from the tool results" khiến model không còn gì
    // để viết, nên nó lại trả lời rỗng. Thay vào đó yêu cầu câu trả lời về những gì còn thiếu, tắt tool
    // trước (các lời gọi đã được retry rồi), rồi bật lại (nó có thể thử một nguồn khác).
    const failed = noDataFrom(last)
    const failedOnly = !!failed
    if (failed && left > 0 && !disabled?.has("gate-empty")) {
      const retry = used("empty") > 0
      return { action: "continue", kind: "empty", nudge: rescueGaps(failed.gaps, failed.errored, { retry }), toolChoice: retry ? "auto" : "none" }
    }
    // Pilot or15 fin-l5-profile-01: sau một vòng lặp tool, cả hai cơ chế cứu đều chỉ trả về reasoning, lượt kết thúc với
    // dữ liệu đã lấy mà không có câu trả lời. Một cơ chế cứu cuối cùng chỉ đòi câu trả lời, tắt tool, khi lượt có dữ liệu.
    const hasData = !failedOnly && (last.usableData ?? last.dataInTurn)
    if (left <= 0 && hasData && used("empty") < MAX_RECOVERIES + 1 && !disabled?.has("gate-empty"))
      return { action: "continue", kind: "empty", nudge: RESCUE_ANSWER_NOW, toolChoice: "none" }
    if (left <= 0 || disabled?.has("gate-empty")) return { action: "give-up", kind: "empty" }
    // Ngay sau các tool result thì dữ liệu đã có: tắt tool trước, cách sửa đã khắc phục
    // các câu trả lời rỗng của 2.5-flash-lite. Nếu không, model có thể vẫn thiếu dữ liệu, nên nó có thể
    // gọi tool trước (Gemini CLI). Lần thử thứ hai là cách còn lại.
    const off = !!last.afterTools !== (used("empty") > 0)
    return off
      ? { action: "continue", kind: "empty", nudge: RESCUE_EMPTY_FINAL, toolChoice: "none" }
      : { action: "continue", kind: "empty", nudge: RESCUE_EMPTY, toolChoice: "auto" }
  }
  // Sau một câu trả lời bị cắt, bước chỉ chứa phần còn lại của nó, nên các kiểm tra bên dưới không đánh giá được.
  const continuing = done.includes("length")
  // Bước tự kết thúc: không có tool, hoặc chỉ có một todo_write bên cạnh câu trả lời. Trường hợp sau kết thúc
  // với "tool-calls" (tên của SDK cho STOP kèm function call của Gemini), không phải "stop".
  const finished = last.toolNames.every((name) => name === TODO_WRITE) && ["stop", "tool-calls"].includes(last.finish ?? "stop")
  if (finished && !continuing && last.fetchedData && last.userText && !disabled?.has("gate-question-echo") && echoesQuestion(last.text, last.userText)) {
    if (left > 0 && used("question-echo") === 0) return { action: "continue", kind: "question-echo", nudge: RESCUE_EMPTY_FINAL, toolChoice: "none" }
    return { action: "give-up", kind: "question-echo" }
  }
  // Nhắc lại một chỉ dẫn của harness thay vì trả lời (#414): một lần, tắt tool. Chỉ đánh giá sau một
  // lần cứu. Bản sao của một cơ chế cứu không bao giờ là câu trả lời; một câu diễn đạt lại chỉ bị tính khi mọi data call của
  // lượt đều lỗi: khi có dữ liệu, hoặc không gọi data tool nào, một mệnh lệnh tiếng Anh có thể chính là câu trả lời.
  const unserved = last.fetchedData === false && ((last.gaps?.length ?? 0) > 0 || (last.errored?.length ?? 0) > 0)
  if (finished && !continuing && done.length > 0 && !disabled?.has("gate-nudge-echo") && (copiesRescue(last.text) || (unserved && echoesInstruction(last.text)))) {
    if (left <= 0 || used("nudge-echo") > 0) return { action: "give-up", kind: "nudge-echo" }
    // Không có tool nào chạy: câu trả lời có thể cần một tool.
    if (!last.toolsInTurn) return { action: "continue", kind: "nudge-echo", nudge: RESCUE_EMPTY, toolChoice: "auto" }
    // Lời nhắc không được lưu lại, nên khi chưa lấy được gì nó nêu lại những gì đã lỗi.
    const failed = noDataFrom(last)
    return { action: "continue", kind: "nudge-echo", nudge: failed ? rescueGaps(failed.gaps, failed.errored) : RESCUE_NUDGE_ECHO, toolChoice: "none" }
  }
  // Viết ghi chú làm việc của chính nó (một dàn ý, "chưa lấy… sẽ", một todo_write cần gọi) làm câu trả lời,
  // một lần. Có dữ liệu đã lấy thì tắt tool: viết câu trả lời từ đó. Không có thì nó có thể lấy dữ liệu trước.
  if (finished && !continuing && isDraft(last.text) && once("draft")) {
    return last.dataInTurn
      ? { action: "continue", kind: "draft", nudge: RESCUE_DRAFT, toolChoice: "none" }
      : { action: "continue", kind: "draft", nudge: RESCUE_DRAFT_FETCH, toolChoice: "auto" }
  }
  // Nói sẽ lấy thứ gì đó rồi dừng mà không gọi tool: gửi lại một lần, bật tool.
  if (last.toolNames.length === 0 && (last.finish ?? "stop") === "stop" && isPromise(last.text)) {
    if (once("promise")) return { action: "continue", kind: "promise", nudge: RESCUE_PROMISE, toolChoice: "auto" }
  }
  // Trình bày số liệu như dữ liệu đã lấy về mà không có tool nào đứng sau: gửi lại một lần, bật tool.
  if (finished && !continuing && isUnfetched(last)) {
    if (once("unfetched")) return { action: "continue", kind: "unfetched", nudge: RESCUE_UNFETCHED, toolChoice: "auto" }
  }
  // Viết tiếp một câu trước đó thay vì trả lời tin nhắn mới: gửi lại một lần.
  if (last.toolNames.length === 0 && (last.finish ?? "stop") === "stop" && !last.toolsInTurn && !continuing && isFragment(last.text)) {
    if (once("fragment")) return { action: "continue", kind: "fragment", nudge: RESCUE_FRAGMENT, toolChoice: "auto" }
  }
  return { action: "accept" }
}

/**
 * Các dòng model viết khi nó lặp lại todo tool thay vì trả lời: tiền tố tool result
 * của tool, nhãn một dòng của TUI, "(Đã hoàn thành các việc cần làm)".
 */
const ECHO_LINE = new RegExp(
  `^(${escape(TODO_PREFIX)}|${escape(VI_TODO_PREFIX)}|${escape(LEGACY_TODO_PREFIX)}|Cập nhật việc cần làm|Đã hoàn thành (hết |tất cả |toàn bộ )?(các )?việc cần làm|Đã đóng (danh sách )?việc cần làm)`,
  "i",
)
/** Một mục todo đã render (renderTodos): chỉ bị bỏ khi nằm cạnh một dòng trạng thái bị lặp lại. */
const TODO_ITEM = /^\[[x> -]\] /

function escape(text: string) {
  return text.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")
}

/** Ký tự độ rộng bằng 0 và comment HTML không mang câu trả lời (Gemini CLI cũng gỡ chúng). */
function invisible(text: string) {
  return text.replace(/[​-‍﻿‎‏]/g, "").replace(/<!--[\s\S]*?-->/g, "")
}

/** Một dòng đã bỏ phần nhấn mạnh markdown và dấu ngoặc bao quanh. */
const bare = (line: string) => line.normalize("NFC").trim().replace(/^[\s*_()]+|[\s*_()]+$/g, "")

/**
 * Văn bản không còn các dòng trạng thái todo bị lặp lại (và danh sách mục in bên dưới một dòng như vậy), và không còn
 * markup của harness (loop/markup.ts) trừ khi `markup` là false.
 */
export function stripEchoes(text: string, { markup = true }: { markup?: boolean } = {}): string {
  if (markup) text = stripMarkup(text).text
  const lines = text.split("\n")
  if (!lines.some((line) => ECHO_LINE.test(bare(line)))) return text
  const kept = lines.filter((line) => {
    const b = bare(line)
    return !ECHO_LINE.test(b) && !TODO_ITEM.test(line.trim())
  })
  return kept.join("\n").replace(/\n{3,}/g, "\n\n").trim()
}

/** Các động từ chỉ việc lấy dữ liệu hoặc làm việc mà một lời hứa nhắc tới. */
const ACTS =
  "lấy|tải|nạp|kiểm tra|tra cứu|tra|xem|tìm|gọi|phân tích|tổng hợp|truy vấn|so sánh|vẽ|đọc|thu thập|cập nhật|tính|rà soát|đối chiếu|chạy|thử|sử dụng|dùng|gửi|bổ sung|nghiên cứu"

/** Đối tượng của việc lấy: một lời hứa nhắc tới dữ liệu hoặc tool, lời khuyên cho người dùng thì không. */
const OBJECTS = "dữ liệu|số liệu|thông tin|tool|công cụ|skill|chúng|nguồn|báo cáo|BCTC|giá|kết quả"

/** Một lời hứa sẽ hành động: "mình sẽ lấy…", "để mình kiểm tra", "vui lòng chờ", "let me…", "I'll…". */
// \b của JS chỉ biết chữ cái ASCII ("Để", "thử" làm nó hỏng): ranh giới từ được viết tường minh.
const B = String.raw`(?<![\p{L}\p{N}_])`
const E = String.raw`(?![\p{L}\p{N}_])`
const INTENT = new RegExp(
  [
    String.raw`${B}(mình|tôi|em)\s+(sẽ|đang|xin phép|cần|tiến hành)\s+(đi\s+)?(${ACTS})${E}`,
    // Không có chủ ngữ, ở đầu câu hoặc mệnh đề, nói về dữ liệu hoặc tool ("Đang lấy dữ
    // liệu…", "giờ gọi chúng…", "Thử các nguồn khác"): lời khuyên cho người dùng ("Thử đặt lệnh…",
    // "Tiếp tục nghiên cứu ngành…") không nhắc tới dữ liệu hay tool.
    String.raw`(^|[,;]\s*)(đang|bây giờ|giờ|tiếp theo|trước tiên|bắt đầu)\s+(cần\s+)?(${ACTS})${E}.{0,30}${B}(${OBJECTS})${E}`,
    String.raw`(^|[,;]\s*)thử\s+(lại|các nguồn|nguồn|tool|công cụ|cách khác|dữ liệu|${B}[A-Z]{3,}${E})`,
    String.raw`(^|[,;]\s*)(gọi thêm|gọi song song|gọi cùng lúc)${E}`,
    String.raw`${B}(để|chờ|đợi)\s+(mình|tôi|em)${E}`,
    String.raw`${B}vui lòng (chờ|đợi)${E}`,
    String.raw`${B}tiếp theo,?\s+(mình|tôi|em)${E}`,
    String.raw`${B}let me${E}`,
    String.raw`${B}I('ll| will| am going to)${E}`,
    String.raw`${B}next,? I${E}`,
  ].join("|"),
  "iu",
)
/** Model đề nghị hoặc hỏi: người dùng nói tiếp theo, nên đây không phải lời hứa bị bỏ dở. */
const OFFER = /\?\s*$|^(nếu bạn|nếu cần|bạn có muốn|bạn muốn|if you|would you|do you want)/iu
/**
 * Câu đang chờ ai đó khác ngoài model: người dùng đưa ra thứ gì đó ("bạn vui lòng
 * … cung cấp giá …, mình sẽ tính"), hoặc một nguồn hoạt động trở lại ("khi nguồn hoạt động lại, mình sẽ…"),
 * trước hoặc sau "mình sẽ". 13/11 eval m3: bị gửi lại vì lý do này, model viết cùng một câu trả lời
 * hai lần. Bắt buộc có chủ ngữ: "sau khi nạp tool", "khi có dữ liệu" hay "sau khi lấy được giá"
 * vẫn để model là người hành động, và "bạn chờ chút" là bảo người dùng chờ model. "bạn" chỉ được tính
 * ở chỗ bắt đầu một mệnh đề: "thông tin bạn cung cấp, mình sẽ phân tích" nói về thứ người dùng
 * đã đưa, là một lời hứa thật.
 */
const WAITS = new RegExp(
  [
    String.raw`(^|[,;:]\s*|${B}(khi|nếu|sau khi|một khi|ngay khi|hoặc)\s+)bạn\s+((vui lòng|có thể|hãy|cứ|chỉ cần|thử)\s+)*(thử lại|cung cấp|gửi|nhập|chọn|chia sẻ|xác nhận|cho (mình|tôi|em) biết)${E}`,
    String.raw`${B}(khi|nếu|sau khi|một khi|ngay khi)\s+(nguồn|hệ thống|kết nối|dữ liệu|máy chủ)${E}[^,.;!?]{0,40}${B}(hoạt động|trở lại|ổn định|khôi phục|phục hồi|có lại)${E}`,
  ].join("|"),
  "iu",
)
/** Vượt quá ngưỡng này, văn bản là một câu trả lời tình cờ kết thúc bằng một kế hoạch, không phải lời hứa trần. */
export const PROMISE_MAX_CHARS = 400

/**
 * Bước chỉ hứa sẽ hành động rồi dừng: ngắn, không có bảng, và câu cuối nói rằng
 * model sắp làm gì đó (hoặc kết thúc bằng ":"), mà không đề nghị điều đó với người dùng. Gemini
 * CLI hỏi một model "ai nói tiếp theo" cho việc này; ở đây nó là một kiểm tra trong code (không tốn request).
 */
export function isPromise(text: string): boolean {
  const body = stripEchoes(invisible(text)).trim()
  // Giá, phần trăm và số tiền: một văn bản mang chúng đã là trả lời cho điều gì đó.
  if (!body || body.length > PROMISE_MAX_CHARS || /^\s*\|.*\|\s*$/m.test(body) || answerFigures(body).length > 0) return false
  const lastLine = bare(body.split("\n").filter((l) => l.trim()).at(-1) ?? "")
  if (OFFER.test(lastLine)) return false
  if (/:\s*$/.test(lastLine)) return true
  const sentences = lastLine.split(/(?<=[.!…])\s+/).filter((s) => s.trim())
  const last = sentences.at(-1) ?? lastLine
  // Một lời đề nghị nằm trong câu (OFFER chỉ nhìn phần đầu dòng).
  return INTENT.test(last) && !WAITS.test(last) && !OFFER.test(last)
}

/** Một tool của harness được nhắc trong văn xuôi: câu trả lời cho người dùng không cần tới các tên này. */
const HARNESS_TOOL = /(?<![\w])(todo_write|load_skill|tool_search|spawn_subagent)(?![\w])/
/** Một dòng model viết cho chính nó: nó đã lấy gì, còn phải làm gì, sẽ trả lời ra sao. */
const SELF_NOTE = /^(cấu trúc (câu )?trả lời|cần phân tích (tiếp|thêm)|đã đủ dữ liệu để|kết quả đã lấy\s*:|todo close)/iu
/** Một mục nó định điền sau: "Kỹ thuật (chưa lấy - sẽ dựa trên…)". */
const PLANNED = new RegExp(String.raw`${B}chưa (lấy|có dữ liệu)${E}[^\n]{0,40}${B}sẽ${E}`, "iu")
/** Số loại tín hiệu tối thiểu một bước phải có thì mới bị coi là bản nháp. */
export const DRAFT_MIN_SIGNALS = 2

/**
 * Bước này là ghi chú làm việc của model, không phải câu trả lời. Gặp ngày 08/11 với gemini-3.1-flash-lite:
 * "Kết quả đã lấy: …", "Cần phân tích tiếp", "Cấu trúc trả lời (theo yêu cầu): 1. … 3. Kỹ thuật
 * (chưa lấy - sẽ dựa trên…)", "Todo close: Gọi `todo_write`", rồi một todo_write đóng danh sách.
 * Mỗi tín hiệu riêng lẻ cũng xuất hiện trong câu trả lời thật (một danh sách tool, "Kế hoạch:" của một công ty), nên
 * cần hai loại: trong 596 văn bản assistant đã lưu (sessions và docs/eval) chỉ có đúng trường hợp đó
 * khớp.
 */
export function isDraft(text: string): boolean {
  const body = stripEchoes(invisible(text)).normalize("NFC")
  const lines = body.split("\n").map(bare)
  const signals = [HARNESS_TOOL.test(body), lines.some((line) => SELF_NOTE.test(line)), PLANNED.test(body)]
  return signals.filter(Boolean).length >= DRAFT_MIN_SIGNALS
}

/** Vượt quá ngưỡng này, văn bản là một câu trả lời thực thụ, không phải phần viết tiếp lạc chỗ. */
export const FRAGMENT_MAX_CHARS = 300

/**
 * Toàn bộ câu trả lời là phần đuôi của một câu: mở đầu bằng dấu cách rồi một từ viết thường, hoặc bằng dấu phẩy,
 * chấm phẩy, hai chấm, dấu đóng ngoặc hay dấu ba chấm. Gặp ngày 30/10 với gemini-3.1-flash-lite,
 * model trả lời một câu hỏi mới bằng " hoặc FPT không, hoặc bạn muốn…" hay ", bạn có thể phân
 * tích thêm cho mình…" (viết tiếp dòng kết của lần trước, xem loop/history-shape.ts). Một
 * câu trả lời thật bắt đầu một câu, một mã cổ phiếu, một con số hoặc markdown, hoặc một dòng ("\n\nDưới đây…").
 */
export function isFragment(text: string): boolean {
  const raw = invisible(text).normalize("NFC")
  const body = stripEchoes(raw).trim()
  if (!body || body.length > FRAGMENT_MAX_CHARS) return false
  return /^[ \t]+\p{Ll}/u.test(raw) || /^[,;:)…]/u.test(body)
}

/** Số lượng số liệu không có nguồn mà một câu trả lời phải có thì cổng mới tốn một request cho nó. */
export const UNFETCHED_MIN_FIGURES = 2

/** Câu trả lời của bước mang các số liệu mà không tool, người dùng hay lượt trước nào đưa ra. */
export const isUnfetched = (last: Pick<LastStep, "unfetched">) => (last.unfetched ?? 0) >= UNFETCHED_MIN_FIGURES

/** Tên riêng của một tool: định danh của harness hoặc provider mà model chép vào câu trả lời. */
const TOOL_NAME = /mcp__\w+|default_api:/
/** Câu trả lời nói nó đã lấy dữ liệu. "Chưa lấy dữ liệu" và các lời đề nghị không khớp. */
const FETCH_CLAIM = new RegExp(String.raw`${B}(đã|vừa)\s+(lấy|tra cứu|truy xuất|tải)\s+(được\s+)?(dữ liệu|số liệu)${E}`, "iu")
/** Một dòng `Nguồn:`, dù markdown hay dấu ngoặc đặt nó ở đâu, và phần theo sau nó. */
const SOURCE_LINE = new RegExp(String.raw`${B}nguồn\s*[:：]([^\n]*)`, "giu")
/** Nguồn là người dùng, phép tính của chính model hoặc một ví dụ: không có tuyên bố đã lấy dữ liệu. */
const NOT_FETCHED = new RegExp(String.raw`${B}(bạn|người dùng|tự tính|tính từ|ví dụ|giả định|minh họa|minh hoạ)${E}`, "iu")

/** Câu trả lời tuyên bố dữ liệu của nó đã được lấy về: nêu tên một tool, nói như vậy, hoặc trích một nguồn dữ liệu. */
export function claimsFetch(text: string): boolean {
  const body = text.normalize("NFC")
  if (TOOL_NAME.test(body) || FETCH_CLAIM.test(body)) return true
  return [...body.matchAll(SOURCE_LINE)].some((source) => !NOT_FETCHED.test(source[1] ?? ""))
}

/**
 * Các số liệu của một câu trả lời tuyên bố có dữ liệu đã lấy về nhưng `known` (xem figureSources) không
 * chứa, ở bất kỳ thang đơn vị phổ biến nào và làm tròn như câu trả lời viết. Gặp ngày 05/11 với
 * gemini-3.1-flash-lite: không có tool nào trong lượt, "Tôi đã lấy dữ liệu" và một dòng `Nguồn:` nêu tên tool
 * bên trên P/E, ROE và doanh thu bịa ra. Câu trả lời không tuyên bố gì thì không bao giờ bị đánh giá: nó có thể
 * là một ví dụ tính toán hoặc số liệu của chính người dùng, và một lần bắt nhầm tốn một request. Cũng vì
 * lý do đó các số liệu được đánh dấu là tự tính không được tính, và một câu trả lời mà phần lớn số liệu đã biết
 * là câu hỏi tiếp theo trên dữ liệu đã lấy: kết quả rỗng.
 */
export function unfetchedFigures(text: string, known: string): string[] {
  if (!claimsFetch(text)) return []
  // Đọc theo cách bộ chấm điểm eval và phép đo theo từng lượt đọc chúng (figures.ts): một số liệu viết
  // hai lần chỉ tính một, "nghìn tỷ" và "…T" giữ độ làm tròn mà chúng được viết.
  const seen = new Set<string>()
  const figures = answerFigures(text).filter((f) => !f.derived && !seen.has(f.text) && seen.add(f.text))
  if (figures.length === 0) return []
  const numbers = sourceNumbers(known)
  const missing = figures.filter((f) => !tracesTo(f, numbers)).map((f) => f.text)
  return missing.length * 2 >= figures.length ? missing : []
}

/**
 * Các số liệu trong câu trả lời của một lượt mà không thứ gì nó đã đọc chứa, trong một lượt có tool chạy. Chỉ đo:
 * guard thử ngày 13/10 không có độ chính xác, nên cái này không gửi lại gì cho đến khi một lần replay cho thấy nó
 * làm được. Undefined khi không đánh giá được: không có tool nào chạy, hoặc trong lượt có ảnh hay file.
 */
export function ungroundedInTurn(earlier: readonly ModelMessage[], turn: readonly ModelMessage[], context = ""): string[] | undefined {
  const asked = figureSources(earlier)
  const results = turn.filter((m) => m.role === "tool")
  const answer = turn.findLast((m) => m.role === "assistant")
  if (asked === undefined || results.length === 0 || !answer) return undefined
  const text = typeof answer.content === "string" ? answer.content : answer.content.flatMap((p) => (p.type === "text" ? [p.text] : [])).join("")
  const numbers = sourceNumbers(`${context}\n${asked}`)
  // Mỗi kết quả xét riêng: một kết quả JSON được đọc như JSON.
  for (const message of results) {
    for (const part of message.content) {
      if (part.type !== "tool-result") continue
      const { value } = part.output as { value?: unknown }
      for (const n of sourceNumbers(typeof value === "string" ? value : JSON.stringify(value ?? ""))) numbers.add(n)
    }
  }
  return ungroundedFigures(text, numbers)
}

/**
 * Mọi thứ mà một lượt có thể lấy số liệu từ đó, dưới dạng văn bản; undefined khi lượt có ảnh hoặc
 * file (số liệu đọc từ đó không kiểm tra được ở đây).
 */
export function figureSources(messages: readonly ModelMessage[]): string | undefined {
  const opaque = messages.some((m) => typeof m.content !== "string" && m.content.some((part) => part.type === "image" || part.type === "file"))
  return opaque ? undefined : JSON.stringify(messages)
}

/** Một tool khác ngoài danh sách todo đã chạy: todo_write không lấy dữ liệu gì. */
export function ranDataTool(messages: readonly ModelMessage[]): boolean {
  return messages.some((m) => m.role === "tool" && m.content.some((part) => part.type === "tool-result" && part.toolName !== TODO_WRITE))
}

/** Không có câu trả lời nào trong đó: không còn gì hiển thị sau khi bỏ các dòng todo bị lặp lại. */
/**
 * Văn bản chứa một tool call viết dạng markup (nó không bao giờ chạy). Một todo_write giả không được tính:
 * giống như todo_write thật, nó không phải lý do để trả lại tool (cơ chế cứu câu trả lời rỗng quyết định).
 */
export function isTextCall(text: string): boolean {
  return stripMarkup(text).tags.some((tag) => tag !== TODO_WRITE && isCallTag(tag))
}

export function isEmptyAnswer(text: string): boolean {
  return stripEchoes(invisible(text)).trim() === ""
}

function resultText(output: unknown): string {
  if (typeof output === "string") return output
  const text = output && typeof output === "object" && "output" in output ? (output as { output: unknown }).output : undefined
  return typeof text === "string" ? text : ""
}

/**
 * Điều kiện dừng: bước đã viết câu trả lời và đóng danh sách todo trong cùng bước. Nếu không có
 * điều kiện này, SDK chạy thêm một request sau todo_write, và request đó trả về rỗng (29/10). Một bước
 * mở một danh sách ("Để mình lấy dữ liệu…" + todo_write với các mục pending) thì tiếp tục.
 */
export function answeredAndClosedTodos({ steps }: { steps: StepResult<ToolSet>[] }): boolean {
  const step = steps.at(-1)
  // Một dòng trạng thái bị lặp lại không phải câu trả lời: SDK vẫn chạy bước tiếp theo như bình thường.
  if (!step || isEmptyAnswer(step.text) || step.toolCalls.length === 0) return false
  return step.toolCalls.every((call) => {
    if (call.toolName !== TODO_WRITE) return false
    // Registry bọc văn bản của một tool thành { output } (ToolResult).
    const ok = step.toolResults.some((r) => r.toolCallId === call.toolCallId && resultText(r.output).startsWith(TODO_PREFIX))
    const todos = (call.input as { todos?: Todo[] } | undefined)?.todos
    return ok && Array.isArray(todos) && !hasOpenTodos(todos)
  })
}

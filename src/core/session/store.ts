import type { Card, CardOutcome, CardState } from "../memory/cards/types"
import { stripImages } from "../tools/registry"
import { isCompactMarker } from "../compact-marker"
import { splitNotices } from "../subagents/notification"
import { appendFile, mkdir, open, readFile, stat, truncate } from "node:fs/promises"
import path from "node:path"
import type { ModelMessage } from "ai"
import { samePathKey } from "../fs/path-safety"
import { dataDir } from "../paths"
import { loadConfig } from "../config"
import { imagesDirOf, restoreImages, SESSION_IMAGES_MAX_BYTES, storedBytes, userImages, writeImages, type ImageRef, type PendingImage } from "./images"
import type { ChartData } from "../tools/chart/data"
import { memoryLines } from "../memory/notebook/history-blocks"
import type { RedactionCheck } from "../memory/redaction/check"
import { applyCheck, applyRedactLines, mergeItems, type Redaction, type RedactItem } from "../memory/redaction/redact"

/**
 * Transcript của session dưới dạng JSONL chỉ ghi nối thêm, mỗi session một file (cách làm của Claude Code / Codex):
 * an toàn khi crash, người đọc được, và file chỉ được tạo khi có một lượt thật sự
 * diễn ra. `index.jsonl` liệt kê các session cho bộ chọn; bản ghi cuối cùng của mỗi id được dùng. Không dòng nào
 * đã báo là đã lưu lại bị thay đổi; ngoại lệ duy nhất là một lần ghi nối thêm thất bại, được cắt về chỗ nó
 * bắt đầu (hoặc, khi việc đó cũng thất bại, file không nhận thêm lần ghi nào nữa).
 *
 *   ~/.opentrading/sessions/2026/09/20260930-101500-a1b2.jsonl
 *   ~/.opentrading/sessions/index.jsonl
 */

export const SESSION_FORMAT = 1

export type SessionEntry =
  | {
      type: "meta"
      format: number
      id: string
      createdAt: string
      cwd: string
      /** Hash của prompts/*.md lúc tạo, để biết phiên bản prompt nào đã tạo ra một session. */
      promptVersion?: string
      skills?: { name: string; version?: string }[]
    }
  | {
      type: "message"
      ts: string
      /** Ảnh của người dùng ở đây là placeholder văn bản; `images` đặt tên các bản sao đã lưu (images.ts, #344). */
      message: ModelMessage
      images?: ImageRef[]
    }
  | {
      type: "turn_end"
      ts: string
      /** Số thứ tự của lượt, được gán khi nó vào hàng đợi (một lượt được ghi muộn vẫn giữ số này). Không có trước format 006. */
      turn?: number
      provider?: string
      model?: string
      contextTokens?: number
      /** Stop gate đã gửi model quay lại (loop/stop-gate.ts); không có khi điều đó chưa từng xảy ra. */
      recoveries?: { kind: string; attempt: number }[]
      /** Lượt kết thúc mà không có câu trả lời. */
      unanswered?: boolean
      /** Các mục còn mở khi model trả lời (danh sách đã bị bỏ, các mục chưa được xác nhận). */
      retiredTodos?: number
      /** Các tool mà lượt không lấy được dữ liệu (loop/failures.ts). */
      dataGaps?: string[]
      ungrounded?: string[]
    }
  /**
   * Lịch sử đã được compaction: `messages` thay thế mọi thứ trước nó đối với model. Các
   * mục `message` trước đó vẫn ở trong file, nên transcript vẫn có thể hiển thị chúng.
   */
  | { type: "compact"; ts: string; trigger: "auto" | "manual"; before: number; after: number; messages: ModelMessage[]; images?: ImageRef[] }
  /**
   * Một biểu đồ được vẽ cho một tool call: model chỉ nhận được bản tóm tắt (và input của biểu đồ
   * `from_call` chỉ chứa một ref), nên hình được giữ ở đây cho transcript khi resume.
   */
  | { type: "chart"; ts: string; callId: string; data: ChartData }
  /** Văn bản lượt của người dùng mà harness đã viết (template của một MCP prompt): không phải lời của người dùng đối với auto mode. */
  | { type: "harness"; ts: string; text: string }
  /**
   * Các mục memory người dùng đã xóa: mọi khối của các mục này và các phiên bản được ghi trước dòng này đều
   * bị che khi đọc file. Được ghi nối thêm, không bao giờ sửa một dòng trước đó; không chứa nội dung memory.
   * Một bản build không biết loại này thì bỏ qua nó (và không che).
   */
  | { type: "redact"; ts: string; items: RedactItem[] }
  /**
   * Một thẻ gợi ý (spec 007): model không bao giờ thấy nó. Dòng tạo ra thẻ mang theo thẻ và
   * `state: "pending"`, được ghi cùng lượt của nó; mỗi lần đổi trạng thái là một dòng khác có id. Dòng
   * cuối cùng của một id được dùng. Một bản build không biết loại này thì bỏ qua nó.
   */
  | ({ type: "card"; ts: string; id: string; state: CardState; saved?: CardOutcome["saved"] } & Partial<Omit<Card, "id">>)

export interface SessionSummary {
  id: string
  /** Đường dẫn tương đối so với thư mục sessions. */
  file: string
  title: string
  createdAt: string
  updatedAt: string
  provider?: string
  model?: string
  turns: number
  /** Thư mục mà OpenTrading được mở trong đó. Các dòng index được ghi trước khi trường này tồn tại thì không có (đọc từ dòng meta). */
  cwd?: string
}

/**
 * Một dòng index có thể được liệt kê: id, file và cả hai ngày đều là chuỗi (chúng được sắp xếp và
 * cắt lát), tiêu đề hoặc số lượt bị thiếu thì nhận giá trị mặc định. Mọi thứ khác bị bỏ qua, nên một dòng
 * hỏng không bao giờ làm sập cả danh sách /sessions.
 */
function asSummary(value: unknown): SessionSummary | undefined {
  if (!value || typeof value !== "object") return undefined
  const s = value as Record<string, unknown>
  const text = (v: unknown) => typeof v === "string" && v.length > 0
  if (!text(s.id) || !text(s.file) || !text(s.createdAt) || !text(s.updatedAt)) return undefined
  return { ...(s as unknown as SessionSummary), title: typeof s.title === "string" ? s.title : "", turns: typeof s.turns === "number" ? s.turns : 0 }
}

const ROLES = new Set(["system", "user", "assistant", "tool"])

/**
 * Một message đã lưu mà loader có thể chuyển tiếp: một role đã biết, và content là văn bản hoặc danh sách
 * các part có kiểu (tool result luôn là danh sách). Chỉ là kiểm tra cấu trúc, có chủ đích: schema riêng của
 * AI SDK cũng sẽ từ chối các dạng cũ hơn nhưng hợp lệ (image part trước SDK v7).
 */
export function isStoredMessage(value: unknown): value is ModelMessage {
  if (!value || typeof value !== "object") return false
  const { role, content } = value as { role?: unknown; content?: unknown }
  if (typeof role !== "string" || !ROLES.has(role)) return false
  if (typeof content === "string") return role !== "tool"
  return Array.isArray(content) && content.every((p) => !!p && typeof p === "object" && typeof (p as { type?: unknown }).type === "string")
}

export const sessionsDir = () => path.join(dataDir(), "sessions")
const indexFile = () => path.join(sessionsDir(), "index.jsonl")

export function newSessionId(now = new Date()) {
  const stamp = now.toISOString().replace(/[-:]/g, "").replace("T", "-").slice(0, 15)
  return `${stamp}-${Math.random().toString(36).slice(2, 6)}`
}

/** Văn bản thuần của người dùng: content dạng chuỗi, hoặc các text part không phải khối reminder. */
function userText(message: ModelMessage) {
  if (message.role !== "user") return ""
  if (typeof message.content === "string") return splitNotices(message.content).rest
  return message.content
    .filter((p) => p.type === "text" && !p.text.trimStart().startsWith("<nhac_nho>"))
    .map((p) => splitNotices((p as { text: string }).text).rest)
    .join(" ")
}

export interface SessionInfo {
  cwd: string
  promptVersion?: string
  skills?: { name: string; version?: string }[]
}

/**
 * Các thao tác đĩa mà bộ ghi session dùng, gom lại để test có thể làm một trong số chúng thất bại
 * (đĩa đầy, một file bị tiến trình khác giữ trên Windows) trên mọi OS.
 */
export const sessionFiles = {
  append: (file: string, text: string) => appendFile(file, text, "utf8"),
  /** 0 khi file chưa tồn tại. */
  size: (file: string) =>
    stat(file).then(
      (s) => s.size,
      (error) => {
        if ((error as { code?: string }).code === "ENOENT") return 0
        throw error
      },
    ),
  async lastByte(file: string, size: number): Promise<number | undefined> {
    return (await sessionFiles.readRange(file, size - 1, size))[0]
  },
  /** Các byte [start, end) của file (ít hơn khi file ngắn hơn). */
  async readRange(file: string, start: number, end: number): Promise<Buffer> {
    const handle = await open(file, "r")
    try {
      const buffer = Buffer.alloc(end - start)
      const { bytesRead } = await handle.read(buffer, 0, end - start, start)
      return buffer.subarray(0, bytesRead)
    } finally {
      await handle.close()
    }
  },
  truncate: (file: string, size: number) => truncate(file, size),
  mkdir: async (dir: string) => {
    await mkdir(dir, { recursive: true })
  },
}

/** Kết quả một lệnh ghi đạt được. Lệnh ghi không bao giờ reject: TUI báo cáo dựa vào đây. */
export interface SaveReceipt {
  /** Các lượt mà lệnh gọi này đã ghi, kể cả các lượt trước đó nó ghi bù. */
  saved: number[]
  /** Các lượt vẫn đang chờ, cũ nhất trước. */
  pending: number[]
  /** Các lần compaction vẫn đang chờ. */
  pendingCompactions: number
  /** Các dòng redact vẫn đang chờ. */
  pendingRedactions: number
  /** Không ghi được dòng index; sẽ retry ở lần ghi tiếp theo. */
  indexPending: boolean
  /**
   * Một lần ghi thất bại không cắt về được (truncate thất bại, hoặc file có các dòng từ một
   * bộ ghi khác sau các dòng của ta): không ghi thêm gì vào file này nữa.
   */
  stopped: boolean
  /** Lỗi của lần thử gần nhất, khi vẫn còn thứ đang chờ hoặc đã dừng. */
  error?: Error
}

/** Những gì mục turn_end của một lượt ghi lại. */
export interface TurnInfo {
  provider?: string
  model?: string
  contextTokens?: number
  /** Stop gate đã gửi model quay lại (loop/stop-gate.ts); không có khi điều đó chưa từng xảy ra. */
  recoveries?: { kind: string; attempt: number }[]
  /** Lượt kết thúc mà không có câu trả lời. */
  unanswered?: boolean
  /** Các mục còn mở khi model trả lời (danh sách đã bị bỏ, các mục chưa được xác nhận). */
  retiredTodos?: number
  dataGaps?: string[]
  ungrounded?: string[]
}

/**
 * Một lệnh ghi đang chờ trong hàng đợi của session: một lượt hoặc một lần compaction, các dòng của nó được dựng khi nó
 * vào hàng đợi. Một lượt giữ văn bản đầu tiên của người dùng (tiêu đề fallback), không giữ các message của nó.
 */
/** Một dòng mà ảnh của người dùng được ghi cùng với nó, và nhận ref của chúng khi đã nằm trên đĩa (images.ts). */
type LineImages = { line: SessionEntry & { images?: ImageRef[] }; pending: PendingImage[] }

type Part =
  | { kind: "turn"; turn: number; ts: string; firstText: string; info: SessionInfo & TurnInfo; lines: SessionEntry[]; images?: LineImages[] }
  | { kind: "compact"; lines: SessionEntry[]; images?: LineImages[] }
  | { kind: "redact"; lines: SessionEntry[] }
  | { kind: "card"; lines: SessionEntry[] }

/** Một lần ghi nối thêm thất bại không cắt về được: file có thể kết thúc bằng một phần ghi dở mà ta không xóa được. */
class StoppedError extends Error {
  constructor(readonly cause: Error) {
    super(cause.message)
  }
}

const asError = (error: unknown) => (error instanceof Error ? error : new Error(String(error)))

/**
 * Một lần đọc ngay sau một lần ghi thất bại, được retry trong thời gian ngắn: chính lúc một trình quét hoặc client đồng bộ
 * giữ file khi ghi thì cũng thường giữ nó khi đọc. Undefined khi việc đọc cứ thất bại.
 */
async function retried<T>(read: () => Promise<T>): Promise<T | undefined> {
  for (let attempt = 0; ; attempt++) {
    try {
      return await read()
    } catch {
      if (attempt >= 3) return undefined
      await new Promise((r) => setTimeout(r, 20 * (attempt + 1)))
    }
  }
}

/**
 * Sau một lần ghi nối thêm thất bại: xóa phần đã ghi xuống của nó, nhưng chỉ khi các byte sau `size` là một
 * tiền tố của thứ ta đã gửi. Các dòng của bộ ghi khác ở đó (cửa sổ thứ hai trên cùng session)
 * không bao giờ bị cắt; khi đó file không nhận thêm lần ghi nào từ ta. Một size mà ta không đọc được cũng vậy:
 * ta không biết phần nào đã ghi xuống, nên không cắt gì cả.
 */
async function cutBack(file: string, size: number, body: string, error: Error) {
  const after = await retried(() => sessionFiles.size(file))
  if (after === size) return
  if (after === undefined) throw new StoppedError(new Error(`${error.message}; không đọc lại được file phiên để cắt`))
  const sent = Buffer.from(body, "utf8")
  const tail = after > size ? await retried(() => sessionFiles.readRange(file, size, after)) : undefined
  if (after > size && !tail) throw new StoppedError(new Error(`${error.message}; không đọc lại được file phiên để cắt`))
  if (!tail || tail.length > sent.length || !tail.equals(sent.subarray(0, tail.length))) {
    throw new StoppedError(new Error(`${error.message}; file phiên có dữ liệu ghi xen từ nơi khác nên không cắt`))
  }
  try {
    await sessionFiles.truncate(file, size)
  } catch (truncateError) {
    throw new StoppedError(asError(truncateError))
  }
}

/**
 * Ghi nối `text` thành các dòng trọn vẹn. Một file bị bỏ lại kết thúc giữa dòng (crash trong một lần ghi trước)
 * được thêm một ký tự xuống dòng trước, để dòng bị rách đứng riêng và không đọc được thay vì nuốt mất
 * dòng đầu tiên của lần ghi này. Với `truncateOnError`, một lần ghi nối thêm thất bại được cắt về kích thước
 * trước nó, để không dòng nào chưa từng được báo là đã lưu còn ở lại trong file.
 */
async function appendLines(file: string, text: string, truncateOnError: boolean) {
  await sessionFiles.mkdir(path.dirname(file))
  const size = await sessionFiles.size(file)
  const torn = size > 0 && (await sessionFiles.lastByte(file, size)) !== 0x0a
  const body = torn ? "\n" + text : text
  try {
    await sessionFiles.append(file, body)
  } catch (error) {
    if (truncateOnError) await cutBack(file, size, body, asError(error))
    throw error
  }
}

export class Session {
  /** Các lượt đã nằm trên đĩa. */
  turns: number
  title: string
  private createdAt: string
  /** Các lượt đã vào hàng đợi cho đến nay (trên đĩa hoặc đang chờ): số của lượt tiếp theo là số này cộng một. */
  private queuedTurns: number
  private queue: Part[] = []
  /** Các lệnh ghi, lần lượt từng cái một; không bao giờ reject, nên một lần ghi thất bại không chặn lần tiếp theo. */
  private chain: Promise<unknown> = Promise.resolve()
  /**
   * Các yêu cầu (ghi lại) dòng index (một lượt đã ghi xuống, tiêu đề đã đổi) và yêu cầu gần nhất
   * mà một dòng đã ghi bao phủ. Đếm số, không dùng flag: một tiêu đề đến trong lúc một dòng đang được
   * ghi không được phép bị dòng cũ hơn đó xóa đi.
   */
  private indexWanted = 0
  private indexWritten = 0
  private get indexPending() {
    return this.indexWanted > this.indexWritten
  }
  /** Những gì dòng index ghi ngoài các số đếm, lấy từ lượt cuối cùng trên đĩa. */
  private indexInfo: { updatedAt: string; provider?: string; model?: string; cwd: string } | undefined
  private stopped = false
  private lastError: Error | undefined
  /** Số byte trong thư mục ảnh của session này; được đọc từ đĩa khi ghi ảnh đầu tiên. */
  private imageBytes: number | undefined

  private constructor(
    readonly id: string,
    /** Đường dẫn tương đối; undefined cho đến khi lượt đầu tiên nằm trên đĩa. */
    public file: string | undefined,
    summary?: SessionSummary,
    createdAt = new Date(),
    lastTurn?: number,
  ) {
    // Số đếm của file thắng một index bị chậm; index thắng khi các dòng turn_end của file không đọc được.
    this.turns = Math.max(lastTurn ?? 0, summary?.turns ?? 0)
    this.queuedTurns = this.turns
    this.title = summary?.title ?? ""
    // Thư mục (YYYY/MM) phải khớp với timestamp của id, nên cả hai đến từ cùng một đồng hồ.
    this.createdAt = summary?.createdAt ?? createdAt.toISOString()
  }

  static create(now = new Date()) {
    return new Session(newSessionId(now), undefined, undefined, now)
  }

  /**
   * Tiếp tục ghi nối vào một file session có sẵn sau khi resume. `lastTurn` là số đếm riêng của file
   * (LoadedSession.lastTurn): dòng index có thể chậm hơn nó khi lần ghi index thất bại.
   */
  static continue(summary: SessionSummary, lastTurn?: number) {
    return new Session(summary.id, summary.file, summary, undefined, lastTurn)
  }

  /** Thay tiêu đề fallback bằng một tiêu đề được sinh ra, ghi vào index ngay lập tức. */
  setTitle(title: string): Promise<SaveReceipt> {
    const clean = title.trim()
    if (!clean) return Promise.resolve(this.receipt([]))
    this.title = clean
    // Luôn được đưa vào hàng đợi, kể cả khi dòng index đầu tiên đang được ghi: dòng đó có thể đã
    // mang tiêu đề fallback. Trước khi có lượt nào được ghi xuống thì chưa có gì để ghi, và
    // dòng index của lượt đầu tiên dùng tiêu đề này.
    this.indexWanted++
    // Đồng thời ghi bất cứ thứ gì khác đang chờ: biên nhận sẽ cho biết điều đó, như mọi lệnh ghi khác.
    return this.drain()
  }

  /** Vẫn còn thứ cần ghi: một lượt, một lần compaction hoặc một dòng redact trong hàng đợi, hoặc dòng index. */
  get hasPending(): boolean {
    return this.queue.length > 0 || this.indexWaiting
  }

  /** Số của lượt cuối cùng trong hàng đợi, trên đĩa hoặc đang chờ. */
  get lastTurn() {
    return this.queuedTurns
  }

  get path() {
    return this.file ? path.join(sessionsDir(), this.file) : undefined
  }

  /** Thư mục cho các file phụ của session này (transcript của subagent); tồn tại trước khi lượt đầu tiên được ghi. */
  get dir() {
    return path.join(sessionsDir(), this.createdAt.slice(0, 4), this.createdAt.slice(5, 7), this.id)
  }

  private pendingCharts: { callId: string; data: ChartData }[] = []
  private pendingHarness: string[] = []
  private pendingCards: Card[] = []

  /** Số mà lượt tiếp theo trong hàng đợi sẽ nhận (thẻ được tạo trong lượt này được đặt tên theo nó). */
  get nextTurn() {
    return this.queuedTurns + 1
  }

  /** Một thẻ gợi ý mà lượt hiện tại kết thúc cùng; được ghi cùng lượt, trước turn_end (spec 007). */
  noteCard(card: Card) {
    this.pendingCards.push(card)
  }

  /** Một thẻ đã được lưu hoặc bỏ qua: thêm một dòng có id của nó, sau bất cứ thứ gì đang chờ. */
  appendCardState(id: string, state: CardState, saved?: CardOutcome["saved"]): Promise<SaveReceipt> {
    if (!this.file && this.queuedTurns === 0) return Promise.resolve(this.receipt([]))
    const line: SessionEntry = { type: "card", ts: new Date().toISOString(), id, state, ...(saved ? { saved } : {}) }
    this.queue.push({ kind: "card", lines: this.stopped ? [] : [line] })
    return this.drain()
  }

  /** Văn bản người dùng của lượt tiếp theo đến từ harness; được ghi cùng lượt đó. */
  noteHarness(text: string) {
    this.pendingHarness.push(text)
  }

  /** Một biểu đồ được vẽ trong lượt hiện tại; được ghi cùng lượt. */
  noteChart(callId: string, data: ChartData) {
    this.pendingCharts.push({ callId, data })
  }

  /** Ghi lại một lần compaction. Không có gì để làm trước khi có lượt nào vào hàng đợi (không có gì để compaction). */
  appendCompact(entry: Omit<Extract<SessionEntry, { type: "compact" }>, "type" | "ts">): Promise<SaveReceipt> {
    if (!this.file && this.queuedTurns === 0) return Promise.resolve(this.receipt([]))
    const ts = new Date().toISOString()
    const line: SessionEntry = { type: "compact", ts, ...entry, messages: stripImages(entry.messages) }
    const pending = userImages(entry.messages)
    // Một session đã dừng không bao giờ ghi nữa: đếm lần compaction, không giữ nội dung nào của nó.
    this.queue.push({ kind: "compact", lines: this.stopped ? [] : [line], images: pending.length > 0 ? [{ line, pending }] : undefined })
    return this.drain()
  }

  /**
   * Ghi lại rằng các mục memory này đã bị xóa. Được đưa vào hàng đợi sau bất cứ thứ gì đang chờ, nên dòng này luôn
   * đi sau các lượt có khối mà nó che, kể cả một lượt vẫn đang chờ được ghi.
   */
  appendRedaction(items: RedactItem[]): Promise<SaveReceipt> {
    if (items.length === 0 || (!this.file && this.queuedTurns === 0)) return Promise.resolve(this.receipt([]))
    const line: SessionEntry = { type: "redact", ts: new Date().toISOString(), items }
    // Một session đã dừng không bao giờ ghi nữa: đếm dòng này, không giữ gì của nó.
    this.queue.push({ kind: "redact", lines: this.stopped ? [] : [line] })
    return this.drain()
  }

  /** Ghi bất cứ thứ gì đang chờ; resolve khi lần thử kết thúc. */
  flush(): Promise<SaveReceipt> {
    return this.drain()
  }

  /** Đưa một lượt đã hoàn tất vào hàng đợi và ghi hàng đợi. Các lượt được ghi theo thứ tự, mỗi lượt một lần. */
  appendTurn(messages: ModelMessage[], info: SessionInfo & TurnInfo): Promise<SaveReceipt> {
    const ts = new Date().toISOString()
    const lines: SessionEntry[] = []
    const images: LineImages[] = []
    // Ảnh chụp màn hình sẽ làm file phình thêm hàng megabyte mỗi lượt: một placeholder văn bản, còn ảnh nằm trong file riêng.
    const stripped = stripImages(messages)
    stripped.forEach((message, i) => {
      const line: SessionEntry = { type: "message", ts, message }
      lines.push(line)
      const pending = userImages([messages[i]!])
      if (pending.length > 0) images.push({ line, pending })
    })
    for (const chart of this.pendingCharts.splice(0)) lines.push({ type: "chart", ts, ...chart })
    for (const text of this.pendingHarness.splice(0)) lines.push({ type: "harness", ts, text })
    for (const card of this.pendingCards.splice(0)) lines.push({ type: "card", ts, ...card, state: "pending" })
    const turn = ++this.queuedTurns
    lines.push({
      type: "turn_end",
      ts,
      turn,
      provider: info.provider,
      model: info.model,
      contextTokens: info.contextTokens,
      ...(info.recoveries ? { recoveries: info.recoveries } : {}),
      ...(info.unanswered ? { unanswered: true } : {}),
      ...(info.retiredTodos ? { retiredTodos: info.retiredTodos } : {}),
      ...(info.dataGaps ? { dataGaps: info.dataGaps } : {}),
      ...(info.ungrounded?.length ? { ungrounded: info.ungrounded } : {}),
    })
    const firstText = messages.map(userText).find((t) => t.trim()) ?? ""
    // Một session đã dừng không bao giờ ghi nữa: giữ số của lượt cho biên nhận, không giữ nội dung của nó.
    this.queue.push({ kind: "turn", turn, ts, firstText, info, lines: this.stopped ? [] : lines, images: images.length > 0 && !this.stopped ? images : undefined })
    return this.drain()
  }

  private drain(): Promise<SaveReceipt> {
    const run = this.chain.then(() => this.write())
    this.chain = run.catch(() => {})
    return run.catch((error) => this.receipt([], asError(error)))
  }

  /** Một dòng index có thể được ghi nhưng chưa được ghi (không dòng nào ghi được trước khi có lượt ghi xuống). */
  private get indexWaiting() {
    return this.indexPending && this.file !== undefined && this.indexInfo !== undefined
  }

  private receipt(saved: number[], error?: Error): SaveReceipt {
    const pending = this.queue.flatMap((p) => (p.kind === "turn" ? [p.turn] : []))
    // Đếm theo loại: một dòng redact đang chờ không phải là một lần compaction đang chờ.
    const count = (kind: Part["kind"]) => this.queue.filter((p) => p.kind === kind).length
    const failing = this.stopped || this.indexWaiting || this.queue.length > 0
    return {
      saved,
      pending,
      pendingCompactions: count("compact"),
      pendingRedactions: count("redact"),
      indexPending: this.indexWaiting,
      stopped: this.stopped,
      error: failing ? (error ?? this.lastError) : undefined,
    }
  }

  /** Ghi các ảnh của người dùng trong một part cạnh session và gán cho mỗi dòng ref của những gì đã được lưu. */
  private async storeImages(file: string, images: LineImages[]) {
    if ((await loadConfig()).sessions?.images === false) return
    const dir = path.join(sessionsDir(), imagesDirOf(file))
    this.imageBytes ??= await storedBytes(dir)
    for (const { line, pending } of images) {
      const { refs, written } = await writeImages(dir, pending, SESSION_IMAGES_MAX_BYTES - this.imageBytes)
      this.imageBytes += written
      if (refs.length > 0) line.images = refs
    }
  }

  private async write(): Promise<SaveReceipt> {
    const saved: number[] = []
    let partError: Error | undefined
    let indexError: Error | undefined
    // Một vòng lặp: một dòng lượt, compaction, redact hoặc thẻ được đưa vào hàng đợi trong lúc dòng index đang được ghi
    // cũng được ghi ở đây. Không có gì thất bại đối với nó, nên biên nhận không được tính nó là chưa lưu, và
    // flush() không được resolve (session đã chuyển, file đã được đọc lại) trước khi nó nằm trên đĩa.
    do {
      // Khi một lần ghi thất bại không cắt về được, ghi nối thêm nữa sẽ xây trên một dòng dở dang.
      while (!this.stopped && this.queue.length > 0) {
        const part = this.queue[0]!
        const lines = [...part.lines]
        const file = this.file ?? path.join(this.createdAt.slice(0, 4), this.createdAt.slice(5, 7), `${this.id}.jsonl`)
        // Dòng meta đi cùng lần ghi đầu tiên thành công, nên file luôn bắt đầu bằng nó.
        if (!this.file && part.kind === "turn") {
          const { info } = part
          lines.unshift({
            type: "meta",
            format: SESSION_FORMAT,
            id: this.id,
            createdAt: this.createdAt,
            cwd: info.cwd,
            promptVersion: info.promptVersion,
            skills: info.skills,
          })
        }
        // Ảnh trước, để một dòng chỉ nêu tên những gì đã nằm trên đĩa. Lưu một ảnh thất bại không bao giờ làm lượt thất bại.
        if ((part.kind === "turn" || part.kind === "compact") && part.images) {
          await this.storeImages(file, part.images).catch(() => {})
          part.images = undefined
        }
        try {
          await appendLines(path.join(sessionsDir(), file), lines.map((l) => JSON.stringify(l)).join("\n") + "\n", true)
        } catch (caught) {
          if (caught instanceof StoppedError) {
            this.stopped = true
            partError = caught.cause
            for (const waiting of this.queue) waiting.lines = []
          } else partError = asError(caught)
          break
        }
        this.file = file
        this.queue.shift()
        if (part.kind === "turn") {
          this.turns++
          saved.push(part.turn)
          if (!this.title) this.title = part.firstText.replace(/\s+/g, " ").trim().slice(0, 60) || "(không tiêu đề)"
          const { provider, model, cwd } = part.info
          this.indexInfo = { updatedAt: part.ts, provider, model, cwd }
          this.indexWanted++
        }
      }
      // Chỉ lần thử gần nhất được tính: dòng index được ghi lại sau mỗi vòng các part.
      indexError = undefined
      // Được ghi kể cả khi một part sau đó thất bại, để các lượt đã nằm trên đĩa hiện trong /sessions.
      // Một vòng lặp: một tiêu đề đến trong lúc một dòng đang được ghi (setTitle từ lần đặt lại tiêu đề
      // fire-and-forget của lượt đầu tiên) khiến index còn chờ sau một lần ghi thành công. Ghi lại
      // ở đây, với tiêu đề mới, giúp biên nhận này không báo một lỗi index chưa từng
      // xảy ra (#396). Nó dừng ở lần ghi thất bại đầu tiên; lần đó được retry ở lần ghi tiếp theo.
      while (this.indexPending && this.file && this.indexInfo) {
        const covers = this.indexWanted
        const summary: SessionSummary = {
          id: this.id,
          file: this.file.split(path.sep).join("/"),
          title: this.title,
          createdAt: this.createdAt,
          ...this.indexInfo,
          turns: this.turns,
        }
        try {
          // Không cắt về khi thất bại: một dòng index trùng lặp là vô hại (dòng cuối cùng của mỗi id được dùng).
          // Giới hạn: hai cửa sổ cùng ghi nối vào index.jsonl một lúc, A có thể đọc byte cuối trong khi B
          // đang ở giữa dòng và chèn một ký tự xuống dòng vào dòng của B. Dòng đó tự lành ở lượt tiếp theo của B, vì
          // mỗi lượt đều ghi lại dòng index của nó.
          await appendLines(indexFile(), JSON.stringify(summary) + "\n", false)
          this.indexWritten = covers
        } catch (caught) {
          indexError = asError(caught)
          break
        }
      }
      // Một part không ghi được sẽ chặn các part phía sau nó cho đến lần ghi tiếp theo.
    } while (!partError && !this.stopped && this.queue.length > 0)
    const error = partError ?? indexError
    if (error) this.lastError = error
    // Không còn gì thất bại: một lỗi cũ không được xuất hiện trong biên nhận sau này.
    else if (!this.stopped && !this.indexWaiting && this.queue.length === 0) this.lastError = undefined
    return this.receipt(saved, error)
  }
}

/** Thư mục trong dòng meta (dòng đầu tiên) của một file session, cho các dòng index cũ hơn `cwd`. */
async function cwdFromMeta(file: string): Promise<string | undefined> {
  try {
    const head = await Bun.file(path.join(sessionsDir(), file)).slice(0, 8192).text()
    const end = head.indexOf("\n")
    const entry = JSON.parse(end >= 0 ? head.slice(0, end) : head) as SessionEntry
    return entry.type === "meta" && typeof entry.cwd === "string" ? entry.cwd : undefined
  } catch {
    return undefined
  }
}

/**
 * Mới nhất trước. Các dòng index sai định dạng và các session có file đã mất bị bỏ qua. Với `cwd`,
 * chỉ các session được mở trong thư mục đó (cùng quy tắc đường dẫn như workspace: không phân biệt hoa thường trên
 * Windows và macOS), giống các session theo từng project của Claude Code.
 */
export async function listSessions(opts: { cwd?: string } = {}): Promise<SessionSummary[]> {
  const all = await allSessions()
  if (opts.cwd === undefined) return all
  const key = samePathKey(opts.cwd)
  return all.filter((s) => s.cwd !== undefined && samePathKey(s.cwd) === key)
}

async function allSessions(): Promise<SessionSummary[]> {
  const text = await readFile(indexFile(), "utf8").catch(() => "")
  const byId = new Map<string, SessionSummary>()
  for (const line of text.split("\n")) {
    if (!line.trim()) continue
    try {
      const summary = asSummary(JSON.parse(line))
      if (!summary) continue
      // Chèn lại để thứ tự của map là thứ tự của lần ghi cuối.
      byId.delete(summary.id)
      byId.set(summary.id, summary)
    } catch {
      // một dòng cuối bị rách sau crash: bỏ qua
    }
  }
  // Hai lần ghi trong cùng một mili giây sẽ bằng nhau ở updatedAt: lần ghi sau (nằm sau trong
  // index) đứng trước, vì phép sắp xếp là ổn định trên thứ tự ghi đã đảo ngược.
  const all = [...byId.values()].reverse().sort((a, b) => b.updatedAt.localeCompare(a.updatedAt))
  const exists = await Promise.all(all.map((s) => Bun.file(path.join(sessionsDir(), s.file)).exists()))
  const kept = all.filter((_, i) => exists[i])
  return Promise.all(kept.map(async (s) => (s.cwd !== undefined ? s : { ...s, cwd: await cwdFromMeta(s.file) })))
}

export interface LoadedSession {
  summary: SessionSummary
  meta?: Extract<SessionEntry, { type: "meta" }>
  /** Lịch sử cho model: từ lần compaction cuối trở đi. */
  messages: ModelMessage[]
  /** Mọi thứ cho transcript, với marker và phần tóm tắt của mỗi lần compaction tại chỗ nó xảy ra. */
  display: ModelMessage[]
  /** Các biểu đồ được vẽ theo từng tool call id. */
  charts: Map<string, ChartData>
  /** Văn bản lượt của người dùng mà harness đã viết (ActionLog.markHarness khi resume). */
  harness: string[]
  /** Kích thước ngữ cảnh sau lượt hoặc lần compaction cuối, nếu có ghi lại. */
  contextTokens?: number
  /** Các tool call không có kết quả và đã được đóng bằng một kết quả "interrupted". */
  patched: number
  /** Số của lượt cuối cùng từ chính các dòng turn_end của file (dòng index có thể chậm hơn). */
  lastTurn: number
  /**
   * Các thẻ gợi ý của session, mỗi thẻ ở trạng thái cuối, theo thứ tự trong file. `at`: số message `display` đứng
   * trước thẻ (thẻ đi sau câu trả lời của lượt của nó).
   */
  cards: LoadedCard[]
  /**
   * Dòng "! N nguồn lỗi" của mỗi lượt có ghi lại thiếu hụt dữ liệu, theo thứ tự trong file. `at`: số message `display`
   * đứng trước nó (nó đi sau câu trả lời của lượt của nó, trước thẻ của lượt đó).
   */
  gaps: LoadedGaps[]
  redaction: {
    /** Các dòng redact trong file đã được áp dụng. */
    fromFile: number
    /** Các mục store xác nhận đã xóa nhưng chưa có dòng nào che: nơi gọi có thể ghi lại chúng (resume làm vậy). */
    confirmed: RedactItem[]
    /** Các khối được giữ lại trong `display` (không có store, không đọc được, nội dung khác); `messages` vẫn giữ chúng. */
    temporary?: Redaction["temporary"]
  }
}

export interface LoadedCard {
  card: Card
  state: CardState
  saved?: CardOutcome["saved"]
  at: number
}

export interface LoadedGaps {
  gaps: string[]
  at: number
}

const CARD_KINDS = new Set(["constraint", "style", "lesson"])
const CARD_STATES = new Set(["pending", "saved", "dismissed"])

const isRedactItem = (value: unknown): value is RedactItem => {
  const i = value as Record<string, unknown> | null
  if (!i || typeof i !== "object") return false
  const versions = Array.isArray(i.versions) && i.versions.length > 0 && i.versions.every(Number.isInteger)
  if (i.kind === "lesson") return versions && Number.isInteger(i.id)
  return i.kind === "thesis" && versions && typeof i.name === "string"
}

/**
 * Đọc lại một session. Các dòng không đọc được (vd. một lần ghi bị crash cắt ngang) bị bỏ qua. Mỗi dòng redact
 * che các khối đứng trước nó, tại chỗ nó đứng (lịch sử của một lần compaction được tính từ dòng compact).
 * Với `check`, store được hỏi một lần về các khối còn lại: khối của các mục mà nó xác nhận đã xóa thì
 * bị che trong cả hai danh sách; khối mà nó không thể bảo đảm thì chỉ bị giữ lại trong `display`, vì `messages` quay lại
 * một session đang chạy mà mọi request của nó đều được kiểm tra lại. Việc đọc không bao giờ ghi.
 */
export async function loadSession(id: string, opts: { check?: RedactionCheck } = {}): Promise<LoadedSession> {
  const summary = (await listSessions()).find((s) => s.id === id || s.id.startsWith(id))
  if (!summary) throw new Error(`Không tìm thấy phiên "${id}". Gõ /sessions để xem danh sách.`)
  const text = await readFile(path.join(sessionsDir(), summary.file), "utf8")
  const imagesDir = path.join(sessionsDir(), imagesDirOf(summary.file))
  let meta: LoadedSession["meta"]
  let raw: ModelMessage[] = []
  let shown: ModelMessage[] = []
  let contextTokens: number | undefined
  const charts = new Map<string, ChartData>()
  const harness: string[] = []
  let lastTurn = 0
  let fromFile = 0
  const cards = new Map<string, LoadedCard & { after?: ModelMessage }>()
  const gaps: (LoadedGaps & { after?: ModelMessage })[] = []
  for (const line of text.split("\n")) {
    if (!line.trim()) continue
    try {
      const entry = JSON.parse(line) as SessionEntry
      if (entry.type === "meta") meta = entry
      else if (entry.type === "message") {
        // Một message bị hỏng thì bị bỏ riêng; phần còn lại của session vẫn được nạp.
        if (!isStoredMessage(entry.message)) continue
        // Ảnh của người dùng trở lại chỗ placeholder của chúng (#344); file bị thiếu thì giữ placeholder.
        const message = entry.images ? restoreImages([entry.message], entry.images, imagesDir)[0]! : entry.message
        raw.push(message)
        shown.push(message)
      } else if (entry.type === "compact" && Array.isArray(entry.messages)) {
        // Ref đánh chỉ mục theo danh sách đã lưu: được khôi phục trước khi các message hỏng bị bỏ.
        if (entry.images) entry.messages = restoreImages(entry.messages, entry.images, imagesDir)
        entry.messages = entry.messages.filter(isStoredMessage)
        raw = [...entry.messages]
        // Marker và phần tóm tắt (không có khi chỉ các tool result bị cắt tỉa).
        if (entry.messages[0] && isCompactMarker(entry.messages[0])) shown.push(...entry.messages.slice(0, 2))
        contextTokens = entry.after
      } else if (entry.type === "turn_end") {
        // Một dòng có số của nó thì tự nói ra; dòng cũ hơn thì lấy số trước đó cộng một.
        lastTurn = Number.isInteger(entry.turn) && entry.turn! > 0 ? entry.turn! : lastTurn + 1
        if (entry.contextTokens !== undefined) contextTokens = entry.contextTokens
        const names = Array.isArray(entry.dataGaps) ? entry.dataGaps.filter((g): g is string => typeof g === "string") : []
        if (names.length > 0) gaps.push({ gaps: names, at: shown.length, after: shown.at(-1) })
      } else if (entry.type === "chart" && entry.callId && entry.data) charts.set(entry.callId, entry.data)
      else if (entry.type === "harness" && typeof entry.text === "string") harness.push(entry.text)
      else if (entry.type === "card" && typeof entry.id === "string" && CARD_STATES.has(entry.state)) {
        const known = cards.get(entry.id)
        if (known) {
          known.state = entry.state
          if (entry.saved) known.saved = entry.saved
        } else if (CARD_KINDS.has(entry.kind ?? "") && Number.isInteger(entry.turn)) {
          const { type: _t, ts: _ts, state, saved, ...card } = entry
          cards.set(entry.id, { card: card as Card, state, saved, at: shown.length, after: shown.at(-1) })
        }
      }
      else if (entry.type === "redact" && Array.isArray(entry.items) && entry.items.length > 0 && entry.items.every(isRedactItem)) {
        raw = applyRedactLines(raw, entry.items)
        shown = applyRedactLines(shown, entry.items)
        fromFile++
      }
    } catch {
      // bỏ qua
    }
  }
  const redaction: LoadedSession["redaction"] = { fromFile, confirmed: [] }
  const rawBlocks = opts.check ? memoryLines(raw).blocks : []
  const shownBlocks = opts.check ? memoryLines(shown).blocks : []
  if (opts.check && rawBlocks.length + shownBlocks.length > 0) {
    // Tra store một lần cho cả hai danh sách; mỗi danh sách được che bằng chính các đối tượng khối của nó.
    const result = await opts.check.check([...rawBlocks, ...shownBlocks])
    const model = applyCheck(raw, rawBlocks, result)
    const view = applyCheck(shown, shownBlocks, result)
    raw = model.kept
    shown = view.sent
    redaction.confirmed = mergeItems(model.record, view.record)
    const temporary = model.temporary ?? view.temporary
    if (temporary) redaction.temporary = temporary
  }
  const { messages, patched } = closeDanglingToolCalls(raw)
  const display = closeDanglingToolCalls(shown).messages
  // Việc đóng các lệnh gọi treo có thể chèn thêm kết quả: thẻ vẫn nằm sau message mà nó đi theo.
  const place = <T extends { at: number; after?: ModelMessage }>({ after, ...c }: T) => {
    const i = after ? display.indexOf(after) : -1
    return { ...c, at: i >= 0 ? i + 1 : Math.min(c.at, display.length) }
  }
  const placed = [...cards.values()].map(place)
  return { summary, meta, messages, display, contextTokens, patched, charts, harness, lastTurn, cards: placed, gaps: gaps.map(place), redaction }
}

/**
 * Mỗi tool call phải có đúng một kết quả, nếu không provider sẽ từ chối request tiếp theo.
 * Thêm một kết quả lỗi "interrupted" ngay sau mọi lệnh gọi bị bỏ lại không có kết quả (Codex
 * `ensure_call_outputs_present`), và bỏ các kết quả mà lệnh gọi của nó bị thiếu. `reason`
 * cho phép một lượt bị abort nói rõ điều đó thay vì đổ lỗi cho một session đã kết thúc.
 */
export function closeDanglingToolCalls(messages: ModelMessage[], reason = "Tool interrupted because the previous session ended midway."): { messages: ModelMessage[]; patched: number } {
  const results = new Set<string>()
  const calls = new Set<string>()
  for (const m of messages) {
    if (m.role === "tool") for (const p of m.content) if (p.type === "tool-result") results.add(p.toolCallId)
    if (m.role === "assistant" && typeof m.content !== "string")
      for (const p of m.content) if (p.type === "tool-call") calls.add(p.toolCallId)
  }
  let patched = 0
  const out: ModelMessage[] = []
  for (const m of messages) {
    if (m.role === "tool") {
      const content = m.content.filter((p) => p.type !== "tool-result" || calls.has(p.toolCallId))
      if (content.length > 0) out.push({ ...m, content })
      continue
    }
    out.push(m)
    if (m.role !== "assistant" || typeof m.content === "string") continue
    const missing = m.content.filter((p) => p.type === "tool-call" && !results.has(p.toolCallId))
    if (missing.length === 0) continue
    patched += missing.length
    out.push({
      role: "tool",
      content: missing.map((p) => {
        const call = p as { toolCallId: string; toolName: string }
        return {
          type: "tool-result" as const,
          toolCallId: call.toolCallId,
          toolName: call.toolName,
          output: { type: "error-text" as const, value: reason },
        }
      }),
    })
  }
  return { messages: out, patched }
}

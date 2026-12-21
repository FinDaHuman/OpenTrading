import type { ModelMessage } from "ai"
import { stat } from "node:fs/promises"
import path from "node:path"
import type { FileState } from "./fs/file-state"
import { readScope } from "./fs/path-safety"
import { realish, type Workspace } from "./fs/workspace"
import { readFileAt } from "./tools/fs/read"
import type { ToolResult } from "./tools/types"

/**
 * `@path` trong một message: file được đọc sẵn cho model trước lượt, để nó không bao giờ phải
 * được yêu cầu làm việc đó (at-mention của Claude Code, file part của opencode). Giống cả hai, nội dung được gửi
 * dưới dạng văn bản — "harness đã đọc sẵn bằng read_file" — chứ không phải một tool call giả: Gemini 3 kiểm tra
 * thought signature của các function call trong lịch sử.
 *
 * Mọi request sau đều gửi lại lịch sử, nên (điều người dùng đã chọn, theo Claude Code):
 * - một file bị cắt ở MENTION_FILE_CHARS, một message ở MENTION_TOTAL_CHARS; quá mức đó
 *   model nhận một ghi chú để đọc tiếp bằng read_file;
 * - một file được đính kèm lại mà không đổi (cùng đường dẫn, dòng và mtime, nội dung vẫn còn trong
 *   lịch sử) gửi một dòng thay cho nội dung;
 * - các tệp đính kèm cũ được xoá theo từng đợt (compact.ts pruneAttachments).
 */

export const MENTION_TAG = "tep_dinh_kem"
export const MAX_MENTIONS = 10
export const MENTION_FILE_CHARS = 20_000
export const MENTION_TOTAL_CHARS = 50_000
/** Chỗ còn lại trong message ít hơn mức này: file chỉ được nêu tên, không được gửi. */
const MIN_ROOM = 1_000

export interface Mention {
  path: string
  /** `#L10-20` (hoặc `#10-20`): các dòng đánh số từ 1; không có `to` = tới cuối. */
  from?: number
  to?: number
}

// `@` ở đầu hoặc sau một dấu cách (không bao giờ ở trong địa chỉ e-mail), rồi `"a path"` (khoảng
// dòng của nó có thể theo sau dấu ngoặc kép đóng: `@"báo cáo.md"#L3-4`) hoặc một từ.
const MENTION = /(^|\s)@(?:"([^"\n]+)"(#L?\d+(?:-\d+)?)?|([^\s"]+))/g
const RANGE = /#L?(\d+)(?:-(\d+))?$/
const TRAILING = /[,.;:!?)\]}'»]+$/

function withRange(raw: string): Mention {
  const m = RANGE.exec(raw)
  if (!m) return { path: raw }
  const from = Number(m[1])
  const to = m[2] ? Number(m[2]) : undefined
  return { path: raw.slice(0, m.index), from: from || 1, to: to !== undefined && to >= from ? to : undefined }
}

/**
 * Các `@` mention của một message, mỗi cái kèm các cách đọc cần thử theo thứ tự: một từ trần có thể kết thúc
 * bằng dấu câu của câu ("xem @ghi-chu.md, rồi…").
 */
export function parseMentions(text: string): Mention[][] {
  const out: Mention[][] = []
  for (const m of text.matchAll(MENTION)) {
    const quoted = m[2]
    if (quoted) {
      out.push([withRange(quoted + (m[3] ?? ""))])
      continue
    }
    const raw = m[4]!
    const tries = [withRange(raw)]
    const bare = raw.replace(TRAILING, "")
    if (bare && bare !== raw) tries.push(withRange(bare))
    out.push(tries)
  }
  return out
}

/** Cách prompt viết một đường dẫn đã chọn: đặt trong ngoặc kép khi có dấu cách. */
export const mentionText = (rel: string) => (/\s/.test(rel) ? `@"${rel}"` : `@${rel}`)

const escapeAttr = (v: string) => v.replace(/&/g, "&amp;").replace(/"/g, "&quot;").replace(/</g, "&lt;")
const unescapeAttr = (v: string) => v.replace(/&lt;/g, "<").replace(/&quot;/g, '"').replace(/&amp;/g, "&")

/** `<tep_dinh_kem k="v" …>body</tep_dinh_kem>`; phần body không thể đóng tag sớm. */
export function attachmentTag(attrs: Record<string, string | undefined>, body: string) {
  const head = Object.entries(attrs)
    .filter(([, v]) => v !== undefined)
    .map(([k, v]) => ` ${k}="${escapeAttr(v!)}"`)
    .join("")
  return `<${MENTION_TAG}${head}>\n${body.replaceAll(`</${MENTION_TAG}`, `<\\/${MENTION_TAG}`)}\n</${MENTION_TAG}>`
}

export const isAttachmentText = (text: string) => text.startsWith(`<${MENTION_TAG} `)

/** Các thuộc tính của một attachment part, hoặc undefined với bất kỳ văn bản nào khác. */
export function attachmentAttrs(text: string): Record<string, string> | undefined {
  if (!isAttachmentText(text)) return undefined
  const head = /^<\S+([^>]*)>/.exec(text)?.[1] ?? ""
  return Object.fromEntries([...head.matchAll(/(\w+)="([^"]*)"/g)].map((m) => [m[1]!, unescapeAttr(m[2]!)]))
}

/** Tệp đính kèm mang nội dung của file (không phải stub, ghi chú hay tệp đã bị xoá). */
const carriesContent = (a: Record<string, string>) => !a.da_gui && !a.da_don && !a.loi && !a.bo_qua && !a.tham_chieu

const keyOf = (a: { path?: string; mtime?: string; dong?: string }) => `${a.path}|${a.mtime}|${a.dong ?? ""}`

/** Cùng file, cùng dòng, cùng version: thứ mà dedup và pruning so sánh. */
export function attachmentKey(text: string) {
  const a = attachmentAttrs(text)
  return a ? keyOf(a) : undefined
}

/** Khoá của các tệp đính kèm có nội dung vẫn còn trong `messages`. */
function sentBefore(messages: readonly ModelMessage[]) {
  const keys = new Set<string>()
  for (const m of messages) {
    if (m.role !== "user" || typeof m.content === "string") continue
    for (const p of m.content) {
      const a = p.type === "text" ? attachmentAttrs(p.text) : undefined
      if (a && carriesContent(a)) keys.add(keyOf(a))
    }
  }
  return keys
}

/** Một dòng dưới message của người dùng trong transcript. */
export interface AttachedFile {
  path: string
  ok: boolean
  note: string
}

export interface Attachments {
  /** Các text part cho model, sau những gì người dùng gõ. */
  parts: string[]
  images: { data: string; mediaType: string }[]
  files: AttachedFile[]
}

const fmt = (n: number) => n.toLocaleString("vi-VN")

/** "120 dòng", "dòng 1–410/1.400" lấy từ header của read_file. */
function linesNote(output: string) {
  const total = /· (\d+) (?:lines|pages|dòng|trang)/.exec(output)?.[1]
  const shown = /(?:showing (?:lines|page)|đang hiện (?:dòng|trang)) (\d+)–(\d+)/.exec(output)
  if (shown && total) return `dòng ${fmt(Number(shown[1]))}–${fmt(Number(shown[2]))}/${fmt(Number(total))}`
  return total ? `${fmt(Number(total))} dòng` : undefined
}

/** Cắt tại một dấu xuống dòng dưới `max` ký tự, cho biết phần còn lại ở đâu. */
function capped(output: string, max: number, display: string) {
  if (output.length <= max + 2_000) return { text: output, cut: false }
  const at = output.lastIndexOf("\n", max)
  return {
    text: `${output.slice(0, at > 0 ? at : max)}\n\n(cut at ${fmt(max)} characters to save context; call read_file(path="${display}") with offset/pages to read the rest)`,
    cut: true,
  }
}

export interface AttachOptions {
  workspace: Workspace
  /** State đọc cho edit_file: file đã đính kèm được tính là đã đọc. */
  files?: FileState
  /** Những gì model đã có: file không đổi được đính kèm lại sẽ không gửi lại. */
  history: readonly ModelMessage[]
  /** Model đọc được hình ảnh. */
  images: boolean
}

/** Đọc các file mà `text` nhắc tới (trong workspace, có tồn tại) cho model. */
export async function attachMentions(text: string, opts: AttachOptions): Promise<Attachments> {
  const out: Attachments = { parts: [], images: [], files: [] }
  const ws = opts.workspace
  const seen = new Set<string>()
  const sent = sentBefore(opts.history)
  let used = 0

  for (const tries of parseMentions(text)) {
    if (out.files.length >= MAX_MENTIONS) break
    // Cách đọc đầu tiên trỏ tới một thứ có trong workspace.
    let found: { mention: Mention; abs: string; dir: boolean; mtime: number } | undefined
    for (const mention of tries) {
      if (!mention.path) continue
      const abs = ws.resolve(mention.path)
      if (!ws.contains(abs)) continue
      try {
        const info = await stat(abs)
        found = { mention, abs, dir: info.isDirectory(), mtime: Math.floor(info.mtimeMs) }
        break
      } catch {
        // không có ở đó: một từ chỉ trông giống đường dẫn
      }
    }
    if (!found) continue
    const { mention, abs, dir, mtime } = found
    const rel = path.relative(ws.primary, abs)
    const display = (rel && !rel.startsWith("..") && !path.isAbsolute(rel) ? rel.split(path.sep).join("/") : abs) + (dir ? "/" : "")
    const dong = mention.from ? `${mention.from}-${mention.to ?? ""}` : undefined
    const attrs = { path: display, mtime: String(mtime), dong }
    const key = keyOf(attrs)
    if (seen.has(key)) continue
    seen.add(key)

    // File key, thư mục credential, đường dẫn mạng: read_file hỏi trước; ở đây cũng vậy.
    if (readScope(abs, ws.env(), realish)) {
      out.parts.push(attachmentTag({ ...attrs, bo_qua: "1" }, `The user attached @${display}, but it is a sensitive file (keys, passwords or a network path), so the harness did not read it. If it is really needed, call read_file: the user will be asked.`))
      out.files.push({ path: display, ok: false, note: `Không tự đọc ${display}: file nhạy cảm` })
      continue
    }
    if (sent.has(key)) {
      out.parts.push(attachmentTag({ ...attrs, da_gui: "1" }, `The user attached @${display} again; the file is unchanged from the copy attached above.`))
      out.files.push({ path: display, ok: true, note: `${display} (không đổi, đã gửi trước)` })
      continue
    }
    const room = MENTION_TOTAL_CHARS - used
    if (room < MIN_ROOM) {
      out.parts.push(attachmentTag({ ...attrs, tham_chieu: "1" }, `The user attached @${display}, but the message already holds the attachment limit; call read_file(path="${display}") if needed.`))
      out.files.push({ path: display, ok: true, note: `${display} (chưa gửi nội dung: quá giới hạn của tin nhắn)` })
      continue
    }
    const cap = Math.min(MENTION_FILE_CHARS, room)
    const call = `read_file(path="${display}"${mention.from ? `, offset=${mention.from}` : ""}${mention.to ? `, limit=${mention.to - mention.from! + 1}` : ""})`
    let result: string | ToolResult
    try {
      result = await readFileAt(abs, { offset: mention.from, limit: mention.to ? mention.to - mention.from! + 1 : undefined, maxChars: cap }, opts.files)
    } catch (error) {
      const why = error instanceof Error ? error.message : String(error)
      out.parts.push(attachmentTag({ ...attrs, loi: "1" }, `The user attached @${display}; the harness called ${call} but it failed: ${why}`))
      out.files.push({ path: display, ok: false, note: `Không đọc được ${display}: ${why}` })
      continue
    }
    if (typeof result !== "string") {
      // Hình ảnh: nó đi kèm message khi model có thể nhìn thấy nó.
      if (opts.images && result.images?.length) {
        out.images.push(...result.images)
        out.parts.push(attachmentTag(attrs, `The user attached the image @${display}; it comes with this message. ${result.output}`))
        out.files.push({ path: display, ok: true, note: `Đã gắn ảnh ${display}` })
      } else {
        out.parts.push(attachmentTag({ ...attrs, bo_qua: "1" }, `The user attached the image @${display}, but the current model cannot read images.`))
        out.files.push({ path: display, ok: false, note: `Không gửi ảnh ${display}: model này không đọc được ảnh` })
      }
      continue
    }
    const body = capped(result, cap, display)
    used += body.text.length
    out.parts.push(attachmentTag(attrs, `The user attached @${display}, so the harness already read it with ${call}; no need to read this part again. Result:\n${body.text}`))
    const lines = dir ? undefined : linesNote(result)
    out.files.push({ path: display, ok: true, note: `Đã đọc ${dir ? `thư mục ${display}` : display}${lines ? ` (${lines})` : ""}${body.cut ? " · đã cắt bớt" : ""}` })
  }
  return out
}

/** Dòng transcript của một tệp đính kèm được dựng lại từ tag của nó (session được tiếp tục). */
export function attachedFromTag(text: string): AttachedFile | undefined {
  const a = attachmentAttrs(text)
  if (!a?.path) return undefined
  if (a.loi || a.bo_qua) return { path: a.path, ok: false, note: `Không đọc ${a.path}` }
  if (a.da_gui) return { path: a.path, ok: true, note: `${a.path} (không đổi, đã gửi trước)` }
  return { path: a.path, ok: true, note: `Đã gắn ${a.path}` }
}

/** Các text part của một message người dùng là tệp đính kèm. */
export function attachmentsOf(message: ModelMessage): string[] {
  if (message.role !== "user" || typeof message.content === "string") return []
  return message.content.flatMap((p) => (p.type === "text" && isAttachmentText(p.text) ? [p.text] : []))
}

/**
 * Các stub "Unchanged, see above" có nội dung không còn ở phía trên (compaction đã tóm tắt
 * mất nó): chúng trở thành tệp đính kèm đã bị xoá, báo cho model đọc lại file.
 */
export function withoutOrphanStubs(messages: readonly ModelMessage[]): ModelMessage[] {
  const present = new Set<string>()
  return messages.map((message) => {
    if (message.role !== "user" || typeof message.content === "string" || attachmentsOf(message).length === 0) return message
    let changed = false
    const content = message.content.map((part) => {
      const a = part.type === "text" ? attachmentAttrs(part.text) : undefined
      if (!a || part.type !== "text") return part
      if (carriesContent(a)) present.add(keyOf(a))
      if (!a.da_gui || present.has(keyOf(a))) return part
      changed = true
      return { ...part, text: attachmentTag({ path: a.path, mtime: a.mtime, dong: a.dong, da_don: "1" }, `(the content of @${a.path} is no longer in the conversation; call read_file if needed)`) }
    })
    return changed ? ({ ...message, content } as ModelMessage) : message
  })
}

/** Tệp đính kèm có nội dung đã bị xoá khỏi lịch sử (pruneAttachments). */
export function clearedAttachment(text: string): string | undefined {
  const a = attachmentAttrs(text)
  if (!a || !carriesContent(a)) return undefined
  return attachmentTag({ path: a.path, mtime: a.mtime, dong: a.dong, da_don: "1" }, `(the content of @${a.path} was pruned to save context; call read_file if needed)`)
}

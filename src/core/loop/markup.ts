/**
 * Markup mà model viết vào câu trả lời nhưng không dành cho người dùng. Nó xuất hiện ở ba dạng:
 * - Chính các thẻ của harness mà model chép lại. Gặp ngày 13/11 với gemini-3.1-flash-lite: sau
 *   hai câu trả lời rỗng, cả câu trả lời là một danh sách todo tự chế `<nhac_nho>`. Cũng gặp 05/11 (34i).
 * - Một tool call viết dưới dạng văn bản: `<todo_write>{…}</todo_write>` (08/11, 40a),
 *   `<tool_call>name<param_key>…`, `<function=…><parameter=…>`, cú pháp của DeepSeek
 *   `<｜DSML｜ invoke name="…">` (issues #268, #278). Những thứ này không bao giờ được chạy.
 * - Ghi chú làm việc của chính nó: `<thought>`, `<phan_tich_tool>`.
 *
 * Việc gỡ bỏ là tất định, nên người dùng, `ot -p`, các eval và lịch sử không bao giờ thấy nó. Một bước
 * không chứa gì khác thì khi đó sẽ rỗng, và stop gate chạy cơ chế phục hồi thông thường của nó.
 *
 * Code được giữ nguyên: bên trong khối ``` hay `inline code`, một thẻ là thứ đang được trình bày. Thẻ
 * được nhắc giữa câu mà không bao giờ đóng ("theo <bat_bien>") cũng vậy. Một bộ quét duy nhất xử lý
 * cả câu trả lời dạng stream lẫn văn bản đã lưu, nên màn hình và lịch sử luôn khớp nhau.
 */

/**
 * Các thẻ mà harness gửi cho model (lời nhắc, thông báo, các phần của prompt). Giữ dạng literal để
 * file này không import gì; test/markup.test.ts đối chiếu chúng với các hằng số phát ra chúng.
 */
export const HARNESS_TAGS = [
  "nhac_nho",
  "thong_bao_subagent",
  "thong_bao_desk",
  "ket_qua",
  "subagent_meta",
  "tom_tat_hoi_thoai",
  "viec_can_lam_luu",
  "memory_lien_quan",
  "tep_dinh_kem",
  "quyen_tep",
  "tool_hoan",
  "ultradesk",
  "bat_bien",
  "thu_tu_uu_tien",
  "vi_du",
  "subagent",
  "bang_chung",
] as const

/** Các thẻ bọc tool call mà các harness và họ model khác dùng (Hermes, Qwen, Claude XML, GLM). */
export const CALL_TAGS = [
  "tool_call",
  "tool_calls",
  "tool_use",
  "tool_code",
  "function_call",
  "function_calls",
  "function",
  "parameter",
  "invoke",
  "param_key",
  "param_value",
  "arg_key",
  "arg_value",
] as const

/** Ghi chú làm việc, không bao giờ là câu trả lời. */
export const NOTE_TAGS = ["thought", "thinking", "think", "analysis", "reasoning", "scratchpad", "phan_tich_tool", "chi_dan_agent"] as const

/**
 * Cú pháp tool call riêng của DeepSeek, bị rò ra thành văn bản khi template của nó không được parse ở phía trên:
 * `<｜DSML｜function_calls>`, `<｜DSML｜ invoke name="shell">`, `</｜DSML｜ parameter>`. Dấu gạch đứng là
 * U+FF5C (dấu gạch ASCII cũng được đọc) và có thể có một dấu cách sau tiền tố. Dù tên phía sau
 * là gì, thẻ đó là một lời gọi, được báo cáo dưới đúng một tên này.
 */
export const DSML_TAG = "dsml"
const DSML = /^[｜|]DSML[｜|][ \t]*/
const DSML_PREFIXES = ["｜DSML｜", "|DSML|"]

const KNOWN = new Set<string>([...HARNESS_TAGS, ...CALL_TAGS, ...NOTE_TAGS, DSML_TAG])
const NOT_CALLS = new Set<string>([...HARNESS_TAGS, ...NOTE_TAGS])

/** Một thẻ đã bị gỡ (MarkupFilter.tags) có phải là tool call viết dạng văn bản hay không. */
export const isCallTag = (name: string) => !NOT_CALLS.has(name)

/** Thẻ memory là một phần của câu trả lời (memory/cards): bộ lọc riêng của nó gỡ nó ra, không bao giờ là bộ lọc này. */
const CARD_TAG = "the_goi_y"

/** Tên thẻ mà một tool có thể mang: snake case hoặc tên MCP. Chỉ được nhận khi theo sau là thân JSON. */
const TOOL_LIKE = /^[a-z][a-z0-9]*(?:__?[a-z0-9]+)+$/

/** Một khối chưa đóng, mở giữa câu, sẽ trở lại thành văn bản khi vượt quá số ký tự này. */
const MAX_INLINE_BLOCK = 4000
/** Thẻ mở dài nhất được đọc ("<function=mcp__opentrading__vn_quote_history>"). */
const MAX_TOKEN = 200

interface Opening {
  name: string
  /** Độ dài của toàn bộ token `<name …>`. */
  length: number
  closing: boolean
  /** Cách khối của thẻ này kết thúc khi không phải là `</name>` thông thường. */
  close?: RegExp
}

/** Thẻ ở đầu `text`: một token, "cần thêm văn bản", hoặc hoàn toàn không phải thẻ. */
function readTag(text: string): Opening | "more" | undefined {
  const closing = text[1] === "/"
  let at = closing ? 2 : 1
  const dsml = DSML.exec(text.slice(at))
  if (dsml) at += dsml[0].length
  // "<｜DS" ở cuối phần đã nhận được: chờ.
  else if (text.length > at && DSML_PREFIXES.some((p) => p.startsWith(text.slice(at)))) return text.length <= MAX_TOKEN ? "more" : undefined
  const m = /^[a-z][a-z0-9_]*/.exec(text.slice(at))
  if (!m) {
    // "<", "</", "<f…" ở cuối phần đã nhận được: chờ.
    return /^[a-z0-9_]*$/.test(text.slice(at)) && text.length <= MAX_TOKEN ? "more" : undefined
  }
  at += m[0].length
  const rest = text.slice(at)
  if (rest === "") return text.length <= MAX_TOKEN ? "more" : undefined
  // Các dạng `<function=name>`, `<parameter name="x">`, `<invoke name="x">`.
  const attrs = /^(?:[\s=][^<>\n]*)?(>|$)/.exec(rest.slice(0, MAX_TOKEN))
  if (!attrs) return undefined
  if (attrs[1] === "") return text.length <= MAX_TOKEN ? "more" : undefined
  const length = at + attrs[0].length
  if (dsml) return { name: DSML_TAG, length, closing, close: new RegExp(`</[｜|]DSML[｜|][ \\t]*${m[0]}>`) }
  return { name: m[0], length, closing }
}

export interface MarkupFilter {
  /** Phần văn bản của chunk tiếp theo có thể hiển thị ngay. */
  push(chunk: string): string
  /** Phần còn lại, ở cuối bước. */
  end(): string
  /** Tên các thẻ đã bị gỡ cho đến giờ. */
  readonly tags: ReadonlySet<string>
}

/** Mỗi bước stream (hoặc mỗi văn bản đã lưu) dùng một cái. */
export function markupStreamFilter(): MarkupFilter {
  let buf = ""
  const tags = new Set<string>()
  // State quét của phần văn bản đã cho đi qua.
  let lineStart = true
  let fence = false
  let inline = false
  // Bên trong một khối: thẻ của nó, chỗ nó mở, và nó có mở ở đầu dòng hay không.
  let block: { name: string; token: string; ownLine: boolean; close?: RegExp } | undefined

  function run(final: boolean): string {
    let out = ""
    const emit = (text: string) => {
      for (const ch of text) {
        if (ch === "\n") {
          lineStart = true
          inline = false
        } else if (!/\s/.test(ch)) lineStart = false
      }
      out += text
    }
    for (;;) {
      if (block) {
        const found = block.close?.exec(buf)
        const close = block.close ? (found?.index ?? -1) : buf.indexOf(`</${block.name}>`)
        if (close >= 0) {
          let after = close + (found ? found[0].length : block.name.length + 3)
          // Một khối nằm riêng một dòng sẽ mang theo dấu xuống dòng của nó: chờ xem có dấu xuống dòng theo sau không.
          if (block.ownLine && after === buf.length && !final) return out
          tags.add(block.name)
          if (block.ownLine && buf[after] === "\n") after++
          buf = buf.slice(after)
          block = undefined
          continue
        }
        if (!block.ownLine && !block.close && (buf.length > MAX_INLINE_BLOCK || final)) {
          // Không bao giờ đóng, mở giữa câu: hóa ra nó là văn bản. (Không câu văn nào nhắc tới thẻ DSML.)
          const token = block.token
          block = undefined
          buf = buf.slice(token.length)
          emit(token)
          continue
        }
        if (final) {
          // Mở ở dòng riêng và không bao giờ đóng: phần còn lại của bước chính là khối đó.
          tags.add(block.name)
          block = undefined
          buf = ""
        }
        return out
      }
      if (buf === "") return out
      // Khối fence mở và đóng ở đầu dòng.
      if (lineStart) {
        const lead = /^[ \t]*/.exec(buf)![0]
        const after = buf.slice(lead.length)
        if (!final && after.length < 3 && "```".startsWith(after) && !after.includes("\n")) return out
        if (after.startsWith("```") || after.startsWith("~~~")) {
          const nl = buf.indexOf("\n")
          if (nl < 0 && !final) return out
          fence = !fence
          emit(nl < 0 ? buf : buf.slice(0, nl + 1))
          buf = nl < 0 ? "" : buf.slice(nl + 1)
          continue
        }
      }
      if (fence) {
        const nl = buf.indexOf("\n")
        if (nl < 0) {
          if (!final) {
            // Giữ lại dòng có thể vẫn đóng fence; mọi thứ khác cho đi qua.
            if (lineStart && /^[ \t]*$/.test(buf)) return out
            emit(buf)
            buf = ""
            return out
          }
          emit(buf)
          buf = ""
          return out
        }
        emit(buf.slice(0, nl + 1))
        buf = buf.slice(nl + 1)
        continue
      }
      // Văn bản thường cho tới thẻ, dấu backtick hoặc dấu xuống dòng tiếp theo.
      const next = buf.search(/[<`\n]/)
      if (next < 0) {
        emit(buf)
        buf = ""
        return out
      }
      if (next > 0) {
        emit(buf.slice(0, next))
        buf = buf.slice(next)
        continue
      }
      const ch = buf[0]!
      if (ch === "\n") {
        emit("\n")
        buf = buf.slice(1)
        continue
      }
      if (ch === "`") {
        // Một chuỗi backtick mở hoặc đóng inline code (fence ở đầu dòng đã được xử lý ở trên).
        const run = /^`+/.exec(buf)![0]
        if (!final && run.length === buf.length && lineStart) return out
        inline = !inline
        emit(run)
        buf = buf.slice(run.length)
        continue
      }
      // "<"
      if (inline) {
        emit("<")
        buf = buf.slice(1)
        continue
      }
      const tag = readTag(buf)
      if (tag === "more") {
        if (!final) return out
        emit(buf)
        buf = ""
        return out
      }
      if (!tag) {
        emit("<")
        buf = buf.slice(1)
        continue
      }
      const token = buf.slice(0, tag.length)
      if (tag.closing) {
        // Một thẻ đóng lạc của lời gọi hoặc ghi chú: phần sót lại của một lời gọi giả ("</parameter>").
        if (KNOWN.has(tag.name)) {
          let after = tag.length
          if (lineStart && after === buf.length && !final) return out
          tags.add(tag.name)
          if (lineStart && buf[after] === "\n") after++
          buf = buf.slice(after)
          continue
        }
        emit(token)
        buf = buf.slice(tag.length)
        continue
      }
      if (tag.name === CARD_TAG) {
        emit(token)
        buf = buf.slice(tag.length)
        continue
      }
      if (!KNOWN.has(tag.name)) {
        // Một thẻ lạ chỉ là tool call viết dạng văn bản khi theo sau nó là JSON.
        const body = buf.slice(tag.length).trimStart()
        if (!TOOL_LIKE.test(tag.name) || (body === "" && final) || (body !== "" && !/^[{[]/.test(body))) {
          emit(token)
          buf = buf.slice(tag.length)
          continue
        }
        if (body === "") return out
      }
      block = { name: tag.name, token, ownLine: lineStart, ...(tag.close ? { close: tag.close } : {}) }
    }
  }

  return {
    push(chunk) {
      buf += chunk
      return run(false)
    },
    end() {
      const out = run(true)
      lineStart = true
      fence = false
      inline = false
      return out
    },
    tags,
  }
}

/** Văn bản đã bỏ markup, cùng các thẻ đã bị gỡ ra. */
export function stripMarkup(text: string): { text: string; tags: string[] } {
  if (!text.includes("<")) return { text, tags: [] }
  const filter = markupStreamFilter()
  const out = filter.push(text) + filter.end()
  if (filter.tags.size === 0) return { text, tags: [] }
  return { text: out.replace(/\n{3,}/g, "\n\n").trim(), tags: [...filter.tags] }
}

import type { TextareaRenderable } from "@opentui/core"
import type { PromptImage } from "./image"

/**
 * Các lần dán lớn và ảnh nằm trong prompt dưới dạng "pill" ngắn — `[Pasted text #1 +49 lines]`,
 * `[Image #2]` — giống Claude Code. Mỗi pill là một extmark ảo: con trỏ nhảy qua nó
 * và một lần Backspace xoá toàn bộ nó (OpenTUI làm cả hai việc). Văn bản đầy đủ được đặt lại khi
 * prompt được gửi.
 *
 * OpenTUI 0.9 bỏ extmark ảo khi một lần sửa chỉ xoá một phần của nó, nên mỗi pill còn
 * có một span mark thường (không ảo) trên cùng khoảng: buffer co cái đó lại thay vào,
 * nhờ vậy một pill bị cắt vẫn được tìm thấy và quét dọn. Undo mang cả hai trở lại.
 */
export type PastePart =
  | { kind: "text"; text: string }
  | ({ kind: "image" } & PromptImage)
  /** Một file chọn từ danh sách `@`: pill chính là mention đó (`@src/x.ts`), gửi đúng như đã gõ. */
  | { kind: "file"; mention: string }

/** Như Claude Code: hơn 800 ký tự, hoặc hơn hai dấu xuống dòng. */
export const PASTE_MAX_CHARS = 800
export const PASTE_MAX_NEWLINES = 2

const newlines = (text: string) => text.match(/\n/g)?.length ?? 0

export const isLargePaste = (text: string) => text.length > PASTE_MAX_CHARS || newlines(text) > PASTE_MAX_NEWLINES

/** Nhãn theo kiểu Claude Code; "+N lines" đếm số dấu xuống dòng. */
export function pasteLabel(id: number, text: string) {
  const n = newlines(text)
  return n === 0 ? `[Pasted text #${id}]` : `[Pasted text #${id} +${n} lines]`
}
export const imageLabel = (id: number) => `[Image #${id}]`
const labelOf = (id: number, part: PastePart) => (part.kind === "text" ? pasteLabel(id, part.text) : part.kind === "image" ? imageLabel(id) : part.mention)

const PART_LABEL = /\[(Pasted text|Image) #(\d+)(?: \+\d+ lines)?\]/g

/** Một bản nháp được cất tạm (Ctrl+S, Ctrl+R) hoặc giữ trong lịch sử (chỉ các lần dán). */
export type DraftSnapshot = { text: string; pastes?: Record<string, string>; images?: Record<string, PromptImage>; files?: Record<string, string> }

const graphemes = new Intl.Segmenter(undefined, { granularity: "grapheme" })

/** Độ rộng tính theo offset của textarea: số ô hiển thị, trong đó dấu xuống dòng tính là một (như opencode). */
export function offsetWidth(value: string) {
  let width = 0
  for (const part of graphemes.segment(value)) width += part.segment === "\n" ? 1 : Bun.stringWidth(part.segment)
  return width
}

function offsetIndex(value: string, offset: number) {
  if (offset <= 0) return 0
  let width = 0
  for (const part of graphemes.segment(value)) {
    const next = width + offsetWidth(part.segment)
    if (next > offset) return part.index
    width = next
  }
  return value.length
}

/** `value` giữa hai offset của textarea (không còn là chỉ số chuỗi khi văn bản có ký tự rộng). */
export function offsetSlice(value: string, start: number, end = offsetWidth(value)) {
  return value.slice(offsetIndex(value, start), offsetIndex(value, end))
}

/** Những gì prompt gửi đi: pill được mở rộng, ảnh được đính kèm; `pastes` dùng cho file lịch sử. */
export type ExpandedPrompt = { text: string; images: PromptImage[]; pastes: Record<string, string> }

export class PromptParts {
  private parts = new Map<number, PastePart>()
  /** Id của span mark → id của pill. */
  private spans = new Map<number, number>()
  private nextId = 1
  private typeId: number | undefined
  private spanTypeId: number | undefined

  constructor(
    private input: () => TextareaRenderable | undefined,
    private styleId: () => number | undefined,
    /** Pill file có màu riêng. */
    private fileStyleId: () => number | undefined = styleId,
  ) {}

  private type(input: TextareaRenderable) {
    this.typeId ??= input.extmarks.registerType("prompt-part")
    return this.typeId
  }

  private spanType(input: TextareaRenderable) {
    this.spanTypeId ??= input.extmarks.registerType("prompt-part-span")
    return this.spanTypeId
  }

  private mark(input: TextareaRenderable, start: number, label: string, id: number, file = false) {
    const end = start + offsetWidth(label)
    input.extmarks.create({ start, end, virtual: true, styleId: file ? this.fileStyleId() : this.styleId(), typeId: this.type(input) })
    const span = input.extmarks.create({ start, end, virtual: false, typeId: this.spanType(input) })
    this.spans.set(span, id)
  }

  /** Đặt một pill tại con trỏ (và một dấu cách sau nó, để gõ tiếp ở sau pill). */
  insert(part: PastePart): string | undefined {
    const input = this.input()
    if (!input) return undefined
    // Dán đè lên vùng chọn sẽ thay thế nó: xoá nó trước, nếu không con trỏ sẽ bị dời đi ngoài ý muốn.
    if (input.hasSelection()) input.deleteSelection()
    const id = this.nextId++
    const label = labelOf(id, part)
    const start = input.cursorOffset
    input.insertText(label + " ")
    this.parts.set(id, part)
    this.mark(input, start, label, id, part.kind === "file")
    return label
  }

  /** Mark của mỗi pill cùng phần nó đang phủ: còn nguyên hay bị cắt. */
  private all() {
    const input = this.input()
    if (!input || this.spanTypeId === undefined) return []
    const text = input.plainText
    return input.extmarks.getAllForTypeId(this.spanTypeId).flatMap((m) => {
      const id = this.spans.get(m.id)
      const part = id === undefined ? undefined : this.parts.get(id)
      if (id === undefined || !part) return []
      const slice = offsetSlice(text, m.start, m.end)
      return [{ mark: m.id, start: m.start, end: m.end, id, part, intact: slice === labelOf(id, part) }]
    })
  }

  private sweeping = false
  /**
   * Được key handler đặt trong lúc xử lý phím undo hoặc redo ("undo" / "redo"; `true` tính là
   * "undo"): văn bản nó mang lại không bị quét, mà được ghép với các bước của chính lần quét.
   */
  undoing: boolean | "undo" | "redo" = false
  /** Các bước undo mà lần quét gần nhất đã thêm (mỗi pill bị xoá một bước), còn chờ ghép với một lần undo. */
  private swept = 0
  /** Các bước quét mà một lần undo đã lấy lại, còn chờ ghép với một lần redo. */
  private unswept = 0
  /**
   * Văn bản của box ngay sau các lần sửa của chính lần quét. Sự kiện thay đổi có thể đến sau lần sửa
   * gây ra nó: sự kiện nào thấy đúng văn bản này là tiếng vọng của lần quét, không phải lần sửa mới, và giữ nguyên các bộ đếm.
   */
  private after: string | undefined

  /**
   * Một pill là một khối (#353): lần sửa nào cắt một phần của nó (Ctrl+W, Alt+Backspace, vùng chọn
   * lấy mất một nửa) cũng xoá luôn phần còn lại, thay vì để nhãn của nó thành văn bản thường.
   * Được gọi sau mỗi lần box thay đổi. Lần quét là một bước undo riêng, nên một Ctrl+Z sau đó
   * lấy lại cả hai (box không bao giờ hiện nửa nhãn), và một Ctrl+Y làm lại cả hai.
   * Trả về số lần sửa thêm đã thực hiện (pill bị xoá, hoặc bước undo/redo), 0 khi không có.
   */
  sweep(): number {
    const input = this.input()
    if (!input || this.sweeping) return 0
    if (this.undoing) return this.pair(input, this.undoing === "redo" ? "redo" : "undo")
    if (this.after !== undefined && input.plainText === this.after) return 0
    this.after = undefined
    this.swept = 0
    this.unswept = 0
    // Mark không còn gì bên dưới là đã mất rồi; mark còn văn bản là pill bị cắt.
    const cut = this.all().filter((m) => !m.intact && m.end > m.start)
    if (cut.length === 0) return 0
    this.sweeping = true
    try {
      // Từ phải sang trái: xoá một cái không làm đổi offset của các cái đứng trước. Chỉ văn bản
      // bị xoá: mục của mark và nội dung của pill vẫn còn, nên Ctrl+Z mang pill trở lại nguyên vẹn.
      for (const m of cut.sort((a, b) => b.start - a.start)) {
        input.setSelection(m.start, m.end)
        input.deleteSelection()
      }
    } finally {
      this.sweeping = false
    }
    this.swept = cut.length
    this.after = input.plainText
    return cut.length
  }

  /**
   * Một lần undo ngay sau lần quét đã lấy lại một bước của nó: lấy lại nốt các bước còn lại và lần sửa
   * đã cắt pill, để pill nguyên vẹn lại chỉ với một phím. Redo lần sửa đó sẽ quét lại lần nữa.
   */
  private pair(input: TextareaRenderable, kind: "undo" | "redo"): number {
    const n = kind === "undo" ? this.swept : this.unswept
    if (n === 0) return 0
    this.sweeping = true
    try {
      for (let i = 0; i < n; i++) if (!(kind === "undo" ? input.undo() : input.redo())) break
    } finally {
      this.sweeping = false
    }
    if (kind === "undo") {
      this.swept = 0
      this.unswept = n
    } else {
      this.unswept = 0
      this.swept = n
    }
    this.after = input.plainText
    return n
  }

  /**
   * Nội dung khi copy box giữa hai offset (#353): mỗi pill nguyên vẹn trong đó là thứ nó
   * đại diện (văn bản đã dán, mention file), không phải nhãn của nó. Ảnh vẫn là nhãn: clipboard
   * của terminal chỉ chứa văn bản.
   */
  copyText(start: number, end: number): string {
    const input = this.input()
    const text = input?.plainText ?? ""
    let out = ""
    let at = start
    for (const m of this.live().filter((m) => m.start >= start && m.end <= end)) {
      out += offsetSlice(text, at, m.start) + (m.part.kind === "text" ? m.part.text : m.part.kind === "file" ? m.part.mention : imageLabel(m.id))
      at = m.end
    }
    return out + offsetSlice(text, at, end)
  }

  /** Các pill vẫn còn trong prompt và còn nguyên vẹn, từ trái sang phải. */
  private live() {
    const input = this.input()
    if (!input || this.spanTypeId === undefined) return []
    const text = input.plainText
    return input.extmarks
      .getAllForTypeId(this.spanTypeId)
      .map((m) => ({ start: m.start, end: m.end, id: this.spans.get(m.id), slice: offsetSlice(text, m.start, m.end) }))
      .flatMap((m) => {
        const part = m.id === undefined ? undefined : this.parts.get(m.id)
        if (!part || m.id === undefined) return []
        // Đã bị xoá một phần và chưa được quét (sweep() chạy ở lần thay đổi tiếp theo): không còn là pill nữa.
        return m.slice === labelOf(m.id, part) ? [{ ...m, id: m.id, part }] : []
      })
      .sort((a, b) => a.start - b.start)
  }

  /** Các ảnh vẫn còn trong prompt (pill bị xoá thì ảnh của nó cũng bị bỏ). */
  images(): PromptImage[] {
    return this.live().flatMap((m) => (m.part.kind === "image" ? [{ data: m.part.data, mediaType: m.part.mediaType }] : []))
  }

  /** Prompt như khi gửi: pill văn bản được thay bằng nội dung đã dán, `[Image #N]` giữ cạnh ảnh. */
  expand(): ExpandedPrompt {
    const input = this.input()
    let text = input?.plainText ?? ""
    const live = this.live()
    const pastes: Record<string, string> = {}
    for (const m of [...live].reverse()) {
      if (m.part.kind !== "text") continue
      pastes[m.id] = m.part.text
      text = offsetSlice(text, 0, m.start) + m.part.text + offsetSlice(text, m.end)
    }
    return { text, images: this.images(), pastes }
  }

  /** Bản nháp như hiển thị trong box, kèm nội dung các pill của nó (lịch sử chỉ giữ `pastes`). */
  snapshot(): DraftSnapshot {
    const pastes: Record<string, string> = {}
    const images: Record<string, PromptImage> = {}
    const files: Record<string, string> = {}
    for (const m of this.live()) {
      if (m.part.kind === "text") pastes[m.id] = m.part.text
      else if (m.part.kind === "image") images[m.id] = { data: m.part.data, mediaType: m.part.mediaType }
      else files[m.id] = m.part.mention
    }
    return { text: this.input()?.plainText ?? "", pastes, images, files }
  }

  /** Quên các pill (văn bản đã bị thay). Số thứ tự vẫn tiếp tục tăng, như trong Claude Code. */
  reset() {
    this.parts.clear()
    this.spans.clear()
  }

  /**
   * Sau khi box được đặt một văn bản nào đó (lịch sử, stash, tìm kiếm), biến các nhãn đã biết
   * nội dung trở lại thành pill. Các nhãn khác vẫn là văn bản thường (lịch sử không giữ ảnh).
   */
  restore(saved: Omit<DraftSnapshot, "text"> | undefined) {
    this.reset()
    const input = this.input()
    if (!input || !saved) return
    const text = input.plainText
    for (const match of text.matchAll(PART_LABEL)) {
      const id = Number(match[2])
      const content = match[1] === "Pasted text" ? saved.pastes?.[id] : undefined
      const image = match[1] === "Image" ? saved.images?.[id] : undefined
      const part: PastePart | undefined =
        content !== undefined && match[0] === pasteLabel(id, content) ? { kind: "text", text: content } : image ? { kind: "image", ...image } : undefined
      if (!part) continue
      this.parts.set(id, part)
      this.mark(input, offsetWidth(text.slice(0, match.index)), match[0], id)
      this.nextId = Math.max(this.nextId, id + 1)
    }
    // Pill file chính là văn bản của nó: tìm từng cái, từ trái sang phải.
    let from = 0
    for (const [key, mention] of Object.entries(saved.files ?? {}).sort((a, b) => Number(a[0]) - Number(b[0]))) {
      const at = text.indexOf(mention, from)
      if (at < 0) continue
      const id = Number(key)
      this.parts.set(id, { kind: "file", mention })
      this.mark(input, offsetWidth(text.slice(0, at)), mention, id, true)
      this.nextId = Math.max(this.nextId, id + 1)
      from = at + mention.length
    }
  }
}

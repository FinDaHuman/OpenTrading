import type { ModelMessage } from "ai"
import type { Tier } from "../../prompt/budget"
import { REMINDER_TAG } from "../../reminder-tag"

/**
 * Thứ duy nhất notebook provider giữ cho mỗi session trong RAM: những đối tượng nào đang được chú ý (cửa sổ các lượt
 * được gõ). Những gì đã gửi, đã ghi chú hoặc đã trỏ tới được đọc từ lịch sử mỗi lượt
 * (history-blocks.ts), nên một lần khởi động lại, một session được tiếp tục hay một lượt bị bỏ không bao giờ làm nó sai. Bản thân cửa sổ
 * cũng được dựng lại từ lịch sử: một sổ ghi chưa thấy lượt nào (sau khi khởi động lại, một session được
 * tiếp tục) trước tiên được gieo từ những chữ người dùng gõ trong lịch sử, để một câu hỏi tiếp nối giữ được
 * các đối tượng của những lượt trước nó.
 */

/** Các lượt được gõ giữ lại cho sự chú ý: lượt này và hai lượt trước. */
const WINDOW = 3

/**
 * Trang mục lục như các request của session này mang theo. Nó nằm trước user message đầu tiên, nên mọi thay đổi
 * với nó sẽ gửi lại toàn bộ cuộc hội thoại không có cache: nó được render một lần và giữ nguyên chừng nào mọi mục của nó
 * vẫn còn tồn tại. Một mục được thêm sau đó được thông báo bằng một ghi chú trong reminder của lượt đó (chỉ thêm vào cuối); chỉ một lần xóa
 * (ADR 0002 chấp nhận chi phí cache ở đó) hoặc một tier model khác mới render lại nó.
 */
export interface PinnedIndex {
  tier?: Tier
  theses: ReadonlySet<number>
  lessons: ReadonlySet<number>
  text?: string
}

export class SessionLedger {
  pinnedIndex?: PinnedIndex
  /** Mã của lần compaction mới nhất mà lịch sử của session này chứa ở lượt trước (provider.ts compactCode). */
  lastCompact?: string
  private window: number[][] = []
  private lastText?: string
  private lastLength = -1
  /** Lượt hiện tại không có chữ nào được gõ: nó không chọn đối tượng nào. */
  private noticeTurn = false

  private seeded = false

  constructor(readonly id: string) {}

  /** True cho tới lượt đầu tiên: cửa sổ chưa được dựng lại từ lịch sử. */
  fresh(): boolean {
    return !this.seeded
  }

  /**
   * Lấp đầy cửa sổ từ các lượt được gõ trước đó, cũ nhất trước (các đối tượng của chúng như `detect` tìm thấy), giữ
   * các lượt trước lượt hiện tại. Được gọi một lần, trước beginTurn đầu tiên.
   */
  seed(pastTyped: readonly string[], detect: (text: string) => number[]): void {
    this.seeded = true
    this.window = pastTyped.slice(-(WINDOW - 1)).map(detect)
  }

  /**
   * Bắt đầu một lượt với các đối tượng phát hiện trong những gì người dùng gõ. `historyLength` là độ dài của
   * lịch sử mà lượt được gửi kèm: cùng những chữ đó mà không có lượt nào được thêm từ đó tới giờ là lượt trước được gửi
   * lại (bị bỏ vì context), không phải một lượt mới.
   */
  beginTurn(typed: { text: string; noticeOnly: boolean }, detected: readonly number[], historyLength: number): void {
    this.seeded = true
    this.noticeTurn = typed.noticeOnly
    if (typed.noticeOnly) return
    const resent = typed.text === this.lastText && historyLength <= this.lastLength
    if (resent && this.window.length > 0) this.window[this.window.length - 1] = [...detected]
    else this.window = [...this.window, [...detected]].slice(-WINDOW)
    this.lastText = typed.text
    this.lastLength = historyLength
  }

  /**
   * Các đối tượng đang được chú ý, ưu tiên cao nhất trước: phát hiện ở lượt này (theo thứ tự xuất hiện), rồi những
   * đối tượng phát hiện ở lượt được gõ trước đó, rồi lượt trước nữa. Đối tượng được mang sang không được mang sang lần nữa.
   */
  focus(): { subjectId: number; detected: boolean }[] {
    if (this.noticeTurn) return []
    const out: { subjectId: number; detected: boolean }[] = []
    const seen = new Set<number>()
    const turns = [...this.window].reverse()
    turns.forEach((ids, age) => {
      for (const subjectId of ids) {
        if (seen.has(subjectId)) continue
        seen.add(subjectId)
        out.push({ subjectId, detected: age === 0 })
      }
    })
    return out
  }
}

// File đính kèm (mentions.ts) không phải chữ của người dùng; giữ dưới dạng literal để module này nhẹ.
const ATTACHMENT = "<tep_dinh_kem "

/**
 * Chữ người dùng gõ trong mỗi user message của `history`, cũ nhất trước: các khối reminder (memory,
 * dấu compaction) và file đính kèm bị loại ra, các message không có chữ gõ bị bỏ qua. Các thông báo
 * vẫn còn; nơi gọi tự loại bỏ chúng (typedText).
 */
export function typedTurns(history: readonly ModelMessage[]): string[] {
  const out: string[] = []
  for (const m of history) {
    if (m.role !== "user") continue
    const parts = typeof m.content === "string" ? [m.content] : m.content.flatMap((p) => (p.type === "text" ? [p.text] : []))
    const text = parts
      .filter((t) => !t.startsWith(`<${REMINDER_TAG}>`) && !t.startsWith(ATTACHMENT))
      .join("\n")
      .trim()
    if (text) out.push(text)
  }
  return out
}

/** Mỗi session một cửa sổ trong suốt vòng đời ứng dụng. */
export class Ledgers {
  private sessions = new Map<string, SessionLedger>()

  session(id: string): SessionLedger {
    let ledger = this.sessions.get(id)
    if (!ledger) {
      ledger = new SessionLedger(id)
      this.sessions.set(id, ledger)
    }
    return ledger
  }
}

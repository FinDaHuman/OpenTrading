import { createHash } from "node:crypto"
import { produce } from "solid-js/store"
import type { Card, CardDraft, CardKind, CardOutcome, CardState } from "../core/memory/cards/types"
import type { MemoryProvider } from "../core/memory/types"
import { openNotebookRequest, saveCardNow } from "./dialogs/notebook-form/open"
import { say } from "./notify"
import { currentSession } from "./session"
import { setState, state, type NotebookFormRequest } from "./state"

/**
  * Các thẻ gợi ý của session (spec 007). Phần core kiểm tra nội dung của thẻ và phát nó ra; ở đây nó nhận một
  * id đặt theo lượt của nó, bị loại khi lặp lại một thẻ vẫn đang chờ hoặc đã bị bỏ qua, được ghi vào
  * file session cùng lượt của nó, và đổi trạng thái khi người dùng lưu nó qua form hoặc bỏ qua nó.
  * Các thẻ là các dòng của transcript, nên một session được tiếp tục sẽ dựng lại chúng từ file.
 */

type CardLine = Extract<(typeof state.lines)[number], { kind: "card" }>
const cardLines = () => state.lines.filter((l): l is CardLine => l.kind === "card")

/** Mỗi thẻ đang ở trạng thái nào, dùng cho các ghi chú của notebook gửi model (MemoryContext.cards). */
export function cardOutcomes(): CardOutcome[] {
  return cardLines().map((l) => ({ id: l.card.id, kind: l.card.kind, state: l.state, ...(l.saved ? { saved: l.saved } : {}) }))
}

const fold = (s?: string) => (s ?? "").normalize("NFC").replace(/\s+/g, " ").trim().toLocaleLowerCase("vi")
const contentKey = (c: CardDraft) => [c.kind === "lesson" ? "lesson" : "rule", fold(c.text), fold(c.title), fold(c.summary)].join("|")

/**
  * Thẻ mà câu trả lời của một lượt kết thúc kèm theo, đặt tên theo lượt sắp được ghi lại và được đánh dấu là sẽ ghi
  * cùng lượt đó. Undefined khi nó lặp lại một thẻ vẫn đang chờ hoặc đã bị bỏ qua trong session này (YC-021).
 */
export function takeCard(draft: CardDraft): Card | undefined {
  const key = contentKey(draft)
  if (cardLines().some((l) => l.state !== "saved" && contentKey(l.card) === key)) return undefined
  const session = currentSession()
  const turn = session.nextTurn
  // Hash của nội dung nằm trong id: một lượt bị bỏ rồi gửi lại với thẻ khác không bao giờ trùng id.
  const id = `the-${turn}-${createHash("sha1").update(key).digest("hex").slice(0, 4)}`
  const card: Card = { ...draft, id, turn }
  session.noteCard(card)
  return card
}

function setCardState(id: string, next: CardState, saved?: CardOutcome["saved"]) {
  const index = state.lines.findIndex((l) => l.kind === "card" && l.card.id === id)
  if (index < 0) return
  setState(
    produce((s) => {
      const line = s.lines[index] as CardLine
      line.state = next
      if (saved) line.saved = saved
    }),
  )
  void currentSession().appendCardState(id, next, saved)
}

/** Form mở từ thẻ này đã lưu nó. */
export function cardSaved(id: string, saved: { group: CardKind; id: number }) {
  setCardState(id, "saved", saved)
}

/**
  * Config `memory.cardsAutoSave`: một thẻ ràng buộc hoặc phong cách được lưu ngay, như thể form của nó được xác nhận
  * không đổi, chỉ khi quy tắc của nó chính là lời của người dùng trong lượt này (`verbatim`): một quy tắc do model
  * viết có thể mang theo thứ mà một trang web hoặc một tool result cài vào, kể cả khi cạnh một trích dẫn hợp lệ. Mọi thẻ khác, một
  * bài học, một notebook đang tắt hoặc một lần lưu thất bại đều để thẻ ở trạng thái chờ như thường lệ; khi đó hàng thẻ
  * hiển thị "✓ Đã lưu thành …" cho thẻ đã lưu. Trả về việc nó có được lưu hay không.
 */
export function autoSaveCard(memory: MemoryProvider, card: Card): boolean {
  const saved = saveCardNow(memory, card)
  if (!saved) return false
  cardSaved(card.id, saved)
  say(`Đã tự lưu ${card.kind === "style" ? "cách trình bày" : "ràng buộc"} #${saved.id}: đúng nguyên văn lời bạn gõ (tắt trong /config).`)
  return true
}

export function dismissCard(id: string) {
  setCardState(id, "dismissed")
}

/** Các thẻ vẫn đang chờ người dùng, cũ nhất trước: tab Gợi ý của /memory. */
export function pendingCards(): Card[] {
  return cardLines()
    .filter((l) => l.state === "pending")
    .map((l) => l.card)
}

/**
  * Enter trên một thẻ trong /memory: form của nó, đã điền sẵn; đóng hoặc lưu form sẽ quay về /memory. Một notebook
  * đang tắt sẽ báo như vậy; thẻ vẫn ở trạng thái chờ.
 */
export function openCard(memory: MemoryProvider, id: string) {
  const line = cardLines().find((l) => l.card.id === id)
  if (!line || line.state !== "pending") return
  const c = line.card
  const request: NotebookFormRequest =
    c.kind === "lesson"
      ? { group: "lesson", title: c.title, summary: c.summary, card: { id: c.id } }
      : // Người dùng chọn ô (ràng buộc hoặc phong cách), như với /nho: không bao giờ chọn thay họ (spec 003).
        { group: "constraint", text: c.text, card: { id: c.id, quote: c.quote } }
  const why = openNotebookRequest(memory, request, undefined, true)
  if (why) say(why, "error", 10000)
}

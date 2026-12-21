import type { ConstraintReader } from "../../../core/memory/binding/constraints"
import { stillApplyLine } from "../../../core/memory/binding/render"
import type { NotebookCommand } from "../../../core/memory/notebook/commands"
import { notebookAdmin } from "../../../core/memory/notebook/admin"
import type { MemoryProvider } from "../../../core/memory/types"
import type { CardDraft } from "../../../core/memory/cards/types"
import { setState, type NotebookFormRequest } from "../../state"

/**
  * Nơi một lệnh notebook đi tới từ bộ điều phối lệnh. Bộ điều phối không bao giờ giữ handle ghi
  * của notebook: nó hỏi ở đây, và hoặc một form được mở hoặc nó nhận lý do không mở được. Khi notebook
  * không dùng được thì không gì được mở, tạo hay ghi, và config được để nguyên; nơi gọi giữ lại
  * những gì đã gõ để nó không bị mất.
 */

function requestFor(name: NotebookCommand, args: string): NotebookFormRequest {
  const arg = args.trim()
  switch (name) {
    case "nho":
      return { group: "constraint", text: arg }
    case "luandiem":
      // Toàn bộ đối số là mã hoặc tên: một tên ngành có dấu cách ("Ngân hàng").
      return { group: "thesis", alias: arg }
    case "baihoc":
      return { group: "lesson", title: arg || undefined }
    case "quyetdinh":
      return { group: "decision", alias: arg }
  }
}

/** Mở một form cho `request`; undefined khi đã mở, nếu không thì là lý do không mở (không gì được mở, không gì được ghi). */
export function openNotebookRequest(memory: MemoryProvider, request: NotebookFormRequest, command?: string, back = false): string | undefined {
  const admin = notebookAdmin(memory)
  if (!admin) {
    const what = command ? `; /${command} chưa lưu gì` : ""
    return `Sổ ghi nhớ đang tắt${what}. Bật trong /config (mục Memory → Sổ ghi nhớ) rồi gõ lại.`
  }
  // Một lần đọc thất bại trước đó có thể đã ổn (một cửa sổ khác đã ghi xong): đọc lại trước khi từ chối.
  if (admin.problem()) admin.entries()
  const problem = admin.problem()
  if (problem) return problem
  showNotebookForm(request, back)
  return undefined
}

/**
  * Thông báo notebook đang tắt cộng thêm, khi store vẫn còn giữ ràng buộc, rằng chúng vẫn áp dụng: chúng
  * đến được mọi agent bất kể memory được đặt thế nào. Undefined khi notebook đang bật hoặc không có gì để
  * nhắc. Bất đồng bộ, nên nơi gọi hiển thị `message` trước và phần này ngay sau đó.
 */
export async function offWithConstraints(
  memory: MemoryProvider,
  reader: ConstraintReader,
  message: string,
): Promise<string | undefined> {
  if (notebookAdmin(memory)) return undefined
  const read = await reader.read("main_agent")
  if (read.state !== "loaded" || read.lines.length === 0) return undefined
  return `${message}\n${stillApplyLine(read.lines.length)}`
}

/** Mở một form từ /memory, nơi đã giữ một notebook đang hoạt động. */
/** `back`: được mở từ /memory, nên đóng hoặc lưu form sẽ quay về đó. */
export function showNotebookForm(request: NotebookFormRequest, back = false) {
  setState({ notebookForm: request, notebookFormBack: back, notebookFormDirty: false, notebookFormAskLeave: false, dialog: "notebook-form" })
}

/** undefined: form đang mở. Một chuỗi: lý do nó không mở được (không gì được ghi, không gì được mở). */
export function openNotebookForm(memory: MemoryProvider, name: NotebookCommand, args: string): string | undefined {
  return openNotebookRequest(memory, requestFor(name, args), name)
}

/**
  * Một thẻ ràng buộc hoặc phong cách được lưu như form của nó sẽ lưu nếu không đổi gì (config `memory.cardsAutoSave`,
  * autoSaveCard trong tui/cards.ts). Chỉ một thẻ mà quy tắc của nó chính là lời của người dùng trong lượt
  * (`verbatim`, cards/check.ts): một quy tắc do model viết, kể cả cạnh một trích dẫn hợp lệ, có thể mang text mà một trang web
  * hoặc một tool cài vào, nên nó chờ người dùng trong form. Một bài học hoặc một notebook không ghi được cũng
  * không được lưu. Nằm ở đây: chỉ các form notebook giữ handle ghi.
 */
export function saveCardNow(memory: MemoryProvider, card: CardDraft): { group: "constraint" | "style"; id: number } | undefined {
  if (card.kind === "lesson" || !card.verbatim || !card.quote || !card.text) return undefined
  const admin = notebookAdmin(memory)
  if (!admin) return undefined
  const result = admin.saveConstraint({ kind: card.kind, text: card.text }, undefined, { card: true })
  return result.ok ? { group: card.kind, id: result.saved.id } : undefined
}

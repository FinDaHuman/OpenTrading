/**
 * Thẻ gợi ý (spec 007): model đề xuất lưu một ràng buộc, một phong cách trình bày hoặc một bài học trong một
 * khối ở cuối câu trả lời; harness bỏ khối đó trước khi vào lịch sử và hiển thị một thẻ. Không gì được
 * lưu cho tới khi người dùng xác nhận form spec-003 mà thẻ mở ra.
 */

export type CardKind = "constraint" | "style" | "lesson"

/** Nội dung của một thẻ, được core kiểm tra; TUI gán cho nó một id và lượt mà nó thuộc về. */
export interface CardDraft {
  kind: CardKind
  /** ràng buộc, phong cách: quy tắc đúng như model đề xuất. */
  text?: string
  /** ràng buộc, phong cách: lời của chính người dùng trong lượt này, hiển thị cạnh đề xuất. */
  quote?: string
  /**
   * ràng buộc, phong cách: bản thân quy tắc là một chuỗi từ người dùng đã gõ trong lượt này (cards/check.ts). Chỉ thẻ như vậy
   * mới được lưu mà không qua form (config `memory.cardsAutoSave`): trích dẫn chứng minh người dùng đã gõ
   * gì đó, chứ không chứng minh quy tắc do model viết là của họ.
   */
  verbatim?: boolean
  /** bài học. */
  title?: string
  summary?: string
}

export interface Card extends CardDraft {
  id: string
  turn: number
}

export type CardState = "pending" | "saved" | "dismissed"

/** Trạng thái của một thẻ, cho các ghi chú của notebook gửi model. */
export interface CardOutcome {
  id: string
  kind: CardKind
  state: CardState
  /** Thứ mà người dùng đã lưu nó thành (form có thể đổi ràng buộc thành phong cách). */
  saved?: { group: CardKind; id: number }
}

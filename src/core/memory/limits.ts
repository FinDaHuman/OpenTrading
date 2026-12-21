/**
 * Giới hạn kích thước của memory v5.1, gom trong một bảng. Mỗi con số đều nói lý do của nó; chỉ đổi
 * khi có lý do. Độ dài được đếm theo ký tự người dùng cảm nhận (grapheme cluster, sau NFC),
 * nên "Hòa Phát" là 8 dù gõ bằng bàn phím nào. Vượt giới hạn thì lần lưu bị từ chối; không bao giờ cắt bớt.
 */
export const MEMORY_LIMITS = {
  constraintItem: { max: 200, why: "Constraints go into every request, sub-agents included, and are never cut" },
  constraintTotal: { max: 1_500, why: "Total of active constraints, reserved in every request's budget" },
  styleTotal: { max: 1_000, why: "Presentation style shares the system prompt with constraints" },
  thesisText: { max: 350, why: "The thesis line is injected as a labelled block when its subject is in focus" },
  thesisDetail: { max: 4_000, why: "Detail is read on demand through memory_read, never injected" },
  thesisConditions: { max: 8, why: "Each 'wrong if' condition is checked one by one in an answer" },
  thesisCondition: { max: 160, why: "One checkable condition per line" },
  lessonTitle: { max: 120, why: "Titles are listed in the index on every request" },
  lessonSummary: { max: 320, why: "The summary must carry the rule and its exceptions when read quickly" },
  lessonExceptions: { max: 320, why: "Read with the summary, so the same size" },
  lessonDetail: { max: 4_000, why: "Read on demand through memory_read" },
  lessonTags: { max: 10, why: "Tags only filter the /memory list" },
  lessonTag: { max: 40, why: "A tag is a word or two" },
  lessonAppliesTo: { max: 20, why: "A lesson for a whole sector names the sector subject, not each of its tickers" },
  decisionAction: { max: 120, why: "One line: what was done" },
  decisionReason: { max: 2_000, why: "The user's own reasoning, kept on this machine only" },
  decisionExpectation: { max: 2_000, why: "Same room as the reason" },
  decisionChangeMind: { max: 2_000, why: "Same room as the reason" },
  alias: { max: 40, why: "Long enough for a sector name such as 'Bất động sản khu công nghiệp'" },
} as const satisfies Record<string, { max: number; why: string }>

export type LimitKey = keyof typeof MEMORY_LIMITS

const graphemes = new Intl.Segmenter("vi", { granularity: "grapheme" })

/** Ký tự theo cách người đọc đếm: emoji kèm tông da là 1, chữ "à" dạng tách rời là 1. */
export function countChars(text: string): number {
  let n = 0
  for (const _ of graphemes.segment(text.normalize("NFC"))) n++
  return n
}

/**
 * Các phần của vòng lặp mà một eval có thể tắt từng cái một, để xem phần nào thực sự đáng giữ lại.
 * Chỉ eval runner đặt các giá trị này: không config hay flag nào chạm tới chúng, nên lượt chạy của người dùng luôn có đủ tất cả.
 */
export const ABLATIONS = [
  "gate-empty",
  "gate-fragment",
  "gate-length",
  "gate-malformed",
  "gate-text-call",
  "gate-promise",
  "gate-unfetched",
  "gate-draft",
  "gate-question-echo",
  "gate-nudge-echo",
  "strip-echoes",
  "strip-markup",
  "tool-nudge",
  "todo-nudge",
  "failure-nudge",
  "operand-note",
  "skill-hints",
  "citations-prompt",
] as const

export type Ablation = (typeof ABLATIONS)[number]
export type Ablations = ReadonlySet<Ablation>

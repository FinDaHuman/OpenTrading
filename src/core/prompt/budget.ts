/**
 * Ngân sách token theo hạng model (HarnessPlan §4.4). Số đếm là ước lượng: chars / 4 là
 * thô với tiếng Việt (dấu thanh tách token kém hơn), nên các ngân sách chừa ~20% dư địa.
 */

export type Tier = "A" | "B" | "C"

/** A ≥ 200k context, B 64k–200k, C < 64k. Context không rõ → B. */
export function tierOf(contextTokens?: number): Tier {
  if (!contextTokens) return "B"
  if (contextTokens >= 200_000) return "A"
  if (contextTokens >= 64_000) return "B"
  return "C"
}

export const estimateTokens = (text: string) => Math.ceil(text.length / 4)

/** Ngân sách token theo từng lớp. `undefined` = không bao giờ cắt. 0 = bỏ hẳn ở hạng đó. */
export const BUDGETS: Record<string, Record<Tier, number | undefined>> = {
  identity: { A: undefined, B: undefined, C: undefined },
  market_clock: { A: undefined, B: undefined, C: undefined },
  investor_profile: { A: 1_400, B: 1_000, C: 600 },
  memory: { A: 1_000, B: 700, C: 300 },
  memory_policy: { A: undefined, B: undefined, C: undefined },
  // Hướng dẫn card là tất cả hoặc không gì: một hướng dẫn bị cắt sẽ dạy ra một block hỏng. Hạng C không bao giờ nhận nó (agent.ts).
  memory_cards: { A: undefined, B: undefined, C: undefined },
  // Các ràng buộc của người dùng không bao giờ bị cắt: một lượt không chứa vừa toàn bộ chúng sẽ bị giữ lại (memory/binding).
  constraints: { A: undefined, B: undefined, C: undefined },
  hook_context: { A: 2_500, B: 2_500, C: 1_000 },
  skills_always: { A: 1_800, B: 1_200, C: 600 },
  skills_sticky: { A: 2_500, B: 1_600, C: 800 },
  // Toàn bộ catalog đóng gói phải vừa hạng A với ít nhất 20% dư địa. B rút gọn
  // mô tả nhưng giữ mọi tên; C ưu tiên bản chỉ mục chỉ có tên.
  skill_catalog: { A: 2_600, B: 1_200, C: 280 },
  deferred_tools: { A: 2_000, B: 1_200, C: 600 },
  mcp_instructions: { A: 2_000, B: 1_200, C: 500 },
  tools: { A: undefined, B: undefined, C: undefined },
  citations: { A: undefined, B: undefined, C: undefined },
  // Style giờ mang theo các quy tắc ngôn ngữ người đọc (giải thích thuật ngữ ở lần dùng đầu, ưu tiên
  // tiếng Việt, không lộ chi tiết nội bộ) bên cạnh cấu trúc, nên cần nhiều chỗ hơn
  // mức cũ 400/250/0 — và bỏ nó ở hạng nhỏ nhất sẽ bỏ đúng những quy tắc
  // "viết cho người không chuyên", nên hạng C giữ một ngân sách thật thay vì 0.
  style: { A: 1000, B: 900, C: 800 },
  todos: { A: 600, B: 400, C: 300 },
}

export interface Fitted {
  text: string
  tokens: number
  truncated: boolean
  dropped: boolean
}

/** Dòng mà `fit` dùng để kết thúc một văn bản bị cắt. */
export const BUDGET_MARK = "[… the rest was cut to fit the context budget]"
/** Cùng dòng đó trước 20/11/2026 (tiếng Việt), vẫn còn trong các session đã lưu. */
export const LEGACY_BUDGET_MARK = "[… phần còn lại đã được cắt bớt để vừa ngân sách ngữ cảnh]"

/** Cắt `text` còn `budget` token (giữ phần đầu) và ghi chú điều đó, hoặc bỏ hẳn khi budget là 0. */
export function fit(text: string, budget: number | undefined): Fitted {
  const tokens = estimateTokens(text)
  if (budget === undefined || tokens <= budget) return { text, tokens, truncated: false, dropped: false }
  if (budget <= 0) return { text: "", tokens: 0, truncated: false, dropped: true }
  const note = `\n${BUDGET_MARK}`
  const cut = text.slice(0, Math.max(0, budget * 4 - note.length)).trimEnd() + note
  return { text: cut, tokens: estimateTokens(cut), truncated: true, dropped: false }
}

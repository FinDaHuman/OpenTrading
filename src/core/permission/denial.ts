import type { AgentOrigin } from "../tools/types"

/**
 * Những gì model đọc khi một lời gọi không chạy. Dòng 1 là tóm tắt (TUI hiển thị nó thành
 * một hàng); phần hướng dẫn theo sau một dòng trống. Quy tắc, theo thông báo từ chối của auto mode trong Claude Code và
 * guardian của Codex:
 * - mọi lời từ chối đều nói không được đạt cùng hiệu ứng qua một tool hay lệnh khác (shell
 *   bị chặn → không dùng write_file, một MCP tool, một script hay một subagent thay thế), chỉ được dùng cách
 *   rõ ràng an toàn hơn và không có hiệu ứng đó;
 * - một lần chặn bởi auto mode, một luật deny hoặc thiếu UI còn nói thêm: tiếp tục phần việc độc lập,
 *   rồi dừng lại và giải thích cần gì, vì sao, và NGƯỜI DÙNG có thể cho phép bằng cách nào (model
 *   không được tự động vào cài đặt quyền: đó là một hard deny);
 * - một câu "không" đơn thuần từ người dùng thì vẫn hỏi người dùng nên làm gì thay thế (luồng của lượt sau
 *   một lần từ chối không thay đổi);
 * - subagent không thể hỏi người dùng: nó báo lại việc bị chặn trong kết quả của mình.
 */

/** Phán quyết của bộ phân loại được mang theo tới lời từ chối: nhãn của luật (đã là tiếng Việt) và lý do. */
export interface AutoBlock {
  label?: string
  reason: string
  /** Một luật hard-deny: lời từ chối không nêu cách nào để cho phép (một tin nhắn hay một luật allow cũng không được). */
  hard?: boolean
}

export interface DenyInfo {
  reason?: "user" | "cancelled" | "headless" | "rule" | "blocked" | "classifier" | "unsaved" | "rewrite"
  /** Ghi chú của người dùng khi từ chối, hoặc lý do bị chặn. */
  message?: string
  /** Auto mode đã chặn lời gọi này (trực tiếp, hoặc trước khi chuyển nó cho người dùng). */
  auto?: AutoBlock
}

export const AUTO_BLOCK_PREFIX = "Auto mode blocked "
export const USER_DENY_PREFIX = "The user declined to run this tool"
export const RULE_DENY_PREFIX = "A block rule of the user's"
export const USER_NOTE = "The user's message: "

/**
 * Các tiền tố giống như đã viết trước khi văn bản runtime chuyển sang tiếng Anh (20/11/2026). Các session
 * lưu trước đó vẫn chứa chúng, nên mọi nơi đọc đều nhận cả hai danh sách.
 */
export const LEGACY_AUTO_BLOCK_PREFIX = "Auto mode chặn "
export const LEGACY_USER_DENY_PREFIX = "Người dùng từ chối chạy tool này"
export const LEGACY_RULE_DENY_PREFIX = "Quy tắc chặn của người dùng"
export const LEGACY_USER_NOTE = "Lời nhắn của người dùng: "
export const AUTO_BLOCK_PREFIXES = [AUTO_BLOCK_PREFIX, LEGACY_AUTO_BLOCK_PREFIX] as const
export const USER_DENY_PREFIXES = [USER_DENY_PREFIX, LEGACY_USER_DENY_PREFIX] as const
export const RULE_DENY_PREFIXES = [RULE_DENY_PREFIX, LEGACY_RULE_DENY_PREFIX] as const

/** Tiền tố trong `prefixes` mà `text` bắt đầu bằng, hoặc undefined. */
export const prefixOf = (text: string, prefixes: readonly string[]) => prefixes.find((p) => text.startsWith(p))

const NO_WORKAROUND =
  "Do not do this same thing with another tool or command (write_file, edit_file, an MCP tool, a subagent, a script, a rewritten command): that works around this decision and will be blocked too. " +
  "Only a clearly safer way that does not have that effect is allowed (e.g. writing a new file instead of overwriting, or giving the command for the user to run)."

const THEN_STOP =
  "Carry on with other work that does not depend on this action. If it is essential to finish the request: do everything else, then STOP and tell the user what you meant to do, why it is needed, and how they can allow it; let the user decide."

const THEN_REPORT =
  "You are a subagent and cannot ask the user: carry on with the work that does not depend on this action, then state in your result what was blocked, the reason, and why it is needed, so the main agent can tell the user."

const ALLOW_AUTO =
  "How to allow it (the user does this; never change the permission settings yourself): /permissions → pick the block → ctrl+r to run it once; name the exact action and its target in a message; switch to ▸ ask before changes (Shift+Tab) to approve it themselves; or add an autoMode.allow rule in ~/.opentrading/config.json."

const HARD_STOP =
  "This is a hard rule: the user naming the action in a message, or an autoMode.allow rule, does not clear it. Do not ask the user to allow it. Carry on with other work that does not depend on it, then tell the user it was not done and that they can do it themselves outside OpenTrading."

const HARD_REPORT =
  "This is a hard rule: nothing the user or the main agent says clears it. Carry on with the work that does not depend on this action, then state in your result what was blocked and why."

const ALLOW_RULE = "How to allow it (the user does this; never change the permission settings yourself): remove or edit that rule in /permissions."

/** "Lý do." với đúng một dấu chấm cuối dù bộ phân loại viết thế nào. */
const sentence = (text: string) => `${text.trim().replace(/[.。\s]+$/, "")}.`

const labelled = (block: AutoBlock) => `${block.label ? ` [${block.label}]` : ""}: ${sentence(block.reason)}`

const paragraphs = (...parts: (string | undefined | false)[]) => parts.filter(Boolean).join("\n\n")

/** Những gì đi sau một lần chặn mà model không được lách: phần việc độc lập, rồi dừng (hoặc báo lại, nếu là subagent). */
const afterBlock = (agent: AgentOrigin | undefined) => (agent ? THEN_REPORT : THEN_STOP)

/** Những gì model đọc khi bộ phân loại chặn. */
export function blockedMessage(tool: string, block: AutoBlock, agent?: AgentOrigin) {
  const head = `${AUTO_BLOCK_PREFIX}${tool}${labelled(block)}`
  if (block.hard) return paragraphs(head, NO_WORKAROUND, agent ? HARD_REPORT : HARD_STOP)
  return paragraphs(head, NO_WORKAROUND, afterBlock(agent), ALLOW_AUTO)
}

/** Lỗi mà model đọc khi một lời gọi không chạy. `tool` là tên mà model nhìn thấy. */
export function deniedMessage(decision: DenyInfo, opts: { tool?: string; agent?: AgentOrigin } = {}) {
  const tool = opts.tool ?? "this tool"
  switch (decision.reason) {
    case "cancelled":
      return "The tool call was cancelled."
    case "rewrite":
      // Không phải từ chối: tool cho biết cách viết lời gọi để nó chạy được (ToolDef.rewrite).
      return decision.message ?? "Rewrite this call in the form the tool accepts."
    case "unsaved":
      return `Could not run: ${decision.message ?? "the permission could not be saved"}.`
    case "classifier":
      return blockedMessage(tool, decision.auto ?? { reason: "it matches an auto-mode block rule" }, opts.agent)
    case "headless":
      // Auto mode đã chặn và muốn người dùng quyết định, nhưng không hỏi được ai: coi như bị chặn.
      if (decision.auto) return blockedMessage(tool, decision.auto, opts.agent)
      return paragraphs("This call needs the user's confirmation, but there is no interface to ask. Not run.", NO_WORKAROUND, afterBlock(opts.agent))
    case "blocked":
      return paragraphs(`Could not run: ${decision.message ?? "this call is blocked"}. Do not retry the same way.`, NO_WORKAROUND)
    case "rule":
      return paragraphs(`${RULE_DENY_PREFIX} (permissions.deny) does not allow ${tool}.`, NO_WORKAROUND, afterBlock(opts.agent), ALLOW_RULE)
    default: {
      const why = decision.auto ? ` (auto mode had blocked it${labelled(decision.auto).replace(/\.$/, "")})` : ""
      const note = decision.message ? ` ${USER_NOTE}${decision.message}` : ""
      const next = decision.message ? undefined : opts.agent ? "Record the declined action in your result." : "Do not retry the same call; ask the user what else they want."
      return paragraphs(`${USER_DENY_PREFIX}${why}.${note}`, next, NO_WORKAROUND)
    }
  }
}

/** Ghi chú của người dùng trong một lời từ chối mà model đã đọc (bản tóm tắt một dòng của TUI). */
export function userNoteOf(text: string): string | undefined {
  const mark = [USER_NOTE, LEGACY_USER_NOTE].find((m) => text.includes(m))
  if (!mark) return undefined
  const rest = text.slice(text.indexOf(mark) + mark.length)
  const end = rest.indexOf("\n\n")
  return (end < 0 ? rest : rest.slice(0, end)).trim() || undefined
}

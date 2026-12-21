import { renamedCallMatches } from "../tools/renamed"
import { loadConfig, saveConfig } from "../config"
import { isInside, isSensitiveScope } from "../fs/path-safety"
import type { AgentOrigin, ApprovalPreview, ToolDef } from "../tools/types"
import type { AutoReviewer, Review } from "./auto"
import { autoReviews, compactInput, mcpServerOf } from "./auto/transcript"
import type { AutoBlock, DenyInfo } from "./denial"
import type { PermissionMode } from "./mode"

export { cycleMode, MODE_LABEL, modeNote, type PermissionMode } from "./mode"
export { AUTO_BLOCK_PREFIX, blockedMessage, deniedMessage, RULE_DENY_PREFIX, USER_DENY_PREFIX, userNoteOf, type AutoBlock } from "./denial"

/**
 * Hỏi người dùng trước khi một tool có tác dụng phụ chạy (ghi file, tạo issue,
 * click trong trình duyệt). Quy tắc lấy từ các harness tham chiếu:
 * - Tool chỉ-đọc không bao giờ hỏi (Codex `mcp_tool_call.rs`: readOnlyHint → không có prompt).
 * - Người dùng có thể cho phép một lần, cho cả session, hoặc luôn luôn; "luôn luôn" được lưu theo
 *   danh tính server (URL hoặc lệnh), nên một server khác dùng lại tên đáng tin vẫn phải hỏi lại.
 * - Không gắn UI (script, test) → từ chối, không bao giờ âm thầm cho phép (deepseek user-approval).
 * - Lời từ chối là một lỗi tool mà model đọc (denial.ts: không bao giờ đạt cùng hiệu ứng bằng tool khác);
 *   lượt vẫn tiếp tục.
 * - Các request xếp hàng: UI hiển thị từng cái một; khi chuyển sang cái kế, các lời gọi người dùng vừa
 *   cho phép cho cả session sẽ đi qua mà không cần prompt lần hai.
 *
 * Thứ tự kiểm tra (khớp đầu tiên thắng, như trong Claude Code và hàm evaluate của opencode):
 * 0. `blockFor` — không bao giờ (đường dẫn Windows lạ, xoá gốc ổ đĩa).
 * 1. Một luật deny của người dùng (áp dụng cả cho thao tác đọc); sau đó các lời gọi không bao giờ hỏi (chỉ-đọc, không có scope theo từng lời gọi) được chạy.
 * 2. Một scope chỉ người dùng quyết (file key, đường dẫn mạng, thư mục được bảo vệ, ngoài workspace,
 *    loop guard): hỏi mỗi lần (file key có thể được cho phép cho cả session); không luật hay
 *    "luôn luôn" nào bao phủ nó.
 * 3. Một luật ask của người dùng bắt buộc hiện prompt; một lệnh shell chỉ tính toán số (`math:`)
 *    chạy ở mọi mode; một thao tác ghi trong thư mục tạm của session (`scratch:`) chạy ngoài chế độ ‖
 *    read-only; một luật allow ("luôn luôn") cho nó chạy.
 * 4. Permission mode: ▸▸▸ bypass cho chạy (không bộ phân loại, không prompt, kể cả headless);
 *    ‖ read-only hỏi các hiệu ứng file/shell cục bộ kèm lựa chọn "switch to ▸"; ▸ ask hiện prompt như trước.
 */

export interface AllowRule {
  /** Tên tool mà model nhìn thấy; cho phép wildcard `*` (`mcp__github__*`). */
  tool: string
  /** `ToolDef.permissionScope` tại thời điểm phê duyệt; phải khớp chính xác. */
  scope: string
  /** Khớp với `ToolDef.subject` (một đường dẫn, một lệnh); wildcard `*`. Không có = mọi lời gọi. */
  pattern?: string
}

/** Một luật deny hoặc ask từ config: tên tool (có wildcard) và mẫu subject tuỳ chọn. */
export interface ListRule {
  tool: string
  pattern?: string
}

/**
 * - `mode`: cho phép một lần và chuyển ‖ read-only sang ▸ ask (chỉ đề xuất trong read-only).
 */
export type Choice = "once" | "session" | "always" | "mode" | "deny"

export interface ApprovalRequest {
  id: number
  /** Tool call đang chờ câu trả lời này (transcript hiển thị "chờ bạn xác nhận"). */
  callId?: string
  tool: string
  /** Nhãn ngắn, ví dụ `github · create_issue`. */
  label: string
  description: string
  input: unknown
  annotations?: ToolDef["annotations"]
  /** Subagent đang hỏi (lời gọi của nó không phải một hàng trong transcript chính). */
  agent?: AgentOrigin
  /** Một phê duyệt theo từng lời gọi là về cái gì (`domain:example.com` với web_fetch). */
  scope?: string
  /** Các lựa chọn để đưa ra, theo thứ tự; cái cuối luôn là "deny". */
  choices: Choice[]
  /** Mode mà lời gọi được hỏi trong đó. */
  mode: PermissionMode
  effect?: ToolDef["effect"]
  /** Diff của một thao tác ghi, đích trên một dòng. */
  preview?: ApprovalPreview
  /** ▸▸ auto mode đã chuyển lời gọi này cho người dùng: vì sao (bộ phân loại không khả dụng, bị chặn 3 lần…). */
  notice?: string
}

/**
 * `reason` cho biết vì sao một lời gọi không chạy: người dùng nói không, lượt bị huỷ, không hỏi được
 * ai, một luật deny khớp, auto mode đã chặn, nó không bao giờ được chạy (`blocked`), hoặc một
 * luật "luôn luôn" không lưu được (`unsaved`), hoặc tool muốn lời gọi được viết theo cách khác
 * (`rewrite`: một lỗi tool kèm dạng cần dùng, không bao giờ đưa cho người dùng).
 */
export interface Decision extends DenyInfo {
  allow: boolean
}

interface Pending {
  request: ApprovalRequest
  key: string
  def: ToolDef
  resolve: (d: Decision) => void
  cleanup: () => void
  /** Auto mode đã chặn lời gọi này trước khi chuyển cho người dùng: một câu "không" giữ nguyên lý do. */
  auto?: AutoBlock
}

const NATIVE_SCOPE = "native"
/** Scope của loop guard (loop-guard.ts): người dùng, chứ không phải một luật, nói "tiếp tục". */
const LOOP_SCOPE = "lap-lai"

export function needsApproval(def: ToolDef, input?: unknown) {
  if (def.askFor) return def.askFor(input) !== undefined
  return !def.readOnly && def.approval !== "never"
}

/** Scope "luôn cho phép": danh tính của tool, cộng phần theo từng lời gọi (`#domain:x`) khi nó hỏi theo từng lời gọi. */
function scopeOf(def: ToolDef, input: unknown) {
  const base = def.permissionScope ?? NATIVE_SCOPE
  const part = def.askFor?.(input)
  return part ? `${base}#${part}` : base
}

function wildcard(pattern: string, value: string) {
  const re = new RegExp(`^${pattern.replace(/[.+?^${}()|[\]\\]/g, "\\$&").replace(/\*/g, ".*")}$`, process.platform === "win32" ? "is" : "s")
  return re.test(value)
}

/** Một luật deny/ask khớp với lời gọi này: tên tool, và subject khi luật có mẫu. */
function listMatches(rule: ListRule, def: ToolDef, subject: string | undefined, input?: unknown) {
  // Một luật viết cho một tool mà #278 đã gộp vào tool khác sẽ khớp với các lời gọi tool đó từng tạo (renamed.ts).
  // Chỉ luật không có mẫu: không tool cũ nào (watchlist_local_*, chart_compare,
  // chart_depth) có `subject`, nên trước đây một luật có mẫu cũng chưa bao giờ khớp chúng.
  if (!wildcard(rule.tool, def.name)) return !rule.pattern && renamedCallMatches((old) => wildcard(rule.tool, old), def.name, input)
  if (!rule.pattern) return true
  return subject !== undefined && wildcard(rule.pattern, subject)
}

/** Các scope chỉ người dùng trả lời, mỗi lần: không luật allow, "luôn luôn" hay session nào áp dụng (file key có thể được cho phép cho cả session). */
const userOnly = (scope: string | undefined) => scope === LOOP_SCOPE || isSensitiveScope(scope)
/** Trong số đó, những scope mà phê duyệt session có thể bao phủ: cùng vòng lặp, đọc lại đúng cùng file key / đường dẫn mạng. */
const sessionOk = (scope: string | undefined) => scope === LOOP_SCOPE || (!!scope && /^(secret|unc|odd):/.test(scope))

/** Các lựa chọn cho một prompt, cái cuối là "deny". */
export function choicesFor(def: ToolDef, scope: string | undefined, mode: PermissionMode): Choice[] {
  if (scope === LOOP_SCOPE) return ["once", "session", "deny"]
  if (isSensitiveScope(scope)) return sessionOk(scope) ? ["once", "session", "deny"] : ["once", "deny"]
  if (mode === "read-only" && def.effect) return ["once", "mode", "deny"]
  // Một thư mục cho session, không bao giờ "luôn luôn" cho mọi thao tác ghi file.
  if (def.effect === "file") return ["once", "session", "deny"]
  // Server là một tham số (read_mcp_resource): một phê duyệt dài hơn sẽ bao phủ mọi server.
  if (def.mcpServer) return ["once", "deny"]
  // Một lệnh nối chuỗi hoặc một trình thông dịch: tối đa là đúng lệnh này cho session.
  if (scope?.startsWith("cmd!")) return ["once", "session", "deny"]
  return ["once", "session", "always", "deny"]
}

export interface RuleStore {
  load(): Promise<AllowRule[]>
  save(rules: AllowRule[]): Promise<void>
  /** Thêm một luật vào danh sách đã lưu như nó đang có lúc ghi (không mất cập nhật); nếu không thì load + save. */
  add?(rule: AllowRule): Promise<void>
  /** Các luật deny và ask (config `permissions.deny` / `permissions.ask`); không có khi vắng mặt. */
  lists?(): Promise<{ deny: ListRule[]; ask: ListRule[] }>
}

/** Một luật "luôn cho phép" mà prompt sẽ thêm lại: cùng tool và scope, không có mẫu. */
const sameRule = (r: AllowRule, rule: { tool: string; scope?: string }) => r.tool === rule.tool && r.scope === rule.scope && !r.pattern

/** Các luật "luôn cho phép" nằm trong ~/.opentrading/config.json → permissions.allow (deny/ask nằm cạnh). */
export const configRuleStore: RuleStore = {
  async load() {
    return (await loadConfig()).permissions?.allow ?? []
  },
  async save(allow) {
    await saveConfig((config) => ({ permissions: { ...config.permissions, allow } }))
  },
  async add(rule) {
    await saveConfig((config) => {
      const allow = config.permissions?.allow ?? []
      if (allow.some((r) => sameRule(r, rule))) return {}
      return { permissions: { ...config.permissions, allow: [...allow, rule] } }
    })
  },
  async lists() {
    const p = (await loadConfig()).permissions
    return { deny: p?.deny ?? [], ask: p?.ask ?? [] }
  },
}

export class PermissionGate {
  private session = new Set<string>()
  private queue: Pending[] = []
  private listeners = new Set<(head: ApprovalRequest | undefined) => void>()
  private modeListeners = new Set<(mode: PermissionMode) => void>()
  private nextId = 1
  private current: PermissionMode = "read-only"
  /** Các luật deny/ask giữ trong bộ nhớ (refreshRules), để một luật deny cũng chặn thao tác đọc mà không phải đọc config mỗi lời gọi. */
  private lists?: { deny: ListRule[]; ask: ListRule[] }
  /** Các thư mục được cho phép "cho session này" theo nhóm phê duyệt: một thao tác ghi bên dưới một thư mục trong đó cũng được bao phủ. */
  private sessionDirs = new Map<string, string[]>()
  /** Do TUI đặt. Không có nó thì mọi request đều bị từ chối. */
  interactive = false
  /** Khởi động với --yolo: chỉ khi đó mode mới có thể thành ▸▸▸ bypass (config và resume không bao giờ đặt nó). */
  bypassAvailable = false
  /** Bộ duyệt của ▸▸ auto mode (runtime.ts); nó cũng giữ log mà bộ phân loại đọc, ở mọi mode. */
  auto?: AutoReviewer

  constructor(private rules: RuleStore = configRuleStore) {}

  /** Load lại các luật deny/ask (lúc khởi động, sau khi sửa bằng /permissions). */
  async refreshRules() {
    this.lists = (await this.rules.lists?.()) ?? { deny: [], ask: [] }
  }

  get mode(): PermissionMode {
    return this.current
  }

  /** Chuyển permission mode (Shift+Tab, lựa chọn "switch to ▸", mặc định trong config). */
  setMode(mode: PermissionMode) {
    if (mode === this.current) return
    if (mode === "bypass" && !this.bypassAvailable) return
    this.current = mode
    for (const listener of this.modeListeners) listener(mode)
  }

  onModeChange(listener: (mode: PermissionMode) => void) {
    this.modeListeners.add(listener)
    return () => this.modeListeners.delete(listener)
  }

  /** Request mà UI nên hiển thị lúc này. */
  head(): ApprovalRequest | undefined {
    return this.queue[0]?.request
  }

  /** Mọi request đang chờ, cũ nhất trước (các hàng subagent phía sau cái đầu cũng hiện "chờ xác nhận"). */
  pending(): ApprovalRequest[] {
    return this.queue.map((p) => p.request)
  }

  onChange(listener: (head: ApprovalRequest | undefined) => void) {
    this.listeners.add(listener)
    return () => this.listeners.delete(listener)
  }

  private emit() {
    const head = this.head()
    for (const listener of this.listeners) listener(head)
    this.emitPending()
  }

  private pendingListeners = new Set<(pending: ApprovalRequest[]) => void>()

  /** Mọi thay đổi của queue, không chỉ cái đầu (các hàng subagent đang chờ phía sau). */
  onPending(listener: (pending: ApprovalRequest[]) => void) {
    this.pendingListeners.add(listener)
    return () => this.pendingListeners.delete(listener)
  }

  private emitPending() {
    const pending = this.pending()
    for (const listener of this.pendingListeners) listener(pending)
  }

  /** Phê duyệt session: theo scope và tool, hoặc theo scope và nhóm (write_file + edit_file dùng chung một thư mục). */
  private keyOf(def: ToolDef, input: unknown) {
    return `${scopeOf(def, input)}|${def.approvalGroup ?? def.name}`
  }

  private async allowedAlways(def: ToolDef, input: unknown) {
    const scope = scopeOf(def, input)
    const subject = def.subject?.(input)
    return (await this.rules.load()).some(
      (r) =>
        r.scope === scope &&
        wildcard(r.tool, def.name) &&
        (!r.pattern || (subject !== undefined && wildcard(r.pattern, subject))) &&
        // ▸▸ auto: một luật wildcard viết tay (`mcp__x__*`) sẽ cho cả họ tool bỏ qua
        // bộ phân loại; chỉ các luật cho đúng một tool được tính (Claude Code cũng bỏ các luật quá rộng).
        !(this.current === "auto" && r.tool.includes("*")),
    )
  }

  /** Phê duyệt session cho lời gọi này: cùng key, hoặc (với ghi file) một thư mục phía trên đã được phê duyệt cho session. */
  private sessionCovers(def: ToolDef, input: unknown, key: string) {
    if (this.session.has(key)) return true
    const part = def.askFor?.(input)
    if (!part?.startsWith("edit:")) return false
    const dir = part.slice("edit:".length)
    return (this.sessionDirs.get(def.approvalGroup ?? def.name) ?? []).some((approved) => isInside(dir, approved))
  }

  /** ‖ read-only hỏi mọi hiệu ứng file/shell cục bộ, bất kể trước đó đã phê duyệt gì (session hay luật). */
  private approvalsApply(def: ToolDef) {
    return !def.effect || this.current !== "read-only"
  }

  /** Một lời gọi được cho phép: trong ▸▸ nó cắt đứt một chuỗi lần chặn (Claude Code reset chuỗi khi có bất kỳ lời gọi nào được cho phép). */
  private ran(): Decision {
    if (this.current === "auto") this.auto?.ranWithoutBlock()
    return { allow: true }
  }

  /** Một luật deny đã khớp: log của bộ phân loại đánh dấu lời gọi là không chạy. */
  private refused(def: ToolDef, input: unknown, agent?: AgentOrigin): Decision {
    this.auto?.log.denied(def, input, "deny_rule", undefined, agent)
    return { allow: false, reason: "rule" }
  }

  /** Quyết định xong trước khi tool chạy. Thời gian chờ ở đây không bao giờ tính vào timeout của tool. */
  async check(def: ToolDef, input: unknown, signal: AbortSignal, label = def.name, callId?: string, agent?: AgentOrigin): Promise<Decision> {
    const scope = def.askFor?.(input)
    // Góc nhìn của bộ phân loại về những gì agent đã làm, được giữ ở mọi mode (lần xem lại
    // thứ hai của loop guard trên cùng lời gọi không phải hành động mới).
    if (scope !== LOOP_SCOPE) this.auto?.log.action(def, input, agent)
    const blocked = def.blockFor?.(input)
    if (blocked) return { allow: false, reason: "blocked", message: blocked }
    const subject = def.subject?.(input)
    // Luật deny trước, lấy từ bộ nhớ: chúng chặn cả thao tác đọc (refreshRules load chúng).
    if (this.lists?.deny.some((r) => listMatches(r, def, subject, input))) return this.refused(def, input, agent)
    // Các lời gọi không bao giờ hỏi chạy ngay, như trước: không await, để các lời gọi song song giữ thứ tự.
    if (!userOnly(scope) && !needsApproval(def, input) && !(this.current === "auto" && autoReviews(def, input))) return this.ran()
    const lists = this.lists ?? (await this.rules.lists?.()) ?? { deny: [], ask: [] }
    if (!this.lists && lists.deny.some((r) => listMatches(r, def, subject, input))) return this.refused(def, input, agent)
    const key = this.keyOf(def, input)
    if (userOnly(scope)) {
      if (sessionOk(scope) && this.session.has(key)) return { allow: true }
    } else if (!lists.ask.some((r) => listMatches(r, def, subject, input))) {
      // Một lệnh shell chỉ tính toán số (tools/shell/math.ts): ở mọi mode, kể cả
      // ‖ read-only, headless và eval; không gửi request tới bộ phân loại. Luật deny và ask vẫn áp dụng.
      if (scope?.startsWith("math:")) return this.ran()
      // Một lệnh shell chỉ liệt kê một thư mục của workspace (tools/shell/read-only.ts):
      // giống nhau ở mọi mode. read_file không cần phê duyệt cho cùng các đường dẫn đó.
      if (scope?.startsWith("read:")) return this.ran()
      // ▸▸▸ bypass: không prompt và không request tới bộ phân loại (benchmark đếm từng request).
      if (this.current === "bypass") return this.ran()
      if (scope?.startsWith("scratch:") && this.approvalsApply(def)) return this.ran()
      if (this.approvalsApply(def) && (this.sessionCovers(def, input, key) || (await this.allowedAlways(def, input)))) return this.ran()
    }
    // Không có gì ở trên cho phép nó chạy. Trước khi hỏi bất kỳ ai (người dùng, hoặc bộ phân loại ▸▸ bằng một
    // request): một lời gọi mà tool sẽ chạy không cần hỏi nếu được viết theo cách của nó thì được trả lại cho model
    // kèm dạng đó. Một luật ask nghĩa là người dùng muốn thấy những lời gọi như vậy, nên khi đó không dùng cách này.
    if (!userOnly(scope) && !lists.ask.some((r) => listMatches(r, def, subject, input))) {
      const rewrite = def.rewrite?.(input)
      if (rewrite) return { allow: false, reason: "rewrite", message: rewrite }
    }
    let notice: string | undefined
    let handedOver: AutoBlock | undefined
    if (this.current === "auto" && this.auto && !userOnly(scope) && !lists.ask.some((r) => listMatches(r, def, subject, input))) {
      // Một file mới, hoặc file mà lượt chạy này tạo ra, trong workspace (bản sao trong /undo là lưới
      // an toàn), hoặc một lệnh shell chỉ đọc: không gửi request tới bộ phân loại.
      if (await def.autoSafe?.(input)) return this.ran()
      const review = await this.auto.review(def, input, agent, signal).catch((error): Review => ({ decision: "ask", why: `model duyệt lỗi: ${error instanceof Error ? error.message : String(error)}` }))
      if (signal.aborted) return { allow: false, reason: "cancelled" }
      if (review?.decision === "allow") return { allow: true }
      if (review?.decision === "block") return { allow: false, reason: "classifier", auto: { ...(review.label ? { label: review.label } : {}), reason: review.reason, ...(review.hard ? { hard: true } : {}) } }
      notice = review?.why ?? "model duyệt lỗi"
      handedOver = review?.blocked
    }
    if (!this.interactive) return { allow: false, reason: "headless", ...(handedOver ? { auto: handedOver } : {}) }
    if (signal.aborted) return { allow: false, reason: "cancelled" }
    const preview = await def.preview?.(input).catch(() => undefined)

    return new Promise<Decision>((resolve) => {
      const request: ApprovalRequest = {
        id: this.nextId++,
        callId,
        tool: def.name,
        label,
        description: def.description,
        input,
        annotations: def.annotationsFor?.(input) ?? def.annotations,
        choices: choicesFor(def, scope, this.current),
        mode: this.current,
        ...(def.effect ? { effect: def.effect } : {}),
        ...(preview ? { preview } : {}),
        ...(agent ? { agent } : {}),
        ...(scope !== undefined ? { scope } : {}),
        ...(notice ? { notice } : {}),
      }
      const onAbort = () => {
        this.queue = this.queue.filter((p) => p.request.id !== request.id)
        resolve({ allow: false, reason: "cancelled" })
        this.emit()
      }
      signal.addEventListener("abort", onAbort, { once: true })
      this.queue.push({ request, key, def, resolve, cleanup: () => signal.removeEventListener("abort", onAbort), ...(handedOver ? { auto: handedOver } : {}) })
      if (this.queue.length === 1) this.emit()
      else this.emitPending()
    })
  }

  /** Câu trả lời của người dùng cho request `id`. */
  async respond(id: number, choice: Choice, message?: string) {
    const index = this.queue.findIndex((p) => p.request.id === id)
    if (index < 0) return
    const [pending] = this.queue.splice(index, 1)
    pending!.cleanup()
    // Request đã rời queue: dù có chuyện gì bên dưới, promise của nó sẽ settle và UI được thông báo.
    try {
      // Chỉ những gì prompt đã đưa ra mới được tính ("luôn luôn" trên file key trở thành session).
      const offered = pending!.request.choices
      if (!offered.includes(choice)) choice = choice === "always" && offered.includes("session") ? "session" : "once"
      if (pending!.request.mode === "auto") this.auto?.userAnswered()
      if (choice === "deny") {
        // Ghi chú của người dùng là lời của chính họ: bộ phân loại cũng đọc nó.
        if (message?.trim()) this.auto?.log.answer(`(từ chối ${pending!.def.name}) ${message.trim()}`)
        this.auto?.log.denied(pending!.def, pending!.request.input, "user", undefined, pending!.request.agent)
        pending!.resolve({ allow: false, reason: "user", message: message?.trim() || undefined, ...(pending!.auto ? { auto: pending!.auto } : {}) })
        return
      }
      // Luật được lưu trước khi cấp bất cứ quyền gì: lưu thất bại thì không cấp gì, kể cả session.
      if (choice === "always") {
        try {
          const rule = { tool: pending!.def.name, scope: scopeOf(pending!.def, pending!.request.input) }
          if (this.rules.add) await this.rules.add(rule)
          else {
            const rules = await this.rules.load()
            if (!rules.some((r) => sameRule(r, rule))) await this.rules.save([...rules, rule])
          }
        } catch (error) {
          const why = error instanceof Error ? error.message : String(error)
          pending!.resolve({ allow: false, reason: "unsaved", message: `the "always allow" permission could not be saved (${why}); nothing was granted, the user can approve again with "chỉ lần này" or "cả phiên"` })
          return
        }
      }
      // Auto mode đã chuyển giao lời gọi này và người dùng cho nó chạy: quyết định của họ, ghi vào log của họ.
      if (pending!.request.mode === "auto" && pending!.request.notice) {
        this.auto?.log.approved(pending!.def.name, compactInput(pending!.def, pending!.request.input), pending!.request.agent, mcpServerOf(pending!.def, pending!.request.input))
      }
      if (choice === "mode") this.setMode("ask")
      if (choice === "session" || choice === "always") {
        this.session.add(pending!.key)
        const scope = pending!.request.scope
        if (scope?.startsWith("edit:")) {
          const group = pending!.def.approvalGroup ?? pending!.def.name
          this.sessionDirs.set(group, [...(this.sessionDirs.get(group) ?? []), scope.slice("edit:".length)])
        }
      }
      pending!.resolve({ allow: true })
      // Các lời gọi xếp hàng sau lời gọi này có thể vừa được cho phép.
      const still: Pending[] = []
      for (const p of this.queue) {
        if (!userOnly(p.request.scope) && this.approvalsApply(p.def) && this.sessionCovers(p.def, p.request.input, p.key)) {
          p.cleanup()
          p.resolve({ allow: true })
        } else still.push(p)
      }
      this.queue = still
    } finally {
      this.emit()
    }
  }

  /** Từ chối mọi thứ đang chờ (lượt bị huỷ, ứng dụng đang đóng). */
  denyAll() {
    for (const p of this.queue) {
      p.cleanup()
      p.resolve({ allow: false, reason: "cancelled" })
    }
    this.queue = []
    this.emit()
  }
}

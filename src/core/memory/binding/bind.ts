import { ChatSetupError } from "../../chat"
import { readProfile, type ProfileRead } from "../../profile"
import { identityLayer } from "../../prompt/assemble"
import { estimateTokens } from "../../prompt/budget"
import type { ConstraintRead, ConstraintReader, SourceFailure } from "./constraints"
import { holdMessage, renderConstraints, unreadableLine, unreadNote, type BoundSource, type TurnHold } from "./render"

/**
 * Phần ràng buộc (binding) của một lượt, chạy trước khi model được xác định, trước mọi hook và trước
 * request đầu tiên: hồ sơ nhà đầu tư (chỉ agent chính) và các ràng buộc của người dùng (mọi agent). Một nguồn
 * đọc thất bại sẽ giữ lượt lại, trừ khi người dùng đã chọn, cho lượt này, chạy mà không có nó; một nguồn
 * đọc được thì luôn được gửi. Không gì ở đây có thể cấp lựa chọn đó ngoài việc nơi gọi truyền `waive`.
 */

export type { BoundSource, TurnHold } from "./render"

/** Lựa chọn của người dùng cho một lượt: chạy mà không có các nguồn bị lỗi. Không bao giờ được lưu. */
export interface Waiver {
  profile?: boolean
  constraints?: boolean
}

/** Một lượt không được gửi. Là ChatSetupError, nên đường xử lý "thất bại trước khi gửi" của mọi nơi gọi đã lo nó. */
export class TurnHeldError extends ChatSetupError {
  override readonly name = "TurnHeldError"

  constructor(
    readonly hold: TurnHold,
    readonly role: "main" | "subagent",
  ) {
    super(holdMessage(hold, role))
  }
}

export interface Bound {
  /** Hồ sơ đã lọc (chỉ agent chính); assemble sẽ escape nó. */
  profile?: string
  /** Khối ràng buộc đã render; undefined khi không có ràng buộc nào. */
  constraints?: string
  /** Ghi chú nêu tên các nguồn bị lỗi mà người dùng đã chọn chạy không cần. */
  unread?: string
  /** Chỉ bindLenient: mỗi nguồn bị lỗi một dòng (bị bỏ khỏi request), cho /context. */
  unreadable?: string[]
}

type Role = "main" | "subagent"

interface Reads {
  profile: ProfileRead
  constraints: ConstraintRead
}

async function readBoth(role: Role, reader: ConstraintReader | undefined): Promise<Reads> {
  const [profile, constraints] = await Promise.all([
    // Sub-agent làm việc cho agent chính: nó không bao giờ nhận hồ sơ nhà đầu tư, nên không đọc hồ sơ.
    role === "main" ? readProfile() : Promise.resolve<ProfileRead>({ state: "none" }),
    reader ? reader.read(role === "main" ? "main_agent" : "subagent") : Promise.resolve<ConstraintRead>({ state: "none" }),
  ])
  return { profile, constraints }
}

function profileFailure(read: ProfileRead): SourceFailure | undefined {
  return read.state === "failed" ? { file: read.file, reason: read.reason, lasting: false, newerSchema: false } : undefined
}

function bound(reads: Reads, unread: BoundSource[]): Bound {
  const out: Bound = {}
  if (reads.profile.state === "loaded") out.profile = reads.profile.text
  if (reads.constraints.state === "loaded") {
    const block = renderConstraints(reads.constraints.lines)
    if (block) out.constraints = block
  }
  if (unread.length > 0) out.unread = unreadNote(unread)
  return out
}

/** Đọc cả hai nguồn cho một lượt; ném TurnHeldError khi một nguồn lỗi và không được miễn (waive). */
export async function bindTurn(input: { role: Role; constraints?: ConstraintReader; waive?: Waiver }): Promise<Bound> {
  const reads = await readBoth(input.role, input.constraints)
  const profile = profileFailure(reads.profile)
  const constraints = reads.constraints.state === "failed" ? reads.constraints.failure : undefined
  const waived = (input.waive?.profile || !profile) && (input.waive?.constraints || !constraints)
  // Bị giữ: thông báo và nút chạy-bất-chấp nêu tên mọi nguồn bị lỗi, nên một lựa chọn áp dụng cho cả lượt.
  if (!waived) {
    throw new TurnHeldError(
      { kind: "unreadable", ...(profile ? { profile } : {}), ...(constraints ? { constraints } : {}) },
      input.role,
    )
  }
  const unread: BoundSource[] = []
  if (profile) unread.push("profile")
  if (constraints) unread.push("constraints")
  return bound(reads, unread)
}

/**
 * Compaction và /context: không phải lượt trả lời, và compaction lúc rảnh chạy khi người dùng vắng mặt, nên
 * không ai có thể trả lời việc giữ lượt. Nguồn bị lỗi sẽ bị bỏ ra, không bao giờ giữ lượt.
 */
export async function bindLenient(input: { role: Role; constraints?: ConstraintReader }): Promise<Bound> {
  const reads = await readBoth(input.role, input.constraints)
  const out = bound(reads, [])
  const unreadable: string[] = []
  if (reads.profile.state === "failed") unreadable.push(unreadableLine("profile", reads.profile.reason))
  if (reads.constraints.state === "failed") unreadable.push(unreadableLine("constraints", reads.constraints.failure.reason))
  if (unreadable.length > 0) out.unreadable = unreadable
  return out
}

/** Những gì checkFits cần từ một đích: model và kích thước context của nó. */
export interface FitTarget {
  model: string
  provider: { models: Record<string, { limit?: { context?: number; output?: number } } | undefined> }
}

/** Chỗ dành cho câu trả lời: một model chỉ vừa đủ đọc các quy tắc mà không trả lời được thì vô dụng. */
const ANSWER_ROOM_TOKENS = 4096

/**
 * Ném TurnHeldError("too-large") khi lớp định danh của vai trò cộng toàn bộ khối ràng buộc cộng
 * chỗ để trả lời không vừa model. Chỉ khi có ít nhất một ràng buộc và biết kích thước context: thông
 * báo nói "ràng buộc của bạn không vừa", điều chỉ đúng trong trường hợp đó.
 */
export function checkFits(bound: Bound, role: Role, target: FitTarget, promptsDir?: string): void {
  if (!bound.constraints) return
  const limit = target.provider.models[target.model]?.limit
  if (!limit?.context) return
  const answer = Math.min(limit.output ?? ANSWER_ROOM_TOKENS, ANSWER_ROOM_TOKENS)
  const needed = estimateTokens(identityLayer(role, promptsDir) ?? "") + estimateTokens(bound.constraints) + answer
  if (needed >= limit.context) throw new TurnHeldError({ kind: "too-large", model: target.model }, role)
}

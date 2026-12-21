import { constraintDisk, failureOf, isPassing } from "../binding/constraints"
import { DEADLINE_MS, timedRead } from "../binding/timed-read"
import type { HistoryBlock } from "../notebook/history-blocks"
import { renderLessonBlock, renderThesisBlock } from "../notebook/render"
import type { PresenceRef, PresenceVersion } from "../store/presence"
import { openStoreReadOnly } from "../store/read-only"

/**
 * Một khối memory trong lịch sử của session có được giữ lại không, hỏi memory.db được mở chỉ để đọc, giống
 * cách bộ đọc ràng buộc làm: xem file trước (ổ đĩa bị treo thì treo ở đó, trong hạn deadline),
 * mở mà không tạo mới, đọc, đóng ngay. Nó chạy theo bất cứ cấu hình nào /config đã chọn cho memory.
 *
 * Một mask đã ghi vào file session thì không bao giờ rút lại được, nên chỉ nói "deleted" khi store chứng minh
 * được điều đó: dòng của item hoặc version vẫn còn và được đánh dấu đã xoá (xoá là xoá logic; id và số version
 * không bao giờ dùng lại). Một store hoàn toàn không có item hoặc version đó (được tạo lại rỗng trên máy
 * khác, bị reset, khôi phục từ bản sao lưu cũ hơn) không chứng minh được gì, và một khối có item và version
 * nhưng nội dung khác (store được tạo lại với cùng các số, một bản build sau định dạng một dòng
 * khác đi) cũng không chứng minh được gì: cả hai đều là "mismatch", được mask trong những gì gửi đi, không bao giờ trong file. Khối bị
 * core cắt ngắn thì không bao giờ được so sánh, và khối có nhãn có thể là văn bản đã lưu (nó bắt đầu ngay sau
 * dấu giới hạn output) thì không bao giờ là "deleted". Kết quả chỉ mang các phán quyết, không bao giờ mang văn bản đã lưu.
 */

export type BlockVerdict = "deleted" | "mismatch" | "live"

export type StoreCheck =
  | { state: "checked"; verdict: (block: HistoryBlock) => BlockVerdict }
  | { state: "missing" }
  | { state: "failed"; reason: string }

export interface RedactionCheck {
  readonly file: string
  check(blocks: readonly HistoryBlock[]): Promise<StoreCheck>
}

export interface RedactionCheckOptions {
  deadlineMs?: number
  retryWindowMs?: number
  busyTimeoutMs?: number
}

/** Điểm nối cho test (spyOn): bước xem file bất đồng bộ trước khi SQLite mở nó. */
export const redactionDisk = {
  probe: (file: string) => constraintDisk.probe(file),
}

const BUSY_TIMEOUT_MS = 100

/**
 * Các dòng mà một version không thể thay đổi nếu không trở thành version mới. "Trạng thái:", "Liên quan:" và
 * "Áp dụng cho:" đi theo subject (trạng thái của nó, version của ngành của nó, tên hiển thị của nó) nên bị bỏ ra.
 */
const FIXED: Record<HistoryBlock["kind"], readonly string[]> = {
  thesis: ["Luận điểm: ", "Sai nếu: ", "Hạn xem lại: ", "Chi tiết: "],
  lesson: ["Tiêu đề: ", "Tóm tắt: ", "Ngoại lệ: ", "Chi tiết: ", "Tag: "],
}
// Một trường nhiều dòng tiếp tục trên các dòng thụt vào hai dấu cách (escape.ts).
const CONTINUED = "  "

function fixedLines(kind: HistoryBlock["kind"], lines: readonly string[]): string[] {
  const out: string[] = []
  let keep = false
  for (const line of lines) {
    if (!line.startsWith(CONTINUED)) keep = FIXED[kind].some((p) => line.startsWith(p))
    if (keep) out.push(line)
  }
  return out
}

const DETAIL = "Chi tiết: "

/** Các dòng cố định của khối được dựng lại từ version đã lưu bằng render.ts, chính code đã viết ra chúng. */
function rebuilt(p: PresenceVersion, withDetail: boolean): string[] {
  const text =
    p.kind === "lesson"
      ? renderLessonBlock({ ...p, appliesToDisplay: [], createdAt: "" })
      : // memory_read thêm chi tiết thesis, lời nhắc thì không bao giờ: chỉ so sánh nó khi khối có nó.
        renderThesisBlock({ ...p, display: "", state: "watching", validFrom: "" }, { detail: withDetail })
  return fixedLines(p.kind, text.split("\n").slice(1))
}

const same = (a: readonly string[], b: readonly string[]) => a.length === b.length && a.every((x, i) => x === b[i])

function refOf(b: HistoryBlock): PresenceRef {
  return b.kind === "lesson"
    ? { kind: "lesson", id: b.ref as number, version: b.version }
    : { kind: "thesis", name: b.ref as string, version: b.version }
}

const sameRef = (a: PresenceRef, b: PresenceRef) =>
  a.kind === b.kind && a.version === b.version && (a.kind === "lesson" ? a.id === (b as typeof a).id : a.name === (b as typeof a).name)

function verdictOf(block: HistoryBlock, present: readonly PresenceVersion[], tombstones: readonly PresenceRef[]): BlockVerdict {
  const versions = present.filter((p) =>
    block.kind === "lesson"
      ? p.kind === "lesson" && p.id === block.ref && p.version === block.version
      : p.kind === "thesis" && p.name === block.ref && p.version === block.version,
  )
  // Một nhãn không chắc chắn (ngay sau dấu giới hạn output) có thể là văn bản đã lưu, không phải khối: không bao giờ là bằng chứng xoá.
  // Chỉ một lần xoá đã được ghi nhận mới là bằng chứng: store chưa từng có item đó có thể không phải store đã gửi nó.
  if (versions.length === 0) return block.labelSure && tombstones.some((t) => sameRef(t, refOf(block))) ? "deleted" : "mismatch"
  if (!block.complete) return "live"
  const mine = fixedLines(block.kind, block.lines)
  const withDetail = block.lines.some((l) => l.startsWith(DETAIL))
  // Tên thesis được subject khác dùng lại: chỉ cần một subject có đúng nội dung này là đủ.
  return versions.some((p) => same(mine, rebuilt(p, withDetail))) ? "live" : "mismatch"
}

const UNCHECKED: StoreCheck = Object.freeze({ state: "checked", verdict: () => "live" as const })

export function createRedactionCheck(file: string, opts: RedactionCheckOptions = {}): RedactionCheck {
  const deadlineMs = opts.deadlineMs ?? DEADLINE_MS

  async function once(blocks: readonly HistoryBlock[]): Promise<StoreCheck> {
    if ((await redactionDisk.probe(file)) === "missing") return { state: "missing" }
    const store = openStoreReadOnly(file, { busyTimeoutMs: opts.busyTimeoutMs ?? BUSY_TIMEOUT_MS })
    if (store.state === "missing") return { state: "missing" }
    // File chưa có schema thì không chứng minh được gì về thứ đã bị xoá: giữ tạm, không bao giờ mask vĩnh viễn.
    if (store.state === "empty") return { state: "failed", reason: "kho memory chưa có dữ liệu" }
    let present: PresenceVersion[]
    let tombstones: PresenceRef[]
    try {
      const refs = blocks.map(refOf)
      present = store.presence(refs)
      tombstones = store.tombstones(refs)
    } finally {
      store.close()
    }
    // Các phán quyết được quyết định ở đây, nên không gì đọc từ store tồn tại lâu hơn lần gọi này.
    const verdicts = new Map(blocks.map((b) => [b, verdictOf(b, present, tombstones)]))
    // Khối không được hỏi tới thì không bao giờ bị mask.
    return { state: "checked", verdict: (b) => verdicts.get(b) ?? "live" }
  }

  return {
    file,
    async check(blocks) {
      if (blocks.length === 0) return UNCHECKED
      try {
        return await timedRead(() => once(blocks), { passing: isPassing, deadlineMs, retryWindowMs: opts.retryWindowMs })
      } catch (error) {
        return { state: "failed", reason: failureOf(file, error, deadlineMs).reason }
      }
    },
  }
}

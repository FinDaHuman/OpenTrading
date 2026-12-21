import { classifyOutcome } from "../../src/core/loop/failures"
import { MATH_NEAR_MISS_PREFIX } from "../../src/core/tools/shell/shell"

/**
 * Kết cục của một lời gọi `shell` (issue #268 yêu cầu các số đếm này trước khi merge):
 * - "math": chạy như một lệnh chỉ có số học, không cần phê duyệt ở bất kỳ chế độ nào.
 * - "read-only": đã chạy, và lệnh chỉ liệt kê hoặc in ra state.
 * - "approved": đã chạy một lệnh khác (do một rule, một lần phê duyệt, hoặc bypass cho phép).
 * - "near-miss": bị từ chối vì là số học ở dạng grammar không nhận, kèm dạng lệnh cần dùng.
 * - "denied": cần một lần phê duyệt mà không ai có thể đưa ra, hoặc bị một rule hay classifier chặn.
 * - "error": không bao giờ được khởi chạy vì lý do khác (tham số sai, thư mục không tồn tại).
 */
export const SHELL_TOOL = "shell"

export type ShellRoute = "math" | "read-only" | "approved" | "near-miss" | "denied" | "error"

export const SHELL_ROUTES: ShellRoute[] = ["math", "read-only", "approved", "near-miss", "denied", "error"]

/** Các route mà lệnh thực sự đã chạy. */
export const RAN: ReadonlySet<ShellRoute> = new Set(["math", "read-only", "approved"])

export interface ShellCall {
  /** Phạm vi mà tool đưa cho gate (`math:…`, `read:…`, `cmd:…`). */
  scope?: string
  /** Lệnh chỉ đọc (`autoSafe` của chính tool). */
  readOnly: boolean
  /** Đã tới được `execute` của tool. */
  executed: boolean
  ok: boolean
  /** Những gì model được cho xem. */
  visible: string
}

export function shellRoute(call: ShellCall): ShellRoute {
  // Biến thể máy tính (các agent chỉ đọc, `--profile machine`) trả lời từ execute của nó, nên
  // gợi ý của nó đến dưới dạng một lời gọi đã thực thi nhưng thất bại.
  if (!call.ok && call.visible.startsWith(MATH_NEAR_MISS_PREFIX)) return "near-miss"
  // Đã tới execute nhưng chưa bao giờ khởi chạy shell: máy tính từ chối một lệnh không phải
  // số học. Một lệnh đã chạy luôn bắt đầu bằng dòng trạng thái của tool.
  if (call.executed && !call.ok && !/^\[(?:exit code|stopped after|cancelled|mã thoát|dừng vì|đã huỷ)/.test(call.visible)) return "denied"
  if (call.executed) {
    if (call.scope?.startsWith("math:")) return "math"
    return call.readOnly || call.scope?.startsWith("read:") ? "read-only" : "approved"
  }
  if (call.visible.startsWith(MATH_NEAR_MISS_PREFIX)) return "near-miss"
  return classifyOutcome(call.ok, call.visible) === "denied" ? "denied" : "error"
}

/** Thời gian chạy mà shell tool ghi ở dòng đầu tiên: `[mã thoát 0 · 0.3s · /cwd]`. */
export function shellExecMs(visible: string): number | undefined {
  const m = /^\[[^\]\n]*? · (\d+(?:\.\d+)?)s · /.exec(visible)
  return m ? Math.round(Number(m[1]) * 1000) : undefined
}

import { MAX_CONSECUTIVE, MAX_TOTAL, type AutoReviewer } from "../core/permission/auto"
import type { Notice } from "./notify"

/** Khóa của toast: các lần chặn liên tiếp gộp thành một. */
export const AUTO_BLOCK_KEY = "auto-block"

/**
 * Một toast cho mỗi lần chặn ▸▸ mới, kể cả của một subagent (các dòng của nó không nằm trong transcript chính),
 * theo "{tool} denied by auto mode · /permissions" của Claude Code. Không hiện khi lần chặn đã chạm
 * giới hạn: hộp thoại chấp thuận đã có trên màn hình. Bộ duyệt (reviewer) cũng thay đổi khi số request
 * và các lần tạm dừng do quota thay đổi, nên một lần chặn là "mới" xét theo bản ghi của nó, không theo sự kiện.
 */
export function watchAutoBlocks(auto: Pick<AutoReviewer, "recent" | "consecutive" | "total" | "onChange">, notify: (n: Notice) => void) {
  let seen = auto.recent[0]
  return auto.onChange(() => {
    const latest = auto.recent[0]
    if (!latest || latest === seen) return
    seen = latest
    if (auto.consecutive >= MAX_CONSECUTIVE || auto.total >= MAX_TOTAL) return
    notify({ key: AUTO_BLOCK_KEY, text: `${latest.tool} bị auto mode chặn · /permissions`, level: "warning", priority: "high", fold: (_, incoming) => incoming })
  })
}

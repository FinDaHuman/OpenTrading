import type { ToolDef } from "../../core/tools/types"
import { color } from "../theme"

/**
 * Nhãn tool dưới dạng các từ trong ngoặc vuông, như cách Claude Code hiển thị chú thích MCP
 * ([read-only] xanh lá, [destructive] đỏ, [open-world] mờ) — không bao giờ dùng emoji, thứ mà Windows
 * Terminal vẽ có màu và rộng hai ô.
 */
export interface Badge {
  text: string
  fg: string
}

export const BADGE = {
  readOnly: { text: "[chỉ đọc]", fg: color.tang },
  write: { text: "[ghi]", fg: color.tham },
  irreversible: { text: "[không hoàn tác]", fg: color.giam },
  openWorld: { text: "[ra ngoài]", fg: color.tx3 },
} as const satisfies Record<string, Badge>

/** Nhãn duy nhất quyết định cách một tool chạy: read-only chạy ngay, phần còn lại hỏi trước. */
export function toolBadge(t: Pick<ToolDef, "readOnly" | "annotations">): Badge {
  if (t.readOnly) return BADGE.readOnly
  return t.annotations?.destructive ? BADGE.irreversible : BADGE.write
}

/** Dấu một ô cho các dòng danh sách: ◇ read-only, ◆ hỏi trước (màu đỏ khi không thể hoàn tác). */
export function toolMark(t: Pick<ToolDef, "readOnly" | "annotations">) {
  if (t.readOnly) return { mark: "◇", fg: color.san }
  return { mark: "◆", fg: t.annotations?.destructive ? color.giam : color.tham }
}

/** Dòng chú giải dùng phía trên danh sách tool. */
export const BADGE_LEGEND = "[chỉ đọc] chạy ngay · [ghi] hỏi trước · [không hoàn tác] hỏi trước, khung đỏ"

import { escapeMemoryText } from "../notebook/escape"
import type { ConstraintLine, SourceFailure } from "./constraints"

/**
 * Mọi văn bản của phần binding lượt: khối ràng buộc (cùng byte cho agent chính và mọi
 * sub-agent, giống như notebook từng gửi), ghi chú cho model khi người dùng chạy không có một
 * nguồn, và những gì người dùng hoặc agent chính được báo khi một lượt bị giữ.
 */

export type BoundSource = "profile" | "constraints"

/** Lý do một lượt không được gửi. */
export type TurnHold =
  | { kind: "unreadable"; profile?: SourceFailure; constraints?: SourceFailure }
  | { kind: "too-large"; model: string }

export const CONSTRAINT_HEADING = "Ràng buộc của người dùng (người dùng tự ghi, luôn áp dụng):"

/**
 * Một tiêu đề, rồi mỗi mục một dòng "- [#id · bản N] text", đã escape; không có gì cả khi không có mục nào. Đây là
 * format duy nhất của khối ràng buộc và của danh sách phong cách trong notebook, để cả hai đọc giống nhau với model.
 */
export function labelledList(heading: string, items: readonly ConstraintLine[]): string[] {
  if (items.length === 0) return []
  return [heading, ...items.map((c) => escapeMemoryText(`- [#${c.id} · bản ${c.version}] `, c.text))]
}

/** Không có ràng buộc thì không có tiêu đề nào: danh sách rỗng có thể bị hiểu là "người dùng không đặt giới hạn". */
export function renderConstraints(lines: readonly ConstraintLine[]): string | undefined {
  return lines.length === 0 ? undefined : labelledList(CONSTRAINT_HEADING, lines).join("\n")
}

const has = (sources: readonly BoundSource[], s: BoundSource) => sources.includes(s)

function sourceNames(sources: readonly BoundSource[]) {
  const profile = has(sources, "profile")
  const constraints = has(sources, "constraints")
  if (profile && constraints) return { note: "Hồ sơ nhà đầu tư và ràng buộc của người dùng", label: "hồ sơ và ràng buộc" }
  if (profile) return { note: "Hồ sơ nhà đầu tư của người dùng", label: "hồ sơ" }
  return { note: "Ràng buộc của người dùng", label: "ràng buộc" }
}

/** Một câu cố định từ code (không phải nội dung prompt): model không được hiểu nguồn bị thiếu là "không có giới hạn". */
export function unreadNote(sources: readonly BoundSource[]): string {
  return (
    `${sourceNames(sources).note} không nạp được ở lượt này; người dùng đã chọn chạy tiếp. ` +
    "Không giả định người dùng không có giới hạn nào."
  )
}

export function waiveLabel(sources: readonly BoundSource[]): string {
  return `Chạy lượt này không có ${sourceNames(sources).label}`
}

/** /context: một nguồn mà lượt tiếp theo không đọc được; lượt đó sẽ bị giữ, không gửi khi thiếu nó. */
export function unreadableLine(source: BoundSource, reason: string): string {
  return `Không đọc được ${source === "profile" ? "hồ sơ nhà đầu tư" : "ràng buộc"} (${reason}); lượt sau sẽ bị hoãn.`
}

export function stillApplyLine(count: number): string {
  return `${count} ràng buộc vẫn áp dụng khi tắt Sổ ghi nhớ. Bật Sổ ghi nhớ để xem, sửa hoặc xoá.`
}

/** Lỗi kho dữ liệu kéo dài thì được chỉ cách thoát; bản thân ứng dụng không bao giờ xóa hay sửa file. */
function wayOut(failure: SourceFailure | undefined): string[] {
  if (!failure?.lasting) return []
  const move = "nếu không cần các ràng buộc trong kho này nữa, chuyển file trên ra chỗ khác."
  return [
    failure.newerSchema ? `Cách xử lý: dùng phiên bản OpenTrading mới hơn; hoặc, ${move}` : `Cách xử lý: ${move}`,
    "OpenTrading không tự xoá hay sửa file này.",
  ]
}

export function holdMessage(hold: TurnHold, role: "main" | "subagent"): string {
  if (hold.kind === "too-large") {
    return role === "main"
      ? `Chưa gửi: ràng buộc của bạn không vừa ngữ cảnh của model ${hold.model}. Chọn model khác trong /model.`
      : `Agent con không chạy: ràng buộc của người dùng không vừa ngữ cảnh của model ${hold.model}. ` +
          "Chọn model có ngữ cảnh lớn hơn cho loại agent này."
  }
  if (role === "subagent") {
    // Sub-agent không bao giờ đọc hồ sơ; kết quả của nó đi tới agent chính, không tới màn hình người dùng.
    const reason = hold.constraints?.reason ?? hold.profile?.reason ?? "lỗi không rõ"
    return `Agent con không chạy: không đọc được ràng buộc của người dùng (${reason}).`
  }
  const parts: string[] = []
  if (hold.profile) parts.push(`không đọc được hồ sơ nhà đầu tư (INVESTOR.md): ${hold.profile.reason}`)
  if (hold.constraints) {
    parts.push(`không đọc được ràng buộc trong kho memory (${hold.constraints.file}): ${hold.constraints.reason}`)
  }
  return [`Chưa gửi câu hỏi: ${parts.join("; ")}.`, ...wayOut(hold.constraints)].join("\n")
}

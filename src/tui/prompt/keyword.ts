import type { TextareaRenderable } from "@opentui/core"
import { deskKeywordRange } from "../../core/desk/keyword"
import { offsetWidth } from "./parts"

/**
 * Tô màu từ khoá `ultradesk` trong prompt (Claude Code tô sáng `ultracode`), để
 * người dùng thấy request sẽ được phép chạy một playbook. Là extmark thường, không ảo:
 * văn bản vẫn sửa được như mọi văn bản khác.
 */
export class KeywordMark {
  private typeId: number | undefined
  private last: string | undefined

  constructor(
    private input: () => TextareaRenderable | undefined,
    private styleId: () => number | undefined,
  ) {}

  /** Văn bản đã bị thay (setText có thể làm mất extmark): lần cập nhật sau sẽ vẽ lại. */
  reset() {
    this.last = undefined
  }

  update(text: string, enabled: boolean) {
    const input = this.input()
    if (!input) return
    const range = enabled ? deskKeywordRange(text) : undefined
    const key = range ? `${range.start}:${range.end}:${text.length}` : ""
    if (key === this.last) return
    this.last = key
    this.typeId ??= input.extmarks.registerType("desk-keyword")
    for (const mark of input.extmarks.getAllForTypeId(this.typeId)) input.extmarks.delete(mark.id)
    if (!range) return
    const start = offsetWidth(text.slice(0, range.start))
    input.extmarks.create({ start, end: start + offsetWidth(text.slice(range.start, range.end)), virtual: false, styleId: this.styleId(), typeId: this.typeId })
  }
}

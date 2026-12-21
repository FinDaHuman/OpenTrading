import type { Effort } from "../effort"
import type { DeskSize, Estimate } from "./types"

/** Những gì thẻ phê duyệt hiện trước một lần chạy, và cho người dùng điều chỉnh. */
export interface DeskApprovalRequest {
  id: number
  playbook: string
  description: string
  phases: string[]
  /** Một dòng mô tả các đối số, ví dụ "8 mã: FPT, MWG, … (+4)". */
  summary: string
  args: unknown
  /** Kích cỡ và effort đề xuất; người dùng có thể đổi cả hai. */
  size: DeskSize
  effort?: Effort
  /** Chi phí theo từng kích cỡ, để thẻ cập nhật khi kích cỡ thay đổi. */
  estimates: Record<DeskSize, Estimate>
  warnRequests: number
  maxRequests?: number
  /** "Provider · model" mà các desk agent sẽ dùng. */
  model: string
  /** Các mức mà model đó nhận (settings.ts deskEffortLevels); undefined = chưa biết cho tới lúc chạy. */
  levels?: Effort[]
  /** Lý do thẻ hiện ra: lần chạy chưa được chọn tham gia, hoặc playbook này chưa từng được duyệt. */
  reason: "no-opt-in" | "first-time"
}

export interface DeskDecision {
  run: boolean
  size: DeskSize
  effort?: Effort
  /** Nhãn "Chạy, không hỏi lại <playbook>". */
  remember: boolean
}

type Pending = { request: DeskApprovalRequest; resolve: (d: DeskDecision) => void; reject: (e: unknown) => void }

/** Queue các thẻ phê duyệt desk (mỗi lúc hiện một thẻ); TUI trả lời chúng. */
export class DeskApprovals {
  private queue: Pending[] = []
  private listeners = new Set<(head: DeskApprovalRequest | undefined) => void>()
  private next = 1

  ask(request: Omit<DeskApprovalRequest, "id">, signal?: AbortSignal): Promise<DeskDecision> {
    if (signal?.aborted) return Promise.reject(new DOMException("aborted", "AbortError"))
    return new Promise<DeskDecision>((resolve, reject) => {
      const pending: Pending = { request: { ...request, id: this.next++ }, resolve, reject }
      this.queue.push(pending)
      signal?.addEventListener(
        "abort",
        () => {
          const at = this.queue.indexOf(pending)
          if (at < 0) return
          this.queue.splice(at, 1)
          reject(new DOMException("aborted", "AbortError"))
          this.emit()
        },
        { once: true },
      )
      this.emit()
    })
  }

  head(): DeskApprovalRequest | undefined {
    return this.queue[0]?.request
  }

  answer(decision: DeskDecision) {
    const pending = this.queue.shift()
    if (!pending) return
    pending.resolve(decision)
    this.emit()
  }

  onChange(listener: (head: DeskApprovalRequest | undefined) => void) {
    this.listeners.add(listener)
    return () => this.listeners.delete(listener)
  }

  private emit() {
    const head = this.head()
    for (const listener of this.listeners) listener(head)
  }
}

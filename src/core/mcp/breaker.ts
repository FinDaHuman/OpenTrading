/**
 * Ngừng gọi một server cứ liên tục lỗi ở tầng kết nối. Trong lúc sự cố, model
 * lặp lại các lời gọi và chuyển sang các tool khác của cùng server, và mỗi lời gọi đều chờ hết
 * các lần retry và tốn quota. Sau {@link BREAKER_THRESHOLD} lần lỗi liên tiếp, các lời gọi bị từ chối
 * mà không được gửi đi; khi {@link BREAKER_OPEN_MS} đã trôi qua, một lời gọi được cho qua để thử server.
 *
 * Chỉ tính lỗi kết nối. Một nguồn dữ liệu bị lỗi, một tool error, một timeout hay giới hạn tần suất
 * đều đến từ một server đang hoạt động: một nguồn hỏng không được phép cắt mất các tool còn tốt của nó.
 */

export const BREAKER_THRESHOLD = 3
export const BREAKER_OPEN_MS = 60_000
export type BreakerEvent = "opened" | "refused" | "probe" | "closed" | "reconnected"

export class ServerBreaker {
  private failures = 0
  private openUntil = 0
  private probing = false
  private probeSequence = 0

  /** Định danh của lời gọi thăm dò được cho qua, được lời gọi ghi lại trước khi nó await. */
  get probeToken(): number | undefined {
    return this.probing ? this.probeSequence : undefined
  }

  constructor(
    private readonly openMs = BREAKER_OPEN_MS,
    private readonly now: () => number = Date.now,
    private readonly threshold = BREAKER_THRESHOLD,
    private readonly observe?: (event: BreakerEvent) => void,
  ) {}

  private get open() {
    return this.failures >= this.threshold
  }

  /**
   * Undefined khi lời gọi được đi; nếu không thì là số ms còn lại trước khi một lời gọi được đi. Một lời gọi được cho qua
   * trong lúc mạch mở chính là lần thử: các lời gọi khác chờ thêm trọn một chu kỳ nữa, nên một lần thử kết thúc mà không có
   * kết luận (bị hủy, bị giới hạn tần suất) chỉ làm lần thử tiếp theo bị trễ lại.
   */
  admit(): number | undefined {
    if (!this.open) return undefined
    const left = this.openUntil - this.now()
    if (left > 0) { this.observe?.("refused"); return left }
    this.openUntil = this.now() + this.openMs
    this.probing = true
    this.probeSequence++
    this.observe?.("probe")
    return undefined
  }

  /** Server đã phản hồi, bất kể phản hồi là gì. */
  success() {
    if (this.open) this.observe?.("closed")
    this.failures = 0
    this.openUntil = 0
    this.probing = false
  }

  failure(probeToken?: number) {
    this.failures++
    if (this.failures === this.threshold) this.observe?.("opened")
    if (probeToken !== undefined && probeToken === this.probeSequence) this.probing = false
    if (this.open) this.openUntil = this.now() + this.openMs
  }

  /** Một lần thăm dò kết thúc mà không có kết luận (bị hủy, hết thời gian): một lần kết nối lại có thể thử server lần nữa. */
  abandon(probeToken: number) {
    if (probeToken === this.probeSequence) this.probing = false
  }

  /** Kết nối đã trở lại: lời gọi tiếp theo thử nó mà không phải chờ hết chu kỳ. */
  reconnected() {
    if (this.open) this.observe?.("reconnected")
    if (this.probing && this.now() < this.openUntil) return
    this.probing = false
    this.openUntil = 0
  }
}

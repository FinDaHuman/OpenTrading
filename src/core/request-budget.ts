import { isChildConversation } from "./conversation"
import { guardModelRequests, onModelRequest } from "./requests"

/**
 * Giới hạn của nơi gọi cho các request model của một lượt (`ot -p --turn-requests N`, `--turn-requests N`
 * của một eval, `maxRequests` của một benchmark runner). Issue #278 R3: một benchmark đã cắt lượt chạy
 * ở request thứ 25, nên bước tóm tắt mà giới hạn số bước ép buộc không bao giờ chạy.
 *
 * Mọi request mà tiến trình gửi khi lượt đang chạy đều được tính: retry, các lần phục hồi stop-gate,
 * subagent, các lệnh gọi phụ (compaction, model phụ cho web). Giới hạn không bao giờ bị vượt: quá nó thì
 * request bị từ chối trước khi gửi (chốt chặn trong requests.ts). Khi phần còn lại chỉ đủ cho câu
 * trả lời và một lần retry, vòng lặp ép bước tóm tắt (tắt tool, SUMMARY_PROMPT).
 *
 * Giới hạn tính theo lượt: nơi gọi chạy nhiều lượt (một lần thử benchmark có các lượt memory) truyền
 * cho mỗi lượt phần còn lại của giới hạn riêng của nó.
 *
 * Subagent tiêu ngân sách của lượt (#328) nhưng không bao giờ đụng phần dự trữ: request của agent con bị từ chối khi
 * chỉ còn lại phần dự trữ (cuộc hội thoại của agent con nằm trên request, requests.ts), agent con thấy
 * góc nhìn riêng (`forChild`) đóng sớm hơn một request, nên nó kết thúc bằng phần tóm tắt, và
 * spawn_subagent từ chối tạo agent con khi phần còn lại dưới SUBAGENT_MIN_REQUESTS.
 *
 * Điều không được bảo đảm: nếu một lần retry tiêu mất phần dự trữ đó, chính phần tóm tắt có thể bị từ chối và
 * lượt kết thúc bằng lỗi thay vì câu trả lời. Mỗi tiến trình chỉ có một ngân sách tại một thời điểm: ngân sách chỉ tồn tại
 * khi nơi gọi đặt giới hạn (`ot -p --turn-requests`, một eval, một benchmark), mỗi tiến trình một lượt;
 * TUI không bao giờ tạo ngân sách. Hai lượt chạy cùng lúc dưới hai ngân sách sẽ đếm cả request của
 * nhau, nên `activeBudget()` là ngân sách được tạo gần nhất.
 */
export class RequestBudget implements TurnBudget {
  used = 0
  private readonly stopGuard: () => void
  private readonly stopCount: () => void

  constructor(readonly max: number) {
    this.stopGuard = guardModelRequests((request) => {
      if (this.used >= this.max) return `Đã dùng hết ${this.max} request được phép cho lượt này; không gửi thêm.`
      if (isChildConversation(request.conversation) && this.remaining() <= BUDGET_RESERVE)
        return `Subagent request refused: the last ${BUDGET_RESERVE} requests of this turn's budget (${this.max}) are kept for the main agent's answer.`
      return undefined
    })
    this.stopCount = onModelRequest(() => {
      this.used++
    })
    active = this
  }

  remaining() {
    return this.max - this.used
  }

  /** Bước tiếp theo phải là câu trả lời: phần còn lại đủ cho nó và một lần retry. */
  get closing() {
    return this.remaining() <= BUDGET_RESERVE
  }

  /** Phần mà một subagent còn được tiêu: ngân sách còn lại, trừ phần dự trữ của agent cha. */
  childRoom() {
    return this.remaining() - BUDGET_RESERVE
  }

  /**
   * Góc nhìn của subagent: phần còn lại của nó là của agent cha, trừ phần dự trữ, và nó đóng khi còn một request
   * ở đó, để phần tóm tắt của nó được gửi đi trước khi chốt chặn từ chối.
   */
  forChild(): TurnBudget {
    const parent = this
    return {
      max: this.max,
      remaining: () => parent.childRoom(),
      get closing() {
        return parent.childRoom() <= 1
      },
    }
  }

  dispose() {
    this.stopGuard()
    this.stopCount()
    if (active === this) active = undefined
  }
}

/** Những gì vòng lặp đọc từ một ngân sách: ngân sách riêng của lượt (RequestBudget) hoặc góc nhìn của subagent về ngân sách của agent cha. */
export interface TurnBudget {
  readonly max: number
  remaining(): number
  /** Bước tiếp theo phải là câu trả lời. */
  readonly closing: boolean
}

let active: RequestBudget | undefined

/** Ngân sách của lượt đang chạy, nếu nơi gọi đã đặt (agent.ts); subagent đọc nó. */
export const activeBudget = () => active

/** Nếu số request còn lại cho subagent ít hơn mức này: spawn_subagent từ chối (agent con sẽ kết thúc trước khi làm được gì). */
export const SUBAGENT_MIN_REQUESTS = 3

/** Số request giữ lại cho bước trả lời và một lần retry của nó. */
export const BUDGET_RESERVE = 2

/** Ngân sách nhỏ nhất nơi gọi được phép đặt. Dưới BUDGET_RESERVE + 1 thì bước đầu tiên đã là câu trả lời, tắt tool. */
export const MIN_REQUEST_BUDGET = 1

import { guardModelRequests, onModelRequest } from "../../src/core/requests"
import type { RequestLedger } from "./ledger"

/**
 * Trần cứng cho số request model mà một lần eval gửi đi, đếm ở fetch của provider
 * (requests.ts): retry, lời gọi phụ, subagents, agent desk và judge đều được tính, điều mà
 * các step event không làm được (#350). Một request vượt trần, hoặc vượt trần của sổ cái trong ngày, bị từ chối
 * trước khi rời khỏi process.
 */
export function requestCap(cap: number, ledger?: RequestLedger) {
  let sent = 0
  let refused = false
  const stopCount = onModelRequest((request) => {
    sent++
    ledger?.note(`${request.provider}/${request.model}`)
  })
  const stopGuard = guardModelRequests(() => {
    if (sent >= cap) {
      refused = true
      return `Eval request cap reached (${sent}/${cap}); the request was not sent.`
    }
    if (ledger?.exhausted) return `Daily request cap reached (${ledger.spent}/${ledger.cap}); the request was not sent.`
    return undefined
  })
  return {
    get sent() {
      return sent
    },
    get capped() {
      return sent >= cap || Boolean(ledger?.exhausted)
    },
    get refused() {
      return refused
    },
    /** Chạy `fn` và thêm số request nó thực sự đã gửi vào kết quả, thay thế mọi số ước tính. */
    async measure<T extends { requests: number }>(fn: () => Promise<T>): Promise<T> {
      const before = sent
      try {
        const result = await fn()
        return { ...result, requests: sent - before }
      } finally {
        await ledger?.flush()
      }
    },
    stop() {
      stopCount()
      stopGuard()
    },
  }
}

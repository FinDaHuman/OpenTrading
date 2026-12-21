/**
 * Mọi HTTP request gửi tới model, quan sát tại fetch của provider: retry và các lệnh gọi phụ
 * (compaction, tiêu đề, model phụ cho web, bộ duyệt auto mode) đều được tính, điều mà các sự kiện `step`
 * không làm. Sự kiện usage báo số token; còn đây là thứ mà hạn mức request theo ngày bị tiêu vào.
 */
export interface ModelRequest {
  provider: string
  model: string
  /** Cuộc hội thoại đã gửi request khi nơi gọi có đặt tên (của riêng một subagent); không đặt với cuộc hội thoại chính. */
  conversation?: string
}

type Listener = (request: ModelRequest) => void

const listeners = new Set<Listener>()

export function onModelRequest(listener: Listener) {
  listeners.add(listener)
  return () => listeners.delete(listener)
}

/** Cho biết lý do một request không được gửi, hoặc undefined. */
type Guard = (request: ModelRequest) => string | undefined

const guards = new Set<Guard>()

/**
 * Từ chối request model trước khi chúng rời tiến trình (ngân sách request của nơi gọi). Request
 * bị từ chối thì không được gửi và không được tính; SDK của provider thấy một fetch bị reject, mà lớp
 * bọc retry không retry (thông báo không có từ nào về mạng hay rate-limit).
 */
export function guardModelRequests(guard: Guard) {
  guards.add(guard)
  return () => guards.delete(guard)
}

/** Hàm fetch mà SDK của provider gửi qua. `globalThis.fetch` được đọc mỗi lần gọi, giống cách các SDK làm. */
export function countedFetch(provider: string, model: string, conversation?: string): typeof globalThis.fetch {
  const request: ModelRequest = conversation ? { provider, model, conversation } : { provider, model }
  return ((input: RequestInfo | URL, init?: RequestInit) => {
    for (const guard of guards) {
      const why = guard(request)
      if (why) return Promise.reject(Object.assign(new Error(why), { name: "RequestBudgetExceeded" }))
    }
    for (const listener of listeners) listener(request)
    return globalThis.fetch(input, init)
  }) as typeof globalThis.fetch
}

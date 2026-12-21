import type { ModelMessage } from "ai"

/**
 * Các hook vòng đời chạy trong tiến trình (tên sự kiện của Claude Code / Codex, không có shell hook).
 * Các memory provider và phần mở rộng sau này cắm vào đây thay vì sửa agent loop.
 */
export type HookEvent =
  | { type: "session-start"; sessionId: string; source: "startup" | "resume" | "clear" }
  | { type: "user-prompt"; sessionId: string; prompt: string }
  | { type: "turn-end"; sessionId: string; messages: ModelMessage[] }
  | { type: "session-end"; sessionId: string }

export interface HookResult {
  /** Chỉ cho user-prompt: từ chối lượt với lý do này; không gì được gửi tới model. */
  block?: string
  /** Chỉ cho user-prompt: ngữ cảnh bổ sung cho lượt này, gửi dưới dạng lời nhắc (có giới hạn). */
  additionalContext?: string
}

export type Hook<E extends HookEvent = HookEvent> = (event: E) => HookResult | void | Promise<HookResult | void>

/** Số ký tự tối đa của ngữ cảnh từ hook mỗi lượt (~2.500 token, như trong Codex). */
export const MAX_HOOK_CONTEXT_CHARS = 10_000
const HOOK_TIMEOUT_MS = 5_000

export interface HookOutcome {
  block?: string
  context: string[]
  errors: string[]
}

export class HookBus {
  private hooks = new Map<HookEvent["type"], Hook[]>()

  on<T extends HookEvent["type"]>(type: T, hook: Hook<Extract<HookEvent, { type: T }>>) {
    const list = this.hooks.get(type) ?? []
    list.push(hook as Hook)
    this.hooks.set(type, list)
    return () => this.hooks.set(type, (this.hooks.get(type) ?? []).filter((h) => h !== hook))
  }

  /**
   * Chạy mọi hook của sự kiện theo thứ tự đăng ký. Hook nào throw hoặc chạy lâu hơn
   * 5s sẽ được báo trong `errors` và bị bỏ qua — một phần mở rộng hỏng không bao giờ làm hỏng một lượt.
   */
  async emit(event: HookEvent): Promise<HookOutcome> {
    const outcome: HookOutcome = { context: [], errors: [] }
    for (const hook of this.hooks.get(event.type) ?? []) {
      let timer: ReturnType<typeof setTimeout> | undefined
      try {
        const result = await Promise.race([
          Promise.resolve(hook(event)),
          new Promise<never>((_, reject) => {
            timer = setTimeout(() => reject(new Error("quá 5 giây")), HOOK_TIMEOUT_MS)
          }),
        ])
        if (result?.block && !outcome.block) outcome.block = result.block
        if (result?.additionalContext?.trim()) outcome.context.push(result.additionalContext.trim())
      } catch (error) {
        outcome.errors.push(`Hook ${event.type} lỗi: ${error instanceof Error ? error.message : String(error)}`)
      } finally {
        clearTimeout(timer)
      }
    }
    const joined = outcome.context.join("\n\n")
    if (joined.length > MAX_HOOK_CONTEXT_CHARS) {
      outcome.context = [joined.slice(0, MAX_HOOK_CONTEXT_CHARS) + "\n[… cut]"]
    }
    return outcome
  }
}

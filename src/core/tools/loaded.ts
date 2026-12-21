import type { ModelMessage } from "ai"
import { compactCarry, isCompactMarker } from "../compact-marker"
import { toolErrorText } from "./errors"
import { loadedPrefixOf } from "./search"

/** Lời gọi làm cho các tool bị hoãn khác gọi được: subagent đã tạo ra có thể được nhắn tin hoặc dừng lại. */
const IMPLIES: Record<string, string[]> = { spawn_subagent: ["send_message", "stop_agent"] }

/** Các tool mà kết quả có thể thông báo những tool đã nạp ở dòng đầu tiên. */
const LOADERS = new Set(["tool_search", "load_skill"])

function firstText(output: unknown): string | undefined {
  if (!output || typeof output !== "object") return undefined
  const o = output as { type?: string; value?: unknown }
  if (o.type === "text" && typeof o.value === "string") return o.value
  if (o.type === "content" && Array.isArray(o.value)) {
    const part = o.value.find((p: { type?: string }) => p?.type === "text") as { text?: string } | undefined
    return part?.text
  }
  return undefined
}

function errorText(output: unknown): string | undefined {
  const o = output as { type?: string; value?: unknown } | undefined
  return o?.type === "error-text" && typeof o.value === "string" ? toolErrorText(o.value) : undefined
}

/**
 * Các tool bị hoãn mà cuộc hội thoại đã làm cho gọi được, theo thứ tự xuất hiện đầu tiên: các tool
 * được nêu trong dòng `Tools loaded:` (`Đã nạp tool:` trước 20/11/2026) của kết quả tool_search / load_skill, cộng mọi tool mà
 * model đã gọi. Chỉ suy ra từ lịch sử, nên session được mở lại khôi phục được nó và tập này chỉ
 * tăng lên — tool nào đã xuất hiện trong lịch sử luôn được khai báo lại.
 */
export function loadedTools(messages: readonly ModelMessage[]): string[] {
  return activationOrder(messages)
}

const textOf = (message: ModelMessage) => (typeof message.content === "string" ? message.content : JSON.stringify(message.content))

export interface ActivationOptions {
  /** Các tool trở nên gọi được khi có bất kỳ message nào nhắc tên chúng (agent.ts ON_MENTION_TOOLS). */
  onMention?: readonly string[]
  /** Các tool mà lượt này cho gọi được ngay từ đầu (desk_run của ultradesk), tính từ message `preloadAt`: message người dùng của lượt. */
  preload?: readonly string[]
  preloadAt?: number
}

/**
 * Mọi tool mà cuộc hội thoại đã làm cho gọi được, theo thứ tự lần đầu chúng trở nên gọi được: nạp và gọi
 * (loadedTools), các tool nạp sẵn của một lượt tại message người dùng của lượt đó, và các tool on-mention tại message đầu tiên
 * nhắc tên chúng. Chỉ là hàm của các message: bước hay lượt sau chỉ thêm message, nên nó chỉ
 * nối thêm vào cuối — thứ tự gửi các tool (agent.ts sendOrder), và cùng với đó là prompt cache của provider,
 * không bao giờ xê dịch.
 */
export function activationOrder(messages: readonly ModelMessage[], opts: ActivationOptions = {}): string[] {
  const seen = new Set<string>()
  const preload = () => {
    for (const name of opts.preload ?? []) seen.add(name)
  }
  messages.forEach((message, index) => {
    if (index === opts.preloadAt) preload()
    // Lịch sử đã nén bắt đầu bằng một dấu mốc liệt kê những gì phần đầu đã tóm tắt từng nạp.
    if (isCompactMarker(message)) for (const name of compactCarry(message).tools) seen.add(name)
    if (typeof message.content !== "string") readParts(message, seen)
    for (const name of opts.onMention ?? []) if (!seen.has(name) && textOf(message).includes(name)) seen.add(name)
  })
  if (opts.preloadAt !== undefined && opts.preloadAt >= messages.length) preload()
  return [...seen]
}

/** Các tool mà các phần của một message làm cho gọi được: các tool call của nó, và các tên mà kết quả của tool nạp thông báo. */
function readParts(message: ModelMessage, seen: Set<string>) {
  for (const part of message.content as { type: string; toolName?: string; output?: unknown }[]) {
    if (part.type === "tool-call" && part.toolName) {
      seen.add(part.toolName)
      for (const name of IMPLIES[part.toolName] ?? []) seen.add(name)
    }
    // Kết quả của tool nạp, hoặc lỗi của một tool bị hoãn được gọi trước khi nạp
    // (agent.ts repairCall), lỗi này sẽ nạp nó — đọc xuyên qua các tiền tố của SDK, thứ mà
    // các session lưu trước khi lỗi được làm sạch vẫn còn mang.
    const loads = part.type === "tool-result" && part.toolName && (LOADERS.has(part.toolName) || errorText(part.output) !== undefined)
    if (loads) {
      const text = firstText(part.output) ?? errorText(part.output)
      const line = text?.split("\n", 1)[0]
      const prefix = loadedPrefixOf(line)
      if (line && prefix) {
        for (const name of line.slice(prefix.length).split(",")) if (name.trim()) seen.add(name.trim())
      }
    }
  }
}

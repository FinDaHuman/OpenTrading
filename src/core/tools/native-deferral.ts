import type { ModelMessage } from "ai"
import { toolErrorText } from "./errors"
import { LOADED_PREFIX, loadedPrefixOf } from "./search"

/**
 * Hoãn tool kiểu native (Anthropic `defer_loading` + `tool_reference`), ở những model hỗ trợ.
 *
 * Trước đây nạp một tool bị hoãn là thêm nó vào danh sách tool của request. Claude cache tool trước tiên, nên mỗi lần nạp
 * lại ghi toàn bộ prompt vào cache, và phần thinking đã có trong hội thoại, gắn với danh sách tool
 * phía trên nó, bị bỏ đi từ đó (05–06/12, Claude Haiku 5.5 qua OpenRouter: 3 trên 3 prompt
 * bị hụt phần thinking của các lượt trước ngay sau một lần nạp; không lần nào như vậy khi không nạp).
 *
 * Ở đây mọi tool bị hoãn được khai báo từ request đầu tiên với `defer_loading: true` (registry.ts,
 * ToolSetOptions.native) và giữ nguyên như thế; tool_search nạp một tool bằng cách trả về một `tool_reference` tới nó, thứ mà
 * API mở rộng ngay tại chỗ. Danh sách tool không bao giờ đổi, và mọi thứ trước kết quả cũng vậy.
 *
 * Lịch sử giữ kết quả dạng văn bản (`Tools loaded: a, b` + mô tả): resume, compaction, transcript và
 * nhánh không native đọc nó. Các tham chiếu được dựng lại từ dòng đó ở mỗi request, cùng các byte
 * như nhau mỗi lần, nên tiền tố đã cache được giữ nguyên.
 */

/** Các model có API nhận `defer_loading` và `tool_reference` (bảng tool search của Anthropic). */
const SUPPORTED = /claude-(opus|sonnet)-4-[5-9]|claude-(opus|sonnet|haiku)-5|claude-(fable|mythos)/

/** Id model theo cách Anthropic đặt tên: `anthropic/claude-haiku-5.5` (OpenRouter) → `claude-haiku-5-5`. */
export const anthropicId = (model: string) => model.toLowerCase().replace(/^~?anthropic\//, "").replace(/\./g, "-")

export const supportsNativeDeferral = (model: string) => SUPPORTED.test(anthropicId(model))

/** Các tool mà kết quả thông báo các tool đã nạp ở dòng đầu tiên (tools/loaded.ts LOADERS). */
const SEARCH = "tool_search"
const SKILL = "load_skill"

type Part = { type: string; toolName?: string; output?: { type?: string; value?: unknown } }

const firstLineOf = (value: string) => {
  const end = value.indexOf("\n")
  return end < 0 ? value : value.slice(0, end)
}

function loadedNames(line: string): string[] {
  const prefix = loadedPrefixOf(line)
  return prefix ? line.slice(prefix.length).split(",").map((n) => n.trim()).filter(Boolean) : []
}

/** Một khối `tool_reference`, theo dạng Anthropic SDK nhận (một part tùy biến). */
const reference = (name: string) => ({ type: "custom", providerOptions: { anthropic: { type: "tool-reference", toolName: name } } })

/** Nội dung model đọc thay cho dòng `Tools loaded:` của một skill: khi hoãn kiểu native thì load_skill không nạp gì cả. */
export const skillToolsNote = (names: string[]) =>
  `Deferred tools this skill uses: ${names.join(", ")}. Load them with tool_search "select:${names.join(",")}" before calling them.`

/**
 * Lỗi mà một tool bị hoãn trả lời khi model gọi nó trước khi có gì nạp nó (model thấy tên trong
 * <tool_hoan>, chưa thấy schema): tool không chạy, và request biến kết quả này thành một `tool_reference` tới
 * nó, nên chính lời gọi đó nạp tool và model gọi lại khi đã biết các tham số.
 */
export const notLoadedYet = (name: string) => `${LOADED_PREFIX}${name}\nIt was not loaded, so it did not run; it is loaded now: make the same call again.`

const referenceName = (item: unknown) => {
  const anthropic = (item as { type?: string; providerOptions?: { anthropic?: { type?: string; toolName?: string } } }).providerOptions?.anthropic
  return (item as { type?: string }).type === "custom" && anthropic?.type === "tool-reference" ? anthropic.toolName : undefined
}

/** Các tool bị hoãn mà một kết quả nào đó trong hội thoại đã nạp: kết quả tool_search, hoặc lỗi chưa-được-nạp. */
export function referencedTools(messages: readonly ModelMessage[]): Set<string> {
  const names = new Set<string>()
  for (const message of messages) {
    if (message.role !== "tool") continue
    for (const part of message.content as Part[]) {
      if (part.type !== "tool-result" || !part.output) continue
      const { type, value } = part.output
      if (type === "content" && Array.isArray(value)) for (const item of value) {
        const name = referenceName(item)
        if (name) names.add(name)
      }
      const line = type === "text" && part.toolName === SEARCH && typeof value === "string" ? firstLineOf(value) : type === "error-text" ? firstLineOf(toolErrorText(value)) : undefined
      if (line) for (const name of loadedNames(line)) names.add(name)
    }
  }
  return names
}

/**
 * Các message của request, với kết quả tool_search thành các khối `tool_reference`, và dòng đã nạp của load_skill thành
 * ghi chú để nạp chúng: một tool_result chứa tham chiếu thì không được chứa gì khác (API trả 400 "Tool
 * definitions/code execution functions cannot be mixed with other content", 06/12). `deferred`: các tool
 * khai báo với `defer_loading`; các tên ngoài tập này không được tham chiếu (model đã có chúng). Chỉ sao chép
 * ở chỗ có thay đổi; kết quả đã được chuyển đổi (content output) thì để nguyên.
 */
export function nativeToolResults(messages: readonly ModelMessage[], deferred: ReadonlySet<string>): ModelMessage[] {
  return messages.map((message) => {
    if (message.role !== "tool") return message
    let changed = false
    const content = message.content.map((part) => {
      const p = part as Part
      // Lỗi chưa-được-nạp (của tool bất kỳ, hoặc lỗi sửa lời gọi của session cũ): các tool nó nêu tên được tham chiếu.
      if (p.type === "tool-result" && p.output?.type === "error-text") {
        const names = loadedNames(firstLineOf(toolErrorText(p.output.value))).filter((n) => deferred.has(n))
        if (names.length === 0) return part
        changed = true
        return { ...part, output: { type: "content", value: names.map(reference) } } as typeof part
      }
      if (p.type !== "tool-result" || (p.toolName !== SEARCH && p.toolName !== SKILL) || p.output?.type !== "text" || typeof p.output.value !== "string") return part
      const text = p.output.value
      const names = loadedNames(firstLineOf(text)).filter((n) => deferred.has(n))
      if (p.toolName === SEARCH) {
        if (names.length === 0) return part
        changed = true
        return {
          ...part,
          output: { type: "content", value: names.map(reference) },
        } as typeof part
      }
      if (!loadedPrefixOf(firstLineOf(text))) return part
      changed = true
      const rest = text.indexOf("\n") < 0 ? "" : text.slice(text.indexOf("\n") + 1)
      const value = names.length > 0 ? `${skillToolsNote(names)}\n${rest}` : rest
      return { ...part, output: { type: "text", value } } as typeof part
    })
    return changed ? ({ ...message, content } as ModelMessage) : message
  })
}

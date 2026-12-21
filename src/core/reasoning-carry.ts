import type { ModelMessage } from "ai"

/**
 * Phần thinking của Claude được SDK Chat Completions của OpenRouter lưu lại, gửi lại qua Anthropic SDK.
 *
 * Cho đến 0.6.0, Claude trên OpenRouter đi qua Chat Completions: một phần reasoning được lưu cùng
 * `providerOptions.openrouter.reasoning_details` (`reasoning.text` + `signature`, hoặc `reasoning.encrypted` +
 * `data`). Anthropic SDK đọc `providerOptions.anthropic.signature` / `redactedData` và bỏ một phần
 * không có chúng, nên một session được tiếp tục trên Messages API của OpenRouter sẽ mất mọi block thinking trước đó.
 * Ở đây signature được chép sang, ở mọi request, cùng các byte đó mỗi lần (phần tiền tố đã cache được giữ).
 */
type Detail = { type?: string; signature?: string; data?: string; format?: string }
type Part = { type: string; providerOptions?: Record<string, Record<string, unknown> | undefined> }

function anthropicOptions(details: Detail[] | undefined): Record<string, string> | undefined {
  const text = details?.find((d) => d.type === "reasoning.text" && typeof d.signature === "string" && d.signature)
  if (text) return { signature: text.signature! }
  const encrypted = details?.find((d) => d.type === "reasoning.encrypted" && typeof d.data === "string" && d.data)
  return encrypted ? { redactedData: encrypted.data! } : undefined
}

export function carryReasoningSignatures(messages: readonly ModelMessage[]): ModelMessage[] {
  return messages.map((message) => {
    if (message.role !== "assistant" || typeof message.content === "string") return message
    const level = (message.providerOptions?.openrouter as { reasoning_details?: Detail[] } | undefined)?.reasoning_details
    let changed = false
    const content = message.content.map((part) => {
      const p = part as Part
      if (p.type !== "reasoning" || p.providerOptions?.anthropic?.signature || p.providerOptions?.anthropic?.redactedData) return part
      const own = (p.providerOptions?.openrouter as { reasoning_details?: Detail[] } | undefined)?.reasoning_details
      const anthropic = anthropicOptions(own) ?? anthropicOptions(level)
      if (!anthropic) return part
      changed = true
      return { ...part, providerOptions: { ...p.providerOptions, anthropic: { ...p.providerOptions?.anthropic, ...anthropic } } } as typeof part
    })
    return changed ? ({ ...message, content } as ModelMessage) : message
  })
}

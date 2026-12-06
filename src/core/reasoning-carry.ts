import type { ModelMessage } from "ai"

/**
 * Claude's thinking saved by OpenRouter's Chat Completions SDK, sent again through the Anthropic SDK.
 *
 * Until 0.6.0, Claude on OpenRouter went through Chat Completions: a reasoning part was stored with
 * `providerOptions.openrouter.reasoning_details` (`reasoning.text` + `signature`, or `reasoning.encrypted` +
 * `data`). The Anthropic SDK reads `providerOptions.anthropic.signature` / `redactedData` and drops a part
 * without them, so a session resumed on OpenRouter's Messages API would lose every earlier thinking block.
 * Here the signature is copied over, on every request, the same bytes each time (the cached prefix holds).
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

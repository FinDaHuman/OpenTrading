import type { ToolImage, ToolResult } from "../tools/types"
import { McpModelError, modelErrorText } from "./errors"

interface ContentBlock {
  type: string
  text?: string
  data?: string
  mimeType?: string
  resource?: { uri?: string; text?: string; blob?: string; mimeType?: string }
  uri?: string
  name?: string
}

export interface CallToolResultLike {
  content?: ContentBlock[]
  structuredContent?: unknown
  isError?: boolean
}

const IMAGE_TYPES = /^image\/(png|jpe?g|gif|webp)$/i

/** Một khối nội dung MCP → văn bản cho model, hoặc một ảnh mà model có thể xem được. */
export function blockToParts(block: ContentBlock): { text?: string; image?: ToolImage } {
  switch (block.type) {
    case "text":
      return { text: block.text ?? "" }
    case "image":
      if (block.data && block.mimeType && IMAGE_TYPES.test(block.mimeType)) return { image: { data: block.data, mediaType: block.mimeType } }
      return { text: `[image: ${block.mimeType ?? "unknown format"} — format not supported]` }
    case "audio":
      return { text: `[audio: ${block.mimeType ?? "unknown format"} — not supported]` }
    case "resource": {
      const r = block.resource
      if (r?.text !== undefined) return { text: r.text }
      if (r?.blob && r.mimeType && IMAGE_TYPES.test(r.mimeType)) return { image: { data: r.blob, mediaType: r.mimeType } }
      return { text: `[resource: ${r?.uri ?? "unknown"}${r?.mimeType ? ` (${r.mimeType})` : ""}]` }
    }
    case "resource_link":
      return { text: `[resource link: ${block.name ?? ""} ${block.uri ?? ""}]`.replace(/\s+\]/, "]") }
    default:
      return { text: `[content of type ${block.type} not supported]` }
  }
}

/**
 * Làm phẳng một tool result MCP thành thứ model đọc: văn bản, cùng ảnh cho các model
 * xem được ảnh. `isError` trở thành một lỗi được throw (AI SDK biến nó thành tool-error),
 * bị cắt còn một dòng ngắn nhưng giữ lại các mã của nó (#326).
 * Trả về một chuỗi thường khi không có ảnh, để các nơi gọi chỉ dùng văn bản vẫn đơn giản.
 */
export function resultToOutput(result: CallToolResultLike): string | ToolResult {
  const parts: string[] = []
  const images: ToolImage[] = []
  for (const block of result.content ?? []) {
    const { text, image } = blockToParts(block)
    if (text) parts.push(text)
    if (image) images.push(image)
  }
  if (parts.length === 0 && images.length === 0 && result.structuredContent !== undefined) parts.push(JSON.stringify(result.structuredContent, null, 2))
  const text = parts.join("\n\n")
  if (result.isError) throw new McpModelError(text.trim() ? modelErrorText(text) : "The MCP tool reported an error without a message.")
  if (images.length > 0) return { output: text || `(the tool returned ${images.length} images)`, images }
  return text || "(the tool returned no content)"
}

/** Dạng chỉ có văn bản của một kết quả (tests, log). */
export function resultToText(result: CallToolResultLike): string {
  const out = resultToOutput(result)
  return typeof out === "string" ? out : out.output
}

import type { ModelMessage } from "ai"

/**
 * Lỗi tool theo cách model và người dùng đọc chúng. AI SDK tạo chúng bằng
 * `Error.toString()`, nên chúng đến cả hai dưới dạng "AI_ToolCallRepairError: Error repairing tool
 * call: Error: …" và "AI_InvalidToolInputError: … Value: {the whole input} … [zod JSON]".
 * Giống Claude Code và opencode, chỉ giữ những gì giúp ích cho lời gọi
 * tiếp theo: mỗi tham số sai một dòng, không bao giờ lặp lại input.
 */

/** Cùng giới hạn như một lỗi tool bị throw (wrap.ts MAX_ERROR_CHARS). */
const MAX_CHARS = 2000

const PREFIX = /^(?:AI_\w+Error: |Error repairing tool call: |\w*Error: )/

interface Issue {
  code?: string
  path?: (string | number)[]
  message?: string
  origin?: string
  minimum?: number | string
  maximum?: number | string
  inclusive?: boolean
  expected?: string
  values?: unknown[]
  keys?: string[]
}

const TYPES: Record<string, string> = {
  string: "a string",
  number: "a number",
  int: "an integer",
  boolean: "true/false",
  array: "an array",
  object: "object",
}

function where(path: Issue["path"]) {
  if (!path || path.length === 0) return ""
  return path.map((p, i) => (typeof p === "number" ? `[${p}]` : i === 0 ? p : `.${p}`)).join("")
}

function describeIssue(issue: Issue): string {
  const field = where(issue.path)
  const at = field ? `${field}: ` : ""
  switch (issue.code) {
    case "too_small":
    case "too_big": {
      const small = issue.code === "too_small"
      const bound = small ? issue.minimum : issue.maximum
      if (issue.origin === "array") return `${at}needs ${small ? "at least" : "at most"} ${bound} items`
      if (issue.origin === "string") return `${at}needs ${small ? "at least" : "at most"} ${bound} characters`
      return `${at}must be ${small ? (issue.inclusive === false ? ">" : "≥") : issue.inclusive === false ? "<" : "≤"} ${bound}`
    }
    case "invalid_type":
      if (/received undefined/.test(issue.message ?? "")) return `${at}missing (required)`
      return `${at}must be ${TYPES[issue.expected ?? ""] ?? issue.expected ?? "another type"}`
    case "invalid_value":
      return `${at}must be one of: ${(issue.values ?? []).map((v) => JSON.stringify(v)).join(", ")}`
    case "unrecognized_keys":
      return `${at}no such parameter ${(issue.keys ?? []).join(", ")}`
    default:
      return `${at}${issue.message ?? "invalid"}`
  }
}

/** Các issue của zod mà SDK in ra sau "Error message: ", nếu parse được. */
function issuesOf(text: string): Issue[] | undefined {
  const at = text.lastIndexOf("Error message: ")
  if (at < 0) return undefined
  try {
    const parsed = JSON.parse(text.slice(at + "Error message: ".length))
    return Array.isArray(parsed) && parsed.every((i) => i && typeof i === "object") ? (parsed as Issue[]) : undefined
  } catch {
    return undefined
  }
}

function invalidInput(tool: string, rest: string): string {
  const issues = issuesOf(rest)
  if (issues && issues.length > 0) {
    return [`Invalid arguments for ${tool}:`, ...issues.slice(0, 10).map((i) => `- ${describeIssue(i)}`), "Fix the arguments and call again."].join("\n")
  }
  if (/JSON/i.test(rest)) return `The arguments of ${tool} are not valid JSON. Fix the arguments and call again.`
  return `Invalid arguments for ${tool}: ${stripPrefixes(rest).slice(0, 300)}`
}

function stripPrefixes(text: string) {
  let out = text.trim()
  for (let m = PREFIX.exec(out); m; m = PREFIX.exec(out)) out = out.slice(m[0].length)
  return out
}

/** Một lỗi tool (một Error hoặc chuỗi của SDK) thành một message gọn gàng. */
export function toolErrorText(error: unknown): string {
  const raw = typeof error === "string" ? error : error instanceof Error ? error.message : String(error)
  const text = stripPrefixes(raw)
  const invalid = /^Invalid input for tool ([^:\s]+): ([\s\S]*)$/.exec(text)
  if (invalid) return invalidInput(invalid[1]!, invalid[2]!).slice(0, MAX_CHARS)
  const missing = /^Model tried to call unavailable tool '([^']+)'/.exec(text)
  if (missing) return `No tool "${missing[1]}".`
  return text.slice(0, MAX_CHARS)
}

/**
 * Cùng các message đó nhưng mọi tool result `error-text` đã được làm sạch, để model không bao giờ đọc
 * chuỗi thô của SDK (ở các bước sau, và trong lịch sử đã lưu cho các lượt sau). Các message
 * không thay đổi được trả về nguyên như cũ.
 */
export function cleanToolErrors(messages: ModelMessage[]): ModelMessage[] {
  let changed = false
  const out = messages.map((message) => {
    if (message.role !== "tool" || !Array.isArray(message.content)) return message
    let touched = false
    const content = message.content.map((part) => {
      if (part.type !== "tool-result" || part.output.type !== "error-text") return part
      const value = toolErrorText(part.output.value)
      if (value === part.output.value) return part
      touched = true
      return { ...part, output: { ...part.output, value } }
    })
    if (!touched) return message
    changed = true
    return { ...message, content } as ModelMessage
  })
  return changed ? out : messages
}

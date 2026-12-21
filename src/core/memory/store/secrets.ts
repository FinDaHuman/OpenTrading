/**
 * Các dạng bí mật mà store từ chối lưu: chỉ những dạng có độ tin cậy cao (một tiền tố cố định cộng một
 * phần đuôi dài), để ghi chú thông thường không bao giờ bị chặn. Cố ý không kiểm tra số và giá ở đây;
 * một pattern không thể phân biệt mục tiêu riêng của người dùng với dữ liệu thị trường.
 * Mỗi pattern không được bắt đầu ở giữa một từ ("task-…", "risk-…").
 */
const START = String.raw`(?<![A-Za-z0-9_-])`

const PATTERNS: readonly RegExp[] = [
  String.raw`sk-ant-[A-Za-z0-9_-]{20,}`, // Anthropic
  String.raw`sk-(?:proj-|or-v1-)?[A-Za-z0-9_-]{20,}`, // OpenAI, OpenRouter
  String.raw`gsk_[A-Za-z0-9]{20,}`, // Groq
  String.raw`AIza[0-9A-Za-z_-]{35}`, // Google
  String.raw`xai-[A-Za-z0-9]{20,}`, // xAI
  String.raw`nvapi-[A-Za-z0-9_-]{20,}`, // NVIDIA
  String.raw`tvly-[A-Za-z0-9_-]{20,}`, // Tavily
  String.raw`gh[pousr]_[A-Za-z0-9]{36,}`, // Token GitHub kiểu cổ điển
  String.raw`github_pat_[A-Za-z0-9_]{22,}`, // Token GitHub fine-grained (GitHub MCP server yêu cầu một token như vậy)
  String.raw`AKIA[0-9A-Z]{16}(?![0-9A-Z])`, // ID access key của AWS
].map((p) => new RegExp(START + p))

const PRIVATE_KEY = /-----BEGIN [A-Z ]*PRIVATE KEY-----/

export function looksLikeSecret(text: string): boolean {
  return PRIVATE_KEY.test(text) || PATTERNS.some((p) => p.test(text))
}

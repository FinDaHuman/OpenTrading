import { generateText } from "ai"
import { resolveTarget, type Target } from "../chat"
import { sideRequest } from "../effort"
import { promptFile } from "../prompt/assemble"
import { languageModel } from "../providers"
import { webTarget } from "../tools/web/side-model"

/**
 * Bộ sinh tiêu đề session (mẫu của Claude Code): một request nhỏ sau
 * lượt đầu tiên, tiêu đề dạng cụm danh từ, chống injection (các chỉ dẫn bên trong
 * cuộc hội thoại chỉ được mô tả, không bao giờ được làm theo). Khi thất bại thì giữ
 * tiêu đề fallback 60 ký tự từ session store.
 */
export function titlePrompt(): string {
  return (
    promptFile("title") ??
    "Write a short Vietnamese title for the conversation below. Return one line only, no explanation."
  )
}

/** Bỏ dấu ngoặc kép/dấu câu/khoảng trắng để còn một dòng tiêu đề ≤50 ký tự. */
export function cleanTitle(text: string): string {
  return text
    .replace(/["'“”‘’.!?…\n]/g, " ")
    .replace(/\s+/g, " ")
    .trim()
    .slice(0, 50)
}

export async function generateTitleText(target: Target, firstText: string): Promise<string | undefined> {
  const input = firstText.replace(/\s+/g, " ").trim().slice(0, 500)
  if (!input) return undefined
  try {
    const result = await generateText({
      model: languageModel(target.provider, target.model, target.apiKey, { routing: target.routing }),
      system: titlePrompt(),
      messages: [{ role: "user", content: input }],
      // 256 cho vài từ của tiêu đề (Gemini 2.5/3 tính phần suy nghĩ là output; 30 thì trả về
      // rỗng), cộng với mức reasoning thấp nhất và chỗ cho nó trên model có reasoning: reasoning của một
      // model miễn phí trên OpenRouter đã chiếm hết 256 vào 30/10 (effort.ts sideRequest).
      ...sideRequest(target, 256),
      // Một request phụ: thất bại thì giữ tiêu đề fallback, không bao giờ tiêu thêm hạn mức.
      maxRetries: 0,
    })
    return cleanTitle(result.text) || undefined
  } catch {
    return undefined
  }
}

/**
 * Sinh tiêu đề bằng model phụ (`webModel`, model rẻ mà người dùng chọn cho các lệnh gọi
 * phụ; Claude Code dùng Haiku, opencode dùng small_model của nó), nếu không thì dùng model của session; không bao giờ throw.
 */
export async function generateTitle(firstText: string): Promise<string | undefined> {
  try {
    const target = (await webTarget()) ?? (await resolveTarget())
    return await generateTitleText(target, firstText)
  } catch {
    return undefined
  }
}

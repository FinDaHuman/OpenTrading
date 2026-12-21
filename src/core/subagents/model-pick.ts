import { connectedProviders } from "../auth"
import type { Catalog } from "../catalog"
import { loadCatalog } from "../catalog"
import { resolveTarget, type Target } from "../chat"
import { chatModels, isSupported } from "../providers"

/** Giá trị config yêu cầu harness chọn một model subagent nhỏ, rẻ. */
export const AUTO_MODEL = "auto"

/** Một subagent mang ngữ cảnh nghiên cứu thật: model lite dưới mức này không đáng dùng. */
const MIN_CONTEXT = 64_000

/**
 * Các model lite ưu tiên, theo thứ tự: provider, rồi các mẫu được thử lần lượt trên các
 * model hỗ trợ tool của provider đó. Mẫu đầu tiên có kết quả khớp sẽ thắng; trong các kết quả
 * khớp của nó, bản phát hành mới nhất thắng. Sửa dữ liệu này để đổi chính sách (tài liệu trong
 * docs/subagents.md phản ánh nó).
 */
export const LITE_SHORTLIST: ReadonlyArray<readonly [string, ...RegExp[]]> = [
  ["google", /^gemini-3\.5-flash-lite$/, /^gemini-3\.1-flash-lite$/, /flash-lite$/],
  ["opencode-go", /^claude-haiku-5-5$/, /^glm-5\.3-flash$/, /flash$/],
  ["alibaba", /^qwen3\.7-flash$/, /^qwen-flash$/, /flash$/],
  ["anthropic", /^claude-haiku-5-5$/, /haiku/],
  ["openai", /^gpt-5\.4-mini$/, /^gpt-.*-mini$/],
  ["groq", /^llama-3\.1-8b-instant$/, /^qwen\//],
  ["openrouter", /^anthropic\/claude-haiku-5\.5$/, /haiku/, /gemini-3\.5-flash-lite$/],
  ["nvidia", /^deepseek-ai\/deepseek-v4\.1-flash$/, /flash$/],
  ["ollama-cloud", /^deepseek-v4-flash$/, /flash$/],
]

/**
 * Kết quả khớp đầu tiên của danh sách rút gọn trong các provider đã kết nối (tất định), hoặc undefined khi
 * không có gì phù hợp. `restrictTo` giới hạn việc tìm kiếm trong một provider.
 */
export function pickAutoModel(catalog: Catalog, connected: readonly string[], restrictTo?: string): { provider: string; model: string } | undefined {
  for (const [providerId, ...patterns] of LITE_SHORTLIST) {
    if (restrictTo && providerId !== restrictTo) continue
    if (!connected.includes(providerId)) continue
    const provider = catalog[providerId]
    if (!provider || !isSupported(provider)) continue
    for (const pattern of patterns) {
      // chatModels sắp xếp theo tên, nên "Haiku 4.5" đứng trước "Haiku 5.5": sắp lại để mới nhất đứng trước.
      const match = chatModels(provider)
        .filter((m) => pattern.test(m.id) && (m.limit?.context ?? 0) >= MIN_CONTEXT)
        .sort((a, b) => (b.release_date ?? "").localeCompare(a.release_date ?? ""))[0]
      if (match) return { provider: providerId, model: match.id }
    }
  }
  return undefined
}

/** Đích tự động cho subagent (đã resolve key), hoặc undefined khi không có ứng viên nào được kết nối. */
export async function autoTarget(restrictTo?: string): Promise<Target | undefined> {
  const [catalog, connected] = await Promise.all([loadCatalog(), connectedProviders()])
  const picked = pickAutoModel(catalog, connected, restrictTo)
  return picked ? resolveTarget(picked) : undefined
}

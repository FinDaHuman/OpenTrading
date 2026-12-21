import { estimateTokens } from "../prompt/budget"
import { matchToolPattern } from "../tools/patterns"
import type { Skill } from "./schema"

const MAX_ENTRY_CHARS = 250

/** Các skill mà model có thể thấy: mọi mục `requires_tools` đều khớp với một tool nào đó (xem matchToolPattern). */
export function availableSkills(skills: Skill[], tools: ReadonlySet<string>) {
  return skills.filter((s) => (s.requires_tools ?? []).every((t) => tools.has(t) || matchToolPattern(t, tools).length > 0))
}

function entry(skill: Skill, withDescription: boolean) {
  if (!withDescription) return `- ${skill.name}`
  const text = skill.when_to_use ? `${skill.description} Use when: ${skill.when_to_use}` : skill.description
  const oneLine = text.replace(/\s+/g, " ").trim()
  return `- ${skill.name}: ${oneLine.length > MAX_ENTRY_CHARS ? oneLine.slice(0, MAX_ENTRY_CHARS - 1) + "…" : oneLine}`
}

/**
 * Danh mục các skill mà model có thể gọi (`activation: auto`) trong giới hạn ngân sách token.
 * Vượt ngân sách: rút ngắn mô tả đều nhau, rồi fallback về chỉ còn tên.
 */
export function renderCatalog(skills: Skill[], budgetTokens: number): { text: string; truncated: boolean } | undefined {
  const auto = skills.filter((s) => s.activation === "auto")
  if (auto.length === 0 || budgetTokens <= 0) return undefined
  const header =
    "The skills below are in-depth analysis guides. Load with load_skill only the skill the question is about (two only when it clearly asks for both), then follow it; a skill that only touches a side topic of the question is not needed. Never guess a skill's content before loading it."
  const full = [header, ...auto.map((s) => entry(s, true))].join("\n")
  if (estimateTokens(full) <= budgetTokens) return { text: full, truncated: false }

  // Thu gọn mọi mô tả về một độ dài chung vừa đủ.
  const fixed = estimateTokens(header) + auto.length * 4
  const perEntry = Math.floor(((budgetTokens - fixed) * 4) / auto.length)
  if (perEntry >= 40) {
    const lines = auto.map((s) => {
      const line = entry(s, true)
      return line.length > perEntry ? line.slice(0, perEntry - 1) + "…" : line
    })
    return { text: [header, ...lines].join("\n"), truncated: true }
  }
  return { text: [header, ...auto.map((s) => entry(s, false))].join("\n"), truncated: true }
}

/** Chuyển chữ thường, bỏ dấu tiếng Việt (kể cả đ) để "phan bien" khớp với "phản biện". */
export function fold(text: string) {
  return text.normalize("NFD").replace(/\p{M}/gu, "").replace(/đ/g, "d").replace(/Đ/g, "D").toLowerCase()
}

/** Chuẩn hóa nguyên từ dùng chung cho việc khớp từ khóa dương và từ khóa âm. */
const keywordText = (text: string) => ` ${fold(text).replace(/[^\p{L}\p{N}+]+/gu, " ").trim()} `
const hasKeyword = (text: string, keywords: string[]) => keywords.some((keyword) => {
  const key = keywordText(keyword).trim()
  return key.length > 0 && text.includes(` ${key} `)
})
const excluded = (text: string, skill: Skill) => hasKeyword(text, skill.triggers?.exclude_keywords ?? [])

/** Tầng định tuyến trước 1: các skill có từ khóa kích hoạt xuất hiện trong message của người dùng. */
export function matchTriggers(input: string, skills: Skill[]): Skill[] {
  const text = keywordText(input)
  return skills.filter((s) => s.activation !== "manual" && !excluded(text, s) && hasKeyword(text, s.triggers?.keywords ?? []))
}

/** Các hư từ tiếng Việt (đã bỏ dấu) không nói lên được skill nào phù hợp. */
const STOP_WORDS = new Set(
  "toi ban giup nhe vay khong co la cua va voi the nao gi cho duoc dang nay hay thi mot nhung cac de trong ra sao lai nhu khi neu se da con rat nhieu it hon nhat ve tu den o minh xem lam di oi a u nhi roi luon chi moi cai bao".split(
    " ",
  ),
)
const terms = (text: string) =>
  fold(text)
    .split(/[^a-z0-9]+/)
    .filter((w) => w.length >= 2 && !STOP_WORDS.has(w))
const pairs = (words: string[]) => words.slice(1).map((w, i) => `${words[i]} ${w}`)

/** Định tuyến mềm chỉ trả lời khi skill tốt nhất đạt được điểm này… */
const SOFT_MIN_SCORE = 8
/** …và hơn skill đứng thứ hai theo hệ số này; nếu không thì message là mơ hồ. */
const SOFT_MARGIN = 1.5

function skillIndex(skills: Skill[]) {
  const docs = skills.map((skill) => {
    // Chỉ tên, description, when_to_use và keywords: phần thân làm việc định tuyến tệ hơn trong eval.
    const fields = [skill.name.replace(/-/g, " "), skill.match_text ?? skill.description, skill.when_to_use ?? "", ...(skill.triggers?.keywords ?? [])]
    return { skill, words: new Set(fields.flatMap(terms)), pairs: new Set(fields.flatMap((f) => pairs(terms(f)))) }
  })
  const df = { words: new Map<string, number>(), pairs: new Map<string, number>() }
  for (const d of docs) {
    for (const w of d.words) df.words.set(w, (df.words.get(w) ?? 0) + 1)
    for (const p of d.pairs) df.pairs.set(p, (df.pairs.get(p) ?? 0) + 1)
  }
  const idf = (term: string, kind: "words" | "pairs") => Math.log((docs.length + 1) / ((df[kind].get(term) ?? 0) + 0.5))
  return { docs, idf }
}

/**
 * Tầng định tuyến trước 2: skill duy nhất có tên, description, when_to_use và keywords
 * chung nhiều từ và cặp từ đặc trưng nhất với message (có trọng số IDF), khi
 * nó vượt rõ ràng skill đứng thứ hai. Bắt được các cách diễn đạt mà không danh sách từ khóa nào có ("đang ở pha nào",
 * "P/E là gì"); được đo trong test/routing-eval.test.ts.
 */
export function matchSoft(input: string, skills: Skill[]): Skill | undefined {
  const candidates = skills.filter((s) => s.activation !== "manual")
  if (candidates.length === 0) return undefined
  // Giữ corpus gốc cho IDF: một loại trừ không được chấm lại điểm các skill không liên quan.
  const index = skillIndex(candidates)
  const text = keywordText(input)
  const words = [...new Set(terms(input))]
  const wordPairs = [...new Set(pairs(terms(input)))]
  const ranked = index.docs
    .filter((d) => !excluded(text, d.skill))
    .map((d) => ({
      skill: d.skill,
      score:
        words.filter((w) => d.words.has(w)).reduce((n, w) => n + index.idf(w, "words"), 0) +
        wordPairs.filter((p) => d.pairs.has(p)).reduce((n, p) => n + index.idf(p, "pairs"), 0),
    }))
    .sort((a, b) => b.score - a.score)
  const [best, next] = ranked
  return best && best.score >= SOFT_MIN_SCORE && best.score >= SOFT_MARGIN * (next?.score ?? 0) ? best.skill : undefined
}

/** Các skill để gợi ý cho một message: mọi lần trúng từ khóa, cộng với kết quả khớp mềm nếu có. */
export function suggestSkills(input: string, skills: Skill[]): Skill[] {
  const hits = matchTriggers(input, skills)
  const soft = matchSoft(input, skills)
  return soft && !hits.includes(soft) ? [...hits, soft] : hits
}

import { foldName } from "./topics"

/**
 * Xếp hạng bài học cho tìm kiếm theo từ khóa của memory_read: các từ của truy vấn (bỏ qua dấu và hoa thường)
 * được tìm thấy trong tiêu đề, tóm tắt, tag của một bài học và các tên mà nó áp dụng cho. Một từ trong tiêu đề được tính
 * nhiều hơn một chút, nên "định giá ngân hàng" đưa bài học có tiêu đề như vậy lên trước bài chỉ nhắc tới ngân hàng.
 */

export interface SearchableLesson {
  id: number
  title: string
  summary: string
  tags: readonly string[]
  appliesToDisplay: readonly string[]
}

export const MAX_SEARCH_RESULTS = 5

const words = (text: string) => new Set(foldName(text).split(/[^\p{L}\p{N}]+/u).filter(Boolean))

export function rankLessons<T extends SearchableLesson>(query: string, lessons: readonly T[]): T[] {
  const asked = [...words(query)]
  if (asked.length === 0) return []
  return lessons
    .map((lesson) => {
      const title = words(lesson.title)
      const all = new Set([...title, ...words(lesson.summary), ...lesson.tags.flatMap((t) => [...words(t)]),
        ...lesson.appliesToDisplay.flatMap((n) => [...words(n)])])
      const score = asked.reduce((s, w) => s + (all.has(w) ? 1 : 0) + (title.has(w) ? 0.5 : 0), 0)
      return { lesson, score }
    })
    .filter((r) => r.score > 0)
    .sort((a, b) => b.score - a.score || a.lesson.id - b.lesson.id)
    .slice(0, MAX_SEARCH_RESULTS)
    .map((r) => r.lesson)
}

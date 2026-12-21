import { BUDGETS, type Tier } from "../../prompt/budget"
import { MEMORY_INDEX_MAX_CHARS, MEMORY_RECALL_MAX_CHARS, MEMORY_RECALL_MAX_ITEMS } from "../types"

/**
 * Xếp phần reminder của một lượt vừa trong ngân sách memory của tier mà lượt đó được gửi tới (tier nhỏ nhất
 * khi không biết), để core không bao giờ cắt một khối có nhãn, một ghi chú hay trang mục lục.
 * Độ dài được đo đúng như core in các mục được gợi lại: "- " trước mỗi mục, một dòng mới giữa chúng.
 */

/**
 * Ngân sách memory của `tier` tính theo ký tự (core ước lượng 4 ký tự một token); khi không có tier, là
 * ngân sách nhỏ nhất trên các tier, vừa với mọi model.
 */
function memoryChars(tier?: Tier) {
  const own = tier === undefined ? undefined : BUDGETS.memory?.[tier]
  if (own !== undefined) return own * 4
  const budgets = Object.values(BUDGETS.memory ?? {}).filter((b): b is number => b !== undefined)
  return budgets.length > 0 ? Math.min(...budgets) * 4 : MEMORY_RECALL_MAX_CHARS
}

export const recallCharLimit = (tier?: Tier) => Math.min(memoryChars(tier), MEMORY_RECALL_MAX_CHARS)
export const indexCharLimit = (tier?: Tier) => Math.min(memoryChars(tier), MEMORY_INDEX_MAX_CHARS)

export const recalledLength = (items: readonly string[]) =>
  items.length === 0 ? 0 : items.reduce((n, item) => n + 2 + item.length, 0) + items.length - 1

export interface PackLine {
  key: string
  text: string
}
export interface PackBlock {
  key: string
  text: string
  /** Các dòng gửi khi khối vừa giới hạn nhưng không vừa lượt này (trường hợp a). */
  ifRoomless: PackLine[]
  /** Các dòng gửi khi riêng khối đó đã dài hơn giới hạn (trường hợp b). */
  ifTooLong: PackLine[]
}
export interface PackResult {
  items: string[]
  /** Key của các khối đã được đặt, không còn chỗ, quá dài. */
  placed: string[]
  roomless: string[]
  tooLong: string[]
  /** Key của các dòng được gửi trong mục 1, và của những dòng để lại cho lượt sau. */
  lines: string[]
  deferred: string[]
}

/**
 * Mục 1 chứa mọi ghi chú và con trỏ; mỗi khối là một mục riêng. Thứ tự là độ ưu tiên: các ghi chú
 * trước, rồi tới các khối theo thứ tự được đưa vào (nơi gọi đặt các đối tượng phát hiện ở lượt này trước những đối tượng được mang sang).
 */
export function packRecall(
  input: { lines: readonly PackLine[]; blocks: readonly PackBlock[] },
  limits: { chars: number; items: number } = { chars: recallCharLimit(), items: MEMORY_RECALL_MAX_ITEMS },
): PackResult {
  const fits = (lines: readonly PackLine[], blocks: readonly string[]) => {
    const items = lines.length > 0 ? [lines.map((l) => l.text).join("\n"), ...blocks] : [...blocks]
    return items.length <= limits.items && recalledLength(items) <= limits.chars
  }
  const deferred: string[] = []
  // Ghi chú trước, mỗi ghi chú chỉ khi nó vừa cùng với những ghi chú trước nó.
  let lines: PackLine[] = []
  for (const line of input.lines) {
    if (fits([...lines, line], [])) lines.push(line)
    else deferred.push(line.key)
  }
  const placed: PackBlock[] = []
  const roomless: string[] = []
  const tooLong: string[] = []
  const pointers: PackLine[] = []
  for (const block of input.blocks) {
    if (recalledLength([block.text]) > limits.chars) {
      tooLong.push(block.key)
      pointers.push(...block.ifTooLong)
    } else if (fits([...lines, ...pointers], [...placed.map((b) => b.text), block.text])) {
      placed.push(block)
    } else {
      roomless.push(block.key)
      pointers.push(...block.ifRoomless)
    }
  }
  // Con trỏ đứng cuối: một khối đã được đặt xếp trên một con trỏ tới khối khác.
  const texts = placed.map((b) => b.text)
  for (const line of pointers) {
    if (fits([...lines, line], texts)) lines = [...lines, line]
    else deferred.push(line.key)
  }
  return {
    items: lines.length > 0 ? [lines.map((l) => l.text).join("\n"), ...texts] : texts,
    placed: placed.map((b) => b.key),
    roomless,
    tooLong,
    lines: lines.map((l) => l.key),
    deferred,
  }
}

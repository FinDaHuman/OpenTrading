import { CLOSE_TAG, MAX_BLOCK_CHARS, OPEN_TAG } from "./block"

/**
 * Ẩn các khối thẻ khi câu trả lời đang stream (spec 007 YC-017), theo quy tắc của stripCardBlocks: một khối
 * đã đóng bị bỏ nguyên; khối chưa đóng (hết stream, hoặc dài hơn MAX_BLOCK_CHARS) chỉ mất dòng mở
 * đầu. Văn bản có thể là phần đầu của thẻ mở được giữ lại cho tới khi rõ ràng không phải, nên không ranh giới
 * chunk nào làm lộ một phần khối. Mỗi dòng assistant được stream có một bộ lọc; gọi end() khi dòng đóng lại.
 */
export function cardStreamFilter(): { push(chunk: string): string; end(): string } {
  let held = ""
  let inBlock = false

  /** Đuôi dài nhất của `text` là phần đầu thực sự của OPEN_TAG. */
  const partialOpen = (text: string) => {
    for (let n = Math.min(OPEN_TAG.length - 1, text.length); n > 0; n--) {
      if (OPEN_TAG.startsWith(text.slice(-n))) return n
    }
    return 0
  }
  /** Khối chưa đóng cho văn bản của nó đi tiếp, trừ dòng mở đầu. */
  const release = (block: string) => {
    const nl = block.indexOf("\n")
    return nl < 0 ? "" : block.slice(nl + 1)
  }

  function run(): string {
    let out = ""
    for (;;) {
      if (inBlock) {
        const close = held.indexOf(CLOSE_TAG)
        if (close >= 0 && close + CLOSE_TAG.length <= MAX_BLOCK_CHARS) {
          held = held.slice(close + CLOSE_TAG.length)
          inBlock = false
          continue
        }
        if (held.length > MAX_BLOCK_CHARS) {
          // Quá dài để là thẻ: nó đi tiếp như văn bản, không có dòng mở đầu, đọc lại từ chỗ đó.
          inBlock = false
          held = release(held)
          continue
        }
        return out
      }
      const open = held.indexOf(OPEN_TAG)
      if (open >= 0) {
        out += held.slice(0, open)
        held = held.slice(open)
        inBlock = true
        continue
      }
      const keep = partialOpen(held)
      out += held.slice(0, held.length - keep)
      held = held.slice(held.length - keep)
      return out
    }
  }

  return {
    push(chunk) {
      held += chunk
      return run()
    },
    end() {
      const rest = inBlock ? release(held) : held
      held = ""
      inBlock = false
      // Phần mà một khối chưa đóng cho đi tiếp có thể chứa khối khác: cùng các quy tắc áp dụng cho nó.
      if (rest.includes(OPEN_TAG)) {
        const again = cardStreamFilter()
        return again.push(rest) + again.end()
      }
      return rest
    },
  }
}

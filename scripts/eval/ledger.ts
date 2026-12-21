import { readFile } from "node:fs/promises"
import path from "node:path"
import { updateJson } from "../../src/core/store"

/** Số request model đã tiêu mỗi ngày, theo `provider/model`. Các lần chạy cộng dồn, nên trần áp dụng xuyên suốt chúng. */
type Day = Record<string, number>

const today = (now: Date) => {
  const pad = (n: number) => String(n).padStart(2, "0")
  return `${now.getFullYear()}-${pad(now.getMonth() + 1)}-${pad(now.getDate())}`
}

/** Sổ cái của ngày (giờ địa phương) chứa `now`. Giữ ở home thật: home riêng của một lần chạy sẽ bị xoá. */
export const ledgerFile = (home: string, now = new Date()) => path.join(home, "usage", `${today(now)}.json`)

/** Những gì sổ cái của một ngày chứa tính đến giờ: bản xem trước đọc nó mà không cần mở một lần chạy. */
export async function spentToday(file: string, key: string) {
  const text = await readFile(file, "utf8").catch(() => "{}")
  return (JSON.parse(text) as Day)[key] ?? 0
}

/**
 * Trần áp lên quota của một model. Các model khác mà lần chạy gọi (một side model trên provider khác)
 * được ghi dưới key riêng của chúng và không tiêu vào quota đó.
 */
export class RequestLedger {
  private pending = new Map<string, number>()

  private constructor(
    private file: string,
    private key: string,
    private spentBefore: number,
    readonly cap: number,
  ) {}

  static async open(file: string, key: string, cap: number) {
    return new RequestLedger(file, key, await spentToday(file, key), cap)
  }

  get spent() {
    return this.spentBefore + (this.pending.get(this.key) ?? 0)
  }

  get exhausted() {
    return this.spent >= this.cap
  }

  note(key: string) {
    this.pending.set(key, (this.pending.get(key) ?? 0) + 1)
  }

  /** Ghi theo từng câu hỏi thay vì từng request: một request không được phải chờ khoá file. */
  async flush() {
    const counts = [...this.pending]
    if (counts.length === 0) return
    this.pending.clear()
    const day = await updateJson<Day>(this.file, {}, (current) => {
      const next = { ...current }
      for (const [key, count] of counts) next[key] = (next[key] ?? 0) + count
      return next
    })
    this.spentBefore = day[this.key] ?? 0
  }
}

import type { ToolDef } from "./types"

/**
 * Mặc định một lượt không giới hạn số bước (#77), nên model bị kẹt ở cùng một lời gọi sẽ quay vòng
 * cho tới khi người dùng để ý. Cơ chế chặn của opencode (`session/processor.ts`, DOOM_LOOP_THRESHOLD):
 * cùng một tool với cùng input lặp liên tiếp ngần này lần thì hỏi người dùng có cho tiếp tục không.
 */
export const LOOP_THRESHOLD = 3

/** Các lời gọi giống hệt nhau liên tiếp của một tập tool (một lượt, hoặc một lần chạy subagent). */
export class LoopGuard {
  private last: string | undefined
  private count = 0

  /** Đếm lời gọi này; trả về độ dài chuỗi lặp khi nó là lần lặp đạt hoặc vượt ngưỡng. */
  note(name: string, input: unknown): number | undefined {
    const key = `${name}\u0000${stableJson(input)}`
    if (key === this.last) this.count++
    else {
      this.last = key
      this.count = 1
    }
    return this.count >= LOOP_THRESHOLD ? this.count : undefined
  }
}

export function stableJson(value: unknown): string {
  if (Array.isArray(value)) return `[${value.map(stableJson).join(",")}]`
  if (value && typeof value === "object") {
    const entries = Object.entries(value as Record<string, unknown>).sort(([a], [b]) => a.localeCompare(b))
    return `{${entries.map(([k, v]) => `${JSON.stringify(k)}:${stableJson(v)}`).join(",")}}`
  }
  return JSON.stringify(value) ?? "undefined"
}

/** Tool như hộp hỏi phê duyệt hiển thị khi các lời gọi của nó lặp lại. */
export function loopDef(def: ToolDef, count: number): ToolDef {
  return {
    ...def,
    description: `Model đã gọi ${def.displayName ?? def.name} với cùng tham số ${count} lần liên tiếp, có thể đang lặp. Cho chạy tiếp?`,
    // Luôn hỏi bất kể quy tắc riêng của tool; "session" thôi hỏi cho các lần lặp của tool này.
    askFor: () => "lap-lai",
  }
}

/** Nội dung model đọc được khi người dùng dừng vòng lặp. */
export function loopDenied(def: ToolDef, count: number, message?: string): string {
  const base = `The user stopped a loop: you called ${def.name} with the same arguments ${count} times in a row. Do not make this call again; try another way or answer with the data you have.`
  return message ? `${base} The user's message: ${message}` : base
}

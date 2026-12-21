import { mathNearMiss, mathOnlyCommand } from "../../src/core/tools/shell/math"
import type { ShellInfo } from "../../src/core/tools/shell/run"

/**
 * Harness làm gì với một lệnh số học do model viết, khi không có ai để phê duyệt
 * (`ot -p`, eval, các agent chỉ đọc): "run" chạy nó mà không hỏi, từ chối nó như một ca "near" (suýt đúng) kèm dạng lệnh
 * cần dùng, hoặc gửi nó tới gate phê duyệt ("ask"), nơi nó bị từ chối. Không model, không shell: script này
 * chạy lại các lệnh đã ghi với grammar, trên bất kỳ máy nào.
 */
export type Replayed = "run" | "near" | "ask"

export interface RecordedCommand {
  /** Shell mà lệnh được viết cho. */
  shell: ShellInfo["kind"]
  command: string
  /** Nhãn để nhóm theo (awk-vars, python…). */
  form?: string
  /** Câu hỏi mà lệnh được viết cho, khi nó đến từ một lần chạy eval. */
  task?: string
  source?: string
}

export function replayCommand({ command, shell }: RecordedCommand): Replayed {
  const kind = { kind: shell }
  if (mathOnlyCommand(command, kind)) return "run"
  return mathNearMiss(command, kind) ? "near" : "ask"
}

export const parseCommands = (text: string): RecordedCommand[] =>
  text
    .split("\n")
    .filter((line) => line.trim() !== "")
    .map((line) => JSON.parse(line) as RecordedCommand)

export function replayAll(commands: RecordedCommand[]) {
  const total: Record<Replayed, number> = { run: 0, near: 0, ask: 0 }
  const forms: Record<string, Record<Replayed, number>> = {}
  for (const command of commands) {
    const result = replayCommand(command)
    total[result]++
    const form = (forms[command.form ?? "khác"] ??= { run: 0, near: 0, ask: 0 })
    form[result]++
  }
  return { commands: commands.length, total, forms }
}

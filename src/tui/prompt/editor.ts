import { readFile, rm, writeFile } from "node:fs/promises"
import os from "node:os"
import path from "node:path"

/** Tách giá trị $EDITOR thành các từ, giữ nguyên "phần trong nháy" (không dùng shell). */
export function editorWords(value: string): string[] {
  const words: string[] = []
  for (const m of value.matchAll(/"([^"]*)"|'([^']*)'|(\S+)/g)) words.push(m[1] ?? m[2] ?? m[3]!)
  return words
}

/** $VISUAL, rồi $EDITOR, nếu không thì Notepad trên Windows và vi ở nơi khác (như Claude Code, Codex). */
export function editorCommand(env = process.env, platform: NodeJS.Platform = process.platform): string[] {
  const value = env.VISUAL?.trim() || env.EDITOR?.trim()
  return value ? editorWords(value) : [platform === "win32" ? "notepad" : "vi"]
}

/**
 * Ctrl+G: sửa `text` trong trình soạn thảo của người dùng. Trong lúc đó TUI tạm dừng để trình soạn thảo
 * chạy trong terminal được dùng màn hình; trình soạn thảo GUI (Notepad, `code --wait`) chỉ cần đóng lại.
 * Trả về văn bản đã lưu, hoặc một thông báo lỗi.
 */
export async function editInEditor(
  text: string,
  terminal: { suspend(): Promise<void> | void; resume(): Promise<void> | void },
): Promise<{ text: string; returnedAtOnce: boolean } | { error: string }> {
  const file = path.join(os.tmpdir(), `opentrading-prompt-${process.pid}-${Date.now()}.md`)
  await writeFile(file, text, "utf8")
  const [program, ...args] = editorCommand()
  let resolved = Bun.which(program!) ?? program!
  let command = [resolved, ...args, file]
  // Các launcher .cmd/.bat (code.cmd) chỉ chạy được qua cmd.exe.
  if (process.platform === "win32" && /\.(cmd|bat)$/i.test(resolved)) command = ["cmd.exe", "/d", "/c", resolved, ...args, file]
  // OpenTUI 0.6 tạm dừng bất đồng bộ và từ chối khi terminal chưa được thiết lập (một
  // renderer của test, một chuyển đổi đang chờ): trình soạn thảo GUI vẫn chạy được, nên tiếp tục mà không tạm dừng.
  const suspended = await Promise.resolve()
    .then(() => terminal.suspend())
    .then(
      () => true,
      () => false,
    )
  try {
    const started = Date.now()
    const proc = Bun.spawn(command, { stdin: "inherit", stdout: "inherit", stderr: "inherit" })
    const code = await proc.exited
    if (code !== 0) return { error: `Trình soạn thảo ${program} thoát với mã ${code}` }
    const saved = await readFile(file, "utf8")
    // Notepad của Windows 11 có thể giao file cho một cửa sổ đã mở sẵn và thoát ngay.
    const returnedAtOnce = Date.now() - started < 1500 && saved === text
    // Trình soạn thảo thêm một dấu xuống dòng ở cuối; prompt không cần nó.
    return { text: saved.replace(/\r\n?/g, "\n").replace(/\n$/, ""), returnedAtOnce }
  } catch (error) {
    resolved = error instanceof Error ? error.message : String(error)
    return { error: `Không mở được trình soạn thảo ${program}: ${resolved}. Đặt biến EDITOR (ví dụ "code --wait").` }
  } finally {
    if (suspended) await terminal.resume()
    await rm(file, { force: true })
  }
}

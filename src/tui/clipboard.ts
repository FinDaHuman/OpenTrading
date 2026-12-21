/**
  * Sao chép vào clipboard của hệ thống, theo cách opencode làm (`clipboard.ts`): luôn gửi OSC52
  * (chạy được trong Windows Terminal, iTerm, qua SSH) *và* chạy lệnh của OS, vì một số
  * terminal bỏ qua OSC52. Trên Windows đó là PowerShell đọc UTF-8 từ stdin —
  * `clip.exe` làm hỏng tiếng Việt.
 */

export type ClipboardSpawn = (command: string[], text: string, timeoutMs?: number) => Promise<boolean>

const WINDOWS = [
  "powershell.exe",
  "-NonInteractive",
  "-NoProfile",
  "-Command",
  "[Console]::InputEncoding = [System.Text.Encoding]::UTF8; Set-Clipboard -Value ([Console]::In.ReadToEnd())",
]

/** Lệnh OS đọc text từ stdin vào clipboard, nếu có. */
export function clipboardCommand(platform: NodeJS.Platform = process.platform, which: (cmd: string) => string | null = Bun.which): string[] | undefined {
  if (platform === "win32") return WINDOWS
  if (platform === "darwin") return ["pbcopy"]
  if (which("wl-copy")) return ["wl-copy"]
  if (which("xclip")) return ["xclip", "-selection", "clipboard"]
  if (which("xsel")) return ["xsel", "--clipboard", "--input"]
  return undefined
}

/** Chạy lệnh với text trên stdin; true khi nó thoát với mã 0 kịp thời (mặc định 3 s). */
export const spawnClipboard: ClipboardSpawn = async (command, text, timeoutMs = 3000) => {
  try {
    // windowsHide: console ẩn riêng của nó. Khi dùng chung console của chúng ta, powershell.exe đặt lại code page và tiêu đề
    // của cửa sổ conhost (tiếng Việt biến thành "?", #353).
    const proc = Bun.spawn(command, { stdin: "pipe", stdout: "ignore", stderr: "ignore", windowsHide: true })
    proc.stdin.write(new TextEncoder().encode(text))
    await proc.stdin.end()
    const code = await Promise.race([proc.exited, new Promise<number>((r) => setTimeout(() => r(-1), timeoutMs))])
    if (code === -1) proc.kill()
    return code === 0
  } catch {
    return false
  }
}

let spawnImpl: ClipboardSpawn = spawnClipboard

/** Các test thay lệnh OS để CI không bao giờ khởi chạy powershell/pbcopy. */
export function setClipboardSpawn(fn: ClipboardSpawn | undefined) {
  spawnImpl = fn ?? spawnClipboard
}

/**
  * Ghi text vào clipboard. OSC52 được gửi ngay; lệnh OS chạy ở
  * nền (nơi gọi không đợi nó trước khi báo cho người dùng).
  * - `maxOsc52`: text dài hơn sẽ bỏ qua OSC52 (hàng megabyte escape sequence có thể làm treo terminal).
  * - `timeoutMs`: lệnh OS được phép chạy bao lâu (cả một cuộc hội thoại cần hơn 3 s).
 */
export function writeClipboard(text: string, osc52?: (text: string) => boolean, opts: { maxOsc52?: number; timeoutMs?: number } = {}) {
  const sent = opts.maxOsc52 !== undefined && text.length > opts.maxOsc52 ? false : (osc52?.(text) ?? false)
  const command = clipboardCommand()
  const native = command ? spawnImpl(command, text, opts.timeoutMs) : Promise.resolve(false)
  return { osc52: sent, native }
}

/** Text đã chọn trên màn hình, được làm sạch để dán: không có khoảng trắng cuối dòng, không có dòng trống ở cuối. */
export function cleanSelection(text: string) {
  return text
    .replace(/\r\n/g, "\n")
    .split("\n")
    .map((line) => line.replace(/[ \t ]+$/, ""))
    .join("\n")
    .replace(/\n+$/, "")
}

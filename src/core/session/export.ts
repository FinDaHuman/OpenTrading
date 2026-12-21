import { existsSync, statSync } from "node:fs"
import { mkdir, writeFile } from "node:fs/promises"
import os from "node:os"
import path from "node:path"
import { dataDir } from "../paths"
import { shortLabel } from "../tools/label"
import { SOURCE_FAILED_PREFIX } from "../tools/outcome"
import type { LoadedSession } from "./store"
import { transcriptFromMessages } from "./transcript"

/**
 * Toàn bộ một cuộc hội thoại dưới dạng Markdown cho /save (clipboard) và /export (file), theo dạng của
 * `formatTranscript` của opencode: tiêu đề và thông tin meta, rồi từng lượt với input và output của mọi tool call.
 * Được dựng từ file session, nên các lượt trước một lần compaction vẫn có mặt và
 * output của tool là thứ model đã nhận (đã bị cắt giới hạn khi tool chạy).
 */

const when = (iso: string) => new Date(iso).toLocaleString("vi-VN", { timeZone: "Asia/Ho_Chi_Minh" })

/** Một khối code mà nội dung không thể đóng sớm: dài hơn mọi chuỗi backtick liên tiếp bên trong. */
export function fence(text: string, lang = "") {
  const longest = Math.max(0, ...[...text.matchAll(/`+/g)].map((m) => m[0].length))
  const ticks = "`".repeat(Math.max(3, longest + 1))
  return `${ticks}${lang}\n${text.replace(/\n+$/, "")}\n${ticks}`
}

/** Những gì một bản export không chứa (#349): ghi rõ trong file, để người đọc không coi nó là đầy đủ. */
export const EXPORT_LIMITS =
  "> Bản xuất này: output tool là bản model đã nhận (đã cắt theo trần của từng tool, mặc định 30.000 ký tự mỗi kết quả); không gồm hội thoại bên trong subagent; ảnh chỉ còn chỗ đánh dấu."

export function formatTranscript(loaded: Pick<LoadedSession, "summary" | "display">, opts: { label: (name: string, input: unknown) => string }) {
  const s = loaded.summary
  const model = s.provider && s.model ? ` · ${s.provider}/${s.model}` : ""
  const out: string[] = [
    `# ${s.title || "(không tiêu đề)"}`,
    `Phiên \`${s.id}\` · tạo ${when(s.createdAt)} · cập nhật ${when(s.updatedAt)}${model} · ${s.turns} lượt`,
    EXPORT_LIMITS,
    "---",
  ]
  // Một tiêu đề "## OpenTrading" cho mỗi câu trả lời, kể cả khi nó bị chia cắt bởi các tool call.
  let speaker: "user" | "assistant" | undefined
  const answer = () => {
    if (speaker !== "assistant") out.push("## OpenTrading")
    speaker = "assistant"
  }
  for (const item of transcriptFromMessages(loaded.display)) {
    switch (item.kind) {
      case "user":
        out.push("## Bạn", item.text.trim())
        speaker = "user"
        break
      case "assistant":
        answer()
        out.push(item.text.trim())
        break
      case "tool": {
        answer()
        const input = JSON.stringify(item.input ?? {}, null, 2)
        out.push(
          `#### ${!item.ok ? "✗" : item.output.startsWith(SOURCE_FAILED_PREFIX) ? "!" : "✓"} ${shortLabel(opts.label(item.name, item.input))}`,
          "**Input**",
          fence(input, "json"),
          item.ok ? "**Output**" : "**Lỗi**",
          fence(item.output || "(trống)"),
        )
        break
      }
      case "compact":
        out.push("> **Đã nén hội thoại** — tóm tắt thay cho phần trước:", item.text.trim().replace(/^/gm, "> "))
        speaker = undefined
        break
      case "note":
        out.push(`> ${item.text}`)
        speaker = undefined
        break
      case "agent-notice":
        out.push(`> Subagent nền ${item.type} (${item.description}) · ${item.status} · ${item.stats}`)
        speaker = undefined
        break
    }
  }
  return out.join("\n\n") + "\n"
}

/**
 * `/export [đường dẫn] [--force]`: đường dẫn (cho phép dấu ngoặc kép, để chứa khoảng trắng) và flag.
 * Trả về file cần ghi và việc có được thay thế file đã tồn tại hay không.
 */
export function resolveExportPath(args: string, ctx: { cwd: string; id: string }): { file: string; overwrite: boolean } {
  let raw = args.trim()
  const force = /(^|\s)--force$/.test(raw)
  if (force) raw = raw.replace(/(^|\s)--force$/, "").trim()
  raw = raw.replace(/^"(.*)"$/, "$1").replace(/^'(.*)'$/, "$1")
  const name = `${ctx.id}.md`
  // Không có đường dẫn: file riêng của session dưới thư mục dữ liệu; export lại sẽ cập nhật nó.
  if (!raw) return { file: path.join(dataDir(), "exports", name), overwrite: true }
  if (raw === "~" || raw.startsWith("~/") || raw.startsWith("~\\")) raw = path.join(os.homedir(), raw.slice(1))
  let file = path.resolve(ctx.cwd, raw)
  const isDir = /[\\/]$/.test(raw) || (existsSync(file) && statSync(file).isDirectory())
  if (isDir) file = path.join(file, name)
  else if (!path.extname(file)) file += ".md"
  return { file, overwrite: force }
}

/** Ghi bản export (UTF-8, LF), tạo các thư mục cha. Từ chối thay thế một file trừ khi được cho phép. */
export async function writeExport(file: string, text: string, opts: { overwrite: boolean }) {
  await mkdir(path.dirname(file), { recursive: true })
  // Không có --force thì file được tạo độc quyền ("wx"): kiểm tra trước rồi mới ghi sau
  // sẽ ghi đè lên một file mà tiến trình khác đã tạo trong khoảng giữa.
  try {
    await writeFile(file, text, { encoding: "utf8", flag: opts.overwrite ? "w" : "wx" })
  } catch (error) {
    if ((error as { code?: string }).code === "EEXIST") throw new Error(`File đã tồn tại: ${file}. Thêm --force để ghi đè.`)
    throw error
  }
}

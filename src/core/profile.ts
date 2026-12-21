import { existsSync } from "node:fs"
import { mkdir, readFile, writeFile } from "node:fs/promises"
import path from "node:path"
import { DEADLINE_MS, diskReason, errorCode, isPassingCode, ReadTimeout, timedRead, timeoutReason } from "./memory/binding/timed-read"
import { dataDir } from "./paths"

/**
 * INVESTOR.md — hồ sơ do chính người dùng tự viết (HarnessPlan §4.3), phiên bản OpenTrading
 * tương ứng với CLAUDE.md / AGENTS.md. Đi kèm system prompt tĩnh (có đánh dấu cache),
 * được đọc lại mỗi request nên chỉnh sửa có hiệu lực từ lượt sau. Tách biệt với bộ nhớ do agent viết.
 *
 * "Không có file" và "không đọc được file" là hai câu trả lời khác nhau: một hồ sơ đọc thất bại
 * không bao giờ được đến model dưới dạng "người dùng này không có giới hạn", nên lượt bị giữ lại thay thế (agent.ts).
 * Ứng dụng chỉ ghi file này khi /profile tạo template.
 */
export const profileFile = () => path.join(dataDir(), "INVESTOR.md")

export type ProfileRead =
  | { state: "none" }
  /** Đã lọc bởi profileForPrompt, chưa escape. */
  | { state: "loaded"; text: string }
  | { state: "failed"; file: string; reason: string }

/** Điểm nối cho test (spyOn): lần đọc đĩa duy nhất. */
export const profileDisk = {
  readFile: (file: string): Promise<Uint8Array> => readFile(file),
}

class Undecodable extends Error {}

function reasonOf(error: unknown, deadlineMs: number) {
  if (error instanceof ReadTimeout) return timeoutReason(deadlineMs)
  if (error instanceof Undecodable) return "nội dung không phải văn bản UTF-8"
  return diskReason(error)
}

async function readOnce(file: string): Promise<ProfileRead> {
  let bytes: Uint8Array
  try {
    bytes = await profileDisk.readFile(file)
  } catch (error) {
    const code = errorCode(error)
    if (code === "ENOENT" || code === "ENOTDIR") return { state: "none" }
    throw error
  }
  let text: string
  try {
    // fatal: một file không phải UTF-8 là lỗi, không phải văn bản với ký tự thay thế. BOM bị bỏ đi.
    text = new TextDecoder("utf-8", { fatal: true }).decode(bytes)
  } catch {
    throw new Undecodable()
  }
  const kept = profileForPrompt(text)
  return kept === undefined ? { state: "none" } : { state: "loaded", text: kept }
}

export async function readProfile(
  opts: { file?: string; deadlineMs?: number; retryWindowMs?: number } = {},
): Promise<ProfileRead> {
  const file = opts.file ?? profileFile()
  const deadlineMs = opts.deadlineMs ?? DEADLINE_MS
  try {
    return await timedRead(() => readOnce(file), { passing: isPassingCode, deadlineMs, retryWindowMs: opts.retryWindowMs })
  } catch (error) {
    return { state: "failed", file, reason: reasonOf(error, deadlineMs) }
  }
}

/** 9 dòng ví dụ của template đã phát hành trước khi các ví dụ chuyển vào comment. Không bao giờ sửa. */
export const OLD_TEMPLATE_EXAMPLES: readonly string[] = Object.freeze([
  "- Chân dung: (ví dụ: NĐT cá nhân, nghề chính không phải tài chính)",
  "- Khung thời gian nắm giữ: (ví dụ: 6–24 tháng, không lướt sóng)",
  "- Triết lý: (ví dụ: tăng trưởng ở mức giá hợp lý, ưu tiên ROE > 15%)",
  "- (ví dụ: Không margin. Không phái sinh.)",
  "- (ví dụ: Tránh ngành: bất động sản nghỉ dưỡng)",
  "- (ví dụ: Tối đa 10% danh mục cho một mã)",
  "- (ví dụ: Luôn nêu bear case trước bull case.)",
  "- (ví dụ: Khi tôi hỏi về mã đang nắm, giả định tôi đang thiên vị và nói thẳng.)",
  '- (ví dụ: Không dùng "nên mua" / "nên bán"; trình bày kịch bản và điều kiện.)',
])

const HEADING = /^(#{1,6})\s/

/**
 * Phần nào của INVESTOR.md được gửi tới model: bỏ comment (comment chưa đóng kéo dài đến hết file, như cách
 * bản xem trước Markdown hiển thị), bỏ các dòng trùng với ví dụ template cũ (dòng đã sửa là của người dùng và được giữ),
 * rồi bỏ các heading không còn gì bên dưới: một "## Ràng buộc" trống có thể bị đọc là "không có giới hạn".
 * Là undefined khi chỉ còn lại các heading.
 */
export function profileForPrompt(raw: string): string | undefined {
  let text = raw.replace(/^﻿/, "").replace(/<!--[\s\S]*?-->/g, "")
  const open = text.indexOf("<!--")
  if (open >= 0) text = text.slice(0, open)
  const examples = new Set(OLD_TEMPLATE_EXAMPLES)
  const lines = text.split(/\r?\n/).filter((line) => !examples.has(line.trim()))

  // Một heading được giữ khi có dòng nội dung nào đó đứng trước heading kế tiếp cùng cấp hoặc cấp cao hơn.
  const level = (line: string) => HEADING.exec(line)?.[1]!.length
  const keep = lines.map((line, i) => {
    const own = level(line)
    if (own === undefined) return line.trim() !== ""
    for (let j = i + 1; j < lines.length; j++) {
      const next = level(lines[j]!)
      if (next !== undefined && next <= own) return false
      if (next === undefined && lines[j]!.trim() !== "") return true
    }
    return false
  })
  if (!keep.some((k, i) => k && level(lines[i]!) === undefined)) return undefined

  // Dòng trống được giữ làm phân cách; các dãy dòng trống (do phần bị bỏ để lại) thu lại còn một.
  return lines
    .flatMap((line, i) => (keep[i] ? [line] : line.trim() === "" ? [""] : []))
    .join("\n")
    .replace(/\n{3,}/g, "\n\n")
    .trim()
}

const TEMPLATE = `# Hồ sơ nhà đầu tư

<!--
OpenTrading đọc file này ở mỗi lượt hỏi. Viết mỗi ý một dòng dưới đúng mục, sửa theo ý mình.
Chữ nằm trong khối chú thích (như khối này) không được gửi cho model; mục chỉ có chú thích thì được bỏ qua.
-->

## Khung đầu tư
<!--
Ví dụ:
- Chân dung: NĐT cá nhân, nghề chính không phải tài chính
- Khung thời gian nắm giữ: 6–24 tháng, không lướt sóng
- Triết lý: tăng trưởng ở mức giá hợp lý, ưu tiên ROE trên 15%
-->

## Ràng buộc
<!-- Thêm ràng buộc bằng /nho; danh sách được quản lý trong /memory. Ràng buộc ghi ở đây không tới agent con. -->

## Cách tôi muốn được hỗ trợ
<!--
Ví dụ:
- Luôn nêu bear case trước bull case.
- Khi tôi hỏi về mã đang nắm, giả định tôi đang thiên vị và nói thẳng.
- Không dùng "nên mua" / "nên bán"; trình bày kịch bản và điều kiện.
-->
`

/** Tạo template nếu chưa có. Trả về đường dẫn và việc nó vừa được tạo hay không. */
export async function ensureProfile(): Promise<{ file: string; created: boolean }> {
  const file = profileFile()
  if (existsSync(file)) return { file, created: false }
  await mkdir(path.dirname(file), { recursive: true })
  await writeFile(file, TEMPLATE, "utf8")
  return { file, created: true }
}

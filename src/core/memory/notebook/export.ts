import { existsSync } from "node:fs"
import { mkdir, rm, writeFile } from "node:fs/promises"
import path from "node:path"
import type { NotebookEntry, NotebookGroup } from "./admin"
import { VIETNAM_OFFSET_MS } from "./render"

/**
 * Notebook dưới dạng một file Markdown, để đọc bên ngoài ứng dụng. Đây là một bản sao, không bao giờ được đọc ngược vào
 * store, và nó chỉ chứa phiên bản hiện tại của mỗi mục còn hiệu lực. Các quyết định bị loại ra trừ khi người dùng yêu cầu
 * chúng cho riêng lần xuất đó: file sau này có thể nằm ở nơi model đọc được.
 */

const GROUPS: { group: NotebookGroup; name: string; folder: string }[] = [
  { group: "constraint", name: "Ràng buộc", folder: "rang-buoc" },
  { group: "style", name: "Cách trình bày", folder: "cach-trinh-bay" },
  { group: "thesis", name: "Luận điểm", folder: "luan-diem" },
  { group: "lesson", name: "Bài học", folder: "bai-hoc" },
  { group: "decision", name: "Quyết định", folder: "quyet-dinh" },
]

const vietnam = (at: Date) => {
  const iso = new Date(at.getTime() + VIETNAM_OFFSET_MS).toISOString()
  return { day: `${iso.slice(8, 10)}-${iso.slice(5, 7)}-${iso.slice(0, 4)}`, time: iso.slice(11, 19).replaceAll(":", "") }
}

const heading = (e: NotebookEntry) =>
  e.group === "decision" ? e.title : e.group === "thesis" ? `${e.title} · bản ${e.version}` : `#${e.id} · bản ${e.version}`

/** Một dòng được lưu mà bắt đầu giống cấu trúc Markdown ("# …", "> …") được hiển thị như văn bản, không phải tiêu đề. */
const plain = (text: string) =>
  text
    .split(/\r?\n/)
    .map((line) => line.replace(/^(\s*)([#>])/, "$1\\$2"))
    .join("\n")

export function renderNotebookMarkdown(entries: readonly NotebookEntry[], opts: { decisions: boolean; at: Date }): string {
  const { day, time } = vietnam(opts.at)
  const out = [
    "# Sổ ghi nhớ",
    "",
    `Xuất lúc ${time.slice(0, 2)}:${time.slice(2, 4)} ngày ${day.replaceAll("-", "/")} (giờ Việt Nam). ` +
      "File xuất là bản sao; xoá trong sổ không xoá file này.",
  ]
  for (const { group, name } of GROUPS) {
    if (group === "decision" && !opts.decisions) continue
    out.push("", `## ${name}`)
    const of = entries.filter((e) => e.group === group)
    if (of.length === 0) out.push("", "(trống)")
    for (const e of of) out.push("", `### ${heading(e)}`, "", plain(e.detail))
  }
  return out.join("\n") + "\n"
}

/** so-ghi-nho-DD-MM-YYYY.md; nếu đã bị dùng thì thêm giờ; nếu vẫn bị dùng thì không có (một file đã tồn tại không bao giờ bị thay). */
export function exportFileName(at: Date, taken: (name: string) => boolean): string | undefined {
  const { day, time } = vietnam(at)
  return [`so-ghi-nho-${day}.md`, `so-ghi-nho-${day}-${time}.md`].find((name) => !taken(name))
}

const WRITE_TIMEOUT_MS = 5_000

async function withTimeout<T>(write: () => Promise<T>): Promise<T> {
  let timer: ReturnType<typeof setTimeout> | undefined
  const timeout = new Promise<never>((_, reject) => {
    timer = setTimeout(() => reject(new Error(`ghi file quá ${WRITE_TIMEOUT_MS / 1000} giây`)), WRITE_TIMEOUT_MS)
  })
  try {
    return await Promise.race([write(), timeout])
  } finally {
    clearTimeout(timer)
  }
}

/** Ghi bản xuất vào `dir`; "wx" từ chối một file xuất hiện trong lúc đó, nên không gì bị ghi đè. */
export async function writeNotebookExport(dir: string, text: string, at: Date): Promise<string> {
  return withTimeout(async () => {
    await mkdir(dir, { recursive: true })
    const name = exportFileName(at, (n) => existsSync(path.join(dir, n)))
    if (!name) throw new Error("đã có file xuất cùng tên trong giây này; thử lại sau một giây")
    const file = path.join(dir, name)
    await writeFile(file, text, { encoding: "utf8", flag: "wx", mode: 0o600 })
    return file
  })
}

// --- #346: mỗi nhóm một thư mục, mỗi mục một file Markdown, một trang mục lục ---

/** Một file của bản xuất dạng thư mục: đường dẫn của nó dưới gốc bản xuất (phân tách bằng `/`) và nội dung của nó. */
export interface ExportFile {
  path: string
  text: string
}

/** ASCII, chữ thường, `-` giữa các từ, tối đa 50 ký tự: một tên file mà mọi OS và editor đều nhận. */
export const slug = (text: string) =>
  text
    .normalize("NFD")
    .replace(/\p{M}/gu, "")
    .replace(/đ/g, "d")
    .replace(/Đ/g, "D")
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-+|-+$/g, "")
    .slice(0, 50)
    .replace(/-+$/, "") || "muc"

/** Một giá trị YAML: số thì giữ nguyên, chuỗi ở dạng ngoặc kép của JSON, mà YAML đọc y như vậy. */
const yaml = (value: string | number) => (typeof value === "number" ? String(value) : JSON.stringify(value))

/** Luận điểm theo mã (mỗi đối tượng một luận điểm), quyết định theo "d<id>-…", phần còn lại theo id có đệm số 0: sắp xếp giống trong ứng dụng. */
const entryName = (e: NotebookEntry) => (e.group === "thesis" || e.group === "decision" ? slug(e.title) : `${String(e.id).padStart(3, "0")}-${slug(e.title)}`)

/**
 * Notebook dưới dạng một thư mục, để đọc và sửa bằng tay (#346): `README.md` liệt kê mọi mục theo nhóm, và
 * mỗi nhóm có một thư mục với mỗi mục một file. Một file bắt đầu bằng frontmatter (name, description,
 * type, id, version, state, created), rồi tới cùng nội dung như bản xuất một file. Giống file đó, nó là một
 * bản sao, không bao giờ được đọc ngược vào store: phiên bản hiện tại của mỗi mục còn hiệu lực, quyết định chỉ khi được yêu cầu.
 */
export function renderNotebookFolder(entries: readonly NotebookEntry[], opts: { decisions: boolean; at: Date }): ExportFile[] {
  const { day, time } = vietnam(opts.at)
  const files: ExportFile[] = []
  const index = [
    "# Sổ ghi nhớ",
    "",
    `Xuất lúc ${time.slice(0, 2)}:${time.slice(2, 4)} ngày ${day.replaceAll("-", "/")} (giờ Việt Nam). ` +
      "Thư mục xuất là bản sao: sửa ở đây không đổi sổ, xoá trong sổ không xoá các file này.",
  ]
  for (const { group, name, folder } of GROUPS) {
    if (group === "decision" && !opts.decisions) continue
    index.push("", `## ${name}`, "")
    const of = entries.filter((e) => e.group === group)
    if (of.length === 0) index.push("(trống)")
    const taken = new Set<string>()
    for (const e of of) {
      let base = entryName(e)
      for (let n = 2; taken.has(base); n++) base = `${entryName(e)}-${n}`
      taken.add(base)
      const file = `${folder}/${base}.md`
      const front = [
        "---",
        `name: ${yaml(heading(e))}`,
        `description: ${yaml(e.title)}`,
        `type: ${yaml(group)}`,
        `id: ${yaml(e.id)}`,
        ...(e.version !== undefined ? [`version: ${yaml(e.version)}`] : []),
        ...(e.state ? [`state: ${yaml(e.state)}`] : []),
        `created: ${yaml(e.createdAt)}`,
        "---",
      ]
      files.push({ path: file, text: [...front, "", `# ${plain(heading(e))}`, "", plain(e.detail)].join("\n") + "\n" })
      index.push(`- [${heading(e).replace(/[[\]]/g, "\\$&")}](${file})`)
    }
  }
  return [{ path: "README.md", text: index.join("\n") + "\n" }, ...files]
}

/** so-ghi-nho-DD-MM-YYYY/; nếu đã bị dùng thì thêm giờ; nếu vẫn bị dùng thì không có (một thư mục đã tồn tại không bao giờ bị ghi vào). */
export const exportFolderName = (at: Date, taken: (name: string) => boolean) =>
  exportFileName(at, (name) => taken(name.replace(/\.md$/, "")))?.replace(/\.md$/, "")

/**
 * Ghi một bản xuất dạng thư mục vào `dir`. Gốc của nó được tạo ở đây, riêng tư với người dùng như file đơn; một
 * gốc xuất hiện trong lúc đó bị từ chối, không bao giờ bị ghi vào. Một lỗi sẽ xóa những gì lần gọi này đã ghi,
 * để một bản xuất dở dang không bao giờ bị coi là một bản trọn vẹn.
 */
export async function writeNotebookFolderExport(dir: string, files: readonly ExportFile[], at: Date): Promise<string> {
  return withTimeout(async () => {
    await mkdir(dir, { recursive: true })
    const name = exportFolderName(at, (n) => existsSync(path.join(dir, n)))
    if (!name) throw new Error("đã có thư mục xuất cùng tên trong giây này; thử lại sau một giây")
    const root = path.join(dir, name)
    // Không đệ quy: EEXIST khi một lần xuất khác đã lấy tên này trong lúc đó.
    await mkdir(root, { mode: 0o700 })
    try {
      for (const file of files) {
        const target = path.join(root, ...file.path.split("/"))
        await mkdir(path.dirname(target), { recursive: true, mode: 0o700 })
        await writeFile(target, file.text, { encoding: "utf8", flag: "wx", mode: 0o600 })
      }
    } catch (error) {
      await rm(root, { recursive: true, force: true }).catch(() => {})
      throw error
    }
    return root
  })
}

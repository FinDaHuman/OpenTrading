import { afterAll, beforeAll, describe, expect, test } from "bun:test"
import { mkdir, mkdtemp, rm, writeFile } from "node:fs/promises"
import os from "node:os"
import path from "node:path"
import { FileIndex, indexFiles, matchPaths, WorkspaceIndex } from "../src/core/fs/file-index"

let base: string

async function tree(root: string) {
  await mkdir(path.join(root, "src", "tui"), { recursive: true })
  await mkdir(path.join(root, "node_modules", "pkg"), { recursive: true })
  await mkdir(path.join(root, "build"), { recursive: true })
  await writeFile(path.join(root, "README.md"), "x")
  await writeFile(path.join(root, "báo-cáo.md"), "x")
  await writeFile(path.join(root, "src", "app.ts"), "x")
  await writeFile(path.join(root, "src", "tui", "transcript.tsx"), "x")
  await writeFile(path.join(root, "node_modules", "pkg", "index.js"), "x")
  await writeFile(path.join(root, "build", "out.js"), "x")
  await writeFile(path.join(root, ".env"), "KEY=1")
}

const git = (cwd: string, ...args: string[]) => Bun.spawnSync(["git", ...args], { cwd, stdout: "ignore", stderr: "ignore" }).exitCode

beforeAll(async () => {
  base = await mkdtemp(path.join(os.tmpdir(), "ot-file-index-"))
  // Cây thư mục thường (không phải git) mà nhiều test đọc: được tạo ở đây, không phải bởi test nào chạy trước.
  await tree(path.join(base, "plain"))
})
afterAll(async () => {
  await rm(base, { recursive: true, force: true })
})

describe("indexFiles", () => {
  test("in a git repository: tracked and untracked files, .gitignore respected, names as they are", async () => {
    const root = path.join(base, "repo")
    await tree(root)
    await writeFile(path.join(root, ".gitignore"), "node_modules/\nbuild/\n")
    expect(git(root, "init", "-q")).toBe(0)
    git(root, "add", "README.md")
    const { paths } = await indexFiles(root)
    const rels = paths.map((p) => p.rel)
    expect(rels).toContain("README.md")
    // Chưa được track, và có tên tiếng Việt (git sẽ đặt nó trong dấu ngoặc kép nếu không có -z).
    expect(rels).toContain("báo-cáo.md")
    expect(rels).toContain("src/tui/transcript.tsx")
    // Các thư mục được suy ra từ đường dẫn file.
    expect(rels).toContain("src/")
    expect(rels).toContain("src/tui/")
    expect(rels.some((r) => r.startsWith("node_modules") || r.startsWith("build"))).toBe(false)
    // Các key file không bao giờ được gợi ý.
    expect(rels).not.toContain(".env")
  })

  test("outside git: the glob_files walk (package folders pruned, no secrets)", async () => {
    const root = path.join(base, "plain")
    await tree(root)
    const rels = (await indexFiles(root)).paths.map((p) => p.rel)
    expect(rels).toContain("báo-cáo.md")
    expect(rels).toContain("src/app.ts")
    expect(rels.some((r) => r.startsWith("node_modules"))).toBe(false)
    expect(rels).not.toContain(".env")
  })
})

describe("matchPaths", () => {
  test("name prefix first, then name, then path, then letters in order; accents ignored", async () => {
    const root = path.join(base, "plain")
    const { paths } = await indexFiles(root)
    expect(matchPaths(paths, "trans").map((p) => p.rel)[0]).toBe("src/tui/transcript.tsx")
    expect(matchPaths(paths, "bao-cao").map((p) => p.rel)).toEqual(["báo-cáo.md"])
    expect(matchPaths(paths, "stt").map((p) => p.rel)).toContain("src/tui/transcript.tsx")
    expect(matchPaths(paths, "zzz")).toEqual([])
  })

  test("an empty query lists the top level; `dir/` lists that folder, folders first", async () => {
    const { paths } = await indexFiles(path.join(base, "plain"))
    const top = matchPaths(paths, "").map((p) => p.rel)
    expect(top).toContain("src/")
    expect(top).toContain("README.md")
    expect(top).not.toContain("src/app.ts")
    expect(matchPaths(paths, "src/").map((p) => p.rel)).toEqual(["src/tui/", "src/app.ts"])
  })
})

test("FileIndex builds once, then again only when stale", async () => {
  const index = new FileIndex(path.join(base, "plain"))
  expect(index.current()).toEqual([])
  await index.refresh()
  const first = index.current()
  expect(first.length).toBeGreaterThan(0)
  await writeFile(path.join(base, "plain", "moi.md"), "x")
  await index.refresh()
  expect(index.current()).toBe(first)
  await index.refresh(Date.now() + 10_000)
  expect(index.current().map((p) => p.rel)).toContain("moi.md")
})

test("#345: @ finds files in /add-dir folders too, by absolute path; a root added later is indexed on refresh", async () => {
  const main = await mkdtemp(path.join(os.tmpdir(), "ot-idx-main-"))
  const extra = await mkdtemp(path.join(os.tmpdir(), "ot-idx-extra-"))
  await writeFile(path.join(main, "bao-cao.md"), "a")
  await writeFile(path.join(extra, "du-lieu-fpt.csv"), "b")
  const roots = [main]
  const index = new WorkspaceIndex(() => roots)
  await index.refresh()
  expect(matchPaths(index.current(), "fpt", 10)).toEqual([])
  roots.push(extra) // /add-dir
  expect(await index.refresh()).toBe(true)
  const hit = matchPaths(index.current(), "fpt", 10)
  expect(hit.map((p) => p.rel)).toEqual([`${extra.split(path.sep).join("/")}/du-lieu-fpt.csv`])
  // Root đầu tiên giữ các đường dẫn tương đối của nó.
  expect(matchPaths(index.current(), "bao-cao", 10).map((p) => p.rel)).toEqual(["bao-cao.md"])
  // Cùng bản build, cùng mảng: không ánh xạ lại mỗi lần nhấn phím.
  expect(index.current()).not.toBe(index.current()) // được nối lại mỗi lần gọi…
  expect(index.current()[1]).toBe(index.current()[1]) // …nhưng các mục thêm vào được cache
  // Thư mục của nó được liệt kê theo đường dẫn tuyệt đối, như khi gõ sau @ (dấu gạch chéo nào cũng được).
  const abs = extra.split(path.sep).join("/")
  expect(matchPaths(index.current(), `${abs}/`, 10).map((p) => p.rel)).toEqual([`${abs}/du-lieu-fpt.csv`])
  expect(matchPaths(index.current(), `${extra}${path.sep}`, 10).map((p) => p.rel)).toEqual([`${abs}/du-lieu-fpt.csv`])
  // Một truy vấn khớp với những gì nằm dưới root, không bao giờ khớp đường dẫn của chính root (vì mọi file ở đó đều sẽ khớp).
  expect(matchPaths(index.current(), "ot-idx-extra", 10)).toEqual([])
  expect(matchPaths(index.current(), "src/", 10)).toEqual([])
  roots.pop()
  expect(matchPaths(index.current(), "fpt", 10)).toEqual([])
  await rm(main, { recursive: true, force: true })
  await rm(extra, { recursive: true, force: true })
})

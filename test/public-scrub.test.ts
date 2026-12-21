import { expect, test } from "bun:test"
import { readdirSync, readFileSync, statSync } from "node:fs"
import path from "node:path"

/**
 * Repository là public: comment và tài liệu có thể so sánh hành vi với Claude Code, nhưng
 * không bao giờ trích dẫn mã nguồn nội bộ của nó (đường dẫn file, symbol, hằng số), và không bao giờ chứa
 * các thư mục cục bộ của một lập trình viên.
 */
const ROOT = path.join(import.meta.dir, "..")
const DIRS = ["src", "test", "scripts", "prompts", "agents", "skills", "docs", "handbook", "examples", "resources", ".github"]
const TEXT = /\.(ts|tsx|md|json|ya?ml|py)$/

/** Ở bất kỳ đâu trong cây thư mục. */
const ALWAYS = [/\bCLAUDE_CODE_[A-Z0-9_]+/, /\b[A-Z]:[\\/]VsCode[\\/]/i]

/** Sau "Claude Code" trên một dòng. */
const NEAR_CLAUDE_CODE = [
  /\b[\w./*-]+\.tsx?\b/, // một file mã nguồn
  /\b(?:components|services|utils)\//, // một thư mục mã nguồn
  /\b[a-z]+(?:[A-Z][a-z0-9]+)+\b/, // một symbol dạng lowerCamelCase
  /\b[A-Z][A-Z0-9]*_[A-Z0-9_]+\b/, // một hằng số dạng UPPER_CASE
  /\b[A-Z]\w+(?:Tool|Dialog|Footer)\b/, // một class component hoặc tool
]
/** Các tên public mà các quy tắc trên nếu không có danh sách này sẽ bắt nhầm. */
const ALLOWED = ["mcpServers", "ultracode", "ultradesk"]

function files(dir: string): string[] {
  let names: string[]
  try {
    names = readdirSync(dir)
  } catch {
    return []
  }
  return names.flatMap((name) => {
    const full = path.join(dir, name)
    if (name === "node_modules") return []
    return statSync(full).isDirectory() ? files(full) : TEXT.test(name) ? [full] : []
  })
}

function offenders(): string[] {
  const roots = readdirSync(ROOT).filter((n) => n.endsWith(".md")).map((n) => path.join(ROOT, n))
  const all = [...roots, ...DIRS.flatMap((d) => files(path.join(ROOT, d)))].filter((f) => f !== import.meta.path)
  const found: string[] = []
  for (const file of all) {
    readFileSync(file, "utf8")
      .split("\n")
      .forEach((raw, i) => {
        const line = ALLOWED.reduce((s, word) => s.replaceAll(word, ""), raw)
        const where = `${path.relative(ROOT, file)}:${i + 1}`
        for (const rule of ALWAYS) if (rule.test(line)) found.push(`${where} ${rule}`)
        // Những gì theo sau cái tên là điều mà comment gán cho nó.
        const at = line.indexOf("Claude Code")
        if (at >= 0) for (const rule of NEAR_CLAUDE_CODE) if (rule.test(line.slice(at))) found.push(`${where} ${rule}`)
      })
  }
  return found
}

test("no internal Claude Code source references or local folders in the public tree", () => {
  expect(offenders()).toEqual([])
})

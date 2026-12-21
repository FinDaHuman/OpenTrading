import { readdirSync, statSync } from "node:fs"
import path from "node:path"

/** Mọi session đã lưu dưới `root`, không tính file index. */
export function sessionFiles(root: string): string[] {
  return readdirSync(root).flatMap((name) => {
    const full = path.join(root, name)
    return statSync(full).isDirectory() ? sessionFiles(full) : name.endsWith(".jsonl") && name !== "index.jsonl" ? [full] : []
  })
}

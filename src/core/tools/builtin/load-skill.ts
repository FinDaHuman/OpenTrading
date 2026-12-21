import { z } from "zod"
import { availableSkills } from "../../skills/catalog"
import { readSkillFile } from "../../skills/loader"
import type { Skill } from "../../skills/schema"
import { matchToolPattern } from "../patterns"
import { LOADED_PREFIX } from "../search"
import type { ToolDef } from "../types"

/**
 * Các skill mà model có thể tự nạp: phần thân của nhóm always đã nằm trong prompt, các skill manual là của người dùng.
 * Khi có `tools`, cũng bỏ những skill mà catalog ẩn đi vì thiếu requires_tools (load_skill từ chối chúng).
 */
export function loadableSkillNames(skills: Skill[], tools?: ReadonlySet<string>): string[] {
  return (tools ? availableSkills(skills, tools) : skills).filter((s) => s.activation === "auto").map((s) => s.name)
}

/**
 * Nạp skill dần dần: system prompt liệt kê các skill (tên + khi nào dùng), phần thân
 * chỉ được lấy khi model quyết định cần đến nó. `file` đọc một file hỗ trợ bên trong
 * thư mục riêng của skill (bảng, checklist) — không gì nằm ngoài thư mục đó.
 */
export function loadSkillTool(
  skills: () => Skill[],
  /** Các tool hoãn nạp (tool-search); những tool mà một skill dùng sẽ được nạp cùng với nó. */
  deferrable: () => string[] = () => [],
  /** Mọi tên tool đã đăng ký: một skill thiếu requires_tools sẽ bị ẩn, và ở đây vẫn bị ẩn. */
  available?: () => ReadonlySet<string>,
): ToolDef<{ name: string; file?: string }> {
  return {
    name: "load_skill",
    description:
      "Loads the detailed instructions of a skill listed in <skill_catalog>, then follow them. " +
      "Use when: a skill hint matches the question, or you see this task needs a skill's procedure. " +
      "Do not load a skill whose full text is already in the system prompt (always group) or one the user has not switched on (manual group) — the call fails. " +
      "The optional file parameter reads an extra file inside the skill's folder, when the skill's instructions mention it.",
    input: z.object({
      name: z.string().describe("Skill name from the list, e.g. devil-advocate"),
      file: z.string().optional().describe("Relative path of the extra file inside the skill folder"),
    }),
    readOnly: true,
    summarize: (input) => `load_skill ${input.name}${input.file ? ` · ${input.file}` : ""}`,
    async execute({ name, file }) {
      const skill = skills().find((s) => s.name === name)
      if (!skill) {
        const names = loadableSkillNames(skills()).join(", ")
        throw new Error(`No skill "${name}". Available skills: ${names || "none"}.`)
      }
      if (skill.activation === "manual") throw new Error(`Skill "${name}" can only be switched on by the user (/skill ${name}).`)
      // Catalog ẩn một skill như vậy; dù có gọi tên nó thì cũng không được nạp các chỉ dẫn mà
      // tool của chúng không có mặt.
      const tools = available?.()
      const missing = tools ? (skill.requires_tools ?? []).filter((t) => !tools.has(t) && matchToolPattern(t, tools).length === 0) : []
      if (missing.length > 0) {
        throw new Error(`Skill "${name}" is off because tools are missing: ${missing.join(", ")} (the MCP server is not connected or lacks the tool; see /mcp).`)
      }
      if (file) return readSkillFile(skill, file)
      // Một skill là một gói chỉ dẫn + các tool mà chúng dùng: nạp luôn các tool đó, để
      // model có thể làm theo skill mà không cần tool_search trước. Đặt ở dòng đầu, để
      // agent loop vẫn thấy nó khi phần thân dài bị cắt.
      const pool = deferrable()
      const wanted = skill.uses_tools ?? skill.requires_tools ?? []
      const preload = [...new Set(wanted.flatMap((p) => matchToolPattern(p, pool)))]
      const loaded = preload.length > 0 ? `${LOADED_PREFIX}${preload.join(", ")}\n` : ""
      return `${loaded}Skill folder: ${skill.dir}\n\n${skill.body}`
    },
  }
}

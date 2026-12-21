import { z } from "zod"

/**
 * Frontmatter của SKILL.md — bố cục Agent Skills mà Claude Code, Codex và Cursor dùng chung
 * (bắt buộc `name` + `description`), cộng thêm vài trường của OpenTrading để định tuyến tài chính.
 */
export const SkillFrontmatter = z.object({
  name: z
    .string()
    .regex(/^[a-z0-9][a-z0-9-]{0,63}$/, "chỉ gồm chữ thường, số, gạch ngang; tối đa 64 ký tự"),
  description: z.string().min(1, "không được để trống"),
  /** Khi nào model nên chọn skill này. Mô tả mơ hồ thì không bao giờ được chọn. */
  when_to_use: z.string().optional(),
  /**
   * Các từ tiếng Việt chỉ dùng cho định tuyến mềm (catalog.ts matchSoft), không bao giờ gửi cho model:
   * description viết bằng tiếng Anh (rẻ hơn mỗi request) trong khi người dùng hỏi bằng tiếng Việt.
   */
  match_text: z.string().optional(),
  /**
   * auto: được liệt kê trong danh mục, model nạp nó khi liên quan (mặc định)
   * always: phần thân luôn nằm trong system prompt (giữ những skill này ít và ngắn)
   * manual: không được liệt kê; chỉ người dùng bật nó bằng /skill <name>
   */
  activation: z.enum(["auto", "always", "manual"]).default("auto"),
  /** Định tuyến trước tất định (HarnessPlan §5.3 L1): từ khóa gợi ý skill cho một lượt. */
  triggers: z.object({
    keywords: z.array(z.string()).default([]),
    /** Các loại trừ theo ý định chỉ ảnh hưởng tới gợi ý tự động; không có nghĩa là không loại trừ gì. */
    exclude_keywords: z.array(z.string()).optional(),
  }).optional(),
  /**
   * Cổng chặn: ẩn skill trừ khi tất cả các tool này đều có sẵn. Chỉ giữ một đến ba
   * tool mà skill không thể hoạt động nếu thiếu — mỗi mục thừa là thêm một cách làm nó bị ẩn.
   */
  requires_tools: z.array(z.string()).optional(),
  /**
   * Các tool được nạp cùng skill (các tool trì hoãn trở thành gọi được mà không cần tool_search).
   * Chỉ tool đọc; tool ghi vẫn nằm sau tool_search. Không đặt: dùng requires_tools.
   */
  uses_tools: z.array(z.string()).optional(),
  version: z.union([z.string(), z.number()]).transform(String).optional(),
})

export type SkillFrontmatter = z.infer<typeof SkillFrontmatter>

export type SkillSource = "project" | "user" | "bundled"

export interface Skill extends SkillFrontmatter {
  body: string
  /** Thư mục chứa SKILL.md và mọi file hỗ trợ. */
  dir: string
  source: SkillSource
}

export interface SkillProblem {
  file: string
  source: SkillSource
  error: string
}

/**
 * Tách `---\nyaml\n---\nbody` và kiểm tra YAML theo `schema` (skill, định nghĩa
 * agent). Lỗi là một dòng dễ đọc.
 */
export function parseFrontmatter<T>(text: string, schema: z.ZodType<T>): { meta: T; body: string } {
  const normalised = text.replace(/^﻿/, "").replace(/\r\n/g, "\n")
  const match = normalised.match(/^---\n([\s\S]*?)\n---\n?([\s\S]*)$/)
  if (!match) throw new Error("thiếu frontmatter (--- ... ---) ở đầu file")
  let data: unknown
  try {
    data = Bun.YAML.parse(match[1]!)
  } catch (error) {
    throw new Error(`YAML không hợp lệ: ${error instanceof Error ? error.message : String(error)}`)
  }
  const parsed = schema.safeParse(data ?? {})
  if (!parsed.success) {
    const issue = parsed.error.issues[0]!
    throw new Error(`trường "${issue.path.join(".") || "?"}": ${issue.message}`)
  }
  return { meta: parsed.data, body: match[2]!.trim() }
}

export const parseSkill = (text: string) => parseFrontmatter(text, SkillFrontmatter)

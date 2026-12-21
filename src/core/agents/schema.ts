import { z } from "zod"
import { EFFORT_LEVELS } from "../effort"
import { parseFrontmatter, type SkillSource } from "../skills/schema"

/**
 * Một loại agent: `<name>.md` có frontmatter (.claude/agents/*.md của Claude Code). Phần thân
 * là chỉ dẫn riêng của agent, được thêm vào system prompt của subagent.
 */
export const AgentFrontmatter = z.object({
  name: z.string().regex(/^[a-z0-9][a-z0-9-]{0,63}$/, "chỉ gồm chữ thường, số, gạch ngang; tối đa 64 ký tự"),
  /** Khi nào agent chính nên chọn loại này; hiển thị trong phần mô tả của spawn_subagent. */
  description: z.string().min(1, "không được để trống"),
  /**
   * Các tool nó được dùng, dưới dạng pattern (`current_time`, `opentrading/vn_*`, `*news*`). Không có hoặc
   * `*`: mọi tool mà một subagent có thể có. `@chi-doc`: chỉ các tool chỉ đọc (dùng riêng, hoặc
   * thu hẹp các pattern đi kèm).
   */
  tools: z.array(z.string()).optional(),
  /** Các pattern bị loại bỏ sau `tools`. */
  disallowedTools: z.array(z.string()).optional(),
  /** Model riêng của nó; cả hai đều không đặt = config subagents, rồi đến model của session. */
  provider: z.string().optional(),
  model: z.string().optional(),
  /** Số request tới model mỗi lần chạy (mặc định 8). */
  maxSteps: z.number().int().min(1).max(30).optional(),
  /** Mức reasoning effort (low…max); không đặt = config subagents.effort, rồi đến effort. */
  effort: z.enum(EFFORT_LEVELS).optional(),
  /** false: không có trong danh sách loại của spawn_subagent (chỉ gọi theo tên); vẫn gọi được bằng tên. */
  listed: z.boolean().optional(),
}).refine((a) => !a.provider || a.model, { path: ["model"], message: "có provider thì phải ghi cả model" })

export type AgentFrontmatter = z.infer<typeof AgentFrontmatter>

export interface AgentDefinition extends AgentFrontmatter {
  body: string
  file: string
  source: SkillSource
  /** Có một định nghĩa cùng tên với độ ưu tiên thấp hơn (định nghĩa này thắng). */
  overrides?: SkillSource
}

export interface AgentProblem {
  file: string
  source: SkillSource
  error: string
}

export const parseAgent = (text: string) => parseFrontmatter(text, AgentFrontmatter)

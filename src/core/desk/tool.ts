import { z } from "zod"
import { loadConfig, saveConfig, type Config } from "../config"
import type { Effort } from "../effort"
import type { PermissionMode } from "../permission/mode"
import type { ToolDef } from "../tools/types"
import type { DeskApprovals, DeskDecision } from "./approval"
import type { DeskEngine } from "./engine"
import type { DeskOptIn } from "./keyword"
import { cleanLabel } from "./sanitize"
import { deskSettings } from "./settings"
import { DESK_SIZES, type DeskSize, type Estimate, type Playbook } from "./types"

export const DESK_RUN = "desk_run"

export interface DeskToolDeps {
  engine: DeskEngine
  approvals: DeskApprovals
  playbooks: () => Playbook[]
  /** Cách request hiện tại chủ động bật chạy desk; undefined = không bật. */
  optIn: () => DeskOptIn | undefined
  mode: () => PermissionMode
  config?: () => Promise<Config>
  /** Các mức effort của model mà agent desk dùng, cho thẻ phê duyệt (runtime: deskEffortLevels trên catalog). */
  effortLevels?: (config: Config) => Promise<Effort[] | undefined>
}

/** Mỗi playbook một key (sang-loc → sang_loc) chứa các args có kiểu của nó, cộng với size. */
type Input = { size?: DeskSize } & Record<string, unknown>

/** Key đầu vào của một playbook: tên của nó với dấu _ (sang-loc → sang_loc). */
export const keyOf = (name: string) => name.replace(/-/g, "_")

/** Playbook mà lời gọi đã chọn (đúng một key được đặt) và các tham số của nó. */
export function chosen(playbooks: Playbook[], input: Input): { playbook: Playbook; args: unknown } {
  const set = playbooks.filter((p) => input[keyOf(p.meta.name)] !== undefined && input[keyOf(p.meta.name)] !== null)
  if (set.length !== 1) {
    throw new Error(`Fill exactly one playbook (one of: ${playbooks.map((p) => keyOf(p.meta.name)).join(", ") || "none"}); each key holds that playbook's arguments.`)
  }
  return { playbook: set[0]!, args: input[keyOf(set[0]!.meta.name)] }
}

function describe(playbooks: Playbook[]) {
  const lines = playbooks.map((p) => `- ${keyOf(p.meta.name)}: ${p.meta.whenToUse.replace(/\s+/g, " ").trim()}`)
  return [
    "Runs an ultradesk playbook: many research subagents on a fixed script (parallel gathering, cross-checking, synthesis), in the background; the result arrives later in <thong_bao_desk>.",
    "Use when the user turned ultradesk on (keyword, /desk on, a playbook command) or clearly asks for a large study that fits a playbook; the user approves before it runs.",
    "Do not use when a few tool calls can answer: a run costs far more requests.",
    lines.length > 0 ? `Fill exactly one key, holding that playbook's arguments:\n${lines.join("\n")}` : "No playbooks yet.",
  ].join("\n")
}

/** Tóm tắt một dòng của các tham số cho thẻ phê duyệt. */
export function argsSummary(playbook: Playbook, args: unknown): string {
  if (playbook.meta.summarize) return cleanLabel(playbook.meta.summarize(args as never), 80)
  return cleanLabel(JSON.stringify(args ?? {}), 80)
}

/**
 * desk_run: agent chính khởi động một playbook. Thẻ phê duyệt sẽ hiện trừ khi request đã chủ động
 * bật (từ khóa, chế độ session, /<playbook>) VÀ playbook đã được phê duyệt với "không hỏi lại"
 * từ trước. Không có chủ động bật thì thẻ luôn hiện, dù permission mode là gì: khi đó tool chỉ
 * được khai báo vì lịch sử đã gọi nó trước đây, và model không được tự ý tiêu quota
 * của cả ngày.
 */
export function deskRunTool(deps: DeskToolDeps): ToolDef<Input> {
  const playbooks = deps.playbooks()
  // Args của mỗi playbook là một key có kiểu: provider (Gemini) và model thấy được schema thật.
  const shape = Object.fromEntries(playbooks.map((p) => [keyOf(p.meta.name), p.meta.args.optional().describe(`Run ${p.meta.name}`)]))
  return {
    name: DESK_RUN,
    description: describe(playbooks),
    input: z.object({
      ...shape,
      size: z.enum(DESK_SIZES as [DeskSize, ...DeskSize[]]).optional().describe("Size; empty = the user's setting"),
    }) as unknown as z.ZodType<Input>,
    readOnly: true,
    unlocked: true,
    timeoutMs: 0,
    // Chỉ request đã chủ động bật mới thấy nó (RunOptions.preload): không bao giờ có trong kết quả tool_search.
    onDemand: true,
    summarize: (input) => `${DESK_RUN}(${playbooks.filter((p) => input[keyOf(p.meta.name)] !== undefined).map((p) => p.meta.name).join(", ")})`,
    async prepare(input, ctx): Promise<DeskDecision> {
      const config = await (deps.config ?? loadConfig)()
      const settings = deskSettings(config)
      const { playbook, args } = chosen(playbooks, input)
      // Đồng thời kiểm tra các tham số: tham số sai được trả lại cho model trước khi hỏi bất kỳ ai.
      const estimates = {} as Record<DeskSize, Estimate>
      for (const size of DESK_SIZES) {
        const { agents, requests } = await deps.engine.estimate(playbook.meta.name, args, size)
        estimates[size] = { agents, requests }
      }
      const size = input.size ?? settings.size
      const optIn = deps.optIn()
      const approved = (config.desk?.approved ?? []).includes(playbook.meta.name)
      if (optIn && approved) return { run: true, size, effort: settings.effort, remember: false }
      const levels = await deps.effortLevels?.(config).catch(() => undefined)
      const decision = await deps.approvals.ask(
        {
          playbook: playbook.meta.name,
          description: playbook.meta.description,
          phases: playbook.meta.phases,
          summary: argsSummary(playbook, args),
          args,
          size,
          effort: settings.effort,
          estimates,
          warnRequests: settings.warnRequests,
          maxRequests: settings.maxRequests,
          model: settings.model?.model ? `${settings.model.provider ?? ""} · ${settings.model.model}`.replace(/^ · /, "") : "theo model của subagent",
          ...(levels ? { levels } : {}),
          reason: optIn ? "first-time" : "no-opt-in",
        },
        ctx.signal,
      )
      // ▸▸ auto với chủ động bật sẽ hỏi một lần cho mỗi playbook (Claude Code: chỉ ở lần khởi chạy workflow đầu tiên).
      return optIn && deps.mode() === "auto" && decision.run ? { ...decision, remember: true } : decision
    },
    async execute(input, ctx) {
      const decision = ctx.prepared as DeskDecision
      const { playbook, args } = chosen(playbooks, input)
      const name = playbook.meta.name
      if (!decision.run) return `The user did not allow playbook ${name} to run. Answer the usual way or ask the user what they want.`
      if (decision.remember) {
        await saveConfig((current) => ({ desk: { ...current.desk, approved: [...new Set([...(current.desk?.approved ?? []), name])] } }))
      }
      // Thẻ đề xuất desk.effort; chỉ một mức mà người dùng đã đổi ở đó mới thuộc về lần chạy này
      // (mức kế thừa sẽ đi theo desk.effort khi resume).
      const inherited = deskSettings(await (deps.config ?? loadConfig)()).effort
      const effort = decision.effort === inherited ? undefined : decision.effort
      const { id } = await deps.engine.start(name, args, { size: decision.size, effort })
      const estimate = await deps.engine.estimate(name, args, decision.size)
      return [
        `Started ultradesk run ${id}: playbook ${name}, size ${decision.size} (~${estimate.agents} agents, ~${estimate.requests} requests).`,
        "The run is in the background; the result will arrive in <thong_bao_desk>. Now just tell the user briefly that the run is going (follow it with /desk); do not redo the run's work yourself.",
      ].join("\n")
    },
  }
}

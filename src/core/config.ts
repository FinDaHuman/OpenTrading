import type { DeskSize } from "./desk/types"
import type { Effort, SavedEfforts } from "./effort"
import { configFile } from "./paths"
import type { ProviderId } from "./providers"
import { readJson, updateJson } from "./store"
import type { AutoModeConfig } from "./permission/auto/rules"
import type { OpenRouterRoutingConfig } from "./openrouter-routing"

export interface Config {
  provider?: ProviderId
  model?: string
  /**
   * Memory: "none" (default) or "notebook" (memory v5.1, memory.db). "file" is the removed legacy memory, read
   * as "notebook" (memoryChoiceOf) and written back by the TUI at startup. `cards`: suggestion cards (spec 007),
   * on unless false; only with the notebook.
   */
  memory?: { provider?: "none" | "file" | "notebook"; cards?: boolean; cardsAutoSave?: boolean }
  /** `exportDir`: folder inside the workspace for data results as `<ref>.json` (default: the session's temp folder). */
  results?: { exportDir?: string }
  /**
   * Permissions (core/permission): `allow` = "always allow" answers; `deny` / `ask` = rules the
   * user writes by hand (tool name with `*`, optional `pattern` on the path or command);
   * `defaultMode` = the mode a session starts in (default "read-only").
   */
  permissions?: {
    allow?: { tool: string; scope: string; pattern?: string }[]
    deny?: { tool: string; pattern?: string }[]
    ask?: { tool: string; pattern?: string }[]
    defaultMode?: "read-only" | "ask" | "auto"
    /** The one-time explanation of ▸▸ auto mode was shown. */
    autoAcknowledged?: boolean
  }
  /**
   * ▸▸ auto mode's classifier (core/permission/auto): its model (unset = the session's) and
   * the rule lists (environment / allow / soft_deny / hard_deny; "$defaults" keeps the built-in
   * ones). Read only from here, never from a project folder.
   */
  autoMode?: AutoModeConfig
  /**
   * Deferred tool loading. "auto" (default): deferrable tools (MCP and the optional built-in
   * ones: charts, web, watchlist…) are sent by name only, and loaded with
   * tool_search, once they would cost over 10% of the context or there are more than
   * `toolSearchMinTools` of them. "on": always defer. "off": send everything (capped at 128).
   */
  toolSearch?: "auto" | "on" | "off"
  /** Deferrable tool count above which "auto" defers. Default 40. */
  toolSearchMinTools?: number
  /**
   * "auto" (default): before a turn that would pass the threshold (`autoCompactPercent`), prune
   * old tool results and, if still needed, summarize the start of the conversation (1 request).
   * "off": only /compact does it.
   */
  autoCompact?: "auto" | "off"
  /**
   * Auto-compaction threshold, in % of the window minus a reserve for the answer
   * (min(output limit, 20k)). 50–95, default 95: about 93% of a 1M window.
   */
  autoCompactPercent?: number
  /**
   * Compaction while you are away (Claude Code's idle compaction): a conversation of at least
   * `minTokens` (default 200 000) left idle for `minutes` (default 15, 0 = off) is summarized in
   * the background (1 request), so the next message does not send it all again once the
   * provider's prompt cache has expired. Off when `autoCompact` is "off".
   */
  idleCompact?: { minutes?: number; minTokens?: number }
  /**
   * TUI details (default on): `tips`, a tip under the working row during long turns;
   * `terminalNotify`, a desktop notification when a turn ends or waits for you while the
   * terminal is in the background, and the tab progress ring. `scrollSpeed`: chat rows per
   * mouse-wheel notch (default 5); `scrollAcceleration`: speed up while the wheel spins fast
   * (1 row per slow notch, up to 6×) instead. `askEffort`: after a model with more than one
   * effort level is picked in /model, ask for the level before switching (default on).
   * `pasteBurst` (default off, #353): for a terminal without bracketed paste, an Enter that comes
   * inside keys typed faster than anyone types (a paste typed out by the terminal) adds a line
   * instead of sending, when more keys follow within 30 ms. Off by default until it is checked on
   * real terminals and with Telex/VNI input methods.
   * `thinking`: the model's reasoning in the chat, "collapsed" (default: one line, ctrl+o opens it),
   * "full" or "hidden". Only the screen; whether the model thinks is `efforts`.
   * `toolCalls`: "full" (default: a row per call) or "grouped" (one line per run of calls; failures
   * and calls that wait for you keep their row).
   */
  ui?: { tips?: boolean; terminalNotify?: boolean; scrollSpeed?: number; scrollAcceleration?: boolean; askEffort?: boolean; pasteBurst?: boolean; thinking?: "collapsed" | "full" | "hidden"; toolCalls?: "full" | "grouped" }
  /**
   * New versions (binary installs only): `check` (default on) looks up the latest release at most
   * once a day when the TUI opens and shows a toast to run `opentrading update`.
   * OPENTRADING_DISABLE_UPDATE_CHECK=1 turns it off too.
   */
  update?: { check?: boolean }
  /**
   * Saved sessions. `images` (default on): the images you attach are kept beside the session file
   * (`<session>.images/`, readable by you only where the OS has file modes), so `--resume` gives
   * them back to the model; off, the session keeps a placeholder in their place, as before (#344).
   */
  sessions?: { images?: boolean }
  /**
   * Cap, in tokens, on the context window used for the threshold and ctx %. Unset (default):
   * the model's whole window (models.dev `limit.input`, else `limit.context`). Gemini's free
   * tier takes at most 250k input tokens a minute, so a larger request always fails there:
   * set about 200000.
   */
  compactWindow?: number
  /**
   * Subagents (spawn_subagent). `maxConcurrent`: how many run at once, foreground and
   * background together (default 10, no upper cap); more wait for a slot. `provider` +
   * `model`: their model; unset = the session's. `"auto"` = the harness picks a small,
   * cheap tool-capable model among the connected providers (see model-pick.ts). `idleMs`:
   * a run with no progress (no events, not waiting on the user) for this long is stopped;
   * default 300000 (5 minutes), values below 1000 are ignored. `effort`: their reasoning
   * effort when the agent type sets none; unset = `effort` below.
   */
  subagents?: { maxConcurrent?: number; idleMs?: number; provider?: string; model?: string; effort?: Effort }
  /**
   * Reasoning effort per model (effort.ts savedEffort): provider id → model id → off | low |
   * medium | high | xhigh | max | "auto". Only levels the model takes are saved; a model with no
   * entry runs auto (or `effort` below when it has exactly that level).
   */
  efforts?: SavedEfforts
  /**
   * The older single effort for every model. Still read, for a model without its own entry in
   * `efforts`, but only where the model has exactly this level: it is never stepped down.
   */
  effort?: Effort
  /**
   * Model for side calls: provider-native search (web_search), reading a page against a
   * prompt (web_fetch) and the session title. Unset: the session's model. A cheap model saves quota.
   */
  webModel?: { provider?: string; model?: string }
  /** Off unless true: send search queries to the hosted Exa and Parallel MCP servers (third parties). */
  webSearchHostedMcp?: boolean
  /**
   * Model steps per turn (each step = one model call that may run several tools in
   * parallel). Default: unlimited — the turn ends when the model stops calling tools.
   * Set a number to cap it; the last step is then forced to answer. Subagents keep
   * their own per-type cap (`agents/*.md` maxSteps, default 8).
   */
  maxSteps?: number
  /**
   * Ultradesk (docs/desk.md): `size` small | medium | large | unrestricted (default small);
   * `maxAgents` hard cap per run (100); `maxConcurrent` agents of one run at once (3);
   * `maxRequests` hard cap of model requests per run (none); `warnRequests` warn above (150);
   * `effort` / `provider` + `model` for desk agents (default: as subagents); `keyword`
   * false turns the ultradesk keyword off; `alwaysOn` starts sessions in desk mode;
   * `staggerMs` cache stagger (3000, 0 = off); `approved` playbooks that run without the
   * approval card when the request opted in.
   */
  desk?: {
    size?: DeskSize
    maxAgents?: number
    maxConcurrent?: number
    maxRequests?: number
    warnRequests?: number
    effort?: Effort
    provider?: string
    model?: string
    keyword?: boolean
    alwaysOn?: boolean
    staggerMs?: number
    /** Playbooks approved with "không hỏi lại": an opted-in request runs them without the card. */
    approved?: string[]
  }
  /**
   * OpenRouter provider routing (openrouter-routing.ts): `routing` maps a model id to OpenRouter's
   * `provider` block (`order`, `allow_fallbacks`, `quantizations`, …); `"*"` applies to every
   * OpenRouter model and a model's own block wins key by key. Sent on every request to that
   * model: main agent, subagents, compaction, title, web side calls and the auto-mode reviewer.
   */
  openrouter?: {
    routing?: OpenRouterRoutingConfig
    /**
     * Claude models (`anthropic/…`) through OpenRouter's Anthropic Messages API, which carries native tool
     * deferral (tools/native-deferral.ts); on unless `false`, which goes back to Chat Completions.
     */
    messagesApi?: boolean
  }
  /** Extra workspace folders kept across sessions (`/add-dir <thư mục> --luu`). */
  workspace?: { dirs?: string[] }
  /**
   * The session's temp folder in %TEMP% (core/fs/scratch.ts); on unless `enabled: false`.
   * `warnMB`: the size warning under an answer (default 1024, 0 = never); `keepDays`: session
   * folders untouched this long are deleted at startup (default 30, 0 = never).
   */
  scratchpad?: { enabled?: boolean; warnMB?: number; keepDays?: number }
  /**
   * Shell tool. `sandbox` (default off, #352): every shell command runs in the OS sandbox with no
   * network, writing only in the workspace and the temp folder (bubblewrap on Linux, sandbox-exec on
   * macOS; Windows: not isolated, a warning only). Recommended with `--yolo`. Off by default because
   * it breaks commands that download or install, and on Linux it needs bubblewrap. Same as `--sandbox`.
   */
  shell?: { sandbox?: boolean }
}

export const loadConfig = () => readJson<Config>(configFile(), {})

/**
 * Merges `patch` into config.json. Read-modify-write runs in order within this process and
 * under a lock file across processes (file-lock.ts): concurrent saves of different keys all
 * land; the atomic rename in writeJson alone only prevents a half-written file.
 * A function patch is computed from the config as it is inside the lock: use it to change
 * part of a nested object (`(c) => ({ desk: { ...c.desk, approved } })`) without losing a
 * change saved since the caller last read the file.
 */
export function saveConfig(patch: Partial<Config> | ((current: Config) => Partial<Config>)): Promise<Config> {
  // A config.json that exists but cannot be read is refused, not replaced by the patch alone.
  return updateJson<Config>(configFile(), {}, (current) => ({ ...current, ...(typeof patch === "function" ? patch(current) : patch) }))
}

/** The memory the config names. The removed legacy memory ("file") is read as the notebook; anything else is off. */
export function memoryChoiceOf(config: Config): "none" | "notebook" {
  const provider = config.memory?.provider
  return provider === "notebook" || provider === "file" ? "notebook" : "none"
}

/** The suggestion-card switch of the notebook (spec 007): on unless set off. */
export const cardsSwitchOn = (config: Config) => config.memory?.cards !== false

/**
 * `memory.cardsAutoSave` (off unless true; issue #307, #309 C2): a constraint or style card whose rule is
 * itself the user's own words of this turn, verbatim (cards/check.ts `verbatim`), is saved at once instead of
 * waiting for the form. A rule the model reworded, and every lesson card, still waits for the user.
 */
export const cardsAutoSave = (config: Config) => config.memory?.cardsAutoSave === true

/** Suggestion cards are on: the notebook is chosen and its switch is not off. */
export const cardsEnabled = (config: Config) => memoryChoiceOf(config) === "notebook" && cardsSwitchOn(config)

/** The shell sandbox for this session: the `--sandbox` flag, or `shell.sandbox: true` in config. */
export const shellSandboxOn = (config: Config, flag?: boolean) => flag === true || config.shell?.sandbox === true

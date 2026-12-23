import type { CardDraft } from "./memory/cards/types"
import type { ModelMessage } from "ai"
import type { ClockSnapshot } from "./prompt/market-clock"
import type { FailureKind } from "./retry"
import type { ChartData } from "./tools/chart/data"
import type { Redaction, RedactItem } from "./memory/redaction/redact"

/**
 * Everything the agent loop tells a UI. Tool events are correlated by `callId`.
 * Core never imports UI code; the TUI (or a future daemon/web client) just consumes these.
 */
export type AgentEvent =
  | { type: "text-delta"; text: string }
  /** `step`: the model request (1, 2, …) that made the call; calls of one step run together. */
  | { type: "tool-start"; callId: string; name: string; label: string; input: unknown; step: number }
  | { type: "tool-end"; callId: string; ok: boolean; output: string; chart?: ChartData; durationMs: number }
  /** Informational: step limit reached, model without tool support… */
  | { type: "notice"; text: string }
  /**
   * The stop gate sent the model back and dropped the text of the last model request from
   * history (dropFinalText): a UI takes what it showed of that request off the screen, so the
   * user does not read two answers in a row. Text output (`ot -p`) and eval traces keep it.
   * `steps`: how many of the last model requests that is: 2 when the last one wrote nothing and the
   * text dropped is the preamble written beside the previous request's tool calls; 0 when the
   * connection dropped mid-request and that unfinished request's text is written again.
   */
  | { type: "retract"; steps: 0 | 1 | 2 }
  /** A suggestion card the final answer ended with, checked, before "done" (spec 007); the TUI gives it an id. */
  | { type: "card"; card: CardDraft }
  /**
   * Start of a main-agent turn: memory blocks were masked. `kept` replaces the history (masks the store
   * confirmed); `record` is what to write as one redact line; `temporary` says blocks were held in what is
   * sent only. Sent only when `record` or `temporary` has something.
   */
  | { type: "memory-redaction"; kept: ModelMessage[]; record: RedactItem[]; temporary?: Redaction["temporary"] }
  /**
   * A model request failed and is retried after `delayMs` (retry `attempt` of `max`); the
   * next attempt starts at `until` (epoch ms). Any later event means the wait is over.
   */
  | { type: "retry"; attempt: number; max: number; delayMs: number; until: number; label: string }
  /**
   * The turn failed; `done` still follows. `kind`: retry.ts's reading of the error, a stall,
   * or "tool-choice" (the model ignored a required final tool).
   */
  | { type: "error"; message: string; kind?: FailureKind | "stall" | "tool-choice" }
  /** One model request finished (every step, whether or not the provider reported usage). */
  /** One finished model request; `servedBy` = the upstream provider that answered, when the gateway says (OpenRouter). */
  | { type: "step"; servedBy?: string }
  /** Billed tokens of one model request (sent after each step that reported usage). */
  /**
   * Parts of `inputTokens` (always the whole prompt), each only when the provider reports it:
   * `cachedInputTokens` read from its prompt cache, `cacheWriteTokens` written to it, `noCacheTokens` neither.
   */
  | {
      type: "step-usage"
      inputTokens: number
      outputTokens: number
      cachedInputTokens?: number
      cacheWriteTokens?: number
      noCacheTokens?: number
      /** The tools the request declared, in the order sent: a change from the previous request is a full cache write (agent.ts sendOrder). */
      tools?: string[]
    }
  /**
   * The model is reasoning: progress for the stall timer and the subagent watchdog, and the words, when the
   * provider sends them, for a UI that shows them. `thought`: a reasoning block opened or closed.
   */
  | { type: "progress"; thought?: "start" | "end"; text?: string }
  /** Messages to append to history. Never contains a tool call without its result. */
  | {
      type: "done"
      messages: ModelMessage[]
      clock?: ClockSnapshot
      /**
       * `contextTokens`: context size after this turn (the provider's count, or chars/4 when it
       * gave none). `total`: billed tokens of every request in the turn, when reported.
       */
      usage?: { contextTokens: number; estimated: boolean; total?: { input: number; output: number } }
      /** How the turn ended. Hook-blocked turns count as completed. */
      outcome?: "completed" | "failed" | "aborted"
      /** The stop gate sent the model back this many times, and why (loop/stop-gate.ts). */
      recoveries?: { kind: string; attempt: number }[]
      /** Completed without an answer: the stop gate gave up (a notice says why). */
      unanswered?: boolean
      /** That turn's answer was written by the harness: the data it lacked, no figure (loop/failures.ts gapsAnswer). */
      fallback?: boolean
      /** Items the model left open in this turn's list when it answered (the list was retired). */
      retiredTodos?: number
      /** Tools whose data the turn did not get (loop/failures.ts). */
      dataGaps?: string[]
      /** Figures of the answer that no tool result held (stop-gate.ts ungroundedInTurn): measured only. */
      ungrounded?: string[]
      /** Harness markup taken out of the answer (loop/markup.ts): tag names, measured only. */
      markup?: string[]
    }

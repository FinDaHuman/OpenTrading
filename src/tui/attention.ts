import { writeSync } from "node:fs"
import type { CliRenderer, ProgramStatus } from "@opentui/core"

/**
 * Báo cho terminal biết agent đang làm gì, cho lúc người dùng đang nhìn sang cửa sổ khác
 * (attention.ts của opencode, notifications của codex, program status của Claude Code):
 *
 * - vòng tiến trình trên tab/taskbar (OSC 9;4) khi một lượt đang chạy, màu vàng khi nó chờ
 *   người dùng — chỉ trên các terminal đã biết là vẽ được nó, vì các terminal khác (iTerm2) hiển thị OSC 9 thành
 *   thông báo;
 * - trạng thái chương trình OSC 7501 (working / blocked / done), bị bỏ qua nơi không hỗ trợ;
 * - một thông báo desktop khi một lượt kết thúc, khi một yêu cầu chấp thuận hoặc câu hỏi đang chờ, hoặc khi một lượt
 *   thất bại — chỉ khi cửa sổ terminal không được focus, nhiều nhất một lần cho mỗi loại cho đến khi
 *   người dùng quay lại.
 *
 * Vòng tiến trình được xóa ở mọi lối thoát, nếu không Windows Terminal sẽ tiếp tục quay.
 */

export type AttentionKind = "done" | "error" | "approval" | "question"
export type Busy = "idle" | "working" | "permission" | "question"

export interface AttentionDeps {
  /** Byte thô gửi tới terminal (OSC 9;4). */
  write(sequence: string): void
  /** Một thông báo desktop; false khi terminal không nhận. */
  notify(message: string, title: string): boolean
  status(status: ProgramStatus): void
  /** Terminal có vẽ tiến trình OSC 9;4. */
  progress: boolean
}

const PROGRESS = { off: "\x1b]9;4;0;0\x07", working: "\x1b]9;4;3;0\x07", waiting: "\x1b]9;4;4;100\x07" } as const
const TITLE = "OpenTrading"

/** Các terminal vẽ OSC 9;4 (và không biến các OSC 9 khác thành thông báo). */
export function drawsProgress(env: NodeJS.ProcessEnv = process.env): boolean {
  return Boolean(env.WT_SESSION) || env.ConEmuANSI === "ON" || env.TERM_PROGRAM === "ghostty"
}

export class Attention {
  /** undefined cho đến khi terminal báo trạng thái focus: chưa biết thì coi như đang nhìn (không thông báo). */
  private focused: boolean | undefined
  private shown: keyof typeof PROGRESS = "off"
  private sent = new Set<AttentionKind>()

  constructor(
    private deps: AttentionDeps,
    private enabled: () => boolean,
  ) {}

  /** Việc agent đang làm lúc này; chỉ các thay đổi mới được gửi tới terminal. Khi tắt: luôn là idle. */
  setBusy(busy: Busy) {
    if (!this.enabled()) busy = "idle"
    const next = busy === "idle" ? "off" : busy === "working" ? "working" : "waiting"
    if (next !== this.shown && this.deps.progress) this.deps.write(PROGRESS[next])
    this.shown = next
    this.deps.status(
      busy === "idle"
        ? { state: "idle", app: "opentrading", title: TITLE }
        : busy === "working"
          ? { state: "working", app: "opentrading", title: TITLE }
          : { state: "blocked", kind: busy, app: "opentrading", title: TITLE },
    )
  }

  focus(focused: boolean) {
    this.focused = focused
    if (focused) this.sent.clear()
  }

  /**
   * Điều đáng để quay lại xem. Chỉ gửi khi đã biết cửa sổ đang ở nơi khác, một lần
   * cho mỗi loại cho đến khi focus quay lại; thông báo mà terminal không nhận sẽ được thử lại lần sau.
   */
  attention(kind: AttentionKind, message: string) {
    if (!this.enabled() || this.focused !== false || this.sent.has(kind)) return
    if (kind === "done" || kind === "error") this.deps.status({ state: kind, app: "opentrading", title: TITLE, message })
    if (this.deps.notify(message, TITLE)) this.sent.add(kind)
  }

  /** Khi thoát: không để vòng tiến trình nào còn quay, không để lại trạng thái nào. */
  clear() {
    if (this.shown !== "off" && this.deps.progress) this.deps.write(PROGRESS.off)
    this.shown = "off"
    this.deps.status({ state: "clear" })
  }
}

/** Terminal thật đứng sau một renderer. */
export function terminalAttention(renderer: CliRenderer, enabled: () => boolean): Attention {
  const progress = drawsProgress() && Boolean(process.stdout.isTTY)
  const attention = new Attention(
    {
      write: (sequence) => void process.stdout.write(sequence),
      notify: (message, title) => renderer.triggerNotification(message, title),
      status: (status) => {
        try {
          renderer.setProgramStatus(status)
        } catch {
          // Một báo cáo không hợp lệ hoặc không được hỗ trợ không bao giờ được làm hỏng app.
        }
      },
      progress,
    },
    enabled,
  )
  // Một lần crash hoặc process.exit sẽ bỏ qua đường thoát riêng của app: không bao giờ để vòng tiến trình còn quay.
  // Đồng bộ, vì một exit handler không còn được thêm lượt nào của event loop.
  if (progress)
    process.once("exit", () => {
      try {
        writeSync(1, PROGRESS.off)
      } catch {
        // stdout đã mất: không còn gì để xóa.
      }
    })
  return attention
}

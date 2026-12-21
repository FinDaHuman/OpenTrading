/**
 * Các permission mode (Shift+Tab xoay vòng giữa chúng, như trong Claude Code):
 * - `read-only` (‖ chỉ đọc, mặc định): thao tác đọc được chạy; một thao tác ghi file cục bộ hoặc lệnh shell sẽ hỏi
 *   mỗi lần, với "switch to ▸" là một trong các câu trả lời.
 * - `ask` (▸ sửa có hỏi): mọi thao tác ghi hoặc lệnh đều hỏi; "this session" bao phủ một thư mục.
 * - `auto` (▸▸ tự động): một bộ phân loại quyết định thay người dùng (permission/auto).
 * - `bypass` (▸▸▸ bỏ qua quyền, tương đương bypass permissions mode của Claude Code): không gì hỏi, cũng không có
 *   request tới bộ phân loại. Chỉ session khởi động với `--yolo` mới có; config và resume không bao giờ bật
 *   nó. Luật deny, luật ask, các lời gọi bị chặn và các scope chỉ người dùng quyết (file key, thư mục config
 *   của tool, ngoài workspace, loop guard) vẫn chặn hoặc hỏi.
 */

export type PermissionMode = "read-only" | "ask" | "auto" | "bypass"

export const MODE_LABEL: Record<PermissionMode, string> = {
  "read-only": "‖ chỉ đọc",
  ask: "▸ sửa có hỏi",
  auto: "▸▸ tự động",
  bypass: "▸▸▸ bỏ qua quyền",
}

/** Các flag khởi động session ở ▸▸▸ bypass (`--yolo` của Codex, tên dài của Claude Code). */
export const YOLO_FLAGS = ["--yolo", "--dangerously-skip-permissions"]

/** Mode kế tiếp cho Shift+Tab: ‖ → ▸ → ▸▸ (→ ▸▸▸ khi khởi động với --yolo) → ‖. */
export function cycleMode(mode: PermissionMode, opts: { auto?: boolean; bypass?: boolean } = {}): PermissionMode {
  const order: PermissionMode[] = ["read-only", "ask"]
  if (opts.auto !== false) order.push("auto")
  if (opts.bypass) order.push("bypass")
  return order[(order.indexOf(mode) + 1) % order.length] ?? "read-only"
}

/**
 * Mode mà session mở ra (config `permissions.defaultMode`). ▸▸ auto mà người dùng chưa bao giờ
 * đồng ý (đặt bằng tay, hoặc chọn trong /config) sẽ mở thành ▸ thay thế; sau đó TUI sẽ hỏi.
 */
export function startMode(permissions: { defaultMode?: string; autoAcknowledged?: boolean } | undefined): PermissionMode {
  const mode = permissions?.defaultMode
  if (mode === "auto") return permissions?.autoAcknowledged === true ? "auto" : "ask"
  return mode === "ask" ? "ask" : "read-only"
}

/** Dòng mode của reminder `<quyen_tep>`: những gì model có thể chờ đợi khi nó ghi. */
/**
 * `present`: các tool đã đăng ký (dòng ‖ chỉ nêu các tool ghi mà nó có). `profile`: một chương trình
 * gọi (`--profile machine`) nhận dòng ▸▸▸ ngắn: dòng dài nói với một người đã chọn
 * --yolo, và nó đi kèm mọi request của lượt (issue #309).
 */
export function modeNote(mode: PermissionMode, present?: ReadonlySet<string>, profile?: "terminal" | "machine"): string {
  if (mode === "read-only") {
    // Chỉ nêu các tool ghi mà registry có (`present`; không có nó thì nêu tất cả).
    const writers = ["write_file", "edit_file"].filter((name) => !present || present.has(name))
    if (writers.length === 0)
      return "Permission mode: ‖ read-only. Running commands (shell) needs the user's approval each time in a dialog, except commands that only compute numbers or only list workspace directories."
    return `Permission mode: ‖ read-only. Writing files (${writers.join(", ")}) and running commands (shell) need the user's approval each time in a dialog, except commands that only compute numbers or only list workspace directories; still call these tools when the user wants a file created or changed, rather than pasting the content into the answer.`
  }
  if (mode === "ask") return "Permission mode: ▸ ask before changes. The user approves every file write or command in a dialog (they may allow a whole folder, or one command, for the session)."
  if (mode === "bypass" && profile === "machine")
    return "Permission mode: ▸▸▸ bypass (the caller is a program): commands and write tools run immediately, nobody approves them. Do not delete or overwrite existing data, do not send data out, do not place real orders or move money; if refused, do not do the same thing another way."
  if (mode === "bypass")
    return "Permission mode: ▸▸▸ bypass. The user runs you with --yolo: file writes, commands and write tools run immediately, nobody approves them. So be careful yourself: do only what was asked, do not delete or overwrite existing data or send data out unless the user said so explicitly, and never place real orders or move money, even if asked. The user's block rules, key files, config folders (.git, .opentrading…) and anything outside the workspace still need the user; if refused, do not do the same thing another way."
  return "Permission mode: ▸▸ auto. The user chose to let you work continuously without asking at each step: a model approves each action on the user's behalf. Go ahead with the routine work the user asked for (reading, creating files in the workspace, running scripts you wrote). Do not delete or overwrite existing data or send data out unless the user said exactly that. Never place real orders or move money, even if asked. If an action is blocked, follow the instructions in the result: do not do the same thing with another tool, command or subagent; carry on with work that does not depend on it; if it is essential, stop, say why and let the user decide."
}

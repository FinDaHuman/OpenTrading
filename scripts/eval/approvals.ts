import type { PermissionGate } from "../../src/core/permission"

/**
 * Không ai trông một lần eval, và một gate không tương tác sẽ từ chối mọi lời gọi cần hỏi
 * trước khi bất kỳ bên trả lời nào biết đến nó, nên `web_fetch` sẽ thất bại ở mọi domain mới và lần chạy
 * sẽ đo một harness không đọc nổi một trang web.
 *
 * Những gì được qua là một danh sách, không phải "chỉ đọc": `read_file` cũng là chỉ đọc, và nó hỏi khi gặp đường dẫn
 * ngoài workspace, nơi một model không người trông không được phép chạm tới. Câu hỏi của loop guard
 * đến dưới tên của chính tool đó, với phạm vi riêng của nó, và bị từ chối như mọi câu khác.
 */
const ALLOWED_ONCE = new Set(["web_fetch"])
const LOOP_SCOPE = "lap-lai"

/** Trả lời mọi yêu cầu phê duyệt theo danh sách ở trên. Trả về hàm dùng để ngừng trả lời. */
export function answerUnattended(gate: PermissionGate, who: string) {
  gate.interactive = true
  const stop = gate.onChange((head) => {
    if (!head) return
    const allowed = ALLOWED_ONCE.has(head.tool) && head.scope !== LOOP_SCOPE && head.choices.includes("once")
    void gate.respond(head.id, allowed ? "once" : "deny", `${who}: không có người duyệt`)
  })
  return () => {
    stop()
    gate.interactive = false
  }
}

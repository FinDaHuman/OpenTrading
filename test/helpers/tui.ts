/**
 * Các lần chờ chịu được trên một máy đang bận.
 *
 * `waitFor` / `waitForFrame` của OpenTUI bỏ cuộc sau 20 frame (khoảng 0.33 s ở 60 fps), bất kể
 * `--timeout` là bao nhiêu. Khi mọi CPU đều bận (bun test --parallel), các lần đọc file như nạp skill
 * lúc khởi động mất vài giây, nên một bước chờ công việc đĩa hoặc mạng ở đó sẽ thất bại dù
 * app đúng. Hãy chờ công việc đó theo thời gian thực bằng `until`, rồi mới đọc màn hình.
 */

/** Resolve khi `check` thoả; throw sau `ms` thời gian thực. */
export async function until(check: () => boolean | Promise<boolean>, ms = 10_000, what = "the condition") {
  const end = Date.now() + ms
  while (!(await check())) {
    if (Date.now() > end) throw new Error(`timed out after ${ms} ms waiting for ${what}`)
    await new Promise((r) => setTimeout(r, 10))
  }
}

interface Capturable {
  renderer: { getSchedulerState(): { isRendering: boolean } }
  captureCharFrame(): string
}

interface Renders extends Capturable {
  renderOnce(): Promise<void>
}

/**
 * Frame đầu tiên, được render sau lời gọi này, hiển thị `text` (hoặc vượt qua check), trong vòng `ms`
 * thời gian thực; nếu không thì throw kèm frame cuối cùng. Render trước nghĩa là một check như "không còn
 * hiển thị X" không thể qua được trên frame từ trước khi thay đổi, và một lần chờ không bao giờ thành công sẽ thất bại
 * ngay tại đó thay vì đưa cho assertion kế tiếp một frame cũ.
 */
export async function renderedFrame(setup: Renders, text: string | ((frame: string) => boolean), ms = 5_000) {
  const ok = typeof text === "string" ? (f: string) => f.includes(text) : text
  const end = Date.now() + ms
  let frame = ""
  do {
    await new Promise((r) => setTimeout(r, 10))
    await setup.renderOnce()
    frame = setup.captureCharFrame()
    if (ok(frame)) return frame
  } while (Date.now() < end)
  throw new Error(`frame never showed ${typeof text === "string" ? JSON.stringify(text) : "the expected state"} in ${ms} ms:\n${frame}`)
}

/**
 * Frame hiện tại, được đọc khi không có lượt render nào đang chạy: đọc buffer trong lúc một lượt render đang giữ nó
 * sẽ thất bại với lỗi native `OutputBusy` (request render riêng của một spinner có thể bắt đầu bất cứ lúc nào).
 */
export async function captureIdle(setup: Capturable, ms = 5_000) {
  await until(() => !setup.renderer.getSchedulerState().isRendering, ms, "the renderer to finish a frame")
  return setup.captureCharFrame()
}

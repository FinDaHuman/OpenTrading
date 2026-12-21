import { ENTER_GRACE_MS, now, setClockForTests } from "../../src/tui/ui/clock"

/**
 * Đẩy đồng hồ của TUI vượt qua khoảng ân hạn Enter của một thẻ hoặc prompt vừa hiện (ui/clock.ts
 * `enterGrace`), thay vì ngủ chờ hết nó. Đồng hồ tiếp tục chạy từ đó; một file
 * gọi hàm này sẽ đặt nó lại bằng {@link realClock} sau mỗi test.
 */
export function pastEnterGrace() {
  const ahead = now() + ENTER_GRACE_MS
  const from = Date.now()
  setClockForTests(() => ahead + (Date.now() - from))
}

export const realClock = () => setClockForTests(undefined)

/**
 * Một lần dán mà terminal gửi dưới dạng các phím bấm (#353). Không có bracketed paste (terminal cũ, một số
 * thiết lập SSH hoặc multiplexer) thì văn bản dán tới như các phím được gõ, và phím Enter bên trong sẽ
 * gửi prompt khi mới được một nửa. Codex CLI nhận ra một loạt như vậy nhờ tốc độ: các ký tự sát nhau hơn
 * mức bất kỳ người gõ nào làm được. Ở đây một Enter nằm trong loạt như vậy được giữ lại BURST_HOLD_MS:
 * có phím ngay sau nó thì nó thành xuống dòng; không có phím nào thì nó gửi như bình thường. Các phím mà app
 * đang bận đọc một lúc (người dùng gõ khi app đang vẽ) kết thúc bằng Enter của người dùng, không có gì phía sau,
 * nên vẫn gửi. Ngoài ra không gì thay đổi: các ký tự được gõ vào đúng như khi tới.
 *
 * Các ngưỡng giúp loại trừ người gõ nhanh và bộ gõ tiếng Việt: Telex/VNI gửi một Backspace
 * cùng với chữ đã ghép, hai hoặc ba phím một lúc, không bao giờ BURST_MIN_KEYS phím liên tiếp với
 * khoảng cách dưới BURST_GAP_MS. Đồng hồ được truyền vào, nên test không phụ thuộc tốc độ máy.
 */

/** Tối đa bấy nhiêu ms giữa hai phím của một loạt. Người gõ nhanh cách nhau khoảng 50 ms. */
export const BURST_GAP_MS = 8
/** Số phím liên tiếp, mỗi phím cách phím trước không quá BURST_GAP_MS, trước khi được tính là một lần dán. */
export const BURST_MIN_KEYS = 16
/** Thời gian một Enter trong loạt chờ xem việc dán còn tiếp không trước khi gửi. */
export const BURST_HOLD_MS = 30

export class PasteBurst {
  private last = -Infinity
  private run = 0

  constructor(private now: () => number = () => performance.now()) {}

  /** Một phím gõ ra ký tự (không phải Enter, không phải phím tắt). */
  key() {
    const at = this.now()
    this.run = at - this.last <= BURST_GAP_MS ? this.run + 1 : 1
    this.last = at
  }

  /** Enter lúc này có phải là một phần của lần dán hay không: một loạt đủ dài, và Enter ngay sau nó. */
  enterIsPaste(): boolean {
    const at = this.now()
    const inside = this.run >= BURST_MIN_KEYS && at - this.last <= BURST_GAP_MS
    // Enter là thêm một phím của loạt: các ký tự của dòng tiếp theo giữ cho loạt tiếp diễn.
    if (inside) this.last = at
    else this.run = 0
    return inside
  }
}

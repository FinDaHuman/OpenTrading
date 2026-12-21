/**
 * Văn bản memory được lưu là của người dùng, nhưng nó có thể chứa bất cứ thứ gì được dán từ nơi khác: một thẻ đóng
 * có thể kết thúc phần prompt chứa nó, hoặc một dòng trông giống một nhãn memory. Mọi mảnh của nó
 * đều đi qua đây trước khi tới một prompt hoặc một tool result.
 *
 * Hai quy tắc làm cho việc đó an toàn:
 * - `&`, `<`, `>` trở thành entity, nên không thẻ nào có thể mở hay đóng (model vẫn đọc "P/E &lt; 15" bình thường);
 * - văn bản được lưu không bao giờ bắt đầu một dòng. Một trường một dòng gộp các dấu xuống dòng thành khoảng trắng và luôn nằm
 *   sau chữ của chính provider; nội dung nhiều dòng theo sau một tiền tố cố định ở dòng đầu và hai
 *   khoảng trắng ở mọi dòng khác. Core in các mục được gợi lại sau "- ", nên cột mà một nhãn thật
 *   bắt đầu không phải thứ để dựa vào: tiền tố mới là thứ để dựa vào.
 */

// Mọi ký tự mà một model có thể đọc như một dòng mới, không chỉ \n.
const LINE_BREAK = /\r\n|[\r\n\u000b\u000c\u0085\u2028\u2029]/g

const entities = (text: string) => text.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;")

/** Một tên, một tiêu đề, một bí danh: một dòng, đặt sau các chữ cố định. */
export function escapeMemoryLine(text: string): string {
  return entities(text).replace(LINE_BREAK, " ")
}

/** Nội dung nhiều dòng sau `prefix` (một nhãn trường như "Luận điểm: "); các dòng sau được thụt lề. */
export function escapeMemoryText(prefix: string, text: string): string {
  if (!prefix) throw new Error("Stored memory text must follow a prefix")
  return prefix + entities(text).replace(LINE_BREAK, "\n  ")
}

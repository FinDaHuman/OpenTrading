/**
 * Reminder đi kèm tin nhắn người dùng bên trong tag này; UI ẩn nó, lịch sử giữ nó. Là file riêng,
 * không import gì: session store đọc các block bộ nhớ từ phần reminder và không được load
 * vòng lặp agent chỉ để biết tag.
 */
export const REMINDER_TAG = "nhac_nho"

/** Những gì vòng lặp agent nối thêm khi cắt phần bộ nhớ được recall xuống mức giới hạn. */
export const REMINDER_CAP_MARK = "[… cut]"
/** Cùng dấu đó trước 20/11/2026 (tiếng Việt), vẫn còn trong các session đã lưu. */
export const LEGACY_REMINDER_CAP_MARK = "[… đã cắt bớt]"

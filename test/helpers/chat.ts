/**
 * Câu trả lời chat dạng stream kiểu OpenAI mà fetch giả của các test trả về. Mười file từng có bản
 * sao riêng của hai hàm này.
 */

/** Mỗi chunk dưới dạng một sự kiện `data:`, sau đó là `[DONE]`. */
export const sse = (chunks: object[]) =>
  new Response(chunks.map((c) => `data: ${JSON.stringify(c)}\n\n`).join("") + "data: [DONE]\n\n", {
    headers: { "content-type": "text/event-stream" },
  })

/**
 * Hàm tạo `chat.completion.chunk` cho `model`. `fields` được đặt trên mọi chunk (OpenRouter ghi tên
 * provider upstream ở đó); `extra` trên một chunk (usage ở chunk cuối cùng).
 */
export const chunkFor =
  (model: string, fields: object = {}) =>
  (delta: object, finish: string | null = null, extra: object = {}) => ({
    id: "c",
    ...fields,
    object: "chat.completion.chunk",
    created: 1,
    model,
    choices: [{ index: 0, delta, finish_reason: finish }],
    ...extra,
  })

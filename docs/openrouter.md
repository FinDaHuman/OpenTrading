# Ghim provider OpenRouter

Một model trên OpenRouter thường có nhiều provider phục vụ, ví dụ `deepseek/deepseek-v4.1-flash-1017`. Các provider này khác nhau về quantization (fp4–fp8), giá, tốc độ và cả chất lượng câu trả lời. Mặc định, OpenRouter tự chọn provider cho từng request, và khi provider đó lỗi thì chuyển sang provider khác. Nếu cần kết quả lặp lại được (benchmark, so sánh), hãy ghim provider.

## Đặt trong `config.json`

```jsonc
// ~/.opentrading/config.json
"openrouter": {
  "routing": {
    "deepseek/deepseek-v4.1-flash-1017": { "order": ["deepseek"], "allow_fallbacks": false },
    "*": { "quantizations": ["fp8"] }
  }
}
```

- Khoá là model id trên OpenRouter. `"*"` áp dụng cho mọi model OpenRouter.
- Hai khối được gộp theo từng khoá, và khoá của model thắng. Với ví dụ trên, model DeepSeek nhận cả `order`, `allow_fallbacks` lẫn `quantizations`.
- Tên khoá giữ nguyên như khối `provider` trong [tài liệu provider routing của OpenRouter](https://openrouter.ai/docs/features/provider-routing):
  - `order`, `only`, `ignore`: danh sách slug provider, ví dụ `deepseek` hoặc `deepinfra/fp8`;
  - `allow_fallbacks`, `require_parameters`, `zdr`;
  - `quantizations`;
  - `data_collection` (`allow`/`deny`), `sort` (`price`/`throughput`/`latency`), `max_price`.
- Giá trị sai kiểu bị bỏ qua và không được gửi đi, vì OpenRouter sẽ từ chối cả request nếu có giá trị sai.

Ghim được gửi kèm **mọi** request tới model đó:
- agent chính và subagent;
- nén context và tóm tắt;
- tiêu đề phiên;
- model phụ của `web_search`/`web_fetch`;
- model duyệt của chế độ Tự động.

Gateway khác có dùng lại SDK OpenRouter thì không nhận ghim.

**Cẩn thận với `"*"`.** Đặt `order` hoặc `only` dưới `"*"` sẽ ghim cả model phụ (web, tiêu đề, auto mode) vào provider đó. Nếu model phụ là một model khác hãng (ví dụ Gemini qua OpenRouter) và fallback đã tắt, request của nó sẽ lỗi. Hãy ghim provider theo từng model, và chỉ đặt dưới `"*"` những khoá chung như `quantizations` hay `data_collection`.

## Claude qua API Messages

Từ 0.6.0, model Claude trên OpenRouter (`anthropic/…`) được gọi qua API Messages của OpenRouter (`/api/v1/messages`, định dạng Anthropic), không qua Chat Completions. Chỉ định dạng này chở được `defer_loading` và `tool_reference`. Nhờ đó nạp tool hoãn không làm đổi danh sách tool, nên không mất cache và không mất thinking của các lượt trước (xem mục "Tìm tool" trong [docs/mcp.md](mcp.md)).

- **Effort:** vẫn là các mức mà catalog liệt kê cho model, gửi dạng `output_config.effort`. Mức `off` tắt thinking.
- **Ghim provider:** `openrouter.routing` vẫn áp dụng, được gửi trong trường `provider` của body.
- **Phiên cũ:** thinking đã lưu từ Chat Completions được chuyển chữ ký sang định dạng Anthropic, nên resume phiên cũ không mất thinking.
- **Provider được dùng:** request có tool hoãn chỉ được OpenRouter gửi tới provider hỗ trợ: Anthropic, Google Vertex, Azure và Claude Platform on AWS. Ghim cứng Amazon Bedrock (`only`/`order` kèm `allow_fallbacks: false`) có thể bị từ chối.
- **Quay về Chat Completions:**

  ```jsonc
  "openrouter": { "messagesApi": false }
  ```

  Khi đó tool được thêm vào danh sách lúc nạp, như các bản trước.

Model không phải Claude, và gateway khác dùng lại SDK OpenRouter, vẫn dùng Chat Completions.

## Prompt cache

Mỗi provider giữ prompt cache của riêng mình. Ví dụ Claude Haiku trên OpenRouter có Anthropic, Google Vertex, Amazon Bedrock, Azure và Claude Platform on AWS phục vụ. Request ghi cache ở Bedrock thì request sau chỉ đọc được cache nếu cũng đi Bedrock. OT làm hai việc để cache trúng:

- **Đánh dấu cache cho Claude.** Claude chỉ cache phần mà request đánh dấu `cache_control`. OT đánh dấu system prompt và hai message cuối của mỗi bước, giống khi gọi Anthropic trực tiếp, cho mọi model `anthropic/*`. OpenRouter chuyển đánh dấu này tới các provider tương thích Anthropic; tài liệu của OpenRouter nêu rõ Bedrock và Vertex.
- **Gửi mã hội thoại.** Mỗi request tới openrouter.ai mang header `x-session-id` là mã phiên của OT; subagent dùng mã riêng (`<phiên>/<agent>`).
  - OpenRouter dùng mã này để giữ các request sau của cùng hội thoại ở provider đã có cache ("provider sticky routing", xem [tài liệu prompt caching](https://openrouter.ai/docs/features/prompt-caching)).
  - Không có mã, OpenRouter phải đoán hội thoại từ message đầu và chỉ giữ provider sau lần trúng cache đầu tiên.
  - Sticky routing hết hạn sau 60 phút không gửi, và bị bỏ khi provider đó lỗi (OpenRouter chuyển sang provider khác, cache mất).
  - Khi đã ghim `order`, OpenRouter không dùng sticky routing, vì request vốn đã đi cố định một provider.

Ngoài hai việc trên, danh sách tool gửi đi phải giữ nguyên thứ tự giữa các request; xem mục "Tìm tool" trong [docs/mcp.md](mcp.md). Request ngay sau mỗi lần `tool_search` nạp tool vẫn phải ghi cache lại từ đầu.

Xem kết quả ở `/context` › Tổng quan: "đọc từ cache" của request trước, tổng uncached của cả lượt, và lý do khi danh sách tool đổi. Gateway khác dùng lại SDK OpenRouter không nhận header này.

## Khi không có provider nào khớp

Nếu provider đã ghim không phục vụ model, hoặc đang sập mà fallback đã tắt, OpenRouter trả lỗi kiểu "No allowed providers…" hay "No endpoints found…", thường kèm mã 404 (đôi khi 502/503). OT hiện một dòng: "OpenRouter không có provider nào phục vụ được request này…" và nhắc kiểm tra `openrouter.routing`.

Khi OpenRouter gửi kèm lý do loại từng provider, dòng lỗi giữ lại các lý do đó và rút danh sách dài thành số đếm, ví dụ `Guardrails loại deepseek (Paid model training violation (account settings)); Fallback loại 47 provider`.

**Cài đặt tài khoản cũng loại provider.** Trang [openrouter.ai/settings/privacy](https://openrouter.ai/settings/privacy) đặt chính sách dữ liệu của tài khoản. Nếu tài khoản không cho phép provider dùng prompt để huấn luyện, OpenRouter loại các provider làm việc đó, trong đó có `deepseek` chính hãng (đã gặp thật 08/11). Ghim `order: ["deepseek"]` và tắt fallback thì request sẽ lỗi. Khi đó, đổi cài đặt trên trang trên hoặc ghim một provider khác. Dòng lỗi có lý do "account settings" thì OT nhắc tới trang này.

## Trong eval

`crates/ot-eval/src/runner.rs` không đọc ghim từ config của bạn. Mỗi lần chạy phải nêu bằng cờ, mỗi cờ ứng với một khoá:

```shell
cargo run --release -p ot-eval -- run --questions set.json --memory none --yes \
  --model openrouter/deepseek/deepseek-v4.1-flash-1017 \
  --or-provider deepseek --or-no-fallback [--or-quant fp8]
```

- Thiếu `--or-provider`, hoặc có `--or-provider` mà thiếu `--or-no-fallback`: dòng ước tính in cảnh báo rằng kết quả có thể lẫn provider.
- Dùng cờ `--or-*` với model không phải OpenRouter thì lệnh dừng.
- Trace ghi `settings.openrouter_routing` ở dòng `run`, và `served_by` (số bước theo từng provider đã thật sự trả lời, kể cả bước của subagent) ở mỗi `answer`. Cuối lần chạy in tổng, ví dụ `DeepSeek 412`.
- `served_by` là tên hiển thị OpenRouter trả về (`DeepSeek`), không phải slug (`deepseek`). Đọc số này để biết ghim có bị lọt không; đừng so chuỗi tự động với `order`.

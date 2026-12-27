# Effort suy luận

`effort` cho model biết nên suy nghĩ bao nhiêu trước khi trả lời. Tên mức giống Claude Code: `low`, `medium`, `high`, `xhigh`, `max`. Mức cao hơn thường cho câu trả lời kỹ hơn nhưng tốn token hơn và chậm hơn. Thêm mức `off` (⊘): tắt suy luận ở model cho phép tắt; model bắt buộc suy luận thì `off` chạy như mức thấp nhất của nó.

## Đặt ở đâu

| Chỗ | Áp dụng cho |
| --- | --- |
| `/effort` → **Phiên chính**, hoặc `/effort <mức\|auto>`, hoặc `ctrl+t`, hoặc bước effort sau khi chọn model trong `/model`. Lưu **riêng cho từng model** (`"efforts"` trong `config.json`) | Agent chính đang dùng model đó; subagent chạy model đó khi chưa đặt riêng |
| `/effort` → **Subagent** (`"subagents": { "effort": … }`) | Subagent, khi loại agent không tự đặt |
| `/effort` → **Ultradesk** (`"desk": { "effort": … }`) | Agent trong run ultradesk; mỗi run đổi riêng được trên thẻ duyệt |
| `effort:` trong frontmatter của `agents/*.md` | Loại agent đó |

Không đặt gì (`auto`) thì harness không gửi effort, và provider dùng mức mặc định của nó.

### Mỗi model nhớ mức riêng, và chỉ hiện mức nó có (02/12/2026)

- Danh sách mức của mỗi model lấy từ catalog models.dev đã cache trên máy, nên chọn effort không tốn request nào.
- Mỗi model nhớ mức của nó trong `config.json`: `"efforts": { "<provider>": { "<model>": "high" } }` (`"auto"` = không gửi). Đổi model thì phiên chạy mức đã lưu cho model mới. Model chưa đặt mức thì chạy `auto`, không mượn mức của model khác.
- `/effort` (dòng **Phiên chính**), `/effort <mức>`, `ctrl+t` và bước effort của `/model` chỉ cho chọn mức model đang dùng có. `/effort xhigh` trên model không có `xhigh` báo lỗi kèm các mức model nhận và không lưu gì. Nhờ vậy không còn trường hợp "chọn `xhigh` nhưng thật ra chạy `high`" ở phiên chính.
- Key cũ `"effort"` (một mức cho mọi model, từ trước bản này) vẫn được đọc cho model chưa có mức riêng, nhưng **chỉ khi model có đúng mức đó**. Không có thì model chạy `auto`, không hạ mức.
- Dòng **Subagent** và **Ultradesk** chỉ cho chọn mức của model chúng chạy: `subagents.model`/`desk.model` nếu đặt, không thì model của phiên. Model subagent là `auto` (chọn lúc chạy) thì dòng có cả thang và ghi chú điều đó. Thẻ duyệt ultradesk cũng vậy.
- Vẫn còn một chỗ phải hạ mức: mức viết sẵn trong frontmatter loại agent, trong playbook ultradesk, hoặc `subagents.effort` đã đặt trước khi đổi model. Model của run không có mức đó thì nó chạy mức thấp hơn gần nhất. Dòng của run trong danh sách subagent ghi rõ, ví dụ `△ effort xhigh chạy như high: openai/gpt-oss-120b không có xhigh`.
- Eval runner: `--effort` chỉ nhận mức model của lần chạy có; mức khác thì dừng trước khi tốn request.

- Trong `/effort`, `←→` đổi một dòng và lưu ngay. Dòng **Quy mô ultradesk** là quy mô mặc định trên thẻ duyệt.
- `ctrl+t` ở ô nhập xoay vòng `auto` → các mức model nhận được → `auto`, và lưu cho model đó. Model không có mức effort thì báo và không đổi.
- Dòng dưới ô nhập hiện mức thật sự gửi đi, sau tên model.
- `/model`: chọn một model có hơn một mức effort thì bảng chọn effort hiện ngay; xem [ui.md](ui.md#model). Dòng tô sẵn là mức đã lưu cho model đó; Enter ngay trên nó (chưa di chuyển) không đổi gì. Chọn dòng khác thì lưu mức đó cho model đó.
- `/config` có một dòng **Effort** tóm tắt mức của model đang dùng, của subagent và của ultradesk (enter mở `/effort`) và dòng **Hỏi effort khi chọn model** để tắt bước effort trong `/model` (`"ui": { "askEffort": false }`).

## Mỗi provider hiểu thế nào

Gemini 3 trở lên, OpenAI và Claude luôn bật suy luận: các mức lấy từ mục của chính model đó trong catalog models.dev. Bảng dưới là mức dùng khi catalog không ghi, và là mức của các model còn lại.

| Provider / model | Trường gửi đi | Các mức nhận |
| --- | --- | --- |
| Gemini 3 trở lên, trừ Pro | `thinkingLevel` | low, medium, high |
| Gemini 3 Pro | `thinkingLevel` | low, high |
| Gemini 2.5 Flash / Flash-Lite | `thinkingBudget` (0 / 1024 / 4096 / 8192 / 16384 token) | off, low → xhigh |
| Gemini 2.5 Pro | `thinkingBudget` (tới 32768) | low → max |
| Claude Opus/Sonnet 5.5 và 5.6, Haiku 5.5, Fable | `effort` | low → max |
| Claude Opus 4.5–4.8, Sonnet 4.6, Opus/Sonnet 5 | `effort` (off: không gửi) | off, low, medium, high |
| OpenAI gpt-5.2 trở lên (endpoint chính thức, trừ bản `-pro`) | `reasoningEffort` (off: `none`) | off, low → xhigh |
| OpenAI gpt-5.2-pro trở lên (endpoint chính thức) | `reasoningEffort` | low → xhigh |
| OpenAI gpt-5, o-series (endpoint chính thức) | `reasoningEffort` | low, medium, high |
| Groq gpt-oss | `reasoningEffort` | low, medium, high |
| OpenRouter (openrouter.ai) | `reasoning.effort` | tùy model: các mức model đó ghi trong catalog models.dev (`reasoning_options`), ví dụ Claude Sonnet 4.6 off/low/medium/high/max, Grok 4.7 low → xhigh; `none` hoặc công tắc bật/tắt trong catalog thành `off` |

- `off` khác `auto`: `auto` không gửi gì nên model dùng mặc định của nó (nhiều model, như Gemini 3.1 Flash-Lite hay GPT-5.5, mặc định vẫn suy luận). `off` gửi đúng trường tắt của provider: OpenRouter `reasoning.effort: "none"` (Claude và model chỉ có công tắc: `reasoning.enabled: false`), Gemini 2.5 Flash/Flash-Lite `thinkingBudget: 0`, OpenAI `reasoningEffort: "none"` ở model có ghi `none` (gpt-6-astra, gpt-6.1-sol và mới hơn thì không); Claude 4.5–4.8/Sonnet 4.6/Opus-Sonnet 5 không gửi `effort` (harness không bật thinking). Model không tắt được (Gemini 3, Gemini 2.5 Pro, Claude 5.5, gpt-5/o-series, Groq gpt-oss, Grok 4.7…) không có mức `off` để chọn. Mức `off` viết sẵn (frontmatter, playbook) trên model đó chạy như mức thấp nhất.
- `off` hợp với câu hỏi đơn giản, không hợp với việc cần tra dữ liệu. Thử thật ngày 02/12/2026 với ba câu hỏi phải đọc file: `nvidia/nemotron-3.5-lightning:free` ở `off` không gọi công cụ nào và trả lời bằng con số đoán (3/3 câu sai; ở `auto` cả 3 đúng), còn `nvidia/nemotron-3-ultra-550b-a55b:free` và `baidu/ernie-5.5-flash-preview:free` ở `off` vẫn gọi công cụ và trả lời đúng. Với model nhỏ, giữ `auto` hoặc một mức suy luận.
- Một mức suy luận không bao giờ bị hạ thành `off`: `low` trên model chỉ có `off/high/xhigh` chạy như `high`. Model OpenRouter chỉ có công tắc bật/tắt chỉ có mức `off`; đặt mức khác thì không gửi gì.
- Mức viết sẵn mà model không có (frontmatter, playbook, `subagents.effort`) chạy **mức thấp hơn gần nhất** model có, và dòng của run ghi rõ. Ví dụ, `xhigh` chạy là `high` trên Opus 4.6, và `max` chạy là `high` trên Gemini 3.8 Flash.
- Với Claude, mức trên `high` chỉ dùng cho model luôn bật suy luận. Harness không bật `thinking`, và Anthropic từ chối `xhigh`/`max` khi suy luận đang tắt trên một số model (Claude Code cũng hạ về `high` cho Opus 5).
- Model không suy luận (models.dev ghi `reasoning: false`), Claude đời cũ và gateway bên thứ ba dùng `@ai-sdk/openai` hoặc SDK của OpenRouter (ví dụ standardcompute) thì không nhận effort; harness bỏ qua.
- OpenRouter: một model id ở đó có thể do nhiều hãng phục vụ, nên mức effort lấy theo từng model trong catalog chứ không đoán theo tên. Model OpenRouter chỉ có công tắc bật/tắt suy luận, chỉ có ngân sách token, hoặc không ghi mức nào thì chưa có mức effort để chọn. Với Claude đời cũ và Gemini 2.5, OpenRouter tự đổi mức thành ngân sách token suy luận.
- Gemini gói miễn phí tính quota theo request, không theo token suy luận. Mức cao chỉ làm chậm hơn và tốn token-mỗi-phút (TPM) hơn.

Mã nguồn: `crates/ot-llm/src/effort.rs`.

# Effort suy luận

`effort` cho model biết nên suy nghĩ bao nhiêu trước khi trả lời. Tên mức giống Claude Code: `low`, `medium`, `high`, `xhigh`, `max`. Mức cao hơn thường cho câu trả lời kỹ hơn nhưng tốn token hơn và chậm hơn. Thêm mức `off` (⊘): tắt suy luận ở model cho phép tắt; model bắt buộc suy luận thì `off` chạy như mức thấp nhất của nó.

## Đặt ở đâu

| Chỗ | Áp dụng cho |
| --- | --- |
| `/effort` → **Phiên chính** (`"effort"` trong `config.json`), hoặc `/effort <mức\|auto>`, hoặc `ctrl+t`, hoặc bước effort sau khi chọn model trong `/model` | Agent chính; và subagent khi chưa đặt riêng |
| `/effort` → **Subagent** (`"subagents": { "effort": … }`) | Subagent, khi loại agent không tự đặt |
| `/effort` → **Ultradesk** (`"desk": { "effort": … }`) | Agent trong run ultradesk; mỗi run đổi riêng được trên thẻ duyệt |
| `effort:` trong frontmatter của `agents/*.md` | Loại agent đó |

Không đặt gì (`auto`) thì harness không gửi effort, và provider dùng mức mặc định của nó.

- Trong `/effort`, `←→` đổi một dòng và lưu ngay; dòng **Phiên chính** ghi các mức model đang dùng nhận được, và mức bạn chọn chạy thành gì (`xhigh chạy như high`). Dòng **Quy mô ultradesk** là quy mô mặc định trên thẻ duyệt.
- `ctrl+t` ở ô nhập xoay vòng `auto` → các mức model nhận được → `auto`. Model không có mức effort thì báo và không đổi.
- Thanh trạng thái hiện mức thật sự gửi đi, kèm ký hiệu của Claude Code: ○ low · ◐ medium · ● high · ◉ xhigh/max.
- `/model`: chọn một model có hơn một mức effort thì bảng chọn effort hiện ngay; xem [ui.md](ui.md#model). Enter ngay trên dòng tô sẵn (chưa di chuyển) giữ effort đã lưu. Bước này đổi cùng giá trị `effort` như `/effort`, nên subagent chưa đặt `subagents.effort` cũng đổi theo.
- `/config` có một dòng **Effort** tóm tắt ba giá trị (enter mở `/effort`) và dòng **Hỏi effort khi chọn model** để tắt bước effort trong `/model` (`"ui": { "askEffort": false }`).

## Mỗi provider hiểu thế nào

| Provider / model | Trường gửi đi | Các mức nhận |
| --- | --- | --- |
| Gemini 3 Flash / Flash-Lite | `thinkingLevel` | low, medium, high |
| Gemini 3 Pro | `thinkingLevel` | low, high |
| Gemini 2.5 Flash / Flash-Lite | `thinkingBudget` (0 / 1024 / 4096 / 8192 / 16384 token) | off, low → xhigh |
| Gemini 2.5 Pro | `thinkingBudget` (tới 32768) | low → max |
| Claude Opus/Sonnet/Haiku 5.5, Fable | `effort` | low → max |
| Claude Opus 4.5–4.8, Sonnet 4.6, Opus/Sonnet 5 | `effort` (off: không gửi) | off, low, medium, high |
| OpenAI gpt-5.2 trở lên (endpoint chính thức, trừ bản `-pro`) | `reasoningEffort` (off: `none`) | off, low → xhigh |
| OpenAI gpt-5.2-pro trở lên (endpoint chính thức) | `reasoningEffort` | low → xhigh |
| OpenAI gpt-5, o-series (endpoint chính thức) | `reasoningEffort` | low, medium, high |
| Groq gpt-oss | `reasoningEffort` | low, medium, high |
| OpenRouter (openrouter.ai) | `reasoning.effort` | tùy model: các mức model đó ghi trong catalog models.dev (`reasoning_options`), ví dụ Claude Sonnet 4.6 off/low/medium/high/max, Grok 4.7 low → xhigh; `none` hoặc công tắc bật/tắt trong catalog thành `off` |

- `off` khác `auto`: `auto` không gửi gì nên model dùng mặc định của nó (nhiều model, như Gemini 3.1 Flash-Lite hay GPT-5.5, mặc định vẫn suy luận). `off` gửi đúng trường tắt của provider: OpenRouter `reasoning.effort: "none"` (Claude và model chỉ có công tắc: `reasoning.enabled: false`), Gemini 2.5 Flash/Flash-Lite `thinkingBudget: 0`, OpenAI gpt-5.2 trở lên `reasoningEffort: "none"`; Claude 4.5–4.8/Sonnet 4.6/Opus-Sonnet 5 không gửi `effort` (harness không bật thinking). Model không tắt được (Gemini 3, Gemini 2.5 Pro, Claude 5.5, gpt-5/o-series, Groq gpt-oss, Grok 4.7…) chạy `off` như mức thấp nhất, và `/effort` ghi `off chạy như low`.
- `off` hợp với câu hỏi đơn giản, không hợp với việc cần tra dữ liệu. Thử thật ngày 02/12/2026 với ba câu hỏi phải đọc file: `nvidia/nemotron-3.5-lightning:free` ở `off` không gọi công cụ nào và trả lời bằng con số đoán (3/3 câu sai; ở `auto` cả 3 đúng), còn `nvidia/nemotron-3-ultra-550b-a55b:free` và `baidu/ernie-5.5-flash-preview:free` ở `off` vẫn gọi công cụ và trả lời đúng. Với model nhỏ, giữ `auto` hoặc một mức suy luận.
- Một mức suy luận không bao giờ bị hạ thành `off`: `low` trên model chỉ có `off/high/xhigh` chạy như `high`. Model OpenRouter chỉ có công tắc bật/tắt chỉ có mức `off`; đặt mức khác thì không gửi gì.
- Model không có mức được chọn thì dùng **mức thấp hơn gần nhất** mà nó có. Ví dụ, `xhigh` chạy là `high` trên Opus 4.6, và `medium` chạy là `low` trên Gemini 3 Pro.
- Với Claude, mức trên `high` chỉ dùng cho model luôn bật suy luận. Harness không bật `thinking`, và Anthropic từ chối `xhigh`/`max` khi suy luận đang tắt trên một số model (Claude Code cũng hạ về `high` cho Opus 5).
- Model không suy luận (models.dev ghi `reasoning: false`), Claude đời cũ và gateway bên thứ ba dùng `@ai-sdk/openai` hoặc SDK của OpenRouter (ví dụ standardcompute) thì không nhận effort; harness bỏ qua.
- OpenRouter: một model id ở đó có thể do nhiều hãng phục vụ, nên mức effort lấy theo từng model trong catalog chứ không đoán theo tên. Model OpenRouter chỉ có công tắc bật/tắt suy luận, chỉ có ngân sách token, hoặc không ghi mức nào thì chưa có mức effort để chọn. Với Claude đời cũ và Gemini 2.5, OpenRouter tự đổi mức thành ngân sách token suy luận.
- Gemini gói miễn phí tính quota theo request, không theo token suy luận. Mức cao chỉ làm chậm hơn và tốn token-mỗi-phút (TPM) hơn.

Mã nguồn: `src/core/effort.ts`.

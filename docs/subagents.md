# Subagent

Subagent là một agent riêng, bắt đầu với ngữ cảnh trống. Agent chính giao cho nó một việc qua tool `spawn_subagent`; nó tự gọi tool nhiều bước rồi trả về một bản báo cáo. Thiết kế theo Agent tool của Claude Code, có tham khảo opencode và Codex. PR #32–#34.

## Dùng thế nào

- **Agent chính tự quyết định khi nào giao việc**: việc nhiều bước, hoặc nhiều việc độc lập chạy song song (ví dụ định giá 3 mã, mỗi mã một subagent). Bạn cũng có thể yêu cầu trực tiếp, ví dụ "dùng subagent tra-cuu lấy giá FPT".
- **Brief có cấu trúc cố định** (`crates/ot-core/src/subagents/brief.rs`): agent chính không viết prompt tự do mà điền các trường `task`, `depth` (`quick`/`medium`/`thorough`), `purpose`, `context`, `questions` (1–10 mục), `scope`, `output`, `done_when`. Harness ghép chúng thành một khung cố định mà subagent nhận (ctrl+o hiện đúng khung này):

  ```
  <task> (mức kỹ: nhanh|vừa|rất kỹ).
  Mục đích: …
  Bối cảnh đã có: …
  Việc cần làm:
  - …
  Phạm vi: …
  Trả về: … Ghi [suy luận] cho ý không lấy từ kết quả tool.
  Xong khi: …
  ```

  Mục để trống thì bỏ dòng. Các trường theo hướng dẫn giao việc cho Agent tool của Claude Code (mục đích, đã biết/đã loại trừ, câu hỏi cụ thể, độ dài muốn nhận, mức kỹ). Claude Code, opencode và Codex để prompt tự do; OT ép khung để model nhỏ (Flash-Lite) không giao việc cụt. `send_message` vẫn là văn bản tự do. Ultradesk không dùng tool này: prompt của nó dựng bằng template trong từng playbook.
- **Danh mục loại trong mô tả tool**: chỉ các loại không có `listed: false` được liệt kê kèm "khi nào dùng"; các loại còn lại (bull, bear, tong-hop… dùng trong skill và playbook) chỉ ghi tên, vẫn gọi đích danh được.
- **Giao diện**:
  - Các subagent spawn trong cùng một bước hiện thành một khối `● Chạy N subagent…` với cây `├─ └─`. Mỗi dòng có tool đang chạy, số tool, token, hoặc "đang chờ slot (r/max)".
  - Xong thì hiện `Xong (N tool · Xk token · Ns)`.
  - **ctrl+o** mở yêu cầu, các tool con đã gọi (kèm quyết định duyệt) và kết quả.
- **Kết quả chỉ agent chính thấy.** Agent chính đọc rồi trình bày lại cho bạn, giữ nguồn.
- **Tool ghi** (watchlist, tool MCP không chỉ đọc):
  - Subagent dùng được, nhưng hộp duyệt hiện ở giao diện chính với tiêu đề `· subagent <loại> (<mô tả>)`.
  - Hộp duyệt của subagent **chỉ nhận Enter**: không chọn nhanh bằng phím 1–4, và bỏ qua Enter trong 400ms đầu để phím đang gõ dở không vô tình duyệt.
- **Không lồng nhau.** Subagent không bao giờ có `spawn_subagent`, `send_message`, `stop_agent`, `ask_user`, `todo_write` hay tool memory.
- **Chạy nền** (`run_in_background`):
  - Tool trả về ngay, bạn tiếp tục chat; góc phải dưới ô nhập hiện `N subagent`. Esc trên câu trả lời chính không dừng agent nền.
  - Khi xong, transcript có dòng `◆ Subagent nền … · xong`, và kết quả được gửi cho agent chính trong tin `<thong_bao_subagent>`.
  - Nếu đang rảnh, kết quả được gửi thành một lượt riêng; nếu bạn gửi tin trước, kết quả được ghép vào trước tin của bạn. Sau một lượt bị lỗi thì kết quả được giữ lại tới khi bạn gửi tin.
- **`send_message`**: giao thêm việc cho một agent đã có, theo `agent_id`. Agent đang chạy nhận tin sau lượt hiện tại; agent đã xong chạy tiếp ở chế độ nền với hội thoại cũ.
- **`stop_agent`**: dừng một agent.
- **`/tasks`**: subagent của phiên, gồm cả của phiên cũ sau khi `--continue`. Enter xem chi tiết, **ctrl+x** dừng.
- **`/clear`** và thoát chương trình dừng mọi subagent.

## Cài đặt (`/config`)

| Mục | Mặc định | Ghi chú |
| --- | --- | --- |
| Subagent chạy song song | 10 | Không có trần. Tính chung cả agent nền. Vượt thì xếp hàng theo thứ tự spawn. Với key miễn phí nên đặt 1–2, xem [gemini-limits.md](gemini-limits.md) |
| Effort của subagent | mức đã lưu cho model của subagent | `off` → `low` → `medium` → `high` → `xhigh` → `max`. Thứ tự: `effort` trong frontmatter của loại agent > `subagents.effort` > mức đã lưu cho model subagent chạy (`efforts`). `/effort` chỉ cho chọn mức của model subagent. Mức viết sẵn mà model không có thì chạy mức thấp hơn gần nhất và dòng của run ghi △; model không suy luận thì bỏ qua (xem [effort.md](effort.md)) |
| Model cho subagent | theo model của phiên | Chỉ liệt kê model gọi được tool. Model không dùng được thì tự quay về model của phiên và hiện `△` trên hàng của subagent |
| Dừng khi không tiến triển | 5 phút | Subagent không có tiến triển (không gọi tool, không nhận gì từ model) trong `idleMs` thì bị dừng. Phần **suy luận (reasoning)** của model được tính là tiến triển, nên các pha "nghĩ" dài không còn bị dừng oan. Với Gemini, harness bật `includeThoughts` cho model có suy luận (giống opencode) để Gemini gửi phần suy luận về; phần này không hiển thị. Đặt `idleMs` thì đó cũng là thời gian tối đa một request của subagent được im lặng (agent chính: 5 phút, giống Codex/opencode). Giá trị `idleMs` dưới 1 giây bị bỏ qua (dùng mặc định) |

Trong `~/.opentrading/config.json`: `"subagents": { "maxConcurrent": 2, "idleMs": 600000, "provider": "groq", "model": "…", "effort": "low" }`.

**Tự chọn model lite (`"model": "auto"`)**

Harness tự tìm model nhỏ, rẻ, gọi được tool từ các provider đã kết nối — duyệt từ trên xuống, pattern đầu tiên có model khớp thắng; nhiều model cùng khớp một pattern thì lấy bản phát hành mới nhất (`release_date` trong models.dev):

| Ưu tiên | Provider | Model (theo thứ tự pattern) |
| --- | --- | --- |
| 1 | Google | `gemini-3.5-flash-lite`, `gemini-3.1-flash-lite`, rồi mọi `flash-lite` |
| 2 | OpenCode Go | `claude-haiku-5-5`, `glm-5.3-flash`, rồi mọi `flash` |
| 3 | Alibaba | `qwen3.7-flash`, `qwen-flash`, rồi mọi `flash` |
| 4 | Anthropic | `claude-haiku-5-5`, rồi mọi `haiku` |
| 5 | OpenAI | `gpt-5.4-mini`, rồi mọi `gpt-…-mini` |
| 6 | Groq | `llama-3.1-8b-instant`, rồi `qwen/…` |
| 7 | OpenRouter | `anthropic/claude-haiku-5.5`, rồi mọi `haiku`, rồi `gemini-3.5-flash-lite` |
| 8 | NVIDIA | `deepseek-v4.1-flash`, rồi mọi `flash` |
| 9 | Ollama Cloud | `deepseek-v4-flash`, rồi mọi `flash` |

Điều kiện: model phải gọi được tool và có context ≥ 64k. Chọn xong, subagent ghi notice `Subagent tự chọn model: …` (xem `/tasks`). Không có ứng viên nào thì quay về model của phiên. Pin trong `agents/*.md` hoặc `subagents.provider/model` luôn thắng `auto`. Danh sách ưu tiên nằm ở `crates/ot-core/src/subagents/pick.rs` (`LITE_SHORTLIST`) — sửa một chỗ để đổi chính sách.

`/context` › Tổng quan có dòng `Subagent: N lần · X token tính phí`. Đây là tổng token của mọi request subagent đã gửi, không tính vào `bộ nhớ N%` của agent chính.

## Loại agent

Có 17 loại sẵn trong thư mục `agents/` (mô tả đầy đủ ở từng file; `/agents` liệt kê cả loại của người dùng và dự án):

| Loại | Tool | Bước tối đa | Dùng khi |
| --- | --- | --- | --- |
| `nghien-cuu` (mặc định) | tất cả (tool ghi phải duyệt) | 10 | nghiên cứu nhiều bước, trả tổng kết có nguồn |
| `tra-cuu` | chỉ tool đọc | 6 | lấy nhanh vài số liệu cụ thể |
| `phan-bien` | chỉ tool đọc | 8 | phản biện một luận điểm, kịch bản hay kết quả định giá |
| `tin-tuc` | `web_search`, `web_fetch`, `*news*`, `*sentiment*`, `current_time` | 8 | gom và tóm tắt tin theo khoảng thời gian |
| `co-ban` | chỉ tool đọc | 10 | mổ BCTC một mã: chất lượng lợi nhuận, dòng tiền, sức khỏe tài chính |
| `dinh-gia` | chỉ tool đọc | 10 | định giá sâu một mã: DCF, so sánh cùng ngành, biên an toàn |
| `ky-thuat` | chỉ tool đọc | 10 | kỹ thuật đa khung, kiểm tra phân kỳ |
| `vi-mo` | chỉ tool đọc | 8 | vĩ mô VN và thế giới, tác động lên chứng khoán VN |
| `nganh` | chỉ tool đọc | 8 | so sánh và xếp hạng các mã trong một ngành |
| `chu-ky-nganh` | 7 tool dòng tiền/chu kỳ | 10 | dòng tiền ngành đang ở đâu, 1 tháng tới đổ vào đâu |
| `rui-ro-thi-truong` | 7 tool rủi ro thị trường | 10 | rủi ro chung của thị trường theo O'Neil |
| `tai-san-toan-cau` | chỉ tool đọc | 8 | regime tài sản toàn cầu, tiền đang chảy vào đâu |
| `du-bao-su-kien` | chỉ tool đọc | 8 | dự báo một sự kiện (Fed, bầu cử, xung đột) và tác động lên VN |
| `kiem-chien-luoc` | chỉ tool đọc | 10 | backtest một chiến lược |
| `bull` / `bear` | chỉ tool đọc | 6 | hai phe trong tranh luận (dùng trong playbook `tranh-bien`) |
| `tong-hop` | chỉ tool đọc | 6 | trọng tài: gộp báo cáo và tranh luận thành kịch bản |

Loại chỉ đọc được bộ lọc tool của harness chặn ở mức tool (`@chi-doc` chỉ đưa tool đọc vào subagent); subagent không có tool file, và chỉ có `shell` ở dạng **chỉ tính toán** (biểu thức số, xem `docs/permissions.md` mục "Lệnh chỉ tính toán"; lệnh khác bị từ chối ngay, không hỏi bạn). Agent ultradesk cũng vậy. Báo cáo cuối của subagent là text trả về cho agent chính (`prompts/subagent.md`).

**Tự định nghĩa loại mới** (theo `.claude/agents/*.md` của Claude Code):
- Dự án: `.opentrading/agents/<tên>.md` (chỉ nạp khi thư mục đã được tin cậy; xem [contracts.md](contracts.md#3-viết-skill-skillstênskillmd)).
- Cá nhân: `~/.opentrading/agents/<tên>.md`.
- Thứ tự ưu tiên: dự án > cá nhân > có sẵn. Cùng tên thì bản ưu tiên cao hơn thắng, và `/agents` đánh dấu `ghi đè`.

```markdown
---
name: dinh-gia-nhanh            # trùng tên file
description: Định giá nhanh một mã bằng P/E và P/B so với ngành. Dùng khi cần một con số tham khảo, không cần DCF.
tools: ["@chi-doc"]             # tuỳ chọn; pattern như requires_tools của skill
disallowedTools: ["web_*"]      # tuỳ chọn
provider: groq                  # tuỳ chọn; có provider thì phải có model
model: llama-3.3-70b-versatile
maxSteps: 5                     # 1–30, mặc định 8
listed: false                   # tuỳ chọn; false = chỉ ghi tên trong mô tả spawn_subagent
effort: low                     # tuỳ chọn; off | low | medium | high | xhigh | max
---
Chỉ dẫn riêng cho loại này (vào system prompt của subagent, trong <chi_dan_agent>).
```

Cách viết `tools`:
- Bỏ trống hoặc `*`: mọi tool subagent được dùng.
- `@chi-doc`: chỉ tool đọc, cộng `shell` chỉ tính toán.
- Pattern dạng `current_time`, `opentrading/vn_*`, `*news*`.
- `disallowedTools` bị trừ sau cùng. Không pattern nào thêm lại được các tool bị loại.

Kiểm tra bằng `/agents`: danh sách, file lỗi, tool thực có và model (có cảnh báo nếu không dùng được). **ctrl+r** nạp lại sau khi sửa file.

## Cho người phát triển

| Thành phần | Vị trí |
| --- | --- |
| Lõi | `crates/ot-core/src/subagents/`: `manager.rs` (start / continue / stop, watchdog im lặng `idleMs`, mặc định 5 phút), `limiter.rs` (slot FIFO), `result.rs` (trailer `<subagent_meta>`), `sidechain.rs`; thông báo nền ở `notices.rs` |
| Tool | `crates/ot-core/src/subagents/`: `spawn_subagent`, `send_message` và `stop_agent` (hai tool sau là tool hoãn) |
| Loại agent | `crates/ot-core/src/subagents/types.rs` |
| Prompt | prompt của subagent là `prompts/subagent.md` + `<bat_bien>`/`<thu_tu_uu_tien>` lấy từ `identity.md`, không có hồ sơ nhà đầu tư, memory hay style. Prompt của agent chính không đổi |
| Lưu trữ | transcript của subagent ở `sessions/YYYY/MM/<session>/subagents/agent-<id>.jsonl` + `.meta.json`, không nằm trong `index.jsonl` |
| Giao diện | `crates/ot-tui/src/chat/agents.rs`, `crates/ot-tui/src/dialogs/agents.rs`, `crates/ot-tui/src/panel.rs` |

**Kết quả có cấu trúc (`StartSpec.schema`)** — dùng cho code điều phối (ultradesk), không có trong `spawn_subagent`:
- Truyền một JSON schema. Subagent có thêm tool `tra_ket_qua` (input đúng schema) và phải gọi đúng 1 lần; gọi xong thì lượt dừng ngay, không tốn thêm request.
- Bước cuối được phép (`maxSteps`) bị ép gọi `tra_ket_qua` (`toolChoice`). Input sai schema được trả lại cho model để sửa ngay trong lượt.
- Lượt kết thúc mà chưa có kết quả hợp lệ (model trả lời văn xuôi, kể cả khi bị ép) → thêm lượt nhắc, tối đa 5 lượt tính cả lượt đầu (`MAX_RESULT_ATTEMPTS`). Lượt nhắc chỉ có 1 bước và bị ép gọi tool ngay, nên một subagent có schema gửi **tối đa `maxSteps + 4` request**. Hết lượt → `failed`, `failure: "invalid-output"`.
- Lượt có `tra_ket_qua` không dùng lần hỏi lại "câu trả lời rỗng" (lần đó tắt tool nên không thể trả kết quả).
- Claude không nhận ép tool khi đang suy luận: `ot-llm` tự chuyển sang `auto` và chỉ gửi mỗi `tra_ket_qua`; lượt nhắc lo phần còn lại.
- `SubagentResult.data` là object đã kiểm. `SubagentResult.failure` (khi `failed`): `daily-quota`, `rate-limit`, `overloaded`, `network`, `fatal` (theo `retry.rs`), `stall` hoặc `invalid-output`. Code điều phối dựa vào đây để phân biệt hết quota với câu trả lời hỏng.
- Không dùng chế độ JSON riêng của từng provider: tool bắt buộc chạy giống nhau ở mọi nơi.

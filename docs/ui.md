# Giao diện: thông báo, dòng đang làm, câu trả lời, @file, cuộn, dòng chế độ, subagent, /model

Đợt UI/UX 10/2026 (PR #105–#110), thiết kế theo Claude Code, có tham khảo opencode và codex.

## Vùng dưới màn hình

```
 ● Chạy 3 subagent nghien-cuu · ↓ để quản lý               ← lịch sử chat: mỗi nhóm subagent 1 dòng

 ✶ Đang phân tích… (1m 23s · ↓ 4,2k token)                 ← dòng đang làm (chỉ khi agent đang chạy)
   ⎿ Tiếp: So sánh P/E với ngành
 ─ Việc cần làm · 2/5                                       ← todo
 ───────────────────────────────────────────────────────
 › _                                                        ← ô nhập
 ───────────────────────────────────────────────────────
  ▸ sửa có hỏi (shift+tab đổi) · 3 subagent · ↓ quản lý     ✓ Đã copy 42 ký tự
  ● main                                                    ← panel subagent
  ⠹ nghien-cuu  Định giá FPT · valuation_run(FPT)    53s · ↓ 12,4k token
  ◌ vi-mo       Lãi suất VN                          chờ slot (10/10)
 ▲ OpenTrading  Google · gemini-3.5-flash-lite  MCP 1/1     ctx 82% · 860k/1M · còn 12% tới tự nén
```

## Thông báo

- **Thông báo ngắn** hiện ở bên phải dòng chế độ. Mỗi lúc chỉ hiện một thông báo, các thông báo khác chờ theo mức ưu tiên. Thông báo tự tắt sau vài giây.
  - Thông báo dài hơn chỗ còn trống thì có dòng riêng, tự xuống dòng, không bị cắt.
- **Cảnh báo và lỗi quan trọng** hiện thành thẻ ở góc trên phải, viền màu theo mức độ, tối đa 3 thẻ. Ví dụ: MCP server mất kết nối. Khi server kết nối lại, thẻ đó tự gỡ.
- **Lịch sử chat chỉ giữ những gì cần đọc hoặc copy lại**:
  - output lệnh (danh sách `/undo`, đường dẫn `/export`, `/profile`, hướng dẫn `Dùng: …`);
  - lỗi của lượt; "Đã dừng."; dòng nén hội thoại.
- **Xác nhận một thao tác** (đổi model, lưu key, bật skill, MCP, `/save`, `/undo <số>`…) chỉ là thông báo, không ghi vào lịch sử chat.

## Dòng đang làm

- Nội dung chính là việc trong todo đang làm. Nếu không có todo nào đang làm thì hiện một động từ, ví dụ "Đang soi bảng giá".
- Trong ngoặc là thời gian đã làm và số token model viết ra (từ 100 token trở lên mới hiện).
- Thời gian **dừng đếm** khi agent chờ bạn duyệt hoặc trả lời.
- Nếu 3 giây không có gì mới và không có tool nào đang chạy, biểu tượng chuyển dần sang đỏ: model có thể đang treo.
- Dòng dưới hiện `Tiếp: <việc kế tiếp>`. Nếu không có việc kế tiếp và lượt đã chạy quá 10 giây thì hiện một mẹo; tắt mẹo ở `/config → Mẹo khi chờ`.
- **Retry:** khi provider lỗi tạm thời (503, quá tải, 429…), dòng này đổi thành `△ Provider lỗi tạm thời (503) · thử lại sau 7s (lần 3/4) · esc dừng` và **đếm ngược từng giây**.
  - Retry xong thì dòng trở lại bình thường, không để lại gì trong lịch sử chat.
  - Nếu hết số lần thử thì lỗi của lượt mới được ghi vào lịch sử.
- Lượt dài từ 5 giây trở lên kết thúc bằng `✻ Xong sau 1m 23s` trong lịch sử.
- Khi thư mục tạm của dự án vượt ngưỡng (mặc định 1 GB), ngay dưới câu trả lời có dòng `▲ Thư mục tạm của dự án đã 1,3 GB (phiên này 820 MB, 9 phiên): <đường dẫn> · /scratch để xem, /scratch clear để xoá các phiên khác`. Chi tiết ở [permissions.md](permissions.md#thư-mục-tạm-của-phiên-scratchpad).

## Câu trả lời đang stream

Câu trả lời được vẽ bằng markdown (đậm, danh sách, bảng, code). Trong lúc model đang viết, chỉ phần đã "chốt" mới được vẽ, để không thấy `**`, `##`, `|` thô rồi mới đổi sang bản đã format:

- Các dòng đã xuống dòng hiện ngay. Dòng đang viết dở hiện kèm con trỏ `▍` nếu là chữ thường hoặc một mục danh sách đã có chữ; nó dừng trước dấu `**`, `` ` ``, `*` chưa đóng.
- Dòng dở là tiêu đề (`#`), dòng bảng (`|`), fence code (```` ``` ````) hay ký hiệu còn đang gõ thì chờ tới khi xuống dòng.
- **Bảng** được giữ lại tới khi viết xong, trong lúc đó hiện `đang dựng bảng… (N hàng)`. Bảng hiện ra một lần, không co giãn cột theo từng hàng.
- Chữ mới được gom và vẽ mỗi 32ms (một khung hình), không vẽ lại theo từng token.

## Dòng chế độ và status bar

- **Dòng chế độ** (ngay dưới ô nhập), từ trái sang phải:
  - chế độ quyền `‖ chỉ đọc` / `▸ sửa có hỏi` / `▸▸ tự động` / `▸▸▸ bỏ qua quyền` (đỏ, chỉ khi mở bằng `--yolo`), kèm `(shift+tab đổi)` khi dòng còn chỗ;
  - số subagent đang chạy;
  - gợi ý phím: `esc dừng` khi agent đang chạy, `? phím tắt · / lệnh` khi rảnh.
- **Status bar** (dòng cuối cùng): provider · model, effort (khi model nhận effort), MCP, skill đang bật, và context đang dùng.
  - Effort hiện mức đã lưu cho model đang dùng, cũng là mức gửi đi, ví dụ `● high` (⊘ off · ○ low · ◐ medium · ● high · ◉ xhigh/max); `ctrl+t` đổi nhanh, `/effort` chỉnh cả subagent và ultradesk (xem [effort.md](effort.md)).
  - Luôn hiện `ctx N% · đã dùng/cửa sổ` (như opencode, Codex). Cửa sổ là `limit.input` của model (không có thì `limit.context`), hoặc trần `compactWindow` nếu thấp hơn. Số đã dùng là token của request gần nhất theo provider (đầu vào gồm cả cache, cộng đầu ra), cập nhật sau mỗi bước gọi model.
  - Khi còn ≤ 15% tới ngưỡng tự nén, thêm `còn N% tới tự nén`; N tính theo ngưỡng, như Claude Code.
  - Khi không có gì tự nén nữa (tự nén đã tắt, đã lỗi 3 lần liền, hoặc đã vượt ngưỡng), thêm `· /compact` màu đỏ.
- **Lần đầu Shift+Tab tới ▸▸ tự động**, một hộp xác nhận giải thích auto mode, với 3 lựa chọn: Bật / Bật và đặt làm mặc định / Không, quay lại.
  - Trong lúc hộp mở, chế độ quyền chưa đổi.
  - Đoạn giải thích này cũng có trong `/permissions` khi đang ở ▸▸.

## Suy luận của model

- Mỗi lần model suy luận là một dòng `✻ Đã suy luận 12s · ctrl+o xem`. **ctrl+o** mở mọi khối; **bấm chuột** vào một dòng chỉ mở khối đó. Mở lúc model đang nghĩ thì chữ chạy trực tiếp.
- `/config` → **Hiện suy luận** (`ui.thinking`): `collapsed` (mặc định), `full` (luôn in đủ), `hidden` (không hiện, kể cả khi bấm ctrl+o). Mục này chỉ đổi màn hình; model có suy luận hay không là do [effort](effort.md).
- Claude 5 chỉ gửi bản tóm tắt suy luận khi được yêu cầu: OpenTrading yêu cầu trừ khi đặt `hidden`. Việc này không đổi chi phí hay prompt cache, nhưng câu trả lời bắt đầu chậm hơn một chút. Áp dụng khi gọi Anthropic trực tiếp hoặc qua OpenRouter, effort khác `off`.
- Có provider không gửi chữ (OpenAI). Khi đó dòng chỉ có số giây, và chỉ hiện khi lâu từ 1 giây.
- Mở lại phiên vẫn xem được, nhưng không có số giây. `/save` và `/export` không ghi phần suy luận.

## Gộp tool calls

- `/config` → **Hiện tool calls** (`ui.toolCalls`): `full` (mặc định, mỗi tool một dòng kèm kết quả) hoặc `grouped`: các tool liền nhau thành một dòng `● Đã gọi 5 tool · 3 lần suy luận · 3.2s · ctrl+o xem`. Thời gian là tổng của các tool.
- Vẫn hiện riêng: tool lỗi, bị chặn hoặc nguồn dữ liệu lỗi, tool đang chờ bạn duyệt hoặc trả lời, câu trả lời của bạn, biểu đồ, subagent, card ultradesk.
- **ctrl+o** hiện lại từng tool như ở `full`.
- **Bấm chuột** vào một tool chỉ mở tool đó, bấm lần nữa thì thu lại; bấm vào dòng gộp thì chỉ mở nhóm đó, bấm vào một nhóm subagent thì chỉ mở cây của nhóm đó. Kéo chuột vẫn là bôi chọn chữ. Khi ctrl+o đang mở tất cả thì bấm chuột không đổi gì.
- Mở hay thu, chỗ đang nhìn giữ nguyên: ctrl+o giữ dòng trên cùng của màn hình, bấm chuột giữ dòng vừa bấm. Đang ở cuối cũng vậy; bấm **ctrl+end** hoặc gửi câu hỏi mới để theo tiếp câu trả lời. Thu lại khi đang ở giữa một kết quả dài thì dòng tên của tool đó lên đầu màn hình.

## Panel subagent

- Panel liệt kê subagent của phiên: đang chạy, đang chờ slot, và các subagent vừa xong (ở lại 5 giây rồi biến mất).
- Mỗi dòng gồm loại, mô tả, tool đang gọi. Bên phải là thời gian và token, hoặc `chờ slot`, hoặc đếm ngược retry.
- Panel hiện tối đa 5 dòng; terminal thấp thì ít dòng hơn. Phần còn lại hiện `… +N agent`.
- **Phím:**
  - **↓** ở cuối ô nhập (đã qua câu mới nhất trong lịch sử, con trỏ ở dòng cuối) để chọn một dòng;
  - **↑↓** di chuyển;
  - **enter** mở agent trong `/tasks`;
  - **x hai lần** (hoặc **ctrl+x**) dừng agent;
  - **esc** hoặc gõ chữ: quay về ô nhập.
- Trong lịch sử chat, mỗi nhóm subagent chỉ có 1 dòng. **ctrl+o** mở cây chi tiết: yêu cầu, các tool, báo cáo.

## /model

- Thứ tự các nhóm: `★ Yêu thích` → `Gần đây` → từng provider đã kết nối (provider đang dùng đứng đầu).
- **Phím:**
  - **ctrl+f** đánh dấu hoặc bỏ yêu thích;
  - **←/→** nhảy giữa các nhóm khi ô lọc trống;
  - gõ để lọc trên mọi provider.
- **Bước chọn effort** (giống popup reasoning của Codex): Enter trên một model có hơn một mức effort chưa đổi model ngay. Thay vào đó, bảng `Effort cho <model>` hiện ra.
  - Bảng gồm `auto` và các mức model đó nhận. Cột phải ghi giá trị gửi đi, ví dụ `thinkingLevel high` hoặc `thinkingBudget 8192`.
  - Dòng tô sẵn là mức đã lưu cho chính model này (`đã lưu cho model này`; model chưa đặt thì là `auto`). **Enter** ngay trên dòng đó (chưa di chuyển) chỉ đổi model. Chọn dòng khác thì lưu model và mức đó cho model đó.
  - **Esc** quay về danh sách, giữ chữ lọc và dòng đang chọn, không đổi gì.
  - Model không có mức effort thì đổi ngay như trước.
  - Tắt bước này trong `/config` → **Hỏi effort khi chọn model** (`"ui": { "askEffort": false }`). Khi tắt, `/model` chỉ đổi model, và phiên chạy mức đã lưu cho model mới.
- Yêu thích không dùng được (provider chưa kết nối, hoặc model không còn trong danh mục) hiện màu xám, kèm lý do.
- Danh sách yêu thích và gần đây lưu ở `~/.opentrading/model.json`.
- Các picker model trong `/config` dùng cùng cách nhóm này.

## Báo cho terminal

Tắt hết các báo dưới đây bằng `/config → Báo khi xong / cần duyệt` (`ui.terminalNotify`).

- **Vòng tiến trình trên tab:** quay khi agent làm, vàng khi chờ bạn. Chỉ bật trên Windows Terminal, ConEmu và Ghostty (OSC 9;4), vì terminal khác có thể hiểu nhầm thành thông báo. Thoát app thì vòng tự tắt.
- **Thông báo desktop:** khi trả lời xong, cần bạn duyệt, model hỏi bạn, hoặc lượt bị lỗi. Chỉ gửi khi cửa sổ terminal **không** được focus, và mỗi loại chỉ một lần cho tới khi bạn quay lại.
- **Trạng thái chương trình (OSC 7501):** gửi cho terminal nào hỗ trợ.

## Đường dẫn file bấm được

Đường dẫn tới file có thật trong thư mục làm việc (và các thư mục `/add-dir`) hiện thành link trong câu trả lời, nhãn tool và kết quả tool: có gạch chân, Ctrl+click mở file bằng app mặc định. Chỉ link loại file để xem (md, csv, json, pdf, ảnh…), không link script hay chương trình.

Link chỉ bật khi terminal báo có hỗ trợ (OSC 8). Có khi terminal hỗ trợ nhưng không báo, ví dụ PowerShell mở bằng Win+R hoặc từ menu Start rồi được chuyển sang Windows Terminal. Khi đó bật bằng tay:

```powershell
$env:OPENTRADING_HYPERLINKS="1"; ot .
```

`OPENTRADING_HYPERLINKS=0` tắt link ở mọi terminal.

## Gắn file bằng `@`

Gõ `@` trong ô nhập để chọn file hoặc thư mục trong thư mục làm việc (giống Claude Code, opencode). File được gắn sẽ được **đọc sẵn và gửi kèm tin nhắn**, model không phải tự gọi `read_file`.

- **Danh sách:** gõ tiếp để lọc (không cần dấu, `bao-cao` tìm được `báo-cáo.md`). `↑↓` chọn, `Enter` gắn, `Tab` điền (trên thư mục thì mở vào thư mục đó), `Esc` đóng.
  - Trong git repo: lấy theo `git ls-files`, có cả file chưa commit, bỏ những gì `.gitignore` bỏ. Ngoài git: duyệt thư mục, bỏ `node_modules`, `.git`, `.venv`…
  - File khoá/mật khẩu (`.env`, `auth.json`, `.ssh`…) không bao giờ hiện trong danh sách.
  - Nếu mở OpenTrading ở thư mục home hoặc gốc ổ đĩa, thư mục làm việc là `~/.opentrading/workspace`; danh sách ghi rõ đang tìm ở đâu.
- **Pill:** file đã chọn thành `@đường/dẫn` màu xanh; một lần Backspace xoá cả pill. Gõ tay `@ghi-chu.md` cũng được, miễn file có thật trong thư mục làm việc. Tên có dấu cách: `@"bao cao.md"`. Chỉ một đoạn: `@ghi-chu.md#L10-20`.
- **Gửi cho model:** nội dung đọc như `read_file` (đánh số dòng; thư mục thành danh sách; PDF, Excel, Word đọc được; ảnh gửi kèm nếu model đọc được ảnh). Dưới tin nhắn hiện `⎿ Đã đọc ghi-chu.md (120 dòng)`, nội dung file không hiện trong chat.
- **Không tốn context vô ích** (mỗi request gửi lại toàn bộ lịch sử):
  - Mỗi file tối đa 20.000 ký tự, mỗi tin nhắn tối đa 50.000 ký tự. Phần còn lại: model được ghi chú để tự đọc tiếp bằng `read_file` với `offset`.
  - Gắn lại một file chưa đổi (cùng đoạn dòng) thì chỉ gửi một dòng "không đổi so với bản đã gắn".
  - Nội dung file gắn ở các lượt cũ (trừ 2 lượt gần nhất) được dọn theo đợt, khi dọn được từ 20k token trở lên, để không phá cache của provider mỗi lượt. Lúc nén hội thoại thì dọn hết.
- Không đọc: file ngoài thư mục làm việc, file nhạy cảm (model được báo; nếu cần thì nó gọi `read_file` và bạn được hỏi), tối đa 10 file mỗi tin nhắn.

## Cuộn chat

- Lăn chuột: **5 dòng mỗi nấc**. Đổi ở `/config → Tốc độ lăn chuột` (3 → 5 → 8 → tăng tốc khi lăn nhanh), hoặc trong `config.json`: `"ui": { "scrollSpeed": 5 }`, `"ui": { "scrollAcceleration": true }`.
- `PageUp` / `PageDown`: nửa màn hình. `Ctrl+Home` / `Ctrl+End`: đầu / cuối hội thoại (`Home`/`End` trơn vẫn là của ô nhập).
- Đã cuộn lên thì góc dưới hiện `↓ ctrl+end xuống cuối`; có chữ mới trong lúc đó thì đổi thành `↓ có nội dung mới · ctrl+end`. Bấm chuột vào đó cũng xuống cuối. Cuộn về sát cuối thì chat lại tự bám theo chữ mới.
- Nền động (băng giá) chỉ chạy ở màn Home. Vào hội thoại thì nền đứng yên, để màn hình chỉ vẽ lại khi có thay đổi: lăn chuột được vẽ ngay, terminal nhận ít dữ liệu hơn.

## Phím tắt

Gõ `?` khi ô nhập trống để xem bảng phím tắt. Gõ phím bất kỳ để đóng; nếu là chữ thì chữ đó được gõ tiếp vào ô nhập.

`ctrl+t` đổi effort của phiên chính (auto → các mức model nhận → auto); `ctrl+o` cũng mở card cuối của một run ultradesk đã xong.

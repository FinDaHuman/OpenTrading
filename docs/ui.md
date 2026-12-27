# Giao diện

Giao diện của bản 0.8.0 (Rust, ratatui): nền phẳng, không khung, mỗi màu một nghĩa. Xanh lơ là chỗ con trỏ, link và việc đang chạy; xanh lá, đỏ, vàng, tím chỉ dùng cho giá và trạng thái (xong, lỗi, chờ).

```
  OpenTrading  Biểu đồ giá FPT                                  HOSE nghỉ · mở lại thứ Hai

  Vẽ biểu đồ giá FPT 30 phiên                                   ← câu bạn hỏi

  ▸ Đã lấy 2 dữ liệu, vẽ biểu đồ · 11 giây                      ctrl+o xem 4 bước

  FPT đóng cửa 47,1 nghìn đồng, tăng 3,5% …                     ← câu trả lời

  › Hỏi tiếp, hoặc gõ / để xem lệnh                             ← ô nhập
  Chỉ đọc shift+tab   GPT OSS 120B high   bộ nhớ 33%            ? phím tắt
```

## Màn hình mở

Ba phiên gần nhất của thư mục, ba câu hỏi mẫu, và việc còn thiếu (chưa kết nối model, chưa có nguồn dữ liệu). `↑↓` chọn, `enter` mở; câu mẫu chỉ được điền vào ô nhập, chưa gửi. `↑` ở dòng đầu vẫn gọi lại câu cũ. Đường kẻ phía trên là trang trí, không phải số liệu; nó dừng ở phím đầu tiên hoặc sau một phút, và tắt hẳn bằng `/config` → **Chuyển động**.

## Thông báo

- **Thông báo ngắn** hiện ở bên phải dòng dưới ô nhập. Mỗi lúc chỉ hiện một thông báo, tự tắt sau vài giây.
  - Thông báo dài hơn chỗ còn trống thì có dòng riêng, tự xuống dòng, không bị cắt.
- **Cảnh báo và lỗi quan trọng** hiện thành thẻ ở góc trên phải, viền màu theo mức độ, tối đa 3 thẻ. Ví dụ: MCP server mất kết nối. Khi server kết nối lại, thẻ đó tự gỡ.
- **Lịch sử chat chỉ giữ những gì cần đọc hoặc copy lại**:
  - output lệnh (danh sách `/undo`, đường dẫn `/export`, `/profile`, hướng dẫn `Dùng: …`);
  - lỗi của lượt; "Đã dừng."; dòng nén hội thoại.
- **Xác nhận một thao tác** (đổi model, lưu key, bật skill, MCP, `/save`, `/undo <số>`…) chỉ là thông báo, không ghi vào lịch sử chat.

## Các bước làm việc

Khi agent làm, dưới câu hỏi là việc đang làm bằng lời thường, ví dụ "Đang lấy giá FPT", kèm thời gian, token và `esc dừng`. Nếu có danh sách việc thì hiện việc đang làm, `việc 2/3` và các việc sau đó.

- Thời gian **dừng đếm** khi agent chờ bạn duyệt hoặc trả lời.
- **Thử lại:** khi provider lỗi tạm thời (503, quá tải, 429…), dòng này báo lỗi và **đếm ngược từng giây**; thử xong thì trở lại bình thường. Hết số lần thử thì lỗi mới vào lịch sử.
- Mẹo khi chờ lâu: tắt ở `/config` → **Mẹo khi chờ**.

Trả lời xong, mọi bước gập thành một dòng: `▸ Đã lấy 2 dữ liệu, tính toán 1 lần · 11 giây`.

- **ctrl+o** mở mọi bước: tên tool, tham số, kết quả, thời gian, suy luận. Bấm chuột vào một dòng chỉ mở dòng đó. Chỗ đang nhìn giữ nguyên.
- Không bao giờ gập: tool có thay đổi gì đó bên ngoài, lỗi, việc bị chặn, nguồn dữ liệu lỗi, việc chờ bạn duyệt hay trả lời, biểu đồ, card ultradesk.
- `/config` → **Các bước làm việc** (`ui.toolCalls`): `grouped` (mặc định, gập), `list` (mỗi bước một dòng) hoặc `full` (mỗi bước kèm kết quả).
- Khi thư mục tạm của dự án vượt ngưỡng (mặc định 1 GB), ngay dưới câu trả lời có dòng `▲ Thư mục tạm của dự án đã 1,3 GB (phiên này 820 MB, 9 phiên): <đường dẫn> · /scratch để xem, /scratch clear để xoá các phiên khác`. Chi tiết ở [permissions.md](permissions.md#thư-mục-tạm-của-phiên-scratchpad).

## Câu trả lời đang stream

Câu trả lời được vẽ bằng markdown (đậm, danh sách, bảng, code). Trong lúc model đang viết, chỉ phần đã "chốt" mới được vẽ, để không thấy `**`, `##`, `|` thô rồi mới đổi sang bản đã format:

- Các dòng đã xuống dòng hiện ngay. Dòng đang viết dở hiện kèm con trỏ `▍` nếu là chữ thường hoặc một mục danh sách đã có chữ; nó dừng trước dấu `**`, `` ` ``, `*` chưa đóng.
- Dòng dở là tiêu đề (`#`), dòng bảng (`|`), fence code (```` ``` ````) hay ký hiệu còn đang gõ thì chờ tới khi xuống dòng.
- **Bảng** được giữ lại tới khi viết xong, trong lúc đó hiện `đang dựng bảng… (N hàng)`. Bảng hiện ra một lần, không co giãn cột theo từng hàng.
- Chữ mới được gom và vẽ mỗi 32ms (một khung hình), không vẽ lại theo từng token.

## Dòng dưới ô nhập

- **Bên trái:** chế độ quyền (Chỉ đọc, Sửa có hỏi, Tự động, Bỏ qua quyền) · model và effort đang gửi · `bộ nhớ N%`, phần cửa sổ của model đã dùng. Bấm shift+tab đổi chế độ, `ctrl+t` đổi effort (xem [effort.md](effort.md)).
  - Cửa sổ là `limit.input` của model (không có thì `limit.context`), hoặc trần `compactWindow` nếu thấp hơn. Số đã dùng là token của request gần nhất theo provider. Con số đổi màu khi gần tới ngưỡng tự nén; `/context` có mọi chi tiết.
- **Bên phải:** thứ đang chạy (`2 subagent`, `Ultradesk 3/6`) với `↓ mở`, `esc dừng` khi agent làm, `Đang nối nguồn dữ liệu` khi nguồn chưa sẵn sàng, hoặc `? phím tắt`. Thông báo ngắn cũng hiện ở đây.
- **Lần đầu Shift+Tab tới Tự động**, một hộp xác nhận giải thích chế độ Tự động, với 3 lựa chọn: Bật / Bật và đặt làm mặc định / Không, quay lại.
  - Trong lúc hộp mở, chế độ quyền chưa đổi.
  - Đoạn giải thích này cũng có trong `/permissions` khi đang ở Tự động.

## Suy luận của model

- Suy luận tính là một bước làm việc, mở bằng **ctrl+o** hoặc bấm chuột. Mở lúc model đang nghĩ thì chữ chạy trực tiếp.
- `/config` → **Suy luận của model** (`ui.thinking`): `collapsed` (mặc định), `full` (luôn in đủ), `hidden` (không hiện, kể cả khi bấm ctrl+o). Mục này chỉ đổi màn hình; model có suy luận hay không là do [effort](effort.md).
- Claude 5 chỉ gửi bản tóm tắt suy luận khi được yêu cầu: OpenTrading yêu cầu trừ khi đặt `hidden`. Việc này không đổi chi phí hay prompt cache, nhưng câu trả lời bắt đầu chậm hơn một chút. Áp dụng khi gọi Anthropic trực tiếp hoặc qua OpenRouter, effort khác `off`.
- Có provider không gửi chữ (OpenAI). Khi đó dòng chỉ có số giây, và chỉ hiện khi lâu từ 1 giây.
- Mở lại phiên vẫn xem được, nhưng không có số giây. `/save` và `/export` không ghi phần suy luận.

## Biểu đồ

Biểu đồ dùng hết chiều rộng nội dung. Nến: dòng đầu là mã, giá đóng cửa và thay đổi so với phiên trước; bên phải là đơn vị, số phiên, khoảng ngày. Giá cuối có đường kẻ và nhãn trên trục, đáy và đỉnh ghi ngay trên hình, `KL` là khối lượng. Số viết theo kiểu Việt Nam (`1.234,5`). Xanh lá là tăng, đỏ là giảm; nhiều mã trên một hình dùng màu khác để không bị hiểu nhầm.

## Cột bên phải

Cửa sổ rộng từ 150 cột có thêm một cột: các mã trong phiên với giá **đã lấy** từ nguồn dữ liệu trong 14 ngày gần nhất (không gọi thêm request nào; không chắc đơn vị hay ngày thì không hiện), việc đang chạy, nguồn của câu trả lời, file đã đổi. Mục nào trống thì không hiện.

## Duyệt một việc

Thẻ duyệt là một câu hỏi ("Tạo file fpt.md?") kèm nội dung. `←→` hoặc một chữ cái chuyển tới một mục (**Y** lần này, **A** cả phiên, **L** luôn cho phép, **M** đổi chế độ, **N** không, **S** không và nói lý do), rồi `enter` xác nhận. `esc` là không.

- Nội dung dài có dòng `còn N dòng`; `pgdn` / `pgup` để xem hết.
- Gõ dở câu hỏi tiếp theo thì không bao giờ thành câu trả lời: một chữ cái chỉ chuyển mục khi bấm riêng nó, và `enter` đầu tiên sau khi gõ hay dán chữ chỉ nhắc bạn bấm lại. Các thẻ hỏi khác cũng vậy.
- Cửa sổ quá thấp để thấy nội dung thì không duyệt được.

## Panel subagent

- Danh sách subagent của phiên: đang chạy, đang chờ slot, và vừa xong.
- Mỗi dòng gồm loại, mô tả, việc đang làm; bên phải là thời gian và token, hoặc `chờ slot`, hoặc đếm ngược thử lại.
- **Phím:**
  - **↓** ở cuối ô nhập (đã qua câu mới nhất trong lịch sử, con trỏ ở dòng cuối) để mở;
  - **↑↓** di chuyển;
  - **enter** mở agent trong `/tasks`;
  - **x hai lần** (hoặc **ctrl+x**) dừng agent;
  - **esc** hoặc gõ chữ: quay về ô nhập.
- Trong lịch sử chat, một nhóm subagent gập cùng các bước khác. **ctrl+o** mở cây chi tiết: yêu cầu, các tool, báo cáo.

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
- **Gửi cho model:** nội dung đọc như `read_file` (đánh số dòng; thư mục thành danh sách; PDF, Excel, Word đọc được; ảnh gửi kèm nếu model đọc được ảnh). Dưới tin nhắn hiện `Đã đọc ghi-chu.md (120 dòng)`, nội dung file không hiện trong chat.
- **Không tốn context vô ích** (mỗi request gửi lại toàn bộ lịch sử):
  - Mỗi file tối đa 20.000 ký tự, mỗi tin nhắn tối đa 50.000 ký tự. Phần còn lại: model được ghi chú để tự đọc tiếp bằng `read_file` với `offset`.
  - Gắn lại một file chưa đổi (cùng đoạn dòng) thì chỉ gửi một dòng "không đổi so với bản đã gắn".
  - Nội dung file gắn ở các lượt cũ (trừ 2 lượt gần nhất) được dọn theo đợt, khi dọn được từ 20k token trở lên, để không phá cache của provider mỗi lượt. Lúc nén hội thoại thì dọn hết.
- Không đọc: file ngoài thư mục làm việc, file nhạy cảm (model được báo; nếu cần thì nó gọi `read_file` và bạn được hỏi), tối đa 10 file mỗi tin nhắn.

## Cuộn chat

- Lăn chuột: **5 dòng mỗi nấc**. Đổi ở `/config → Tốc độ lăn chuột` (3 → 5 → 8 → tăng tốc khi lăn nhanh), hoặc trong `config.json`: `"ui": { "scrollSpeed": 5 }`, `"ui": { "scrollAcceleration": true }`.
- `PageUp` / `PageDown`: nửa màn hình. `Ctrl+Home` / `Ctrl+End`: đầu / cuối hội thoại (`Home`/`End` trơn vẫn là của ô nhập).
- Đã cuộn lên thì góc dưới hiện `↓ ctrl+end xuống cuối`; có chữ mới trong lúc đó thì đổi thành `↓ có nội dung mới · ctrl+end`. Bấm chuột vào đó cũng xuống cuối. Cuộn về sát cuối thì chat lại tự bám theo chữ mới.

## Cài đặt

`/config` chia theo nhóm: `tab` đổi nhóm, `↑↓` chọn, `←→` đổi giá trị (lưu ngay), gõ để lọc trong mọi nhóm.

- **Biểu tượng** (`ui.glyphs`): `auto`, `full`, `safe` (chỉ ký tự mà font của console Windows cũ có) hoặc `ascii`. `auto` chọn `safe` khi chạy trong console Windows cũ. Thấy ô vuông có dấu hỏi thì chọn **An toàn**.
- **Độ rộng nội dung** (`ui.width`): 100, 120 (mặc định) hoặc 140 cột.
- **Chuyển động** (`ui.motion`): tắt thì không có gì trên màn hình tự chuyển động.

## Phím tắt

Gõ `?` khi ô nhập trống để xem bảng phím tắt. Gõ phím bất kỳ để đóng; nếu là chữ thì chữ đó được gõ tiếp vào ô nhập.

`ctrl+t` đổi effort của phiên chính (auto → các mức model nhận → auto); `ctrl+o` cũng mở card cuối của một run ultradesk đã xong.

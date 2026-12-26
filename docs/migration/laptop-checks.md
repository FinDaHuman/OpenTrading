# Checks for the Windows laptop

What only that machine can check: Windows itself, WSL, and real models. Use a separate `OPENTRADING_HOME`, so real sessions and memory stay as they are. Results go into the notes of the laptop session.

**Ready for these checks: the newest commit of `claude/eloquent-mayer-vll8mq`.** CI has passed on Linux, Windows and macOS, and the release workflow has built all nine archives; the final report names the commit and the runs. Nothing is merged, tagged or published.

## By hand on Windows

1. **Old console:** start `conhost.exe`, then the app. No boxes on any screen: start, a chart, an approval, `/config`, `/desk`. `/config` → **Biểu tượng** → "Đầy đủ" and back repaints at once.
2. **Windows Terminal:** the same screens at 120 × 34, 70 × 24 and 168 × 40, against the boards.
3. **Update with a window open:** 0.7.0 updates to the archives of the final commit while another 0.7.0 window runs.
4. **Two versions on one home:** 0.7.0 and 0.8.0 open together, both saving settings and sessions.
5. **Links and copying:** select an answer and paste it into Notepad: text only.

## With real models

6. One short turn with a tool on Claude, GPT, Gemini, and DeepSeek or Qwen. Claude reports cached tokens on its second turn.
7. **A chart question** ("Vẽ biểu đồ giá FPT 30 phiên") with the data server. The answer fits one 120 × 34 screen, and the figures match the price board.
8. **Financial pages:** `opentrading -p "Đọc bảng ở <địa chỉ> và chép lại từng số" --model <model>` on CafeF and Vietstock. Every figure stands under the same labels as on the page.
9. **Ultradesk**, smallest size, stopped midway and resumed. The resumed run takes over the agents that had answered.

## In WSL

10. `OT_REQUIRE_SANDBOX=1 cargo test --workspace` with bubblewrap installed. No sandbox test is skipped.

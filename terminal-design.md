# Terminal redesign: spec

**Status: approved by the owner on 27/12/2026 for 0.8.0, parts A and B. Build both.** Screens: the canvas "OpenTrading terminal redesign", private to the owner; its sources are in `design/` on this branch. Seen on `7d802441` (interface of `83dca2a2` to `9bda1e59`) in real windows of Windows Terminal 1.25 and the old Windows console.

## A. Defects, for 0.8.0

### A1. Boxes with a question mark in the old Windows console (W-14, medium)

- **Steps:** run the app under `conhost.exe` (what a double-click opens on many Windows 10 PCs; font Consolas). **Actual:** the logo's corners and the volume bars are boxes. In Windows Terminal the same screens are fine.
- **Cause:** Consolas has no quadrant blocks (`▙▛▜▝▟`), no eighth blocks (`▁▂▃▅▆▇▉▊▋▍▎▏▔`), and none of `✓ ❯ ◆ ◇ △ ⬡` or braille. The old console does not borrow them from another font.
- **Fix:** three sets of characters, chosen once at start, all drawn through one place (no literal symbols in widgets):

| Use | Full | Safe | ASCII |
| --- | --- | --- | --- |
| Done, error | `✓ ✘` | `√ ×` | `ok loi` |
| Working | braille | `\| / – \` | `\| / - \` |
| Pick, folded, open | `› ▸ ▾` | `› ► ▼` | `> + -` |
| Step running, waiting | `• ○` | `• ○` | `* o` |
| Bars | eighths | `▄ █` | `#` |
| Panel corners | `╭╮╰╯` | `┌┐└┘` | `+` |

- **Choice:** `ui.glyphs` in the settings (`auto`, `full`, `safe`, `ascii`) wins. `auto`: on Windows, full when `WT_SESSION` or a known `TERM_PROGRAM` is set, else safe; elsewhere full, but ASCII when `TERM` is `linux` or `dumb`. Every safe character is in Consolas and in Lucida Console (checked with their font tables).
- **Test:** render every screen with the safe set and fail on any character outside an allowed list.

### A2. The quiet grey is too weak (low)

- `TX3 #64758A` has contrast 4.2 on `BG` and 3.8 on `PANEL`, and it carries tool results, hints and labels. Use `#8898AC`: 5.2 or more on every ground the screens use.

## B. The redesign (approved)

**Goal:** the answer is the loudest thing on the screen; the machinery is one quiet line; colour means the market.

### What is wrong now

1. Tool steps, their JSON arguments, exit codes and paths outweigh the answer. One question with a chart fills more than two screens before its conclusion.
2. English internals show in a Vietnamese app: `Tools loaded: write_file`, `Started ultradesk run…`, `[exit code 0 · …]`.
3. Green means up, brand, success, selection and bullets at once. Purple and cyan, ceiling and floor on the board, also mean thinking, ultradesk and read-only mode.
4. The brand shows twice, and status is spread over header, mode row and footer: 7 rows of frame.
5. The start screen offers `/connect` and `/model` to someone already connected, and nothing to go on with. The moving lines are cut by a visible rectangle.
6. `/config` is one flat list of 21 items with cut descriptions.
7. The `/desk` panel repeats the card already in the chat. Stages read `0/0`.
8. A chart uses about 60% of its card, has ISO dates and points in decimals beside comma decimals in the text.

### Rules

- **Colour:** blue `#8AB4FF` for cursor, links, focus and running work. Green, red, purple and cyan only for prices. Yellow for reference price and for what waits on the user. A tick or an error also has its sign or word, so nothing rests on colour alone.
- **Grounds:** `#0B0F14` page, `#131A23` panel, `#1C2632` raised (the user's words, the picked row), `#2C3949` lines. Panels are fills, not frames: fewer special characters, and copying text picks up no borders.
- **Frame:** header 1 row (brand, title, market state), 1 empty row, prompt 3 rows, status 1 row (mode, model, memory; on the right what matters now).
- **Steps:** while working, a list in plain Vietnamese with the current one in bold and at most one line of detail. When the answer is done, one line: `▸ Đã lấy 30 phiên giá và tính 3 chỉ số   11 giây · ctrl+o xem 6 bước`. Errors, refusals and anything the user approved stay visible. Thinking counts as a step and has no row of its own.
- **Step names:** each built-in tool gives a Vietnamese phrase for running and done. MCP tools use the server's title when it has one, else a phrase from the tool's name. `ctrl+o` shows today's full detail, unchanged.
- **Answers:** conclusion first and bold. Sources as `[1]` in the text and one `Nguồn` line at the end, when the answer gives them; never invent one.
- **Charts:** full width of the text column. Title row: ticker, last price, change; unit and range on the right. Last price marked on the axis, low or high labelled once, dates as `25/12`, comma decimals.
- **Approval:** the title says what will happen. Body is the diff, wrapped rather than cut. Letters and digits only move the choice, `N` and `S` too; enter confirms, esc refuses. Enter does nothing within 0.8 s of the last typed key, not of the card's birth (changed on 27/12, see W-18, R6-1 and R7-1). A letter counts only when pressed alone, with 0.8 s of quiet before it. As soon as a second key shows that the user is typing, the choice goes back to where it stood, and the next enter only says so, however long the rest before it.
- **Start:** last three sessions, three example questions, and a setup line only for what is missing. The first run, with no model, shows the setup steps instead. The line pattern stays above the text, moves only here, and stops on the first key.
- **Settings:** groups on the left, items on the right, description only for the picked one, `←→` changes the value.
- **Ultradesk:** one card in the chat with the three stages as bars and one finding per finished agent. `/desk` opens that card for keys and does not draw a second one. A stage not started says `chờ`.
- **Data sources:** while one connects, `Đang nối nguồn dữ liệu…` on the start screen and on the right of the status row; yellow with `/mcp` when it fails; nothing when all is well (added on 27/12, see W-19).
- **Widths:** below 80 columns, right-hand notes go. 80 to 149, one column, text at most 120. From 150, a right column of 44: tickers named in the session with prices already fetched (no extra requests), and no price rather than a doubtful one: the unit comes from the tool, the newest day wins, the year is shown when it is another one, a change only from daily bars (see R6-2), runs, sources, changed files.
- **Motion:** none outside the start screen except the working sign. One setting turns all of it off.

### Reading the boards

- Green is also used on them for finished work: the tick, a finished stage and added lines in a diff. That is intended. It stays out of the brand, selection, bullets and modes.
- On `Working`, the line "Khi xong, cả khối này gập còn một dòng:" and the folded line under it only show the later state. They are not part of that screen.
- Candles on the boards are drawn finer than a cell allows. Build them with half blocks and thin wicks, as the interface does now.

### Order of work

1. A1 and A2. 2. Roles for colour, frame, folded steps with Vietnamese names. 3. Charts, start screen, approval. 4. Settings groups, ultradesk card. 5. Right column.

### Done when

- Each screen matches its board at 120 × 34, and still works at 70 × 24 and 168 × 40.
- The answer to the FPT chart question fits one 120 × 34 screen when done.
- No JSON, tool name, exit code or path shows without `ctrl+o`, except in errors.
- Safe characters only, in the old console: no boxes. I check this here with real windows.
- Keys, sessions and settings of 0.7.0 keep working.

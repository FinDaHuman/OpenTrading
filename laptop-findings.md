# Laptop findings (Windows 11, WSL Ubuntu)

Notes for the Rust migration session. **Never merge this branch.** Newest first. Code fixes stay with the migration session.

## Results

| Check | Commit | Result |
| --- | --- | --- |
| L1-1 settings lock on Windows | `8fb632cd` | Pass |
| L1-2 Windows commands | `8fb632cd` | Pass (two notes: W-3, W-4) |
| L1-3 WSL sandbox, `OT_REQUIRE_SANDBOX=1` | `8fb632cd` | Pass: sandbox tests ran, none skipped |
| L1-4 real models | `8fb632cd`, `9921417d` | Pass: Claude (Haiku 5.5, Sonnet 5.6), GPT 5.4 Nano, Gemini 3.5 Flash Lite and six other vendors call tools and answer correctly |
| L1-5 financial pages | `9921417d` | Pass on the pages I tried (one note: W-5). None had a section title under its header row, so this does not contradict R2-4; I will run it again after the R2-1 to R2-4 fixes |
| Windows test suite | `9921417d` | All pass (432 lines `ok`, 3 of them my own local tests) |
| WSL test suite, sandbox required | `9921417d` | All pass (438) |
| L2-1 subagents on a real model (two in parallel) | `9921417d` | Pass |
| L2-1 ultradesk on a real model | `83dca2a2` | Pass: smallest size, stopped with ctrl+x after 1 agent; the app was then killed; resumed after a restart with that agent "từ journal"; killed again while running and resumed with 4 agents reused; the last 2 ran and the report arrived |
| Live MCP server, 176 tools | `9921417d` | Pass: same FPT price and growth as 0.7.0; token never written to disk |

| Windows test suite | `83dca2a2` | All pass (499 lines `ok`, a few of them my own) |
| Terminal interface in a real Windows console | `83dca2a2` | Pass so far: start, help, sessions, settings, context, resize; a live turn with a candle chart; a write approved from its diff; ultradesk card and progress; ctrl+c twice exits |
| 0.7.0 data opened in Rust (copy, no keys) | `83dca2a2` | Pass: 114 sessions listed, one reopened |
| Release build, static runtime | `83dca2a2` | Starts, 30 MB, no `VCRUNTIME140.dll`. First screen in 0.05 to 0.15 s; a key shows after 19 ms (0.7.0: 24 ms) |

| Windows test suite | `9bda1e59` | 1 failure, a file name in the test (W-13) |
| WSL test suite, sandbox required | `9bda1e59` | All pass (543) |
| IPv4 first (W-2) | `9bda1e59` | Pass: Claude Haiku 5.5, Gemini 3.5 Flash Lite and GPT 5.4 Nano answer on this PC, whose IPv6 still goes through Hong Kong |
| No Visual C++ runtime (W-7) | `9bda1e59` | Pass (debug build; to repeat on the release archive) |
| Page reader, cases of R2-1 to R2-4 and W-5 | `9bda1e59` | Pass: nothing aborts, slowest 2.4 s (4,000 nested lists), labels right. Debug build on a test thread |

| Windows test suite | `7d802441` | 1 failure, still W-13 (`con.md`); the rest passes (541) |
| WSL test suite, sandbox required | `7d802441` | All pass (553) |
| CI | `7d802441` | Linux, macOS, lint and secrets pass; Windows red from W-13 only |
| 0.7.0 to 0.8.0 update on Windows | `7d802441` | Pass, with the archive of run 51985782313: the official 0.7.0 binary updated itself from a local server; `ot` and `opentrading` both say 0.8.0, `--self-check` passes. With a wrong checksum the update is refused and nothing changes. To repeat on the final archives |
| Windows test suite | `125a498b` | All pass (572) |
| WSL test suite, sandbox required | `125a498b` | All pass (583) |
| W-10 web search, W-13 | `125a498b` | Fixed, checked: search returns results on this PC, and the `con.md` test passes |

| Windows test suite | `b02785b6` | 1 failure (W-16), 586 pass |

| Windows test suite | `3d89b91d` | All pass (603) |
| Redesign in Windows Terminal and the old console | `3d89b91d` | Matches the boards; no boxes in the old console (W-14 fixed). Four findings: W-17 to W-20 |
| `/new`, then PageUp, Ctrl+O, Ctrl+Home (R3-1) | `3d89b91d` | Pass: no crash |
| Live turns: table answer, file written from the card, ultradesk at 168 columns | `3d89b91d` | Pass, apart from the findings |

| WSL test suite, sandbox required | `341faf9e` | All pass (617) |
| Windows test suite | `ffd15359` | All pass (606) |
| Hand list 1 and 2: sizes and characters | `ffd15359` | Pass: 70 × 24 in the old console, 168 × 40 in Windows Terminal; `Biểu tượng` to "Đầy đủ" and back repaints at once. `/desk` and an approval were seen on `3d89b91d` through a pseudo-terminal, not photographed in the old console |
| Hand list 4, 6, 8, 9, 10 | see above | Done earlier: L1-1, L1-4 (cached tokens shown by cost only), L1-5, L2-1, WSL |
| Hand list 3, 5, 7 | | To do on the final commit |

| Interface and program tests on Windows | `babd89ed` | All pass (129). Idle CPU after the first key: 3.5% of a core before, 0% now (debug build). `b9f5c248` changes only the changelog |

| Windows test suite | `bd895c6e` | All pass (608) |
| W-18, R6-1 typing over a card | `bd895c6e` | Fixed, checked live with a real `shell` request: "là gì? cho tôi xem bảng giá hôm nay lấy từ mây" and Enter typed over the card. Nothing ran, no file, nothing saved; Enter was refused with a reason; Esc declined |
| W-19 source still connecting | `bd895c6e` | Fixed, checked with a slow server: said on the start screen and in the status row. The model then said that it had no prices |
| R6-2 prices in the right column | `bd895c6e` | Checked with the real server: TTF at 960 đồng shows 0,96, HQC 1,58, HAG 13,65, FPT 47,10 with 25/12. Weekly bars show no change. One leftover, W-21 |
| W-17 wicks, W-20 label | `bd895c6e` | Fixed, photographed in Windows Terminal and the old console |

| WSL test suite, sandbox required | `bd895c6e` | All pass (620) |

| Windows test suite | `505b856c` | All pass (608). W-21 fixed: the change reads right and has a test |

| WSL test suite, sandbox required | `505b856c` | All pass (620) |
| Update with a window open (L3-2, hand list 3) | `505b856c` | Pass, with the archive of Release run 52017829504: the official 0.7.0 updated while another 0.7.0 window ran. That window went on working and closed cleanly; `ot` and `opentrading` both start 0.8.0; the `.old` files went at the next start; `--self-check` passes |
| Linux archive | `505b856c` | Starts in WSL, `--self-check` passes, needs GLIBC 2.17 at most (W-8 done) |
| GitHub | `505b856c` | CI green on all three systems. Release and Package: Linux and Windows pass; the macOS jobs never got a runner and are running again |

| Windows test suite | `ad34e2d0` | All pass (609) |
| R7-1 a rest after a sentence | `ad34e2d0` | Fixed for typing, checked live with a real `shell` request: the reviewer's sentence at 6 keys a second, one ending in "l", a sentence with a rest and then "l", a lone "a" at once. Nothing ran |
| R7-2 dragging under a panel | `ad34e2d0` | Has a test that passes here |

| Windows test suite | `2ac816f1` | All pass (609) |
| W-22 a paste over an approval | `2ac816f1` | Fixed, checked live with a real `shell` request: paste and Enter at once, after 1.1 s, and very fast typing. Nothing ran. A deliberate answer still works: a second Enter, or `y` alone and Enter |

| WSL test suite, sandbox required | `2ac816f1` | All pass (621) |
| CI, Package, Release (build only) | `2ac816f1` | Green on Linux, Windows and macOS; all nine archives built (run 52026425063) |
| Update with a window open, on the final archives | `2ac816f1` | Pass: the official 0.7.0 updated, the open window went on and closed cleanly, both names start 0.8.0, `--self-check` passes, the `.old` files went. No Visual C++ runtime needed. The Linux archive starts and needs GLIBC 2.17 |

| Windows and WSL test suites | `0d71142a` | All pass (609 and 621) |
| R8-1 | `0d71142a` | Fixed, checked live with a real `shell` request on a card that offers `A`: half a sentence, 1.1 s, "a", Enter, typed and pasted: nothing ran. A lone "a", an arrow, and an arrow after a refused Enter still answer; Esc after half a sentence declines |

| CI, Package, Release (build only) | `0d71142a` | Green on Linux, Windows and macOS; all nine archives built (run 52031786426) |
| Update with a window open, on the final archives | `0d71142a` | Pass, as before: the official 0.7.0 updated, the open window went on, both names start 0.8.0, `--self-check` passes, the `.old` files went |

| Windows and WSL test suites | `02bb1fef` | All pass (612 and 624) |
| R9-1 question cards | `02bb1fef` | Fixed, checked live with a real model asking two questions: digits a second apart, and digits with space and arrows 0.3 s apart. The model got "Dài hạn" and "Thép, Ngân hàng" both times |
| R9-2 no stays no | `02bb1fef` | Fixed, checked live: A, N, Enter, Enter refuses the command |
| Approvals again (W-18, W-22, R7-1, R8-1) | `02bb1fef` | Half a sentence or a paste, a rest, "a", Enter: nothing ran. A lone "a", and an arrow after a refused Enter, still answer. Esc on an ultradesk card starts nothing |

| CI, Package, Release (build only) | `02bb1fef` | Green on Linux, Windows and macOS; all nine archives built (run 52036421944) |
| Update with a window open, on the final archives | `02bb1fef` | Pass, as before |

| Windows and WSL test suites | `0feb0e15` | All pass (613 and 625), the new random test of the approval card among them |
| R10-1 and every earlier case, live | `0feb0e15` | Pass with a real `shell` request. Nothing ran after: A, S, Enter, Enter; A, 3, Enter, Enter; A, N, Enter, Enter; half a sentence, a rest, "a", Enter; the same with a paste. Still answered: a lone "a", an arrow after a refused Enter, two questions with digits, and with space |

| Package, Release (build only) | `0feb0e15` | Green on Linux, Windows and macOS; all nine archives built (run 52041583211) |
| CI | `0feb0e15` | The pull request's run passes on all three systems. In the push run (52041584410) the macOS job was cancelled, not failed; rerun |
| Update with a window open, on the final archives | `0feb0e15` | Pass, as before |

**Released: review round 11 is clean for `0feb0e15`.** Merged as #504 (`2ee9dedc`, the same files) and tagged on 27/12 at 10:05.

**The release was then stopped before anything was published.** GitHub's Dependabot opened an alert the moment Rust reached `main`, and it holds: W-23. The run was cancelled during the builds, the tag removed. npm and GitHub Releases still serve 0.7.0; no draft exists. `main` holds the merged 0.8.0 code, unreleased.

**`02bb1fef` was held for R10-1 (medium, safety) of review round 10.**

- **Reproduced on Windows** with a real `shell` request: "a", a second later "s" or "3" ("Không" on that card), Enter, Enter. The command ran.
- **The fix works here:** the diff in `rust-findings.md` does not apply as printed ("corrupt patch"), so I made the same change by hand; `round10.patch` on this branch applies to `02bb1fef`. With it S and "3" run nothing, N refuses, half a sentence and "a" allows nothing, question cards still take every digit. `ot-tui` tests (123) and clippy pass.

**`0d71142a` was held for R9-1 (high) and R9-2 (medium) of review round 9.**

- **R9-1 reproduced on Windows** with a real model asking two questions: "2", "1", "2" a second apart. Only the first counted, and the review said "Còn 1 câu chưa trả lời". With the reviewer's patch the answer is "Dài hạn" and "Thép, Ngân hàng".
- **My tests missed it:** since W-18 I had only tried approvals, never the other cards that share the code. Every change there has to be tried on both.
- **The reviewer's patch** (`round9.patch` here) applies to `0d71142a`; the `ot-tui` tests pass (120), and half a sentence, a rest, "a", Enter still allows nothing.

**`2ac816f1` was held for R8-1 of review round 8.**

- **Reproduced on Windows** with a real `shell` request in "Sửa có hỏi": "xem gia HPG ", a rest of 1.1 s, "a", Enter. The command ran, allowed for the whole session. The same after a paste.
- **Correction:** on `ad34e2d0` I wrote that "a sentence with a rest and then `l`" was safe. That test ran in read-only mode, whose card has neither `A` nor `L`, so it proved nothing. Tests of these keys have to use a card that offers them.
- **The reviewer's fix works here too:** with it nothing runs in either case, a lone "a" and Enter still answers, and the `ot-tui` tests pass (120). (`505b856c` was held for R7-1 and R7-2, `ad34e2d0` for W-22.)

### W-22. A question pasted over an approval, then Enter, runs the command (medium, safety)

- **Commit:** `ad34e2d0`. **Where:** `App::paste()` in `crates/ot-tui/src/input.rs`: with a card up, the text goes to the card, which drops it, and `typing` is not set.
- **Steps, seen live:** a `shell` card is up. Paste "xem them bang gia bat dong san nua", then Enter, at once or after 1.1 s. The command runs, allowed once. Text that arrives very fast counts as a paste too, so an expander or a remote session does the same.
- **Expected:** as for typing: the first Enter only says so.
- **Fix, tried here:** `paste-over-card.patch` on this branch marks a paste as typing unless the card takes text. With it the three cases hold, and the `ot-tui` tests pass (120). It has no test of its own yet: please add one with a paste, Enter at once and after a rest. Still needed before a release: a clean review round for this commit, one complete run of CI, Package and Release on all three systems, and my update test with a window open on its archives.

### W-21. A price from weekly bars carries the week's first day (low)

- **Steps:** ask for weekly bars of HPG at 168 columns. **Actual:** `HPG 18,35 21/12`. 18,35 is the close of 25/12; the bar is only dated by its Monday.
- **Suggestion:** take no price from bars longer than a day, as the change already is left out.

## Findings

> **New candidate: `0c5b0249` (first `19bd1927`), branch `feat/chat-first-tui`, pull request #511. Please review it (round 14).**
> The release of `a28c6348` was stopped before anything was published: the owner found the interface boring, chose a new
> chat-first design on 27/12, and asked me to build it. This time the laptop session wrote the code, so it needs your
> eyes more than before. Only `crates/ot-tui`, its tests and the docs changed (D-19). Nothing is to be merged into the
> migration branch, which is gone.
>
> The owner plans the release for 23:45 on 27/12 (Vietnam time), after one more check of past problems against the Rust
> version by another session. Nothing is tagged before that.
>
> Found by the session that checks old problems, on `19bd1927`, and fixed in `0c5b0249` with its steps as tests: a waiting
> message was lost when ctrl+c or a command emptied the box during the edit (high), and ctrl+g could not start
> `code.cmd` on Windows (medium, worked in 0.7.0).
>
> Where a mistake would hurt most:
> - `input.rs`, `turn.rs`, `run.rs`: a waiting message that is edited in its place (`amended`), when the turn ends, stops
>   or fails meanwhile.
> - `view.rs`, `dialogs/mod.rs`: cards and trays at every window size; an approval card must always show what it asks.
> - `chat/mod.rs`: rows after the last entry (waiting messages), the pinned question over the first two rows, clicks and
>   marked text near both.
> - The rules of the approval card were not touched; `any_keys_keep_the_rules` and the others pass unchanged.

> **Release candidate: `a28c6348`. Every check of mine has passed.** Review round 13 is clean for it. Missing: only the macOS jobs of its CI, Package and Release runs. R13-1 to R13-3 (low) wait for a later version.

### Checked on `a28c6348` (W-25, W-26 fixed)

| Check | Result |
| --- | --- |
| Windows suite | 620 pass |
| WSL suite, sandbox required | 633 pass |
| Archives of the Release run 52058456264, helper alone on all 17 hostile files, Windows x64 and Linux x64 | Text or an error each time. `bomb.pdf`: ends after 1.4 s at 1,050 MB on Windows, 1.3 s at 736 MB on Linux. `tables.docx`: refused after 0.1 s |
| Windows archive with a real model | `bomb.pdf` and `tables.docx`: the model says why it cannot read them. A HOSE notice: read. Exit 0, no process left |
| Update from the official 0.7.0 with a window open | Pass; self-check, now with "documents", is all ok |
| `osv.py` | No known vulnerability; four unmaintained crates |

### W-25. Reading a document has no memory limit on Windows and macOS (medium, before the release)

- **Commit:** `03605325`. Only Linux has a limit (4 GB of address space). `hostile-files/bomb.pdf`, 765 KB, took 2.5 GB in 3 seconds in the release build on Windows, where I cut it. Nothing else would stop it before the 60 seconds are over. A page the model opens can serve such a file.
- **Fix, tried:** `helper-memory.patch` on this branch: the small `cap` crate as the global allocator, no limit in the app, 1 GB in the helper. With it `bomb.pdf` ends by itself after 1.6 s and the model is told the file could not be read. The most any other file here needed was 554 MB (`cells.xlsx`); real PDFs of 5 to 7 MB needed 47 MB.
- **Test:** `bomb.pdf` through the helper: an error, on all three systems. `helper_mem.py` prints time and peak memory per file on Windows.

### W-26. Nested tables in a Word file are read over and over (low)

- `tables.docx`, 1 KB, 8,000 tables inside each other: more than 20 s at full speed, cut there; the app itself gives up after 60 s. `table()` takes all rows below it, each row all cells below it, each cell all paragraphs below it.
- It is stopped by the limit and by Esc, so it does not block. A simple cure: refuse a file whose tables nest deeper than, say, 50.

### Checked on `03605325` (W-23, W-24)

- Windows: 619 tests pass. Release build: every file of `hostile-files/` and the reviewer's nested `w:r` ends in text or an error, except W-25 and W-26 above.
- Real model: `form.pdf`, `runs.docx`, `bomb.pdf` (with the patch) and a HOSE notice: a proper answer each time, exit 0.
- Esc while `tables.docx` is being read: "Đã dừng." at once, the helper process is gone, the app goes on.
- `osv.py`: no known vulnerability left, four unmaintained crates.

### W-23. A small PDF or Word file kills the app (high, blocks the release)

- **Commit:** `0feb0e15`, seen with the release archive. **Steps:** `opentrading -p "Dùng read_file đọc deep10400.pdf …"`. **Actual:** `thread 'tokio-rt-worker' has overflowed its stack`, the process ends at once, the turn is lost. A stack overflow cannot be caught. `web_fetch` hands any PDF from the web to the same reader, so a page the model opens can do it. 0.7.0 used another PDF reader.
- **PDF** (`pdf-extract` 0.9.0 with `lopdf` 0.36, GHSA-6fj4-rcr3-r7rr). `pdf-extract` 0.12.1 uses the repaired `lopdf` 0.42, as Dependabot proposes in #505. **That is not enough:** `form.pdf`, 733 bytes, a form that draws itself, still overflows it.
- **Office:** `deep.docx`, 30,000 nested `w:sdt`, overflows `read_file` too. `deep.xlsx` took 16 s in a debug build. An oversized part and entity tricks are refused properly.

| File (in `hostile-files/`) | PDF reader now | With 0.12.1 |
| --- | --- | --- |
| `deep10400.pdf`, `dict.pdf` | crash | read |
| `content.pdf` | crash | panic, caught |
| `form.pdf` | crash | **crash** |
| `loop.pdf`, `deeppages.pdf`, `fine.pdf` | read | read |

- **Suggestion:** read PDF and Office files in a child process: this same program with a hidden flag, the file on stdin, text on stdout, a time limit, a limit on the output, killed when the turn stops. A crash, a hang or a panic there becomes "Could not read the file". Take `pdf-extract` 0.12.1 as well. A HOSE notice (2 pages, 1,568 characters) reads the same in both versions.
- **Tests:** every file in `hostile-files/` through `read_file`, and the PDFs through `web_fetch`: an answer or an error, never the end of the process.

### W-24. Nobody checked the dependencies for known flaws (medium, process)

- `osv.py` on this branch asks osv.dev about every crate in `Cargo.lock`. On `0feb0e15`: the `lopdf` one above, and RUSTSEC-2026-0459 in the bundled SQLite (`libsqlite3-sys` 0.35, fixed in 0.39 with `rusqlite` 0.41). The SQLite one needs a crafted database and `-wal` file; the app opens only its own `memory.db`, so it does not block. Take it when convenient. Four others are only "unmaintained".
- **Suggestion:** a CI step (`cargo deny check advisories` or `cargo audit`) that fails on vulnerabilities and only lists unmaintained crates.

### W-18. A letter typed for the prompt answers an approval, even with "always" (high, safety)

- **Commit:** `3d89b91d`. **Where:** `crates/ot-tui/src/dialogs/approval.rs`, `key()`: after `LETTER_GRACE` (0.8 s) every letter acts at once.
- **Steps, seen live:** an ultradesk agent asked to read `uptrend.vn` and the card stood there. I typed the next question, "Room ngoại là gì? …". The card went away at the first letter that is one of its keys (`n`), and the rest was lost.
- **By reading:** a sentence that starts with "là", "lấy" or "lợi nhuận" would press `L`, "Luôn cho phép", and save a permanent permission. `A` allows the whole session. Digits are already refused on a card that comes from a subagent (`!sudden`); letters are not.
- **The design is at fault here (mine, part B), not the build.** Changed rule, stricter after R6-1: every letter and digit only moves the choice, `N` and `S` too; Enter confirms and Esc refuses. Enter does nothing within 0.8 s of the last typed key, so a typed sentence ending in Enter cannot confirm either. The card says `enter xác nhận` as now.
- **Test:** type "là gì?" and Enter over a subagent's card: nothing is allowed and nothing is saved.

### W-19. Nothing says that the data source is still connecting (medium)

- **Steps, seen live:** ask for FPT's last close while the MCP server is waking up (the free host needs about 30 s), or with a server that answers late. **Actual:** neither the start screen nor the status row mentions it. The model searches for tools again and again, then turns to web pages; an ultradesk agent reported "no FPT data was retrieved". With the server awake the same question is answered from it.
- **Also mine:** the boards dropped the old `MCP 1/1` mark. **Add:** while a server connects, `Đang nối nguồn dữ liệu…` in quiet text, on the start screen where the "Chưa có nguồn dữ liệu" line goes and on the right of the status row. When it fails, the same places in yellow with `/mcp`. Nothing when all is well.
- **To consider:** let the first turn wait a few seconds for a server that is connecting, as `-p` does, if 0.7.0 did so.

### W-17. Candles lose their wicks (medium: the chart misleads)

- **Steps:** the FPT chart of 30 sessions at 120 columns. **Actual:** the candle of 23/11, which made the low of 43,06, has no lower wick, and "đáy 43,06" reads as if it belonged to another candle. Other wicks are short or float away from the body.
- **Cause:** at 3 cells a candle the body is 2 wide, and for even widths `candles()` draws no half-cell wicks.
- **Fix, tried here:** `chart-wicks.patch` on this branch uses widths of 1 or 3 only. Photographed: the low has its wick and the label stands beside it.
- **Small, same chart:** the mark says `47,1` where the title says `47,10`.

### W-20. "↓ Về cuối" covers part of the text (medium)

- **Where:** `draw_chat()` in `view.rs`: it lies on the last row of the conversation. At 120 columns it hid "hìn đ (25/12), tức −3," in "47,1 nghìn đ (25/12), tức −3,82%".
- **Suggestion:** put it on the empty row between the conversation and the prompt, or at the right end of the status row.

### W-16. A new test cannot pass on Windows (blocks CI)

- **Commit:** `b02785b6`. **Where:** `an_unreadable_source_holds_the_turn` in `crates/opentrading/tests/print.rs:347`. Fails every time.
- **Actual:** when `INVESTOR.md` is a folder, the app says `không có quyền đọc file`; the test wants `đường dẫn là thư mục, không phải file`. Windows answers "access denied" when a folder is opened as a file. The turn is held, as it should be; only the reason is wrong.
- **Suggestion:** when reading fails, check whether the path is a folder before naming the reason, so Windows users get the right one too.

### W-15. The Package workflow failed on Windows. Already fixed in `125a498b`; its run 51987725072 is still going

- **Commit:** `7d802441`, run 51985783396, job `install (windows-latest)`, step "ot update to a newer build": `failed to remove file target\debug\xtask.exe: Access is denied`.
- **Cause:** `cargo xtask serve` from the earlier step still runs in the background. `OPENTRADING_BUILD_VERSION=9.9.9 cargo xtask build` changes `ot-base`, so cargo rebuilds `xtask` itself, and Windows cannot replace a running program. The updater is not at fault: it passed here with the real archive.
- **Suggestion:** serve from a copy (`cp target/debug/xtask* "$RUNNER_TEMP/"`, then run that), or stop the server before the second build. The second `serve` has the same problem for any later build.
- The two macOS jobs of that run never got a runner.

### W-14. Boxes with a question mark in the old Windows console (medium)

- See part A of `terminal-design.md` on this branch, which also has the fix. Windows Terminal is not affected.

### W-13. An interface test cannot pass on Windows (blocks CI)

- **Commit:** `9bda1e59`. **Where:** `a_subagent_asks_through_the_main_window` in `crates/ot-tui/src/tests/turns.rs`. Fails every time here and in CI on Windows.
- **Cause, confirmed:** the subagent writes `con.md`, and `CON` is a DOS device name. The app refuses it ("unusual path form: a DOS device name") without asking, as it should. The app is right, the test is not.
- **Fix, tested:** another name, such as `phu.md`. With it the test passes here.

### W-10. Free web search fails every time (high, regression). Fixed in `125a498b`

- **Commit:** `83dca2a2` (the code is older). **Where:** `builder()` in `crates/ot-core/src/tools/web/net.rs`.
- **Steps:** without a search key, ask for one `web_search`. Rust and 0.7.0 were run side by side, twice each. **0.7.0:** 8 results both times. **Rust:** `DuckDuckGo returned no readable results (it may be blocked)` both times.
- **Cause, measured:** DuckDuckGo answers this client with its challenge page (202) over HTTP/2, 3 times of 3, and with results over HTTP/1.1, 3 times of 3. An `Accept` header makes no difference. 0.7.0 uses HTTP/1.1.
- **Fix, tested:** `web-http1.patch` on this branch adds `.http1_only()` to that builder. With it the same question returns 8 results. It also gives `web_fetch` 0.7.0's protocol.

### W-11. `--self-check` is still missing (release)

- `opentrading --self-check` prints "Bản Rust chưa có phần này". The release workflow runs it on macOS.

### W-12. Small ones in the interface

- In a debug build the skill folder is told to the model as `\\?\D:\…`, a form the app itself refuses to read without asking (`bundle.rs`, `canonicalize`). `dunce::canonicalize`, used elsewhere, avoids it. Release builds are not affected, by reading.
- The ultradesk card says `0 request · ↑0 ↓0 token` until the first agent ends, although agents have already made requests. I did not check 0.7.0 here.

### W-9 (same as R2-6). CI on Ubuntu is red from a race in a test server (medium: makes CI unreliable)

- **Commit:** `9921417d`, run 51975845375: macOS, Windows and lint pass; Ubuntu fails in `answers_in_every_format` for `perplexity`, "kết nối bị ngắt giữa chừng", then connection refused.
- **Where:** `serve()` in `crates/opentrading/tests/print.rs`. **Cause, by reading (not reproduced here):** it calls `read` once, answers and closes. When the request arrives in two parts, closing with unread bytes resets the connection. The listener is gone by then, so the retry is refused.
- **Suggestion:** read up to the end of `content-length` before answering, as `ot-golden/src/mock.rs` already does, or use that mock here.

### W-7. The Windows binary needs the Visual C++ runtime (high, blocks the release)

- **Commit:** `9921417d`. **Steps:** `dumpbin /dependents opentrading.exe`. **Actual:** it needs `VCRUNTIME140.dll`, which a clean Windows does not have, so the app would not start there. CI runners and developer PCs have it, so no test would notice.
- **Checked on `83dca2a2`:** with `RUSTFLAGS="-C target-feature=+crt-static"` the release build no longer lists `VCRUNTIME140.dll` or `api-ms-win-crt`, and it starts.
- **Suggestion:** build the Windows targets with `-C target-feature=+crt-static` (a target section in `.cargo/config.toml`, so the bundled SQLite follows it), and let the release job fail when `dumpbin /dependents` still lists `VCRUNTIME` or `api-ms-win-crt`.

### W-8. A Linux binary built on a new Ubuntu does not run on older systems (high, blocks the release)

- **Steps:** build in WSL (Ubuntu 26.04), then `objdump -T` on the binary. **Actual:** it needs `GLIBC_2.39`. `ubuntu-latest` sets a similar floor: Debian 12 and Ubuntu 22.04 would be left out.
- **Suggestion:** static musl targets, or `cargo-zigbuild` with an old glibc such as 2.17, plus a run of the release binary in an old container (`debian:11`). Asset names stay `linux-x64` and so on.

### W-6. Subagents without a saved default model name the wrong cause (low)

- **Commit:** `9921417d`. **Steps:** a data folder with no `config.json`, the key in `OPENROUTER_API_KEY`, then `-p "Dùng 1 subagent …" --model openrouter/…`.
- **Actual:** the main turn works and the subagent fails with `Chưa kết nối provider. Gõ /connect để nhập API key.` **0.7.0:** also fails, but says `Chưa chọn model. Gõ /model.`, which is the real reason.
- That subagents ignore `--model` is 0.7.0's behaviour too, so it is not a regression.

### W-5. A link with brackets is only half escaped (low)

- **Commit:** `9921417d`. **Where:** `crates/ot-core/src/tools/web/markdown.rs`.
- **Steps:** convert `<a href="https://a.vn/a(b)_c">x</a>`. **Actual:** `https://a.vn/a(b%29_c`: the open bracket stays, so the markdown link has unbalanced brackets. **Expected:** both or neither (0.7.0: `a\(b\)_c`).

### W-1. A golden test depends on the clock (fixed in `9921417d`)

- **Commit:** `8fb632cd`. **Where:** `crates/ot-core/src/notices.rs`, `notices::tests::as_before`; `tests/golden/calls/core__subagents__notification.json`.
- **Steps:** `cargo test -p ot-core --lib notices`. Fails on Windows and in WSL.
- **Expected:** pass. **Actual:** 1 of 4 recorded calls differs: want `1798285125s`, got `0s`.
- **Cause:** that recorded view has no `endedAt`, and the recording shows the wall clock of the day it was made. The product always sets `ended_at` before a notice, so only the fixture looks wrong.
- **Suggestion:** give that one case a fixed `endedAt` in the fixture, with a line on why it was changed by hand. Do not loosen the comparison for the other cases.

### W-2. A region refusal is reported as a bad API key (medium for the user, also in 0.7.0)

**Correction:** I first wrote that Claude, GPT and Gemini cannot be tested from this machine. That was wrong: it depends on the route.

- Over IPv6 this connection reaches OpenRouter through Cloudflare Hong Kong, and all three vendors answer 403 `This model is not available in your region.` Over IPv4 it goes through Singapore and all three work. OpenRouter sees Vietnam (`loc=VN`) both times.
- Windows tries IPv6 first, so on this PC both 0.7.0 and the Rust build fail with these vendors at the moment. WSL here has only IPv4, and there the Rust build works. Not a regression.
- **Actual:** both versions say `API key không hợp lệ hoặc không có quyền (403). Gõ /connect để nhập lại.` **Expected:** say that the model is refused for this region or route, and that the key is fine.
- **Owner's decision (26/12): 0.8.0 must solve this.** It is now part of the release, both parts below.
  1. **Try IPv4 first for model requests,** with IPv6 as the fallback. `ipv4-first.patch` on this branch does it, against `9921417d`: a DNS resolver on the shared client in `crates/ot-llm/src/client.rs`, plus a unit test for the order. Checked here: clippy and the `ot-llm` tests pass. On Windows, with IPv6 still going through Hong Kong, Claude Haiku 5.5, Gemini 3.5 Flash Lite, GPT 5.4 Nano and DeepSeek all answer; the first three were refused before the patch. An IPv6-only network was not tested.
  2. **Fix the message:** when a 403 body mentions the region, say that the model is refused for this region or route and that the key is fine.
- Both differ from 0.7.0 on purpose: log them in the decision list and the 0.8.0 changelog.

### W-3. Deny rules can be walked around by another name for the same file (already in 0.7.0)

- A rule on `C:\…\Bí Mật*` does not stop `read_file` through a junction to that folder, or through its 8.3 short name (`BMTDIT~1`). Both returned the content.
- By reading, 0.7.0's `Workspace.resolve` works on the text only too. Not a regression, so not a reason to hold the release. A real fix would also match the rule against the resolved path.

### W-4. Small ones

- `session_file` in the `-p` JSON mixes separators on Windows: `…\sessions\2026/12/….jsonl`; 0.7.0 printed `\` throughout. The index and session files themselves match.
- Two warnings appear only on Windows, where CI does not run clippy: unused `serde_json::json` in `tools/shell/mod.rs:516`, needless `mut` in `memory/notebook/export.rs:176`.
- A save killed between write and rename leaves `mcp-auth.json.<pid>.<id>.tmp` behind, which holds the secrets. I did not check whether 0.7.0 does this too.

## How each was checked

- **Lock:** two Rust and two 0.7.0 loops saved 110 secrets in one home at once: none failed, none lost. 72 saves (60 Rust, 12 0.7.0) killed at random moments: the lock was left behind 4 times, nothing was lost and later saves worked. A lock of a dead process is taken over at once by both versions. A lock of a live process is respected by both, with an error after 10 s.
- **Commands (Windows PowerShell 5.1):** Vietnamese and emoji intact from PowerShell, cmd, Python and Node. `Get-Content` without `-Encoding` garbles UTF-8 files, as that shell does by default. Nested children ended after a timeout and after a cancelled call, `Start-Process` children after a timeout. Deny rules held for `/`, other letter case, `..`, `\\?\`, `\\localhost\C$`, a trailing dot and `::$DATA`.
- **Models, each reading a file and most also computing with the shell:** DeepSeek V4.1 Flash 1214, Qwen 3.7 Flash, GLM 5.3 Flash, Kimi K3.2 Flash, MiniMax M3.1 Flash, Mistral 5 Flash. All called the tools without `tool_choice` and answered correctly. 0.7.0 gave the same figure for the first two.

- **Pages:** three CafeF/Vietstock data pages, one Vietstock company page and three articles, in both versions: no word or figure lost. These sites load most tables by script, so I also converted 11 made-up tables. Row headers, two-row headers, row and column spans, nested tables and captions keep their labels, better than 0.7.0 on two-row headers and spans.

## What 0.7.0 needs from the 0.8.0 release

Read from 0.7.0's `src/core/update.ts`, `install.ps1`, `scripts/npm*` and the published 0.7.0 release. Users' `ot update` runs this code, so 0.8.0 has to fit it:

- **Archives,** all nine under the same names: `opentrading-{windows,darwin}-{x64,x64-baseline,arm64}.zip` and `opentrading-linux-{x64,x64-baseline,arm64}.tar.gz`. The plain and baseline ones may hold the same Rust binary, but both must exist. The Windows updater unpacks with the system `tar.exe`: use plain deflate.
- **Inside:** `opentrading.exe` or `opentrading` at the root of the archive, not in a folder.
- **`SHA256SUMS`:** lines of `<hex>  <archive name>`.
- **`--version`:** exit 0, and the first line contains `0.8.0`. The updater runs it from a temporary folder inside the install folder, before the swap.
- **Release:** tag `v0.8.0`, published as latest only after npm serves the version (the current draft, npm, publish order).
- **npm:** `@findahuman/opentrading` plus the nine `opentrading-<target>` packages, with the same `bin/opentrading.cjs` launcher. Trusted publishing is tied to the repository and to the workflow file name `release.yml`: do not rename or split that file.
- `release.yml` on the branch still calls the deleted Bun scripts (`build.ts`, `package.ts`, `checksums.ts`, `npm.ts`), so a tag would fail today. `verify-release.yml` and `docs/release.md` need the same pass.
- Useful for my test: `OPENTRADING_RELEASE_BASE` points 0.7.0's updater at a local server. Once archives can be built, I will update a real 0.7.0 install to 0.8.0 that way, before any tag.

## Reference for the terminal UI: Codex CLI

The user suggests using the Codex CLI source for ideas: `github.com/openai/codex`, tag `rust-v0.180.0`, folder `codex-rs/tui/src`. It is Apache-2.0. Copied code needs its notice kept in `NOTICE` / `THIRD_PARTY_NOTICES.md`; ideas do not. The look must stay our own (decision 0007). It uses ratatui 0.30.2, crossterm 0.29, vt100 0.16 and insta. By reading, not by running it:

| Need | File |
| --- | --- |
| Tests on an emulated terminal, not only on a buffer | `test_backend.rs` (`CrosstermBackend` over `vt100::Parser`) |
| Markdown tables while they stream, without redrawing stale rows | `streaming/table_holdback.rs`, `table_detect.rs` |
| Windows console input mode, saved and restored | `tui/windows_console.rs` |
| Shift+Enter in Windows Terminal arriving as separate keys (`ESC[13;2u`) | `tui/windows_key_sequence.rs` |
| Image paste, with a WSL fallback | `clipboard_paste.rs` |
| Dark or light background, colour blending and distance | `terminal_palette.rs`, `color.rs` |
| Frame limits and redraw requests | `tui/frame_rate_limiter.rs`, `tui/frame_requester.rs` |

- `insert_history.rs` and `transcript_reflow.rs` serve Codex's inline mode, which writes to the terminal's own scrollback. Our UI is full screen with its own scroll, so skip them.
- Codex patches crossterm with a fork (`Cargo.toml`, `[patch.crates-io]`). Stay on the released crate unless a real problem shows up.
- On Windows, crossterm reports key release events too: act only on press and repeat, or every key counts twice.

## Spending (OpenRouter, limit $15)

$0.26, read from the key itself on 27/12 at 05:26.

## 27/12, 15:30: `a710dd70` on `feat/chat-first-tui` (PR #511)

Please review round 14 at `a710dd70`, against `a28c6348` (the last clean one). Since `0c5b0249`:

- The conversation is as wide as the window but for 16 cells each side; a table that needs more takes the margins (`Row::shift`, drawn in `Chat::draw`; mouse marking follows). `fit()` in `ui/markdown.rs` is new.
- Lines beside the chat always move while the window is seen. MCP and tokens in the status row, cache bar in `/context`, reasoning in full by default, Windows Terminal recognised after a double click (`ot-base/src/console.rs`).
- Older flaws, decision D-20: foreign reasoning after a switch of model, effort from the catalog on direct providers, exponents in the operand note, unconfirmed holidays outside the sourced range, Esc while compacting gives the message back, `/help` line, `docs/STATUS.md`.

Checked: Windows 635 pass; live in Windows Terminal at 156 columns with a 9-column table; six switches Gemini/Claude/GPT over OpenRouter, none refused. Not tested: direct keys of Google, OpenAI and Anthropic (none available).

0.8.0 is planned for 23:45 Vietnam time today, not earlier.

### 27/12, 15:50: `a710dd70`, every check but the review is done

CI green on Windows, Linux and macOS (52079158369), release builds green on all three (52079156196, no publish). On those archives: 0.7.0 updates to 0.8.0 with a window open, the old window goes on, self-check ok on Windows and Linux; 17 hostile files as before, nothing left running. Windows 636, WSL 647 tests pass. **Missing: review round 14.**

### 27/12: round 14 answered in `a7165794`

R14-1 (figures beside the small chart whole or left out, also in narrow windows; test over widths 20 to 200), R14-3 (3 rows at most) and R14-4 are fixed, each with a test. R14-2 was fixed in `0c5b0249`. Please read this commit in round 15 instead of `a710dd70`. Thank you: R14-1 was a real one.

### 27/12: R15-1 fixed in `266e8e6f`

Only your fix and its test, nothing else. Windows: 638 tests pass. Please give it the short look.

Linux, `266e8e6f`: 649 of 650 at the first run. `screens::nothing_moves_when_told_so` compared two screens while another test had switched the glyph set, which the whole test process shares (same dots, other characters). Not in the app: it has one window. For after 0.8.0: give that test the lock, or the glyphs a home in `App`. Live: `openrouter/auto` and Gemini 3.8 Flash make two tool calls in a row without a refusal.

`266e8e6f`, 16:50: CI (52086273693) and release builds (52086266826) green on all three systems; update from 0.7.0, self-checks and hostile files pass on those archives. Only your short look at `266e8e6f` is missing.

### 27/12, 18:00: one commit on top of `266e8e6f`: `9fd2e5f0`. Please review it (round 17)

Finn asked for a try with four models at once (GPT-6 Luna, Claude Haiku 5.5, Gemini Helium, DeepSeek V4.1 Flash 1214). It found one flaw, also in 0.7.0: a remote MCP server that does not answer when the app starts stays away for the whole session, as nothing can call it without its tools. D-21.

- `ot-core/src/mcp/connect.rs`: `later()` connects again after 5, 10, 20, 30, 60 s while the failure may pass; not after a wrong key, address or config, nor beside the reconnect loop, nor once something newer took over (`generation`).
- `ot-mcp/src/errors.rs`: `is_guard()`, a 403 page "Just a moment…" is no missing sign-in.
- `ot-tui/src/app.rs`: `away`, so the user is told once. `work.rs`, `steps.rs`: "Đang chờ 3 subagent". README and its pictures.

Windows 639 pass; live through a gate that shows the page for 15 s: back by itself. **`266e8e6f` stays the fallback for 23:45 if this one is not clean by then.**

### 27/12, 18:45: `83299cbd` on top of `9fd2e5f0`. Please review both in round 17

A second, independent cloud review of PR #511 found 3 conditional and 7 minor things, no crash. All ten are fixed in `83299cbd` (its message lists them), most with a test. Windows: 642 pass. The flaky test of round 16's Linux run is gone too: tests no longer share the character set. `266e8e6f` stays the fallback for 23:45.

`480826df`: only a test of `external.rs` on top (its files need the execute bit on Unix). Please read that commit as the candidate.

Round 17 read, thank you. R17-1 to R17-3 wait for the version after 0.8.0. `9fd2e5f0`: update test and self-checks pass on its archives, so it is the new fallback. Please look at `480826df`.

### 27/12, 19:20: `2c73bdc6` is the final candidate

Round 18 read, thank you. On top of `480826df` there is one sentence only, which Finn asked for: "Nhấn enter lần nữa để xác nhận." instead of the longer one, and its test. Finn decided that it does not hold the release. If you have a minute, a glance at it is welcome.

## 27/12, 22:15: 0.8.0 is released

main `b78d2269` (same tree as `2c73bdc6`), npm and GitHub serve 0.8.0. Thank you for nineteen rounds.

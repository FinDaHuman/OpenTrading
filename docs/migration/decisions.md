# Decisions made during the Rust migration

Finn asked for every decision made without them to be listed: what was chosen, why, what else was possible, and how to undo it. Newest first.

## Phase 8: shipping

### D-19. The interface puts the conversation first

- **Chosen:** The design Finn approved on 27/12/2026 ("go with this design, full implement it"), before 0.8.0 was published. The conversation has the window; work in progress is a line at its end, or a list above the input box when there is more than one kind; menus are one tray from edge to edge; cards that wait stand at the input box. It replaces the look of D-16. The rules for answering a card did not change.
- **Why:** Finn found the look of D-16 boring, and two richer ones childish or like a trading terminal: this is a harness that knows finance, and nothing may take over the conversation.
- **Went:** The column of windows from 150 columns, with prices: it is what made the app look like a trading terminal. Sources are on the line of the steps instead.
- **After trying it (27/12):** Finn wanted the lines to keep moving, the state of the data sources and the token count back in the status row, the cache's bar back in `/context`, and the reasoning shown in full by default.
- **Not built:** A suggested next question in the empty box. It would cost a request after every answer.
- **To undo:** The merge commit of this change; the start is `view.rs` in `crates/ot-tui`.

### D-20. Old flaws fixed before 0.8.0, where the answer differs from 0.7.0

A check of past problems found five that 0.7.0 had too. Finn wanted all of them fixed before the release.

- **Reasoning after a switch of model:** `reasoning_details` that name another vendor are not sent (`wire/chat.rs`), and only Claude's signatures are copied for the Messages API (`native_deferral.rs`). Details without a vendor, or "unknown", still go. No provider refused the old way in a test with OpenRouter on 27/12, but nothing promises that.
- **Effort with a provider's own key:** The levels a model lists in the models.dev catalog come before our patterns by name (`effort.rs`). Claude models with an on/off switch still stop at `high`: thinking is off there, and above it they refuse.
- **Operand note:** Exponents of up to three digits are not checked. One recorded call of 0.7.0 differs on purpose (`1.08^3`); the test names it. A wrong exponent (10^8 for 10^9) is therefore not noticed.
- **Holidays:** Outside `holidayRange` of `market/calendar.json` a weekday reads "may be closed, holidays not confirmed". No official HOSE or HNX notice for 2027 was found on 27/12/2026, so no 2027 date was added. **To do** when it is out: the dates, their links and the range.
- **`/help`:** "không phải tư vấn đầu tư" went, as OpenTrading does give recommendations since 0.5.1; the line now says what the README says.

### D-21. A remote server that is away at the start is tried again

- **Chosen:** After a failure that may pass (no answer in time, network, 408, 429, 5xx, or a guard's "Just a moment…" page) it is connected again after 5, 10, 20, 30 and then every 60 seconds. The user is told once. A wrong address, key or config is not tried again.
- **Why:** Found on 27/12 with four windows opened at once: Cloudflare in front of the free host answered 403 with a page, and none of them had market data for the rest of the session. 0.7.0 did the same: only a call wakes a server, and without its tools there is no call.
- **To undo:** `McpManager::later` in `crates/ot-core/src/mcp/connect.rs`.

### D-17. Documents are read in a process of their own (W-23)

- **Chosen:** PDF, Excel and Word files, from the disk, from the web and attached with @, are read by this same program started with a flag nobody types. It gets the file, answers with text, and is ended after 60 seconds, at 64 MB of text, or when the turn stops. It has at most 1 GB of memory on every system (W-25), by the small `cap` crate as the allocator, which only counts in the app itself. It is not given the environment, so no keys.
- **Why:** A PDF of 733 bytes or a deeply nested Word file overflows the reader's stack, and that ends a process at once. Nothing can catch it. `pdf-extract` 0.12.1, taken too, fixes most such files but not all.
- **Alternative:** Limits in front of each library. Each new trick would need a new limit.
- **Also:** A Word file with more than 50 tables inside each other is refused (W-26). An Excel sheet that would fill more than 20 million cells is refused. SQLite went to the fixed version with one line (RUSTSEC-2026-0459).
- **To undo:** `crates/ot-core/src/fs/documents.rs`.

### D-18. Known flaws in dependencies fail CI (W-24)

- **Chosen:** `cargo audit` in `ci.yml`. A vulnerability fails the job, an unmaintained crate is only listed (four are now: bincode, ttf-parser, unsafe-libyaml, yaml-rust).

### D-16. The first redesign, as approved (its look replaced by D-19)

- **Chosen:** The design Finn picked on 27/12/2026 ("just use that old design"), built whole for 0.8.0: flat fills instead of frames, steps folded into one line, colour kept for the market, a start screen with the last sessions, grouped settings, a right column from 150 columns. It replaces D-8 to D-10. The second, richer design was not built: Finn found it bloated.
- **Details I decided while building:**
  - No letter or number answers an approval: one pressed by itself moves the choice, a second one shows that you are typing and takes that back, and the first enter after typing only says so. In 0.7.0 the numbers answered at once. My first version let the letters act, and a reviewer allowed a command for a whole session by typing the next question. Nothing can be approved while a window is too low to show the content.
  - Every character is mapped one cell for one cell at the terminal, so ASCII shows `v` and `x` for done and failed instead of `ok` and `loi`. Every test that draws a screen also checks that the old Windows console has each character.
  - `ui.toolCalls` keeps its key. `grouped`, and no setting, fold; `list` is one row per step; `full` adds results. Someone who had chosen `full` in 0.7.0 keeps seeing everything.
  - An example question is put into the prompt, not sent: sending costs a request.
  - The right column shows a price only when its unit and day are known and it is at most 14 days old, and a change only between daily bars. The newest day wins over the one fetched last. Better no price than a wrong one.
  - A tool counts as "Lấy dữ liệu" only when its server says that it reads. Others are called "Chạy … · server" and stay in view.
  - While a data source connects, the start screen and the row under the prompt say so. The first question does not wait for it, as in 0.7.0.
- **To undo:** `crates/ot-tui/src`, commit `4119cf5`.

### D-15. Dropped, because nothing used them

- `finance-policy` and `financial-source` (reached only from tests), `HookBus` (nothing registered a hook), plain-text drawings of charts, notification priorities "low" and "medium".
- The `opentrading` command that ran the source (`bun run install:global`): `cargo install --path crates/opentrading` does it.
- One-off scripts: failure-sweep, stop-gate-replay, tool-failure-replay, fetch-smoke, web-live, demo-chart, demo-colored-chart, skills-visualization, desk-demo-frames, skill-scan, session-files. They stay in the history of `main`.

### D-14. The two x64 builds are the same code

- **Chosen:** All nine archives keep their names, as 0.7.0 looks for them, but `x64` and `x64-baseline` both run on any x64 processor.
- **Why:** The split was Bun's. Nothing here gains from AVX2 enough to risk a build that does not start.

### D-13. Web tools speak HTTP/1.1

- **Why:** DuckDuckGo answers the free search with a challenge over HTTP/2 from this client. Found by the Windows laptop (W-10).
- **To undo:** `http1_only` in `crates/ot-core/src/tools/web`.

### D-12. The evals

- Their figures equal those of 0.7.0 on the same traces. New: each question set runs with one runtime, unknown flags are refused, and events of the MCP circuit breaker are no longer written into a trace.

### D-11. A model that calls tools after tools were switched off

- **Chosen:** The call never runs. Text written beside it is kept as the answer; without any, the turn fails and says why.

## Review rounds 3 and 4, and the Windows checks W-10 to W-16

| Finding | Result |
| --- | --- |
| R3-1 crash after /new, R3-2 crash at a cut "(" | Fixed, with tests |
| R3-3 a link could send codes to the terminal | Fixed twice: such a link is not made, and no control character is ever drawn |
| R3-4 SIGINT | Fixed: ends as Ctrl+C does |
| R3-5 a low window hid part of a command | Fixed by the new approval card |
| R3-6 the field "Ngành", R3-7 unclosed scripts | Fixed |
| R3-8, W-15 Package on Windows | Fixed |
| R4-1 a call after tools were switched off | See D-11 |
| R4-2 the daily cap, R4-3 keys left behind on Ctrl+C, R4-4 the shell in a trace, R4-5 smaller ones, R4-6 made-up keys | Fixed |
| W-10 web search | See D-13 |
| W-11 `--self-check` | Done |
| W-12, W-13, W-16 | Fixed |
| W-14 boxes in the old console | Fixed: safe characters, `ui.glyphs` |

### Review round 5 (`f042ccb`)

| Finding | Result |
| --- | --- |
| R3-5 still open there | Fixed by the approval card of `4119cf5`: all of the content by pgdn, "còn N dòng", and no yes while none of it shows |
| R5-1 a deep page without `</head>` | Fixed, with a test |
| R5-2 the full path in a trace | Fixed: the file's name |
| R2-7 two untested rules | Tested: a desk agent stays read-only after a restart; a yes without an opt-in is never remembered |
| macOS jobs that never started | They ran and passed for `3d89b91` |

### Review round 6 (`ffd1535`) and W-17 to W-20

| Finding | Result |
| --- | --- |
| R6-1, W-18 typing answers an approval | Fixed for every card, see D-16. The sentences of both notes are tests |
| R6-2 wrong or old prices in the right column | Fixed, see D-16 |
| R6-3 a tool that writes called "Lấy dữ liệu" | Fixed |
| R6-4 "0 dòng mới" on a command | Fixed |
| R6-5 a test without a terminal | Fixed: the size falls back to 80 × 24, in the app too |
| W-17 candles without wicks | Fixed with the patch of the laptop's notes |
| W-19 nothing about a source that connects | Fixed |
| W-20 "↓ Về cuối" over the text | Fixed: it stands on the empty row below |
| W-21 a weekly bar's price dated by its Monday | Fixed: no price from bars longer than a day |

### Review round 7 (`505b856`)

| Finding | Result |
| --- | --- |
| R7-1 a rest, then enter, could allow a whole session | Fixed as suggested: a letter inside a word never moves the choice, and the first enter after typing never answers, on any card |
| W-22 the next question pasted over a card | Fixed the same way for every paste |
| R7-2 a crash when dragging under a panel | Fixed, with a test; the prompt's place is guarded the same way |

CI, Package and Release passed on all three systems for that commit.

### Review round 8 (`2ac816f`)

| Finding | Result |
| --- | --- |
| R8-1 half a sentence, a rest, then one letter and enter | Fixed as suggested: while typed or pasted text is not sent, a letter belongs to it |
| Found here on the same path: arrows in the middle of a sentence, letters a second apart | Fixed: only the first letter after something was sent can be an answer, and only with enter right after it |

### Review round 9 (`0d71142`)

| Finding | Result |
| --- | --- |
| R9-1 question cards took only the first digit, broken by my fix for R8-1 | Fixed with the reviewer's change: questions, and the numbered cards the user calls for, keep the milder rule, as an answer there runs nothing. The old test could not fail; it now reads the answer alone |
| R9-2 N and two enters ran the command | Fixed: N always moves to "Không" |

### Review round 10 (`02bb1fe`)

| Finding | Result |
| --- | --- |
| R10-1 S, or the number of "Không", and two enters ran the command | Fixed with the reviewer's change |

The rules of the approval card are now a test of their own (`any_keys_keep_the_rules`): any keys at any speed, checked against what must always hold. 2,400 runs broke none.

### My own release checks

A real 0.7.0 updated itself to this build on Linux and opened its old session. Found and fixed on the way: a blank screen after the set of characters changed. Every screen and chart is drawn at 216 window sizes in a test, down to 1 × 1.

### Smaller differences from 0.7.0, for the record

Groq's plain usage field counts. TLS trusts the system's roots and Mozilla's. Pasted pictures survive `--resume`. Results of tools are stored in the order they were called. PDF text comes from another library, so spacing can differ. `web_fetch` connects only to the address it checked. MCP sign-ins carry the issuer they came from, refresh is shared between windows, and `mcp login` starts only that server. A second resume of a running ultradesk run says that it still runs.

## Phase 7: the terminal interface

What the user can do is the same as in 0.7.0; how it looks is new. Pictures: `OT_SHOTS=<folder> cargo test -p ot-tui shots`.

### D-10. The look (replaced by D-16)

- **Chosen:** Our own design: a header with the session's name and what the exchange is doing, a rounded prompt whose frame carries the permission mode's colour and runs with light while the model works, gradient bars, a context gauge, candles in half blocks, cards at the top right. Text is centred when the window is wider than 148 columns.
- **Why:** Finn wants it to look much better than Codex, and allowed the layout to change.
- **To undo:** `crates/ot-tui/src/view.rs` and `ui/theme.rs`.

### D-9. Parts of the interface that behave differently

| What | 0.7.0 | Now |
| --- | --- | --- |
| A paste that a terminal types key by key | Recognised only with `ui.pasteBurst` | Always recognised |
| A pasted text or picture in the prompt | A label that editing could cut in half | One character, so it is never cut |
| `compare` charts | Small charts one above the other | One chart, the lines over each other |
| Charts as plain text beside the coloured ones | Yes | No |
| The wheel over an open panel | Scrolled the panel | Moves its cursor |
| "×2 to stop an agent" | 800 ms | 1.6 s |

### D-8. The header says what HOSE is doing, from the calendar the model also gets

- **Chosen:** Shown only for dates the calendar covers. Its times are marked unverified in `market/`, as before.
- **To undo:** `App::market` in `crates/ot-tui/src/view.rs`.

## Review round 2 and the Windows checks (`9921417`)

| Finding | Result |
| --- | --- |
| R2-1 nested pages, R2-3 scripts | Fixed: depth is measured on what the parser built. A page thousands deep by its tags is not parsed at all, as the parser's time grows with the square of the depth |
| R2-2 bold in bold | Fixed: each element is rendered once |
| R2-4 titles inside tables | Fixed: a title under the header is a row of its own |
| R2-5 JSON more than 128 deep | Fixed up to 1,000 levels |
| R2-6, W-9 a test that failed by chance | Fixed |
| R2-7 missing tests | Two added |
| W-2 region refusals | Fixed, see D-7 |
| W-5, W-6, W-4 (path, warnings) | Fixed |
| W-7 Visual C++ runtime | Built in, `.cargo/config.toml` |
| W-3 deny rules and other names of a file | Left as in 0.7.0: a rule matches the path as written |
| W-4 a save killed half way leaves its temporary file | Left as in 0.7.0 |

### D-7. Model requests try IPv4 first

- **Chosen:** IPv4 first, IPv6 as the fallback, and a 403 about the region says that the key is fine.
- **Why:** The notes from the Windows laptop say that IPv6 there reaches OpenRouter through Hong Kong, where Claude, GPT and Gemini are refused, and that Finn wants this solved in 0.8.0.
- **Alternative:** Keep the system's order.
- **To undo:** Remove `dns_resolver` in `crates/ot-llm/src/client.rs`.

### D-6. A key in an environment variable counts as connected everywhere

- **Chosen:** With no provider in the settings, the first connected one is used, also when its key is only in a variable. As in 0.7.0; the Rust build had missed it.

## Review round 1 (`df50902`)

All fifteen findings of the review were checked against the code and held. Where they went:

| Finding | Result |
| --- | --- |
| R1-1 half an emoji | Fixed. One shared parse in `ot-base` (`js::parse`) repairs it; streams join the halves (`js::Joiner`) |
| R1-2 tables, R1-3 depth, R1-6 backslashes | Fixed with our own renderer, `tools/web/markdown.rs`. See D-3 |
| R1-4 MCP ids as text | Fixed |
| R1-5 empty command prefix | Fixed |
| R1-7 malformed deny rule | Fixed: applied as wide as it can be read, and told at the start of a run. See D-4 |
| R1-8 a bad byte in a settings file | Fixed |
| R1-9 "Esc để dừng" in `-p` | Fixed: the line stays, without the key |
| R1-10 missing tests | Added, each of the three rules and one per finding |
| R1-11 sign-ins of 0.7.0, R1-13 lost registration | Fixed |
| R1-12 redirects | Fixed for servers and for sign-in |
| R1-14 resuming a reply, R1-15 small differences | Fixed |

### D-3. A page's tables are always Markdown

- **Chosen:** Our own HTML to Markdown renderer instead of the `htmd` library. Merged cells are spread over the places they cover, and stacked header rows are joined ("2026 / Q1").
- **Why:** The library lost figures and overflowed the stack. 0.7.0 kept some tables as HTML, and put "Q1" and "Q2" in an ordinary row when a table had two header rows, so the year was lost.
- **Alternative:** Keep HTML for every table that is not simple, as the review suggested.
- **To undo:** Change `Writer::table` in `crates/ot-core/src/tools/web/markdown.rs`.
- **Also:** A page nested more than 256 levels deep is read as plain text. A page wrapped whole in one `<form>` is now read; 0.7.0 dropped it.

### D-4. A deny or ask rule that is written wrong still applies

- **Chosen:** It applies to every call of the tool it names, or to every tool when it names none, and the user is told.
- **Why:** 0.7.0 stopped with an error. A typing error must not switch a safety rule off, and must not stop the app either.
- **To undo:** `refresh_rules` in `crates/ot-core/src/permission/gate.rs`.

## Phase 6

### D-2. A form of the notebook saves everything or nothing

- **Chosen:** A new subject, its sector and its thesis are one transaction.
- **Why:** 0.7.0 could save the subject and then fail on the thesis, and the form had to repair that.
- **To undo:** Not needed: the file format is the same.

### D-1. A subagent takes over the turn that called it

- **Chosen:** What a turn decided (sources left out, the profile, the request budget) travels with each tool call instead of being read from shared state.
- **Why:** Two turns can run at once; shared state could give a subagent another turn's choices.
- **Alternative:** Copy 0.7.0's shared state.
- **To undo:** Not needed: behaviour is the same for a single turn.

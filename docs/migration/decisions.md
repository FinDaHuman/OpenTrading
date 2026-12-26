# Decisions made during the Rust migration

Finn asked for every decision made without them to be listed: what was chosen, why, what else was possible, and how to undo it. Newest first.

## Phase 7: the terminal interface

What the user can do is the same as in 0.7.0; how it looks is new. Pictures: `OT_SHOTS=<folder> cargo test -p ot-tui shots`.

### D-10. The look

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

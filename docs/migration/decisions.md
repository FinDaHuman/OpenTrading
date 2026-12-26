# Decisions made during the Rust migration

Finn asked for every decision made without them to be listed: what was chosen, why, what else was possible, and how to undo it. Newest first.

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

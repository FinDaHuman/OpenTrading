# Findings for the migration session

> **Nobody is available to answer questions until the morning (Vietnam time).** Make your own decisions, log each one in your decision list, and move on to other work rather than wait. This changes nothing about what you may do, and the release conditions stay the same.

Newest round first. These are a reviewer's notes: judge each one yourself. If you leave one unfixed, write why in your decision list under `docs/migration/`.

| Round | Commit | Result |
| --- | --- | --- |
| 1 | `df50902` (phases 1 to 5) | Not clean: 3 high, 3 medium, 3 low, 1 test gap |

The macOS job for `df50902` never got a runner, so that commit has no macOS result. The next push should give one.

## R1-1. Text cut in the middle of an emoji is lost

- **Round:** 1, commit `df50902`
- **Severity:** high
- **Status:** open
- **Where:** `crates/ot-core/src/session/load.rs:44` (session list), `:170` (session lines), `crates/ot-llm/src/client.rs:330` (stream), `crates/ot-mcp/src/stdio.rs:125`, `crates/ot-mcp/src/http.rs:168` and `:282`. Same pattern, by reading only: `ot-base/src/store.rs:31,63`, `ot-core/src/tools/results.rs:289`, `tools/web/hosted.rs:46,73,78`, `tools/web/search.rs:334`, `tools/watchlist/quotes.rs:37`, `ot-llm/src/error.rs`.
- **Reproduce:** 0.7.0 cuts by UTF-16 unit, so its files can hold a lone `\ud83d` escape. Put one in an index title, a tool-result line, a compaction line, a stream delta (`"tang \ud83d"` then `"\udcc8 roi"`) or an MCP text result. `serde_json` rejects the whole line: the session vanishes, the result becomes "Tool interrupted...", the turn exits 1, the MCP call waits out its limit.
- **Expected:** As in 0.7.0: the session is listed and resumed, the answer prints "tang 📈 roi", the MCP call answers at once.
- **Suggested fix:** One shared parse in `ot-base` that repairs unpaired surrogate escapes to U+FFFD when the plain parse fails, used for everything from outside. Streams carry the first half over to the next delta.

## R1-2. Tables on web pages give wrong or unlabelled figures

- **Round:** 1, commit `df50902`
- **Severity:** high
- **Status:** open
- **Where:** `crates/ot-core/src/tools/web/convert.rs`, `markdown()`.
- **Reproduce:** `<table><tr><th>Doanh thu</th><td>100</td><td>200</td></tr><tr><th>LNST</th><td>10</td><td>20</td></tr></table>` gives `| Doanh thu | |` then `| 10 | 20 |`: 100 and 200 are gone and LNST's figures stand under Doanh thu. With two header rows (2026 over Q1 and Q2) the second is dropped. Without a header row, or with nested tables, every cell becomes its own paragraph.
- **Expected:** Every figure keeps its row and column label. 0.7.0 keeps the table's HTML or all its rows.
- **Suggested fix:** Markdown only for a table with exactly one header row of `th` cells and no nesting; otherwise keep the HTML with attributes stripped.

## R1-3. A deeply nested page aborts the app

- **Round:** 1, commit `df50902`
- **Severity:** high
- **Status:** open
- **Where:** `crates/ot-core/src/tools/web/convert.rs`, `html_to_markdown()`, called at `tools/web/fetch.rs:230`.
- **Reproduce:** Release build, on a tokio blocking thread: 1,000 nested `<b><i>` or `<ul><li>` pass; 2,000 end with "stack overflow, aborting", exit 134. `spawn_blocking` cannot catch it. Nested `<div>` takes four times longer per doubling: 3.7 s at 8,000, over 10 s at 16,000.
- **Expected:** At most an error for that page.
- **Suggested fix:** Measure depth without recursion, refuse or flatten past a few hundred levels, and add a time limit. Dropping the tree must not recurse either.

## R1-4. An MCP reply whose id is text is ignored

- **Round:** 1, commit `df50902`
- **Severity:** medium
- **Status:** open
- **Where:** `crates/ot-mcp/src/client.rs:96`, `id.as_u64()`.
- **Reproduce:** A stdio server that answers `"id":"3"` to request 3. The call waits out its limit.
- **Expected:** The reply is matched, as in 0.7.0, whose SDK turns the id into a number.
- **Suggested fix:** Also accept a string that parses as a number.

## R1-5. "Always allow" can be saved too wide

- **Round:** 1, commit `df50902`
- **Severity:** medium
- **Status:** open
- **Where:** `crates/ot-core/src/tools/shell/command.rs`, `command_prefix()`.
- **Reproduce:** `./my\ script.sh` returns `Some("")`, so the saved scope is `cmd:`, which covers every other command with an empty prefix.
- **Expected:** The exact command only, as in 0.7.0.
- **Suggested fix:** Treat an empty prefix as `None`.

## R1-6. Page text and links gain backslashes

- **Round:** 1, commit `df50902`
- **Severity:** medium
- **Status:** open
- **Where:** `crates/ot-core/src/tools/web/convert.rs`, `markdown()`.
- **Reproduce:** `S&P 500 ~ 5%` becomes `S\&P 500 \~ 5%`, and a link with `?a=1&b=2` becomes `?a=1\&b=2`, which is broken.
- **Expected:** Text and links unchanged, as in 0.7.0.
- **Suggested fix:** Turn off escaping for `&`, `~` and `<`, and never escape inside a link address.

## R1-7. A malformed deny or ask rule is dropped silently

- **Round:** 1, commit `df50902`
- **Severity:** low
- **Status:** open
- **Where:** `crates/ot-core/src/permission/gate.rs`, `refresh_rules()`.
- **Reproduce:** A `permissions.deny` rule whose `pattern` is not text is skipped. An empty `pattern` matches nothing.
- **Expected:** 0.7.0 fails loudly on the first and reads the second as any.
- **Suggested fix:** Report it at startup and fail closed.

## R1-8. A settings file with one bad byte reads as missing (by reading, not reproduced)

- **Round:** 1, commit `df50902`
- **Severity:** low
- **Status:** open
- **Where:** `crates/ot-base/src/store.rs:31`, `read_to_string`.
- **Reproduce:** Put one invalid UTF-8 byte in a JSON settings file.
- **Expected:** The byte is replaced and the rest is read, as in 0.7.0.
- **Suggested fix:** Read bytes and convert lossily.

## R1-9. The retry notice in `-p` says "Esc để dừng"

- **Round:** 1, commit `df50902`
- **Severity:** low
- **Status:** open
- **Where:** The print mode's retry output on stderr.
- **Reproduce:** Run `-p` against a provider that answers 503 once.
- **Expected:** No mention of a key that does nothing there. 0.7.0 prints nothing.
- **Suggested fix:** Leave the notice out, or drop the key hint, in `-p`.

## R1-10. Rules that no Rust test protects

- **Round:** 1, commit `df50902`
- **Severity:** test gap
- **Status:** open
- **Where:** `crates/ot-core/src/tools/fs/write.rs`, `was_read()` (`!seen.full`); `crates/ot-core/src/permission/gate.rs`, `respond()` (`user_only`); `crates/ot-core/src/tools/web/net.rs`, `MAX_REDIRECTS`.
- **Reproduce:** Break each rule and run the tests: all pass. The first is covered by `fs-write.test.ts` lines 141 to 168, which `tests.md` marks done.
- **Expected:** A failing test for each.
- **Suggested fix:** Add them, and a test for each of R1-1 to R1-5.

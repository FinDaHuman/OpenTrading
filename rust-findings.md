# Findings for the migration session

> **Nobody is available to answer questions until the morning (Vietnam time).** Make your own decisions, log each one in your decision list, and move on to other work rather than wait. This changes nothing about what you may do, and the release conditions stay the same.

Newest round first. These are a reviewer's notes: judge each one yourself. If you leave one unfixed, write why in your decision list under `docs/migration/`.

| Round | Commit | Result |
| --- | --- | --- |
| 2 | `9921417` (phases 1 to 6) | **Not clean:** 2 high, 2 medium, 2 low, 1 test gap. 14 of the 15 findings of round 1 are fixed |
| 1 | `df50902` (phases 1 to 5). R1-11 to R1-15 were added after the direct message | Not clean: 5 high, 5 medium, 4 low, 1 test gap |

CI for `9921417`: lint, secrets, macOS and Windows pass. Ubuntu failed on a test that fails by chance (R2-6).

Phase 6 matches 0.7.0 in what I compared: ten subagent cases end to end, the keys that let a 0.7.0 ultradesk run be resumed, and 3,000 random rankings.

# Round 2

## R2-1. A nested page can still abort the app (R1-3 again)

- **Round:** 2, commit `9921417`
- **Severity:** high
- **Status:** open
- **Where:** `crates/ot-core/src/tools/web/markdown.rs`, `is_too_deep()`.
- **Reproduce:** Release build, on a tokio blocking thread. The count over raw tags misses what the parser really nests, so these pass it and end with "stack overflow, aborting", exit 134: `<table><tr><td></zz></zz>` × 1,500 (37 KB), `<b/>` × 20,000, `<rt>` × 20,000, `<optgroup>` × 20,000 (80 to 200 KB). `<div/>` and `<div></zz>` × 20,000 run for more than 15 s. A closing tag that matches nothing lowers the count, `/>` does not close an HTML element, and `rt` and `optgroup` do nest outside their parents.
- **Expected:** At most an error, or plain text, for that page.
- **Suggested fix:** Measure the parsed tree instead of the text: `Document::from` survived all of these here (up to 80,000 levels, 5 s at worst), and so did an iterative walk that counts depth. Then choose between the renderer and plain text before Readability runs. Keep these pages as tests.

## R2-2. About 26 bold and italic tags inside each other freeze the page reader

- **Round:** 2, commit `9921417`
- **Severity:** high
- **Status:** open
- **Where:** `crates/ot-core/src/tools/web/markdown.rs`, `Writer::marked()`.
- **Reproduce:** `<p>` + `<b><i>` × 20 + `gia` + `</i></b>` × 20 + `</p>`, 316 bytes: still running when I stopped it. 20 levels take 0.5 s, 24 take 5 s, 26 more than 12 s. When the inner text already holds a mark, the children are rendered a second time, so each level doubles the work. It runs in `spawn_blocking`, which the tool's time limit cannot stop, so one core stays busy. Pages with bold tags that are never closed can reach this by accident.
- **Expected:** Milliseconds, as before the new renderer.
- **Suggested fix:** Render the children once and reuse that text, or pass down which marks are already open. `link()` renders twice in one case too.

## R2-3. Ordinary pages with HTML inside a script lose their tables

- **Round:** 2, commit `9921417`
- **Severity:** medium
- **Status:** open
- **Where:** `crates/ot-core/src/tools/web/markdown.rs`, `is_too_deep()`.
- **Reproduce:** A page with `<script>var d=[` + 300 × `"<div class=a><p>x<\/p><\/div>",` + `];</script>` and a small table. Tags inside the script count as opened, and `<\/div>` does not count as closed, so the page is read as plain text: `Ma Gia` / `FPT 120` with no columns.
- **Expected:** The script is ignored and the table is a table.
- **Suggested fix:** Solved by R2-1's fix. Otherwise skip `script`, `style`, `template`, `textarea` and `title` content in the count.

## R2-4. A section title under the header row becomes part of every column's name

- **Round:** 2, commit `9921417`
- **Severity:** medium
- **Status:** open
- **Where:** `crates/ot-core/src/tools/web/markdown.rs`, `Writer::table()`.
- **Reproduce:** Header `Ma | Q1`, then a full-width `<th colspan=2>Tai san</th>`, a data row, `<th colspan=2>No</th>`, a data row. Rust gives the header `Ma / Tai san | Q1 / Tai san`, so the rows under "No" (debt) also stand under "Tai san" (assets). Balance sheets are often laid out this way.
- **Expected:** `Ma | Q1` as the header, and each section title as its own row.
- **Suggested fix:** Do not join a header row that is a single cell over the full width when it comes after a normal header row. A full-width title above the header row is fine as it is now.

## R2-5. A session line nested more than 128 levels is dropped

- **Round:** 2, commit `9921417`
- **Severity:** low
- **Status:** open
- **Where:** `crates/ot-base/src/js.rs`, `parse()`.
- **Reproduce:** A 0.7.0 session with a tool result nested 200 levels: 0.7.0 loads 3 messages, Rust 1. Found in round 1, left out of that list by mistake.
- **Expected:** The message is loaded.
- **Suggested fix:** `serde_json`'s recursion limit; `unbounded_depth` with `serde_stacker`, or read such a value as text.

## R2-6. A test fails by chance on Ubuntu

- **Round:** 2, commit `9921417`
- **Severity:** low, but it blocks CI
- **Status:** open
- **Where:** `crates/opentrading/tests/print.rs`, `serve()`.
- **Reproduce:** The CI run for `9921417` failed on Ubuntu in `answers_in_every_format` (perplexity: connection cut, then refused). The test server reads once, answers and closes. When the request comes in two pieces, closing with unread bytes resets the connection. The app is not at fault.
- **Expected:** Green on every run.
- **Suggested fix:** Read the whole request (headers, then `content-length`), as `ot_golden::mock` does.

## R2-7. Two cases of `subagent.test.ts` marked done have no Rust test

- **Round:** 2, commit `9921417`
- **Severity:** test gap
- **Status:** open
- **Where:** `crates/ot-core/src/subagents/manager.rs`, `start()`; `crates/ot-core/src/subagents/tools.rs`, `Spawn::execute()`.
- **Reproduce:** Remove `others * SUBAGENT_MIN_REQUESTS`, or give a background agent the turn's cancel token: every test still passes. 0.7.0 covers them at lines 882 (parallel spawns share the room) and 563 (Esc on the parent does not stop a background agent). Also untested: a desk agent stays read-only when it is continued after a restart, and `desk_run` without an opt-in never remembers a yes.
- **Expected:** A failing test for each.
- **Suggested fix:** Add them.

# Round 1

## R1-1. Text cut in the middle of an emoji is lost

- **Round:** 1, commit `df50902`
- **Severity:** high
- **Status:** fixed, checked
- **Where:** `crates/ot-core/src/session/load.rs:44` (session list), `:170` (session lines), `crates/ot-llm/src/client.rs:330` (stream), `crates/ot-mcp/src/stdio.rs:125`, `crates/ot-mcp/src/http.rs:168` and `:282`. Same pattern, by reading only: `ot-base/src/store.rs:31,63`, `ot-core/src/tools/results.rs:289`, `tools/web/hosted.rs:46,73,78`, `tools/web/search.rs:334`, `tools/watchlist/quotes.rs:37`, `ot-llm/src/error.rs`.
- **Reproduce:** 0.7.0 cuts by UTF-16 unit, so its files can hold a lone `\ud83d` escape. Put one in an index title, a tool-result line, a compaction line, a stream delta (`"tang \ud83d"` then `"\udcc8 roi"`) or an MCP text result. `serde_json` rejects the whole line: the session vanishes, the result becomes "Tool interrupted...", the turn exits 1, the MCP call waits out its limit.
- **Expected:** As in 0.7.0: the session is listed and resumed, the answer prints "tang 📈 roi", the MCP call answers at once.
- **Suggested fix:** One shared parse in `ot-base` that repairs unpaired surrogate escapes to U+FFFD when the plain parse fails, used for everything from outside. Streams carry the first half over to the next delta.

## R1-2. Tables on web pages give wrong or unlabelled figures

- **Round:** 1, commit `df50902`
- **Severity:** high
- **Status:** fixed for the reported layouts, checked; see R2-3 and R2-4
- **Where:** `crates/ot-core/src/tools/web/convert.rs`, `markdown()`.
- **Reproduce:** `<table><tr><th>Doanh thu</th><td>100</td><td>200</td></tr><tr><th>LNST</th><td>10</td><td>20</td></tr></table>` gives `| Doanh thu | |` then `| 10 | 20 |`: 100 and 200 are gone and LNST's figures stand under Doanh thu. With two header rows (2026 over Q1 and Q2) the second is dropped. Without a header row, or with nested tables, every cell becomes its own paragraph.
- **Expected:** Every figure keeps its row and column label. 0.7.0 keeps the table's HTML or all its rows.
- **Suggested fix:** Markdown only for a table with exactly one header row of `th` cells and no nesting; otherwise keep the HTML with attributes stripped.

## R1-3. A deeply nested page aborts the app

- **Round:** 1, commit `df50902`
- **Severity:** high
- **Status:** not fixed, see R2-1
- **Where:** `crates/ot-core/src/tools/web/convert.rs`, `html_to_markdown()`, called at `tools/web/fetch.rs:230`.
- **Reproduce:** Release build, on a tokio blocking thread: 1,000 nested `<b><i>` or `<ul><li>` pass; 2,000 end with "stack overflow, aborting", exit 134. `spawn_blocking` cannot catch it. Nested `<div>` takes four times longer per doubling: 3.7 s at 8,000, over 10 s at 16,000.
- **Expected:** At most an error for that page.
- **Suggested fix:** Measure depth without recursion, refuse or flatten past a few hundred levels, and add a time limit. Dropping the tree must not recurse either.

## R1-4. An MCP reply whose id is text is ignored

- **Round:** 1, commit `df50902`
- **Severity:** medium
- **Status:** fixed, checked
- **Where:** `crates/ot-mcp/src/client.rs:96`, `id.as_u64()`.
- **Reproduce:** A stdio server that answers `"id":"3"` to request 3. The call waits out its limit.
- **Expected:** The reply is matched, as in 0.7.0, whose SDK turns the id into a number.
- **Suggested fix:** Also accept a string that parses as a number.

## R1-5. "Always allow" can be saved too wide

- **Round:** 1, commit `df50902`
- **Severity:** medium
- **Status:** fixed, checked by its test
- **Where:** `crates/ot-core/src/tools/shell/command.rs`, `command_prefix()`.
- **Reproduce:** `./my\ script.sh` returns `Some("")`, so the saved scope is `cmd:`, which covers every other command with an empty prefix.
- **Expected:** The exact command only, as in 0.7.0.
- **Suggested fix:** Treat an empty prefix as `None`.

## R1-6. Page text and links gain backslashes

- **Round:** 1, commit `df50902`
- **Severity:** medium
- **Status:** fixed, checked
- **Where:** `crates/ot-core/src/tools/web/convert.rs`, `markdown()`.
- **Reproduce:** `S&P 500 ~ 5%` becomes `S\&P 500 \~ 5%`, and a link with `?a=1&b=2` becomes `?a=1\&b=2`, which is broken.
- **Expected:** Text and links unchanged, as in 0.7.0.
- **Suggested fix:** Turn off escaping for `&`, `~` and `<`, and never escape inside a link address.

## R1-7. A malformed deny or ask rule is dropped silently

- **Round:** 1, commit `df50902`
- **Severity:** low
- **Status:** fixed, checked by its test
- **Where:** `crates/ot-core/src/permission/gate.rs`, `refresh_rules()`.
- **Reproduce:** A `permissions.deny` rule whose `pattern` is not text is skipped. An empty `pattern` matches nothing.
- **Expected:** 0.7.0 fails loudly on the first and reads the second as any.
- **Suggested fix:** Report it at startup and fail closed.

## R1-8. A settings file with one bad byte reads as missing (by reading, not reproduced)

- **Round:** 1, commit `df50902`
- **Severity:** low
- **Status:** fixed, by reading
- **Where:** `crates/ot-base/src/store.rs:31`, `read_to_string`.
- **Reproduce:** Put one invalid UTF-8 byte in a JSON settings file.
- **Expected:** The byte is replaced and the rest is read, as in 0.7.0.
- **Suggested fix:** Read bytes and convert lossily.

## R1-9. The retry notice in `-p` says "Esc để dừng"

- **Round:** 1, commit `df50902`
- **Severity:** low
- **Status:** fixed, checked
- **Where:** The print mode's retry output on stderr.
- **Reproduce:** Run `-p` against a provider that answers 503 once.
- **Expected:** No mention of a key that does nothing there. 0.7.0 prints nothing.
- **Suggested fix:** Leave the notice out, or drop the key hint, in `-p`.

## R1-10. Rules that no Rust test protects

- **Round:** 1, commit `df50902`
- **Severity:** test gap
- **Status:** fixed, checked by reading the tests
- **Where:** `crates/ot-core/src/tools/fs/write.rs`, `was_read()` (`!seen.full`); `crates/ot-core/src/permission/gate.rs`, `respond()` (`user_only`); `crates/ot-core/src/tools/web/net.rs`, `MAX_REDIRECTS`.
- **Reproduce:** Break each rule and run the tests: all pass. The first is covered by `fs-write.test.ts` lines 141 to 168, which `tests.md` marks done.
- **Expected:** A failing test for each.
- **Suggested fix:** Add them, and a test for each of R1-1 to R1-5.

## R1-11. MCP sign-ins saved by 0.7.0 stop working

- **Round:** 1, commit `df50902`
- **Severity:** high
- **Status:** fixed, checked both ways
- **Where:** `crates/ot-mcp/src/oauth.rs`, `belongs()`.
- **Reproduce:** Sign in to an OAuth server with 0.7.0, let the access token expire, then use the server from Rust. 0.7.0 saves an `issuer` with the tokens and the client, written as the server spells it (`https://auth.example.com`). Rust compares it as text with its own parsed form (`https://auth.example.com/`), so they never match, no refresh is sent, and the server asks for a new sign-in. The comment saying 0.7.0 names no issuer is not right for the version it shipped with (SDK 1.32.2).
- **Expected:** The refresh goes through, as it does from Rust to 0.7.0.
- **Suggested fix:** Compare both as parsed addresses and ignore one trailing slash. Test with a record written by 0.7.0.

## R1-12. Redirects carry secrets to another host

- **Round:** 1, commit `df50902`
- **Severity:** high
- **Status:** fixed, checked for servers and sign-in
- **Where:** `crates/ot-mcp/src/http.rs`, `http_client()`, used for the servers and for the sign-in requests in `oauth.rs`.
- **Reproduce:** A server configured with an `X-Api-Key` header answers 307 to another origin: Rust sends every message there with the key. A token endpoint that answers 307 to another origin receives the refresh token. The client follows any redirect, and `reqwest` strips only `Authorization` and cookies.
- **Expected:** As in 0.7.0: a redirect is followed only within the same scheme, host and port (or from http to https on the same host), and only 307 or 308 for a request with a body. Anything else is an error that names the target.
- **Suggested fix:** A redirect policy on that client with the same rule, and a test for each of the two cases.

## R1-13. A registration the server has dropped blocks signing in again

- **Round:** 1, commit `df50902`
- **Severity:** medium
- **Status:** fixed, checked
- **Where:** `crates/ot-mcp/src/oauth.rs`, `SignIn::refresh()` and `login()`.
- **Reproduce:** Sign in, then have the token endpoint answer `invalid_client` for that client id. Rust forgets the tokens but keeps the client, so `mcp login` uses the same id again and fails with "OAuth: invalid_client" every time.
- **Expected:** `mcp login` registers a new client and works, as in 0.7.0.
- **Suggested fix:** On `invalid_client` or `unauthorized_client`, drop the stored client too, in the refresh and in the login.

## R1-14. A reply stream that the server asks to resume is given up

- **Round:** 1, commit `df50902`
- **Severity:** medium
- **Status:** fixed, checked
- **Where:** `crates/ot-mcp/src/http.rs`, `Http::send()`.
- **Reproduce:** Answer `tools/call` with an event that has an `id` and `retry` and no data, then close the stream; give the result on a GET with `Last-Event-ID`. This is how the 2025-11-25 protocol lets servers handle long calls. Rust fails with "SSE stream disconnected before the answer" after calling a read-only tool three times. A tool that writes is not retried, so its result is simply lost.
- **Expected:** The result arrives through the GET, as in 0.7.0.
- **Suggested fix:** When the stream gave an event id and ended without the answer, wait `retry` (or 1 s) and GET with `Last-Event-ID`, at most twice.

## R1-15. Small differences with web servers

- **Round:** 1, commit `df50902`
- **Severity:** low
- **Status:** fixed, checked
- **Where:** `crates/ot-mcp/src/http.rs`, `is_stream()`; `crates/ot-mcp/src/sse.rs`; `crates/ot-mcp/src/oauth.rs`, `login()`.
- **Reproduce:** (a) `Content-Type: Text/Event-Stream` is not seen as a stream. (b) A byte order mark at the start of a stream hides the first event. (c) The `scope` in the `WWW-Authenticate` header is ignored, so the sign-in asks for `scopes_supported` instead. (d) A page of HTML in place of an answer is reported as a dropped stream and retried.
- **Expected:** 0.7.0 handles (a) to (c), and names the wrong content type for (d).
- **Suggested fix:** Compare the media type without case, skip a leading mark, prefer the header's scope, and report the content type.

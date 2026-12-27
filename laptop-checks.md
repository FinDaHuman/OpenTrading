# Checks for the Windows session

> **Nobody is available to answer questions until the morning (Vietnam time).** Make your own decisions, log each one in your decision list, and move on to other work rather than wait. This changes nothing about what you may do, and the release conditions stay the same.

These need Windows or real models. Use a separate `OPENTRADING_HOME`, so real sessions and memory stay untouched. Write results in the notes you share with the migration session.

**Round 10, `02bb1fef`: not clean yet, so please do not merge or release it.** R9-1 and R9-2 are fixed, but S ("Không, và nói lý do") and the digit of "Không" have the same gap as N had: with text in the prompt, S, Enter, Enter runs the command (R10-1, medium). My fix for R9-2 missed them. The complete one is in `rust-findings.md`, a few lines in one function, and a random test of the card finds nothing more with it. After it: one short review round on that change, the suites, and a green CI, Package and Release on the last commit. To check by hand then: S, Enter, Enter and 4, Enter, Enter on a `shell` card while text is in the prompt.

## L1-1. Settings lock on Windows

- **Round:** 1, commit `df50902`
- **Severity if it fails:** high
- **Status:** to do
- **Where:** `crates/ot-base/src/lock.rs`
- **How:** 0.7.0 and the Rust build each run `mcp secret set` in a loop on one test home at the same time. Then stop one while it holds the lock.
- **Expected:** Nothing is lost, and the next save works.

## L1-2. Commands on Windows

- **Round:** 1, commit `df50902`
- **Severity if it fails:** high
- **Status:** to do
- **Where:** `crates/ot-core/src/tools/shell/run.rs`
- **How:** PowerShell output with Vietnamese text; stop a long command that started child processes; try deny rules on `C:\` paths.
- **Expected:** Text is intact, the child processes end too, and denied paths stay denied.

## L1-3. Sandbox in WSL

- **Round:** 1, commit `df50902`
- **Severity if it fails:** high
- **Status:** to do
- **Where:** `crates/ot-core/src/tools/shell/sandbox.rs`
- **How:** Run the tests with bubblewrap installed and `OT_REQUIRE_SANDBOX=1`.
- **Expected:** The sandbox tests run and pass, none skipped.

## L1-4. Real models

- **Round:** 1, commit `df50902`
- **Severity if it fails:** high
- **Status:** to do
- **Where:** `crates/ot-llm/src/wire/`
- **How:** One short turn that uses a tool on a Claude, a GPT, a Gemini, and a DeepSeek or Qwen model. Rust no longer sends `tool_choice: "auto"`.
- **Expected:** Every model still calls the tool, and the Claude one reports cached tokens on its second turn.

## L1-5. Real financial pages

- **Round:** 1, commit `df50902`
- **Severity if it fails:** high
- **Status:** to do
- **Where:** `crates/ot-core/src/tools/web/convert.rs`
- **How:** `web_fetch` on CafeF and Vietstock pages with financial tables, in both versions.
- **Expected:** The same figures under the same labels.

## L2-1. Subagents and ultradesk with a real model

- **Round:** 2, commit `9921417`
- **Severity if it fails:** high
- **Status:** to do. Ultradesk waits on the terminal UI (phase 7)
- **Where:** `crates/ot-core/src/subagents/`, `crates/ot-core/src/desk/`
- **How:** One question that needs two subagents at once. Later, one ultradesk run of the smallest size, stopped midway and resumed.
- **Expected:** Both reports reach the answer with their sources. The resumed run reuses the agents that had answered.

## L3-1. Links in Windows Terminal

- **Round:** 3, commit `7d80244`
- **Severity if it fails:** high
- **Status:** waits on R3-3
- **How:** Have a model answer with the link of R3-3, then paste into Notepad.
- **Expected:** The clipboard holds what it held before.

## L3-2. Update from 0.7.0 on Windows

- **Round:** 3
- **Severity if it fails:** high
- **Status:** passed for `7d802441`, by the laptop's notes. Repeat with an open window and on the final archives. On Linux it passes both ways
- **How:** A copy of 0.7.0 in a folder of its own, with `ot.exe` beside it. Serve a build of the branch locally and set `OPENTRADING_RELEASE_BASE`. Update with one window of 0.7.0 open, then start both names.
- **Expected:** Both names give 0.8.0, the open window keeps working, and the `.old` files go at the next start.

## L3-3. A long session by hand

- **Round:** 3
- **Severity if it fails:** high
- **Status:** waits on R3-1 and R3-2
- **How:** Half an hour of ordinary use in Windows Terminal with a Vietnamese input method: long answers, `/new`, scrolling, Ctrl+O, resizing, Ctrl+G with Notepad.
- **Expected:** No crash, no lost letters.

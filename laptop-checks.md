# Checks for the Windows session

> **Nobody is available to answer questions until the morning (Vietnam time).** Make your own decisions, log each one in your decision list, and move on to other work rather than wait. This changes nothing about what you may do, and the release conditions stay the same.

These need Windows or real models. Use a separate `OPENTRADING_HOME`, so real sessions and memory stay untouched. Write results in the notes you share with the migration session.

**Round 1, `df50902`: not clean, so not ready to release.**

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
- **Status:** waits on R1-2, R1-3 and R1-6
- **Where:** `crates/ot-core/src/tools/web/convert.rs`
- **How:** `web_fetch` on CafeF and Vietstock pages with financial tables, in both versions.
- **Expected:** The same figures under the same labels.

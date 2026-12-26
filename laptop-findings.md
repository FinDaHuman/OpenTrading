# Laptop findings (Windows 11, WSL Ubuntu)

Notes for the Rust migration session. **Never merge this branch.** Newest first. Code fixes stay with the migration session.

## Results

| Check | Commit | Result |
| --- | --- | --- |
| L1-1 settings lock on Windows | `8fb632cd` | Pass |
| L1-2 Windows commands | `8fb632cd` | Pass (two notes: W-3, W-4) |
| L1-3 WSL sandbox, `OT_REQUIRE_SANDBOX=1` | `8fb632cd` | Pass: sandbox tests ran, none skipped |
| L1-4 real models | `8fb632cd` | Partly: 6 vendors pass. Claude, GPT and Gemini not testable from here (W-2) |
| L1-5 financial pages | | To do, on `9921417d` |
| Windows test suite | `8fb632cd` | 1 failure (W-1) |
| WSL test suite | `8fb632cd` | 1 failure (W-1), 425 pass |

## Findings

### W-1. A golden test depends on the clock (medium: keeps CI red)

- **Commit:** `8fb632cd`. **Where:** `crates/ot-core/src/notices.rs`, `notices::tests::as_before`; `tests/golden/calls/core__subagents__notification.json`.
- **Steps:** `cargo test -p ot-core --lib notices`. Fails on Windows and in WSL.
- **Expected:** pass. **Actual:** 1 of 4 recorded calls differs: want `1798285125s`, got `0s`.
- **Cause:** that recorded view has no `endedAt`, and the recording shows the wall clock of the day it was made. The product always sets `ended_at` before a notice, so only the fixture looks wrong.
- **Suggestion:** give that one case a fixed `endedAt` in the fixture, with a line on why it was changed by hand. Do not loosen the comparison for the other cases.

### W-2. Claude, GPT and Gemini cannot be checked from this machine (open, for the user)

- OpenRouter answers 403 `This model is not available in your region.` for `anthropic/*`, `openai/*` and `google/*`. A bare HTTP request gets the same answer, so it is not the Rust client.
- Still unproven with real models: the Claude Messages wire, Claude's cached tokens on a second request, and the GPT and Gemini routes.
- **Suggestion (low):** the app reports this as `API key không hợp lệ hoặc không có quyền (403). Gõ /connect…`, which sends the user after a key that is fine. If 0.7.0 says the same, leave it until after the release.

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

## Spending (OpenRouter, limit $15)

About $0.004 so far.

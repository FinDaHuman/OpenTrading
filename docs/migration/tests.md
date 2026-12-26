# Where each old test went

Every test file of the TypeScript build (0.7.0) and the Rust tests that replace it. A row is done only when
its cases exist in Rust, or the reason they do not apply is given here.

| Old file | Tests | Status | Rust |
| --- | --- | --- | --- |
| `activity.test.tsx` | 8 | done | `ot-tui` `work`, `tests::turns`, `tests::chatting` |
| `agent-panel.test.tsx` | 4 | done | `ot-tui` `panel`, `tests::agents` |
| `agent-tools.test.ts` | 2 | done | `ot-core/tests/agent/subagents.rs` (the tools a subagent gets, an empty set) |
| `agent.test.ts` | 128 | done | `ot-core/tests/agent`, `agent::*`, `ot-core/tests/runtime.rs`; the thresholds of an eval run in `ot-eval/tests/runs.rs`. Dropped: hooks (nothing registered one), the finance-policy cases (no product code used it) |
| `agents.test.ts` | 5 | done | `subagents::types` (recorded calls, the shipped files), `ot-core/tests/agent/subagents.rs` |
| `anthropic-cache.test.ts` | 9 | done | `agent::shape` (recorded calls), `ot-llm/tests/providers.rs` |
| `approval-web.test.tsx` | 2 | done | `ot-tui` `dialogs::approval`, `ot-core` `permission::gate` (labels, scopes, no "always" for key files) |
| `ask.test.ts` | 6 | done | `ask`, `tools::builtin`; answers reach the reviewer's log in `runtime` |
| `attention.test.ts` | 6 | done | `ot-tui` `attention` |
| `auto-mode.test.ts` | 34 | done | `permission::auto::*` (recorded calls), `ot-core/tests/auto`, `permission::gate`, `ot-core/tests/mcp.rs`; the labelled set in `ot-eval/tests/offline.rs` |
| `bundle.test.ts` | 6 | done | `bundle` |
| `bypass.test.ts` | 5 | done | `permission::gate`, `ot-core/tests/runtime.rs`, `ot-tui` `tests::turns` |
| `cache-expiry.test.tsx` | 4 | done | `ot-tui` `cache` |
| `card-autosave.test.ts` | 4 | done | `ot-tui` `session::take_card`, `save_card_now`; `ot-core` `memory::cards` |
| `catalog-cache.test.ts` | 2 | done | `ot-llm` `catalog` |
| `catalog-refresh.test.ts` | 7 | done | `ot-llm` `catalog` |
| `chart-refs.test.ts` | 16 | done | `tools::chart::{extract,render}`, `tools::results` |
| `chart-ui.test.tsx` | 17 | done | `ot-tui` `ui::chart`; the text drawings beside the coloured charts are gone |
| `chart-units.test.ts` | 14 | done | `tools::units`, `tools::chart::render` |
| `chart.test.ts` | 16 | done | `tools::chart::{render,summary}`. Dropped: the plain-text drawings, which only tests used |
| `chat-cli.test.ts` | 2 | done | `opentrading/tests/print.rs` (`an_unreadable_source_holds_the_turn`) |
| `cli-args.test.ts` | 11 | done | `opentrading` `args`, `tests/print.rs`; `--self-check` runs on every built binary (`package.yml`, `verify-release.yml`). Dropped: Bun shim, bunfig and Solid cases |
| `clipboard.test.ts` | 5 | done | `ot-tui` `clipboard`, `tests::prompting` |
| `clock.test.ts` | 3 | done | `prompt::clock` (recorded calls) |
| `command-aliases.test.ts` | 5 | done | `ot-tui` `commands`, `tests::prompting` |
| `compact.test.ts` | 28 | done | `compact`, `compact_marker` (recorded calls), `tests/agent/limits.rs` |
| `config-save.test.ts` | 3 | done | `ot-base/tests/files.rs` |
| `context-dialog.test.tsx` | 11 | done | `ot-tui` `ui::bar`, `tests::panels`; `ot-core` `context_report` |
| `context-report.test.ts` | 15 | done | `context_report` (recorded calls), `tests/agent/tools.rs` |
| `denial.test.ts` | 15 | done | `permission::denial` (recorded calls), `permission::gate`, `ot-core/tests/auto` |
| `describe-error.test.ts` | 4 | done | `ot-core` `chat` |
| `desk-engine.test.ts` | 39 | done | `ot-core/tests/desk.rs`, `desk::journal`, `desk::settings`, `desk::sanitize` (recorded calls). Dropped: a schema with a transform (schemas are plain JSON now) |
| `desk-eval.test.ts` | 9 | done | `ot-eval/tests/offline.rs` (cases, blind judge, verdicts) |
| `desk-mcp-recovery.test.ts` | 4 | done | the parts: one reconnect shared by waiting calls and the breaker in `ot-core/tests/mcp.rs`, gaps told to the main agent in `ot-core/tests/agent/subagents.rs` and `ot-core/tests/desk.rs` |
| `desk-playbooks.test.ts` | 20 | done | `ot-core/tests/desk.rs` (`tests/golden/desk.json`: fourteen runs recorded from 0.7.0), `desk::playbooks::*` (recorded calls) |
| `desk-tool.test.ts` | 9 | done | `ot-core/tests/desk.rs`, `desk::keyword`, `notices` |
| `desk-wire.test.ts` | 1 | done | the declared schema is the recorded one (`tools/schemas/desk_run.json`) |
| `dev-launch.test.ts` | 4 | dropped | It tested the start of a source copy through Bun. `cargo run` replaces it |
| `effort.test.ts` | 29 | done | `ot-llm` `effort`, `tests/providers.rs`, `subagents::{types, pick}`, `desk::settings` |
| `empty-answer.test.ts` | 2 | done | `agent::turn`, `tests/agent/recovery.rs` |
| `enter-grace.test.ts` | 1 | done | `ot-tui` `tests::turns`, `tests::memory` |
| `envelope.test.ts` | 7 | done | `tools::envelope`, `tools::outcome` (recorded calls) |
| `estimate-request.test.ts` | 2 | done | `compact` token counts (recorded calls), `tests/agent/loop_basics.rs` |
| `eval-approvals.test.ts` | 4 | done | `ot-eval/tests/runs.rs` (`only_yolo_runs_what_would_ask`) |
| `eval-cassette.test.ts` | 6 | done | `ot-eval` `cassette`, `tests/runs.rs` (`a_recorded_server_answers_with_the_server_gone`) |
| `eval-failure-scenario.test.ts` | 2 | done | `ot-eval/tests/runs.rs` (`failing_sources_follow_the_thresholds_of_the_run`). Dropped: the separate script |
| `eval-failure-thresholds.test.ts` | 3 | done | `ot-eval/tests/runs.rs` |
| `eval-runner.test.ts` | 27 | done | `ot-eval/tests/runs.rs`, `tests/offline.rs`; traces compared with those of 0.7.0 |
| `eval-score.test.ts` | 26 | done | `ot-eval/tests/offline.rs`; the report of 0.7.0 on the same trace is equal, as JSON and as text |
| `eval-shell-metrics.test.ts` | 13 | done | `ot-eval/tests/offline.rs`, `tests/runs.rs` |
| `evidence.test.ts` | 16 | done | `tools::results`, `tools::chart`, `ot-core/tests/desk.rs` |
| `figures-decimals.test.ts` | 2 | done | `turn::figures` (recorded calls) |
| `file-index.test.ts` | 6 | done | `fs::index` |
| `file-links.test.tsx` | 9 | done | `ot-tui` `ui::links`, `ui::term`, `tests::chatting`; OpenTUI's own capability cases dropped |
| `file-lock.test.ts` | 17 | done | `ot-base/tests/lock.rs`. Two orders of events were checked by reading only, as no disk call can be made to fail on purpose: a failed lock write (R26), a refresh between check and removal (review 2 #6) |
| `file-tool-hints.test.ts` | 8 | done | `tools::shell`, `permission::mode`, `opentrading/tests/print.rs` |
| `finance-v46-update.test.ts` | 5 | dropped | as above |
| `financial-source.test.ts` | 9 | dropped | `finance-policy` and `financial-source` were reached only from tests |
| `folder-trust.test.ts` | 3 | done | `folder_trust`, `skills::loader` |
| `fs-tools.test.ts` | 21 | done | `fs::{safety,text,workspace,walk}` (recorded calls), `tools::fs::{read,search}` |
| `fs-write.test.ts` | 15 | done | `fs::{safety,history,state}`, `diff`, `tools::fs::write`, `permission::gate` |
| `handbook-links.test.ts` | 1 | done | `xtask` `repo`, now for every page of the repository |
| `harness-marks.test.ts` | 3 | done | `turn::shape`, `tools::todos` (recorded calls), `ot-llm/tests/providers.rs` |
| `history-shape.test.ts` | 6 | done | `turn::shape` (recorded calls), `tests/agent/answers.rs` |
| `idle-compact.test.ts` | 2 | done | `compact` (recorded calls), `ot-tui` `tests::chatting` |
| `image-routing.test.ts` | 2 | done | `agent::offer`, `tools::registry` (recorded calls), `ot-llm/tests/providers.rs` |
| `install-script.test.ts` | 5 | dropped | It tested the shims of a source copy (`install:global`), which are gone |
| `install-scripts.test.ts` | 4 | done | `xtask` `repo`; both installers run in `package.yml` |
| `loop-failures.test.ts` | 21 | done | `turn::failures` (recorded calls) |
| `loop-guard.test.ts` | 3 | done | `tools::loop_guard` (recorded calls), `tools::run` |
| `machine-profile.test.ts` | 6 | done | whole prompts in `prompt::assemble`, `opentrading/tests/print.rs`, `args` |
| `markdown.test.tsx` | 2 | done | `ot-tui` `ui::markdown`, `ui::stream` |
| `markup.test.ts` | 13 | done | `turn::markup` (recorded calls) |
| `mcp-breaker.test.ts` | 12 | done | `ot-mcp` `breaker`, `tools::watchlist::quotes`. The event list for evals comes with phase 8 |
| `mcp-client-version.test.ts` | 1 | done | the version is `CARGO_PKG_VERSION` everywhere |
| `mcp-errors.test.ts` | 7 | done | `ot-mcp` `errors`, `ot-core/tests/mcp.rs` |
| `mcp-prompts.test.ts` | 1 | done | `ot-core/tests/mcp.rs` |
| `mcp-real-results.test.ts` | 2 | done | `tools::chart::extract`, `tools::watchlist::quotes` (recorded calls) |
| `mcp-remote.test.ts` | 44 | done | `ot-mcp`, `ot-core/tests/mcp.rs`, `opentrading` `mcp`, `opentrading/tests/print.rs` |
| `mcp-schema.test.ts` | 8 | done | `tools::sanitize` (recorded calls) |
| `mcp.test.ts` | 15 | done | `ot-mcp`, `ot-core/tests/mcp.rs` |
| `memory-binding-agent.test.ts` | 25 | done | `memory::binding`, `ot-core/tests/agent`, `ot-core/tests/memory.rs`, `opentrading/tests/print.rs`, `ot-core/tests/agent/subagents.rs` |
| `memory-binding.test.ts` | 39 | done | `memory::binding` (recorded calls), `ot-core/tests/memory.rs` |
| `memory-cards-agent.test.ts` | 4 | done | `ot-core/tests/agent`, `memory::cards` (recorded calls), `ot-core/tests/memory.rs` |
| `memory-cards-block.test.ts` | 15 | done | `memory::cards` (recorded calls) |
| `memory-cards-session.test.ts` | 3 | done | `session::load`, `session::write` |
| `memory-history-blocks.test.ts` | 15 | done | `memory::history` (recorded calls) |
| `memory-notebook-admin-write.test.ts` | 43 | done | `ot-core/tests/memory.rs`, `memory::notebook::export` (recorded calls). Dropped: the partial saves; a save is now one transaction, so a refused one leaves nothing behind |
| `memory-notebook-agent.test.ts` | 8 | done | `ot-core/tests/memory.rs`, `ot-memory` `gate`, `opentrading/tests/print.rs`, `ot-core/tests/agent/subagents.rs` |
| `memory-notebook-commands.test.ts` | 4 | done | `memory::notebook::commands` (recorded calls) |
| `memory-notebook-form-model.test.ts` | 26 | done | `memory::notebook::drafts`, `memory::notebook::warnings` (recorded calls) |
| `memory-notebook-forms-tui.test.tsx` | 66 | done | `ot-tui` `tests::memory`; what the store refuses, warns about and counts: `ot-core` `memory::notebook` |
| `memory-notebook-lifecycle.test.ts` | 13 | done | `ot-core/tests/memory.rs`. Dropped: who imports the admin handle; the model-facing trait and tool have no write |
| `memory-notebook-pack-tier.test.ts` | 2 | done | `memory::notebook::pack` (recorded calls) |
| `memory-notebook-read-tool.test.ts` | 19 | done | `ot-core/tests/memory.rs` |
| `memory-notebook-recall.test.ts` | 50 | done | `ot-core/tests/memory.rs`, `memory::notebook::{ledger, pack}` |
| `memory-notebook-render.test.ts` | 23 | done | `memory::render` (recorded calls) |
| `memory-notebook-topics.test.ts` | 10 | done | `memory::notebook::topics` (recorded calls) |
| `memory-notebook-tui.test.tsx` | 29 | done | `ot-tui` `tests::memory`; `ot-core` `memory::notebook`, `tests/memory.rs` |
| `memory-policy.test.ts` | 15 | done | the policy table became the return types of `ot-memory` `Gate`: no read of a decision exists to be denied; `ot-core/tests/memory.rs` |
| `memory-redaction-agent.test.ts` | 23 | done | `ot-core/tests/memory.rs`, `ot-core/tests/agent`, `memory::redaction` (recorded calls) |
| `memory-redaction.test.ts` | 27 | done | `memory::redaction` (recorded calls), `ot-core/tests/memory.rs` |
| `memory-store-concurrency.test.ts` | 7 | done | `ot-memory` `open` |
| `memory-store-constraints.test.ts` | 11 | done | `ot-memory` `constraints` |
| `memory-store-decisions.test.ts` | 9 | done | `ot-memory` `decisions` |
| `memory-store-lessons.test.ts` | 6 | done | `ot-memory` `lessons` |
| `memory-store-open.test.ts` | 15 | done | `ot-memory` `open`, `read_only` (the store 0.7.0 wrote) |
| `memory-store-presence.test.ts` | 4 | done | `ot-core/tests/memory.rs` |
| `memory-store-read-only.test.ts` | 9 | done | `ot-memory` `read_only`, `ot-core/tests/memory.rs` |
| `memory-store-text.test.ts` | 10 | done | `ot-memory` `text` (recorded calls) |
| `memory-store-theses.test.ts` | 13 | done | `ot-memory` `theses`, `subjects` |
| `memory.test.ts` | 7 | done | `memory::settings`, `ot-core/tests/agent`. Dropped: the hook bus (nothing registered a hook) |
| `mentions.test.ts` | 14 | done | `mentions` (recorded calls), `mentions::attach` |
| `model-filter.test.ts` | 4 | done | `ot-llm` `providers` |
| `model-pick.test.ts` | 6 | done | `ot-core` `subagents::pick` (recorded calls) |
| `model-picker.test.tsx` | 18 | done | `ot-tui` `tests::panels`; `ot-core` `model_prefs` |
| `native-deferral.test.ts` | 8 | done | `tools::native_deferral`, `agent::offer`, `agent::call`, `ot-llm/tests/providers.rs` |
| `net-dates.test.ts` | 4 | done | `tools::net_dates` (recorded calls) |
| `notify.test.ts` | 8 | done | `ot-tui` `notify`; `low` and `medium` priorities dropped: nothing used them |
| `npm-registry.test.ts` | 5 | done | `xtask` `registry` |
| `npm.test.ts` | 2 | done | `xtask` `npm`; the launcher runs in `package.yml` |
| `office.test.ts` | 10 | done | `fs::office`, `tools::fs::read` |
| `opencode-headers.test.ts` | 6 | done | `ot-llm/tests/providers.rs` (`gateways_get_the_conversation`), `ot-core/tests/agent`, `ot-eval/tests/runs.rs` |
| `openrouter-attribution.test.ts` | 2 | done | `ot-llm` `tests/providers.rs` |
| `openrouter-messages.test.ts` | 6 | done | `ot-llm` `providers`, `tests/providers.rs`; whole turns in `ot-core/tests/agent/claude.rs` |
| `openrouter-routing.test.ts` | 8 | done | `ot-llm` `routing`, `tests/providers.rs`; `ot-core` `chat`; `ot-eval/tests/runs.rs` |
| `openrouter-session.test.ts` | 4 | done | `ot-llm` `tests/providers.rs` |
| `operand-note.test.ts` | 9 | done | `turn::operands` (recorded calls) |
| `paths.test.ts` | 2 | done | `Home` is passed explicitly, so a changed variable cannot be missed; each has its own catalog (`ot-llm` `catalog`) |
| `permission.test.ts` | 12 | done | `permission::gate`, `permission::mode`, `tools::run` |
| `print.test.ts` | 9 | done | `opentrading/tests/print.rs` |
| `profile-read.test.ts` | 17 | done | `profile`, `timed` |
| `prompt-gate.test.ts` | 14 | done | `prompt::gate` (recorded calls) |
| `prompt-history.test.ts` | 4 | done | `ot-tui` `prompt::history` |
| `prompt-parts.test.ts` | 4 | done | `ot-tui` `prompt` |
| `prompt-pills.test.tsx` | 6 | done | `ot-tui` `prompt`, `ui::editor`, `prompt::burst`: a pill is one letter, so it is never cut |
| `prompt.test.ts` | 22 | done | `prompt::*`: whole prompts equal 0.7.0 |
| `provider-requests.test.ts` | 2 | done | `ot-llm` `wire::gemini`, `ot-eval/tests/runs.rs` (requests counted at the provider). Dropped: the listener, there is none |
| `public-scrub.test.ts` | 1 | done | `xtask` `repo` (`nothing_private_in_the_tree`) |
| `read-result-on-mention.test.ts` | 4 | done | `agent::offer`, `tools::builtin` |
| `refs-byte-cap.test.ts` | 2 | done | `tools::results` |
| `release.test.ts` | 5 | done | `xtask` `main`; the workflows are read through by hand and by a build-only run |
| `renamed-tools.test.ts` | 5 | done | `tools::renamed`, `agent::call`, `subagents::types` |
| `request-cap.test.ts` | 2 | done | `agent::budget`, `tests/agent/limits.rs` |
| `result-files.test.ts` | 6 | done | `tools::results`, `ot-core/tests/runtime.rs` |
| `resume-gaps.test.tsx` | 3 | done | `session::load`, `ot-tui` `chat::rows` |
| `retry-google.test.ts` | 3 | done | `ot-llm` `retry`, `tests/providers.rs` (`gemini_quotas_and_waits`, `cancel_ends_a_stream`) |
| `retry.test.ts` | 12 | done | `ot-llm` `retry` |
| `routing-eval.test.ts` | 3 | done | `ot-eval/tests/routing.rs`; every figure equals that of 0.7.0 |
| `safe-write.test.ts` | 5 | done | `ot-base/tests/files.rs`, `ot-core/tests/stores.rs` |
| `scratch-size.test.ts` | 6 | done | `fs::scratch` (recorded calls), `ot-tui` `tests::chatting` |
| `scratch.test.ts` | 11 | done | `fs::{scratch,safety}`, `ot-core/tests/runtime.rs` |
| `scroll.test.tsx` | 8 | done | `ot-tui` `tests::prompting`, `tests::panels`; the renderer's idle cases dropped with OpenTUI |
| `session-export.test.ts` | 7 | done | `session::export` |
| `session-images.test.ts` | 6 | done | `session::images`, `session::load`. New: pictures sent as `file` parts are kept too |
| `session-redact.test.ts` | 18 | done | `session::load`, `session::write`, `memory::redaction` |
| `session-tools.test.ts` | 2 | done | `tools::sessions`, `tools::doctor` |
| `session-write.test.ts` | 39 | done | `session::write`, `ot-tui` `tests::chatting` (what the screen says of a receipt). Races between async writes do not apply: writes hold a lock |
| `session.test.ts` | 18 | done | `session::*`; a 0.7.0 session reads the same |
| `shell-compute-intent.test.ts` | 8 | done | `tools::shell::math` (recorded calls) |
| `shell-listing.test.ts` | 15 | done | `tools::shell::listing`, `ot-core/tests/runtime.rs` |
| `shell-math-agents.test.ts` | 2 | done | `tools::shell`, `subagents::types` |
| `shell-math-labels.test.ts` | 9 | done | `tools::shell::math` (recorded calls) |
| `shell-math.test.ts` | 14 | done | `tools::shell::{math,run}` (recorded calls), `ot-core/tests/runtime.rs` |
| `shell-sandbox.test.ts` | 18 | done | `tools::shell::sandbox`, `args`, `ot-core/tests/runtime.rs` |
| `shell.test.ts` | 12 | done | `tools::shell::{command,run}`, `ot-core/tests/runtime.rs` (Windows runs PowerShell in CI) |
| `skill-lint.test.ts` | 10 | done | `skills::loader` |
| `skills.test.ts` | 23 | done | `skills::*`, `tools::builtin` |
| `spawn-console.test.ts` | 1 | done | `ot-base` `process` starts every program without a console window |
| `stop-gate.test.ts` | 49 | done | `turn::stop_gate` (recorded calls), `tests/agent/recovery.rs` |
| `stream-view.test.ts` | 8 | done | `ot-tui` `ui::stream` |
| `structured-output.test.ts` | 16 | done | `ot-core/tests/agent/subagents.rs`, `ot-core/tests/desk.rs`. Dropped: a schema with a transform |
| `subagent-brief.test.ts` | 3 | done | `subagents::brief` (recorded calls) |
| `subagent-limiter.test.ts` | 6 | done | `subagents::limiter`, `subagents::result`, `notices` (recorded calls) |
| `subagent-session-tools.test.ts` | 3 | done | `ot-core/tests/agent/subagents.rs` |
| `subagent.test.ts` | 33 | done | `ot-core/tests/agent/subagents.rs`, `subagents::{pick, result}` (recorded calls), `ot-core/tests/auto` (the handoff review) |
| `table-cap.test.ts` | 8 | done | `tools::table_cap` (recorded calls) |
| `temp-helper.test.ts` | 2 | dropped | A helper of the old tests |
| `title.test.ts` | 4 | done | `session::title`; `ot-llm` `effort` covers the room for reasoning |
| `toast.test.tsx` | 1 | done | `ot-tui` `notify`, `tests::panels` |
| `todos.test.ts` | 9 | done | `tools::todos`, `tools::builtin`, `tests/agent/answers.rs` |
| `tool-desc-lint.test.ts` | 5 | done | `ot-core/tests/lint.rs` |
| `tool-errors.test.ts` | 4 | done | `tools::errors`, `tools::input`, `tests/agent/loop_basics.rs` |
| `tool-label.test.ts` | 4 | done | `tools::label` |
| `tool-nudge.test.ts` | 8 | done | `agent::offer`, `agent::shape` (recorded calls) |
| `tool-outcome.test.ts` | 13 | done | `tools::outcome`, `turn::failures` (recorded calls) |
| `tool-output.test.ts` | 4 | done | `tools::run`, `tools::registry` |
| `tool-search-defaults.test.ts` | 2 | done | `agent::offer`, `ot-core/tests/lint.rs` (`what_is_kept_back_and_what_a_search_finds`) |
| `tool-search.test.ts` | 20 | done | `tools::search`, `tools::builtin`, `tests/agent/tools.rs` |
| `tools.test.ts` | 14 | done | `tools::run`, `tools::registry`, `tools::builtin` |
| `transcript-view.test.ts` | 5 | done | `ot-tui` `chat`, `tests::chatting` |
| `tui-approval.test.tsx` | 3 | done | `ot-tui` `tests::turns` |
| `tui-ask.test.tsx` | 9 | done | `ot-tui` `tests::chatting`, `tests::prompting` |
| `tui-compact.test.tsx` | 9 | done | `ot-tui` `tests::chatting`; `ot-core` `compact` |
| `tui-config.test.tsx` | 11 | done | `ot-tui` `tests::panels` |
| `tui-desk.test.tsx` | 9 | done | `ot-tui` `tests::agents`; `ot-core` `tests/desk.rs` |
| `tui-keep-place.test.tsx` | 12 | done | `ot-tui` `tests::chatting` |
| `tui-layout.test.tsx` | 4 | done | `ot-tui` `tests::prompting` |
| `tui-mcp.test.tsx` | 9 | done | `ot-tui` `tests::panels`, `commands` |
| `tui-prompt-paste.test.tsx` | 11 | done | `ot-tui` `tests::prompting`, `external`, `prompt::image` |
| `tui-prompt.test.tsx` | 11 | done | `ot-tui` `tests::prompting`, `ui::editor` |
| `tui-sessions.test.tsx` | 8 | done | `ot-tui` `tests::panels`, `tests::turns` |
| `tui-start.test.tsx` | 17 | done | `ot-tui` `tests::prompting`, `tests::panels`, `tests::turns`; `scripts/dev/tui-start.py` |
| `tui-subagents.test.tsx` | 8 | done | `ot-tui` `tests::agents`, `tests::turns` |
| `tui-thinking.test.tsx` | 10 | done | `ot-tui` `tests::chatting` |
| `tui-turns.test.tsx` | 24 | done | `ot-tui` `tests::turns`, `tests::chatting`; `ot-core` `tests/agent` |
| `turn-hold-tui.test.tsx` | 15 | done | `ot-tui` `tests::chatting`; `ot-core` `memory::binding` |
| `ui-text.test.ts` | 3 | done | `ot-tui` `ui::text` |
| `update.test.ts` | 12 | done | `ot-core` `update`, `opentrading` `update`; 0.7.0 updating itself to this build was tried by hand on Linux and Windows |
| `watchlist-create.test.ts` | 1 | done | `tools::watchlist` |
| `watchlist-local.test.ts` | 8 | done | `tools::watchlist::store`; locks between processes in `ot-base/tests/lock.rs` |
| `web-hosted-search.test.ts` | 1 | done | `tools::web::hosted` |
| `web-native.test.ts` | 4 | done | `tools::web::side`, `ot-llm` `effort` |
| `web-quota.test.ts` | 5 | done | `tools::web::side` |
| `web-tools.test.ts` | 30 | done | `tools::web::*` |

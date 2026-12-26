# Where each old test went

Every test file of the TypeScript build (0.7.0) and the Rust tests that replace it. A row is done only when
its cases exist in Rust, or the reason they do not apply is given here.

| Old file | Tests | Status | Rust |
| --- | --- | --- | --- |
| `activity.test.tsx` | 8 | pending | |
| `agent-panel.test.tsx` | 4 | pending | |
| `agent-tools.test.ts` | 2 | pending | |
| `agent.test.ts` | 128 | pending | |
| `agents.test.ts` | 5 | pending | |
| `anthropic-cache.test.ts` | 9 | pending | |
| `approval-web.test.tsx` | 2 | pending | |
| `ask.test.ts` | 6 | pending | |
| `attention.test.ts` | 6 | pending | |
| `auto-mode.test.ts` | 34 | pending | |
| `bundle.test.ts` | 6 | pending | |
| `bypass.test.ts` | 5 | pending | |
| `cache-expiry.test.tsx` | 4 | pending | |
| `card-autosave.test.ts` | 4 | pending | |
| `catalog-cache.test.ts` | 2 | done | `ot-llm` `catalog` |
| `catalog-refresh.test.ts` | 7 | done | `ot-llm` `catalog` |
| `chart-refs.test.ts` | 16 | pending | |
| `chart-ui.test.tsx` | 17 | pending | |
| `chart-units.test.ts` | 14 | pending | |
| `chart.test.ts` | 16 | pending | |
| `chat-cli.test.ts` | 2 | pending | |
| `cli-args.test.ts` | 11 | partly | `opentrading` `args`, `tests/print.rs`; self-check with phase 8. Bun shim, bunfig and Solid cases dropped: no Bun |
| `clipboard.test.ts` | 5 | pending | |
| `clock.test.ts` | 3 | pending | |
| `command-aliases.test.ts` | 5 | pending | |
| `compact.test.ts` | 28 | pending | |
| `config-save.test.ts` | 3 | done | `ot-base/tests/files.rs` |
| `context-dialog.test.tsx` | 11 | pending | |
| `context-report.test.ts` | 15 | pending | |
| `denial.test.ts` | 15 | pending | |
| `describe-error.test.ts` | 4 | done | `ot-core` `chat` |
| `desk-engine.test.ts` | 39 | pending | |
| `desk-eval.test.ts` | 9 | pending | |
| `desk-mcp-recovery.test.ts` | 4 | pending | |
| `desk-playbooks.test.ts` | 20 | pending | |
| `desk-tool.test.ts` | 9 | pending | |
| `desk-wire.test.ts` | 1 | pending | |
| `dev-launch.test.ts` | 4 | pending | |
| `effort.test.ts` | 29 | partly | `ot-llm` `effort`, `tests/providers.rs`; frontmatter, subagent and desk effort with phase 6 |
| `empty-answer.test.ts` | 2 | pending | |
| `enter-grace.test.ts` | 1 | pending | |
| `envelope.test.ts` | 7 | pending | |
| `estimate-request.test.ts` | 2 | pending | |
| `eval-approvals.test.ts` | 4 | pending | |
| `eval-cassette.test.ts` | 6 | pending | |
| `eval-failure-scenario.test.ts` | 2 | pending | |
| `eval-failure-thresholds.test.ts` | 3 | pending | |
| `eval-runner.test.ts` | 27 | pending | |
| `eval-score.test.ts` | 26 | pending | |
| `eval-shell-metrics.test.ts` | 13 | pending | |
| `evidence.test.ts` | 16 | pending | |
| `figures-decimals.test.ts` | 2 | pending | |
| `file-index.test.ts` | 6 | pending | |
| `file-links.test.tsx` | 9 | pending | |
| `file-lock.test.ts` | 17 | partly | `ot-base/tests/lock.rs`. Missing: a lock unreadable for a moment (R25), a failed lock write (R26), a refresh between check and removal (review 2 #6), and the Windows cases; they need a way to make one disk call fail |
| `file-tool-hints.test.ts` | 8 | pending | |
| `finance-v46-update.test.ts` | 5 | pending | |
| `financial-source.test.ts` | 9 | pending | |
| `folder-trust.test.ts` | 3 | pending | |
| `fs-tools.test.ts` | 21 | pending | |
| `fs-write.test.ts` | 15 | pending | |
| `handbook-links.test.ts` | 1 | pending | |
| `harness-marks.test.ts` | 3 | pending | |
| `history-shape.test.ts` | 6 | pending | |
| `idle-compact.test.ts` | 2 | pending | |
| `image-routing.test.ts` | 2 | pending | |
| `install-script.test.ts` | 5 | pending | |
| `install-scripts.test.ts` | 4 | pending | |
| `loop-failures.test.ts` | 21 | pending | |
| `loop-guard.test.ts` | 3 | pending | |
| `machine-profile.test.ts` | 6 | pending | |
| `markdown.test.tsx` | 2 | pending | |
| `markup.test.ts` | 13 | pending | |
| `mcp-breaker.test.ts` | 12 | pending | |
| `mcp-client-version.test.ts` | 1 | pending | |
| `mcp-errors.test.ts` | 7 | pending | |
| `mcp-prompts.test.ts` | 1 | pending | |
| `mcp-real-results.test.ts` | 2 | pending | |
| `mcp-remote.test.ts` | 44 | pending | |
| `mcp-schema.test.ts` | 8 | pending | |
| `mcp.test.ts` | 15 | pending | |
| `memory-binding-agent.test.ts` | 25 | pending | |
| `memory-binding.test.ts` | 39 | pending | |
| `memory-cards-agent.test.ts` | 4 | pending | |
| `memory-cards-block.test.ts` | 15 | pending | |
| `memory-cards-session.test.ts` | 3 | pending | |
| `memory-history-blocks.test.ts` | 15 | pending | |
| `memory-notebook-admin-write.test.ts` | 43 | pending | |
| `memory-notebook-agent.test.ts` | 8 | pending | |
| `memory-notebook-commands.test.ts` | 4 | pending | |
| `memory-notebook-form-model.test.ts` | 26 | pending | |
| `memory-notebook-forms-tui.test.tsx` | 66 | pending | |
| `memory-notebook-lifecycle.test.ts` | 13 | pending | |
| `memory-notebook-pack-tier.test.ts` | 2 | pending | |
| `memory-notebook-read-tool.test.ts` | 19 | pending | |
| `memory-notebook-recall.test.ts` | 50 | pending | |
| `memory-notebook-render.test.ts` | 23 | pending | |
| `memory-notebook-topics.test.ts` | 10 | pending | |
| `memory-notebook-tui.test.tsx` | 29 | pending | |
| `memory-policy.test.ts` | 15 | pending | |
| `memory-redaction-agent.test.ts` | 23 | pending | |
| `memory-redaction.test.ts` | 27 | pending | |
| `memory-store-concurrency.test.ts` | 7 | pending | |
| `memory-store-constraints.test.ts` | 11 | pending | |
| `memory-store-decisions.test.ts` | 9 | pending | |
| `memory-store-lessons.test.ts` | 6 | pending | |
| `memory-store-open.test.ts` | 15 | pending | |
| `memory-store-presence.test.ts` | 4 | pending | |
| `memory-store-read-only.test.ts` | 9 | pending | |
| `memory-store-text.test.ts` | 10 | pending | |
| `memory-store-theses.test.ts` | 13 | pending | |
| `memory.test.ts` | 7 | pending | |
| `mentions.test.ts` | 14 | pending | |
| `model-filter.test.ts` | 4 | done | `ot-llm` `providers` |
| `model-pick.test.ts` | 6 | pending | |
| `model-picker.test.tsx` | 18 | pending | |
| `native-deferral.test.ts` | 8 | partly | `ot-llm` `providers`: which models; the rest with phase 4 |
| `net-dates.test.ts` | 4 | pending | |
| `notify.test.ts` | 8 | pending | |
| `npm-registry.test.ts` | 5 | pending | |
| `npm.test.ts` | 2 | pending | |
| `office.test.ts` | 10 | pending | |
| `opencode-headers.test.ts` | 6 | partly | `ot-llm` `tests/providers.rs`; every entry point setting the id with phase 3 |
| `openrouter-attribution.test.ts` | 2 | done | `ot-llm` `tests/providers.rs` |
| `openrouter-messages.test.ts` | 6 | partly | `ot-llm` `providers`, `tests/providers.rs`; whole turns with phase 3 |
| `openrouter-routing.test.ts` | 8 | partly | `ot-llm` `routing`, `tests/providers.rs`; `ot-core` `chat`; eval with phase 8 |
| `openrouter-session.test.ts` | 4 | done | `ot-llm` `tests/providers.rs` |
| `operand-note.test.ts` | 9 | pending | |
| `paths.test.ts` | 2 | partly | `Home` is passed explicitly, so a changed variable cannot be missed. Missing: one catalog per data folder (`ot-llm`) |
| `permission.test.ts` | 12 | pending | |
| `print.test.ts` | 9 | pending | |
| `profile-read.test.ts` | 17 | pending | |
| `prompt-gate.test.ts` | 14 | pending | |
| `prompt-history.test.ts` | 4 | pending | |
| `prompt-parts.test.ts` | 4 | pending | |
| `prompt-pills.test.tsx` | 6 | pending | |
| `prompt.test.ts` | 22 | pending | |
| `provider-requests.test.ts` | 2 | pending | |
| `public-scrub.test.ts` | 1 | pending | |
| `read-result-on-mention.test.ts` | 4 | pending | |
| `refs-byte-cap.test.ts` | 2 | pending | |
| `release.test.ts` | 5 | pending | |
| `renamed-tools.test.ts` | 5 | pending | |
| `request-cap.test.ts` | 2 | pending | |
| `result-files.test.ts` | 6 | pending | |
| `resume-gaps.test.tsx` | 3 | pending | |
| `retry-google.test.ts` | 3 | partly | `ot-llm` `retry`; through a whole turn with phase 3 |
| `retry.test.ts` | 12 | done | `ot-llm` `retry` |
| `routing-eval.test.ts` | 3 | pending | |
| `safe-write.test.ts` | 5 | partly | `ot-base/tests/files.rs`. Missing: MCP secrets and trust, folder trust, model prefs, permission rules (their modules come later) |
| `scratch-size.test.ts` | 6 | pending | |
| `scratch.test.ts` | 11 | pending | |
| `scroll.test.tsx` | 8 | pending | |
| `session-export.test.ts` | 7 | pending | |
| `session-images.test.ts` | 6 | pending | |
| `session-redact.test.ts` | 18 | pending | |
| `session-tools.test.ts` | 2 | pending | |
| `session-write.test.ts` | 39 | pending | |
| `session.test.ts` | 18 | pending | |
| `shell-compute-intent.test.ts` | 8 | pending | |
| `shell-listing.test.ts` | 15 | pending | |
| `shell-math-agents.test.ts` | 2 | pending | |
| `shell-math-labels.test.ts` | 9 | pending | |
| `shell-math.test.ts` | 14 | pending | |
| `shell-sandbox.test.ts` | 18 | pending | |
| `shell.test.ts` | 12 | pending | |
| `skill-lint.test.ts` | 10 | pending | |
| `skills.test.ts` | 23 | pending | |
| `spawn-console.test.ts` | 1 | pending | |
| `stop-gate.test.ts` | 49 | pending | |
| `stream-view.test.ts` | 8 | pending | |
| `structured-output.test.ts` | 16 | pending | |
| `subagent-brief.test.ts` | 3 | pending | |
| `subagent-limiter.test.ts` | 6 | pending | |
| `subagent-session-tools.test.ts` | 3 | pending | |
| `subagent.test.ts` | 33 | pending | |
| `table-cap.test.ts` | 8 | pending | |
| `temp-helper.test.ts` | 2 | pending | |
| `title.test.ts` | 4 | pending | |
| `toast.test.tsx` | 1 | pending | |
| `todos.test.ts` | 9 | pending | |
| `tool-desc-lint.test.ts` | 5 | pending | |
| `tool-errors.test.ts` | 4 | pending | |
| `tool-label.test.ts` | 4 | pending | |
| `tool-nudge.test.ts` | 8 | pending | |
| `tool-outcome.test.ts` | 13 | pending | |
| `tool-output.test.ts` | 4 | pending | |
| `tool-search-defaults.test.ts` | 2 | pending | |
| `tool-search.test.ts` | 20 | pending | |
| `tools.test.ts` | 14 | pending | |
| `transcript-view.test.ts` | 5 | pending | |
| `tui-approval.test.tsx` | 3 | pending | |
| `tui-ask.test.tsx` | 9 | pending | |
| `tui-compact.test.tsx` | 9 | pending | |
| `tui-config.test.tsx` | 11 | pending | |
| `tui-desk.test.tsx` | 9 | pending | |
| `tui-keep-place.test.tsx` | 12 | pending | |
| `tui-layout.test.tsx` | 4 | pending | |
| `tui-mcp.test.tsx` | 9 | pending | |
| `tui-prompt-paste.test.tsx` | 11 | pending | |
| `tui-prompt.test.tsx` | 11 | pending | |
| `tui-sessions.test.tsx` | 8 | pending | |
| `tui-start.test.tsx` | 17 | pending | |
| `tui-subagents.test.tsx` | 8 | pending | |
| `tui-thinking.test.tsx` | 10 | pending | |
| `tui-turns.test.tsx` | 24 | pending | |
| `turn-hold-tui.test.tsx` | 15 | pending | |
| `ui-text.test.ts` | 3 | pending | |
| `update.test.ts` | 12 | pending | |
| `watchlist-create.test.ts` | 1 | pending | |
| `watchlist-local.test.ts` | 8 | pending | |
| `web-hosted-search.test.ts` | 1 | pending | |
| `web-native.test.ts` | 4 | pending | |
| `web-quota.test.ts` | 5 | pending | |
| `web-tools.test.ts` | 30 | pending | |

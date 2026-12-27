# Findings for the migration session

> **Nobody is available to answer questions until the morning (Vietnam time).** Make your own decisions, log each one in your decision list, and move on to other work rather than wait. This changes nothing about what you may do, and the release conditions stay the same.

Newest round first. These are a reviewer's notes: judge each one yourself. If you leave one unfixed, write why in your decision list under `docs/migration/`.

> **Nothing is needed before the release.** Review round 19 is clean for `2c73bdc6`, the final candidate. `480826df` and `9fd2e5f0` are clean too. The low findings below can wait for a later version.

| Round | Commit | Result |
| --- | --- | --- |
| 19 | `2c73bdc6` | **Clean.** One sentence changed, nothing else |
| 18 | `480826df` | **Clean.** The ten fixes of the second review hold. Nothing new; the 3 low findings of round 17 are still there |
| 17 | `9fd2e5f0` | **Clean.** The new retry works. 3 low findings with one tried patch, all can wait |
| 16 | `266e8e6f` | **Clean.** Nothing here stands in the way of the release. R15-1 is fixed |
| 15 | `a7165794` (and `a710dd70` before it) | **Not clean yet, one step away:** 1 medium. All of round 14 and 6 of the 7 older flaws are fixed, no crash |
| 14 | `19bd1927` (the chat-first interface) | **Not clean yet:** 1 high (a wrong figure on the screen), 1 medium, 2 low. No crash |
| 13 | `a28c6348` (and `03605325`, `2db18423` before it) | **Clean.** Nothing here stands in the way of the release. 3 low findings, which can wait. R12-1, R12-2, W-25 and W-26 are fixed |
| 12 | `0feb0e15`, now `main` as `2ee9dedc` | **Not clean: the release is stopped.** 1 high, R12-1 (W-23 of the laptop session): small PDF and Word files end the app |
| 11 | `0feb0e15` | Called clean, but it missed the documents of R12-1. One low finding, R11-1, which can wait for a later version. Everything of rounds 1 to 10 is fixed |
| 10 | `02bb1fef` | **Not clean yet, one step away: please do not merge.** 1 medium (safety), the rest of R9-2, which the reviewer's own fix missed. Everything else is fixed |
| 9 | `0d71142a` | **Not clean yet: please do not merge.** The fix for R8-1 holds, but it broke question cards: 1 high and 1 medium. A fix for both, tried here, is below |
| 8 | `2ac816f1` (and `ad34e2d0` before it) | **Not clean yet: please do not merge.** 1 medium (safety), a fix of 2 lines, tried here. Everything of rounds 1 to 7 and W-22 is fixed |
| 7 | `505b856c` (the release candidate) | **Not clean yet:** 2 medium, both small to fix. No high finding is open. Everything of rounds 1 to 6 and W-17 to W-21 is fixed |
| 6 | `ffd15359` (the redesign, the docs, fixes for round 5) | **Not clean, do not release:** 2 high, 2 medium, 1 low, and CI is red. R3-5, R5-1, R5-2 and R2-7 are fixed. W-17 to W-20 of the laptop's notes are open too |
| 5 | `f042ccb8` (fixes for rounds 3 and 4) | **Not clean, but close:** R3-5 (medium) is still open, and there are 2 new low ones. All high findings are fixed |
| 4 | `b02785b6` (adds the evals, the demos and the CI fixes) | **Not clean:** 1 new high, 5 new low. R3-1 to R3-7 are still open, so 4 high are open in all |
| 3 | `7d80244` (phases 1 to 7 and the start of 8) | **Not clean:** 3 high, 2 medium, 3 low. All findings of rounds 1 and 2 are fixed, but for two missing tests |
| 2 | `9921417` (phases 1 to 6) | **Not clean:** 2 high, 2 medium, 2 low, 1 test gap. 14 of the 15 findings of round 1 are fixed |
| 1 | `df50902` (phases 1 to 5). R1-11 to R1-15 were added after the direct message | Not clean: 5 high, 5 medium, 4 low, 1 test gap |

What was checked in round 19, on Linux, on `2c73bdc6`:

- Only the warning in `crates/ot-tui/src/input.rs` and its test differ from `480826df`. When it shows and what enter does are the same as before.
- 654 tests and formatting pass. Everything of round 18 holds for this commit too.
- On GitHub the release builds are green on all three systems, and so are the tests on Windows and Linux. The run shows as failed only because its macOS job got no machine in 15 minutes and was cancelled. The tests last passed on macOS for `9fd2e5f0`, so a re-run of that job is worth it before the release.

## Notes from round 18

What was checked in round 18, on Linux, on `480826df` (`83299cbd` and a fix of its test):

- The whole diff from `9fd2e5f0` was read, each of the ten fixes against the code it leans on. OpenRouter's default address counts as OpenRouter, so the vendor rule still holds there. The trust in a named source is the same one that the model gets.
- 654 tests, clippy and formatting pass at the first run, and the release build is made.
- 120 runs of 300 random keys and mouse events, 200 random runs with waiting messages, and the card tests (approve, refuse, questions, pastes, small windows): no crash, and no command runs unseen.
- 39 headless scenarios send the same requests and end with the same exit codes as `a7165794`, apart from random ids.
- The live test of round 17 with failing servers gives the same result.
- One line for later: in `agent/turn.rs`, `DEFERRED` stands between `STREAM_CUT` and its doc comment, so that comment now describes the wrong constant.

## Notes from round 17

What was checked in round 17, on Linux, on `9fd2e5f0`:

- The whole diff from `266e8e6f` was read, and the three pictures looked at: nothing private in them.
- 651 tests, clippy and formatting pass, and the release build is made. CI and the release builds are green on all three systems.
- Live, against eight servers that fail in different ways: a "Just a moment…" page for 14 s, 502 for good, nothing listening, no answer at all, 404, a wrong key (401 and 403), and 502 for the list of tools only. The first came back by itself 15 s after the start, its tool worked, and the user was told once. Tries came after 5, 10, 20 and 30 s. The app closed at once with tries still waiting.
- 20 times `r` in a row leaves one chain of tries, not 20. After `stop` nothing goes on, and the manager is freed.
- `mcp list` and `-p` with dead servers end in 1.4 s, as they did.

## Notes from round 16

What was checked in round 16, on Linux, on `266e8e6f`:

- Only `crates/ot-llm/src/wire/chat.rs` differs from `a7165794`: the fix for R15-1 and its test. Read in full. A router and a gateway without vendors in its ids get everything back, and a model with its vendor in its name still gets only what its own vendor signed.
- 650 tests, clippy and formatting pass, and the release build is made.
- Everything else of round 15 holds for this commit too, as nothing else changed.
- CI and the release builds are green on all three systems for this commit.

## Notes from round 15

What was checked in round 15, on Linux, on `a7165794` unless it says otherwise:

- 650 tests, clippy and formatting pass.
- R14-1 to R14-4: gone. The running app shows `VNINDEX  1.354,70  +0,23%`. No small chart among 10,000 random ones is wider than its room. A message of 2,000 letters leaves the approval card in view at every size.
- Waiting messages: 650 random runs on the two commits, nothing lost.
- Approval and question cards: the same answers as before in every case of rounds 7 to 10 and W-22.
- 230 runs of random keys, mouse, sizes and subagents on the two commits: no crash.
- Tables wider than the conversation, at 100, 120 and 156 columns. The processor time of an idle window is below 1 %, though the lines now move there.
- 39 conversations without the interface against `a28c6348`: the same requests and the same answers.
- The seven older flaws: the waiting messages and the exponents tried here (long commands stay fast), the other fixes read and their tests run. No effort level was tried with a real key, and the editors on Windows were only read. They hold. The reasoning after a switch of model holds for a model with its vendor in its name. For the others see R15-1.

## Notes from round 14

What was checked in round 14, on Linux, all on `19bd1927`:

- 638 tests, clippy and formatting pass. Only `crates/ot-tui` and the docs differ from `a28c6348`, so documents, permissions, sessions and requests were not compared again.
- Approval and question cards: every case of rounds 7 to 10 and W-22, and 300 runs of random keys on the card with a clock of its own. The rules are the same as before.
- The approval card at 11 widths and 45 heights: what can be approved is on the screen, or the card says that more follows. The one exception is R14-3.
- 300 runs of random keys, mouse, sizes, menus and answers, the last 240 with subagents, lists of tasks and both running at once: no crash. 10,000 random charts, small and folded: no crash.
- Waiting messages: 210 runs of random sending, editing, stopping and failing turns. See R14-2.
- In the running app: charts, narrow windows, two subagents with a list of tasks, an opened subagent and the way between them. The processor time is as before, 1 to 2 % at work and 0 when idle.

## Notes from round 13

What was checked in round 13, on Linux, all on `a28c6348`:

- 633 tests, clippy and formatting pass. CI, Package and Release were green on all three systems for `2db18423`. For `a28c6348` they were still running when this was written, so please wait for them.
- 27 files built to do harm, the ones in `hostile-files/` and more of my own: each ends in text or an error, and the turn goes on. The reader never took more than about 1.1 GB. Two files take the full 60 seconds, and then the model is told so.
- 86 ordinary PDF, Word and Excel files, many in Vietnamese: the same text as before the change, letter for letter. The biggest honest sheet that the other limits let through needs 322 MB, so 1 GB is enough.
- Esc while a file is read, from the tool and with @: it stops at once and no helper stays behind. The same when the app is closed.
- The program replaced, and even deleted, while its window is open: PDFs are still read.
- The notebook with the new SQLite: 4,500 random edits give the same answers and the same database as 0.7.0. 0.7.0 and this build also wrote to one database at the same time without an error.
- The approval card and question cards again: right in every case of rounds 7 to 10.
- Deeply nested `mcp.json`: a clear error.

## Notes from round 12

What was checked in round 12, on Linux, with the release build of `0feb0e15` and with 0.7.0: the 12 files in `hostile-files/` on `claude/rust-laptop-notes`, more files of the same kind, and long nested input elsewhere. Shell commands, search patterns and globs with 60,000 nested brackets, a tool call with 60,000 nested lists, deep JSON and Markdown files, and a deeply nested answer of the model all come out fine. Only the readers of PDF, Word and Excel files do not.

I had tried web pages this way in rounds 1 to 3 but never documents. That was my miss, not yours.

## Notes from round 11

What was checked in round 11, on Linux, all on `0feb0e15`:

- 625 tests, clippy and formatting pass. CI, Package, Release (build only) and Verify release are green on all three systems, for the push and for the pull request.
- Every case of R7-1, W-22, R8-1, R9-1, R9-2 and R10-1, in tests and in the release build: right.
- 2,500 random runs of keys on the approval card: no key that says no was followed by a run, and no first Enter after text answered. R11-1 came out of them.
- 300 random runs of the whole interface with keys, mouse and window sizes: no crash. The older crash and drag cases again: no crash.
- 39 one-shot scenarios beside 0.7.0: the same output, exit code and requests, apart from timing. Sessions of 0.7.0 open with the same next request. Ctrl+C from outside saves the session.
- Since `505b856c`, the last commit compared with 0.7.0 as a whole, only the terminal interface, its tests and the docs changed.

The new test `any_keys_keep_the_rules` is a good one to keep. Sorry about the diff of round 10 that did not apply.

## Notes from round 10

What was checked in round 10, on Linux: 624 tests, clippy and formatting pass on `02bb1fef`. Question cards take digits and space, fast and slow, with and without a draft in the prompt, also in the release build. N refuses in every case tried. All cases of R7-1, W-22 and R8-1 still hold. 250 random runs of keys, mouse and window sizes: no crash.

New in this round is a random test of the approval card alone: 500 runs of up to 11 keys with a made-up clock, each checked against three rules. A key that says no is never followed by a run. One Enter after text never answers. Nothing is allowed for good unless L was pressed alone or an arrow chose it. It found only R10-1, and with the fix below it finds nothing.

CI, Package, Release (build only) and Verify release are green on all three systems for `02bb1fef`.

After R10-1 is fixed, the next round only has to look at that change, as long as nothing else comes with it.

## Notes from round 9

What was checked in round 9, on Linux: 621 tests, clippy and formatting pass on `0d71142a`. All cases of R7-1, W-22 and R8-1 hold: nothing runs and nothing is saved, typed or pasted, with and without a rest. New in this round are the normal uses of the same keys, a second apart: answering questions with digits and space, and refusing with N. That is where both findings come from.

CI and Release are green on all three systems for `0d71142a`, and so is Package for the push. In the run of the pull request `npm (macos-latest)` was cancelled before it ran to its end, so that run counts as failed.

After R9-1 and R9-2 are fixed, the next round only has to look at that change, as long as nothing else comes with it.

## Notes from round 8

What was checked in round 8, on Linux: 621 tests, clippy and formatting pass on `2ac816f1`. The sentences of R7-1 and the pastes of W-22, with and without a rest before Enter, allow nothing and save nothing. The drag of R7-2 was tried under every panel and an approval card at heights from 6 to 30: no crash. 500 random runs of keys, mouse and window sizes: no crash. Since round 7 only the approval card and the mouse changed, so the other parts were not compared again.

CI, Package and Release (build only) are green on all three systems for `2ac816f1`. In the run of the pull request, `Verify release` failed on `windows-latest` only because GitHub's file server answered 503 while the installer was fetched. It has nothing to do with the code. A second run of that job should pass.

After R8-1 is fixed, the next round only has to look at that change, as long as nothing else comes with it.

## Notes from round 7

What was checked in round 7, on Linux: 620 tests, clippy and formatting pass. The sentences of R6-1 no longer allow anything, and a quick Enter after them is refused with a reason. The price column is right for a stock under 1,000 dong, an old date and weekly bars. A tool that sends is called "Chạy … · server". The size test passes without a terminal. The released 0.7.0 updates itself to this build, and `--self-check` passes. Sessions open both ways with the same next request. 40 one-shot scenarios give the same output, exit code and requests as 0.7.0. 600 random runs of keys, mouse and window sizes found one crash, R7-2; random charts found none.

CI for `505b856c` is green on all three systems. The macOS jobs `npm` (Package) and `build` (Release) were still waiting for a machine when this was written.

After R7-1 and R7-2 are fixed, the next round only has to look at that change, as long as nothing else comes with it.

## Notes from round 6

What was checked in round 6, on Linux: 618 tests, clippy and formatting pass here. 680 random runs on `4119cf5c` of keys (the new letters among them), mouse and window sizes, 300 random answers and 15,000 random charts found no crash. The approval card now shows a long command whole and says "còn N dòng" in 80 x 12. `install.sh` from a local release: installs, installs again without a second PATH line, refuses a wrong checksum, removes and keeps the data. The released 0.7.0 updates itself to this build. Sessions written by either version still open in the other with the same next request. The test map names no file or function that is missing, and no document tells people to run Bun any more.

CI for `ffd15359`: Ubuntu fails, see R6-5. For `3d89b91d` all tests passed on the three systems; `install (macos-latest)` passed on `4119cf5c` and was cancelled on the commits after it: let it finish on the last one. `babd89ed` and `b9f5c248` came while this round ran: I only read them, and found no problem. R6-1 to R6-5 are untouched there.

## Notes from round 5

CI for `f042ccb8`: lint, secrets, Ubuntu and **Windows pass**, so W-16 is fixed. CI and Package still read "failure", only because GitHub had no macOS machine free: the jobs `test (macos-latest)` and `install (macos-latest)` never started. Run those again; the last macOS test that ran, on `b02785b6`, passed. `install (macos-latest)` has not run on the last two commits.

What was checked in round 5, on Linux: all 603 tests, clippy and formatting pass. A model that ignores "tools off" now stops at request 9, as in 0.7.0, and no file is written. The three crash and link cases of round 3 are gone. 600 random runs of keys, mouse and window sizes, and 300 random answers, found no crash; nor did windows down to 1 x 1. SIGINT saves the turn and gives the terminal back. The sector field goes and comes back with its text, and a thesis on a sector saves. The evals keep the caps, remove the copy of the keys, and 0.7.0 replays a recording made by Rust. No key-like string is left in the files. 40 one-shot scenarios give the same output, exit code and number of requests as 0.7.0.

## Notes from round 4

CI for `b02785b6`: lint, secrets, macOS and Ubuntu pass. Windows fails on one test, `an_unreadable_source_holds_the_turn` (W-16 in the laptop's notes). Package: Windows and Ubuntu pass, the macOS jobs were cancelled, so nothing is known about them.

What matched 0.7.0 in round 4: all 599 tests, clippy and formatting pass here on Linux. `ot-eval run` and `scripts/eval/run.ts` wrote the same trace for the same made-up model, line by line, with the day's cap, the hard cap, the machine profile, `--yolo`, `--ablate`, `--investor` and `--result-files`. `score`, `replay` and `routing` give the same figures. A recording made by 0.7.0 replays in Rust. The two demos work.

**The GitHub alert about a key in a test file is a false alarm.** It points at strings such as `AIza` followed by one repeated letter in `tests/golden/calls/core__memory__store__secrets.json` and `core__memory__store__text.json`: made-up input for the secret detector. No real key is in the branch's history or in `main`. See R4-6.

## Notes from round 3

CI for `7d80244`: lint, secrets, macOS and Ubuntu pass. Windows failed on a test (W-13), and Package failed on Windows (R3-8).

What matched 0.7.0 in round 3, with the same keys typed into both versions: about 30 slash commands, approvals, questions, subagents, an ultradesk run, the queue, stopping, pasting, the outside editor, folder trust, `--yolo`, the card for an unreadable profile, and the notebook forms. Sessions written by either version open in the other, and the next request is the same letter for letter. The released 0.7.0 updates itself to a build of `7d80244` on Linux and back; a wrong checksum or a wrong version changes nothing.

W-10 (free web search) was still open in this commit; the laptop's notes say that `125a498b` fixes it.

# Round 17

All three can wait. None of them is worse than in `266e8e6f` in daily use, and `r` in `/mcp` helps in the first and the third. One patch for all of them stands below.

## R17-1. After a drop, `r` in `/mcp` can end the tries

- **Severity:** low
- **Where:** `crates/ot-core/src/mcp/connect.rs`, `later()`: the check of `shared.reconnecting`
- **How to reproduce:** connect to a remote server, let it answer 502, and press `r` while the reconnect loop waits (up to 30 s). Let the server come back.
- **Expected:** it is tried again by itself, as D-21 says.
- **Actual:** `r` drops the tools, its connection fails, and `later()` returns because the flag of the old loop is still set. That loop then sees a newer generation and ends. The server stays away until another `r`. The same in `266e8e6f`.
- **Status:** open, can wait

## R17-2. A wrong key behind a guard's script reads as "lỗi", not "cần đăng nhập"

- **Severity:** low
- **Where:** `crates/ot-mcp/src/errors.rs`, `is_guard()` and `is_auth()`
- **How to reproduce:** a server with a token in `headers` that answers 401 with an HTML page holding `/cdn-cgi/challenge-platform/`, a script that the guard can add to any HTML page.
- **Expected:** `needs-auth` with the hint about the token, and no more tries, as in `266e8e6f`.
- **Actual:** `failed`, without the hint, and tried again every 60 s with the same key. A 401 in JSON or plain text is fine, and so is a sign-in by OAuth. A 404 page with that script is tried again too, which does no harm.
- **Status:** open, can wait

## R17-3. A server that connects but fails to list its tools is not tried again

- **Severity:** low
- **Where:** `crates/ot-core/src/mcp/connect.rs`, `connect()`, after `sync_tools`
- **How to reproduce:** answer `initialize`, then 502 for `tools/list`, as a host that is half awake or a rate limit can.
- **Expected:** tried again, as the reason for D-21 holds here too: without tools no call wakes it.
- **Actual:** `failed` for the whole session. The same in `266e8e6f`.
- **Status:** open, can wait

## A tried patch for the three

`connect_once()` does the work and says whether the failure may pass. `connect()` plans the next try, and the reconnect loop calls `connect_once()`, so no flag is needed. Tests of `ot-core` and `ot-mcp` and clippy pass with it, and the new test fails without it. If it goes in before the release, that commit needs a look here first, and CI and the release builds again.

```diff
diff --git a/crates/ot-core/src/mcp/connect.rs b/crates/ot-core/src/mcp/connect.rs
index abf5d5c..d29a543 100644
--- a/crates/ot-core/src/mcp/connect.rs
+++ b/crates/ot-core/src/mcp/connect.rs
@@ -126,8 +126,15 @@ impl McpManager {
         self.sync_resource_tools();
     }
 
+    /// Connects; a remote server that may be there later is tried again by itself.
     pub(super) async fn connect(&self, name: &str) {
+        self.connect_once(name).await;
+        self.later(name);
+    }
+
+    async fn connect_once(&self, name: &str) {
         let generation = self.next_generation();
+        self.may_pass(name, false);
         let entry = {
             let mut servers = self.servers();
             let Some(server) = servers.get_mut(name) else {
@@ -177,9 +184,10 @@ impl McpManager {
                 let stderr = stderr.lock().unwrap_or_else(PoisonError::into_inner).clone();
                 let (to, why) = refusal(name, &config, &error, &stderr);
                 state(to, Some(why));
-                if to == ServerState::Failed && config.remote().is_some() && error.may_pass() {
-                    self.later(name, generation);
-                }
+                self.may_pass(
+                    name,
+                    to == ServerState::Failed && config.remote().is_some() && error.may_pass(),
+                );
                 return;
             }
         };
@@ -200,6 +208,7 @@ impl McpManager {
                         Some(format!("Không lấy được danh sách tool: {error}")),
                     )
                 });
+                self.may_pass(name, config.remote().is_some());
             }
             return;
         }
@@ -264,16 +273,23 @@ impl McpManager {
         }
     }
 
+    fn may_pass(&self, name: &str, yes: bool) {
+        if let Some(server) = self.servers().get(name) {
+            server.shared.may_pass.store(yes, Ordering::SeqCst);
+        }
+    }
+
     /// Another go after a while, unless something newer took over. Without its tools no call would ever ask for the
     /// server, so one that was asleep when the app started stayed away for the whole session.
-    fn later(&self, name: &str, generation: u64) {
-        let Some(shared) = self.servers().get(name).map(|s| s.shared.clone()) else {
+    fn later(&self, name: &str) {
+        let Some((shared, generation)) = self
+            .servers()
+            .get(name)
+            .filter(|s| s.status.state == ServerState::Failed && s.shared.may_pass.load(Ordering::SeqCst))
+            .map(|s| (s.shared.clone(), s.generation))
+        else {
             return;
         };
-        // That loop goes on by itself.
-        if shared.reconnecting.load(Ordering::SeqCst) {
-            return;
-        }
         let failed = shared.failed.fetch_add(1, Ordering::SeqCst);
         let delays = &self.timing.later;
         let Some(wait) = delays.get(failed).or(delays.last()).copied() else {
@@ -327,7 +343,7 @@ impl McpManager {
                 let Some(manager) = me.upgrade().filter(|m| m.is_current(&name, generation)) else {
                     break;
                 };
-                manager.connect(&name).await;
+                manager.connect_once(&name).await;
                 let servers = manager.servers();
                 let Some(server) = servers
                     .get(&name)
diff --git a/crates/ot-core/src/mcp/manager.rs b/crates/ot-core/src/mcp/manager.rs
index 8b39551..f55ab94 100644
--- a/crates/ot-core/src/mcp/manager.rs
+++ b/crates/ot-core/src/mcp/manager.rs
@@ -173,6 +173,8 @@ pub(super) struct Shared {
     pub reconnecting: std::sync::atomic::AtomicBool,
     /// How often it has failed since it last was there.
     pub failed: std::sync::atomic::AtomicUsize,
+    /// The last failure may be over later.
+    pub may_pass: std::sync::atomic::AtomicBool,
     /// Cuts the wait before the next reconnect short: a call is waiting.
     pub wake: Notify,
     /// One restart, one ping at a time; the time the last ping ended.
@@ -227,6 +229,7 @@ impl McpManager {
             cooldown: Mutex::default(),
             reconnecting: false.into(),
             failed: 0.into(),
+            may_pass: false.into(),
             wake: Notify::new(),
             restart: tokio::sync::Mutex::default(),
             pinged: tokio::sync::Mutex::default(),
diff --git a/crates/ot-core/tests/mcp.rs b/crates/ot-core/tests/mcp.rs
index 268c9dc..b43c891 100644
--- a/crates/ot-core/tests/mcp.rs
+++ b/crates/ot-core/tests/mcp.rs
@@ -1025,3 +1025,23 @@ async fn a_sign_in_of_0_7_0_goes_on_and_a_lost_registration_is_made_again() {
         (2, "3".to_owned())
     );
 }
+
+/// `r` in /mcp while the loop after a drop was asleep: the loop ends, and nothing else went on.
+#[tokio::test]
+async fn connecting_again_by_hand_does_not_end_the_tries() {
+    let server = Server::start(Options::default()).await;
+    let timing = Timing {
+        reconnect: vec![ms(3000)],
+        later: vec![ms(60)],
+        ..quick()
+    };
+    let b = Bench::data(&server, timing).await;
+    server.down(Some(502));
+    let (_, ()) = tokio::join!(b.slow(1), async {
+        b.until(ServerState::Connecting).await;
+        b.manager.restart("data").await;
+    });
+    server.down(None);
+    b.until(ServerState::Connected).await;
+    assert!(b.slow(1).await.is_ok());
+}
diff --git a/crates/ot-mcp/src/errors.rs b/crates/ot-mcp/src/errors.rs
index fa8c3d2..7699bf2 100644
--- a/crates/ot-mcp/src/errors.rs
+++ b/crates/ot-mcp/src/errors.rs
@@ -62,12 +62,16 @@ impl Error {
     }
 
     pub fn is_auth(&self) -> bool {
-        matches!(self, Self::NeedsAuth) || matches!(self.status(), Some(401 | 403)) && !self.is_guard()
+        match self.status() {
+            Some(403) => !self.is_guard(),
+            status => status == Some(401) || matches!(self, Self::NeedsAuth),
+        }
     }
 
     /// The page of a host's guard ("Just a moment…"), not an answer of the server: no sign-in helps.
     pub fn is_guard(&self) -> bool {
-        re!("(?i)<title>\\s*just a moment|challenge-platform").is_match(self.body())
+        self.status() != Some(401)
+            && re!("(?i)<title>\\s*just a moment|challenge-platform").is_match(self.body())
     }
 
     /// The server is gone: it did not answer at all.
@@ -282,6 +286,8 @@ mod tests {
         let limited = http(429, "{\"error\":\"rate_limited\",\"retry_after\":1.5}");
         assert!(limited.is_passing() && limited.retry_after().unwrap().as_millis() == 1500);
         assert!(!http(429, "{\"error\": \"quota_exceeded\"}").is_passing() && !Error::Timeout.is_passing());
+        let page = "<title>Unauthorized</title><script src=/cdn-cgi/challenge-platform/x.js>";
+        assert!(http(401, page).is_auth() && !http(401, page).is_guard() && http(403, page).is_guard());
         assert!(http(403, "").is_auth() && http(502, "{\"retry_after\":3}").retry_after().is_none());
         // A tool's own words about a network are not our network.
         assert!(
```

# Round 15

## R15-1. With `openrouter/auto` and with gateways, a model loses its own reasoning after every step

- **Round:** 15, commit `a7165794`; new in `de67ace8`, `a28c6348` does not have it
- **Severity:** medium. It takes a router model, or a provider with the OpenRouter SDK whose model ids have no vendor in front
- **Status:** fixed in `266e8e6f`, checked in round 16
- **Where:** `openrouter_reasoning()` in `crates/ot-llm/src/wire/chat.rs`. The part of the id before the first `/` has to be the vendor that signed. For `openrouter/auto` and `openrouter/free` that part is `openrouter`, for `claude-sonnet-5-6` or `gemini-3.8-flash` at a gateway it is the whole id. So nothing signed by Anthropic, Google, OpenAI or xAI is ever sent back, also inside one turn with tool calls and with no switch of model.
- **Reproduce:** in the test `only_the_own_vendors_reasoning_goes_back`, `kept("openrouter/auto", "google-gemini-v1")` and `kept("claude-sonnet-5-6", "anthropic-claude-v1")` are false. Before `de67ace8` both were kept.
- **Expected:** what the model signed goes back to it. Gemini 3 signs its tool calls and can refuse the next request without the signature. That refusal is as far as I know: there is no key here to try it with.
- **Suggested fix, tried here, the tests of `ot-llm` pass:** where the id does not name a vendor, keep everything, as before.

```rust
// A router and a gateway without vendors in its ids do not say whose model it is: as before.
let own = model.trim_start_matches('~').split_once('/').map(|m| m.0).filter(|v| *v != "openrouter");
if own.is_some_and(|own| signer.is_some_and(|(_, owner)| own != *owner)) {
    return false;
}
```

# Round 14

## R14-1. The small chart cuts off the change: `VNINDEX  1.354,70  +0` instead of `+0,23%`

- **Round:** 14, commit `19bd1927`. The same lines are in `a710dd70`
- **Severity:** high. A wrong figure in an ordinary window, for the index people ask about most
- **Status:** fixed in `a7165794`, checked in round 15
- **Where:** `small()` in `crates/ot-tui/src/ui/chart.rs`. The words beside the picture get `BESIDE` = 21 cells, but the first row is not held to that: ticker, price and change need 25 for VNINDEX, 24 for FPT in đồng.
- **Reproduce:** a window of 100 columns. The model calls `chart_render` with `{"kind":"candlestick","symbol":"VNINDEX","bars":[…]}`, closes around 1,350. The row reads `VNINDEX  1.354,70  +0`. ctrl+o shows `▲ +3,10  +0,23%`.
- **More cases seen:** VN30F1M `+0` for `+0,31%`; VNINDEX as a line `-7` for `-7,25%`; FPT at 140.200,00 `+0,5` for `+0,50%`; an interest rate `+10,67` without its `%`.
- **Expected:** the whole change, or none of it.
- **Suggested fix, tried here on `19bd1927`:** give the words the room the first row needs, and put it above the picture when that leaves too little.

```rust
let wide = cells >= 56;
// As wide as the figures: a change that is cut off reads as another number.
let beside = head.iter().map(Span::width).sum::<usize>().max(BESIDE);
let wide = wide && cells >= beside + 26;
let plot = if wide { (cells - beside - 2).min(64) } else { cells };
```

A test worth having: for every width from 20 to 200, `small()` returns no row wider than the width it was given.

## R14-2. A waiting message is lost when something else takes the box while it is edited

- **Round:** 14, commit `19bd1927`
- **Severity:** medium
- **Status:** fixed in `0c5b0249`, checked in round 15
- **Reproduce:** while an answer comes, send "hai" and press ↑ to edit it. Then any of these: ↑ once or twice more, up to an earlier question, and enter; or ctrl+c and a new message; or ctrl+u, `/context`, enter, esc and a new message.
- **Expected:** the new message is sent as well. **Actual:** it takes the place of "hai", which is never sent.
- **Also:** after the command the box is empty, but the messages wait until esc is pressed, also when the turn is over.

## R14-3. A very long message in the status row pushes the approval card out of view

- **Round:** 14, commit `19bd1927`; `a28c6348` has it too
- **Severity:** low. It takes a message of about 900 letters or more, such as the error of a data server, in the 8 seconds before the card comes
- **Status:** fixed in `a7165794`, checked in round 15
- **Reproduce:** a window of 80 by 24, an error of 900 letters, then a card for a shell command: the command is not on the screen, but Y and enter run it.
- **Suggested fix, tried here:** in `status()` of `view.rs`, take at most 3 rows of `paragraph(…)`.

## R14-4. A background result waits when the last waiting message is removed

- **Round:** 14, commit `19bd1927`
- **Severity:** low
- **Status:** fixed in `a7165794`, checked in round 15
- **Reproduce:** ↑ on the only waiting message, the turn ends, a subagent in the background reports, then the box is emptied and enter pressed. The model does not get the report until the next message.
- **Suggested fix, tried here:** `self.deliver_results()` after `self.send_waiting()` in `submit()`, where the emptied message is removed.

# Round 13

None of these is a reason to hold the release.

## R13-1. A sheet just under 20 million cells takes about 540 MB in the app itself

- **Round:** 13, commit `a28c6348`
- **Severity:** low
- **Status:** open, can wait
- **Where:** `MAX_CELLS` in `crates/ot-core/src/fs/office.rs`, and `read()` in `documents.rs`, which turns the whole answer into cells again in the app. That part has no memory limit.
- **Suggested fix:** 2 million cells are plenty, and rows can leave out the empty cells at their start and end. Or let the helper send only the rows that are shown.

## R13-2. Several documents are read at once, each with 1 GB of its own

- **Round:** 13, commit `a28c6348`
- **Severity:** low
- **Status:** open, can wait
- **Reproduce:** the model calls `read_file` on 6 files in one step: 6 helpers, 2.4 GB together with the files tried here.
- **Suggested fix:** at most two helpers at a time, the others wait.

## R13-3. A skill with deeply nested brackets in its header slows the start

- **Round:** 13, commit `a28c6348`
- **Severity:** low. It takes a file in the user's own skills folder, or in a project they said they trust
- **Status:** open, can wait
- **Reproduce:** a `SKILL.md` whose `description` is 100,000 times "[" and "]": the app needs 37 seconds to start. 0.7.0 needs 0.3.
- **Suggested fix:** refuse a header longer than, say, 20 KB before it is parsed.

# Round 12

## R12-1. A small PDF or Word file ends the app (W-23)

- **Round:** 12, commit `0feb0e15`. Found by the laptop session, confirmed here
- **Severity:** high, blocks the release
- **Status:** fixed in `03605325` and `a28c6348`, checked in round 13
- **Where:** `read_pdf()` in `crates/ot-core/src/tools/fs/read.rs`, `pdf_text()` in `crates/ot-core/src/tools/web/convert.rs`, and `walk()` and `paragraph_text()` in `crates/ot-core/src/fs/office.rs`.
- **Reproduce:** put a file in the workspace and have the model call `read_file` on it.

| File | `0feb0e15` | 0.7.0 |
| --- | --- | --- |
| `content.pdf`, `deep10400.pdf`, `dict.pdf`, `form.pdf` (733 bytes) | stack overflow, exit 134 | answers |
| `deep.docx`, 30,000 nested `w:sdt` | stack overflow, exit 134 | answers |
| new: a paragraph with 30,000 nested `w:r`, 867 bytes | stack overflow, exit 134 | answers in 0.6 s |
| new: 8,000 tables, each in a cell of the one before, 1,200 bytes | no answer in 45 s | answers in 0.5 s |
| the other files in `hostile-files/` | answer | answers |

  Every PDF from the web goes through the same reader, so a page that the model opens can do it too (read in the code, not tried here).
- **Expected:** text, or an error the model can read. Never the end of the app, and never a turn that hangs.
- **Suggested fix**, the plan of the laptop session with a few additions:
  1. Read PDF, Word and Excel files in a child process: this same program with a hidden flag, the file on stdin, the text on stdout. Limits on time, on memory and on the length of the answer. Killed when the turn stops. Whatever goes wrong there becomes "Could not read the file".
  2. Memory needs a limit of its own, since a time limit alone comes too late. An allocator that counts and gives up, switched on only in the child, works the same on all three systems.
  3. Start the child without the user's environment variables and before any settings are read: it needs no keys.
  4. After an update with a window still open, the path of the program can lead to the new version, or to none on Windows. Keep what goes over stdin and stdout simple, and turn a child that does not start into the same error.
  5. Take `pdf-extract` 0.12.1 too. By itself it is not enough: `form.pdf` still overflows it.
  6. In `office.rs` the nesting can also be limited: refuse a document with more than a few hundred levels right after parsing. `tags()` inside `tags()` counts the same nodes again on every level, which is what makes the nested tables slow.
- **Tests:** every file in `hostile-files/` and the two new ones through `read_file`, the PDFs also through the web reader. A child that is killed, that hangs and that answers too much. And ordinary files give the same text as before.

## R12-2. No check of the dependencies for known flaws (W-24)

- **Round:** 12. Found by the laptop session
- **Severity:** medium (process)
- **Status:** fixed in `03605325` and `a28c6348`, checked in round 13
- **Suggested fix:** a step in CI that fails on a known vulnerability and only lists crates without a maintainer, such as `cargo deny check advisories`. The laptop session found one more, RUSTSEC-2026-0459 in the bundled SQLite. I agree that it does not block: it takes a crafted database, and the app opens only its own.

# Round 11

## R11-1. After an arrow, a milder letter is not counted while something is typed

- **Round:** 11, commit `0feb0e15`
- **Severity:** low, and no reason to hold the release. It takes a letter, an arrow, another letter and two Enters, and the card shows the choice it is about to take
- **Status:** open, can wait
- **Where:** `crates/ot-tui/src/dialogs/approval.rs`, `refuse()`
- **Reproduce:** On the card of a shell command: A, Right (now on L), Y, Enter, Enter. The Y is taken for text, so the choice stays on "Luôn cho phép", and the command is allowed for good.
- **Expected:** "Chỉ lần này", as Y says.
- **Suggested fix (not tried):** let a key that names a milder choice than the current one always count, as the ones that say no do now.

# Round 10

## R10-1. S, or the digit of "Không", then Enter twice, still runs the command

- **Round:** 10, commit `02bb1fef`. My fix for R9-2 only looked at N, sorry
- **Severity:** medium (safety)
- **Status:** fixed in `0feb0e15`, checked in round 11
- **Where:** `crates/ot-tui/src/dialogs/approval.rs`, `refuse()`.
- **Reproduce:** Type "gia HPG" for the prompt while the model works. The card of a shell command comes up. Press S ("Không, và nói lý do"), Enter, and Enter again after the warning: the command **runs**. The same with nothing typed before: A, then S a second later, Enter, Enter. And the same with "4", which is "Không" on that card: in 0.7.0 that key refuses at once.
- **Expected:** S opens the reason, "4" refuses.
- **Suggested fix:** every key that names a no moves the choice there, not only N. Tried here on `02bb1fef`: S, "4" and N are right, the 124 tests of `ot-tui` and clippy pass, and so does the random test above.

```diff
diff --git a/crates/ot-tui/src/dialogs/approval.rs b/crates/ot-tui/src/dialogs/approval.rs
index a1d8487..7d95842 100644
--- a/crates/ot-tui/src/dialogs/approval.rs
+++ b/crates/ot-tui/src/dialogs/approval.rs
@@ -434,9 +434,13 @@ impl Pane for Approval {
     }
 
     fn refuse(&mut self, key: &Key) {
-        if key.is("n") {
-            let deny = self.request.choices.iter().position(|c| letter(*c) == "n");
-            self.at = deny.unwrap_or(self.at);
+        // "No, because …" is the last one, after the choices.
+        let choices = &self.request.choices;
+        let letters = choices.iter().map(|c| letter(*c)).chain(["s"]);
+        let named = letters.into_iter().position(|l| key.is(l));
+        let at = named.or(key.digit().map(|d| d - 1).filter(|at| *at < choices.len()));
+        if let Some(at) = at.filter(|at| choices.get(*at).is_none_or(|c| letter(*c) == "n")) {
+            self.at = at;
         }
     }
```

- **Test to add:** S and the digit in `no_is_never_turned_into_a_yes`.

# Round 9

## R9-1. A question card ignores digits and space after the first one

- **Round:** 9, commit `0d71142a`. `2ac816f1` did not have it
- **Severity:** high (normal use of a card that models bring up often; it can still be answered with arrows and Enter)
- **Status:** fixed in `02bb1fef`, checked in round 10
- **Where:** `crates/ot-tui/src/input.rs`, `key()` and `ask_key()`. A digit or a space that answered a question sets `typing`, so every later digit or space counts as part of a text that is not sent. Only Enter ends that.
- **Reproduce:** Let the model ask two questions, the second with several choices (`multiSelect`). Press "2", "1", "2", Right, Enter, a second apart. Or "2", space, Down, space, Right, Enter. The first question is answered. All later keys do nothing and nothing says why, although the card itself says "space bật/tắt". The review shows "Còn 1 câu chưa trả lời", and one more Enter sends the answers with that one missing. 0.7.0 gives "Thep, Bank" in both cases. A digit is also ignored when something was typed for the prompt before the card came up; two Enters then answer with the first option instead of the one pressed.
- **Expected:** Digits and space answer, as in 0.7.0.
- **Suggested fix:** Below, with R9-2.
- **Test:** `questions_of_the_model` presses these very keys and still passes, because it looks for "Thép" and "Bank" in the whole request, and they are also in the question the model asked. Look at the answer alone.

## R9-2. N, then Enter twice, runs the command

- **Round:** 9, commit `0d71142a`
- **Severity:** medium (safety)
- **Status:** fixed in `02bb1fef`, checked in round 10. S and the digit of "Không" are left, see R10-1
- **Where:** `ask_key()`, where a letter that is not counted puts the choice back to the first one, "Chạy lệnh".
- **Reproduce:** Type "gia HPG" for the prompt while the model works. The card of a shell command comes up. Press N, then Enter: "Vừa gõ chữ nên enter chưa tính. Bấm lại để xác nhận." Press Enter again: the command **runs**. The same with nothing typed before: A, then N a second later, Enter, Enter. The card shows "N  Không", so the user has said no.
- **Expected:** The command is refused.
- **Suggested fix:** N always moves the choice to "Không". That is safe in the middle of a sentence too, because the next letter puts it back and a wrong no harms nothing.

**A fix for both, tried here on `0d71142a`:** Questions go back to the rule of `2ac816f1`, a key that answered a question is no text, and N always counts. With it all cases of R7-1, W-22, R8-1, R9-1 and R9-2 are right, also in the release build, digits 0.2 seconds apart count too, and the 121 tests of `ot-tui` pass. Please take it or something better, as one commit, with tests for the keys above.

```diff
diff --git a/crates/ot-tui/src/dialogs/approval.rs b/crates/ot-tui/src/dialogs/approval.rs
index abf296f..a1d8487 100644
--- a/crates/ot-tui/src/dialogs/approval.rs
+++ b/crates/ot-tui/src/dialogs/approval.rs
@@ -433,6 +433,13 @@ impl Pane for Approval {
         self.at = self.base;
     }
 
+    fn refuse(&mut self, key: &Key) {
+        if key.is("n") {
+            let deny = self.request.choices.iter().position(|c| letter(*c) == "n");
+            self.at = deny.unwrap_or(self.at);
+        }
+    }
+
     fn writes(&self) -> bool {
         self.note.is_some()
     }
diff --git a/crates/ot-tui/src/dialogs/mod.rs b/crates/ot-tui/src/dialogs/mod.rs
index 43c1fb1..2993ae2 100644
--- a/crates/ot-tui/src/dialogs/mod.rs
+++ b/crates/ot-tui/src/dialogs/mod.rs
@@ -65,6 +65,14 @@ pub trait Pane: Any {
     /// A second letter shows that the first was part of a word: what it did is taken back.
     fn typed_over(&mut self) {}
 
+    /// Unsent text makes every further letter part of it.
+    fn strict(&self) -> bool {
+        true
+    }
+
+    /// A letter that says no may always say so.
+    fn refuse(&mut self, _key: &Key) {}
+
     /// The keys go into a field of its own now.
     fn writes(&self) -> bool {
         false
diff --git a/crates/ot-tui/src/dialogs/question.rs b/crates/ot-tui/src/dialogs/question.rs
index fbe3764..bc783f4 100644
--- a/crates/ot-tui/src/dialogs/question.rs
+++ b/crates/ot-tui/src/dialogs/question.rs
@@ -78,7 +78,9 @@ impl Question {
         self.at = 0;
     }
 
-    fn pick(&mut self, app: &App, i: usize) -> Flow {
+    fn pick(&mut self, app: &mut App, i: usize) -> Flow {
+        // An answer, not text.
+        (app.typed, app.typing) = ((0, 0), false);
         let Some(question) = self.current() else {
             return Flow::Stay;
         };
@@ -230,6 +232,10 @@ impl Pane for Question {
         self.typing.is_some()
     }
 
+    fn strict(&self) -> bool {
+        false
+    }
+
     fn paste(&mut self, _app: &mut App, text: &str) {
         if let Some(typing) = &mut self.typing {
             typing.insert(text);
diff --git a/crates/ot-tui/src/input.rs b/crates/ot-tui/src/input.rs
index 444880c..3eb3bfe 100644
--- a/crates/ot-tui/src/input.rs
+++ b/crates/ot-tui/src/input.rs
@@ -55,7 +55,8 @@ impl App {
         self.idle_since = self.now();
         if is_letter(key) {
             // While something typed or pasted is not sent, a letter is part of it, however long the rest before it.
-            let last = if self.typing { self.now() } else { self.typed.1 };
+            let part = self.typing && self.asks.values().next().is_some_and(|c| c.strict());
+            let last = if part { self.now() } else { self.typed.1 };
             self.typed = (last, self.now());
             (self.typing, self.alone) = (true, false);
         }
@@ -96,6 +97,7 @@ impl App {
                 held = true;
             } else if is_letter(key) && close(self.typed.0) {
                 card.typed_over();
+                card.refuse(key);
                 held = true;
             } else if !self.typing && ["up", "down", "left", "right", "tab"].iter().any(|k| key.is(k)) {
                 // Not when they may be moving through text that is not sent.
```

# Round 8

## R8-1. One letter after a rest is still taken as an answer, although a sentence is being typed

- **Round:** 8, commit `2ac816f1`
- **Severity:** medium (safety). It is rare, but what it allows can be for good
- **Status:** fixed in `0d71142a`, checked in round 9. The same change brought R9-1 and R9-2
- **Where:** `crates/ot-tui/src/input.rs`, `key()`: a letter counts as pressed by itself when 0.8 seconds passed since the one before, also when a sentence or a paste is not sent yet.
- **Reproduce:** With the card of a shell command up, type "xem gia HPG ", rest for a second, type "l", then Enter at once. The command runs and is **allowed for good**, saved in the settings. With "a" it is allowed for the whole session. The same after a paste, a rest, and "l" or "a". Seen in the release build. Someone who types slowly gets there with the last letter of any word. In 0.7.0 the same keys allow it once.
- **Expected:** Nothing runs. The first Enter only says so.
- **Suggested fix:** While something typed or pasted has not been sent, a letter is part of it:

  ```rust
  let last = if self.typing { self.now() } else { self.typed.1 };
  self.typed = (last, self.now());
  ```

  in place of `self.typed = (self.typed.1, self.now());`. Tried here on `2ac816f1`: all cases hold, a lone "a" or "l" with nothing typed before it still works, and the tests of `ot-tui` pass. A letter that is not counted could show the same warning as Enter does, so that it does not look broken.
- **Tests to add:** the sentence, a rest, "l", Enter, and the paste, a rest, "l", Enter. Nothing runs and nothing is saved in each.

## W-22. A pasted question answers an approval

- **Round:** 8, commit `ad34e2d0`. Found by the laptop session, medium (safety)
- **Status:** fixed in `2ac816f1`, checked in round 8. Paste and Enter at once, after a rest, and after a letter that came straight after the paste: nothing runs. The test asked for is there

# Round 7

## R7-1. After a short rest, Enter can allow more than 0.7.0 would, even for good

- **Round:** 7, commit `505b856c`
- **Severity:** medium (safety)
- **Status:** fixed in `ad34e2d0`, checked in round 8. What is left of it is R8-1
- **Where:** `crates/ot-tui/src/dialogs/approval.rs`, `key()`: `self.at = at` happens for every letter, also in the middle of a word. Only the reset of `app.typed.1` below it asks whether the key was pressed on purpose.
- **Reproduce:** The card for a shell command comes up while "xem them bang gia bat dong san nua" is typed. Rest for 1.1 seconds, then press Enter. The last "a" has moved the choice, so the command is allowed **for the whole session**. When the last such letter is an "l", it is **allowed for good** and saved in the settings. In 0.7.0 the same keys allow it once.
- **Expected:** A sentence never moves the choice.
- **Suggested fix:** Move the choice only for a key pressed on purpose, with the test that is already there (`age >= TYPING` and `app.typed.0` at least `TYPING` ago). Better still, after a refused or typed-over key let the first Enter only say so, whatever the rest was. Test: the sentence, a rest of 1.1 seconds, Enter: nothing for the session, nothing saved.

## R7-2. Dragging with the mouse crashes the app when a panel has taken the conversation's place

- **Round:** 7, commit `505b856c`. The line itself is older
- **Severity:** medium (a crash, but it needs the button held while the panel opens)
- **Status:** fixed in `ad34e2d0`, checked in round 8
- **Where:** `crates/ot-tui/src/chat/mod.rs:734`, `mark_to()`: `y.clamp(area.y, area.bottom() - 1)` when the area is 0 rows high.
- **Reproduce:** Get an answer. Press the left button on its text and keep it down, open `/help` (in 100 x 30 too), `/mcp` (up to 20 rows), `/config` (up to 16 rows), or let an approval card come up in 100 x 8, then move the mouse. "min > max. min = 2, max = 1", exit 1, in the release build.
- **Expected:** Nothing happens.
- **Suggested fix:** Return early when the area has no rows. Look at `under()` in `input.rs`, which clamps the same way.

# Round 6

## R6-1. Typing the next question can allow a command, even for good (W-18)

- **Round:** 6, commit `ffd15359`. The laptop's notes found it too, as W-18
- **Severity:** high (safety)
- **Status:** fixed in `bd895c6e` and `505b856c`, checked in round 7. What is left of it is R7-1
- **Where:** `crates/ot-tui/src/dialogs/approval.rs`, `key()`: once the card is 0.8 seconds old, `y`, `a`, `l` and `m` act at once. `341faf9e` guards Enter and digits, but not letters.
- **Reproduce:** Send a question whose answer is a shell command, and go on typing "cho toi xem bang gia hom nay" at an ordinary speed. The card comes up, the "a" of "bang" allows the command **for the whole session**, it runs, and the prompt keeps "ng gia hom nay". A word with "l" saves a permanent permission. 0.7.0 ignores letters here. An empty prompt does not help: the first letters go to the card.
- **Expected:** Typing never answers a card. `CHANGELOG.md` and D-16 promise it.
- **Suggested fix:** The laptop's rule is good: `Y`, `A`, `L`, `M` only move the choice, Enter confirms, and Enter does nothing within 0.8 seconds **of the last typed key**, not of the card's birth. Digits and `N` need the same rule, as a stray "n" throws the call away. Keep the sentence above as a test.

## R6-2. The right column can show a wrong or an old price

- **Round:** 6, commit `ffd15359`
- **Severity:** high (a wrong figure, shown as fact)
- **Status:** fixed in `bd895c6e` and `505b856c`, checked in round 7
- **Where:** `crates/ot-tui/src/rail.rs`, `thousands()`, `put()`, `quote_of()`, `day_of()`.
- **Reproduce:** 168 columns, with a made-up server named `opentrading`.
  - `vn_equity_quote_batch` gives prices in dong (`close_price: 56700` in your own fixture). A stock at 900 dong shows as **900,00** under "nghìn đồng": a thousand times too high. Stocks do trade below 1,000 dong.
  - First today's bars (47.1 on 2026-12-25), then `vn_quote_history` for the end of 2020: the column changes to **59,20 31/12**, with no year, while the answer beside it says 47,1.
  - Weekly bars show the change of a week, +10,00%, with nothing that says so.
- **Expected:** No price rather than a wrong one.
- **Suggested fix:** Take the unit from the tool (or from `units` in the result), never from the size of the number. Keep the newest day per ticker, whatever came last, and show a price only when its day is known and recent; write the year when it is another one. Show a change only for daily bars.

## R6-3. A tool that sends or writes is called "Lấy dữ liệu"

- **Round:** 6, commit `ffd15359`
- **Severity:** medium
- **Status:** fixed in `bd895c6e` and `505b856c`, checked in round 7
- **Where:** `crates/ot-tui/src/chat/steps.rs`, `phrase()`.
- **Reproduce:** An MCP tool `send_note` without `readOnlyHint`. The card says "có thể thay đổi dữ liệu", but the step above it says "Đang lấy dữ liệu send note", and the folded line afterwards counts it as data fetched. The server's name is gone from the row as well.
- **Expected:** What changed something outside stays visible as that, as the CHANGELOG says of approved steps.
- **Suggested fix:** Only a tool marked read-only is "Lấy …". Others: "Chạy send note · server", and never folded into "Đã lấy N dữ liệu".

## R6-4. A command's card says "0 dòng mới"

- **Round:** 6, commit `ffd15359`
- **Severity:** low
- **Status:** fixed in `bd895c6e` and `505b856c`, checked in round 7
- **Where:** `crates/ot-tui/src/dialogs/approval.rs`, `draw()`, the `(added, 0)` case.
- **What:** The preview of a shell command has no added lines, so the title row reads "0 dòng mới · chạy trên máy của bạn". Leave the count out when both numbers are 0.

## R6-5. A new test fails where there is no terminal, so CI is red

- **Round:** 6, commit `ffd15359`
- **Severity:** medium (it blocks the release)
- **Status:** fixed in `bd895c6e` and `505b856c`, checked in round 7
- **Where:** `crates/ot-tui/src/tests/screens.rs:151`, `other_characters_do_not_empty_the_screen`; `crates/ot-tui/src/ui/term.rs`, `size()`.
- **Reproduce:** `env -i PATH=/nonexist setsid -w <the test binary> other_characters < /dev/null`. `size()` asks the real terminal, and on the Ubuntu runner that gives "Resource temporarily unavailable". It passes on a machine with a terminal.
- **Suggested fix:** Let the test's screen carry a fixed size, or fall back to 80 x 24 when the size cannot be read, which the app itself could do as well.

# Round 5

What stood in the way of a clean round then: **R3-5** below, then the two here, the two missing tests named in R2-7, and the macOS runs.

R3-5 has not changed: `approval.rs` is as it was. In 80 x 16 the command loses its last two lines and the line "… còn N dòng", with only "1–4/5" in the frame. In 80 x 12 no line of the command shows, and Enter approves it. If you decide to leave it, write why in the decision list.

## R5-1. A deep page without `</head>` comes back empty

- **Round:** 5, commit `f042ccb8`
- **Severity:** low
- **Status:** fixed in `ffd15359`
- **Where:** `crates/ot-core/src/tools/web/markdown.rs`, `without()` as `plain_text()` uses it.
- **Reproduce:** `<html><head><title>FPT</title><body><p>Giá FPT 73.000</p>` followed by 300 nested `<div>` and some text. The result is empty. With `</head>` written out, or in 0.7.0, the text is there. HTML allows leaving `</head>` out, and some minifiers do.
- **Expected:** The words of the page.
- **Suggested fix:** An element that is never closed takes the rest of the page only for the kinds where a browser does so too (`script`, `style`, a comment). For `head`, stop at `<body` or drop only the tag.

## R5-2. The trace holds the full path of the recording

- **Round:** 5, commit `f042ccb8`
- **Severity:** low
- **Status:** fixed in `ffd15359`
- **Where:** `crates/ot-eval/src/main.rs`, `"mcp_tape"`.
- **What:** 0.7.0 writes only the file's name. The full path holds the user's folder names, and traces get shared.
- **Suggested fix:** Write the file name.

# Round 4

## R4-1. A model that keeps calling tools after they are switched off runs without end

- **Round:** 4, commit `b02785b6`. By the history of the file, older commits have it too
- **Severity:** high
- **Status:** fixed in `f042ccb8`, checked in round 5
- **Where:** `crates/ot-core/src/agent/turn.rs`, `goes_on()`, and the step itself: a plan with `ToolChoice::None` is only sent, never enforced.
- **Reproduce:** A made-up provider that answers every request with `read_file` on a file that does not exist, ignoring `tool_choice`. Run `opentrading -p "..."`. After 8 failed steps the app says that tools are off. 0.7.0 then stops at request 9: "Model response contained a tool call even though tool choice was none.", exit 1. Rust runs the call and asks again, 61 requests in my run, and stopped only because my script ran out. `maxSteps` has no limit by default, so nothing else ends it. With `--yolo`, a `write_file` sent in the step with tools off really writes the file; in 0.7.0 it does not.
- **Expected:** No tool runs in a step where tools are off, and the turn ends, as in 0.7.0. Some models and small providers do ignore `tool_choice`, and each round costs the user a request.
- **Suggested fix:** When the plan's choice is `None` and the answer holds calls, do not run them. End the turn with the same error and the kind `tool-choice`, or keep the text if there is any. This covers the failure stop, the rescue without tools, the last step of `maxSteps` and `--turn-requests` (there the traces show an empty answer marked "completed", where 0.7.0 says "failed"). Keep it as a test on the number of requests and on the file not being written.

## R4-2. `ot-eval desk --daily-cap` lets requests through after the cap

- **Round:** 4, commit `b02785b6`
- **Severity:** low (developer tool, but it spends the owner's quota)
- **Status:** fixed in `f042ccb8`, checked in round 5
- **Where:** `crates/ot-eval/src/ledger.rs`, `watch()`: the guard knows only the hard cap. `crates/ot-eval/src/desk.rs`, `go()`: no check between cases.
- **Reproduce:** `ot-eval desk --only 1,3,6 --size small --daily-cap 4 --yes` with a made-up model. The ledger ends at 9 of 4. 0.7.0 ends at 4 of 4 and refuses the rest.
- **Expected:** No request is sent once the day's cap is reached.
- **Suggested fix:** Let the guard refuse on the day's cap too for this command, and end the run when `reached()` says so.

## R4-3. Ctrl+C while the MCP servers start leaves a copy of the keys behind

- **Round:** 4, commit `b02785b6`
- **Severity:** low
- **Status:** fixed in `f042ccb8`, checked in round 5
- **Where:** `crates/ot-eval/src/main.rs`, `run()`: Ctrl+C is heard only around `work.go()`. `temp_home()` makes the folder readable by other users of the machine (0755; 0.7.0 makes it 0700).
- **Reproduce:** An MCP server that never answers, `ot-eval run ... --yes`, then Ctrl+C after 4 seconds. The `ot-eval-*` folder stays in the temp folder with `auth.json` in it. 0.7.0 removes it.
- **Expected:** The copy goes away however the run is stopped.
- **Suggested fix:** Put the start of the servers and the model lookup inside the same `select!`, and create the folder with mode 0700.

## R4-4. The trace no longer says which shell ran

- **Round:** 4, commit `b02785b6`
- **Severity:** low
- **Status:** fixed in `f042ccb8`, checked in round 5
- **Where:** `crates/ot-eval/src/main.rs`, `settings`.
- **Reproduce:** Compare the first line of two traces. 0.7.0 has `shell`, `maxSteps`, and for a recording `mcp_tape` and `mcp_answers`; Rust has none of them. `docs/eval/runner.md` tells the reader to compare runs per shell by `settings.shell`.
- **Expected:** What must stay equal between two runs is in the header.

## R4-5. Smaller differences in the evals

- **Round:** 4, commit `b02785b6`
- **Severity:** low
- **Status:** fixed in `f042ccb8`, checked in round 5
- **Where:** `crates/ot-eval/src/cassette.rs`, `crates/ot-eval/src/main.rs`.
- **What:** 0.7.0 cannot replay a recording made by Rust ("Không có tool MCP nào"): the `initialize` line has `"params":null` and `"instructions":null`, and the server's version is lost. `ot-eval skills` without `--only` asks 14 cases where 0.7.0 asks a fixed set of 10, so old and new results do not compare. Fine to leave, if the decision list says so.

## R4-6. Made-up keys in tests set off GitHub's secret scanner

- **Round:** 4, commit `b02785b6`
- **Severity:** low
- **Status:** fixed in `f042ccb8`, checked in round 5
- **Where:** `tests/golden/calls/core__memory__store__secrets.json` and `core__memory__store__text.json`.
- **What:** The strings look like keys to the scanner, so the owner gets a mail each time.
- **Suggested fix:** Keep the made-up keys in two parts in the file and join them in the test, as is usual for detector tests. The old commits keep the alert, which the owner can close as "used in tests".

## Still to do in phase 8, not counted as findings

- `README.md`, `README.en.md`, `CONTRIBUTING.md`, `SECURITY.md` if needed, `docs/release.md`, `docs/mcp.md`, `docs/contracts.md` and `docs/eval/*.md` still tell people to run Bun or name `.ts` files that are gone.
- `docs/migration/tests.md` still lists the eval, routing and provider tests as pending, though tests for several of them were added in `125a498b`.

# Round 3

## R3-1. The app crashes after /new when the user scrolls or presses Ctrl+O

- **Round:** 3, commit `7d80244`
- **Severity:** high
- **Status:** fixed in `f042ccb8`, checked in round 5
- **Where:** `crates/ot-tui/src/chat/mod.rs`, `scroll()` and `keep_place()`, called with the old `layout`.
- **Reproduce:** Get an answer longer than the window, type `/new`, then press PageUp, Ctrl+Home or Ctrl+O, or turn the wheel. Every time, in the release build: "index out of bounds: the len is 0", exit 1. The start screen does not draw the conversation, so the rows of the old one stay in `layout` until the next message.
- **Expected:** Nothing happens.
- **Suggested fix:** Reset `layout` in `Chat::clear()`, and let `scroll()` and `keep_place()` accept an entry that is gone (a dropped draft can remove one too). With both changes in my copy, random keys, mouse events and window sizes found no other crash.

## R3-2. A tool line crashes the app when its "(" stands where the line is cut

- **Round:** 3, commit `7d80244`
- **Severity:** high
- **Status:** fixed in `f042ccb8`, checked in round 5
- **Where:** `crates/ot-tui/src/chat/rows.rs`, the row of a closed tool call: `at.min(shown.find('(').unwrap_or(shown.len()))`.
- **Reproduce:** In a window 100 columns wide, a `glob_files` call whose pattern is 76 letters followed by `(x)`. Any tool label works when its first "(" falls on the cut, such as a long shell command. "end byte index 87 is not a char boundary; it is inside '…'", exit 1. The turn is lost, as it was not saved yet.
- **Expected:** The line is cut and drawn.
- **Suggested fix:** Use `shown.find('(').unwrap_or(shown.len())` alone. The old position belongs to the uncut label.

## R3-3. A link in an answer can send its own codes to the terminal

- **Round:** 3, commit `7d80244`
- **Severity:** high (security)
- **Status:** fixed in `f042ccb8`, checked in round 5
- **Where:** `crates/ot-tui/src/ui/markdown.rs`, `Tag::Link`; `crates/ot-tui/src/ui/term.rs`, where the address is written.
- **Reproduce:** With links on (Windows Terminal, or `OPENTRADING_HYPERLINKS=1`), an answer with `[x](http://a.vn/&#27;\\&#27;]52;c;SEFDS0VE&#7;z)`. The Markdown parser turns `&#27;` into a real escape character, and the address goes to the terminal as it is. The terminal gets a complete OSC 52 code, which sets the clipboard. A web page the model reads could get such a link into an answer. 0.7.0 does not send that link.
- **Expected:** No control character ever reaches the terminal from an address.
- **Suggested fix:** In `links::style()`, refuse an address that holds a control character, or percent-encode it. Keep the case as a test on the bytes written.

## R3-4. SIGINT ends the app without saving and leaves the terminal broken

- **Round:** 3, commit `7d80244`
- **Severity:** medium
- **Status:** fixed in `f042ccb8`, checked in round 5
- **Where:** `crates/ot-tui/src/screen.rs`, `stopped()`.
- **Reproduce:** `kill -INT` while an answer runs, or Ctrl+G with an editor that leaves Ctrl+C to the terminal (`EDITOR` set to a script that sleeps), then Ctrl+C. The process ends with 130, the running turn is not saved, and after `kill -INT` the terminal keeps the mouse mode and the other screen. SIGTERM and SIGHUP are fine.
- **Expected:** As 0.7.0, which leaves the normal way (`src/tui/main.tsx`): saved, terminal restored, exit 0.
- **Suggested fix:** Listen for SIGINT too. While an outside editor runs, ignoring it would be even better.

## R3-5. In a low window the approval card hides part of the command without saying so

- **Round:** 3, commit `7d80244`
- **Severity:** medium
- **Status:** fixed in `4119cf5c` by the new approval card, checked in round 6
- **Where:** `crates/ot-tui/src/dialogs/approval.rs` and `crates/ot-tui/src/dialogs/mod.rs`, `draw()`.
- **Reproduce:** A shell command of five lines. In 80 × 16 only three lines show, and the line "… còn 4 dòng" is cut away with the rest. In 80 × 12 no line of the command shows at all, yet Enter approves it. 0.7.0 keeps the note in 80 × 16.
- **Expected:** The user always sees that something is hidden, and never approves a command of which nothing shows.
- **Suggested fix:** Count the note as part of the room, give the command at least a few rows before the choices, and let the arrow keys or PageUp scroll it.

## R3-6. The field "Ngành" stays for a sector or a market

- **Round:** 3, commit `7d80244`
- **Severity:** low
- **Status:** fixed in `f042ccb8`, checked in round 5
- **Where:** `crates/ot-tui/src/dialogs/notebook.rs`, `thesis()`.
- **Reproduce:** `/luandiem FPT`, then choose "ngành" or "thị trường" as the kind. The field stays, and what is typed there is dropped without a word.
- **Expected:** As 0.7.0: the field is there only for a ticker.
- **Suggested fix:** Hide it for the other two kinds.

## R3-7. A page full of unclosed script tags takes too long

- **Round:** 3, commit `7d80244`
- **Severity:** low
- **Status:** fixed in `f042ccb8`, checked in round 5
- **Where:** `crates/ot-core/src/tools/web/markdown.rs`, `is_absurd()`.
- **Reproduce:** `<script ` × 100,000 (800 KB) takes 5 s and `<title>` × 100,000 takes 4.6 s; the time grows with the square of the size, and the tool's time limit cannot stop it.
- **Expected:** Well under a second.
- **Suggested fix:** When no closing tag is found, take the rest of the page as script content, or walk the tags by hand instead of with one expression.

## R3-8. The Package run fails on Windows

- **Round:** 3, commit `7d80244`
- **Severity:** low, but it blocks the check
- **Status:** the same as W-15, fixed in `125a498b` by the laptop's notes
- **Where:** `.github/workflows/package.yml`, the step "ot update to a newer build".
- **Reproduce:** Run for `7d80244`: "failed to remove file target\\debug\\xtask.exe, Access is denied". The step before still runs `cargo xtask serve`, and the new version number makes cargo build `xtask.exe` again.
- **Expected:** The step runs.
- **Suggested fix:** Serve from a copy of `xtask.exe`, or stop the first server before this step. 

# Round 2

## R2-1. A nested page can still abort the app (R1-3 again)

- **Round:** 2, commit `9921417`
- **Severity:** high
- **Status:** fixed in `21e7344`, checked with 60 pages; see R3-7 for one slow case
- **Where:** `crates/ot-core/src/tools/web/markdown.rs`, `is_too_deep()`.
- **Reproduce:** Release build, on a tokio blocking thread. The count over raw tags misses what the parser really nests, so these pass it and end with "stack overflow, aborting", exit 134: `<table><tr><td></zz></zz>` × 1,500 (37 KB), `<b/>` × 20,000, `<rt>` × 20,000, `<optgroup>` × 20,000 (80 to 200 KB). `<div/>` and `<div></zz>` × 20,000 run for more than 15 s. A closing tag that matches nothing lowers the count, `/>` does not close an HTML element, and `rt` and `optgroup` do nest outside their parents.
- **Expected:** At most an error, or plain text, for that page.
- **Suggested fix:** Measure the parsed tree instead of the text: `Document::from` survived all of these here (up to 80,000 levels, 5 s at worst), and so did an iterative walk that counts depth. Then choose between the renderer and plain text before Readability runs. Keep these pages as tests.

## R2-2. About 26 bold and italic tags inside each other freeze the page reader

- **Round:** 2, commit `9921417`
- **Severity:** high
- **Status:** fixed in `21e7344`, checked
- **Where:** `crates/ot-core/src/tools/web/markdown.rs`, `Writer::marked()`.
- **Reproduce:** `<p>` + `<b><i>` × 20 + `gia` + `</i></b>` × 20 + `</p>`, 316 bytes: still running when I stopped it. 20 levels take 0.5 s, 24 take 5 s, 26 more than 12 s. When the inner text already holds a mark, the children are rendered a second time, so each level doubles the work. It runs in `spawn_blocking`, which the tool's time limit cannot stop, so one core stays busy. Pages with bold tags that are never closed can reach this by accident.
- **Expected:** Milliseconds, as before the new renderer.
- **Suggested fix:** Render the children once and reuse that text, or pass down which marks are already open. `link()` renders twice in one case too.

## R2-3. Ordinary pages with HTML inside a script lose their tables

- **Round:** 2, commit `9921417`
- **Severity:** medium
- **Status:** fixed in `21e7344`, checked
- **Where:** `crates/ot-core/src/tools/web/markdown.rs`, `is_too_deep()`.
- **Reproduce:** A page with `<script>var d=[` + 300 × `"<div class=a><p>x<\/p><\/div>",` + `];</script>` and a small table. Tags inside the script count as opened, and `<\/div>` does not count as closed, so the page is read as plain text: `Ma Gia` / `FPT 120` with no columns.
- **Expected:** The script is ignored and the table is a table.
- **Suggested fix:** Solved by R2-1's fix. Otherwise skip `script`, `style`, `template`, `textarea` and `title` content in the count.

## R2-4. A section title under the header row becomes part of every column's name

- **Round:** 2, commit `9921417`
- **Severity:** medium
- **Status:** fixed in `21e7344`, checked
- **Where:** `crates/ot-core/src/tools/web/markdown.rs`, `Writer::table()`.
- **Reproduce:** Header `Ma | Q1`, then a full-width `<th colspan=2>Tai san</th>`, a data row, `<th colspan=2>No</th>`, a data row. Rust gives the header `Ma / Tai san | Q1 / Tai san`, so the rows under "No" (debt) also stand under "Tai san" (assets). Balance sheets are often laid out this way.
- **Expected:** `Ma | Q1` as the header, and each section title as its own row.
- **Suggested fix:** Do not join a header row that is a single cell over the full width when it comes after a normal header row. A full-width title above the header row is fine as it is now.

## R2-5. A session line nested more than 128 levels is dropped

- **Round:** 2, commit `9921417`
- **Severity:** low
- **Status:** fixed in `21e7344` up to 1,000 levels, by reading
- **Where:** `crates/ot-base/src/js.rs`, `parse()`.
- **Reproduce:** A 0.7.0 session with a tool result nested 200 levels: 0.7.0 loads 3 messages, Rust 1. Found in round 1, left out of that list by mistake.
- **Expected:** The message is loaded.
- **Suggested fix:** `serde_json`'s recursion limit; `unbounded_depth` with `serde_stacker`, or read such a value as text.

## R2-6. A test fails by chance on Ubuntu

- **Round:** 2, commit `9921417`
- **Severity:** low, but it blocks CI
- **Status:** fixed in `21e7344`: Ubuntu passes
- **Where:** `crates/opentrading/tests/print.rs`, `serve()`.
- **Reproduce:** The CI run for `9921417` failed on Ubuntu in `answers_in_every_format` (perplexity: connection cut, then refused). The test server reads once, answers and closes. When the request comes in two pieces, closing with unread bytes resets the connection. The app is not at fault.
- **Expected:** Green on every run.
- **Suggested fix:** Read the whole request (headers, then `content-length`), as `ot_golden::mock` does.

## R2-7. Two cases of `subagent.test.ts` marked done have no Rust test

- **Round:** 2, commit `9921417`
- **Severity:** test gap
- **Status:** two tests added; the other two gaps are still open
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
- **Status:** fixed, checked
- **Where:** `crates/ot-core/src/tools/web/convert.rs`, `markdown()`.
- **Reproduce:** `<table><tr><th>Doanh thu</th><td>100</td><td>200</td></tr><tr><th>LNST</th><td>10</td><td>20</td></tr></table>` gives `| Doanh thu | |` then `| 10 | 20 |`: 100 and 200 are gone and LNST's figures stand under Doanh thu. With two header rows (2026 over Q1 and Q2) the second is dropped. Without a header row, or with nested tables, every cell becomes its own paragraph.
- **Expected:** Every figure keeps its row and column label. 0.7.0 keeps the table's HTML or all its rows.
- **Suggested fix:** Markdown only for a table with exactly one header row of `th` cells and no nesting; otherwise keep the HTML with attributes stripped.

## R1-3. A deeply nested page aborts the app

- **Round:** 1, commit `df50902`
- **Severity:** high
- **Status:** fixed in `21e7344` with R2-1, checked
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

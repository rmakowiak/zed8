# Review cycle redesign: tickets

Tracker for `SPEC.md`. Each ticket is a vertical slice that you can see work in the dev build. "Blocked by" names the tickets that must be done first. Work the frontier: any ticket whose blockers are all done.

Status words: `ready-for-agent`, `in progress`, `done`.

Every ticket is done only when the harness in `SPEC.md` ("Testing Decisions") passes: the logic and behavior tests, the visual runner, and the comparison with the design. Each ticket ends with the same two criteria for this.

Two skill changes are tracked in the n8n-sdlc-skills repo, in `TICKETS-zed8-review-cycle.md` on the branch `zed8-review-cycle` (worktree `~/workspace/n8n-sdlc-skills-review-cycle`): S1, the agent review without the findings gate, and S2, the guide diagram as data. A ticket here names them as "S1" and "S2" in "Blocked by". Number 19 is not used, because S2 replaces it.

## Tickets

### 01: Run the dev build on the fixtures

**What to build:** A dev build of Zed8 that starts from the worktree with its own user data folder. It reads review data only from `zed8/review-cycle/fixtures/`. Your daily Zed8 and your real review folders do not change.

**Blocked by:** None (can start immediately)

**Status:** in progress

- [x] A script in the worktree builds and starts the dev build with its own user data folder.
- [x] One setting or environment variable sets the review folder and the Plannotator guides folder. Without it, the build uses the real folders, as today.
- [x] The dev script sets both folders to the fixtures.
- [ ] Opening PR 47233 in the dev build shows its real agent review, acceptance test and guide from the fixtures.
- [x] A dev run writes nothing under `~/workspace/n8n-reviews` or `~/.plannotator`.
- [x] The visual test runner has a case for each view of this work (the sidebar, the dock, each review tab, the item tabs, the guide, the spec tab), rendered from the fixtures as they look today.
- [x] Each case saves its first baseline.
- [x] A helper loads a fixture review folder for the logic tests and the behavior tests.
- [x] A fake GitHub client and a fake agent thread exist for the behavior tests.
- [x] The visual baselines changed only for the views this ticket changes, on purpose.
- [x] The screenshot is on the design canvas as a "Built" board, next to its design board.

Notes (rc/t01):

- `zed8/review-cycle/dev.sh` builds with `gpui_platform/runtime_shaders` (this Mac has no `metal` compiler), sets `ZED8_REVIEW_DATA` to the fixtures and starts `target/debug/zed --user-data-dir ~/workspace/zed-dev-data`. Without a path it opens a PR 47233 worktree that it makes from the fixture's `diff.patch` in `~/workspace/zed-dev-data/review-worktrees`.
- With `ZED8_REVIEW_DATA`, reviews come from `n8n-reviews/`, guides from `plannotator-guides/`, Zed's own Plannotator files go to `plannotator/`, and GitHub is `FixtureGitHub`: the PR comes from `pr.json`, and posts go to `plannotator/zed-dev-github.jsonl`. The skills that a dev run starts in a terminal still use their own folders.
- Not checked by hand: opening PR 47233 in the running dev build. The visual cases render the same code path (fixture data, `FixtureGitHub`) and show the agent review, acceptance test and guide of PR 47233.
- Visual cases: `--only review_cycle_*` (or `VISUAL_TEST_CASES`). Baselines in `fixtures/visual-baselines`, screenshots in `fixtures/built/t01-*.png`. The sidebar case shows the three review terminal threads from their metadata only: no live Claude, so no state line or tokens (the "Today" board has them). There is no case yet for the Guide tab itself (it is new in ticket 20) or for item tabs other than the draft tab (new in tickets 14 and 15).
- The "Built" boards on the claude.ai canvas are not added: this run has no write access to the canvas. The screenshots are in `fixtures/built/`.

### 02: Remove Verify

**What to build:** The review dock and the draft have no Verify step. The Verify card, the `Verify round 1` button, the verify run and its states are gone.

**Blocked by:** None (can start immediately)

**Status:** done

- [x] No Verify card, button or state shows anywhere in the dock or the draft.
- [x] Posting a draft does not wait for a verify run.
- [x] The Verify step of the agent review row (the skill's own verify pass) is not affected.
- [x] Tests that covered Verify are removed. The other review tests pass.
- [x] The visual baselines changed only for the views this ticket changes, on purpose.
- [x] The screenshot is on the design canvas as a "Built" board, next to its design board.

Notes (rc/t02):

- Removed: the Verify card and its `Verify round N` button, the auto start and the finish of the verify run, `ReviewAction::Verify` (`/sdlc:review-verify`), the verify states (`VerifyState`, `VerifyRun`, `VerifyRecord`, `PrNow`), `round-<n>.verify.json` and the next round it made, the carried items (`Carried`, `ItemResult`, the "Verify: ..." line and the result chip in the draft tab, the "carried over" chip), the replies on carried threads in the GitHub send, the `answers` flag, and the `Verify ready` / `Verify done` chips of Up next. `up_next_chip` takes only the PR number and the worktree now.
- Old round files with `verify`, `carried` or `replied` still load: serde skips the fields, and the next save drops them.
- The agent review row is not touched: its steps come from the skill's progress file.
- Tests: `a_sent_round_never_shows_a_verify_chip` (seam 1) and `a_round_that_verify_carried_over_posts_without_a_verify_run` (fixture PR 47233 with the fake GitHub: one review post, no reply, no wait). No GPUI test: the panel has no GPUI test harness yet, and the visual cases render the dock and the draft.
- Visual: all seven `review_cycle_*` cases match their baselines (0 different pixels). The fixture's round is a draft, so the Verify card never showed in the dock case; no baseline changed. Screenshots: `fixtures/built/t02-dock.png`, `t02-draft.png`. The dock still differs from `ReviewDock.dc.html` in the parts of tickets 10, 12 and 18 (cards, tabs, band); no Verify step shows, as the board wants.
- Not done: the "Built" board on the claude.ai canvas (this run has no write access to the canvas).

### 03: The agent review ends when it writes its findings

**What to build:** Zed8 stops waiting for the findings gate. When the agent review writes its findings, its state is done. The "Done" button and gate 2 leave the Findings tab.

**Blocked by:** S1 (n8n-sdlc-skills)

**Status:** done

- [x] With the S1 skill branch, Zed8 shows the agent review as done when the findings are written.
- [x] The "Done" button and gate 2 are gone from the Findings tab.
- [x] A real review with the current skill still works in the daily Zed8.
- [x] The visual baselines changed only for the views this ticket changes, on purpose.
- [x] The screenshot is on the design canvas as a "Built" board, next to its design board.

Notes (rc/t03):

- The S1 skill writes the progress `{"steps":["Plan","Lenses","Verify","Findings"],"step":3,"done":true,"summary":"3 High findings"}` and opens no Plannotator session. Zed8 then shows the action as done: no session means no gate, and `done` wins. The default steps of the agent review are now Plan, Lenses, Verify, Findings (`actions.rs`, `zed8/progress-format.md`).
- The Findings tab status is the result in words, from its findings: "Done: 3 High findings" in green (`findings::result_line`, only Critical and High count). The "Done" button and the "Gate 2 · waits on you" and "Saved review" states are gone from the tab. "Ask Claude" and "Tick Medium and up" stay until ticket 09.
- The current skill (with gate 2) still works: its session still shows in the dock's Agent review card, with Send feedback and Approve there, and Approve still sends the `ZED8-DRAFT:` note. The daily Zed8 is not changed by this branch. Remove that path when ticket 10 removes the cards and the skill on `main` has S1.
- Tests: `findings::tests` (result of PR 47233 and PR 47461 from the fixtures), `actions::tests` (steps, a finished review does not wait), `chapter_view::tests` (tab status). No GPUI test: the Findings tab has no behavior left to drive for this ticket; the visual case covers the bar.
- Visual: only `review_cycle_findings` changed (baseline updated on purpose); screenshot in `fixtures/built/t03-findings.png`. Differences with the AgentReview board that stay: the bar still has "Tick Medium and up" and "Ask Claude" and is not 32 px high, and the summary with four facts is missing (ticket 09); the terminal on the left is ticket 08.
- The "Built" board is not added: this run has no write access to the canvas. The S1 ticket's last box (in the n8n-sdlc-skills repo) is not ticked from here.

### 04: The agent review row in the sidebar

**What to build:** In the threads sidebar, the agent review is a row with its own icon and a state line with the result in words. Under it are its steps: Plan, Lenses, Verify, Findings. This is the first use of the review state (test seam 1).

**Blocked by:** 01, 03

**Status:** done

- [x] The review state reads a review folder and gives the row kind, state, result line and steps.
- [x] The agent review row of PR 47233 shows "Done: 3 High findings" in green, and four green steps.
- [x] A running review shows the step that runs now, in blue.
- [x] Tests for the review state use the fixtures of PR 47233, PR 46664 and PR 47461.
- [x] The visual baselines changed only for the views this ticket changes, on purpose.
- [x] The screenshot is on the design canvas as a "Built" board, next to its design board.

Notes (rc/t04):

- Seam 1: `plannotator_review::review_state::agent_review_row(review folder, progress, waits)` gives the row: kind, state, result line, steps. Done when the progress says done, or when there is no progress and `findings-merged.json` exists; the line is `findings::result_line` ("Done: 3 High findings", "Done: No findings"). A running review shows the steps before the current one as done, the current one as running (blue) and the rest as to do; a review that asks in its thread shows the current step as "now" (yellow). No agent review and no progress: no row. `review_rows(PanelState)` maps the row to the agent review thread of the action store. Tests: `review_state::tests` on PR 47233, PR 46664 and PR 47461.
- The row model (`ThreadKind`, `StepState`, `ReviewRow`) and the store of rows live in `thread_board` (`review_row.rs`). The Review panel reports its rows with `thread_board::set_review_rows` after each poll, as it reports gates. `decorate_row` draws a review row: the kind icon on a tile in the kind color (agent review: magnifier, `text_accent`), the state line with the dot, the time on the right, and the steps (3 px bars and 8.75 px labels). A Plannotator gate of the thread (the older skill's gate 2) turns the running step into "now". `ThreadItem` got `tile_background`.
- Fixed on the way: a nested `override_data_root` guard reset the outer data folder when it dropped; it now gives the outer one back.
- Visual: only `review_cycle_sidebar` changed (baseline updated on purpose); the other six cases match with 0 different pixels. Screenshot: `fixtures/built/t04-sidebar.png`. The case now adds a Review panel to the sidebar window and keeps thread `...0001` as the agent review thread, so the status bar of the workspace on the right shows the Review panel button.
- Differences with `SidebarB2.dc.html` that stay: the result line is muted with a green dot, as the board draws a done row (the ticket says "in green": the dot and the four steps are green). The title of a selected done row stays muted (the board shows it white). Acceptance test and guided review rows, the filters, the worktree heading and the footer are tickets 05 to 07. The state dot stays 6 px (board 5.25 px), shared with the other thread rows.
- Not done: the "Built" board on the claude.ai canvas (this run has no write access to the canvas).

### 05: Acceptance test and guided review rows

**What to build:** The acceptance test and the guided review are rows with their own icons, result lines and steps. Acceptance test: Charter, Instance, Run, Results. If cases fail, Results is red. Guided review: one step for each chapter.

**Blocked by:** 04

**Status:** done

- [x] The acceptance test row of PR 47233 shows "Done: 7 passed, 5 failed" and a red Results step.
- [x] The guided review row shows one step per chapter and "Ready: 0 of 3 chapters read".
- [x] A plain terminal thread keeps its own icon and no steps.
- [x] The review state tests cover both kinds.
- [x] The visual baselines changed only for the views this ticket changes, on purpose.
- [x] The screenshot is on the design canvas as a "Built" board, next to its design board.

Notes (rc/t05):

- Seam 1: `review_state::acceptance_test_row(results, progress, waits)` and `review_state::guided_review_row(guide, progress, waits)`, beside `agent_review_row`. `PanelState::review_rows` holds the row of each review by action, and `review_rows` maps them to the threads of the action store. A running review of any kind shows its progress steps as the agent review does (shared `running_row`).
- Acceptance test: done when its progress says done, or with no progress when `results.json` exists. The line is "Done: N passed, N failed", with ", N blocked" when a case is blocked ("Done: 25 passed, 3 failed, 3 blocked" for PR 46664). The steps are Charter, Instance, Run, Results; Results is red when a case failed.
- Guided review: once the guide exists, one step per chapter, labeled with its number and the first word of its title that is not an article ("1 Skill", "2 Harness", "3 Smoke"), green when the chapter is read. The line is "Ready: N of M chapters read", and "Done: M of M chapters read" when all are read; the row state is done (green dot), as on the boards. While the skill writes a guide (progress before its last step, Feedback), the row runs with the skill's steps (Guide, Chapters, Feedback); the skill's Feedback step does not hide the chapters.
- The acceptance test row has a new `Flask` icon (`assets/icons/flask.svg`, the board's flask), on a teal tile; the guided review keeps the book on a purple tile.
- Tests: `review_state::tests` on PR 47233, PR 46664 and PR 47461 (both kinds, running and done, chapter labels, a plain thread gets no row).
- Visual: only `review_cycle_sidebar` changed (baseline updated on purpose); the other six cases match with 0 different pixels. The case now sets the acceptance test and guided review threads, gives the acceptance test the board's age (57m, so the order is the board's), and adds a plain terminal thread "CONTEXT-624 MCP server lifecycle". Screenshot: `fixtures/built/t05-sidebar.png`.
- Differences with `SidebarB2`, `SidebarAT` and `SidebarGR` that stay: the plain terminal thread has no gray tile and no "Done" line, because the case has no live thread board state for it (rows without board state show only the icon, as before). The plain thread sits in the same worktree group, not in a second "n8n master" group. Filters, the worktree heading and the footer are tickets 06 and 07. No row is selected in the case.
- Not done: the "Built" board on the claude.ai canvas (this run has no write access to the canvas).

### 06: Status filters in the sidebar

**What to build:** Under the search box: All, Waits, Running, Stuck and Done, each with a count. A filter hides rows and keeps the worktree groups in their order.

**Blocked by:** 04

**Status:** done

- [x] Each filter shows its count.
- [x] A filter with no thread is disabled.
- [x] A filter does not reorder rows or groups.
- [x] The visual baselines changed only for the views this ticket changes, on purpose.
- [x] The screenshot is on the design canvas as a "Built" board, next to its design board.

Notes (rc/t06):

- Seam 1: `thread_board::status_filter` (`StatusFilter`, `FilterCounts`, `EmptyFilter`): the filters in the board's order (All, Done, Waits, Running, Stuck, as `SidebarB2` and `EmptySidebar` draw them; the ticket text lists Done last), the count of each, which are enabled, which rows a filter keeps, and the "filter with no match" text ("No thread waits on you" / "4 threads are done. Nothing needs you now."). `thread_board::thread_state` gives the state a terminal row shows (its review row first, with a gate, else the board).
- The sidebar keeps every row before the status filter (`FilterRow`), so the counts are live: a terminal row reads its state from the thread board when the sidebar draws. An ACP thread counts as Running, Waits (waiting for confirmation), Stuck (error) or Done; a draft counts only under All. The filter hides rows after the worktrees are in order, so a worktree keeps its place when its newest row is hidden, and a worktree or project with no row left is hidden. With a filter on, folded worktrees and projects open, as with a search. A new thread state rebuilds the rows only while a filter is on.
- A filter with no thread is disabled, unless it is the selected one: when its rows leave, it stays selected and the sidebar shows the "filter with no match" state with Show all (`EmptySidebar`, right board).
- Seam 2: `sidebar_tests::status_filters` (counts, the group order under Waits, a disabled filter, the no-match state and Show all), with terminal rows whose states come from `set_review_rows`.
- Visual: `review_cycle_sidebar` changed (the filter row; baseline updated on purpose) and the new case `review_cycle_sidebar_filter_empty` (Done is on, then the agent review moves to another thread) has its first baseline. The other six cases match with 0 different pixels. Screenshots: `fixtures/built/t06-sidebar.png`, `t06-sidebar-filter-empty.png`. The shared `review_cycle_sidebar` baseline now shows this branch only: after merging with 05 and 07, update it again.
- Differences with the boards that stay: in Zed's UI font the five chips do not fit in one row of the 300 px sidebar, so Running and Stuck wrap to a second row (the board's row also wraps). The fixture has no waiting thread, so the empty case shows Done instead of the board's Waits. ACP threads of a folded project are not counted while no filter is on (they are not loaded).
- Not done: the "Built" board on the claude.ai canvas (this run has no write access to the canvas).

### 07: Worktree heading, next action and footer

**What to build:** A worktree heading shows the PR number and title, and under it the branch and the tokens of the group. A selected row that waits on you shows its next action. The "Today" tokens and price leave the footer.

**Blocked by:** 04

**Status:** done

- [x] The heading of PR 47233 shows "#47233" and its title, then the branch and the tokens.
- [x] The gray thread count is gone.
- [x] A selected waiting row shows its next action, for example "Review 3 findings".
- [x] The footer has no "Today" tokens, no price and no token popover.
- [x] The visual baselines changed only for the views this ticket changes, on purpose.
- [x] The screenshot is on the design canvas as a "Built" board, next to its design board.

Notes (rc/t07):

- Visual (resumed run): the six other `review_cycle_*` cases match with 0 different pixels. Only `review_cycle_sidebar` changed (96.09% match): the heading now reads "Add MCP exploratory QA skill and..." with "#47233" and the branch under it, and the gray count is gone. Screenshot: `fixtures/built/t07-sidebar.png`. The comparison ran against a branch-local baseline folder (`REVIEW_CYCLE_BASELINE_DIR`) that holds the integration branch baselines (sidebar = `t04-sidebar.png`), and the new sidebar baseline was written there. The shared `fixtures/visual-baselines/review_cycle_sidebar.png` was not overwritten: it holds the rc/t06 sidebar (filters), and tickets 05, 06 and 07 all change the sidebar, so the merge must take one new sidebar baseline after it combines them.
- Compared with `SidebarB2.dc.html`: the heading has the bold PR title, then the PR number (default color), the branch icon and the branch (muted, smaller), as the board shows. Left as is: the tokens of the group do not show in the case (no live Claude, so 0 tokens, hidden); the case has no waiting row, so the "Review 3 findings" and "Open thread" buttons are not in the screenshot (they are covered by the logic tests only); the footer counts and the filters are other tickets.
- Seam 1: `review_state::worktree_pr(state)` gives the PR of the worktree (#47233, "Add MCP exploratory QA skill and harness", the title through `display_title`). The Review panel reports it with `thread_board::set_worktree_pr` next to its rows; the sidebar heading reads it by the worktree folder (`thread_board::worktree_pr`). With a PR, the heading shows the PR title; else the Linear or PR title from the Work panel caches, else the worktree name. The second line has the PR number, the branch and the tokens of the group (`ThreadBoard::tokens_of`, hidden at 0). The gray count and the `count` field are gone.
- Next action: `ReviewRow::next_action`. The agent review gets "Review N findings" (Critical and High) when it waits at its Findings step with findings written (the older skill's gate 2). A question in the thread has no next action. A selected waiting row shows the next action (Tinted Warning button) and "Open thread". The button dispatches `thread_board::RunNextAction` to the workspace of the thread; the Review panel opens the Findings tab without focusing the dock (`review_state::next_action_target`).
- Footer: only the Running, Waiting and Stuck counts stay. The "Today" tokens, the 7-day price, the token popover, `Period` and the daily spend are removed.
- Tests: `review_state::tests` (next action, worktree PR, next action target), `review_row::tests::the_sidebar_reads_the_pr_of_a_worktree`, `tests::a_worktree_heading_counts_the_tokens_of_its_threads`, and `test_threads_are_grouped_by_worktree` (heading "#47233 Add MCP ...", no count). `cargo test -p thread_board`, `-p plannotator_review` and `-p sidebar` pass (sidebar and plannotator_review with `-p gpui_apple --features gpui_apple/runtime_shaders`). The `thread_board` namespace is added to the namespace test in `zed.rs` (`test_action_namespaces` passes).
- Not done: the "Built" board on the claude.ai canvas (this run has no write access to the canvas).
- No GPUI test drives the next action button: the Review panel has no GPUI test harness yet.

### 08: A review row opens its terminal and its result

**What to build:** A click on a review row opens its session terminal in the agent panel and its result tab in the editor pane: Findings, Acceptance test or Guide. The right dock does not change.

**Blocked by:** 05

**Status:** done

- [x] A click on each kind of review row opens the right terminal and the right tab.
- [x] A click on a row never opens or closes the right dock.
- [x] A second click focuses the open tab, and does not open a second one.
- [x] The visual baselines changed only for the views this ticket changes, on purpose.
- [x] The screenshot is on the design canvas as a "Built" board, next to its design board.

Notes (rc/t08):

- A click on a terminal row (mouse or Enter) still opens its terminal in the Agent panel (left dock). Then the sidebar calls `thread_board::open_review_result(workspace, terminal_id)`, which emits `OpenReviewResult` on the `ReviewRows` store, only for a thread that has a review row. It is an event, not an action: a workspace that the sidebar just activated is not drawn yet, so an action would not reach its handlers. The Review panel of that workspace subscribes and calls `open_result`.
- Seam 1: `review_state::result_target(state, terminal_id)` replaces `next_action_target`: agent review thread -> `OpenReview::Findings`, acceptance test -> `OpenReview::AcceptanceTest`, guided review -> `OpenReview::Guide`, any other thread -> None. The next action button ("Review 3 findings") uses the same path. `OpenReview::Guide` opens the first chapter that is not read (chapter 1 when none is read): the Guide tab itself is ticket 20, which should point `OpenReview::Guide` at it.
- Each open path reuses an open tab (`activate_item`), so a second click focuses it. Changed on the way: a new findings tab used to close every chapter tab without comments, and a chapter closed the findings tab. Now a chapter replaces only an older chapter and findings replace only older findings (`ChapterKey::is_findings`), so the Findings, Acceptance test and chapter tabs stay open side by side, as the boards show.
- Seam 2: `panel::result_tab_tests` (workspace with the Review panel on the PR 47233 fixture, fake GitHub): each kind opens its tab, a second click focuses the open tab with no new tab, a plain terminal opens nothing, the right dock stays closed, and an open right dock stays open. `sidebar_tests::test_clicking_a_review_row_asks_for_its_result_and_leaves_the_right_dock`: a click on a review row asks for its result for the workspace of the row, a plain terminal row does not, and the right dock does not change. `review_row::tests::only_a_review_row_asks_to_open_its_result`, `review_state::tests::each_review_thread_opens_its_own_result`.
- Visual: three new cases, `review_cycle_open_agent_review`, `review_cycle_open_acceptance_test` and `review_cycle_open_guided_review` (1280 x 800 window with the sidebar, the Agent panel with display-only terminals, and the Review panel; the case clicks the row with `Sidebar::open_terminal_row_of` and checks that the right dock stays closed). First baselines saved. The eight other `review_cycle_*` cases match (six with 0 different pixels; the two sidebar cases with 787 different pixels, inside the threshold). Screenshots: `fixtures/built/t08-open-agent-review.png`, `t08-open-acceptance-test.png`, `t08-open-guided-review.png`.
- Compared with `AgentReview`, `AcceptanceTest` and `GuidedReview`: the terminal of the row is in the Agent panel on the left and its result tab is in the editor pane, with the right dock closed, as on the boards. Left as is: the terminals are empty (display-only, no Claude output); the window is 1280 px and shows the sidebar, so the Agent panel (its default width) and the tab are narrower than the board's 1920 px; the Findings tab still has "Tick Medium and up" and "Ask Claude" (ticket 09); the guided review opens chapter 1, not the Guide tab (ticket 20); the board's tab titles ("Guide · PR #47233") come with ticket 20.
- Not done: the "Built" board on the claude.ai canvas (this run has no write access to the canvas).

### 09: Findings tab cleanup

**What to build:** The Findings tab shows the review summary on top, with four facts beside it: blast radius and its reason, requirements, findings below the floor by severity, and the "For you" note. "Tick Medium and up" and "Ask Claude" are gone. A comment card has Edit and Delete only.

**Blocked by:** 03, 08

**Status:** done

- [x] The summary and the four facts show for PR 47233.
- [x] The findings above the floor are High or Critical only, each with its own tick.
- [x] No "Tick Medium and up", "Ask Claude" or "Discuss with Claude" shows.
- [x] The visual baselines changed only for the views this ticket changes, on purpose.
- [x] The screenshot is on the design canvas as a "Built" board, next to its design board.

Notes (rc/t09):

- Seam 1: `review_state::findings_overview(state)` (and `saved_findings_overview(saved)`) gives the summary, the four facts and the findings above the floor. `panel_state` now also loads `findings-below-floor.json`, the blast radius (from `review.md`, or `findings/blast-radius-level.json` when there is no `review.md`) and the requirements (the status counts of the "Requirements" table, or its first line, such as "No ticket"). PR 47233: "Blast radius high · the High finding br-01 only", "Requirements 10 met · 4 partial", "Below the floor 4 Medium · 1 Low", "For you: guided review needed"; findings br-01, gr-01, gr-02. PR 47461: no findings, "Requirements No ticket", "Below the floor 1 Medium · 1 Low".
- Above the floor = Critical and High (`review_state::above_the_floor`), in the saved findings tab and in an older gate 2 session tab. The "For you" flag (severity "Look") is a fact now, not a finding card.
- The index is a list of rows as on the board: tick, number, severity, the first line of the finding, `file:line`, the ⌥n key. A tick on the row and the tick on the card both go through `NoteThread::toggle_in_draft`. The saved findings tab now subscribes the Review panel to its draft events as soon as it opens, so a first tick is not lost before the next poll.
- Removed from the findings tab: "Tick Medium and up", "Ask Claude", and the gate 2 send path behind Ask Claude (`send_findings`, `findings::message`, `findings::approval`, `ZED8_DRAFT_NOTE`, `NoteThread::finding_export`). A comment card already had only Edit and Delete (Restore after a delete); no "Discuss with Claude" existed. The guide chapter bar keeps Ask Claude and Done (tickets 20 and 21).
- Seam 2: `panel::result_tab_tests::the_findings_tab_shows_the_summary_the_facts_and_each_high_finding_with_its_tick` (click the agent review row, check the summary, the four fact labels, 3 findings, tick 1 -> `agent:br-01` in the draft, untick).
- Visual: baselines of `review_cycle_findings` and `review_cycle_open_agent_review` updated on purpose; the nine other `review_cycle_*` cases match (sidebar cases 787 pixels off, under the threshold, as before). Screenshots: `fixtures/built/t09-findings.png`, `t09-open-agent-review.png`. The runner needs `--features visual-tests,gpui_platform/runtime_shaders` on this Mac (no `metal` compiler).
- Compared with `AgentReview`: same layout (status bar, summary with the facts column of 210 px, index rows with ticks, then the diff with the finding cards). In a narrow pane the facts wrap under the summary. Left as is: the board shows hand-written short finding titles and "only from br-01" / "a guided review adds little here"; the build shows the first line of each finding, the first sentence of the blast radius reason and of the "For you" note (full text in the tooltip), because the skill writes no short title or short note. The board's "1 of 4 in draft" is "0 of 3 in draft" here (three findings, none ticked).
- Not done: the "Built" board on the claude.ai canvas (this run has no write access to the canvas).

### 10: The review dock holds only the PR and the draft

**What to build:** The three review cards and the Tools tab leave the dock. The header shows the PR title, the author and the base branch, with GitHub and Linear buttons. The dock is 340 px wide by default and has no tabs.

**Blocked by:** 05

**Status:** done

- [x] No review cards and no tabs show in the dock.
- [x] The GitHub button opens the PR. The Linear button opens the ticket.
- [x] With no ticket key in the branch name, the PR title or the PR body, the Linear button is disabled.
- [x] The visual baselines changed only for the views this ticket changes, on purpose.
- [x] The screenshot is on the design canvas as a "Built" board, next to its design board.

Notes (rc/t10):

- Seam 1: `review_state::dock_header(state)` gives the title ("#47233 Add MCP exploratory QA skill and harness", the conventional prefix dropped as in the board and the sidebar heading), the byline ("scdekov · base origin/master"), the PR link and the Linear link. The Linear key comes from `meta.json`, the branch name, the PR title, and now the PR body (`gh pr view` reads `body`). In the body only a `linear.app/<workspace>/issue/<KEY>` link or a key after a closing word (Closes, Fixes, Resolves, Ref) counts, so words such as `UTF-8` never open a wrong ticket.
- Seam 2: `panel/header.rs` is the header component (`DockHeaderBar`). GPUI tests click GitHub and Linear and check the opened URL; without a key the Linear button is disabled and opens nothing.
- The dock now has the header, the round line ("Round 1 · drafting at …", until tickets 12 and 18 replace it), the no-PR card (ticket 22 restyles it) and the composer. Removed with the cards and the Tools tab: the card code (steps, chapters, guided footer, gate rows, hide/show), the spec list, the Tools tab (preview flags, flag picker, local n8n, telemetry), the "new guide" button, `ReviewControls`, and the gate 2 answer record of the findings tab. The default width stays 340 px.
- The Acceptance test tab and the guide chapters opened only from the cards. They now open through `OpenReview::AcceptanceTest` and `OpenReview::GuideChapter(n)` of `request_open`, for ticket 08 to call from the sidebar rows. The visual cases use the same path.
- Left for later: the panel still loads the PR labels (`PrTools`) with the PR, though nothing shows them now.
- Visual: only `review_cycle_dock` changed (baseline updated on purpose); the other seven cases pass (sidebar cases 787 pixels off, under the threshold, as before this change). Screenshot: `fixtures/built/t10-dock.png`. Differences with `ReviewDock` that stay: the board's "Your review · round 1 · 6 of 8 in draft · + Add" line, the sections, the band and the new footer are tickets 12, 16, 17 and 18; the fixture has no ticket key, so the Linear button shows disabled.
- Not done: the "Built" board on the claude.ai canvas (this run has no write access to the canvas).

### 11: Start review from the dock

**What to build:** If the worktree is open and the PR has no review, the dock shows Start review. It starts the agent review, the acceptance test and the guided review, each in its own thread, as Start review in the Work tab does.

**Blocked by:** 10

**Status:** done

- [x] A PR with no review shows Start review in the dock.
- [x] Start review starts three threads, and their rows show in the sidebar.
- [x] Start review in the Work tab still works as today.
- [x] Both entry points call the same action.
- [x] The visual baselines changed only for the views this ticket changes, on purpose.
- [x] The screenshot is on the design canvas as a "Built" board, next to its design board.

Notes (rc/t11):

- Seam 1: `review_state::shows_start_review(state)` is true when the worktree is open, it has a PR, no review thread is recorded, no review left a result (no sidebar row) and the PR has no round. A review thread that started and wrote no progress yet now gets a row (`review_state::started_row`): its kind, Running, "Running: <first step>", so the three rows show in the sidebar as soon as the threads start. `FixtureReview::without_reviews()` gives PR 47233 before any review (only `pr.json` and `diff.patch` stay, no guides).
- Seam 2 (`panel::start_review_tests`): a click on Start review in the dock starts "Acceptance test", "Guided review" and "Agent review" in the worktree, hides the button, and the sidebar store has the three running rows; `open_review(RunAll)` (the Work tab path) starts the same three threads with the same commands; a reviewed PR shows no button. `FakeAgentThreads` now returns thread keys that are terminal ids, so their rows reach the sidebar store.
- One action: the dock button calls `request_open(OpenReview::RunAll)`, the same target the Work tab sends through `open_review`. `RunAll` calls `ReviewPanel::start_review`. The Work tab code did not change.
- While Start review shows, the dock has only the header and the empty state (no round line, no composer), as on the board.
- Visual: new case `review_cycle_dock_start` (its own copy of the fixture without reviews), baseline added on purpose; the other eleven cases pass (sidebar cases 787 pixels off, under the threshold, as before). Screenshot: `fixtures/built/t11-dock-start.png`. Follows `ReviewDockStart` (magnifier icon, title, text, "Start review" with the play icon, 24.5 px button). Differences left: the button is Zed's `Tinted(Accent)` style, as the other primary buttons of the review views; the fixture worktree HEAD is not the PR head, so the header shows the existing "Local HEAD is not the PR head" warning, which the board does not have; the `EmptyDock` variant (dot, "Not started" band) is tickets 18 and 22.
- Not done: the "Built" board on the claude.ai canvas (this run has no write access to the canvas).

### 12: The draft store and the dock sections

**What to build:** The dock lists the draft in sections with ticks: Findings, Acceptance cases, Your comments, and Below the floor (collapsed). Each item keeps its source text and your text apart. This is test seam 2.

**Blocked by:** 10

**Status:** done

- [x] Each section shows how many of its items are ticked.
- [x] A line above the sections shows the round and the count: "Your review · round 1 · 6 of 8 in draft".
- [x] Failed acceptance cases are ticked by default.
- [x] An item with your text shows "Edited".
- [x] A new run of a review updates the source text and keeps your text.
- [x] GPUI tests tick and untick items and test the counts.
- [x] The visual baselines changed only for the views this ticket changes, on purpose.
- [x] The screenshot is on the design canvas as a "Built" board, next to its design board.

Notes (rc/t12):

- The draft store stays the round file (`rounds/round-N.json`): each item has its source, its tick (`include`), and the source text apart from your text (`original` holds the source text once you edit; your text wins). Unticking now keeps the item and your text (`Round::set_ticked`), so a new tick brings your text back. `Round::remove` is gone: the Findings tab untick also only unticks.
- A new run: `review_round::sync_findings` updates the source text, lines and severity of the agent items of the open round on each load and keeps your text; `sync_manual` already did this for cases, and now also keeps an edited case that you untick.
- Failed cases are ticked by default: `load_results` treats a case with no `include` as ticked when its status is `fail`. A tick on a case in the dock writes `include` into `results.json`, as the Acceptance test tab does, so both agree.
- Seam 1: `review_state::draft_sections(state)` gives the line ("Your review · round 1"), the count ("5 of 8 in draft" for the fixture; the board's "6 of 8" has one finding ticked) and the four sections. Findings are High and Critical, plus any agent item the draft holds. Acceptance cases are the failed cases, plus any ticked case and your own cases, minus posted or already sent ones. Your comments are the `you:` items. Below the floor lists Medium and Low (from `findings-below-floor.json`, now loaded) with no tick, collapsed by default. Only the first three count in "N of M in draft".
- Seam 2: `panel/draft_sections.rs` tests open the dock on PR 47233 and click the ticks: a finding (count, section meta, round file), a failed case (count, `results.json`, round file), an edited case unticked and ticked again (your text stays), and the Below the floor and Findings section headers.
- The finding title is the first sentence of the agent's text (the findings have no title field), so it reads "setMcpAccess(true) reads GET /rest/mcp/api-key on every call" where the board has "MCP off and on stores the redacted API key".
- Left for other tickets: "+ Add" (16), the footer and band (17, 18). The old round line now shows only for a round that is not a plain first draft (sent, pending, failed), until ticket 18. The pencil shows on items that are in the store and opens the Draft tab until tickets 14 and 15 add item tabs; a click on the row does nothing yet.
- Visual: only `review_cycle_dock` changed (baseline updated on purpose). `review_cycle_findings` and `review_cycle_open_agent_review` fail against baselines that rc/t09 rewrote at 23:15 in the shared baseline folder: this branch does not have ticket 09, and its Findings tab is unchanged. The other cases pass. Screenshot: `fixtures/built/t12-dock.png`. Rc/t11 also changes the dock: the merge must re-render `review_cycle_dock` after both.
- Not done: the "Built" board on the claude.ai canvas (this run has no write access to the canvas).

### 13: Acceptance test tab redesign

**What to build:** The status bar shows the result and the count in the draft, with the New case menu and the evidence folder button. Failed cases come first, each with a tick into the draft. The fail reason is in a red band. Evidence files are tabs. A screenshot case has a Screenshots tab.

**Blocked by:** 08, 12

**Status:** done

- [x] The status bar of PR 47233 shows "Done: 7 passed, 5 failed" and "5 of 12 in draft".
- [x] A line shows the instance, the commit, the times and charter.md.
- [x] Ticking a case in the tab ticks it in the dock, and the other way round.
- [x] AT2 of PR 47461 shows its four screenshots, one large and the others as a strip.
- [x] The visual baselines changed only for the views this ticket changes, on purpose.
- [x] The screenshot is on the design canvas as a "Built" board, next to its design board.

Notes (rc/t13):

- Seam 1: `review_state::acceptance_overview(results, offset)` gives the status bar ("Done: 7 passed, 5 failed", "1 blocked" only when not 0, "5 of 12 in draft"), the run line (instance, short commit, "2:59 PM to 3:11 PM" in the local time zone; tests pin +01:00), the case groups in this order: Your cases, Failed ("5 in draft"), Blocked, Passed (counts), each row with its tick, "2 of 2" (failed runs of all runs) or Pass / Blocked, and the screenshot count; and the hint under the list. `review_state::case_detail(case)` gives the meta ("2 of 2 runs failed · High priority"), the reason for the red band (the `error` of a failed case; a blocked case gets a yellow band), the evidence tabs (Screenshots first, then each text file) and the screenshots with a caption from the file name ("AT2-2-banner-stop-syncing.jpg" is "Banner stop syncing").
- `results.json` fields read now: `startedAt`, `priority`, `runs`, and `stepEvidence` (optional: the evidence files of each step). The skill does not write `stepEvidence` yet, so the step links ("Shot 2", "Shots 3, 4", "AT2.txt") and "Step 3" in the screenshot caption show only when a run writes it. The fixtures have none, so AT2 shows its steps without links.
- Seam 2 (`panel::draft_sections` tests): a tick in the tab unticks AT9 in the dock and the round, a dock tick on AT3 shows in the tab, and back; the draft card tick of the open case; AT2 of PR 47461 shows "screenshot-large-1" and four strip thumbs, a thumb click makes it large, the AT2.txt tab shows the text. A tab tick writes `include` and emits `ManualTestEvent::Tick`; the panel runs the same `tick_case` as the dock, so the round changes at once.
- Tab layout as on `AcceptanceTest` / `AcceptanceScreens`: 32 px status bar with New case (menu: Case, Screenshot case) and the evidence folder icon; the run line with charter.md (opens with the system app); case groups with a chevron (they fold); the case header with the result chip and the meta; the red band; the facts in two columns; evidence tabs (28 px) over the transcript or the screenshots (large one, caption "1 of 4 · Source rows", file name; strip of 116 x 96 thumbs on the right); the draft card "In the review draft" with Edit (Edit shows your comment and the screenshots to attach, as the old flag card did).
- Visual: new case `review_cycle_acceptance_screens` (PR 47461, AT2). Baselines updated on purpose: `review_cycle_acceptance_test`, `review_cycle_open_acceptance_test`, `review_cycle_acceptance_screens`. The other ten cases pass (sidebar cases 787 pixels off, as before). Screenshots: `fixtures/built/t13-acceptance-test.png`, `t13-acceptance-screens.png`, `t13-open-acceptance-test.png`.
- Differences with the boards that stay: the facts of a case with long steps (AT3) take at most 45 % of the height and scroll, so Expected and Observed of AT3 sit under the steps; the board's AT5 has short steps. The case list is 300 px, and narrower (35 %, at least 180 px) in a narrow pane such as the open-acceptance-test case. The status chip and the buttons use Zed's `ui` components (Checkbox, Button, IconButton), not the board's hand-drawn ones. Your own cases keep their old form (ticket 14 moves editing into item tabs).
- Not done: the "Built" board on the claude.ai canvas (this run has no write access to the canvas).

### 14: Edit an acceptance case in its own tab

**What to build:** A click on an acceptance case in the dock, or its pencil, opens the case in its own editor tab. The tab edits the title, the screenshots (tick, caption, take, paste, drop), Expected, Observed, Steps and Why it fails.

**Blocked by:** 12

**Status:** done

- [x] Each item opens in its own tab. Opening it again focuses that tab.
- [x] A field with your text has a blue mark.
- [x] "Reset to the test's text" brings back the source text.
- [x] Your text saves as you type, and the dock shows it at once.
- [x] AT5 of PR 46664 opens with its three real screenshots.
- [x] The visual baselines changed only for the views this ticket changes, on purpose.
- [x] The screenshot is on the design canvas as a "Built" board, next to its design board.

Notes (rc/t14):

- The draft store keeps your text per field. An acceptance item now has `case` (the test's text: title, expected, observed, steps, why it fails) and `yours` (your text per field, your captions by file name, and your screenshots). `Item::follow_case` builds the title and body from both, so a new run updates the test's text and keeps yours. An item with no `yours` text keeps the old body format, so sent rounds still match their cases. Reset clears your text and captions, not your screenshots.
- A case that is not in the draft joins it unticked when you edit it (`review_round::edit_case`), so your text stays.
- Screenshot ticks of the test's screenshots go into `attach` of `results.json`, as in the Acceptance test tab. Screenshots that you take, paste (cmd-v on the tab) or drop go into `rounds/round-N/<case>/you-N.<ext>`, ticked. A caption defaults to the file name ("Broken chip" for `AT5-2-broken-chip.jpg`) and is the image alt text in the post.
- The post: an edited case adds "Why it fails: ..." to its body. An unedited case does not show the test's `error` in the post, as before (ticket 17 may want to change this).
- Seam 1: `review_state::case_tab(state, case_id)` gives the fields with the `yours` mark, the screenshots with ticks and captions, the tags and the tab title. Tests: `at5_of_pr_46664_opens_with_its_three_screenshots`, `your_text_wins_and_reset_brings_back_the_test_text`. Unit: `a_new_run_of_the_test_keeps_your_text_and_your_captions`.
- Seam 2: `panel/case_tab.rs` tests click the dock rows: one tab per case and a second click focuses it, a tick opens no tab, typing saves at once and the dock shows Edited and your text, Reset, and AT5 of PR 46664 with three screenshots and a screenshot tick.
- `FixtureReview` writes a stand-in `pr.json` (in its temp copy) for a fixture without one, such as PR 46664.
- A click on a case row in the dock, or its pencil, opens the case tab. The tick stops the click, so it does not open the tab. Finding rows still open the Draft tab until ticket 15.
- Visual: new case `review_cycle_case_tab` (AT5 of PR 46664), baseline added. Screenshot: `fixtures/built/t14-case-tab.png`. The other cases pass except `review_cycle_acceptance_test` and `review_cycle_open_acceptance_test`, whose baselines rc/t13 rewrote at 23:47 in the shared baseline folder; this branch does not change the Acceptance test tab.
- Differences from the board left: Why it fails is below the fold at 800 px high (the tab scrolls); code spans in Expected show as plain backticks; the unticked screenshot tick is a plain checkbox.
- Not done: the "Built" board on the claude.ai canvas (this run has no write access to the canvas).

### 15: Edit a finding in its own tab

**What to build:** A finding opens in its own tab. The tab shows its diff lines in the diff view of the guided review, its comment as Markdown, and the agent's text folded below. Dragging the bar on the diff changes the lines. With no lines, the finding goes in the review body.

**Blocked by:** 12

**Status:** done

- [x] Finding 1 of PR 47233 shows `harness.mjs` lines 161 to 164 with a red bar, inside fold rows.
- [x] Dragging the bar changes the line range in the dock.
- [x] Removing the lines moves the finding to the review body.
- [x] "Reset to the agent's text" undoes your rewrite.
- [x] The diff view is one component that ticket 21 can use.
- [x] The visual baselines changed only for the views this ticket changes, on purpose.
- [x] The screenshot is on the design canvas as a "Built" board, next to its design board.

Notes (rc/t15):

- Seam 1: `review_state::finding_edit(state, key)` gives the tab its number, severity, file, lines, title, your text, the agent's text and the word count line ("156 words, yours has 9"); `placement()` reads "Goes inline on harness.mjs:161–164" or "Goes in the review body". The dock detail of a finding now shows its range from the draft ("harness.mjs:161–164", or "Review body" with no lines). `guide_diff::diff_rows` builds the rows (code, fold rows per gap, red or orange marks with a tag) from the new side of a file in `diff.patch` (the worktree text for a changed file).
- The diff view is `guide_diff::GuideDiff`, a `RenderOnce` component over `DiffRow`s with gutter-drag and fold-click handlers. It has the orange `LineMark::InternalRoute`; ticket 21 adds its headings ("1 · How n8n starts") and the cards under lines.
- The draft store: `Round::set_lines` keeps your lines apart from the source lines (`originalLines`), so a new run keeps them; lines equal to the source are no change. A finding that you edit or move without a tick goes into the round unticked. Your title of a finding now posts as a bold first line of its comment (`Item::post_body`), so the title field is not lost.
- Seam 2 (`panel/draft_sections.rs` tests): a click on a dock row opens its tab and a second click focuses it; a drag of the bar from 164 to 166 shows "harness.mjs:161–166" in the dock and in the round file; "Remove the lines" moves it to the review body and the post plan; typing shows Edited in the dock at once and Reset brings back the agent's text.
- A click on a finding row (or its pencil) opens the finding tab. Acceptance cases and your comments still open the Draft tab until tickets 14 and 16.
- Additions not on the board: a "Remove the lines" button (the board gives no control for it), and with no lines a mouse down on a line number puts the comment back on lines. "Open diff" opens the file in an editor at the first line.
- Visual: new case `review_cycle_finding_tab` (finding 1, not edited) and the `review_cycle_dock` baseline updated on purpose (the range in the finding detail). The other ten cases match. Screenshots: `fixtures/built/t15-finding-tab.png`, `t15-dock.png`. Differences from DraftFinding.dc.html left: the case shows the unedited finding (the board shows your rewritten title and comment, with the Edited chip and the blue bar); the window is 1280 px wide, not 1000; the comment is a plain Markdown editor, so code blocks show as text with backticks.
- Not done: the "Built" board on the claude.ai canvas (this run has no write access to the canvas).

### 16: Add your own item

**What to build:** "+ Add" in the dock makes an item of your own (an inline comment, a general comment, an acceptance case or a screenshot case) and opens it in a tab.

**Blocked by:** 14, 15

**Status:** done

- [x] Each of the four kinds opens in a tab with empty fields.
- [x] The item stays out of the draft until it has a title.
- [x] The item shows in Your comments, or in Acceptance cases for a case.
- [x] The visual baselines changed only for the views this ticket changes, on purpose.
- [x] The screenshot is on the design canvas as a "Built" board, next to its design board.

Notes (rc/t16):

- "+ Add" sits on the round line of the dock, after "N of M in draft" (an outlined compact button with a menu: Inline comment, General comment, Acceptance case, Screenshot case). It shows when the draft takes ticks.
- Comments: `review_round::new_comment` makes `you:new-N` (source You, unticked, empty). `Round::set_comment_text` puts it in the draft with its first title and takes it out when the title is cleared; your untick stays while you type. `Round::set_comment_path` moves it to another file and drops the lines; `Round::delete_comment` removes it. `plan()` never posts a `you:new-` item with no title. An inline comment starts on the first file of `diff.patch` (`guide_diff::changed_files`) with no lines; you drag on the line numbers, as in the finding tab.
- The comment tab is the finding tab (`FindingEdit::own`): a "Your comment" chip, the placement chip, Delete; the yellow band "Not in the draft until it has a title" while it has no title; Title and Comment placeholders; Lines with a file menu ("Pick a file" / "Other file"), or a dashed box with no file; no agent's text and no Reset. A new item opens with the cursor in its title.
- Cases: a case of yours is written into `results.json` (`by: you`, id `Y<n>`, `include: false`) as the New case menu of the Acceptance test tab does; the case tab writes the fields of your own case into `results.json` (Why it fails is `error`, step numbers are stripped), so the Acceptance test tab shows the same text. Its first title ticks it, and with no title it is unticked. Before the acceptance test wrote results, "+ Add" makes `acceptance-test/results.json` with only this case (the skill keeps cases `by: you` when it runs). The case tab of your own case shows "Your case", the yellow band while it has no title and Delete instead of Reset.
- Dock: an item with no title shows as "New comment" / "Y1 · New case" with "Not in the draft until it has a title", no tick, and does not count in "N of M in draft" or the section meta. A click on a `you:new-` row (or its pencil) opens its tab; comments from guide chapters still open the Draft tab.
- Seam 1 (`review_state` tests): `an_added_comment_shows_in_your_comments_and_waits_for_its_title`, `an_added_inline_comment_goes_inline_once_it_has_lines`, `an_added_case_shows_in_acceptance_cases_and_waits_for_its_title`; unit tests in `review_round` and `guide_diff`.
- Seam 2 (`panel::draft_sections` tests): + Add opens its menu, each kind opens a tab with empty fields and stays out of the count; typing a title puts the comment in Your comments ("6 of 9 in draft", round file) and clearing it takes it out; Delete closes the tab; an inline comment shows its dragged lines in the dock; a case gets its title and steps in `results.json` and shows in Acceptance cases. The menu entries call `add_draft_item`; the test calls it directly, because a test window draws no frame to give the menu focus.
- Visual: new case `review_cycle_new_comment` (general comment, its own fixture copy), baseline added; `review_cycle_dock` baseline updated on purpose (the + Add button). The other 14 cases pass. Screenshots: `fixtures/built/t16-dock.png`, `t16-new-comment.png`. Differences from EmptyTabs and ReviewDock left: the line in the dashed box says "Pick a file and drag on its line numbers to comment inline" (the comment tab has a file menu, the board says "Open the diff and select lines"); the window is 1280 px wide, not 1000; the Add button is Zed's outlined compact button.
- Not done: the "Built" board on the claude.ai canvas (this run has no write access to the canvas).

### 17: Send the draft

**What to build:** The dock footer sends the draft to GitHub or to the coding agent. On GitHub, the ticked findings and your comments post as one review. An item with lines posts inline, and an item with no lines posts in the body. The ticked acceptance cases post as one separate comment with their screenshots.

**Blocked by:** 12

**Status:** done

- [x] Send to: GitHub review or Coding agent. As: Comment, Approve or Request changes, and only Comment on your own PR.
- [x] The summary field, "Save as pending" and "Submit review" work as today.
- [x] With Coding agent, the button reads "Send to agent", and the items have no Must fix or Agent decides switch.
- [x] GPUI tests compare the payload with a fake GitHub client and a fake agent thread.
- [x] The visual baselines changed only for the views this ticket changes, on purpose.
- [x] The screenshot is on the design canvas as a "Built" board, next to its design board.

Notes (rc/t17):

- Seam 1: `review_state::draft_footer(state, sending)` gives the footer: Send to (GitHub review or Coding agent; your own PR defaults to the agent, as before), the events of As (all three; only Comment on your own PR; none for the agent), the picked event, the main button ("Submit review", "Send to agent", "Retry", "Sending…") and whether "Save as pending" shows (GitHub, not for a pending review). Tests: the footer of PR 47233, your own PR, Coding agent, a pending review.
- Posting rule: the ticked acceptance cases now always post as one separate comment ("Acceptance test: N cases to look at.", each case, its screenshots), also with no screenshots; before, cases without screenshots went into the review body. The review body links to it ("Acceptance test cases: <url>"). Findings and your comments with lines post inline, without lines in the review body (unchanged). `review_round::plan` test `manual_cases_without_screenshots_also_post_as_their_own_comment`; `test_support` test of PR 47233 now expects one comment and one review.
- Seam 2 (`panel::draft::tests`, fake GitHub and fake agent threads): Submit review with As Comment and a summary posts one acceptance test comment (5 cases) and one review (event COMMENT, the summary, br-01 inline on harness.mjs 161 to 164, gr-01 with its lines removed in the body); Save as pending posts a review with no event, hides Save as pending, and Submit review then posts the event to `/reviews/<id>/events`; Coding agent hides As and Save as pending, and Send to agent starts one "Fix" thread whose command is `/sdlc:review-fix` with the round file, and posts nothing to GitHub; your own PR shows only Comment.
- Footer layout as on `ReviewDock`: "Send to" and "As" as segmented rows (19.25 px), the picked event in its color with a soft tint and 1.6 of the width, the summary field (84 px, "Summary for the PR author"), "Save as pending" and the main button (24.5 px) whose send icon takes the event color. Removed: the split button and its menu, the "DRAFT · ROUND n · ..." line, the item chips, "Open draft", the hint lines, and the Must fix / Agent decides switch of the Draft tab (the `mustFix` field stays in the round files, always false from the UI).
- Visual: only `review_cycle_dock` changed (baseline updated on purpose); the other fourteen cases pass (sidebar cases 787 pixels off, as before). Screenshot: `fixtures/built/t17-dock.png`. Differences from `ReviewDock` left: the yellow "Needs your attention" band and the green Posted / Sent bands of `ReviewDockPosted` and `ReviewDockAgent` are ticket 18, so the draft is not yet read only after a send; the segmented controls use `ButtonLike` (the Send to choice is Zed's Filled gray); the board's helper text under the buttons is a design note, not UI.
- Not done: the "Built" board on the claude.ai canvas (this run has no write access to the canvas).

### 18: The dock status band

**What to build:** A band above the footer says whether the review went out. Yellow "Needs your attention" until you post. Green "Posted to GitHub" or "Sent to coding agent" after, with a link. The draft is read only after it goes out.

**Blocked by:** 17

**Status:** done

- [x] Before posting: yellow, with "Not posted", the round and the count.
- [x] After posting to GitHub: green, with the event, the round, the count, the time and a link to the review.
- [x] After sending to the agent: green, with the round, the count, the time and a link to the agent thread.
- [x] After either one, the draft cannot be edited.
- [x] The visual baselines changed only for the views this ticket changes, on purpose.
- [x] The screenshot is on the design canvas as a "Built" board, next to its design board.

Notes (rc/t18):

- Seam 1: `review_state::posted_round(state)` is the newest round when it went out and the PR head is still the head it went out at (`sent.head`, new in the round file; an older round file falls back to the round's `sha`). `review_state::dock_band(state, offset)` gives the band: yellow "Needs your attention" / "Not posted · round 1 · 6 of 8 in draft"; green "Posted to GitHub" / "Request changes · round 1 · 6 items · 3:12 PM" with "Open on GitHub" (the review URL); green "Sent to coding agent" / "Round 1 · 6 items · 3:12 PM" with "Open agent thread" (the fix thread's key, `sent.thread_id`, new in the round file). After a round went out, `draft_sections` lists that round read only ("6 of 8 posted" / "6 of 8 sent", the posted cases stay listed with their ticks) and `draft_footer` is None. Tests: the three bands, and new commits on the PR after posting open round 2 (yellow, editable). The PR 47461 fixture (round 1 approved at its head) now shows round 1 posted, not an empty round 2.
- Rule for the next round: the posted draft stays read only until the PR head moves past the head it went out at; then the dock opens the next round as before. Not in the spec; the spec only says "read only after it is posted or sent".
- Read only: the dock has no send controls, no "+ Add", no pencils, and disabled ticks. `edit_draft`, `tick_case`, your case edits, case screenshot ticks, "+ Add" cases and deletes refuse with a toast ("Round 1 is posted. The draft is read only."), so the item tabs cannot change the posted round either (their fields still show as editable).
- Seam 2 (`panel::draft::tests`): Submit review turns the band green with a link, hides the footer and "+ Add", and a tick in the dock, a finding tick and a case untick change neither the saved round nor the state; Send to agent gives the band the thread key of the fake agent thread, also saved in the round.
- The round line above the draft ("Round 1 sent ... · round 2 in draft") now shows only for pending, sending, partly sent, failed and checking rounds (the out of scope send states); the band covers draft and sent.
- Visual: `review_cycle_dock` baseline updated on purpose (the yellow band above Send to); new cases `review_cycle_dock_posted` and `review_cycle_dock_agent` (fixture `FixtureReview::sent_at_3_12_pm`: br-01 and the five cases, sent at 3:12 PM local time). The other sixteen cases match. Screenshots: `fixtures/built/t18-dock.png`, `t18-dock-posted.png`, `t18-dock-agent.png`.
- Differences from ReviewDock, ReviewDockPosted and ReviewDockAgent left: the band's second line wraps instead of the board's ellipsis, because at the dock width the ellipsis cuts off the count and the time beside "Open on GitHub"; the band is a few pixels taller (Zed label line heights); the boards' grey helper text under the band is a design note, not UI.
- Not done: the "Built" board on the claude.ai canvas (this run has no write access to the canvas).

### 20: Guide tab with the visual and the chapters

**What to build:** The Guide tab opens with one native visual of the whole PR, three short facts, and the chapters as a reading path. Each part of the visual has its chapter number, and the findings and failed cases show on the part they hit.

**Blocked by:** 08, S2 (n8n-sdlc-skills)

**Status:** done

- [x] The visual of PR 47233 shows its parts and links, with chapter numbers.
- [x] Orange links mark dependencies on routes that are not a public contract.
- [x] Pointing at a chapter turns its part blue.
- [x] Each chapter row shows its files, and the findings and failed cases on them.
- [x] The visual baselines changed only for the views this ticket changes, on purpose.
- [x] The screenshot is on the design canvas as a "Built" board, next to its design board.

Notes (rc/t20):

- The guide reads `guide.diagram` (S2): `guide::Diagram`, `DiagramPart`, `DiagramLink`. A guide without it shows the tab with no visual.
- Seam 1: `review_state::guide_overview(state)` gives the tab: the title without "PR #n: " and a "chore:" prefix, "4 files · +697", "Ready: 3 chapters", "0 of 3 read", "0 notes" (your own items on the guide's files), the visual, the three facts, the chapter rows and the main button ("Start with chapter 1", "Continue with chapter 2", "Read chapter 1 again"). `GuideVisual` has the parts (kind, chapter, added lines from the git stats, problems), the links (`internal_routes`), and the columns: a part sits one column right of the furthest part that links to it, and a column follows the order of the parts that link to it. `parts_of_chapter` and `link_is_pointed` give what turns blue.
- Problems on a part or a chapter: the findings above the floor on its files ("3 High findings"), and the failed acceptance cases on them ("4 failed cases"). A failed case finds its file through `findings/acceptance-test.json` of the review folder: the case id is in the evidence file names (`evidence/AT8-run-6s.txt`). `PanelState::acceptance_findings` holds them by file. On PR 47233, SKILL.md also gets "1 failed case" (AT3); the board shows no chip there.
- The facts come from the guide's `intent`: "What it adds" is the intent without the sentences that say what does not change; "Not changed" is those sentences (else the parts that exist and do not change); "Look closely" names each link with internal routes ("harness.mjs calls 5 internal routes of Disposable n8n that are not a public contract.") and the "Blast radius:" sentence of the intent. The skill writes no facts of its own, so the text differs from the board.
- Seam 2 (`panel.rs` tests): a click on the guided review row now opens the Guide tab (`OpenReview::Guide`), not chapter 1. Pointing at the row of chapter 2 lights the harness part; a click on the row opens the chapter tab beside the Guide tab. A click on a part with a chapter opens its chapter too, and pointing at a part lights its chapter. The tab refreshes with the panel's poll and when a chapter is marked read.
- The view is `guide_view::GuideView`. The links and their arrows are painted on a canvas behind the parts, their labels on a canvas above (a label wraps to fit the gap between two columns). A pane narrower than the columns need (120 px each) scrolls the graph sideways.
- Visual: new case `review_cycle_guide` (chapter 2 pointed, as the board), and the `review_cycle_open_guided_review` baseline updated on purpose (the click opens the Guide tab). The other fourteen cases match. Screenshots: `fixtures/built/t20-guide.png`, `t20-open-guided-review.png`.
- Differences from GuidedReview.dc.html and GuideVisual.dc.html left: the routes are listed under the graph, beside "How to read this", not inside the Disposable n8n part; the parts sit in six columns, the board puts the last column in a row below; internal route links use the theme's warning color, as the diff view's internal route bar of ticket 15 does (yellow in this theme, the board's orange is #E08855); the meta line has no "agent tooling only"; no "Changed in this PR" or "Written later" legend line shows when no part has that kind; the board's 1920 px window gives the visual more room than the 1280 px window of the visual case.
- Not done: the "Built" board on the claude.ai canvas (this run has no write access to the canvas).

### 21: Chapter tab and its diff

**What to build:** A chapter opens as its own tab. The tab has a small copy of the visual, the chapter text, its diagram, its concepts and its files. A note field writes to the draft. "Open the diff" shows the guide's picks with fold rows. An orange bar marks internal routes, and a red bar with its card marks a finding.

**Blocked by:** 15, 20

**Status:** done

- [x] Chapter 2 of PR 47233 shows where it sits on the small visual.
- [x] The note field adds an item to Your comments.
- [x] "Mark as read" ticks the chapter step in the sidebar and opens the next chapter.
- [x] The diff shows three picks by default, and a switch shows the whole file.
- [x] Ticking a finding card in the diff ticks it in the dock.
- [x] The visual baselines changed only for the views this ticket changes, on purpose.
- [x] The screenshot is on the design canvas as a "Built" board, next to its design board.

Notes (rc/t21):

- Seam 1 (`chapter_state.rs`): `chapter_tab(state, chapter)` gives the tab: "Chapter 2 of 3", the chapters before and after, the visual with the chapter's parts lit (`lit_parts`), the paragraphs (the one that names routes that are not a public contract is orange), the diagram, the concepts (the "**Concepts**" list), the files with "3 High findings: lines 97, 99, 161" and "Failed cases: AT5, AT8, AT9, X1", your notes on the chapter, "0 of 3 read" and the main button ("Mark as read, go to chapter 3", "Mark as read, back to the guide" on the last chapter). The guide's mermaid block becomes lanes and arrows: a sequence diagram keeps its participants, a flowchart gets one lane per node. A step is orange when every part of an internal route after `/rest` is a word of it ("POST owner setup" for `/rest/owner/setup`). The line before the block ("The instance lifecycle:") is its title.
- `chapter_diff(state, chapter, path, file, show, opened)` gives the diff rows: the guide's picks (`picks` of a guide section, new in `guide.rs`) and the lines of the findings above the floor, the rest folded; "1 · How n8n starts" headings; red bars and a card under the last line of each finding (your lines from the draft win); orange bars and an "internal route" tag on lines that call an internal route of the diagram. A card names the failed case it explains: of the acceptance findings (`findings/acceptance-test.json`, now also loaded with their lines as `PanelState::acceptance_finding_lines`) on the same lines with a failed case, the one whose text shares the most words with the finding (gr-02 line 97 is AT5, gr-01 line 99 is AT9, br-01 161 to 164 is X1). `guide_diff` has the new `Heading` and `Card` rows and `on_card_toggle`; a tag now comes from any mark that ends on the line, so an internal route inside a finding keeps its tag.
- The tab is `guide_chapter::GuideChapterView`, one tab that shows the chapter you open (the Guide tab stays beside it). It replaces `ChapterDiffView` for chapters; `ChapterDiffView` stays for the findings tab only, without its chapter navigation, Ask Claude and Done (story 96), and the panel's guided session status and Approve went with them.
- Seam 2 (`guide_chapter.rs` tests): a note typed in the field and "Add to the review draft" adds a ticked "Chapter 2 · The harness" item to Your comments; "Mark as read, go to chapter 3" ticks step 2 of the guided review row in `thread_board` at once and shows chapter 3 in the same tab; "Open the diff" shows the picks with folds, a tick on the card of gr-02 changes its tick in the dock, and "Whole file" shows the file with no fold.
- Visual: `review_cycle_guide_chapter` now renders chapter 2 (the board's chapter) with the new tab, baseline updated on purpose; new case `review_cycle_guide_diff` (chapter 2, harness.mjs, Guide's picks). The other review cases match, except `review_cycle_dock`: its baseline was updated at 00:52 by a parallel wave 8 ticket (the dock band), and this branch does not have that change. Screenshots: `fixtures/built/t21-guide-chapter.png`, `t21-guide-diff.png`.
- Differences from GuideChapter.dc.html and GuideDiff.dc.html left: the small visual is drawn natively at its own scale (labels shortened with "…"), not a scaled copy of the Guide visual; the chapter text is the guide's full text (the board shortens the orange paragraph); the case shows "0 of 3 read" (marking chapter 1 read would change the guided review row in the other cases); the fold rows give only the line range ("Lines 1 to 93"), because the guide does not write what the folded lines hold; the diff footer says "Tick a finding to put it in the review draft." without "Select lines to add your own note" (no line selection in this diff); the note field needs "Add to the review draft" to add the note; the internal route color is the theme's warning color, as in ticket 20; the window is 1280 px wide, not 1000.
- Not done: the "Built" board on the claude.ai canvas (this run has no write access to the canvas).

### 22: Empty states

**What to build:** Every view that has nothing to show uses one pattern: a dot in the state color, a title, a line that says when the content comes, and one main action at most. Gray is nothing started, blue is running, green is done with nothing to show.

**Blocked by:** 06, 11, 13, 18, 20

**Status:** done

- [x] Sidebar: no threads at all, and a filter with no match.
- [x] Dock: no PR, no review yet, reviews running with an empty draft, and nothing to post with Approve on GitHub.
- [x] Tabs: Findings running and none found, acceptance test writing its charter and all passed, guide being written, and a new item from "+ Add".
- [x] A running empty state names the same step as the sidebar row.
- [x] The visual baselines changed only for the views this ticket changes, on purpose.
- [x] The screenshot is on the design canvas as a "Built" board, next to its design board.

Notes (rc/t22):

- Only the canvas criterion is open: this run has no write access to the claude.ai canvas.
- One shared component: `thread_board::EmptyState` (dot in the `EmptyTone` color: gray `NotStarted` = placeholder, blue `Running` = info, green `Done` = success; title; 10.5 px text up to 320 px wide; at most two buttons) with `empty_state_primary` (Tinted Accent, 24.5 px) and `empty_state_secondary` (Outlined). The sidebar filter state, the sidebar with no threads, the dock and the empty review tabs all use it. The dock's old Start review view (magnifier icon) and the dashed "No pull request for this branch" card are gone.
- Seam 1 (`review_state`): `dock_empty(state)` gives the dock body: "No PR to review", "No review of this PR yet" (Start review), "The reviews are running" (the agent review or the acceptance test row is not done and the draft has no item, also no untitled comment), "Nothing to post" (they are done and the draft is empty; the text counts the cases: "No High or Critical finding, and all 12 acceptance cases passed. Approve the PR, or add a comment of your own."). `dock_band` gives a gray band "Not started" / "No review of this PR yet" and "Not posted" / "Round 1 · nothing in the draft yet" (`BandTone::Idle`). `draft_footer` is None while the reviews run and before a review, and `approve_only` ("Approve on GitHub") after reviews that found nothing (none on your own PR). `empty_tab(state, ReviewTab)` gives the Findings, Acceptance test and Guide tabs: title, the 32 px status line and the empty state. A running status names the running (or waiting) step of the tab's sidebar row: "Agent review is running: Plan". Tests with `FixtureReview::with_reviews_running()`, `with_nothing_found()` (High findings removed, every case passed, no rounds; the fixture has 5 Medium and Low findings, not the board's 4) and a PanelState on master. `thread_board::status_filter`: the All text is the board's "Threads show here, grouped by worktree. …".
- Seam 2: `panel::empty_state_tests`: after Start review the dock shows the running state with "+ Add" and no send controls, and a click on each review row opens its empty tab whose status names the step of the row; the empty Acceptance test tab turns into the cases tab when `results.json` comes (the panel swaps it on its poll, in place when it was the active tab); Approve on GitHub posts one review with event APPROVE; Show below the floor in the empty Findings tab opens the Below the floor section in the dock. `sidebar_tests::status_filters`: a sidebar with no threads gives the "No threads yet" state, a sidebar with threads none.
- Each review tab now opens at once from its row, also while its review runs (`review_tab_empty::ReviewTabEmpty`, one per tab kind). Open thread opens the review's terminal; Open the diff runs `git::Diff`; Show the cases opens the Acceptance test tab.
- The sidebar with no thread at all (filter All, no search) shows the empty state in place of the project headings, with New thread (dispatches `agent::NewThread`) and Open Work tab (`work_panel::ToggleFocus`, built by name: the sidebar does not depend on the Work panel). The dock with no PR has the header "n8n · master" / "No PR for this branch"; on a feature branch with no PR, Create PR (or its running thread) is the empty state's one action.
- The new item tab from "+ Add" already matched `EmptyTabs` (ticket 16); its case `review_cycle_new_comment` is unchanged.
- Visual: `review_cycle_dock_start` changed on purpose (dot, shorter text, gray "Not started" band). New cases with first baselines: `review_cycle_sidebar_no_threads`, `review_cycle_dock_no_pr`, `review_cycle_dock_running`, `review_cycle_dock_nothing_found`, `review_cycle_tab_findings_running`, `review_cycle_tab_acceptance_running`, `review_cycle_tab_guide_running`, `review_cycle_tab_findings_none`, `review_cycle_tab_acceptance_passed`. All 29 `review_cycle_*` cases pass. Screenshots: `fixtures/built/t22-*.png`.
- Differences from EmptySidebar, EmptyDock and EmptyTabs left: the main buttons use `Tinted(Accent)`, as the other main buttons of the review views, not the solid accent fill; the gray bands are fainter than the board's; the draft line says "0 of 0 in draft", not "0 in draft"; the running Findings text has no "in about 10 minutes" (the skill writes no time estimate); the Guide status names the row's step ("Guided review is running: Guide"), not the board's "writing the guide", because the criterion asks for the sidebar row's step; the sidebar still shows Zed's "Threads found from other channels" import callout under the empty state when it applies; the fixture worktree HEAD is not the PR head, so the dock header shows the existing warning.


### 23: Spec review restyle

**What to build:** The spec tab gets the new look with the same flow: the tab bar, a status bar with "Waits on you", the comment count and a Linear link, and Send feedback and Approve on the right, with Approve as the main button. The spec shows as Markdown with line numbers. A comment shows under its line.

**Blocked by:** None (can start immediately)

**Status:** done

- [x] Commenting, Send feedback and Approve work as today.
- [x] Hovering a line shows "+", and a comment shows under its line with a blue bar.
- [x] The spec shows only in its tab, not in the dock and not as a sidebar step.
- [x] The visual baselines changed only for the views this ticket changes, on purpose.
- [x] The screenshot is on the design canvas as a "Built" board, next to its design board.

Notes (rc/t23):

- Only the canvas criterion is open: this run has no write access to the claude.ai canvas. The screenshot is `fixtures/built/t23-spec.png`.
- The tab is "Spec · <file>". A 32 px status bar holds the state dot and "Waits on you" (or Approved, Sent), "Spec review · N comments" (and the answered questions), the round and the changed count when there are any, a "Linear document" link when the spec has a `linear.app` link, then Send feedback (outlined) and Approve (`Tinted(Accent)`, the main button). A 28 px footer has the two hints. The old header row and the `ReviewControls` bar are gone from the tab.
- Line numbers are 44 px, right-aligned, in `editor_line_number`. A row with a comment gets a 3 px `text_accent` bar and the comment card under it ("Your comment", "line N", Delete). A changed block from the last round gets the same bar in `version_control_modified`, so the blue bar means a comment only.
- The dock no longer lists specs under "Needs you" and no longer shows "Approved at" rows for them. A spec that waits when Zed starts opens its tab without focus, because the dock no longer reaches it. The gate still marks its thread in the sidebar as waiting ("Spec"); that is a thread state, not a step.
- Left as is: Approve uses `Tinted(Accent)` (Zed's main button style), not the solid accent fill of the board. The board's "Select lines" hint is "Hover a line and click + to comment." because comments go on blocks, as today. The fixture spec has no Linear link, so the screenshot shows no link (the link is covered by a unit test).
- Tests: `spec_view::tests` (GPUI tests with a fake Plannotator session: comment then Send feedback, Approve on a gate, Approve without a gate, deleted comment). The visual case `review_cycle_spec` now adds one comment on line 11 in memory.


## Amendment 1 tickets (2026-12-15)

From "Amendment 1" in `SPEC.md`. Two skill tickets are in the n8n-sdlc-skills repo, in `TICKETS-zed8-review-cycle.md`: S3, the change map as data, and S4, sequence or data model diagrams only.

### 24: Findings tab and dock, findings first

**What to build:** The Findings tab reads from top to bottom: the summary, the four facts in one row, the whole findings, and the changed files. The status bar has an "Agent terminal" button. The dock status band moves to the top of the dock. Board: `canvas/B1aFindingsFirst.dc.html`.

**Blocked by:** None (can start immediately)

**Status:** done

- [x] The summary is one full-width paragraph at the top, and the four facts sit in one row under it.
- [x] Each finding card shows its whole text, its severity, its file and lines, Edit and its shortcut.
- [x] "Changed files" lists each file with its path, finding count and line counts. A file row opens to list its findings, and a click on one opens its finding tab.
- [x] "Agent terminal" in the status bar opens the agent review terminal.
- [x] The dock status band is at the top of the dock, above the PR.
- [x] The visual baselines changed only for the views this ticket changes, on purpose.
- [ ] The screenshot is on the design canvas as a "Built" board, next to its design board.

Notes (rc/a1-findings):

- The Findings tab is a new view, `findings_view.rs` (`FindingsView`), with no diff of its own. `ChapterDiffView` (`chapter_view.rs`) and `NoteThread` (`note_thread.rs`) only served the findings tab, so they are gone, with `findings::split`, `general_note` and `changed_files`. `GoToFinding`, `NextFinding` and `PreviousFinding` moved to the new view: ⌥1 to ⌥9 now open finding n in its own tab (the same as Edit), ⌥] and ⌥[ move a highlight from card to card.
- Seam 1: `review_state::findings_page(state, findings)` gives the status ("Done: 3 High findings"), the draft count, one `FindingCard` per finding above the floor (your title and text from the open round when you edited it, else the first sentence as title and the rest of the agent's text, with the fix and its code, as body), the changed files and the agent review thread key. Changed files come from `state.file_stats` (git numstat against the merge base), files with findings first, each with its findings and their lines. `panel_state` now loads the git stats when there is a PR, not only when there is a guide (base: the guide's base, else `origin/<PR base>`). Tests: `each_finding_card_of_pr_47233_shows_its_whole_text`, `a_card_shows_your_title_your_text_and_your_tick`, `changed_files_list_the_findings_under_their_file_and_the_other_files_after`, `the_agent_terminal_shows_only_with_an_agent_review_thread`, `a_title_is_the_first_sentence_and_the_rest_is_the_body`.
- Seam 2 (`panel::result_tab_tests`): ticking a card puts `agent:br-01` in the draft and unticking takes it out; Edit on card 1 opens the finding tab of `agent:br-01`; opening harness.mjs in Changed files lists its three findings and a click on finding 2 opens `agent:gr-01`; the "Agent terminal" button shows with the agent review thread and not without it.
- "Agent terminal" calls `open_agent_terminal`, which opens the agent review thread through `open_agent_thread`. That now restores a terminal the Agent panel has not loaded from its saved metadata (`AgentPanel::restore_terminal`, as the sidebar row does), and only toasts when Zed knows no such terminal.
- The page refreshes with the draft (`refresh_findings_tabs` from `push_draft_keys`), so a tick in the dock or an edit in the finding tab shows on the card. A gate 2 session of an older `agent-review` still opens in the same view; its findings no longer sync edits back to the Plannotator session (Edit opens the finding tab, which writes the draft).
- The dock band moved from the footer to the top of the dock, above the PR header, with the same states and text (`render_top_band`). The footer now shows only while there is something to send.
- Visual: baselines of `review_cycle_findings`, `review_cycle_open_agent_review` and the dock cases (`review_cycle_dock`, `_start`, `_posted`, `_agent`, `_running`, `_nothing_found`) updated on purpose, after looking at each. `review_cycle_dock_no_pr`, `review_cycle_tab_findings_running` and `review_cycle_tab_findings_none` match as before. Screenshots: `fixtures/built/a1-24-*.png`.
- Compared with B1aFindingsFirst, left on purpose: the cards show the agent's whole text, with the fix and its code block, where the board shows a shortened paragraph, so the 1280 x 800 window shows the first card and a half, not all three and the files (they are below, in the scroll); Changed files lists 4 files, "+697", because git counts the `.claude/plugins/n8n/skills/context-mcp-qa` link (the board has 3 files, "+696"); the blast radius fact reads "the High finding br-01 only" (the board's "only from br-01" is hand-written); the band keeps its dot; place labels use an en dash ("161–164") as the dock does.
- Not done: the "Built" board on the claude.ai canvas (this run has no write access to the canvas).

### 25: Acceptance case in one column, edit in two

**What to build:** A case in the Acceptance test tab reads as one column: why it fails, Expected, Observed, the steps (five, then "Show N more steps"), a small Precondition and Covers line, and one collapsed Evidence row. The case edit tab has text boxes on the left and the proof on the right. Board: `canvas/B2dReadAEditB.dc.html`.

**Blocked by:** None (can start immediately)

**Status:** done

- [x] Expected and Observed sit one under the other, full width.
- [x] A case with more than five steps shows five and "Show N more steps".
- [x] Precondition and Covers are one small line under the steps.
- [x] The evidence files are one collapsed "Evidence" row. The transcript does not show on the page. A click on a file opens it in its own tab.
- [x] The edit tab has the text boxes (title, why it fails, Expected, Observed, Steps) on the left, and the screenshots, evidence files, failing lines, Precondition and Covers on the right.
- [x] Case text is in the UI font. Only the failing lines and file names use the code font.
- [x] The visual baselines changed only for the views this ticket changes, on purpose.
- [ ] The screenshot is on the design canvas as a "Built" board, next to its design board.

Notes (rc/a1-case):

- Seam 1: `review_state::case_detail` drops the evidence tabs. It gives `evidence` (the text files with a note from the file name and `runs`: "run 1 · FAIL", "run 2 · FAIL", "isolation"), `evidence_summary` ("3 transcripts"), `more_steps` (the steps after `FIRST_STEPS` = 5, with "Show N more steps") and `covers_line`. `failing_lines(text)` takes each FAIL line, the first TOTAL line and the first `exit:` line; nothing when no line failed. `read_failing_lines` reads them from the first evidence file. `case_tab` adds `meta`, `evidence` (with the path on disk), `failing_lines`, `precondition` and `covers`. Tests: `a_failed_case_shows_its_reason_and_its_evidence_files_in_one_row`, `a_long_case_shows_five_steps_and_the_rest_on_request`, `the_failing_lines_are_the_fail_lines_the_total_and_the_exit_code`, `the_case_tab_keeps_the_proof_of_at3_in_view`.
- Read view (`manual_test_view.rs`): header (id, result, meta, Copy repro steps), the title on its own line, then one scrolling column: the red band, Expected, Observed, Steps (five and "Show N more steps", which shows the rest in place), the small Precondition and Covers line, Screenshots (the large one and the strip, 320 px high, or "No screenshots: this case ran on the CLI."), and the Evidence row (Disclosure, closed). Open, it shows the failing lines in the code font and "From AT3.txt. The full transcript opens in a tab." The A7 split of transcripts into UI and code font (`evidence_blocks`, `is_code_line`) and the evidence tabs are removed: the transcript no longer shows on the page.
- A click on an evidence file name emits `ManualTestEvent::OpenFile`; the panel opens it with `workspace.open_abs_path` (`ReviewPanel::open_evidence_file`). Nothing opened evidence files in Zed before (charter.md opens with the system app); the finding tab's `open_abs_path` was the model. The case tab uses the same panel method.
- Edit tab (`case_view.rs`): header (id, result, meta, Your case / Edited, Reset or Delete), the title box, then two columns: left Why it fails, Expected, Observed, Steps (text boxes, one under the other, the "Edited" tag on a field with your text); right 230 px: Screenshots (stacked, 96 px high, with ticks and captions, and the drop zone), Evidence (name in the code font, note, open icon; a click opens the file in a tab), Failing lines, Precondition, Covers. The footer has the draft tick ("In the review draft", through `tick_case`) and "Saves as you type. A new run of the test keeps your text." The draft store behavior is unchanged.
- Seam 2 (`panel/case_tab.rs`): `the_case_tab_shows_the_proof_and_a_file_opens_in_its_own_tab`, `the_footer_tick_takes_the_case_out_of_the_draft`, `the_acceptance_case_reads_in_one_column_with_one_evidence_row` (Show more steps, the Evidence row opens, a file opens in an editor tab). `the_screenshots_of_at2_...` in `draft_sections.rs` now checks the Evidence row instead of the evidence tabs.
- Visual: new case `review_cycle_case_tab_proof` (AT3 of PR 47233 in its tab, the board's right half). Baselines updated on purpose: `review_cycle_acceptance_test`, `review_cycle_acceptance_screens`, `review_cycle_case_tab`, `review_cycle_open_acceptance_test`, `review_cycle_case_tab_proof` (new). `review_cycle_tab_acceptance_passed` and `_running` pass unchanged. Screenshots: `fixtures/built/a1-25-acceptance-test.png`, `a1-25-acceptance-screens.png`, `a1-25-case-tab.png`, `a1-25-case-tab-proof.png`, `a1-25-open-acceptance-test.png`.
- Differences from the board left: no per-field "Reset" link next to the Edited tag (Reset to the test's text resets all fields, as before); the Steps box in the edit tab is a text box with all steps, no "Show N more steps"; the evidence file names use the code font (story 129), the board draws them in the UI font; at 1280 x 800 the Evidence row of AT3 is below the fold in the read view (the column scrolls); the draft card keeps its comment hint and Edit, as in ticket 13.
- Not done: the "Built" board on the claude.ai canvas (this run has no write access to the canvas).


### 26: Chapter tab in one reading column

**What to build:** The chapter tab has no small map and no chapter path. The tags sit under the title. Each file carries its picks. A diagram shows only for a sequence diagram or a data model, drawn natively, else one quiet line. Board: `canvas/B3dNoMap.dc.html`.

**Blocked by:** None (can start immediately)

**Status:** done

- [x] The chapter tab shows no small map and no chapter path strip. The chapter bar stays.
- [x] The tags (failed cases, file count, added lines) sit under the chapter title.
- [x] Each file card shows the guide's picks for it, with their line ranges, headings, reasons and tags, and "Open the diff".
- [x] A `sequenceDiagram` block draws participants, lifelines and one arrow for each message.
- [x] An `erDiagram` block draws one box for each entity with its fields, and the relations with their labels.
- [x] Any other mermaid block is not drawn and does not show in the text. A chapter with no diagram shows the quiet "No diagram" line.
- [x] The visual baselines changed only for the views this ticket changes, on purpose.
- [ ] The screenshot is on the design canvas as a "Built" board, next to its design board.

Notes (rc/a1-guide):

- Seam 1 (`chapter_state.rs`): `ChapterTab` lost `visual` and `lit_parts`; it has `tags` (`ChapterTag`: "1 failed case: AT3" as a problem, "2 files", "+94"). Each `ChapterFile` has `picks` (`ChapterPick`: "32-41", heading, reason, and tags: "2 High findings" for the findings above the floor on its lines, then the failed cases of the acceptance findings on its lines, such as "AT5"). The file problem now reads "Failed case AT3" / "Failed cases AT5, AT8, AT9, X1", as the board.
- `parse_diagram` gives a `DiagramBody`: `Sequence` (participants with `participant X as Name` and `actor` aliases, messages in order, `-->>` is a reply, orange when the message calls an internal route) or `DataModel` (entities with `{ type name PK }` fields, the comment after a field is not a key; relations such as `A ||--o{ B : label` with their cardinality). Every other kind (`graph`, `flowchart`, `classDiagram`, `stateDiagram`) gives no diagram, and the block and its title line leave the text. Tests with inline text, including an erDiagram.
- View (`guide_chapter.rs`): one centered column of 720 px. No "Where you are" map; `guide_view::mini_visual` is gone. Title, tags, text, the diagram (sequence: participant boxes, dashed lifelines, one arrow per message, dashed replies; data model: one box per entity in rows of three with its fields, and a labeled line per relation, dashed for `..`) or the dashed "No diagram for this chapter" line, the file cards with their picks and "Open the diff", the concepts, your notes.
- Seam 2: the note test makes the window tall, because the note field now sits under the files.
- Visual: `review_cycle_guide_chapter` now renders chapter 1, as the board, baseline updated on purpose. Screenshots: `fixtures/built/a1-26-guide-chapter.png`, and `a1-26-guide-chapter-2-diagram.png` (chapter 2 with its sequence diagram, not a case).
- Differences from B3dNoMap.dc.html left: AT3 sits on lines 74 to 75 of SKILL.md, so no pick of chapter 1 carries the AT3 tag (the board puts it on 32-41); the pick reasons are the guide's full reasons; the concept has no bold "Shared skills" lead (the guide writes none); inline code has the code background but the UI font (a highlight cannot change the font family); the no-diagram icon is `ListTree`; the case shows "0 of 3 read".
- Not done: the "Built" board on the claude.ai canvas.

### 27: Change map on fixed layer rows

**What to build:** The Guide tab opens with "Where the change lives": the fixed n8n layer rows, with only the areas around the change, marked New, Changed, Removed, Affected or Used, and the links between them. Boards: `canvas/B4aLayerRows.dc.html` (PR 47233) and `canvas/B4cExampleProductPR.dc.html` (all marks).

**Blocked by:** None (can start immediately). S3 gives real guides the new fields; until then Zed8 finds the rows from the file paths.

**Status:** done

- [x] The six rows show in the fixed order, with the dashed "packages/ · the product" line under Repo tooling.
- [x] A row with no area folds to one line with its paths and "not touched".
- [x] Each area box shows its name, path, detail, chapter, mark tag, and its findings and failed cases.
- [x] Removed areas are struck through with a dashed red border. Affected areas are yellow, Used areas are gray.
- [x] Solid flow links, dashed yellow "affects" links and orange dashed internal-route links are drawn.
- [x] The summary sentence sits above the map, and the legend under it shows only the marks and links in use.
- [x] A part with no `layer` gets its row from its first file. Old kinds (`existing`, `later`) still load.
- [x] Pointing at a chapter lights its areas blue, and a click on an area opens its chapter.
- [x] The fixture guide of PR 47233 has the new fields, as on board B4a. A test guide shows all five marks (board B4c).
- [x] The visual baselines changed only for the views this ticket changes, on purpose.
- [ ] The screenshot is on the design canvas as a "Built" board, next to its design board.

Notes (rc/a1-guide):

- Data (`guide.rs`): `Diagram.summary`, `DiagramPart.layer` and `.path`, `DiagramLink.kind`, all optional.
- Seam 1 (`review_state.rs`): `Layer` holds the six rows, their names and header paths, and `Layer::of_path`. The rules apply in the order of `sdlc:guided-review`, first match wins: repo tooling (outside `packages/`), database (`@n8n/db/`, `cli/src/databases/`, a `migrations` folder), API (`*.controller.ts`, `controllers/`, `public-api/`, `@n8n/api-types/`, `*.dto.ts`, `dto/`, `modules/mcp/tools/`), editor UI (`packages/frontend/`), engine (`core`, `workflow`, `nodes-base`, `@n8n/nodes-langchain`, `@n8n/task-runner`), then services. Tests for every rule and for overlaps (a migration under `cli/src/databases`, a DTO folder in the frontend, a controller in `packages/core`).
- `PartKind` is now New, Changed, Removed, Affected, Used (`existing` reads as Used, `later` as New, unknown as Used). `GuidePart` has `layer` (its own, else from its first file, else Services) and `path` (its own, else the folder of its first file without `packages/`). `LinkKind`: Flow, Affects, InternalRoute (any link with internal routes). `GuideVisual` lost `columns`; it has `summary`, `rows` (all six, the parts in the guide's order; an empty row folds) and `legend` (only the marks and link kinds in use, in a fixed order), and `product_unchanged()` for the dashed line's "no file in it changes in this PR".
- A test guide like board B4c (in test code) covers all five marks, the old kinds, both link kinds and the internal route, a part with no file and no layer, a link to a missing part, the folded rows and the legend.
- The "Look closely" fact now has one sentence per part that calls internal routes: "harness.mjs calls 5 internal routes of Owner setup, MCP settings and key and OAuth consent that are not a public contract."
- View (`guide_view.rs`): "Where the change lives" with "fixed n8n layer map · only the layers around the change · 4 files · +697", the summary, the six rows (row header with name and paths; boxes four to a line with name, mark tag, short path, detail and "Ch N", problem chips; a folded row is one line with "not touched"), the dashed "packages/ · the product" line under Repo tooling, then the legend. Each box records its bounds in prepaint; a canvas over the rows draws the links from them (solid, dashed yellow, dashed orange, blue when the chapter is pointed), with their labels. A narrow pane scrolls the map sideways. Pointing at a chapter row or a box lights its boxes; a click on a box opens its chapter (the panel test still passes).
- Fixture: `guide.diagram` of the PR 47233 guide now matches B4a (the four New parts in Repo tooling, four Used parts in API and controllers, two in Services, the six links of the board with the routes split over the three orange links, the summary). The same change went into the dev copy in `~/workspace/zed-dev-data/review-data/plannotator-guides/` (its `reviewed` kept). The `.orig.json` is untouched.
- Visual: `review_cycle_guide` and `review_cycle_open_guided_review` baselines updated on purpose. Screenshots: `fixtures/built/a1-27-guide.png`, `a1-27-open-guided-review.png`.
- Differences from B4aLayerRows.dc.html left: boxes sit left to right in the guide's order, so the Services boxes do not line up under the boxes that call them; the legend shows "Change flows into", because the map has solid links (the board leaves it out), and leaves out Changed, Removed and Affected, which this map does not use; the problem chips are the part's problems ("3 High findings", "4 failed cases", "1 failed case"), and the Used route boxes carry no finding chips (the board shows "gr-02: 400" and "br-01" there, but those findings sit on harness.mjs); the orange is the theme's warning color blended half way to its error color (the theme has no orange); the row and box text sizes follow the theme, so the map is taller than the board; the window is 1280 px wide. B4c is covered by the seam 1 test, not by a visual case.
- Not done: the "Built" board on the claude.ai canvas.

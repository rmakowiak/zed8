# Plannotator review in Zed: build spec

This fork adds Plannotator's guided code review and spec review to Zed. The review shows as a Zed tab and a dock panel, bound to the worktree of the window.

Mockup (approved 2026-11-11, version 3): https://claude.ai/artifact/8E1RRDc2xRn584Tj6LBUg7

## Decisions

### Code review

- A code review is always for a GitHub PR. A branch without a PR shows the review entry as disabled, with the reason.
- You can review any PR: your own or another person's.
- The diff comes from local git: the merge-base of the PR base branch and the local HEAD. If the local branch and the PR head are different, Zed shows a warning.
- The guided review extends Zed's branch diff view ("git: diff branch"). It does not add a new view.
- The tab shows one chapter at a time. The dock lists all chapters with a reviewed tick.
- Claude's notes from the guide are inline blocks under their lines. They are foldable and have a ✦ mark.
- Mermaid diagrams render to an image with a local tool (`mmdc`).
- Comments are plain comments. There are no comment types (changed on 2026-11-11 after the first test).
- The decision buttons are Approve and Send feedback.
- You start a review from a "Review PR" button in the git panel or the branch diff toolbar, or from the command palette.

### Spec review

- An agent always opens a spec review. There is no manual entry.
- The spec uses the Plannotator format: text you comment on, plus question blocks with choices.
- Zed's markdown preview shows the spec, with comment blocks and question cards inside the preview.
- A new round highlights the changes since the last round. Old comments show as resolved or still open.
- Approve sends "approved" to Claude and records the status with a date. Nothing else happens.

### Both

- Zed gets a native UI on the Plannotator protocol. If Zed is not open, the browser stays the fallback.
- Zed always goes through a Plannotator session. If you start a review from Zed, Zed types the review command into the bound Claude terminal. Claude starts the session, and Zed joins it with no browser.
- Claude Code in the bound terminal thread writes the guide.
- Notes go to the thread that started the review. The tab header and the dock show the thread name, and a click opens a picker.
- Send goes to the Plannotator session that Claude waits on, never to the Zed Agent panel. Claude decides whether to post on GitHub.
- The reviewed state and unsent drafts live in Plannotator storage (`~/.plannotator/`).
- The UI uses Zed's own muted palette. Color appears only in diff bars, syntax and focus.

## Starting points in the Zed source

- Inline review comments and "Send review to agent" already exist behind the feature flag `diff-review` (`crates/editor/src/git.rs`, `crates/git_ui/src/branch_diff.rs`, `crates/feature_flags/src/flags.rs`).
- The shipped "Review Diff" button is a different feature. It opens a new Agent panel thread with a fixed review prompt plus the whole branch diff, and sends it (`ReviewBranchDiff` in `crates/agent_ui/src/agent_panel.rs`). There, the AI reviews the code. In guided review, the AI explains the code and you review it. Its `external_thread(… AgentInitialContent …)` call shows how Zed starts an agent thread with a prompt.
- A debug build honors `"feature_flags": {"diff-review": "on"}` in settings. A release build ignores overrides for users who are not staff.
- Plannotator protocol notes: `docs/agent-guides/server-and-storage.md` and `guides-and-shared-ui.md` in the Plannotator repo (github.com/backnotprop/plannotator).

## Fork rules

- Keep new code in its own crate. Change upstream files only through thin hooks: register the pane, add the dock panel, add commands.
- Rebase on upstream about once a month.

## Plan

All five steps work, tested by hand on 2026-11-11 against PR #43508 and a test spec.

1. Stock Zed with `diff-review` on. Done: the inline comment box works in the branch diff.
2. Send to Plannotator. Done:
   - "Send review" posts the inline comments to the newest live `review` session of the worktree (`/api/feedback`).
   - Upstream has no handler for `SendReviewToAgent`, so this crate is the only one.
   - If the send fails, the comments go to `~/.plannotator/zed-unsent/<ms>.md`.
3. Plannotator client. Done: guides, reviewed ticks (session API, or the guide file without a session), reply drafts and spec drafts.
4. Review panel and chapters. Done:
   - The dock panel shows the guide, its chapters with reviewed ticks, the session, and the Claude thread.
   - A chapter opens a diff tab with only its files. Claude's notes are inline threads that you can reply to.
   - "Review PR" (panel button or command palette) and "Start session" type `/sdlc:guided-review` into the Claude Code terminal thread of the Agent panel, or into a terminal that runs `claude`. If none runs, Zed starts `claude` in a new terminal with the command.
   - The skill `sdlc:guided-review` writes the guide, imports it, and starts the session with `--gate`.
   - The panel warns when the local HEAD is not the PR head.
   - The panel opens without focus when a new guide or session appears.
5. Spec review. Done:
   - An annotate session on a markdown file opens a spec tab by itself.
   - You comment on blocks and answer `:::question` blocks. Approve and Send feedback use Plannotator's export format.
   - A new round marks the changed blocks and shows the last round's comments as resolved or still open.

## Review actions (round 2)

Mockups: https://claude.ai/artifact/3xT22RtkpWWSdee7jQ6CSZ. The decisions come from a question round on 2026-11-13.

The Review panel shows three review actions as cards: Agent review (`/sdlc:agent-review`), Acceptance test (`/sdlc:acceptance-test`) and Guided review (`/sdlc:guided-review`). Each one runs in its own Claude terminal thread with the name of the action. They can run at the same time.

Decisions:

- The panel starts each thread and keeps its terminal thread ID with the action, per worktree, in `~/.plannotator/zed-actions/<worktree>.json`.
- Each skill writes its progress to `~/.plannotator/zed-actions/<worktree>/<action>.json`, in the format of `zed8/progress-format.md`. Zed passes the path with `--state`. The question round chose the review folder, but Zed picks the path so that the panel also works outside n8n.
- Needs you lists only real gates: plans, charters, gate 2 findings, test results, and the Create PR confirm. Each row names its action or its thread, and shows how long it waited.
- A hidden action stays hidden for this PR only.
- Start runs each skill in the worktree of the window. `agent-review` does not create a second worktree then, so its sessions stay in this window.
- A failed acceptance test case goes into the review body by default, never inline.
- Create PR adds the flags picked before the PR as `flag:` labels.
- Plan mode sessions of Claude Code (mode `plan`) count as specs.

Build order:

1. Panel overview: Needs you, the three cards with Start, step bars and hiding. Done on 2026-11-13, not tested by hand yet.
2. The Acceptance test results tab, from `acceptance-test/results.json`. Done on 2026-11-13: `manual_test_view.rs`. Every case with its proof: an image, a GIF with its frames, or a transcript. The Include box writes back into `results.json`.
3. Gate 2 findings in Zed, from the Plannotator external annotations. Done on 2026-11-13: `findings.rs` and the findings mode of `chapter_view.rs`. The tab shows every changed file with each finding as a thread. Edit sends a PATCH to the session. Delete stays in Zed until you send. Approve and Send feedback post the message to `/api/feedback`.
4. Feature flags and the preview environment, as in the Raycast My Work extension. Done on 2026-11-13: `tools.rs` and the Tools section. `gh` reads the labels and the n8n-assistant preview comment every 60 seconds. The picker lists PostHog Staging flags when `POSTHOG_PERSONAL_API_KEY` is set, and the `flag:` labels of the repo. Apply asks first, then changes labels with `gh`. Local n8n reads its port from `../meta.json`.
5. The screen for a branch without a PR, with Create PR. Done on 2026-11-13. Flags picked without a PR wait in the action store, and the Create PR thread gets them in its prompt.
6. Status in the threads sidebar, a count on the dock icon, a toast in Zed, and a macOS notification when Zed is in the background. Zed opens a tab by itself only for the thread that you used last. Done on 2026-11-13. A new gate of the active terminal thread of the Agent panel opens its tab. Any other new gate calls `AgentPanel::notify_terminal`: the dot in the threads sidebar, the sound, and Zed's pop-up when the thread is not in view. A toast shows the gate too. The Review dock button shows the count. Gates that wait when Zed starts only show in Needs you. The sidebar shows the dot, not a status line, because the sidebar code has open changes from other work.
7. A Telemetry row in Tools. Done on 2026-11-14. It shows when `../meta.json` has `telemetry: true`. Open runs `n8n-wt telemetry up && exec n8n-wt telemetry tail <name>` in a new terminal tab. With a name, `tail` passes `--instance <id>` to telemetry-inspector, so the TUI shows only the events of this worktree's n8n. n8n-wt reads the ID from the `deployment_key` table in the worktree Postgres and keeps it in `meta.json` as `instance_id`. `/rest/settings` shows the ID only to a logged-in user.

## Where the build differs from the decisions

- Chapters open in their own diff tab, not inside the branch diff view. The branch diff has no hook for a file subset.
- Mermaid renders as a text diagram with `~/.local/bin/mermaid-ascii`, not as an image with `mmdc`. `mmdc` needs a headless Chromium.
- Spec review is its own tab, not the markdown preview. The preview has no hook for comments and question cards.
- "Review PR" is in the Review panel and the command palette, not in the git panel or the branch diff toolbar. Those need upstream hooks.
- Plannotator sessions do not record which thread started them. Zed finds the thread from the process tree: the Plannotator server runs below the Claude process of a terminal.
- Several review sessions on one worktree: the panel lists each session with its thread, and you pick the one that gets Send feedback and Approve. Without a pick, the newest session gets them.
- "Review PR" and "Start session" go to the thread of the picked session. Without a session, the panel lists the Claude threads and you pick one.
- A spec review shows only in a window that has its worktree open: the worktree holds the spec file, or the Claude process behind the session runs in it. Zed reads the folder of each parent process of the Plannotator server. The browser hook uses the same rule, so a spec from a worktree that no Zed window has open goes to the browser.
- A new spec review opens its tab only. The Review panel stays closed, because it adds nothing to a spec review.
- Approve on a spec sends the answers and comments with the approval, in the same format as Send feedback. The Plannotator approve route accepts them.
- Spec comments and their input use the layout of the diff review comments: the avatar, a row on the surface color, and Close and Add buttons.
- A new spec round on a file dismisses an earlier session of that file that still waits (`POST /api/exit`), so its Claude stops waiting.
- The threads sidebar groups the rows of a project by worktree. Each worktree gets a heading, also when the project has only one worktree or one thread. The worktree with the newest thread comes first. This change is in `crates/sidebar/src/sidebar.rs` (`push_entries_by_display_time`, `render_worktree_heading`).
- Plannotator keeps no record of earlier comments. Zed keeps the last sent round in `~/.plannotator/zed-drafts/` and compares it with the new text.
- The browser fallback needs `PLANNOTATOR_BROWSER` set to `zed8/plannotator-browser` (see "Turn on the browser hook").

## Fork changes to upstream files

Keep this list short. Each item is a thin hook.

- `crates/feature_flags/src/store.rs`: `overrides_enabled` honors `settings.json` overrides in release builds too.
- `crates/editor/src/git.rs` and `editor.rs`: `take_review_comments_for_export` and `ExportedReviewComment`.
- `crates/git_ui/src/branch_diff.rs`: `BranchDiff::editor` is public, not test-only.
- `Cargo.toml`, `crates/zed/Cargo.toml`, `crates/zed/src/main.rs`: register the crate and call `plannotator_review::init`.

The crate reads the Agent panel (`visible_terminal_view`), the terminal panel and the markdown crate through their public APIs. It starts a named terminal thread with `AgentPanel::new_named_terminal`, which `zed8/UPSTREAM.md` lists.

## Crate layout

- `panel.rs` and `panel_state.rs`: the Review panel and the state that it polls every 2 seconds.
- `chapter_view.rs` and `note_thread.rs`: the chapter diff tab and the reply threads on Claude's notes.
- `spec_view.rs`, `spec_doc.rs` and `spec_store.rs`: the spec review tab, the spec parser and export, and the drafts and rounds.
- `start.rs`: "Review PR" and "Start session", which ask Claude Code.
- `actions.rs`: the review actions, their threads, hidden actions and progress files.
- `session.rs`, `guide.rs`, `client.rs`, `paths.rs`: Plannotator sessions, guides, HTTP and folders.
- `feedback.rs`, `rich_text.rs`, `input.rs`: the code review export, markdown with mermaid, and the one-line input.

## Turn on the browser hook

`zed8/plannotator-browser` lets Zed take a Plannotator session. If no fork Zed has the session's worktree open, it opens the browser. To turn it on, set this in `~/.claude/settings.json`:

```json
"env": {
  "PLANNOTATOR_BROWSER": "/Users/rmakowiak-n8n/workspace/zed/zed8/plannotator-browser",
  "ZED_FALLBACK_BROWSER": "Google Chrome"
}
```

Without it, Zed still shows spec and code review sessions, but the browser also opens.

## Build setup

- Rust comes from rustup in the home folder (`~/.cargo/bin`). The toolchain version is in `rust-toolchain.toml`.
- cmake is in a private venv, linked to `~/.local/bin/cmake`.
- Without Xcode, build with runtime shaders: `cargo build -p zed --features gpui_platform/runtime_shaders`.
- The debug build is slow to use. For daily use, build `--profile release-fast` (optimized, no link-time optimization). The binary is `target/release-fast/zed`.
- Start the fork with `zed8/run.sh [worktree]`. It removes the `CLAUDE*` and `AI_AGENT` environment variables. If Claude Code starts the fork without the script, Claude Code in a fork terminal acts as a child session and does not save its transcript.
- The fork uses its own data folder: `--user-data-dir ~/workspace/zed-dev-data`. Its `config` folder is a copy of `~/.config/zed`, with `"feature_flags": {"diff-review": "on"}` added. The extensions and the Claude Code agent come from `~/Library/Application Support/Zed`.

## Todo

- [ ] Update macOS, then install Xcode from the App Store. The App Store Xcode needs a newer macOS than 26.4. After the install, run:

  ```sh
  sudo xcode-select --switch /Applications/Xcode.app/Contents/Developer
  sudo xcodebuild -license accept
  xcodebuild -runFirstLaunch
  xcodebuild -downloadComponent MetalToolchain
  ```

  Then check that `xcode-select -p` prints the Xcode path and that `xcrun metal --version` works. A release bundle (`script/bundle-mac`) needs this. A debug build does not.

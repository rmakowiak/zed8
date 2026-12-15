# Review cycle redesign: spec

Source: the "Zed8 threads sidebar" design canvas (https://claude.ai/artifact/7xVgudBLqZYvsiRkdLwyhJ, local copy in `canvas/`) and the decisions in `DECISIONS.md` (a copy of `SIDEBAR_REDESIGN.md`), both from 2026-12-14. Where the two differ, this spec uses the later decision from the canvas comments.

## Dev build

This work must not change the Zed8 that Roman uses every day.

- The work happens on the branch `zed8-review-cycle`, in the worktree `~/workspace/zed8-review-cycle`. The `zed8` branch and the installed Zed8.app do not change until Roman merges.
- The worktree started from the `zed8` commit `166174eef9`. The uncommitted changes in the main `zed8` checkout are not in it.
- The dev build is a plain `cargo build`. It never runs `zed8/bundle.sh` or `zed8/install.sh`, so nothing goes into /Applications.
- The dev build starts with its own user data folder, as `zed8/run.sh` does: `--user-data-dir ~/workspace/zed-dev-data`.
- The dev build reads review data from `zed8/review-cycle/fixtures/`, not from `~/workspace/n8n-reviews` and `~/.plannotator`. The folders come from one setting or environment variable, so a dev run never writes into a real review. The fixtures are copies of PR 47233, PR 46664 and PR 47461, with their Plannotator guides.
- The skill changes (`sdlc:agent-review` without gate 2, `sdlc:guided-review` with the diagram as data) go on a branch in the n8n-sdlc-skills repo. Real reviews keep the current skills until the dev build is ready.
- `fixtures/` and `screenshots/` stay out of git (see `.gitignore`), because they hold review data of n8n PRs.

## Files in this folder

- `SPEC.md`: this spec.
- `DECISIONS.md`: Roman's decisions from the canvas comments.
- `TICKETS.md`: the tickets made from this spec.
- `dev.sh`: builds the dev Zed8 and starts it on the fixtures (`ZED8_REVIEW_DATA`).
- `canvas/`: the design canvas boards (`*.dc.html`) and `canvas.json`. Each board is the UI requirement for its part. They hold review text of n8n PRs, so they stay out of git (see `.gitignore`), like `fixtures/`. The claude.ai canvas has the same boards.
- `screenshots/`: the real acceptance test screenshots that the boards use.
- `fixtures/n8n-reviews/`: three review folders for the dev build and the tests.
- `fixtures/plannotator-guides/`: the guides of the same three PRs.

## Problem Statement

When Roman reviews a PR in Zed8, the review is spread over too many places and steps.

The Review dock holds three review cards (agent review, acceptance test, guided review), a Tools tab, and the GitHub review draft. The dock is 340 px wide, so the cards, the draft and the editing all compete for the same narrow space. Editing a finding or an acceptance case inside the dock is not possible in practice, because there is no room.

The threads sidebar shows each review as a plain thread. It does not show how far a review is, what kind of review it is, or whether it waits on him. To see the state of a review, he must open the dock or the thread.

The flow has steps that add work and no value. The agent review stops at a findings gate with a "Done" button, although the review draft posts the findings anyway. Roman never uses the Verify step. "Tick Medium and up" and "Ask Claude" duplicate what the draft and the agent terminal already do.

After he posts, nothing tells him that the review went out, where it went, or that a review still needs his attention.

The guided review explains a PR in text and ASCII diagrams. It does not show the whole change at a glance. It also does not connect the chapters to the findings and the failed cases of the other reviews.

Views that have nothing to show yet (a review that runs, a PR with no review, a review that found nothing) have no designed state.

## Solution

Each review becomes a row in the threads sidebar, with its own icon, its state, and its progress as steps. A click on a review row opens two things side by side: the agent terminal of that review, and its result tab (Findings, Acceptance test, or Guide). It does not open the Review dock.

The Review dock keeps only the PR and Roman's review draft. The draft lists every item in sections with ticks, sends the draft to GitHub or to the coding agent, and shows a status band: yellow "Needs your attention" until he posts, green "Posted to GitHub" or "Sent to coding agent" after.

To edit an item, he clicks it in the dock. The item opens in its own editor tab, like a file from a file list. The tab edits only that item: an acceptance case with its screenshots, or a finding with its diff lines and comment. "+ Add" in the dock makes an item of his own.

When the agent review writes its findings, it ends. It has no findings gate, no Post step and no Verify. Its row turns green.

The guided review opens with one native visual of the whole PR, three short facts, and the chapters as a reading path. Each chapter opens in its own tab. The tab has a small map that shows where the chapter sits. Its diff view shows only the places that matter.

A review starts from the Work tab, as today, or from a Start review button in the dock. Both start the same three reviews.

The spec review keeps its flow and actions. It gets the new look, and it shows only in its tab beside the agent.

Every empty view uses one pattern. It has a dot in the state color and a title that names what is missing. A line under the title gives the time the content comes. The view has one main action at most.

## User Stories

### Threads sidebar

1. As a reviewer, I want each review to be its own row in the sidebar, so that I see all reviews of a PR without opening the dock.
2. As a reviewer, I want each kind of thread to have its own icon (agent review, guided review, acceptance test, plain terminal), so that I tell them apart at a glance.
3. As a reviewer, I want a review row to show its progress as steps under its state line, so that I know how far the review is.
4. As a reviewer, I want the agent review steps to be Plan, Lenses, Verify and Findings, so that the row matches what the skill does.
5. As a reviewer, I want the acceptance test steps to be Charter, Instance, Run and Results, so that I see which phase the test is in.
6. As a reviewer, I want the guided review to show one step for each chapter, so that I see how many chapters I read.
7. As a reviewer, I want the state line to say the result in words, for example "Done: 3 High findings" or "Done: 7 passed, 5 failed", so that I do not need to open the review to know the outcome.
8. As a reviewer, I want a failed step to show in red, so that a failing acceptance test stands out.
9. As a reviewer, I want status filters under the search box (All, Waits, Running, Stuck, Done) with a count each, so that I find the threads that need me.
10. As a reviewer, I want a filter with no thread to be disabled, so that I do not click into an empty list.
11. As a reviewer, I want a filter to keep the worktree groups and their order, so that a waiting thread stays next to its PR.
12. As a reviewer, I want a worktree heading to show the PR number and title, and under it the branch and the tokens of the group, so that I know which PR a group belongs to.
13. As a reviewer, I want a selected row that waits on me to show its next action, for example "Review 3 findings", so that I act from the sidebar.
14. As a reviewer, I want a click on a review row to open its agent terminal and its result tab, so that I read the result and talk to the agent in one view.
15. As a reviewer, I want a click on a row to leave the right dock as it is, so that I decide which dock shows.
16. As a reviewer, I do not want the "Today" tokens and price in the sidebar footer, so that the footer has less noise.

### Review dock

17. As a reviewer, I want the dock to hold only the PR and my review draft, so that the narrow dock has one job.
18. As a reviewer, I want the dock header to show the PR title, the author and the base branch, so that I know which PR I review.
19. As a reviewer, I want GitHub and Linear link buttons in the header, so that I open the PR and the ticket in one click.
20. As a reviewer, I want the Linear button disabled when no ticket key is found in the branch name, the PR title or the PR body, so that it never opens a wrong ticket.
21. As a reviewer, I want the draft in sections (Findings, Acceptance cases, Your comments, Below the floor), so that I see where each item comes from.
22. As a reviewer, I want each item to have a tick, so that I choose what goes into the post.
23. As a reviewer, I want each section to show how many of its items are ticked, so that I see the size of the post.
24. As a reviewer, I want Below the floor collapsed by default, so that Medium and Low findings do not crowd the draft.
25. As a reviewer, I want an item that I edited to show an "Edited" tag, so that I know which text is mine.
26. As a reviewer, I want a line above the sections with the round and the count in the draft, for example "Your review · round 1 · 6 of 8 in draft", so that I see the state of the draft.
27. As a reviewer, I want to choose Send to: GitHub review or Coding agent, so that I either post the review or hand the fixes to an agent.
28. As a reviewer, I want to choose As: Comment, Approve or Request changes for a GitHub review, so that I set the review event.
29. As a reviewer, I want only Comment on my own PR, so that I cannot approve my own work.
30. As a reviewer, I want a summary field for the PR author, so that the review has a body.
31. As a reviewer, I want "Save as pending" and "Submit review", so that I post now or keep a pending review on GitHub.
32. As a reviewer, I want the main button to read "Send to agent" when Coding agent is picked, so that the button says what happens.
33. As a reviewer, I want coding agent items without a Must fix or Agent decides switch, so that sending to the agent stays simple.
34. As a reviewer, I want a yellow "Needs your attention" band until I post, with "Not posted", the round and the count in the draft, so that I do not forget a review.
35. As a reviewer, I want a green "Posted to GitHub" band after I post, with the event, the round, the item count and the time, and a link to the review on GitHub, so that I know the review went out.
36. As a reviewer, I want a green "Sent to coding agent" band after I send, with the round, the item count and the time, and a link to the agent thread, so that I follow the fixes.
37. As a reviewer, I want the draft to be read only after it is posted, so that the posted review and the dock agree.
38. As a reviewer, I want no Verify step in the dock, so that I post without a step I never use.

### Editing an item in its own tab

39. As a reviewer, I want a click on a dock item, or its pencil, to open that item in its own editor tab, so that I edit with enough space.
40. As a reviewer, I want each item to have its own tab, so that I can open two items side by side.
41. As a reviewer, I do not want an item list, or previous and next, in the tab, so that the dock stays the only list.
42. As a reviewer, I want to edit the title of an item, so that the post says it in my words.
43. As a reviewer, I want to edit Expected, Observed, Steps and Why it fails of an acceptance case, so that the post describes the failure correctly.
44. As a reviewer, I want to tick which screenshots of a case go into the post, so that only the useful ones go out.
45. As a reviewer, I want to edit the caption of each screenshot, so that the reader knows what each one shows.
46. As a reviewer, I want to take a screenshot, paste one, or drop a file into a case, so that I add my own evidence.
47. As a reviewer, I want a field with my text to have a blue mark, so that I see what I changed.
48. As a reviewer, I want "Reset to the test's text" on a case, so that I go back to the source text.
49. As a reviewer, I want a finding tab to show the diff lines it comments on, in the same diff view as the guided review, so that I see the code in context.
50. As a reviewer, I want to drag the bar on the diff lines to change which lines the finding comments on, so that the inline comment lands on the right lines.
51. As a reviewer, I want a finding with no lines to go in the review body, so that general comments still post.
52. As a reviewer, I want to edit the finding comment as Markdown, so that I can rephrase it and keep code blocks.
53. As a reviewer, I want the agent's original text folded under my comment, with its word count, so that I compare my version to it.
54. As a reviewer, I want "Reset to the agent's text" on a finding, so that I undo my rewrite.
55. As a reviewer, I want my text to save as I type and the dock to show it at once, so that I never lose an edit.
56. As a reviewer, I want a new run of a review to keep my text, so that a re-run does not overwrite my edits.
57. As a reviewer, I want "+ Add" in the dock to make an item of my own (an inline comment, a general comment, an acceptance case, or a screenshot case) and open it in a tab, so that I add points the reviews missed.
58. As a reviewer, I want my own item to stay out of the draft until it has a title, so that empty items never post.

### Posting rules

59. As a reviewer, I want all ticked acceptance cases to post as one separate comment, formatted, with their screenshots, so that the PR author reads the test result in one place.
60. As a reviewer, I want a finding with lines to post inline, and a finding without lines to post in the review body, so that each comment sits where it belongs.
61. As a reviewer, I do not need an exact preview of the post, so that the draft stays simple once the format is agreed.

### Findings tab

62. As a reviewer, I want a click on the agent review row to open the Findings tab next to the agent terminal, so that I read the findings and ask the agent in one view.
63. As a reviewer, I want the top of the Findings tab to show the review summary, and four facts beside it (blast radius and its reason, requirements met and partial, findings below the floor by severity, the "For you" note), so that I get the result in one look.
64. As a reviewer, I want the findings above the floor to be High or Critical only, ticked one by one, so that I choose each one on purpose.
65. As a reviewer, I do not want "Tick Medium and up", "Ask Claude" or "Done" in the Findings tab, so that the tab has no buttons that duplicate the draft or the terminal.
66. As a reviewer, I want a comment card to have only Edit and Delete, so that I talk to Claude in the terminal, not in the card.
67. As a reviewer, I want the agent review to end when it writes its findings, with no findings gate, so that I use the findings when I want.

### Acceptance test tab

68. As a reviewer, I want a click on the acceptance test row to open its terminal and the Acceptance test tab, so that I see the run and the results together.
69. As a reviewer, I want the status bar to show "Done: 7 passed, 5 failed" and "5 of 12 in draft", and the blocked count only when it is not 0, so that I see the result and the draft at once.
70. As a reviewer, I want a "New case" menu (Case, Screenshot case) and a button that opens the evidence folder, so that I add cases and find the files.
71. As a reviewer, I want a line with the instance, the commit, the start and end times and charter.md, so that I know what was tested.
72. As a reviewer, I want failed cases first, ticked by default, so that the failures go into the draft unless I say no.
73. As a reviewer, I want the reason a case fails in a red band above its details, so that I read why first.
74. As a reviewer, I want the evidence files of a case as tabs above the transcript, so that I switch between them fast.
75. As a reviewer, I want the tick state of the open case to read "In the review draft", with Edit, so that I know where the case goes and can change it.
76. As a reviewer, I want a screenshot case to show a picture icon and the count in the list, so that I find cases with screenshots.
77. As a reviewer, I want each step of a screenshot case to link to its evidence, so that I see the proof of each step.
78. As a reviewer, I want a Screenshots tab with the selected screenshot large, its step and caption, and the others as a strip, so that I look through the screenshots fast.

### Guided review

79. As a reviewer, I want the Guide tab to open with one visual of the whole PR, so that I understand the shape of the change before I read.
80. As a reviewer, I want the visual to show the parts of the change and how they connect, and to mark new files, unchanged files and files the agent writes later, so that I know what is new.
81. As a reviewer, I want an orange link on the visual for a dependency on routes that are not a public contract, so that I see the risky dependencies.
82. As a reviewer, I want each part of the visual to carry the number of the chapter that explains it, so that I jump from the map to the text.
83. As a reviewer, I want the findings and the failed cases to show on the part they hit, so that I see where the problems are.
84. As a reviewer, I want three short facts under the visual (What it adds, Look closely, Not changed), so that I get the point in three lines.
85. As a reviewer, I want the chapters as a reading path, each row with its title, summary, files, and the findings and failed cases on those files, so that I read in a good order.
86. As a reviewer, I want "Start here" on the first chapter, so that I know where to begin.
87. As a reviewer, I want a chapter's part of the visual to turn blue when I point at the chapter, so that I see where it sits.
88. As a reviewer, I want each chapter to open as its own tab, with a small copy of the visual that shows where I am, so that I keep my place.
89. As a reviewer, I want the chapter tab to show the chapter text, its diagram drawn natively, its concepts, its files and a note field that writes to the review draft, so that I read and comment in one tab.
90. As a reviewer, I want the footer button to mark the chapter as read and open the next one, so that I move through the guide in order.
91. As a reviewer, I want "Open the diff" to show only the guide's picks by default, each under a short heading that says why to look there, so that I read only the lines that matter.
92. As a reviewer, I want the skipped lines folded into one row per gap, with the line range and what they hold, so that I can open them when I want.
93. As a reviewer, I want a switch to show the whole file, so that I can read everything.
94. As a reviewer, I want an orange gutter bar and an "internal route" tag on lines that call a non-public route, so that I see contract risks in the code.
95. As a reviewer, I want a red gutter bar on the lines of a finding, with the finding card under its lines and a tick that puts it in the draft, so that I review findings where they are.
96. As a reviewer, I do not want Send feedback or Approve in the guided review, so that those stay with the spec review.

### Starting a review

97. As a reviewer, I want Start review in the Work tab to stay as it is today, so that I start a requested review from my list.
98. As a reviewer, I want a Start review button in the dock when the worktree is open and the PR has no review yet, so that I start a review from where I am.
99. As a reviewer, I want both ways to start the agent review, the acceptance test and the guided review, each in its own thread, so that one click starts the whole cycle.
100. As a reviewer, I want Start review to have no options, so that starting stays one click.

### Spec review

101. As a spec author, I want the spec review to keep its flow and actions (comment on lines, Send feedback, Approve), so that the way I work does not change.
102. As a spec author, I want the spec tab to use the new look: the real tab bar, a status bar with "Waits on you" and the comment count, a link to the Linear document, and Send feedback and Approve on the right, so that it matches the other review tabs.
103. As a spec author, I want Approve to be the main button, so that the usual action is the clear one.
104. As a spec author, I want the spec drawn as Markdown with line numbers, so that I comment on exact lines.
105. As a spec author, I want a "+" when I hover a line, and my comment under its line with a blue bar on the line, so that I see what each comment is about.
106. As a spec author, I want the spec to show only in its tab beside the agent, not in the dock and not as a sidebar step, so that the spec review stays light.

### Empty states

107. As a reviewer, I want every empty view to show a dot in the state color, a title that says what is missing, a line that says when it comes, and at most one main action, so that empty views look and work the same.
108. As a reviewer, I want gray for nothing started, blue for running and green for done with nothing to show, so that the color tells me the state.
109. As a reviewer, I want a running empty view to name the step that runs now, the same step as the sidebar row, so that the two places agree.
110. As a reviewer, I want a "done, nothing found" view in green, so that I read it as a result and not as an error.
111. As a user, I want the sidebar with no threads to say so, with New thread and Open Work tab, so that I know how to start.
112. As a user, I want a filter with no match to say so, with Show all, so that I get back to my threads.
113. As a reviewer, I want the dock on a branch with no PR to say there is no PR to review, and that a spec review opens in its own tab, so that I know why the dock is empty.
114. As a reviewer, I want the dock on a PR with no review to show Start review, so that I start from there.
115. As a reviewer, I want the dock while the reviews run to say that findings and failed cases come in as each review ends, and to let me use "+ Add", so that I can write my own comments while I wait.
116. As a reviewer, I want the dock after reviews that found nothing to say "Nothing to post", with a yellow band and Approve on GitHub, so that I can approve a clean PR.
117. As a reviewer, I want each review tab to open at once, also while its review runs, so that I can watch it fill in.
118. As a reviewer, I want empty states for the Findings tab (running, none found), the Acceptance test tab (writing the charter, all passed), the Guide tab (being written), and a new item tab from "+ Add", so that no tab is ever blank.

## Implementation Decisions

- Two places change their job. The threads sidebar becomes the list of reviews and their progress. The Review dock becomes the PR and the review draft only. The three review cards and the Tools tab leave the dock, and the dock has no tabs.
- A review row needs four things:
  - a thread kind: agent review, guided review, acceptance test, spec, or plain terminal
  - a state: waits, running, stuck, or done
  - a result line
  - a list of steps, each with a state: done, now, running, failed, or to do
- The sidebar reads these from the review progress files that the review skills already write (see `progress-format.md`), and from the thread board.
- The steps of each kind are fixed:
  - agent review: Plan, Lenses, Verify, Findings
  - acceptance test: Charter, Instance, Run, Results
  - guided review: one step for each chapter
- The status filters count rows by state. A filter hides rows and keeps the group order.
- A click on a review row opens the session terminal in the agent panel and the result tab in the editor pane. It never changes the right dock.
- The review draft is one store per worktree and round. Each item has a source (finding, acceptance case, your own), a tick, the source text, and your text per field. Your text wins over the source text, and a new run of the source updates only the source text. "Reset" clears your text for that item. The dock and the item tabs read and write the same store, so an edit shows in the dock at once.
- An item tab is an editor item keyed by the item id. Opening an item that is already open focuses its tab.
- An item is either inline (it has a file and a line range) or in the body (no lines). Changing the line range in a finding tab changes where it posts.
- The post has two parts on GitHub: one review with the inline comments and the body comments, and one separate comment with all ticked acceptance cases and their screenshots.
- The dock band has three states for now: not posted (yellow), posted to GitHub (green), sent to coding agent (green). The draft is read only after it is posted or sent.
- Verify is removed completely: its card, its button, its run and its states. The Verify step of the agent review row is the skill's own verify pass and stays.
- The agent review has no findings gate (gate 2). This needs a change to the `sdlc:agent-review` skill in the n8n-sdlc-skills repo: the skill does not open gate 2 and does not wait for it. When it writes its findings, its row turns green.
- The guide visual is drawn natively from data, not from mermaid. This needs a change to the `sdlc:guided-review` skill. The skill writes the diagram as data: the parts, the links, the kind of each part, and the chapter of each part. It also writes the places for "Guide's picks", each with a heading and a reason.
- The guide diff view is one component, used in the chapter tab and in the finding tab. It shows added lines, fold rows, an orange bar for non-public routes, and a red bar for finding lines.
- Start review is one action with two entry points, the Work tab and the dock. It starts the three reviews, each in its own thread. The Work tab behavior stays as specified in `UP_NEXT_REVIEWS.md`.
- The spec review keeps its behavior. Only its tab is restyled. It does not appear in the dock or as a sidebar step.
- Empty states are one shared component: dot color, title, text, and up to two buttons.
- Sizes and colors follow the zed-ui skill: Islands Dark tokens, 12.25 px labels, 10.5 px small labels, 28 px tabs, 32 px status bars, 19.25 px buttons.

## Testing Decisions

- A good test drives the feature from its public surface and tests what the user sees or what gets sent. It does not test private fields or the order of internal calls.
- All tests use the fixtures in `fixtures/` (PR 47233, PR 46664, PR 47461). No test reads `~/workspace/n8n-reviews` or `~/.plannotator`.

The harness has four layers.

1. Logic tests (seam 1, the review state). The input is a review folder (the progress files, the findings, results.json, the guide) and a draft store. The output is each sidebar row (kind, state, result line, steps), the dock band, and the empty state of each view. This is a pure function, and most cases test here.
2. Behavior tests (seam 2, the review dock entity in GPUI tests). A test ticks items, edits an item through its tab, adds an own item, sets Send to and As, and submits. It tests that the dock shows the edit. It also tests the payload. For GitHub, it is one review and one acceptance test comment. For the agent, it is one message to the agent thread. The tests replace the GitHub client and the agent thread with fakes.
3. Visual tests. Zed has a visual test runner (`zed-visual-test-runner`, feature `visual-tests`). It renders real Zed windows off screen with the real Metal renderer and deterministic scheduling, and compares screenshots with baseline images. It does not touch the real Zed config. Each view that this work changes gets a runner case that renders it from the fixtures: the sidebar, the dock, each review tab, the item tabs, the guide, the spec tab and the empty states. A ticket updates the baselines of the views it changes on purpose (`UPDATE_BASELINE=1`). The baselines of all other views must stay the same.
4. Comparison with the design. After each ticket, the new screenshot is compared with its board in `canvas/`. The screenshot also goes on the design canvas as a "Built" board beside its design board, so that Roman can comment on the real build as he did on the mockups.

Each ticket is done when its logic and behavior tests pass, the visual runner passes, the baselines changed only for the views the ticket changes, and the screenshot is on the canvas next to its board.

- The skill changes (S1, S2) are tested in the n8n-sdlc-skills repo, not here.
- Prior art: the GPUI entity tests in the `plannotator_review` and `work_panel` crates, the integration tests of `n8n_worktree_manager`, and the existing visual test runner cases of the `zed` crate.

## Out of Scope

- The send states in the dock band beyond the three above: Pending on GitHub, Sending, Failed with Retry, Partial, Unknown with Reconcile.
- Row states other than done in full detail (not started, running, failed, stuck), and row actions (run again, stop, open the Plannotator session).
- The acceptance test instance: the Setup terminal with the URLs and login, and auto stop.
- How a below-the-floor finding moves into the draft.
- Your own PR: only the coding agent destination, Comment only, and the answers file of the fix thread.
- An exact preview of the GitHub post.
- A "worktree with no threads" empty state: a worktree almost always has at least one agent thread.

## Further Notes

- Roman approved these parts:
  - the Findings tab layout
  - the acceptance test tab
  - the green agent review row with no Post step
  - the dock status band
  - the removal of Verify
  - one item per tab
  - the two ways to start a review
  - the new look of the spec review
- Proposals not yet approved: the Guide tab and its diff view, the finding tab details, and the empty states.
- This spec replaces two lines of `DECISIONS.md`. Its sidebar item 1 lists the agent review steps as Plan, Lenses, Findings, Post. They are now Plan, Lenses, Verify, Findings. Its dock item 6 names "Open full draft". That link is gone, because items open one per tab from the dock.
- The design canvas boards are the UI requirement for each story group.

## Amendment 1 (2026-12-15): feedback on the dev build

Roman tested the dev build on 2026-12-15 and commented on the canvas page "Dev build, 15 Dec". The comments are in `FEEDBACK.md`. The code fixes A1 to A7 are merged. This amendment holds the four layouts he chose on the canvas page "Layout ideas" (B1 to B4) and the two skill changes that go with them (C1, C2). Where this amendment and the stories above differ, this amendment wins.

The boards are the UI requirement, in `canvas/`:

- `B1aFindingsFirst.dc.html`: the Findings tab and the dock.
- `B2dReadAEditB.dc.html`: an acceptance case, read and edit.
- `B3dNoMap.dc.html`: the guide chapter tab.
- `B4aLayerRows.dc.html` and `B4cExampleProductPR.dc.html`: the change map in the Guide tab. B4a is PR 47233 (tooling only). B4c is a made-up product PR that shows all marks.

### Changed stories

Findings tab (B1a). These replace story 63 and add to 62 to 66.

119. As a reviewer, I want the Findings tab to read from top to bottom: the review summary as one full-width paragraph, then the four facts in one row, then the findings, then the changed files, so that nothing is squeezed into a side column.
120. As a reviewer, I want each finding card to show its whole text, its severity, its file and lines, Edit and its shortcut, so that I read the finding without opening it.
121. As a reviewer, I want a "Changed files" list under the findings, with each file's path, its finding count and its added and removed lines, so that I see which files the findings hit. A file row opens to list its findings with their lines, and a click on one opens its finding tab.
122. As a reviewer, I want an "Agent terminal" button in the status bar of the Findings tab, so that the terminal is one click away and is not a tab between the results.
123. As a reviewer, I want the dock status band at the top of the dock, above the PR, so that I see first whether the review is posted.

Acceptance case (B2 · D). These replace stories 73 and 74, and the layout of ticket 14.

124. As a reviewer, I want a case to read as one column: the red "why it fails" band, Expected, then Observed under it, then the steps, so that I read it like a short bug report.
125. As a reviewer, I want the steps to show the first five and "Show N more steps", so that a long case stays short.
126. As a reviewer, I want Precondition and Covers in one small line under the steps, so that they take little room.
127. As a reviewer, I want the evidence files as one collapsed "Evidence" row with the file names, so that the long transcript is not on the page. A click on a file opens it in its own tab.
128. As a reviewer, I want the case edit tab in two columns: on the left the title, why it fails, Expected, Observed and Steps as text boxes, one under the other; on the right the screenshots drop zone, the evidence files, the failing lines and Precondition and Covers, so that I fix the words and keep the proof in view.
129. As a reviewer, I want all case text in the UI font, and the code font only for the failing lines and file names, so that the case reads as text.

Guide chapter tab (B3 · D). These replace story 88 and the layout of 89.

130. As a reviewer, I do not want the small map or the chapter path strip in the chapter tab. The chapter bar ("Chapter 1 of 3" and the next chapter) is the only place that shows where I am.
131. As a reviewer, I want the chapter tags (failed cases, file count, added lines) under the chapter title, so that I see the problems before I read.
132. As a reviewer, I want the chapter to read as one column of 720 px: the text, the diagram or a quiet "No diagram" line, the files with the lines to look at, the concepts, and my note, so that I read in one direction.
133. As a reviewer, I want each file in the chapter to carry the guide's picks for it (line range, heading, reason, and a tag for a finding or a failed case), with "Open the diff" on the file, so that the lines to look at sit under their file.
134. As a reviewer, I want a chapter diagram only when it is a sequence diagram or a data model diagram, so that a diagram helps me review the code. A chapter with no such diagram shows one quiet line: "No diagram for this chapter: it has no call order and no data model to check."
135. As a reviewer, I want a sequence diagram drawn with its participants at the top, a lifeline under each, and one arrow for each message, in order, so that I can follow the calls.
136. As a reviewer, I want a data model diagram drawn as one box for each entity with its fields, and a line for each relation with its label, so that I see the data shape.

Guide change map (B4). These replace stories 79, 80, 82 and 87.

137. As a reviewer, I want the Guide tab to open with "Where the change lives": a map of n8n on fixed layer rows, the same rows in the same order for every PR, so that I see at once in which layer the change is.
138. As a reviewer, I want the rows to be, from top to bottom: Repo tooling, then a dashed line "packages/ · the product", then Editor UI, API and controllers, Services, Workflow engine and nodes, and Database, so that tooling and product never mix.
139. As a reviewer, I want only the areas around the change on the map, so that it shows the part of n8n that matters for this PR and not the whole codebase. A row with no area folds to one line with its paths and "not touched".
140. As a reviewer, I want each area marked as New, Changed, Removed, Affected (not changed, but its behavior can change) or Used (called, not changed), with its own border and tag, so that I see what the PR does to it. A removed area keeps its box, with its name struck through and a dashed red border.
141. As a reviewer, I want each area box to show its name, its path, one line on what it does, its chapter and the findings and failed cases on it, so that the map links to the text and the problems.
142. As a reviewer, I want two kinds of links: a solid line where a change flows into another area, and a dashed yellow line where an area can change the behavior of another, and an orange dashed line for a call to a route that is not a public contract, so that I see how the change spreads.
143. As a reviewer, I want one sentence above the map that says where the change lives, so that I get the point before I look at the boxes.
144. As a reviewer, I want a legend under the map with only the marks and links that the map uses, so that I can read it without guessing.
145. As a reviewer, I want pointing at a chapter row to turn the areas of that chapter blue, and a click on an area to open its chapter, as before, so that the map and the chapters stay linked.

### Changed implementation decisions

- Zed8 owns the fixed n8n layer map: the six rows, their order, their names and the paths that each row shows in its header. The guide does not define rows.
  - Repo tooling: `.agents/`, `.claude/`, `.github/`, `scripts/`, and anything outside `packages/`.
  - Editor UI: `packages/frontend/` (editor-ui, @n8n/design-system, the stores).
  - API and controllers: `packages/cli` controllers (`*.controller.ts`, `controllers/`), `public-api/`, `@n8n/api-types`, DTOs (`*.dto.ts`, `dto/`), and MCP tools (`modules/mcp/tools/`).
  - Services: the rest of `packages/cli`, and any other package under `packages/` that no other row names.
  - Workflow engine and nodes: `packages/core`, `packages/workflow`, `packages/nodes-base`, `packages/@n8n/nodes-langchain`, `packages/@n8n/task-runner`.
  - Database: `packages/@n8n/db`, `packages/cli/src/databases`, and every `migrations/` folder.
- The guide's diagram (`guide.diagram`) gets these fields. All are optional, so older guides still load.
  - `diagram.summary`: the one sentence above the map.
  - `part.layer`: `repo-tooling`, `editor-ui`, `api`, `services`, `engine` or `database`. When it is missing, Zed8 finds the row from the part's first file with the path rules above. A part with no file and no layer goes to Services.
  - `part.kind`: `new`, `changed`, `removed`, `affected` or `used`. The old kinds still load: `existing` reads as `used`, and `later` reads as `new`.
  - `part.path`: the short path that the box shows. When it is missing, Zed8 shows the folder of the part's first file.
  - `link.kind`: `flow` (solid) or `affects` (dashed yellow). A link with `internalRoutes` is drawn orange and dashed, whatever its kind. The default is `flow`.
- Areas in a row sit from left to right in the order of the guide's parts. A row holds up to four boxes in a line and wraps to the next line when it has more.
- The Guide tab keeps its three facts and the chapter rows under the map. The "Where you are" small map goes away everywhere, so `mini_visual` and `lit_parts` are no longer used by the chapter tab.
- A chapter diagram comes from a mermaid block in the chapter text, as before. Zed8 draws `sequenceDiagram` and `erDiagram` blocks. It shows any other kind as a text diagram from `mermaid-ascii`, in place, because guides from older skills draw their flows as `graph` blocks (changed by Amendment 2). The line before a drawn block is its title, as before.
- The Findings tab's "Changed files" come from the review's git stats and the findings above the floor. It shows no diff of its own.
- The case read view and the case edit tab read and write the same draft store as before. Only their layout changes.

### Skill changes (n8n-sdlc-skills, branch `zed8-review-cycle`)

- C1 (S3): `sdlc:guided-review` writes the change map. Each part gets `layer`, a `kind` from the five marks and a short `path`. The diagram gets a `summary`. A part is an area around the change: what the PR adds, changes or removes, what it can change the behavior of (`affected`), and what it calls but does not change (`used`). Each link gets `kind`. The skill names only areas near the change, not the whole codebase.
- C2 (S4): `sdlc:guided-review` writes a chapter diagram only as a mermaid `sequenceDiagram` (a call order) or `erDiagram` (a data model), and only when it helps to review that chapter's code. Otherwise the chapter has no diagram.

### Testing

The harness of "Testing Decisions" applies to every ticket of this amendment. The fixture guide of PR 47233 gets the new diagram fields (as in board B4a), so that the visual case of the Guide tab shows the layer map. The guide tests also cover a made-up guide with all five marks and both link kinds (board B4c).

## Amendment 2 (2026-12-15)

Feedback from the first real reviews with Amendment 1.

### User stories

146. As a reviewer, I want a "Mark done" button in the Findings tab and in the Guide tab, so that a review that found nothing, or a guide that I have read enough of, shows Done in the sidebar.
147. As a reviewer, I want "Reopen" in the same place after I mark a review done, so that I can undo a mark that I set by mistake.
148. As a reviewer, I want a written guide to show "Waits on you" in the sidebar until I read every chapter or mark it done, so that I see that the guide waits for me.
149. As a reviewer, I want the chapter diagrams of a guide from an older skill to show as text diagrams, so that no diagram goes away.
150. As a reviewer, I want to see the whole screenshot of an acceptance case, so that nothing is cut.

### Implementation decisions

- The worktree's action store keeps `marked_done`, the action keys of the reviews that you marked done. A marked review's row is Done with the line "Done · marked by you", and every step that did not fail is done. A gate in its thread does not open it again. A new run of the action clears its mark.
- "Mark done" shows in the status bar of the Findings tab (agent review) and of the Guide tab (guided review) while the review has a thread and is not done. "Reopen" shows when you marked it done.
- A guided review whose guide is written is Waiting: "Waits on you · N of M chapters read". The first unread chapter is the current step, and the next action is "Read the guide". When you read every chapter, it is Done.
- The guide is written when its progress is on the last step (Feedback), or when the guide file is newer than the last progress. Plannotator starts the guide's file name with the time it was saved, in milliseconds. A skill that stops at "Chapters" therefore does not keep the row Running.
- The large screenshot of a case takes the full width of the case and the height of its own shape. The case body scrolls.

## Amendment 3 (2026-12-15): start buttons and loading

Feedback after Amendment 2, and the loading boards on the canvas page "Loading and worktree build" (boards Loading 1 and Loading 2). For Q4, Roman took the recommended option: panel 4 of Loading 2.

### User stories

151. As a reviewer, I want a button for each review (Agent review, Acceptance test, Guided review) under the Review dock header, so that I can start a review that did not start, or run a review again.
152. As a developer, I want a worktree that I create to show in the threads sidebar at the click, as its group with a Setup row, so that I see at once that Zed builds it.
153. As a developer, I want the Setup row to show the six setup steps, the current step and its time, so that I see how far the build is.
154. As a developer, I want every building worktree to show its own Setup row, so that I see all the worktrees that Zed builds at the same time.
155. As a developer, I want a failed setup to show the failed step in red, the error and "Retry setup", so that I can fix it from the sidebar.
156. As a developer, I want a click on the Setup row to open the setup terminal, so that I can read the full log.
157. As a developer, I want the Setup row to keep one height in every state, so that the sidebar does not jump while a worktree builds.
158. As a developer, I want the Work panel to show placeholder rows and a line that names the current call on the first start, so that I see what Zed loads.
159. As a developer, I want the Work panel to show the last data at once on later starts, and to swap in the new data in one step, so that rows do not jump.
160. As a developer, I want the sidebar group of a worktree to show its saved PR title at once, so that the title does not change after the panels load.

### Implementation decisions

- Story 151. The dock shows one button for each review once any review of the worktree started. A worktree with no review keeps "Start review". The button says the review's title. Its icon is a play icon for a review with no thread and no result, and a run-again icon for any other review. A click starts a new run, the same as before. The button stays on while a review runs, because a thread that died before it wrote progress also shows as running. The tooltip says that the new run replaces the last one.
- The setup has six steps in the sidebar: Checkout, Containers, Postgres, Install, Build and Badge. Checkout covers the git checkout and the manager's `files` step. The other steps are `compose_up`, `wait_postgres`, `install`, `build` and `badge_build`.
- The worktree manager writes the start time of the setup, the start time of the current step and the end time of the setup into `meta.json`. The Setup row shows the time of the current step while it runs, and the total time when the setup is done.
- At the click on Create worktree, Zed adds a pending worktree to the sidebar before the checkout exists. Its group shows the issue key and title, and the line "Creating checkout…". The pending group goes away when the real worktree group opens, and the real group shows the same Setup row in the same place.
- The Setup row has three lines in every state: the title line, the status line and the step bar. Running: the current step is blue, and the line is "Install · 2m 10s". Failed: the failed step is red, the line is the error, and "Retry setup" takes the place of the time. Ready: all steps are green, and the line is "Ready · built in 6m 42s". The row shows until you open the worktree, or until a thread starts in it.
- A building worktree counts as Running in the status filter. A failed setup counts as Stuck.
- A click on the Setup row opens the worktree's setup terminal. "Retry setup" runs `n8n-worktree-manager provision <name>` again, which starts from the failed step.
- The Create worktree toast goes away. An error before the checkout exists still shows a toast, and the pending group goes away.
- First start of the Work panel, with no cache: every section shows two placeholder rows of the same height as a real row. One line under the filter names the call that runs now: "Loading your issues from Linear…", then "Loading your reviews from GitHub…". A section fills when its call returns.
- Later starts: the panel shows the cached data at once, with a small "Syncing" mark in the panel header. When all calls are done, the new data replaces the old in one step. The row order stays. A new row goes to the end of its section, and a changed row flashes once. A row that changed status leaves its section in the same step.
- The worktree manager saves the PR number and title of each worktree in `meta.json` when a Review panel finds the PR. The sidebar group shows the saved title at once, and changes it only when the PR title on GitHub changes.

### Testing

The harness of "Testing Decisions" applies. The Setup row states come from a pure function of the worktree meta and the time, with a unit test for each state. The Work panel's swap is a pure function of the old and the new entries, with tests for order, new rows and rows that changed status. The visual runner gets cases for the Setup row (running, failed, ready) and for the Work panel (first start, syncing).

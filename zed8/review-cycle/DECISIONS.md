# Threads sidebar and Review dock redesign

Requirements that Roman set on 2026-12-14, in comments on the mockups: https://claude.ai/artifact/7xVgudBLqZYvsiRkdLwyhJ (page "Threads sidebar", boards "B + status filters" and "Review dock: only your draft").

Nothing here is built yet.

## Threads sidebar

1. The sidebar uses layout B of the mockups. A review row shows its progress as steps under the state line:
   - Agent review: Plan, Lenses, Findings, Post.
   - Guided review: one step for each chapter.
   - Acceptance test: Charter, Instance, Cases, Results.
2. Status filters from layout C sit under the search box: All, Waits, Running, Stuck, Done. A filter with no thread is disabled. A filter does not reorder rows, so waiting threads stay in their worktree group.
3. Each kind of thread has its own icon: agent review, guided review, acceptance test, and plain terminal.
4. A worktree heading shows the PR number and title. A second line shows the branch and the tokens of the group. The gray thread count is removed.
5. A selected row that waits on you shows its next action, for example "Review 3 findings".
6. The "Today" tokens and price in the footer are removed, and so is the token breakdown popover.
7. A click on a review row shows two things: the agent terminal that runs the session, and the result of that review (for the agent review, its findings document).
8. A click on a row does not open the Review dock. The user decides which dock shows on the right.

## Review dock

1. The review cards (agent review, acceptance test, guided review) leave the dock, because each review is now a row in the sidebar.
2. The dock keeps the PR and your GitHub review draft. Its default width is 340 px.
3. The header shows the PR title and author, and two link buttons: GitHub and Linear. They have no keyboard shortcuts. If the branch name, the PR title and the PR body have no ticket key, the Linear button is disabled.
4. The Tools tab is removed. The dock has no tabs.
5. The draft has sections with checkboxes: Findings, Acceptance cases, Comments in files, and Below the floor (collapsed).
6. The draft footer keeps every option of today's footer, all of them visible:
   - The round line, for example "Round 1 · drafting · 2 items", with "Open full draft", which opens the draft tab.
   - Send to: GitHub review or Coding agent.
   - As: Comment, Approve or Request changes. This shows only for GitHub, and only Comment on your own PR. The selected event is highlighted and gets more width.
   - The summary.
   - "Save as pending" and "Submit review". The main button does not repeat the event. Its icon takes the event's color. With Coding agent it reads "Send to agent". The items have no Must fix or Agent decides switch.
7. A status band above the footer shows whether your review is posted. You collect items from the agent review and the acceptance test, and then post them, so the dock shows the result of that step.
   - Until you post, the band is yellow: "Needs your attention", with "Not posted", the round, and the count of items in the draft. Its link opens the full draft.
   - After you post, the band is green: "Posted to GitHub", with the event, the round, the item count and the time. Its link opens the review on GitHub. The draft is read only.
   - If you sent the draft to the coding agent, the green band reads "Sent to coding agent", with the round, the item count, and the time. Its link opens the agent thread.

## Findings tab

1. A click on the agent review row opens the existing Findings tab in the editor pane, next to the agent terminal.
2. The "Tick Medium and up" button is removed. The findings above the floor are High or Critical only, and you tick them one by one.
3. The "Ask Claude" button is removed from the gate bar, because the agent terminal is open on the left. The gate bar keeps "Done".
4. The "Done" button is removed, and so is the findings gate behind it (gate 2). Today "Done" ends gate 2: the agent review saves the findings and posts nothing, because the review draft posts. Without the gate, the agent review ends when it writes its findings. You edit and tick findings in the Findings tab, and you talk to Claude in the agent terminal.
5. This needs a change to the `sdlc:agent-review` skill in the n8n-sdlc-skills repo: the skill does not open gate 2 and does not wait for it.
6. The top of the Findings tab shows the review summary, and beside it four short facts: the blast radius level and its reason, the requirements (met and partial), the findings below the floor by severity, and the "For you" note. Roman approved this layout.
7. A comment card has Edit and Delete only. It has no "Discuss with Claude" action: you talk to Claude in the agent terminal.
8. When the agent review writes its findings, its sidebar row turns green: "Done: 3 High findings". The row does not wait on you, and it has no Post step. Its steps are Plan, Lenses, Verify and Findings. You use the findings as you want, in the Findings tab or in the review draft.

## Acceptance test tab

Roman approved this design on 2026-12-14, with the screenshot case example (AT2 of PR 47461).

1. A click on the acceptance test row opens its session terminal in the agent panel and the existing Acceptance test tab in the editor pane. It does not open the Review dock.
2. The status bar uses the same pattern as the Findings tab. On the left: a green "Done: 7 passed, 5 failed" and a blue "5 of 12 in draft". The blocked count shows only when it is not 0. On the right: a "New case" menu with two items, Case and Screenshot case, and an icon button that opens the evidence folder.
3. A line under the status bar shows the instance, the commit, the start and end times, and charter.md.
4. The case list shows the failed cases first, then the passed cases. Each case has a tick that puts it in the review draft. The failed cases are ticked by default.
5. The reason a case fails shows in a red band above the case details.
6. The evidence files of a case are tabs above the transcript.
7. "Add to review draft" becomes the tick state of the open case: "In the review draft", with Edit to add a comment and screenshots.
8. A screenshot case shows a picture icon and the screenshot count in the case list. Each step links to its evidence, a screenshot or a text file. The Screenshots tab shows the selected screenshot large, with its step and caption, and the other screenshots as a strip beside it.

## Guide tab

These are proposals from the mockup. Roman did not approve them yet.

1. A click on the guided review row opens its session terminal in the agent panel and the Guide tab in the editor pane.
2. The Guide tab starts with one visual of the whole PR. The visual shows the parts of the change and how they connect. It marks new files, files that exist and do not change, and files that the agent writes later. An orange link marks a dependency on routes that are not a public contract.
3. Each part of the visual has the number of the chapter that explains it. The findings of the agent review and the failed acceptance cases show on the part they hit.
4. Under the visual are three short facts: "What it adds", "Look closely" and "Not changed".
5. The chapters follow as a reading path. Each chapter row shows its title, a summary, its files with line counts, and the findings and failed cases on those files. The first chapter has a "Start here" tag. When you point at a chapter, its part of the visual turns blue.
6. A chapter opens as its own tab. The tab has the chapter navigation, a small copy of the visual that shows where you are, the chapter text, its diagram drawn natively, its concepts, its files, and a note field that writes to the review draft. The footer button marks the chapter as read and opens the next one.
7. Today Zed8 draws mermaid blocks as ASCII text. To draw the visual natively, the `sdlc:guided-review` skill must write the diagram as data: the parts, the links, and the chapter of each part.
8. "Open the diff" switches the chapter tab to the diff of its files. By default it shows "Guide's picks": only the places the guide and the findings point at, each under a short heading that says why to look there. The guide folds everything else into one row per gap, with the line range and what the lines hold. A switch shows the whole file. An orange gutter bar and an "internal route" tag mark lines that call a route that is not a public contract. A red gutter bar marks the lines of a finding. The finding card sits under its lines, with the failed acceptance case it explains, and a tick that puts it in the review draft.

## Draft tab: edit the items

Roman's rules (2026-12-14):

1. No exact preview of the post. Once the format of the posted messages is agreed, it does not need a preview.
2. The acceptance test always posts as one separate comment: every ticked case, formatted, with its screenshots. Acceptance cases almost always have screenshots.
3. An agent review finding posts inline or in the review body, by the type of comment: inline when it has a line, in the body when it has none.
4. Editing inside the dock is not possible: the dock has too little space.
5. The Draft tab is for edits: the description of an acceptance case, a finding in your own words, and items of your own.

Proposal from the mockup, not approved yet:

6. The dock holds the draft: it lists the items, ticks them and sends them. The tab does not list the items again.
7. A click on a dock item, or its pencil, opens that one item in its own tab, like a file opened from a file list. Each item has its own tab, so two items can be open side by side. There is no list in the tab, and no previous or next.
8. The tab edits the open item: the title, the screenshots (tick the ones that go, edit the caption, take a screenshot, paste, or drop a file), Expected, Observed, Steps, and Why it fails. A field with your text has a blue mark, and the item shows "Edited". "Reset to the test's text" brings back the source text. A new run of the source keeps your text.
9. "+ Add" in the dock makes an item of your own (an inline comment, a general comment, an acceptance case, or a screenshot case) and opens it in a tab.
10. Your text saves as you type, and the dock shows it at once.
10a. A finding tab shows the title, the lines it comments on (the code, with a blue bar on the lines; drag the bar to change them, and with no lines the comment goes in the review body), the comment as Markdown, and the agent's text folded below with its word count. "Reset to the agent's text" brings it back.
11. Coding agent items get no Must fix or Agent decides switch (Roman, 2026-12-14: not needed).

## Dropped

1. Verify is removed completely: the Verify card, the `Verify round 1` button, the verify run and its states. Roman never uses it. The draft footer and the dock band have no Verify step. This is not the verify pass inside the agent review skill, which stays as the Verify step of the agent review row.
2. "Send feedback" and "Approve" do not belong in the guided review. They belong to the spec review, which gets its own design.

## Todo

1. The full draft: drawn, see "Draft tab: edit the items". Edit one item per tab, opened from the dock.
2. How to start reviews: drawn. Two ways, one action (Roman, 2026-12-14): Start review in the Work tab stays as it is, and the Review dock shows Start review when the worktree is open and the PR has no review yet. Both run the agent review, the acceptance test and the guided review, each in its own thread.
3. The spec review: drawn. Same flow and actions as today (Roman, 2026-12-14). Only the look changes: the real tab bar, a status bar with "Waits on you" and the comment count, Send feedback and Approve on the right, the spec as Markdown with line numbers, a comment under its line. The spec shows only in its tab, beside the agent: not in the dock, not as a sidebar step.
4. Empty state UI: drawn, one for each view. One pattern: a dot in the state color, a title that says what is missing, one line that says when it comes, at most one main action. Gray means nothing started, blue means running (the text names the step the sidebar row shows), green means done with nothing to show. Proposal, not approved yet:
   - Sidebar: no threads at all, and a filter with no match (Show all). No "worktree with no threads" state: a worktree almost always has at least one agent thread (Roman, 2026-12-14).
   - Dock: no PR, PR with no review yet (Start review), reviews running with an empty draft (+ Add works), reviews done with nothing found (yellow band, Approve on GitHub).
   - Tabs: open at once, also while the review runs. Findings running and none found, acceptance test writing the charter and all passed, guide being written, and a new item of your own from + Add.

## Not planned now

1. The send states in the dock band: Pending on GitHub, Sending, Failed with Retry, Partial, Unknown with Reconcile.
2. Row states other than done (not started, running, failed, stuck), and row actions (run again, stop, open the Plannotator session).
3. The acceptance test instance: the Setup terminal with the URLs and login, and auto stop.
4. How you move a below-the-floor finding into the draft.
5. Your own PR: only the coding agent destination, Comment only, the fix thread answers file.

# Up next: review requests

GitHub asks you to review PRs. Almost all of them name a Linear issue. A review request is incoming work, so Up next shows it next to your own issues.

Mockups: https://claude.ai/artifact/Gm8LKsJUun5BcAhvHC9mjQ

The model comes from the Raycast "My work" extension (`n8n-worktrees/raycast/src/model/build-work-view.ts`). Zed8 takes its review track and its join rules. It does not take the Pilot or Autopilot signals in this iteration.

## Terms

- Review row: one row in Up next for one PR that asks for your review, or one Linear issue with such PRs.
- Request: GitHub asks you by name (`user-review-requested:@me`). A request to a team is not a request to you.
- Re-request: a request after your own review. When you review, GitHub drops the request. So a new request means that the author asked again.
- Review state: where your review is in Zed8. It comes from the Review panel files: the agent review, the draft round, and Verify.

## Data

1. Zed8 asks GitHub with `gh api graphql` and two searches: `is:open is:pr user-review-requested:@me` and `is:open is:pr reviewed-by:@me -author:@me`. The repo is `n8n-io/n8n`.
2. Zed8 finds the Linear key of each PR in the branch, then the title, then the body. This is the Raycast `linearIdsOf` order.
3. Zed8 reads the issues that it does not have yet from Linear in one call. These issues belong to other people.
4. Zed8 saves the result in the cache next to the issues cache. Up next shows the cache at once, then loads again on the 5-minute timer and on the refresh button.

## Join rules

1. One row per Linear issue. Two PRs with the same key share the row and show one PR chip each.
2. A PR with no key is its own row. Its key line shows `PR #<n>`, and its title is the PR title without the conventional-commit prefix.
3. A PR that names your own issue joins your issue row. While it asks for your review, the row moves into Review requested.
4. A worktree joins a review row by the PR head branch, then by the old name `pr-<n>`, then by the folder that `findings::agent_review_dir` finds.

## Groups

| Order | Group | Holds | Sort |
|---|---|---|---|
| 1 | Review requested | Rows with an open request or re-request | Re-requests first, then the oldest request first |
| 2 to 8 | The status groups that exist today | Your issues | As today |
| 9 | Reviewed, waiting on author | Rows that you reviewed, with no open request. Folded at start | The newest activity first |

If Review requested is empty, it still shows, with the text "No review waits on you".

## Row

- Key line: the Linear key and a purple tag at the right: `Review` or `Re-review`. If the issue is in another team, the team name follows the key. In the folded group the tag is the waiting tag: `Waiting on <author>` or `In merge queue`.
- Title: the issue title.
- Chips: the PR number with the CI state, the worktree, and the review state.
- Meta line: the author, the request age, and the size (`+412 −86`). On a re-request: "N commits since your review".

Review state chip, first match wins:

| Review state | Chip |
|---|---|
| The latest round is Sent and Verify is Ready or Done | `Verify ready` or `Verify done` |
| The latest round is Pending on GitHub | `Pending on GitHub` |
| The draft has items | `Draft · N items` |
| Gate 2 waits | `Agent review · N findings` |
| The agent review runs | `Agent review · running` |
| A worktree exists | none |
| No worktree | `No worktree` (dashed) |

CI red, conflicts and cubic findings are the author's job on a review. They show on the PR chip and in the preview, and they do not move the row.

## Actions

- Enter: Start review. With no worktree, this makes the worktree on the PR head branch, as Start work does now, and opens the Review panel. When the setup succeeds, the agent review, the acceptance test and the guided review start, each in its own thread. If the setup fails, no review starts and a toast says so. With a worktree, Enter opens the Review panel on the tab that the review state names. The button on hover says "Start review" or "Open review".
- Space: the preview tab, with a Pull request card and a "Your review in Zed8" card.
- ⌘.: the actions menu. ⌘K starts the chords of Zed (⌘K ⌘S and others), so it waited one second before it opened the menu.
  - Open review, Open preview, Run agent review, Run acceptance test.
  - Files changed on GitHub, Open in Linear, Ask Claude about it.
  - Copy branch, Copy PR link, Hide until re-requested.
- The filter matches the key, the title, the author and the PR number.
- The Work dock button shows the count of rows in Review requested.

## Lifecycle

1. A request arrives: the row shows in Review requested within 5 minutes, or at once on refresh.
2. You submit a review on GitHub or from the Draft tab: GitHub drops the request, and the row moves to the folded group.
3. The author asks again: the row comes back with `Re-review`, at the top.
4. The PR merges or closes: the row goes away. `prune --merged` removes the worktree as today.
5. The request goes away without your review (the author removed you): the row goes away.

## Decisions

Decided on 2026-11-16 with the recommended answers.

1. Team review requests do not count. Only a request to you by name counts.
2. A PR that asks for your review on your own issue moves the issue row into Review requested while the request is open.
3. Rows that you reviewed go to the folded group "Reviewed, waiting on author".
4. Enter starts the review: it makes or opens the worktree, then opens the Review panel.
5. The Work dock button shows the count of rows in Review requested.

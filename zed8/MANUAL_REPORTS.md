# Acceptance test: your own cases, marked screenshots, and Draft edits

Status: decided on 2026-11-17. See Decisions.

This adds three things to the review flow:

1. You report an acceptance test case yourself, with text and steps.
2. You report a screenshot with your own text and no steps, for example a UX issue.
3. You change the text of any item in the Draft tab before you send the round.

## Today

- The `acceptance-test` skill writes `results.json`. The Acceptance test tab shows its cases. If you turn on "Add to review draft", the case goes into the draft. You can add a comment and pick screenshots.
- You cannot add a case yourself. A screenshot is only a file that the skill took.
- The Draft tab can only tick and untick items. `Item.edited` exists in the round file, but nothing sets it. REVIEW_FLOW.md C9 says what an edit must do. It is not built.

## 1. Report a case

- The Acceptance test tab toolbar gets a "New case" button. The Review panel Acceptance test card gets "Report a case". If no `results.json` exists yet, the tab opens empty with "New case".
- "New case" asks for the kind first:
  - Steps: Title, Steps (one per line), Expected, Observed, Result (Fail, Blocked or Pass), Screenshots.
  - Screenshot: Title, your text, Screenshots. It has no steps and no result. Use it for a UX issue or a question about what you see.
- Zed8 writes the case into `results.json` with the id `Y1`, `Y2`, and so on, and `"by": "you"`. A screenshot case has `"kind": "note"`. If the skill runs again, it keeps your cases.
- A new case is always in the review draft. It posts with the round. It has no "Post comment" button of its own.
- The draft item body of a steps case is the same text that a skill case makes: steps, expected, observed. The body of a screenshot case is your text.
- You can edit or delete your own case. A skill case stays read-only, as today.

## 2. Screenshots

A case gets a screenshot in four ways:

1. Take screenshot: Zed8 runs `screencapture -i`, and you select the area yourself.
2. Paste an image from the clipboard (⌘V).
3. Add a file from disk.
4. Pick a screenshot that the skill already took.

Zed8 copies each file into `acceptance-test/you/`. You can remove a screenshot from your case. Zed8 does not draw on the image.

## 3. Edit in the Draft tab

- Each item of the open round gets a pencil button. A click makes the body an editor, and the title of a manual case too. ⌘Enter or Save keeps the text. Esc or Cancel drops it.
- A saved edit sets `edited`. The item shows an "Edited" chip and "Undo edit", which puts back the source text.
- A source refresh keeps your text (C9). The source tab (findings or manual case) shows "Edited in draft".
- A sent round stays read-only.

## Decisions

Decided on 2026-11-17.

1. A screenshot case has your text and no marks on the image.
2. Your own case goes into the review draft and posts with the round.
3. A screenshot comes from a capture, the clipboard, a file, or the skill evidence. This is the recommended answer, because the question had no answer.
4. The Draft tab edits the body, and the title of a manual case. The file and line stay fixed. This is the recommended answer, because the question had no answer.

# Feedback on the dev build, 15 Dec

Comments from the canvas page "Dev build, 15 Dec". One line for each comment, with the board number.

- 1 (09:01:08, Findings tab, Review dock, sidebar): "they don't fit and overflow." Open question: is this about the screenshot boards on the canvas, or about a part of the Zed UI?
- 1 (09:01:08, sidebar): "all sessions named the same." The review threads all show "Claude Code" and not Agent review, Acceptance test or Guided review. The terminal title seems to replace the saved name.
- 9 (09:09:50, thread "Fake spec for Planotator review" waits on you · Spec): "here spec awaits for me, but i can't open it. by default if thre is a spec in agent, show it as we show tabs from other agents (review, acceptance, etc)". When a thread waits on a spec, open the spec as a tab next to the thread, the same way the review, acceptance test and guide tabs open.
- 1 (09:01:08, the whole screen): "this needs cleaner layout. items themselves are fine, but they are place really weird, it's hard to find what i need." The parts are fine, but where they are placed makes it hard to find things. The comment is on the whole screenshot, so it may be about the Findings tab, the dock, or the whole layout.
  - Follow-up: "you'll generate me some ideas and i'll choose". Make several layout ideas for this screen and let Roman pick one.
- 2 (09:01:19, Guide tab chapters): "hover border only bottom and left. remove this border hover effect". The hover on a chapter row draws a border only on the bottom and left. Remove that hover border.
- 2 (09:01:19, Guide visual): "this diagram is always different? is diagram follows some logic, like industry standard diagram?" Answered: the parts and links come from the guided-review agent for each PR, and Zed places them in columns from left to right by call direction. It follows no standard notation. Open decision: a fixed kind of diagram, for example a C4 container view.
  - Decision: option 2 (fixed layer rows). Roman: "here i want to see a map of change. let's imagine all code at n8n as c4 diagram. i want to see highlighted what ares are affected, what's new, what's removed, what's changed. i want to see in what layer change lives." So: a fixed map of the whole n8n codebase (C4 style, by layer), the same every time. The PR lights up its areas on it, marked new, changed, removed or affected.
  - Refined: do not show the whole n8n map each time. Show only the subset of the map around the affected areas, so it is clear where the change lives and what it does. The layers and names come from the fixed map, so the same area always looks and reads the same.
- 3 (09:03:11, Acceptance test tab, AT3): "i don't needs this info". The comment is on the whole screenshot. Probably the long transcript (AT3.txt and the script) under the case. Asked to confirm.
- 3 (09:03:11, Acceptance test tab): a second "i don't need this info" on the same screenshot, likely about another part. Asked which part.
- 3 (09:03:11, Acceptance test tab): "font, make it normal font to read". Use the normal UI font for the text that is now in the code font (likely the transcript area), so it reads as text.
- 3 (09:03:11, Acceptance test tab, case view): "mayb also let's find a better layour to read this". Make layout ideas for reading a case, like the board 1 layout ideas, and let Roman pick.
- 5 (09:04:31, send form in the Review dock): "styles broken here". Seen in the shot: in the "As" row, Comment is a blue outlined box, while Approve and Request changes are plain text, and "Request changes" is cut off at the right edge. The three choices should be one even toggle group that fits the dock width.
- 6 (09:05:01, inline finding in the diff): "editing is wrong, i want to edit text in a box, where i can see whole text". Editing a finding inline now shows a one-line field with the text cut off. Wanted: a multi-line text box that shows the whole comment while you edit.
- 7 (09:05:37, AT5 case tab in edit mode): "just better layout forthese." Make layout ideas for the case edit tab (title, screenshots, expected, observed, steps, why it fails), together with the board 3 case view ideas.
- 9 (09:09:50): "maybe let's add some back up options to start any review agent (acceptance, guide or agent) if none was kicked in for some reason here". Add a fallback: buttons to start Agent review, Acceptance test or Guided review by hand when one of them did not start on its own. Place to decide (the dock or the tab).
- 10 (09:31:20, Guide chapter tab): "better layout for this. let's find one". Make layout ideas for the chapter tab (text, "where you are" map, how the parts connect, concepts, files, notes) and let Roman pick.
- 10 (09:31:20, "How the parts connect" in the chapter tab): "here i want some diagrams that makes sense for reviewing parts of code or better none then". The current lane diagram (names in a row with arrows under them) does not help. Show a diagram only when it helps to review that code (for example a sequence of calls, a state machine, a data flow), else show none.
  - Follow-up: "so sequence diagram, or data model diagram for example make sense. otherwise it's not that important". Allowed chapter diagrams: sequence diagram, data model (entity) diagram. Other kinds are optional and best left out.
- 10 (09:31:20, "Where you are" small map in the chapter tab): "it's cool to have this smaller map, but find better layout for it". Keep the small map. Find a better place and size for it in the chapter layout ideas.

## Grouped

### A. Fixes in code (no design choice needed)

- A1. Thread names: review threads show "Claude Code" in the sidebar. Show Agent review, Acceptance test, Guided review and Fix. (board 1)
- A2. Spec tab: a thread that waits on you for a spec opens the spec as a tab, the same way the review tabs open. (board 9)
- A3. Fallback start: when Agent review, Acceptance test or Guided review has no thread for the worktree, show a button to start that one by hand. (board 9)
- A4. Guide chapter rows: remove the hover border (bottom and left only). (board 2)
- A5. Send form: the Comment, Approve and Request changes choices become one even toggle group that fits the dock. (board 5)
- A6. Inline finding edit: a multi-line box that grows and shows the whole text. (board 6)
- A7. Acceptance case: text in the UI font, code font only for code and logs. (board 3)

### B. Design first: layout ideas on the canvas, Roman picks

- B1. Findings screen with the dock and sidebar: cleaner placement. (board 1)
- B2. Acceptance case, read and edit: one layout for both. (boards 3 and 7)
- B3. Guide chapter tab: placement of text, small map, concepts, files, notes. Diagrams only as sequence or data model, else none. (board 10)
- B4. Guide change map: fixed n8n layer map (C4 style), shows only the part around the change, marked new, changed, removed, affected. (board 2)

### C. Skill changes (n8n-sdlc-skills, guided-review), after B3 and B4 are picked

- C1. The guide names areas from the fixed layer map and marks them new, changed, removed or affected.
- C2. Chapter diagrams: sequence or data model only, else none.

### Open questions

- Board 1: "they don't fit and overflow". What overflows?
- Board 3, two comments: "i don't need this info". Which part?

## Picks on "Layout ideas"

- B1a (Findings first, dock for the draft only), on the summary paragraph at the top: "this is fine".
- B2: "i like this (A), but let's improve. 1 single column for expected and observed, just one after another. edits take from option B". New board B2 · D (B2dReadAEditB): read from A with Expected then Observed stacked, edit tab from B.
- B3: on the B3b mini map, "let's hide mini map it's ok". New board B3 · D (B3dNoMap): B3b with the map hidden, chapter path strip kept. This replaces the earlier "keep the small map" note.
- B3 · B reading column: "then i really like this format". Confirms B3 · D.
- B2 · D: "bingo". Confirmed.
- B4 · C (made-up product PR on the layer rows): "okay this is good." B4 pick: the layer rows of B4 · A, filled as B4 · C shows (only the affected subset, marks new, changed, removed, affected).

All four picks are in: B1a, B2 · D, B3 · D, B4 layer rows (as in B4 · C).
- B3 · D chapter path strip ("1 The skill… → 2 The harness → 3 …"): "dont need this". Removed the strip; the chapter tags moved under the chapter title. The chapter bar (Chapter 1 of 3, next chapter) stays.

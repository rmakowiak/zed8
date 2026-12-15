//! A review thread in the threads sidebar: its kind, its state, the result
//! in words and its steps. The Review panel reports the rows of its
//! worktree with [`set_review_rows`]; the sidebar draws them.

use crate::ThreadState;
use agent_ui::TerminalId;
use gpui::{
    Action, App, AppContext as _, Entity, EntityId, EventEmitter, Global, SharedString, WeakEntity,
};
use schemars::JsonSchema;
use serde::Deserialize;
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};
use workspace::Workspace;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThreadKind {
    AgentReview,
    AcceptanceTest,
    GuidedReview,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StepState {
    Done,
    /// The current step waits on you.
    Now,
    Running,
    Failed,
    ToDo,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReviewStep {
    pub label: SharedString,
    pub state: StepState,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReviewRow {
    pub kind: ThreadKind,
    pub state: ThreadState,
    pub line: SharedString,
    pub steps: Vec<ReviewStep>,
    /// What you do next when the row waits on you, such as "Review 3
    /// findings". A selected waiting row shows it as a button.
    pub next_action: Option<SharedString>,
}

/// Runs the next action of a review row that waits on you, such as
/// "Review 3 findings": its result opens in the editor pane. The right dock
/// does not change.
#[derive(Clone, PartialEq, Deserialize, JsonSchema, Action)]
#[action(namespace = thread_board)]
#[serde(deny_unknown_fields)]
pub struct RunNextAction {
    /// The terminal thread of the review, as its key string.
    pub terminal_id: String,
}

/// The GitHub PR of a worktree, for its heading in the sidebar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorktreePr {
    pub number: u64,
    pub title: SharedString,
}

impl ReviewRow {
    /// A Plannotator gate of the thread waits on you: the step that runs
    /// now waits instead.
    pub fn waiting_on(mut self, label: &str) -> Self {
        if self.state == ThreadState::Done {
            return self;
        }
        self.state = ThreadState::Waiting;
        self.line = format!("Waits on you · {label}").into();
        for step in &mut self.steps {
            if step.state == StepState::Running {
                step.state = StepState::Now;
            }
        }
        self
    }

    /// You marked the review done: it is done, whatever its skill reports.
    /// A step that failed stays failed.
    pub fn marked_done(mut self) -> Self {
        self.state = ThreadState::Done;
        self.line = "Done · marked by you".into();
        for step in &mut self.steps {
            if step.state != StepState::Failed {
                step.state = StepState::Done;
            }
        }
        self.next_action = None;
        self
    }

    /// The state of the review's terminal thread. The progress file of a
    /// review only says Running or Waiting, so a thread whose Claude exited
    /// or that the board finds stuck makes an unfinished review stuck.
    pub fn with_thread(mut self, thread: Option<ThreadState>, line: SharedString, exited: bool) -> Self {
        if self.state == ThreadState::Done || thread.is_none() {
            return self;
        }
        if exited {
            self.line = "Stuck · Claude exited".into();
        } else if thread == Some(ThreadState::Stuck) {
            self.line = line;
        } else {
            return self;
        }
        self.state = ThreadState::Stuck;
        for step in &mut self.steps {
            if matches!(step.state, StepState::Running | StepState::Now) {
                step.state = StepState::Failed;
            }
        }
        self
    }
}

/// The review rows of every Review panel, by panel.
#[derive(Default)]
pub struct ReviewRows {
    by_source: HashMap<EntityId, HashMap<TerminalId, ReviewRow>>,
    /// The name of each thread that runs a review action, by panel. The
    /// sidebar shows it in place of the terminal title, which Claude Code
    /// sets to its own name.
    titles: HashMap<EntityId, HashMap<TerminalId, SharedString>>,
    /// The worktree folders of each Review panel and their PR.
    prs: HashMap<EntityId, (Vec<PathBuf>, WorktreePr)>,
    /// The PR saved in `meta.json` of each worktree, by worktree folder.
    saved_prs: Vec<(PathBuf, WorktreePr)>,
}

/// A click on a review row in the sidebar asks the Review panel of
/// `workspace` to open the result of the review of `terminal_id` in the
/// editor pane.
#[derive(Clone, Debug)]
pub struct OpenReviewResult {
    pub workspace: WeakEntity<Workspace>,
    pub terminal_id: TerminalId,
}

impl EventEmitter<OpenReviewResult> for ReviewRows {}

struct GlobalReviewRows(Entity<ReviewRows>);

impl Global for GlobalReviewRows {}

impl ReviewRows {
    /// The store, made on first use, so the sidebar can observe it before
    /// any Review panel reports.
    pub fn global(cx: &mut App) -> Entity<Self> {
        if let Some(global) = cx.try_global::<GlobalReviewRows>() {
            return global.0.clone();
        }
        let rows = cx.new(|_| ReviewRows::default());
        cx.set_global(GlobalReviewRows(rows.clone()));
        rows
    }

    pub fn row(&self, terminal_id: TerminalId) -> Option<&ReviewRow> {
        self.by_source
            .values()
            .find_map(|rows| rows.get(&terminal_id))
    }

    pub fn worktree_pr(&self, worktree: &Path) -> Option<&WorktreePr> {
        let reported = self.prs.values().find_map(|(roots, pr)| {
            roots
                .iter()
                .any(|root| root.as_path() == worktree)
                .then_some(pr)
        });
        reported.or_else(|| {
            self.saved_prs
                .iter()
                .find(|(folder, _)| worktree.starts_with(folder))
                .map(|(_, pr)| pr)
        })
    }
}

/// The PR of the worktree folder, if a Review panel reported one, else the
/// PR saved in the worktree's `meta.json`.
pub fn worktree_pr(worktree: &Path, cx: &App) -> Option<WorktreePr> {
    let rows = cx.try_global::<GlobalReviewRows>()?.0.read(cx);
    rows.worktree_pr(worktree).cloned()
}

/// The Review panel `source` reports the PR of its worktree folders.
pub fn set_worktree_pr(
    source: EntityId,
    roots: Vec<PathBuf>,
    pr: Option<WorktreePr>,
    cx: &mut App,
) {
    let store = ReviewRows::global(cx);
    store.update(cx, |store, cx| {
        let new = pr.map(|pr| (roots, pr));
        if store.prs.get(&source) == new.as_ref() {
            return;
        }
        match new {
            Some(new) => store.prs.insert(source, new),
            None => store.prs.remove(&source),
        };
        cx.notify();
    });
}

/// The PRs saved in the worktrees' `meta.json`, by worktree folder. They
/// show until a Review panel reports the PR of the worktree.
pub fn set_saved_worktree_prs(prs: Vec<(PathBuf, WorktreePr)>, cx: &mut App) {
    let store = ReviewRows::global(cx);
    store.update(cx, |store, cx| {
        if store.saved_prs != prs {
            store.saved_prs = prs;
            cx.notify();
        }
    });
}

/// The review row of a terminal thread, if a Review panel reported one.
pub fn review_row(terminal_id: TerminalId, cx: &App) -> Option<ReviewRow> {
    let rows = cx.try_global::<GlobalReviewRows>()?.0.read(cx);
    rows.row(terminal_id).cloned()
}

/// The names of the threads that run a review action, by thread.
pub fn review_thread_titles(cx: &App) -> HashMap<TerminalId, SharedString> {
    let Some(rows) = cx.try_global::<GlobalReviewRows>() else {
        return HashMap::default();
    };
    rows.0
        .read(cx)
        .titles
        .values()
        .flat_map(|titles| titles.iter().map(|(id, title)| (*id, title.clone())))
        .collect()
}

/// Opens the result tab of the review row of `terminal_id`, or what its
/// Plannotator gate waits on, such as a spec: the Review panel of
/// `workspace` opens it. Does nothing for a thread that is neither.
// An event, not an action: the workspace that the sidebar just activated is
// not drawn yet, so an action would not reach its handlers.
pub fn open_review_result(workspace: WeakEntity<Workspace>, terminal_id: TerminalId, cx: &mut App) {
    let has_gate = crate::ThreadBoard::global(cx)
        .is_some_and(|board| board.read(cx).gate(terminal_id).is_some());
    if review_row(terminal_id, cx).is_none() && !has_gate {
        return;
    }
    let store = ReviewRows::global(cx);
    store.update(cx, |_, cx| {
        cx.emit(OpenReviewResult {
            workspace,
            terminal_id,
        })
    });
}

/// The Review panel `source` is gone: its rows and its PR leave the sidebar.
pub fn forget_source(source: EntityId, cx: &mut App) {
    let store = ReviewRows::global(cx);
    store.update(cx, |store, cx| {
        let had_rows = store.by_source.remove(&source).is_some();
        let had_titles = store.titles.remove(&source).is_some();
        let had_pr = store.prs.remove(&source).is_some();
        if had_rows || had_titles || had_pr {
            cx.notify();
        }
    });
}

/// The Review panel `source` reports the review rows of its threads.
pub fn set_review_rows(source: EntityId, rows: Vec<(TerminalId, ReviewRow)>, cx: &mut App) {
    let store = ReviewRows::global(cx);
    store.update(cx, |store, cx| {
        let rows: HashMap<_, _> = rows.into_iter().collect();
        if store.by_source.get(&source) == Some(&rows) {
            return;
        }
        store.by_source.insert(source, rows);
        cx.notify();
    });
}

/// The Review panel `source` reports the name of each thread that runs a
/// review action.
pub fn set_review_titles(source: EntityId, titles: Vec<(TerminalId, SharedString)>, cx: &mut App) {
    let store = ReviewRows::global(cx);
    store.update(cx, |store, cx| {
        let titles: HashMap<_, _> = titles.into_iter().collect();
        if store.titles.get(&source) == Some(&titles) {
            return;
        }
        store.titles.insert(source, titles);
        cx.notify();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step(label: &'static str, state: StepState) -> ReviewStep {
        ReviewStep {
            label: label.into(),
            state,
        }
    }

    #[test]
    fn a_review_that_you_mark_done_is_done_and_a_gate_does_not_reopen_it() {
        let waiting = ReviewRow {
            kind: ThreadKind::AgentReview,
            state: ThreadState::Waiting,
            line: "Waits on you · Findings".into(),
            steps: vec![
                step("Plan", StepState::Done),
                step("Lenses", StepState::Failed),
                step("Findings", StepState::Now),
                step("Post", StepState::ToDo),
            ],
            next_action: Some("Review 0 findings".into()),
        };
        let done = waiting.marked_done().waiting_on("Findings");
        assert_eq!(done.state, ThreadState::Done);
        assert_eq!(done.line.as_ref(), "Done · marked by you");
        assert_eq!(done.next_action, None);
        assert_eq!(
            done.steps,
            vec![
                step("Plan", StepState::Done),
                step("Lenses", StepState::Failed),
                step("Findings", StepState::Done),
                step("Post", StepState::Done),
            ]
        );
    }

    #[test]
    fn a_gate_makes_the_running_step_wait_on_you() {
        let running = ReviewRow {
            kind: ThreadKind::AgentReview,
            state: ThreadState::Running,
            line: "Running 6 lenses".into(),
            steps: vec![
                step("Plan", StepState::Done),
                step("Lenses", StepState::Running),
            ],
            next_action: None,
        };
        let waiting = running.waiting_on("Findings");
        assert_eq!(waiting.state, ThreadState::Waiting);
        assert_eq!(waiting.line.as_ref(), "Waits on you · Findings");
        assert_eq!(
            waiting.steps,
            vec![
                step("Plan", StepState::Done),
                step("Lenses", StepState::Now)
            ]
        );
    }

    #[test]
    fn a_gate_does_not_change_a_finished_review() {
        let done = ReviewRow {
            kind: ThreadKind::AgentReview,
            state: ThreadState::Done,
            line: "Done: 3 High findings".into(),
            steps: vec![step("Findings", StepState::Done)],
            next_action: None,
        };
        assert_eq!(done.clone().waiting_on("Findings"), done);
    }

    fn running_row() -> ReviewRow {
        ReviewRow {
            kind: ThreadKind::AgentReview,
            state: ThreadState::Running,
            line: "Running: Lenses".into(),
            steps: vec![
                step("Plan", StepState::Done),
                step("Lenses", StepState::Running),
            ],
            next_action: None,
        }
    }

    #[test]
    fn a_review_whose_claude_exited_is_stuck() {
        let stuck = running_row().with_thread(Some(ThreadState::Done), "Done 3m ago".into(), true);
        assert_eq!(stuck.state, ThreadState::Stuck);
        assert_eq!(stuck.line.as_ref(), "Stuck · Claude exited");
        assert_eq!(
            stuck.steps,
            vec![
                step("Plan", StepState::Done),
                step("Lenses", StepState::Failed)
            ]
        );
    }

    #[test]
    fn a_review_whose_thread_is_stuck_shows_the_board_line() {
        let stuck = running_row().with_thread(
            Some(ThreadState::Stuck),
            "Stuck · no output for 9m".into(),
            false,
        );
        assert_eq!(stuck.state, ThreadState::Stuck);
        assert_eq!(stuck.line.as_ref(), "Stuck · no output for 9m");
    }

    #[test]
    fn a_running_or_finished_review_keeps_its_own_state() {
        assert_eq!(
            running_row().with_thread(Some(ThreadState::Running), "Thinking".into(), false),
            running_row()
        );
        assert_eq!(running_row().with_thread(None, "".into(), false), running_row());
        let done = ReviewRow {
            state: ThreadState::Done,
            line: "Done: 3 High findings".into(),
            ..running_row()
        };
        assert_eq!(
            done.clone()
                .with_thread(Some(ThreadState::Done), "Done 1m ago".into(), true),
            done
        );
    }

    #[gpui::test]
    fn a_closed_panel_leaves_no_rows(cx: &mut gpui::TestAppContext) {
        let terminal_id = TerminalId::from_key_string("6f1c1f0e-0000-4000-8000-000000000001")
            .expect("a terminal id");
        let source = cx.update(|cx| cx.new(|_| ())).entity_id();
        let worktree = PathBuf::from("/worktrees/pr-47233");
        cx.update(|cx| {
            set_review_rows(source, vec![(terminal_id, running_row())], cx);
            set_worktree_pr(
                source,
                vec![worktree.clone()],
                Some(WorktreePr {
                    number: 47233,
                    title: "Add MCP exploratory QA skill and harness".into(),
                }),
                cx,
            );
            forget_source(source, cx);
            assert_eq!(review_row(terminal_id, cx), None);
            assert_eq!(worktree_pr(&worktree, cx), None);
        });
    }

    #[gpui::test]
    fn the_sidebar_reads_the_row_that_a_panel_reports(cx: &mut gpui::TestAppContext) {
        let terminal_id = TerminalId::from_key_string("6f1c1f0e-0000-4000-8000-000000000001")
            .expect("a terminal id");
        let source = cx.update(|cx| cx.new(|_| ())).entity_id();
        let row = ReviewRow {
            kind: ThreadKind::AgentReview,
            state: ThreadState::Done,
            line: "Done: 3 High findings".into(),
            steps: Vec::new(),
            next_action: None,
        };
        cx.update(|cx| {
            assert_eq!(review_row(terminal_id, cx), None);
            set_review_rows(source, vec![(terminal_id, row.clone())], cx);
            assert_eq!(review_row(terminal_id, cx), Some(row));
            set_review_rows(source, Vec::new(), cx);
            assert_eq!(review_row(terminal_id, cx), None);
        });
    }

    #[gpui::test]
    fn only_a_review_row_asks_to_open_its_result(cx: &mut gpui::TestAppContext) {
        let review = TerminalId::from_key_string("6f1c1f0e-0000-4000-8000-000000000001")
            .expect("a terminal id");
        let plain = TerminalId::from_key_string("6f1c1f0e-0000-4000-8000-000000000004")
            .expect("a terminal id");
        let source = cx.update(|cx| cx.new(|_| ())).entity_id();
        let asked = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let _subscription = cx.update(|cx| {
            let store = ReviewRows::global(cx);
            let asked = asked.clone();
            cx.subscribe(&store, move |_, event: &OpenReviewResult, _| {
                asked.borrow_mut().push(event.terminal_id)
            })
        });
        cx.update(|cx| {
            set_review_rows(
                source,
                vec![(
                    review,
                    ReviewRow {
                        kind: ThreadKind::GuidedReview,
                        state: ThreadState::Done,
                        line: "Ready: 0 of 3 chapters read".into(),
                        steps: Vec::new(),
                        next_action: None,
                    },
                )],
                cx,
            );
            open_review_result(WeakEntity::new_invalid(), plain, cx);
            open_review_result(WeakEntity::new_invalid(), review, cx);
        });
        cx.run_until_parked();
        assert_eq!(*asked.borrow(), vec![review]);
    }

    #[gpui::test]
    fn a_thread_that_waits_on_a_spec_asks_to_open_it(cx: &mut gpui::TestAppContext) {
        let waiting = TerminalId::from_key_string("6f1c1f0e-0000-4000-8000-000000000005")
            .expect("a terminal id");
        let source = cx.update(|cx| cx.new(|_| ())).entity_id();
        let asked = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let _subscription = cx.update(|cx| {
            crate::init(cx);
            let store = ReviewRows::global(cx);
            let asked = asked.clone();
            cx.subscribe(&store, move |_, event: &OpenReviewResult, _| {
                asked.borrow_mut().push(event.terminal_id)
            })
        });
        cx.update(|cx| {
            open_review_result(WeakEntity::new_invalid(), waiting, cx);
            crate::set_gates(source, vec![(waiting, "Spec".into())], cx);
            open_review_result(WeakEntity::new_invalid(), waiting, cx);
        });
        cx.run_until_parked();
        assert_eq!(*asked.borrow(), vec![waiting]);
    }

    #[gpui::test]
    fn the_sidebar_reads_the_name_of_each_review_thread(cx: &mut gpui::TestAppContext) {
        let review = TerminalId::from_key_string("6f1c1f0e-0000-4000-8000-000000000001")
            .expect("a terminal id");
        let source = cx.update(|cx| cx.new(|_| ())).entity_id();
        cx.update(|cx| {
            assert!(review_thread_titles(cx).is_empty());
            set_review_titles(source, vec![(review, "Agent review".into())], cx);
            assert_eq!(
                review_thread_titles(cx),
                HashMap::from_iter([(review, SharedString::from("Agent review"))])
            );
            forget_source(source, cx);
            assert!(review_thread_titles(cx).is_empty());
        });
    }

    #[gpui::test]
    fn the_sidebar_reads_the_pr_of_a_worktree(cx: &mut gpui::TestAppContext) {
        let source = cx.update(|cx| cx.new(|_| ())).entity_id();
        let worktree = PathBuf::from("/worktrees/pr-47233");
        let pr = WorktreePr {
            number: 47233,
            title: "Add MCP exploratory QA skill and harness".into(),
        };
        cx.update(|cx| {
            assert_eq!(worktree_pr(&worktree, cx), None);
            set_worktree_pr(source, vec![worktree.clone()], Some(pr.clone()), cx);
            assert_eq!(worktree_pr(&worktree, cx), Some(pr));
            assert_eq!(worktree_pr(Path::new("/worktrees/other"), cx), None);
            set_worktree_pr(source, vec![worktree.clone()], None, cx);
            assert_eq!(worktree_pr(&worktree, cx), None);
        });
    }

    #[gpui::test]
    fn a_saved_pr_shows_until_a_review_panel_reports_the_pr(cx: &mut gpui::TestAppContext) {
        let source = cx.update(|cx| cx.new(|_| ())).entity_id();
        let checkout = PathBuf::from("/worktrees/pr-47233/n8n");
        let saved = WorktreePr {
            number: 47233,
            title: "Add MCP exploratory QA skill".into(),
        };
        let reported = WorktreePr {
            number: 47233,
            title: "Add the MCP QA skill".into(),
        };
        cx.update(|cx| {
            set_saved_worktree_prs(vec![(PathBuf::from("/worktrees/pr-47233"), saved.clone())], cx);
            assert_eq!(worktree_pr(&checkout, cx), Some(saved.clone()));
            assert_eq!(worktree_pr(Path::new("/worktrees/pr-4723"), cx), None);
            set_worktree_pr(source, vec![checkout.clone()], Some(reported.clone()), cx);
            assert_eq!(worktree_pr(&checkout, cx), Some(reported));
            forget_source(source, cx);
            assert_eq!(worktree_pr(&checkout, cx), Some(saved));
        });
    }
}

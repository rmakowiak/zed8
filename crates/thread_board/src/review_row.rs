//! A review thread in the threads sidebar: its kind, its state, the result
//! in words and its steps. The Review panel reports the rows of its
//! worktree with [`set_review_rows`]; the sidebar draws them.

use crate::ThreadState;
use agent_ui::TerminalId;
use gpui::{App, AppContext as _, Entity, EntityId, Global, SharedString};
use std::collections::HashMap;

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
}

/// The review rows of every Review panel, by panel.
#[derive(Default)]
pub struct ReviewRows {
    by_source: HashMap<EntityId, HashMap<TerminalId, ReviewRow>>,
}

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
}

/// The review row of a terminal thread, if a Review panel reported one.
pub fn review_row(terminal_id: TerminalId, cx: &App) -> Option<ReviewRow> {
    let rows = cx.try_global::<GlobalReviewRows>()?.0.read(cx);
    rows.row(terminal_id).cloned()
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
    fn a_gate_makes_the_running_step_wait_on_you() {
        let running = ReviewRow {
            kind: ThreadKind::AgentReview,
            state: ThreadState::Running,
            line: "Running 6 lenses".into(),
            steps: vec![
                step("Plan", StepState::Done),
                step("Lenses", StepState::Running),
            ],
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
        };
        assert_eq!(done.clone().waiting_on("Findings"), done);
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
        };
        cx.update(|cx| {
            assert_eq!(review_row(terminal_id, cx), None);
            set_review_rows(source, vec![(terminal_id, row.clone())], cx);
            assert_eq!(review_row(terminal_id, cx), Some(row));
            set_review_rows(source, Vec::new(), cx);
            assert_eq!(review_row(terminal_id, cx), None);
        });
    }
}

//! The review state: what the threads sidebar shows for each review thread,
//! read from the review folder and the progress that the skill writes.

use crate::{
    actions::{ActionProgress, ReviewAction},
    panel_state::PanelState,
};
use agent_ui::TerminalId;
use std::path::Path;
use thread_board::{ReviewRow, ReviewStep, StepState, ThreadKind, ThreadState};
use util::ResultExt as _;

/// The sidebar row of each review thread of the worktree, by thread.
pub fn review_rows(state: &PanelState) -> Vec<(TerminalId, ReviewRow)> {
    let agent_thread = state
        .actions
        .thread(ReviewAction::AgentReview)
        .and_then(|id| TerminalId::from_key_string(id).log_err());
    agent_thread
        .zip(state.agent_row.clone())
        .into_iter()
        .collect()
}

/// The row of the agent review: done when it wrote its findings, else the
/// step that runs now. None when the review has not started.
pub fn agent_review_row(
    review_dir: Option<&Path>,
    progress: Option<&ActionProgress>,
    waits: bool,
) -> Option<ReviewRow> {
    let action = ReviewAction::AgentReview;
    let labels: Vec<String> = match progress.filter(|progress| !progress.steps.is_empty()) {
        Some(progress) => progress.steps.clone(),
        None => action
            .default_steps()
            .iter()
            .map(|step| step.to_string())
            .collect(),
    };
    let findings = review_dir.and_then(|dir| {
        let json = std::fs::read_to_string(dir.join("findings-merged.json")).ok()?;
        crate::findings::saved_findings(&json)
            .map_err(|error| log::warn!("plannotator: cannot read findings-merged.json: {error:#}"))
            .ok()
    });
    // A review that runs again keeps its old findings until it reports done.
    let done = match progress {
        Some(progress) => progress.done,
        None => findings.is_some(),
    };
    let steps = |state_of: &dyn Fn(usize) -> StepState| {
        labels
            .iter()
            .enumerate()
            .map(|(ix, label)| ReviewStep {
                label: label.clone().into(),
                state: state_of(ix),
            })
            .collect::<Vec<_>>()
    };
    if done {
        let line = match (
            &findings,
            progress.and_then(|progress| progress.summary.as_deref()),
        ) {
            (Some(findings), _) => crate::findings::result_line(
                findings
                    .iter()
                    .filter_map(|finding| finding.severity.as_deref()),
            ),
            (None, Some(summary)) => format!("Done: {summary}"),
            (None, None) => "Done".to_string(),
        };
        return Some(ReviewRow {
            kind: ThreadKind::AgentReview,
            state: ThreadState::Done,
            line: line.into(),
            steps: steps(&|_| StepState::Done),
        });
    }
    let progress = progress?;
    let current = progress
        .step
        .unwrap_or(0)
        .min(labels.len().saturating_sub(1));
    let current_label = labels.get(current).cloned().unwrap_or_default();
    let what = progress.summary.clone().or_else(|| progress.detail.clone());
    let (state, current_state, line) = if waits {
        let what = what.unwrap_or(current_label);
        (
            ThreadState::Waiting,
            StepState::Now,
            format!("Waits on you · {what}"),
        )
    } else {
        let line = what.unwrap_or_else(|| format!("Running: {current_label}"));
        (ThreadState::Running, StepState::Running, line)
    };
    Some(ReviewRow {
        kind: ThreadKind::AgentReview,
        state,
        line: line.into(),
        steps: steps(&|ix| match ix.cmp(&current) {
            std::cmp::Ordering::Less => StepState::Done,
            std::cmp::Ordering::Equal => current_state,
            std::cmp::Ordering::Greater => StepState::ToDo,
        }),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::FixtureReview;

    fn fixture(target: &str) -> Option<FixtureReview> {
        let review = FixtureReview::load(target).expect("load the fixture");
        if review.is_none() {
            eprintln!("skipped: zed8/review-cycle/fixtures is missing");
        }
        review
    }

    /// The fixture folder itself, for a review with no PR in `pr.json`. Read only.
    fn review_folder(target: &str) -> Option<std::path::PathBuf> {
        let dir = crate::test_support::fixtures_dir()?
            .join("n8n-reviews")
            .join(target);
        dir.is_dir().then_some(dir)
    }

    fn progress(json: &str) -> ActionProgress {
        serde_json::from_str(json).expect("progress json")
    }

    fn states(row: &ReviewRow) -> Vec<(&str, StepState)> {
        row.steps
            .iter()
            .map(|step| (step.label.as_ref(), step.state))
            .collect()
    }

    #[test]
    fn the_agent_review_of_pr_47233_is_done_with_3_high_findings() {
        let Some(review) = fixture("pr-47233") else {
            return;
        };
        let row = agent_review_row(Some(&review.review_dir()), None, false)
            .expect("the agent review of PR 47233");
        assert_eq!(row.kind, ThreadKind::AgentReview);
        assert_eq!(row.state, ThreadState::Done);
        assert_eq!(row.line.as_ref(), "Done: 3 High findings");
        assert_eq!(
            states(&row),
            vec![
                ("Plan", StepState::Done),
                ("Lenses", StepState::Done),
                ("Verify", StepState::Done),
                ("Findings", StepState::Done),
            ]
        );
    }

    #[test]
    fn a_review_that_reports_done_shows_the_result_of_its_findings() {
        let Some(review) = fixture("pr-47233") else {
            return;
        };
        let done = progress(
            r#"{"steps":["Plan","Lenses","Verify","Findings"],"step":3,"done":true,"summary":"3 High findings"}"#,
        );
        let row = agent_review_row(Some(&review.review_dir()), Some(&done), false)
            .expect("a finished review");
        assert_eq!(row.state, ThreadState::Done);
        assert_eq!(row.line.as_ref(), "Done: 3 High findings");
        assert!(row.steps.iter().all(|step| step.state == StepState::Done));
    }

    #[test]
    fn the_agent_review_thread_of_pr_47233_gets_its_row() {
        let Some(review) = fixture("pr-47233") else {
            return;
        };
        let thread = "6f1c1f0e-0000-4000-8000-000000000001";
        review
            .set_action_thread(ReviewAction::AgentReview, thread)
            .expect("save the action store");
        let github = review.github();
        let rows = review_rows(&review.panel_state(&github));
        let terminal_id = TerminalId::from_key_string(thread).expect("a terminal id");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].0, terminal_id);
        assert_eq!(rows[0].1.line.as_ref(), "Done: 3 High findings");
    }

    #[test]
    fn a_worktree_with_no_review_thread_has_no_rows() {
        let Some(review) = fixture("pr-47233") else {
            return;
        };
        let github = review.github();
        assert_eq!(review_rows(&review.panel_state(&github)), Vec::new());
    }

    #[test]
    fn the_agent_review_of_pr_47461_found_nothing_above_the_floor() {
        let Some(review) = fixture("pr-47461") else {
            return;
        };
        let row = agent_review_row(Some(&review.review_dir()), None, false)
            .expect("the agent review of PR 47461");
        assert_eq!(row.state, ThreadState::Done);
        assert_eq!(row.line.as_ref(), "Done: No findings");
    }

    #[test]
    fn pr_46664_has_no_agent_review_until_one_starts() {
        let Some(review_dir) = review_folder("pr-46664") else {
            return;
        };
        assert_eq!(
            agent_review_row(Some(review_dir.as_path()), None, false),
            None
        );
        assert_eq!(agent_review_row(None, None, false), None);
    }

    #[test]
    fn a_running_review_shows_the_step_that_runs_now() {
        let Some(review_dir) = review_folder("pr-46664") else {
            return;
        };
        let running = progress(
            r#"{"steps":["Plan","Lenses","Verify","Findings"],"step":1,"detail":"Lenses 2/4","summary":"Running 6 lenses"}"#,
        );
        let row = agent_review_row(Some(review_dir.as_path()), Some(&running), false)
            .expect("a running review");
        assert_eq!(row.state, ThreadState::Running);
        assert_eq!(row.line.as_ref(), "Running 6 lenses");
        assert_eq!(
            states(&row),
            vec![
                ("Plan", StepState::Done),
                ("Lenses", StepState::Running),
                ("Verify", StepState::ToDo),
                ("Findings", StepState::ToDo),
            ]
        );
    }

    #[test]
    fn a_new_run_on_old_findings_runs_until_it_reports_done() {
        let Some(review) = fixture("pr-47233") else {
            return;
        };
        let started = progress(r#"{"step":0}"#);
        let row = agent_review_row(Some(&review.review_dir()), Some(&started), false)
            .expect("a running review");
        assert_eq!(row.state, ThreadState::Running);
        assert_eq!(row.line.as_ref(), "Running: Plan");
        assert_eq!(row.steps[0].state, StepState::Running);
    }

    #[test]
    fn a_review_that_asks_in_its_thread_waits_on_you() {
        let asking = progress(r#"{"step":0,"waiting":true,"summary":"Which base branch?"}"#);
        let row = agent_review_row(None, Some(&asking), true).expect("a waiting review");
        assert_eq!(row.state, ThreadState::Waiting);
        assert_eq!(row.line.as_ref(), "Waits on you · Which base branch?");
        assert_eq!(row.steps[0].state, StepState::Now);
        assert_eq!(
            row.steps.len(),
            ReviewAction::AgentReview.default_steps().len()
        );
    }
}

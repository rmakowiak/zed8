//! The review state: what the threads sidebar shows for each review thread,
//! read from the review folder and the progress that the skill writes.

use crate::{
    actions::{ActionProgress, ReviewAction},
    guide::LoadedGuide,
    manual_test_view::ManualTestResults,
    panel_state::PanelState,
};
use agent_ui::TerminalId;
use std::path::Path;
use thread_board::{ReviewRow, ReviewStep, StepState, ThreadKind, ThreadState, WorktreePr};
use util::ResultExt as _;

/// The sidebar row of each review thread of the worktree, by thread.
pub fn review_rows(state: &PanelState) -> Vec<(TerminalId, ReviewRow)> {
    ReviewAction::ALL
        .iter()
        .filter_map(|action| {
            let row = state.review_rows.get(action)?;
            let thread = state.actions.thread(*action)?;
            let thread = TerminalId::from_key_string(thread).log_err()?;
            Some((thread, row.clone()))
        })
        .collect()
}

/// The result tab of the review thread `terminal_id`, which a click on its
/// row and its next action open. None for a thread that is not a review.
pub fn result_target(state: &PanelState, terminal_id: &str) -> Option<crate::OpenReview> {
    let action = ReviewAction::ALL
        .iter()
        .find(|action| state.actions.thread(**action) == Some(terminal_id))?;
    match action {
        ReviewAction::AgentReview => Some(crate::OpenReview::Findings),
        ReviewAction::ManualTest => Some(crate::OpenReview::AcceptanceTest),
        ReviewAction::GuidedReview => Some(crate::OpenReview::Guide),
        ReviewAction::Fix => None,
    }
}

/// How a fact of the findings tab shows its value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FactTone {
    Plain,
    /// The blast radius level, as a severity rank: 4 for high.
    Level(u8),
    /// The "For you" note.
    Accent,
}

/// One short fact beside the review summary in the findings tab.
#[derive(Clone, Debug, PartialEq)]
pub struct FindingsFact {
    pub label: &'static str,
    pub value: String,
    pub tone: FactTone,
    /// The full text, for the tooltip.
    pub detail: Option<String>,
}

/// The top of the findings tab: the review summary, the facts beside it,
/// and the findings above the floor (High and Critical) that you tick.
#[derive(Clone, Debug, PartialEq)]
pub struct FindingsOverview {
    pub summary: Option<String>,
    pub facts: Vec<FindingsFact>,
    pub findings: Vec<crate::findings::ExternalAnnotation>,
}

/// The findings tab of the finished agent review of the worktree.
pub fn findings_overview(state: &PanelState) -> Option<FindingsOverview> {
    let saved = state.agent_saved.as_ref()?;
    Some(saved_findings_overview(saved))
}

pub fn saved_findings_overview(saved: &crate::panel_state::SavedAgentReview) -> FindingsOverview {
    let mut facts = Vec::new();
    if let Some(blast_radius) = &saved.blast_radius {
        let value = match &blast_radius.reason {
            Some(reason) => format!("{} · {reason}", blast_radius.level),
            None => blast_radius.level.clone(),
        };
        facts.push(FindingsFact {
            label: "Blast radius",
            detail: Some(value.clone()),
            value,
            tone: FactTone::Level(blast_radius_rank(&blast_radius.level)),
        });
    }
    if let Some(requirements) = &saved.requirements {
        facts.push(FindingsFact {
            label: "Requirements",
            value: requirements.clone(),
            tone: FactTone::Plain,
            detail: None,
        });
    }
    if let Some(below_floor) = &saved.below_floor {
        facts.push(FindingsFact {
            label: "Below the floor",
            value: crate::findings::severity_counts(below_floor),
            tone: FactTone::Plain,
            detail: None,
        });
    }
    if let Some(note) = crate::findings::for_you_note(&saved.findings) {
        facts.push(FindingsFact {
            label: "For you",
            value: crate::findings::for_you_headline(&note),
            tone: FactTone::Accent,
            detail: Some(note),
        });
    }
    FindingsOverview {
        summary: saved.summary.clone(),
        facts,
        findings: above_the_floor(&saved.findings),
    }
}

/// The findings of Critical and High severity. The rest are below the floor,
/// and the "For you" note is not a finding.
pub fn above_the_floor(findings: &[crate::findings::ExternalAnnotation]) -> Vec<crate::findings::ExternalAnnotation> {
    findings
        .iter()
        .filter(|finding| {
            finding
                .severity
                .as_deref()
                .is_some_and(|severity| crate::findings::severity_rank(severity) >= 4)
        })
        .cloned()
        .collect()
}

fn blast_radius_rank(level: &str) -> u8 {
    match level {
        "critical" => 5,
        "high" => 4,
        "medium" => 3,
        _ => 2,
    }
}

/// The dock shows Start review when the worktree is open, it has a PR, and
/// no review of the PR started or left a result.
pub fn shows_start_review(state: &PanelState) -> bool {
    let started = ReviewAction::ALL
        .iter()
        .any(|action| state.actions.thread(*action).is_some());
    !state.roots.is_empty()
        && state.pr.is_some()
        && !started
        && state.review_rows.is_empty()
        && state.rounds.is_empty()
}

/// The PR of the worktree, for its heading in the sidebar.
pub fn worktree_pr(state: &PanelState) -> Option<WorktreePr> {
    let pr = state.pr.as_ref()?;
    Some(WorktreePr {
        number: pr.number,
        title: n8n_worktree_manager::reviews::display_title(&pr.title).into(),
    })
}

/// The header of the Review dock: the PR and its links.
#[derive(Clone, Debug, PartialEq)]
pub struct DockHeader {
    /// The PR number and title, such as "#47233 Add MCP exploratory QA skill".
    pub title: String,
    /// The author and the base branch.
    pub byline: String,
    pub pr_url: String,
    /// None when no ticket key is known: the Linear button is then disabled.
    pub linear_url: Option<String>,
}

/// The dock header of the worktree's PR. None without a PR.
pub fn dock_header(state: &PanelState) -> Option<DockHeader> {
    let pr = state.pr.as_ref()?;
    let base = (!pr.base_ref_name.is_empty()).then(|| format!("base origin/{}", pr.base_ref_name));
    let author = Some(pr.author_login().to_string()).filter(|author| !author.is_empty());
    Some(DockHeader {
        title: format!(
            "#{} {}",
            pr.number,
            n8n_worktree_manager::reviews::display_title(&pr.title)
        ),
        byline: author
            .into_iter()
            .chain(base)
            .collect::<Vec<_>>()
            .join(" · "),
        pr_url: pr.url.clone(),
        linear_url: state
            .linear_issue
            .as_deref()
            .map(crate::tools::linear_issue_url),
    })
}

fn step_labels(action: ReviewAction, progress: Option<&ActionProgress>) -> Vec<String> {
    match progress.filter(|progress| !progress.steps.is_empty()) {
        Some(progress) => progress.steps.clone(),
        None => action
            .default_steps()
            .iter()
            .map(|step| step.to_string())
            .collect(),
    }
}

fn steps_with(labels: &[String], state_of: impl Fn(usize) -> StepState) -> Vec<ReviewStep> {
    labels
        .iter()
        .enumerate()
        .map(|(ix, label)| ReviewStep {
            label: label.clone().into(),
            state: state_of(ix),
        })
        .collect()
}

fn current_step(labels: &[String], progress: &ActionProgress) -> usize {
    progress
        .step
        .unwrap_or(0)
        .min(labels.len().saturating_sub(1))
}

/// A review that runs: the steps before the current one are done, and the
/// current one runs, or waits on you when the skill asks in its thread.
fn running_row(
    kind: ThreadKind,
    labels: &[String],
    progress: &ActionProgress,
    waits: bool,
) -> ReviewRow {
    let current = current_step(labels, progress);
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
    ReviewRow {
        kind,
        state,
        line: line.into(),
        steps: steps_with(labels, |ix| match ix.cmp(&current) {
            std::cmp::Ordering::Less => StepState::Done,
            std::cmp::Ordering::Equal => current_state,
            std::cmp::Ordering::Greater => StepState::ToDo,
        }),
        next_action: None,
    }
}

/// The row of a review whose thread started and wrote no progress yet: its
/// first step runs.
pub fn started_row(action: ReviewAction) -> Option<ReviewRow> {
    let kind = match action {
        ReviewAction::AgentReview => ThreadKind::AgentReview,
        ReviewAction::ManualTest => ThreadKind::AcceptanceTest,
        ReviewAction::GuidedReview => ThreadKind::GuidedReview,
        ReviewAction::Fix => return None,
    };
    let labels = step_labels(action, None);
    Some(running_row(
        kind,
        &labels,
        &ActionProgress::default(),
        false,
    ))
}

/// The row of the agent review: done when it wrote its findings, else the
/// step that runs now. None when the review has not started.
pub fn agent_review_row(
    review_dir: Option<&Path>,
    progress: Option<&ActionProgress>,
    waits: bool,
) -> Option<ReviewRow> {
    let labels = step_labels(ReviewAction::AgentReview, progress);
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
    if !done {
        let progress = progress?;
        let mut row = running_row(ThreadKind::AgentReview, &labels, progress, waits);
        // The older skill waits at its findings gate with the findings written.
        let at_findings = labels
            .get(current_step(&labels, progress))
            .is_some_and(|label| label == "Findings");
        row.next_action = findings.as_ref().filter(|_| at_findings).map(|findings| {
            let count = findings
                .iter()
                .filter_map(|finding| finding.severity.as_deref())
                .filter(|severity| crate::findings::severity_rank(severity) >= 4)
                .count();
            match count {
                1 => "Review 1 finding".to_string(),
                count => format!("Review {count} findings"),
            }
            .into()
        });
        return Some(row);
    }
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
    Some(ReviewRow {
        kind: ThreadKind::AgentReview,
        state: ThreadState::Done,
        line: line.into(),
        steps: steps_with(&labels, |_| StepState::Done),
        next_action: None,
    })
}

/// The row of the acceptance test: done when it wrote its results, with a
/// red Results step when a case failed. None when the test has not started.
pub fn acceptance_test_row(
    results: Option<&ManualTestResults>,
    progress: Option<&ActionProgress>,
    waits: bool,
) -> Option<ReviewRow> {
    let labels = step_labels(ReviewAction::ManualTest, progress);
    // A test that runs again keeps its old results until it reports done.
    let done = match progress {
        Some(progress) => progress.done,
        None => results.is_some(),
    };
    if !done {
        return Some(running_row(
            ThreadKind::AcceptanceTest,
            &labels,
            progress?,
            waits,
        ));
    }
    let (line, failed) = match (
        results,
        progress.and_then(|progress| progress.summary.as_deref()),
    ) {
        (Some(results), _) => {
            let (passed, failed, blocked) = results.counts();
            let mut line = format!("Done: {passed} passed, {failed} failed");
            if blocked > 0 {
                line.push_str(&format!(", {blocked} blocked"));
            }
            (line, failed > 0)
        }
        (None, Some(summary)) => (format!("Done: {summary}"), false),
        (None, None) => ("Done".to_string(), false),
    };
    let last = labels.len().saturating_sub(1);
    Some(ReviewRow {
        kind: ThreadKind::AcceptanceTest,
        state: ThreadState::Done,
        line: line.into(),
        steps: steps_with(&labels, |ix| {
            if failed && ix == last {
                StepState::Failed
            } else {
                StepState::Done
            }
        }),
        next_action: None,
    })
}

/// The row of the guided review: once the guide is written, one step for
/// each chapter, done when you read it. None when the review has not started.
pub fn guided_review_row(
    guide: Option<&LoadedGuide>,
    progress: Option<&ActionProgress>,
    waits: bool,
) -> Option<ReviewRow> {
    let labels = step_labels(ReviewAction::GuidedReview, progress);
    // The skill stays on its last step (Feedback) while you read the guide
    // it wrote, so only an earlier step means a new guide is being written.
    let writing = progress.filter(|progress| {
        !progress.done && (guide.is_none() || progress.step.unwrap_or(0) + 1 < labels.len())
    });
    if let Some(progress) = writing {
        return Some(running_row(
            ThreadKind::GuidedReview,
            &labels,
            progress,
            waits,
        ));
    }
    let Some(guide) = guide else {
        let progress = progress?;
        let line = match &progress.summary {
            Some(summary) => format!("Done: {summary}"),
            None => "Done".to_string(),
        };
        return Some(ReviewRow {
            kind: ThreadKind::GuidedReview,
            state: ThreadState::Done,
            line: line.into(),
            steps: steps_with(&labels, |_| StepState::Done),
            next_action: None,
        });
    };
    let chapters = &guide.envelope.guide.sections;
    let read = (0..chapters.len())
        .filter(|chapter| guide.is_reviewed(*chapter))
        .count();
    let word = if read == chapters.len() {
        "Done"
    } else {
        "Ready"
    };
    Some(ReviewRow {
        kind: ThreadKind::GuidedReview,
        state: ThreadState::Done,
        line: format!("{word}: {read} of {} chapters read", chapters.len()).into(),
        steps: chapters
            .iter()
            .enumerate()
            .map(|(ix, chapter)| ReviewStep {
                label: chapter_label(ix + 1, &chapter.title).into(),
                state: if guide.is_reviewed(ix) {
                    StepState::Done
                } else {
                    StepState::ToDo
                },
            })
            .collect(),
        next_action: None,
    })
}

/// The chapter number and the first word of its title that is not an
/// article, such as "1 Skill" for "The skill and its plugin link": the step
/// labels share one sidebar row.
fn chapter_label(number: usize, title: &str) -> String {
    let word = title
        .split_whitespace()
        .map(|word| word.trim_matches(|character: char| !character.is_alphanumeric()))
        .find(|word| {
            !word.is_empty() && !matches!(word.to_lowercase().as_str(), "the" | "a" | "an")
        });
    let Some(word) = word else {
        return number.to_string();
    };
    let mut characters = word.chars();
    let first: String = characters
        .next()
        .into_iter()
        .flat_map(char::to_uppercase)
        .collect();
    format!("{number} {first}{}", characters.as_str())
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

    fn acceptance_results(target: &str) -> Option<ManualTestResults> {
        let path = review_folder(target)?
            .join("acceptance-test")
            .join("results.json");
        crate::manual_test_view::load_results(&path)
    }

    fn fixture_guide(branch: &str) -> Option<LoadedGuide> {
        let dir = crate::test_support::fixtures_dir()?.join("plannotator-guides");
        crate::guide::find_guide(&dir, Some(branch), None)
    }

    #[test]
    fn the_acceptance_test_of_pr_47233_is_done_with_5_failed_cases() {
        let Some(results) = acceptance_results("pr-47233") else {
            return;
        };
        let row = acceptance_test_row(Some(&results), None, false)
            .expect("the acceptance test of PR 47233");
        assert_eq!(row.kind, ThreadKind::AcceptanceTest);
        assert_eq!(row.state, ThreadState::Done);
        assert_eq!(row.line.as_ref(), "Done: 7 passed, 5 failed");
        assert_eq!(
            states(&row),
            vec![
                ("Charter", StepState::Done),
                ("Instance", StepState::Done),
                ("Run", StepState::Done),
                ("Results", StepState::Failed),
            ]
        );
    }

    #[test]
    fn an_acceptance_test_with_no_failed_case_has_a_green_results_step() {
        let Some(results) = acceptance_results("pr-47461") else {
            return;
        };
        let row = acceptance_test_row(Some(&results), None, false)
            .expect("the acceptance test of PR 47461");
        assert_eq!(row.line.as_ref(), "Done: 8 passed, 0 failed, 1 blocked");
        assert!(row.steps.iter().all(|step| step.state == StepState::Done));
    }

    #[test]
    fn the_acceptance_test_of_pr_46664_counts_its_blocked_cases() {
        let Some(results) = acceptance_results("pr-46664") else {
            return;
        };
        let row = acceptance_test_row(Some(&results), None, false)
            .expect("the acceptance test of PR 46664");
        assert_eq!(row.line.as_ref(), "Done: 25 passed, 3 failed, 3 blocked");
        assert_eq!(row.steps[3].state, StepState::Failed);
    }

    #[test]
    fn a_running_acceptance_test_shows_the_step_that_runs_now() {
        let running = progress(r#"{"step":2,"detail":"Run 3/8"}"#);
        let row = acceptance_test_row(None, Some(&running), false).expect("a running test");
        assert_eq!(row.kind, ThreadKind::AcceptanceTest);
        assert_eq!(row.state, ThreadState::Running);
        assert_eq!(row.line.as_ref(), "Run 3/8");
        assert_eq!(
            states(&row),
            vec![
                ("Charter", StepState::Done),
                ("Instance", StepState::Done),
                ("Run", StepState::Running),
                ("Results", StepState::ToDo),
            ]
        );
        assert_eq!(acceptance_test_row(None, None, false), None);
    }

    #[test]
    fn the_guided_review_of_pr_47233_has_one_step_per_chapter() {
        let Some(guide) = fixture_guide("context-mcp-qa-skill") else {
            return;
        };
        let row = guided_review_row(Some(&guide), None, false).expect("the guide of PR 47233");
        assert_eq!(row.kind, ThreadKind::GuidedReview);
        assert_eq!(row.state, ThreadState::Done);
        assert_eq!(row.line.as_ref(), "Ready: 0 of 3 chapters read");
        assert_eq!(
            states(&row),
            vec![
                ("1 Skill", StepState::ToDo),
                ("2 Harness", StepState::ToDo),
                ("3 Smoke", StepState::ToDo),
            ]
        );
    }

    #[test]
    fn a_read_chapter_is_a_done_step() {
        let Some(mut guide) = fixture_guide("context-mcp-qa-skill") else {
            return;
        };
        guide.envelope.reviewed = vec![true, false, false];
        let row = guided_review_row(Some(&guide), None, false).expect("a guide");
        assert_eq!(row.line.as_ref(), "Ready: 1 of 3 chapters read");
        assert_eq!(row.steps[0].state, StepState::Done);
        assert_eq!(row.steps[1].state, StepState::ToDo);

        guide.envelope.reviewed = vec![true, true, true];
        let row = guided_review_row(Some(&guide), None, false).expect("a guide");
        assert_eq!(row.line.as_ref(), "Done: 3 of 3 chapters read");
        assert!(row.steps.iter().all(|step| step.state == StepState::Done));
    }

    #[test]
    fn a_chapter_step_is_named_by_the_first_word_of_its_title() {
        assert_eq!(chapter_label(1, "The skill and its plugin link"), "1 Skill");
        assert_eq!(chapter_label(4, "Contract: text-files route"), "4 Contract");
        assert_eq!(chapter_label(7, "UI: the collection picker"), "7 UI");
        assert_eq!(chapter_label(2, ""), "2");
    }

    #[test]
    fn a_guide_that_is_being_written_runs_with_the_steps_of_the_skill() {
        let writing = progress(r#"{"step":0,"summary":"Reading the diff"}"#);
        let row = guided_review_row(None, Some(&writing), false).expect("a running guide");
        assert_eq!(row.kind, ThreadKind::GuidedReview);
        assert_eq!(row.state, ThreadState::Running);
        assert_eq!(row.line.as_ref(), "Reading the diff");
        assert_eq!(
            states(&row),
            vec![
                ("Guide", StepState::Running),
                ("Chapters", StepState::ToDo),
                ("Feedback", StepState::ToDo),
            ]
        );
        assert_eq!(guided_review_row(None, None, false), None);
    }

    #[test]
    fn a_new_guide_run_on_an_old_guide_runs_until_it_writes_the_guide() {
        let Some(guide) = fixture_guide("context-mcp-qa-skill") else {
            return;
        };
        let started = progress(r#"{"step":0}"#);
        let row = guided_review_row(Some(&guide), Some(&started), false).expect("a guide");
        assert_eq!(row.state, ThreadState::Running);
        // The skill waits for feedback on the guide it wrote: you read the chapters.
        let feedback = progress(r#"{"step":2}"#);
        let row = guided_review_row(Some(&guide), Some(&feedback), false).expect("a guide");
        assert_eq!(row.line.as_ref(), "Ready: 0 of 3 chapters read");
    }

    #[test]
    fn each_review_thread_of_pr_47233_gets_its_row_and_a_plain_thread_gets_none() {
        let Some(review) = fixture("pr-47233") else {
            return;
        };
        let threads = [
            (
                ReviewAction::AgentReview,
                "6f1c1f0e-0000-4000-8000-000000000001",
            ),
            (
                ReviewAction::GuidedReview,
                "6f1c1f0e-0000-4000-8000-000000000002",
            ),
            (
                ReviewAction::ManualTest,
                "6f1c1f0e-0000-4000-8000-000000000003",
            ),
        ];
        for (action, thread) in threads {
            review
                .set_action_thread(action, thread)
                .expect("save the action store");
        }
        let github = review.github();
        let rows = review_rows(&review.panel_state(&github));
        let lines: Vec<(TerminalId, ThreadKind, &str)> = rows
            .iter()
            .map(|(id, row)| (*id, row.kind, row.line.as_ref()))
            .collect();
        let id = |key: &str| TerminalId::from_key_string(key).expect("a terminal id");
        assert_eq!(
            lines,
            vec![
                (
                    id(threads[0].1),
                    ThreadKind::AgentReview,
                    "Done: 3 High findings"
                ),
                (
                    id(threads[2].1),
                    ThreadKind::AcceptanceTest,
                    "Done: 7 passed, 5 failed"
                ),
                (
                    id(threads[1].1),
                    ThreadKind::GuidedReview,
                    "Ready: 0 of 3 chapters read"
                ),
            ]
        );
        let plain = id("6f1c1f0e-0000-4000-8000-000000000004");
        assert!(rows.iter().all(|(thread, _)| *thread != plain));
    }

    #[test]
    fn a_review_that_waits_at_its_findings_asks_you_to_review_them() {
        let Some(review) = fixture("pr-47233") else {
            return;
        };
        let at_findings =
            progress(r#"{"steps":["Plan","Lenses","Verify","Findings"],"step":3,"waiting":true}"#);
        let row = agent_review_row(Some(&review.review_dir()), Some(&at_findings), true)
            .expect("a waiting review");
        assert_eq!(row.state, ThreadState::Waiting);
        assert_eq!(
            row.next_action.as_ref().map(|action| action.as_ref()),
            Some("Review 3 findings")
        );
    }

    #[test]
    fn a_finished_review_has_no_next_action() {
        let Some(review) = fixture("pr-47233") else {
            return;
        };
        let row = agent_review_row(Some(&review.review_dir()), None, false)
            .expect("the agent review of PR 47233");
        assert_eq!(row.next_action, None);
    }

    #[test]
    fn a_review_that_asks_a_question_has_no_next_action_but_its_thread() {
        let asking = progress(r#"{"step":0,"waiting":true,"summary":"Which base branch?"}"#);
        let row = agent_review_row(None, Some(&asking), true).expect("a waiting review");
        assert_eq!(row.next_action, None);
    }

    #[test]
    fn the_worktree_of_pr_47233_is_headed_by_its_number_and_title() {
        let Some(review) = fixture("pr-47233") else {
            return;
        };
        let github = review.github();
        let state = review.panel_state(&github);
        assert_eq!(
            worktree_pr(&state),
            Some(WorktreePr {
                number: 47233,
                title: "Add MCP exploratory QA skill and harness".into(),
            })
        );
        assert_eq!(worktree_pr(&PanelState::default()), None);
    }

    fn fact_texts(overview: &FindingsOverview) -> Vec<(&str, String)> {
        overview
            .facts
            .iter()
            .map(|fact| (fact.label, fact.value.clone()))
            .collect()
    }

    #[test]
    fn the_findings_tab_of_pr_47233_shows_the_summary_and_four_facts() {
        let Some(review) = fixture("pr-47233") else {
            return;
        };
        let github = review.github();
        let overview = findings_overview(&review.panel_state(&github)).expect("the agent review of PR 47233");
        assert!(
            overview
                .summary
                .as_deref()
                .is_some_and(|summary| summary.starts_with("The harness saves real setup work")),
            "{:?}",
            overview.summary
        );
        assert_eq!(
            fact_texts(&overview),
            vec![
                ("Blast radius", "high · the High finding br-01 only".to_string()),
                ("Requirements", "10 met · 4 partial".to_string()),
                ("Below the floor", "4 Medium · 1 Low".to_string()),
                ("For you", "guided review needed".to_string()),
            ]
        );
        assert_eq!(overview.facts[0].tone, FactTone::Level(4));
        assert_eq!(overview.facts[3].tone, FactTone::Accent);
        assert!(
            overview.facts[3]
                .detail
                .as_deref()
                .is_some_and(|detail| detail.ends_with("A guided review adds little here.")),
        );
    }

    #[test]
    fn the_findings_above_the_floor_are_high_or_critical_only() {
        let Some(review) = fixture("pr-47233") else {
            return;
        };
        let github = review.github();
        let overview = findings_overview(&review.panel_state(&github)).expect("the agent review of PR 47233");
        let findings: Vec<(&str, Option<&str>)> = overview
            .findings
            .iter()
            .map(|finding| (finding.id.as_str(), finding.severity.as_deref()))
            .collect();
        assert_eq!(
            findings,
            vec![("br-01", Some("High")), ("gr-01", Some("High")), ("gr-02", Some("High"))]
        );
    }

    #[test]
    fn a_review_with_no_ticket_and_no_high_finding_says_so() {
        let Some(review) = fixture("pr-47461") else {
            return;
        };
        let github = review.github();
        let overview = findings_overview(&review.panel_state(&github)).expect("the agent review of PR 47461");
        assert!(overview.findings.is_empty());
        let facts = fact_texts(&overview);
        assert_eq!(facts[0].0, "Blast radius");
        assert!(facts[0].1.starts_with("high · Removes the exported SKILL_SYNC_FLAG"), "{}", facts[0].1);
        assert_eq!(&facts[1..], &[
            ("Requirements", "No ticket".to_string()),
            ("Below the floor", "1 Medium · 1 Low".to_string()),
            ("For you", "guided review needed".to_string()),
        ]);
    }

    #[test]
    fn a_worktree_with_no_agent_review_has_no_findings_overview() {
        assert_eq!(findings_overview(&PanelState::default()), None);
    }

    #[test]
    fn each_review_thread_opens_its_own_result() {
        let Some(review) = fixture("pr-47233") else {
            return;
        };
        let threads = [
            (ReviewAction::AgentReview, "6f1c1f0e-0000-4000-8000-000000000001"),
            (ReviewAction::ManualTest, "6f1c1f0e-0000-4000-8000-000000000002"),
            (ReviewAction::GuidedReview, "6f1c1f0e-0000-4000-8000-000000000003"),
        ];
        for (action, thread) in threads {
            review
                .set_action_thread(action, thread)
                .expect("save the action store");
        }
        let github = review.github();
        let state = review.panel_state(&github);
        assert_eq!(
            result_target(&state, threads[0].1),
            Some(crate::OpenReview::Findings)
        );
        assert_eq!(
            result_target(&state, threads[1].1),
            Some(crate::OpenReview::AcceptanceTest)
        );
        assert_eq!(
            result_target(&state, threads[2].1),
            Some(crate::OpenReview::Guide)
        );
        assert_eq!(
            result_target(&state, "6f1c1f0e-0000-4000-8000-000000000004"),
            None
        );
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

    fn without_reviews(target: &str) -> Option<FixtureReview> {
        Some(fixture(target)?.without_reviews().expect("remove the reviews"))
    }

    #[test]
    fn the_dock_of_a_pr_with_no_review_shows_start_review() {
        let Some(review) = without_reviews("pr-47233") else {
            return;
        };
        let github = review.github();
        assert!(shows_start_review(&review.panel_state(&github)));
    }

    #[test]
    fn the_dock_of_a_reviewed_pr_or_of_no_pr_has_no_start_review() {
        let Some(review) = fixture("pr-47233") else {
            return;
        };
        let github = review.github();
        assert!(!shows_start_review(&review.panel_state(&github)));
        assert!(!shows_start_review(&PanelState::default()));
    }

    #[test]
    fn a_started_review_hides_start_review_and_shows_its_three_rows_running() {
        let Some(review) = without_reviews("pr-47233") else {
            return;
        };
        let threads = [
            (ReviewAction::AgentReview, "6f1c1f0e-0000-4000-8000-000000000001"),
            (ReviewAction::ManualTest, "6f1c1f0e-0000-4000-8000-000000000002"),
            (ReviewAction::GuidedReview, "6f1c1f0e-0000-4000-8000-000000000003"),
        ];
        for (action, thread) in threads {
            review
                .set_action_thread(action, thread)
                .expect("save the action store");
        }
        let github = review.github();
        let state = review.panel_state(&github);
        assert!(!shows_start_review(&state));
        let rows: Vec<_> = review_rows(&state)
            .into_iter()
            .map(|(_, row)| (row.kind, row.state, row.line.to_string()))
            .collect();
        assert_eq!(
            rows,
            vec![
                (ThreadKind::AgentReview, ThreadState::Running, "Running: Plan".to_string()),
                (ThreadKind::AcceptanceTest, ThreadState::Running, "Running: Charter".to_string()),
                (ThreadKind::GuidedReview, ThreadState::Running, "Running: Guide".to_string()),
            ]
        );
    }

    #[test]
    fn the_dock_header_of_pr_47233_shows_the_pr_its_author_and_base() {
        let Some(review) = fixture("pr-47233") else {
            return;
        };
        let github = review.github();
        let state = review.panel_state(&github);
        assert_eq!(
            dock_header(&state),
            Some(DockHeader {
                title: "#47233 Add MCP exploratory QA skill and harness".into(),
                byline: "scdekov · base origin/master".into(),
                pr_url: "https://github.com/n8n-io/n8n/pull/47233".into(),
                linear_url: None,
            })
        );
        assert_eq!(dock_header(&PanelState::default()), None);
    }

    #[test]
    fn the_linear_button_of_the_dock_opens_a_ticket_named_in_the_pr_body() {
        let Some(review) = fixture("pr-47233") else {
            return;
        };
        let mut pull_request = review.pull_request.clone();
        pull_request.body = "## Summary\n\nAdds the harness.\n\nFixes CONTEXT-431\n".into();
        let github = crate::test_support::FakeGitHub::new(Some(pull_request), String::new());
        let state = review.panel_state(&github);
        assert_eq!(
            dock_header(&state)
                .and_then(|header| header.linear_url)
                .as_deref(),
            Some("https://linear.app/n8n/issue/CONTEXT-431")
        );
    }

    #[test]
    fn the_linear_button_of_the_dock_opens_a_ticket_named_in_the_pr_title() {
        let Some(review) = fixture("pr-47233") else {
            return;
        };
        let mut pull_request = review.pull_request.clone();
        pull_request.title = "chore: Add MCP exploratory QA skill (CONTEXT-412)".into();
        let github = crate::test_support::FakeGitHub::new(Some(pull_request), String::new());
        let state = review.panel_state(&github);
        assert_eq!(
            dock_header(&state)
                .and_then(|header| header.linear_url)
                .as_deref(),
            Some("https://linear.app/n8n/issue/CONTEXT-412")
        );
    }
}

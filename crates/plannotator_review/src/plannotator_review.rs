//! Plannotator review inside Zed (personal fork).
//!
//! "Send review" in a diff view posts the inline review comments to the
//! Plannotator review session of this worktree. The agent that started the
//! session (Claude Code in the terminal) receives them as review feedback.
//! The Review panel shows the saved guide of the branch with its chapters.

mod actions;
mod case_view;
mod chapter_state;
mod chapter_view;
mod client;
mod controls;
mod draft_view;
mod feedback;
mod finding_tab;
mod findings;
pub mod github;
mod guide;
mod guide_chapter;
mod guide_diff;
mod guide_view;
mod input;
mod manual_test_view;
mod note_thread;
mod panel;
mod panel_state;
pub mod paths;
mod resume;
mod review_round;
mod review_send;
mod review_state;
mod review_tab_empty;
mod rich_text;
mod session;
mod spec_doc;
mod spec_store;
mod spec_view;
mod start;
#[cfg(any(test, feature = "test-support"))]
pub mod test_support;
mod tools;

use anyhow::Result;
use editor::{Editor, ExportedReviewComment, actions::SendReviewToAgent};
use git_ui::{branch_diff::BranchDiff, project_diff::ProjectDiff};
use gpui::{App, AppContext as _, Context, Entity, Window};
use http_client::{HttpClient, Method};
use notifications::status_toast::StatusToast;
use std::{
    path::PathBuf,
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};
use util::ResultExt as _;
use workspace::Workspace;

pub use actions::ReviewAction;
pub use panel::ReviewPanel;
pub use start::start_claude;

/// What Up next opens in the Review panel of a worktree.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpenReview {
    Panel,
    Findings,
    /// The Acceptance test tab with the results of the run.
    AcceptanceTest,
    /// The Guide tab of the guided review: its visual and its chapters.
    Guide,
    /// A chapter tab of the guided review, by its index.
    GuideChapter(usize),
    Draft,
    RunAgentReview,
    RunManualTest,
    /// A new review: the agent review, the acceptance test and the guided
    /// review start together.
    RunAll,
}

impl OpenReview {
    /// The view that a review chip of Up next names.
    pub fn for_chip(chip: Option<&str>) -> Self {
        match chip {
            Some(chip) if chip.starts_with("Agent review · ") && chip != "Agent review · running" => Self::Findings,
            Some(chip) if chip.starts_with("Draft") || chip == "Pending on GitHub" => Self::Draft,
            _ => Self::Panel,
        }
    }

    /// The targets that start review threads of their own.
    pub fn starts_threads(self) -> bool {
        matches!(self, Self::RunAgentReview | Self::RunManualTest | Self::RunAll)
    }
}

/// Focuses the Review panel of the workspace, then opens `target` there.
/// Returns false when the workspace has no Review panel yet: a new workspace
/// loads its panels after it opens.
pub fn open_review(workspace: &mut Workspace, target: OpenReview, window: &mut Window, cx: &mut Context<Workspace>) -> bool {
    let Some(panel) = workspace.panel::<panel::ReviewPanel>(cx) else {
        return false;
    };
    workspace.focus_panel::<panel::ReviewPanel>(window, cx);
    // The target starts threads and opens tabs, which update the workspace:
    // inside this update of it, that would panic.
    window.defer(cx, move |window, cx| {
        panel.update(cx, |panel, cx| panel.request_open(target, window, cx));
    });
    true
}

/// What Up next shows about your review of a PR: see
/// `review_round::up_next_chip`. `root` is the worktree of the review, if any.
pub fn up_next_chip(pr: u64, root: Option<&std::path::Path>) -> Option<String> {
    let rounds = review_send::load_rounds(&review_send::review_dir(pr));
    let agent = root.and_then(|root| {
        actions::load_progress(&paths::actions_dir(), root).remove(&actions::ReviewAction::AgentReview)
    });
    let findings = root
        .and_then(|root| findings::agent_review_dir(&paths::reviews_dir(), pr, root))
        .and_then(|dir| findings_count(&dir));
    review_round::up_next_chip(&rounds, agent.as_ref(), findings)
}

/// The findings at or above the floor in a review folder: `findings-merged.json`
/// of a finished review, or the annotations of an older gate 2.
fn findings_count(dir: &std::path::Path) -> Option<usize> {
    if let Ok(text) = std::fs::read_to_string(dir.join("findings-merged.json")) {
        return match findings::saved_findings(&text) {
            Ok(saved) => Some(review_state::above_the_floor(&saved).len()),
            Err(error) => {
                log::warn!("plannotator: cannot read findings-merged.json: {error:#}");
                None
            }
        };
    }
    std::fs::read_to_string(dir.join("gate2-annotations.json"))
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .and_then(|value| value["annotations"].as_array().map(Vec::len))
}

/// The worktree name of a review folder whose `pr.json` names the PR: agent-review
/// names the folder of an existing worktree after the worktree.
pub fn review_folder_of(worktree: &str, pr: u64) -> bool {
    let dir = paths::reviews_dir().join(worktree);
    std::fs::read_to_string(dir.join("pr.json"))
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .and_then(|value| value["number"].as_u64())
        == Some(pr)
}

pub fn init(cx: &mut App) {
    resume::init(cx);
    chapter_view::bind_finding_keys(cx);
    cx.observe_new(|workspace: &mut Workspace, window, cx| {
        start::init(workspace);
        workspace
            .register_action(send_review)
            .register_action(run_next_action)
            .register_action(|workspace, _: &panel::ToggleFocus, window, cx| {
                workspace.toggle_panel_focus::<panel::ReviewPanel>(window, cx);
            });
        let Some(window) = window else {
            return;
        };
        resume::start_recording(window, cx);
        let review_panel = cx.new(|cx| panel::ReviewPanel::new(workspace, window, cx));
        workspace.add_panel(review_panel, window, cx);
    })
    .detach();
}

/// The next action of a review row of the threads sidebar, such as "Review
/// 3 findings". It opens the result of the review in the editor pane and
/// leaves the right dock as it is.
fn run_next_action(
    workspace: &mut Workspace,
    action: &thread_board::RunNextAction,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let Some(panel) = workspace.panel::<panel::ReviewPanel>(cx) else {
        return;
    };
    let terminal_id = action.terminal_id.clone();
    // Opening a tab updates the workspace, which this action updates now.
    window.defer(cx, move |window, cx| {
        panel.update(cx, |panel, cx| panel.open_result(&terminal_id, window, cx));
    });
}

fn send_review(
    workspace: &mut Workspace,
    _: &SendReviewToAgent,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let Some(editor) = active_diff_editor(workspace, cx) else {
        return;
    };
    let roots = worktree_roots(workspace, cx);

    // Look up the session before taking the comments, so nothing is lost
    // when no session is running.
    // The session picked in the Review panel, else the newest one.
    let session = workspace
        .panel::<panel::ReviewPanel>(cx)
        .and_then(|panel| panel.read(cx).session().cloned())
        .or_else(|| session::find_review_sessions(&paths::sessions_dir(), &roots).into_iter().next());
    let Some(session) = session else {
        show_toast(
            workspace,
            "No Plannotator review for this worktree. Ask Claude to start one.",
            cx,
        );
        return;
    };

    let mut comments = editor.update(cx, |editor, cx| editor.take_review_comments_for_export(cx));
    if let Some(chapter) = workspace
        .active_item(cx)
        .and_then(|item| item.downcast::<chapter_view::ChapterDiffView>())
    {
        comments.extend(chapter.update(cx, |chapter, cx| chapter.take_replies_for_export(cx)));
    }
    if comments.is_empty() {
        return;
    }
    let worktree = roots
        .first()
        .map(|root| root.display().to_string())
        .unwrap_or_default();
    let http: Arc<dyn HttpClient> = workspace.client().http_client();
    let count = comments.len();

    cx.spawn_in(window, async move |workspace, cx| {
        let result = post_feedback(http, &session.url, &comments, &worktree).await;
        let message = match &result {
            Ok(()) => format!("Sent {count} review comments to Plannotator"),
            Err(error) => {
                log::error!("plannotator: send failed: {error:#}");
                match save_unsent(&comments, &worktree) {
                    Ok(path) => format!("Send failed. Comments saved to {}", path.display()),
                    Err(_) => format!("Send failed: {error}"),
                }
            }
        };
        workspace
            .update(cx, |workspace, cx| show_toast(workspace, message, cx))
            .log_err();
    })
    .detach();
}

/// The editor of the active branch diff or project diff tab.
fn active_diff_editor(workspace: &Workspace, cx: &App) -> Option<Entity<Editor>> {
    let item = workspace.active_item(cx)?;
    let splittable = if let Some(diff) = item.downcast::<BranchDiff>() {
        diff.read(cx).editor(cx)
    } else if let Some(diff) = item.downcast::<ProjectDiff>() {
        diff.read(cx).editor(cx)
    } else if let Some(chapter) = item.downcast::<chapter_view::ChapterDiffView>() {
        return Some(chapter.read(cx).rhs_editor(cx));
    } else {
        return None;
    };
    Some(splittable.read(cx).rhs_editor().clone())
}

async fn post_feedback(
    http: Arc<dyn HttpClient>,
    session_url: &str,
    comments: &[ExportedReviewComment],
    worktree: &str,
) -> Result<()> {
    let body = feedback::build_request(comments, worktree, now_ms());
    client::send_json(&http, Method::POST, &format!("{session_url}/api/feedback"), &body).await
}

/// Keeps the comments as markdown when the send fails.
fn save_unsent(comments: &[ExportedReviewComment], worktree: &str) -> Result<PathBuf> {
    let dir = paths::unsent_dir();
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(format!("{}.md", now_ms()));
    let body = feedback::build_request(comments, worktree, now_ms());
    std::fs::write(&path, body.feedback)?;
    Ok(path)
}

/// Closes `items` in every pane, without a save prompt.
pub(crate) fn close_items<T: workspace::Item>(
    workspace: &mut Workspace,
    items: Vec<Entity<T>>,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    for item in items {
        for pane in workspace.panes().to_vec() {
            pane.update(cx, |pane, cx| {
                if pane.index_for_item(&item).is_some() {
                    pane.close_item_by_id(item.entity_id(), workspace::SaveIntent::Skip, window, cx)
                        .detach();
                }
            });
        }
    }
}

/// The root folders of the worktrees open in this window.
pub(crate) fn worktree_roots(workspace: &Workspace, cx: &App) -> Vec<PathBuf> {
    workspace
        .project()
        .read(cx)
        .visible_worktrees(cx)
        .map(|worktree| worktree.read(cx).abs_path().to_path_buf())
        .collect()
}

pub(crate) fn show_toast(workspace: &mut Workspace, message: impl Into<String>, cx: &mut Context<Workspace>) {
    let toast = StatusToast::new(message.into(), cx, |this, _| this);
    workspace.toggle_status_toast(toast, cx);
}

pub(crate) fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_finished_review_counts_its_findings_at_or_above_the_floor() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(findings_count(dir.path()), None);
        std::fs::write(
            dir.path().join("findings-merged.json"),
            r#"[{"id":"f1","severity":"High","file":"a.ts","line":3,"comment":"One"},
                {"id":"f2","severity":"Critical","comment":"Two"},
                {"id":"f3","severity":"Medium","comment":"Three"}]"#,
        )
        .unwrap();
        assert_eq!(findings_count(dir.path()), Some(2));
    }
}

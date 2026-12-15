//! The Review dock panel: the PR of the current branch and your review draft.
//! The review threads and their result tabs open from the threads sidebar.

use crate::{
    actions::{self, ReviewAction},
    findings_view::{FindingsEvent, FindingsView},
    guide_chapter::GuideChapterView,
    guide_view::GuideView,
    review_tab_empty::ReviewTabEmpty,
    findings::{self, AnnotationsResponse},
    manual_test_view::{ManualTestEvent, ManualTestView, PrComment},
    guide,
    panel_state::{PanelState, announce_roots, load_state},
    session::Session,
    spec_view::SpecReviewView,
    start,
};
use editor::EditorEvent;
use gpui::{
    Action, App, Context, ElementId, Entity, EntityId, EventEmitter, FocusHandle, Focusable, FontWeight, Pixels,
    Render, Subscription, Task, WeakEntity, Window, actions, px,
};
use http_client::{HttpClient, Method};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};
use ui::{ContextMenu, PopoverMenu, PopoverMenuHandle, TintColor, Tooltip, prelude::*};
use util::ResultExt as _;
use workspace::{
    Workspace,
    dock::{DockPosition, Panel, PanelEvent},
};

actions!(
    plannotator_review,
    [
        /// Opens or focuses the Plannotator review panel.
        ToggleFocus
    ]
);

mod case_tab;
mod draft;
mod draft_sections;
mod header;

const POLL_INTERVAL: Duration = Duration::from_secs(2);

/// Something that a Claude thread waits on you for.
#[derive(Clone)]
struct Gate {
    /// Stays the same while the gate waits, so each gate notifies once.
    key: String,
    /// The terminal thread that waits.
    owner: Option<agent_ui::TerminalId>,
    message: String,
    kind: GateKind,
}

#[derive(Clone)]
enum GateKind {
    Spec(Session),
    Findings(Session),
    Results,
    Question,
}

impl GateKind {
    /// The words after "Waits on you" in the threads sidebar.
    fn short_label(&self) -> SharedString {
        match self {
            GateKind::Spec(session) if session.mode == "plan" => "Plan".into(),
            GateKind::Spec(_) => "Spec".into(),
            GateKind::Findings(_) => "Findings".into(),
            GateKind::Results => "Test results".into(),
            GateKind::Question => "Question".into(),
        }
    }
}

pub struct ReviewPanel {
    workspace: WeakEntity<Workspace>,
    http: Arc<dyn HttpClient>,
    github: Arc<dyn crate::github::GitHub>,
    focus_handle: FocusHandle,
    position: DockPosition,
    state: PanelState,
    /// The chapter whose tab was opened last.
    selected: Option<usize>,
    /// Chapters that show their overview and files.
    expanded: HashSet<usize>,

    /// The review session picked in the panel, by pid. Without a pick, or
    /// after it ends, the newest session gets the feedback.
    chosen_session: Option<i32>,
    /// What Up next asked to open, until the state of the worktree loads.
    pending_open: Option<crate::OpenReview>,
    /// The Claude terminal picked in the panel, for a worktree without a
    /// review session.
    chosen_thread: Option<EntityId>,
    /// The gates that already notified or opened.
    known_gates: HashSet<String>,
    /// The specs that wait on you, by the thread that asked, so a click on
    /// that thread opens its spec.
    spec_gates: Vec<(agent_ui::TerminalId, Session)>,
    handled_first_gates: bool,
    /// Post to PR of the open Acceptance test results tab.
    _results_subscription: Option<Subscription>,
    /// The findings of the agent review's gate 2 session.
    agent_files: Option<AgentFiles>,
    /// Loads `agent_files` for the session with this pid.
    _agent_files_load: Option<(i32, Task<()>)>,
    /// The review draft and its composer.
    draft: draft::DraftUi,
    _poll: Task<()>,
    _open_result_requests: Subscription,
    _forget_rows_on_release: Subscription,
    /// The PR last saved in the worktree's `meta.json`, by checkout folder.
    saved_pr: Option<(PathBuf, n8n_worktree_manager::model::SavedPr)>,
}

/// How many findings above the floor the gate 2 session `pid` holds.
struct AgentFiles {
    pid: i32,
    count: usize,
    loaded_at: Instant,
}

/// `agent-review` posts the findings a few seconds after its session starts,
/// so the panel reads them again while gate 2 waits.
const AGENT_FILES_RELOAD: Duration = Duration::from_secs(10);

impl ReviewPanel {
    pub fn new(workspace: &Workspace, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let workspace_handle = workspace.weak_handle();
        let http: Arc<dyn HttpClient> = workspace.client().http_client();
        let github = crate::github::github(cx);
        let poll = cx.spawn_in(window, {
            let github = github.clone();
            async move |this, cx| {
            let mut first_load = true;
            let Ok(window_key) = this.update(cx, |_, cx| format!("{}-{}", std::process::id(), cx.entity_id()))
            else {
                return;
            };
            loop {
                let Ok((roots, previous)) = this.update(cx, |this, cx| {
                    (this.worktree_roots(cx), this.state.clone())
                }) else {
                    return;
                };
                let state = cx
                    .background_executor()
                    .spawn({
                        let window_key = window_key.clone();
                        let github = github.clone();
                        async move {
                            announce_roots(&window_key, &roots);
                            load_state(github.as_ref(), roots, previous)
                        }
                    })
                    .await;
                let Ok((reveal, workspace)) = this.update(cx, |this, cx| {
                    // A new guide or a new session means Claude just started a review.
                    let guide_id = |state: &PanelState| state.guide.as_ref().map(|guide| guide.id.clone());
                    let session_pid = |state: &PanelState| state.sessions.first().map(|session| session.pid);
                    // A new spec review opens only its tab: the panel adds nothing to it.
                    let reveal = !first_load
                        && ((guide_id(&state).is_some() && guide_id(&state) != guide_id(&this.state))
                            || (session_pid(&state).is_some() && session_pid(&state) != session_pid(&this.state)));
                    this.state = state;
                    // Also follows Claude's working state, which lives in a terminal title.
                    cx.notify();
                    (reveal, this.workspace.clone())
                }) else {
                    return;
                };
                first_load = false;
                if reveal {
                    // Opens the dock without taking focus from the Claude terminal.
                    workspace
                        .update_in(cx, |workspace, window, cx| {
                            workspace.reveal_panel::<ReviewPanel>(window, cx)
                        })
                        .log_err();
                }
                this.update(cx, |this, cx| this.report_review_rows(cx)).log_err();
                this.update(cx, |this, cx| this.refresh_results_tab(cx)).log_err();
                this.update(cx, |this, cx| this.refresh_guide_tab(cx)).log_err();
                this.update(cx, |this, cx| this.load_agent_files(cx)).log_err();
                this.update_in(cx, |this, window, cx| this.handle_new_gates(window, cx)).log_err();
                this.update_in(cx, |this, window, cx| {
                    this.recover_sending(cx);
                    this.watch_draft_tabs(window, cx);
                    this.push_draft_keys(cx);
                    this.apply_pending_open(window, cx);
                    this.refresh_empty_tabs(window, cx);
                })
                .log_err();
                cx.background_executor().timer(POLL_INTERVAL).await;
            }
        }});
        let review_rows = thread_board::ReviewRows::global(cx);
        let open_result_requests = cx.subscribe_in(
            &review_rows,
            window,
            |this, _, request: &thread_board::OpenReviewResult, window, cx| {
                if request.workspace == this.workspace {
                    this.open_result(&request.terminal_id.to_key_string(), window, cx);
                }
            },
        );
        let source = cx.entity_id();
        let forget_rows_on_release = cx.on_release(move |_, cx| {
            thread_board::forget_source(source, cx);
            thread_board::set_gates(source, Vec::new(), cx);
        });
        Self {
            workspace: workspace_handle,
            http,
            github,
            focus_handle: cx.focus_handle(),
            position: DockPosition::Right,
            state: PanelState::default(),
            selected: None,
            expanded: HashSet::default(),
            chosen_session: None,
            chosen_thread: None,
            known_gates: HashSet::default(),
            spec_gates: Vec::new(),
            handled_first_gates: false,
            _results_subscription: None,
            agent_files: None,
            _agent_files_load: None,
            draft: Default::default(),
            pending_open: None,
            _poll: poll,
            _open_result_requests: open_result_requests,
            _forget_rows_on_release: forget_rows_on_release,
            saved_pr: None,
        }
    }

    #[cfg(test)]
    pub(crate) fn state(&self) -> &PanelState {
        &self.state
    }

    fn worktree_roots(&self, cx: &App) -> Vec<PathBuf> {
        self.workspace
            .upgrade()
            .map(|workspace| crate::worktree_roots(workspace.read(cx), cx))
            .unwrap_or_default()
    }

    fn toggle_reviewed(&mut self, chapter: usize, cx: &mut Context<Self>) {
        let Some(guide) = self.state.guide.as_mut() else {
            return;
        };
        let mut reviewed = guide.reviewed_flags();
        let Some(flag) = reviewed.get_mut(chapter) else {
            return;
        };
        *flag = !*flag;
        guide.envelope.reviewed = reviewed.clone();
        cx.notify();
        let path = guide.path.clone();
        let id = guide.id.clone();
        let session_url = self.session().map(|session| session.url.clone());
        let http = self.http.clone();
        cx.background_spawn(async move {
            // A live session owns the guide store, so it writes the file itself.
            match session_url {
                Some(url) => {
                    let body = serde_json::json!({ "reviewed": reviewed });
                    crate::client::send_json(&http, Method::PUT, &format!("{url}/api/guide/saved:{id}/reviewed"), &body)
                        .await
                }
                None => guide::write_reviewed(&path, &reviewed),
            }
        })
        .detach_and_log_err(cx);
        // The sidebar ticks the chapter step at once, before the next poll.
        let progress = self.state.progress.get(&ReviewAction::GuidedReview);
        let waits = progress.is_some_and(|progress| progress.waits(None));
        if let Some(row) = crate::review_state::guided_review_row(self.state.guide.as_ref(), progress, waits) {
            let row = crate::review_state::with_mark(&self.state.actions, ReviewAction::GuidedReview, row);
            self.state.review_rows.insert(ReviewAction::GuidedReview, row);
        }
        self.report_review_rows(cx);
        self.refresh_guide_tab(cx);
    }

    /// Opens chapter `chapter` (from 0) in the chapter tab, or switches the
    /// open chapter tab to it. The Guide tab stays open beside it.
    fn show_chapter(&mut self, chapter: usize, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(workspace), Some(tab)) =
            (self.workspace.upgrade(), crate::chapter_state::chapter_tab(&self.state, chapter))
        else {
            return;
        };
        self.selected = Some(chapter);
        self.expanded.insert(chapter);
        let existing = workspace.read(cx).items_of_type::<GuideChapterView>(cx).next();
        if let Some(view) = existing {
            view.update(cx, |view, cx| view.set_tab(tab, cx));
            workspace.update(cx, |workspace, cx| workspace.activate_item(&view, true, true, window, cx));
            return;
        }
        let pr = self.state.pr.as_ref().map(|pr| pr.number);
        let panel = cx.weak_entity();
        workspace.update(cx, |workspace, cx| {
            let view = cx.new(|cx| GuideChapterView::new(tab, pr, panel, window, cx));
            workspace.active_pane().update(cx, |pane, cx| {
                pane.add_item(Box::new(view), true, true, None, window, cx);
            });
        });
    }

    /// The main button of a chapter tab: marks the chapter read, then opens
    /// the next chapter or the Guide tab.
    pub(crate) fn finish_chapter(
        &mut self,
        chapter: usize,
        next: crate::chapter_state::ChapterNext,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.state.guide.as_ref().is_some_and(|guide| !guide.is_reviewed(chapter)) {
            self.toggle_reviewed(chapter, cx);
        }
        match next {
            crate::chapter_state::ChapterNext::Chapter(next) => self.show_chapter(next, window, cx),
            crate::chapter_state::ChapterNext::Guide => self.open_guide(window, cx),
        }
    }

    /// Your note on a chapter: a general comment of yours in the review draft.
    pub(crate) fn add_chapter_note(&mut self, chapter: usize, text: String, cx: &mut Context<Self>) {
        let Some(section) = self
            .state
            .guide
            .as_ref()
            .and_then(|guide| guide.envelope.guide.sections.get(chapter))
        else {
            return;
        };
        let title = crate::chapter_state::note_title(chapter, &section.title);
        self.edit_draft(cx, |round| {
            let item = crate::review_round::new_comment(round, None);
            let key = item.key.clone();
            round.items.push(item);
            round.set_comment_text(&key, title, text);
        });
    }

    /// Shows the diff of file `file` of the open chapter tab, as its
    /// "Open the diff" button does.
    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn open_chapter_diff(&mut self, chapter: usize, file: usize, cx: &mut Context<Self>) {
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };
        let Some(path) = crate::chapter_state::chapter_tab(&self.state, chapter)
            .and_then(|tab| tab.files.get(file).map(|file| file.path.clone()))
        else {
            return;
        };
        let diff_file = self.chapter_diff_file(&path);
        let views: Vec<Entity<GuideChapterView>> = workspace.read(cx).items_of_type::<GuideChapterView>(cx).collect();
        for view in views {
            view.update(cx, |view, cx| view.open_diff(path.clone(), diff_file.clone(), cx));
        }
    }

    /// The new side of `path` for the diff of a chapter.
    pub(crate) fn chapter_diff_file(&self, path: &str) -> Option<crate::guide_diff::DiffFile> {
        let dir = self.state.review_dir.as_deref()?;
        crate::guide_diff::load_diff_file(dir, self.state.roots.first().map(PathBuf::as_path), path)
    }

    pub(crate) fn chapter_diff(
        &self,
        chapter: usize,
        path: &str,
        file: &crate::guide_diff::DiffFile,
        show: crate::chapter_state::DiffShow,
        opened: &[std::ops::RangeInclusive<u32>],
    ) -> Option<crate::chapter_state::ChapterDiff> {
        crate::chapter_state::chapter_diff(&self.state, chapter, path, file, show, opened)
    }

    /// Opens the spec review tab of `spec`, or activates it if it is open.
    /// Claude starting a spec review opens it without focus.
    fn open_spec(&mut self, spec: Session, focus: bool, window: &mut Window, cx: &mut Context<Self>) {
        let http = self.http.clone();
        self
            .workspace
            .update(cx, |workspace, cx| {
                let existing = workspace
                    .items_of_type::<SpecReviewView>(cx)
                    .find(|view| view.read(cx).session_pid() == spec.pid);
                if let Some(view) = existing {
                    workspace.activate_item(&view, true, focus, window, cx);
                    return;
                }
                // Only the latest round of a file stays open. Drafts are on disk.
                let earlier_rounds: Vec<_> = workspace
                    .items_of_type::<SpecReviewView>(cx)
                    .filter(|view| view.read(cx).target() == spec.target.as_deref())
                    .collect();
                // An earlier round that still waits would keep its Claude
                // waiting. Dismiss it, as closing it in Plannotator does.
                for earlier in &earlier_rounds {
                    let earlier = earlier.read(cx);
                    if earlier.session_pid() != spec.pid {
                        let url = format!("{}/api/exit", earlier.session_url());
                        let http = http.clone();
                        cx.background_spawn(async move {
                            crate::client::send_json(&http, Method::POST, &url, &serde_json::json!({})).await
                        })
                        .detach();
                    }
                }
                let view = cx.new(|cx| SpecReviewView::new(spec.clone(), http, window, cx));
                workspace.active_pane().update(cx, |pane, cx| {
                    pane.add_item(Box::new(view.clone()), true, focus, None, window, cx);
                });
                crate::close_items(workspace, earlier_rounds, window, cx);
            })
            .log_err();
    }

    /// The review session that gets Send feedback and Approve.
    pub(crate) fn session(&self) -> Option<&Session> {
        let sessions = &self.state.sessions;
        self.chosen_session
            .and_then(|pid| sessions.iter().find(|session| session.pid == pid))
            .or(sessions.first())
    }

    pub(crate) fn chosen_thread(&self) -> Option<EntityId> {
        self.chosen_thread
    }

    fn claude_terminals(&self, cx: &App) -> Vec<start::ClaudeTerminal> {
        self.workspace
            .upgrade()
            .map(|workspace| start::claude_terminals(workspace.read(cx), false, cx))
            .unwrap_or_default()
    }

    /// Shows the Claude thread in the Agent panel.
    fn open_thread(&self, target: &start::ClaudeTerminal, window: &mut Window, cx: &mut Context<Self>) {
        let target = target.clone();
        self.workspace
            .update(cx, |workspace, cx| start::open_terminal(workspace, &target, window, cx))
            .log_err();
    }

    /// A small, muted row with the name of the Claude thread behind a session.
    fn render_thread_label(
        id: impl Into<ElementId>,
        owner: Option<&start::ClaudeTerminal>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(owner) = owner.cloned() else {
            return Label::new("Thread not open in this window")
                .size(LabelSize::Small)
                .color(Color::Muted)
                .into_any_element();
        };
        let hover = cx.theme().colors().ghost_element_hover;
        h_flex()
            .id(id.into())
            .gap_1()
            .min_w_0()
            .px_0p5()
            .rounded_sm()
            .cursor_pointer()
            .hover(move |style| style.bg(hover))
            .tooltip(Tooltip::text("Open this Claude thread"))
            .child(Icon::new(IconName::Terminal).size(IconSize::XSmall).color(Color::Muted))
            .child(Label::new(owner.title.clone()).size(LabelSize::Small).color(Color::Muted).truncate())
            .when(owner.busy, |row| {
                row.child(Label::new("working").size(LabelSize::Small).color(Color::Accent))
            })
            .on_click(cx.listener(move |this, _, window, cx| this.open_thread(&owner, window, cx)))
            .into_any_element()
    }

    /// "Mark done" and "Reopen" in a review tab. The mark ends the review
    /// in the sidebar at once. A reopened review shows what its skill
    /// reports at the next poll.
    pub(crate) fn set_marked_done(&mut self, action: ReviewAction, done: bool, cx: &mut Context<Self>) {
        let Some(root) = self.state.roots.first().cloned() else {
            return;
        };
        let key = action.key().to_string();
        if done {
            self.state.actions.marked_done.insert(key);
        } else {
            self.state.actions.marked_done.remove(&key);
        }
        actions::save_store(&crate::paths::actions_dir(), &root, &self.state.actions).log_err();
        if done && let Some(row) = self.state.review_rows.remove(&action) {
            self.state.review_rows.insert(action, row.marked_done());
        }
        self.report_review_rows(cx);
        self.refresh_findings_tabs(cx);
        self.refresh_guide_tab(cx);
        cx.notify();
    }

    /// Tells the threads sidebar the row of each review thread and the PR of the worktree.
    fn report_review_rows(&mut self, cx: &mut Context<Self>) {
        self.save_worktree_pr(cx);
        thread_board::set_review_rows(cx.entity_id(), crate::review_state::review_rows(&self.state), cx);
        thread_board::set_review_titles(cx.entity_id(), crate::review_state::review_thread_titles(&self.state), cx);
        thread_board::set_worktree_pr(
            cx.entity_id(),
            self.state.roots.clone(),
            crate::review_state::worktree_pr(&self.state),
            cx,
        );
    }

    /// Saves the PR in the worktree's `meta.json`, so the sidebar shows its
    /// title at the next start before this panel loads.
    fn save_worktree_pr(&mut self, cx: &mut Context<Self>) {
        let (Some(root), Some(pr)) = (self.state.roots.first(), self.state.pr.as_ref()) else {
            return;
        };
        let saved = (
            root.clone(),
            n8n_worktree_manager::model::SavedPr {
                number: pr.number,
                title: pr.title.clone(),
            },
        );
        if self.saved_pr.as_ref() == Some(&saved) {
            return;
        }
        self.saved_pr = Some(saved.clone());
        cx.background_spawn(async move {
            let (root, pr) = saved;
            n8n_worktree_manager::reviews::save_worktree_pr(&root, &pr)
        })
        .detach_and_log_err(cx);
    }

    fn action_terminal(
        &self,
        action: ReviewAction,
        terminals: &[start::ClaudeTerminal],
    ) -> Option<start::ClaudeTerminal> {
        let id = self.state.actions.thread(action)?;
        terminals
            .iter()
            .find(|terminal| terminal.thread_id.is_some_and(|thread| thread.to_key_string() == id))
            .cloned()
    }

    /// Claude asked in the thread of the action and still waits. The manual
    /// test thread does not see a round that takes its cases to GitHub or
    /// to the fix thread, so that send counts as your answer.
    fn waits_in_thread(&self, action: ReviewAction) -> bool {
        let answered_at = match action {
            ReviewAction::ManualTest => crate::review_round::manual_cases_sent_at(&self.state.rounds),
            _ => None,
        };
        self.state.progress.get(&action).is_some_and(|progress| progress.waits(answered_at))
    }

    /// Start review, from the Work tab and from the dock: the agent review,
    /// the acceptance test and the guided review, each in its own thread.
    fn start_review(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // The agent review starts last, so its thread is the one in front.
        for action in [ReviewAction::ManualTest, ReviewAction::GuidedReview] {
            self.start_action_with_focus(action, false, window, cx);
        }
        self.start_action(ReviewAction::AgentReview, window, cx);
    }

    /// Starts the action in a new Claude thread with the action's name.
    fn start_action(&mut self, action: ReviewAction, window: &mut Window, cx: &mut Context<Self>) {
        self.start_action_with_focus(action, true, window, cx);
    }

    fn start_action_with_focus(&mut self, action: ReviewAction, focus: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.state.roots.first().cloned() else {
            return;
        };
        let dir = crate::paths::actions_dir();
        let progress_file = actions::progress_path(&dir, &root, action);
        // A new run is not done, even when you marked the last one done.
        self.state.actions.marked_done.remove(action.key());
        // A new run starts without the progress of the last one.
        if let Err(error) = std::fs::remove_file(&progress_file)
            && error.kind() != std::io::ErrorKind::NotFound
        {
            log::warn!("plannotator: cannot reset {}: {error}", progress_file.display());
        }
        if let Some(parent) = progress_file.parent() {
            std::fs::create_dir_all(parent).log_err();
        }
        let command = format!("claude {}", shell_quote(&action.command(&progress_file)));
        self.start_thread_with_focus(action, command, focus, window, cx);
    }

    /// Like `start_thread`. Without `focus`, the thread opens without taking
    /// you away from what you do, for a thread that starts by itself.
    fn start_thread_with_focus(
        &mut self,
        action: ReviewAction,
        command: String,
        focus: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(root) = self.state.roots.first().cloned() else {
            return false;
        };
        let dir = crate::paths::actions_dir();
        if let Some(threads) = cx.try_global::<crate::start::GlobalAgentThreads>().map(|global| global.0.clone()) {
            let Some(key) = threads.start(action.title(), &command, &root) else {
                return false;
            };
            self.state.actions.threads.insert(action.key().to_string(), key);
            actions::save_store(&dir, &root, &self.state.actions).log_err();
            cx.notify();
            return true;
        }
        let Some(workspace) = self.workspace.upgrade() else {
            return false;
        };
        let thread = workspace.update(cx, |workspace, cx| {
            let agent_panel = workspace.panel::<agent_ui::AgentPanel>(cx)?;
            let thread = agent_panel.update(cx, |panel, cx| {
                panel.new_named_terminal(action.title().into(), command, Some(root.clone()), window, cx)
            })?;
            if focus {
                workspace.focus_panel::<agent_ui::AgentPanel>(window, cx);
            }
            Some(thread)
        });
        let Some(thread) = thread else {
            workspace.update(cx, |workspace, cx| {
                crate::show_toast(workspace, "Zed cannot open a terminal thread in this project.", cx)
            });
            return false;
        };
        self.state.actions.threads.insert(action.key().to_string(), thread.to_key_string());
        actions::save_store(&dir, &root, &self.state.actions).log_err();
        cx.notify();
        true
    }

    /// Everything that waits on you, with the thread that waits.
    fn gates(&self, cx: &App) -> Vec<Gate> {
        let terminals = self.claude_terminals(cx);
        let owner_of = |session: &Session| {
            terminals.iter().find(|terminal| terminal.owns(session)).and_then(|terminal| terminal.thread_id)
        };
        let title_of = |session: &Session| {
            terminals
                .iter()
                .find(|terminal| terminal.owns(session))
                .map(|terminal| terminal.title.clone())
                .unwrap_or_else(|| "Claude".to_string())
        };
        let mut gates: Vec<Gate> = self
            .state
            .specs
            .iter()
            .map(|spec| Gate {
                key: format!("spec:{}", spec.pid),
                owner: owner_of(spec),
                message: format!("{} waits on you: {}", title_of(spec), if spec.mode == "plan" { "a plan" } else { "a spec" }),
                kind: GateKind::Spec(spec.clone()),
            })
            .collect();
        if let Some(session) = self.findings_session(&terminals) {
            gates.push(Gate {
                key: format!("findings:{}", session.pid),
                owner: owner_of(&session),
                message: "Agent review waits on you: the findings".to_string(),
                kind: GateKind::Findings(session),
            });
        }
        if let (Some((total, failed)), Some((_, results))) = (self.unseen_results(), &self.state.manual_results) {
            gates.push(Gate {
                key: format!("results:{}:{}", results.target, results.ended_at),
                owner: self.action_terminal(ReviewAction::ManualTest, &terminals).and_then(|terminal| terminal.thread_id),
                message: format!("Acceptance test is done: {failed} of {total} failed"),
                kind: GateKind::Results,
            });
        }
        for (action, progress) in &self.state.progress {
            if self.waits_in_thread(*action) {
                gates.push(Gate {
                    key: format!("question:{}:{}", action.key(), progress.summary.clone().unwrap_or_default()),
                    owner: self.action_terminal(*action, &terminals).and_then(|terminal| terminal.thread_id),
                    message: format!("{} waits on you in its thread", action.title()),
                    kind: GateKind::Question,
                });
            }
        }
        gates
    }

    /// A new gate of the thread that you use now opens its tab. Any other
    /// new gate marks its thread in the threads sidebar, pops up when Zed is
    /// in the background, and shows a toast. Gates that wait when Zed starts
    /// only show in Needs you, except a spec, which opens its tab.
    fn handle_new_gates(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let gates = self.gates(cx);
        let active = self
            .workspace
            .upgrade()
            .and_then(|workspace| workspace.read(cx).panel::<agent_ui::AgentPanel>(cx))
            .and_then(|panel| panel.read(cx).active_terminal_id());
        self.handle_gates(gates, active, window, cx);
    }

    /// `handle_new_gates` with the gates that wait now and the thread that
    /// you use now.
    fn handle_gates(
        &mut self,
        gates: Vec<Gate>,
        active: Option<agent_ui::TerminalId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.spec_gates = gates
            .iter()
            .filter_map(|gate| match &gate.kind {
                GateKind::Spec(spec) => Some((gate.owner?, spec.clone())),
                _ => None,
            })
            .collect();
        thread_board::set_gates(
            cx.entity_id(),
            gates
                .iter()
                .filter_map(|gate| Some((gate.owner?, gate.kind.short_label())))
                .collect(),
            cx,
        );
        let first = !self.handled_first_gates;
        self.handled_first_gates = true;
        let new: Vec<Gate> = gates.iter().filter(|gate| !self.known_gates.contains(&gate.key)).cloned().collect();
        self.known_gates = gates.into_iter().map(|gate| gate.key).collect();
        if first {
            // A spec shows only in its tab, so a spec that waited when Zed
            // started opens its tab, without focus.
            for gate in new {
                if let GateKind::Spec(spec) = gate.kind {
                    self.open_spec(spec, false, window, cx);
                }
            }
            return;
        }
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };
        let agent_panel = workspace.read(cx).panel::<agent_ui::AgentPanel>(cx);
        for gate in new {
            let yours = gate.owner.is_some() && gate.owner == active;
            match (&gate.kind, yours || gate.owner.is_none()) {
                (GateKind::Spec(spec), true) => self.open_spec(spec.clone(), false, window, cx),
                (GateKind::Findings(session), true) if yours => self.open_findings(session.clone(), window, cx),
                _ => {
                    if let (Some(owner), Some(agent_panel)) = (gate.owner, agent_panel.as_ref()) {
                        agent_panel.update(cx, |panel, cx| panel.notify_terminal(owner, window, cx));
                    }
                    let message = gate.message.clone();
                    workspace.update(cx, |workspace, cx| crate::show_toast(workspace, message, cx));
                }
            }
        }
    }

    /// The gate 2 session of the agent review: a code review session that
    /// the "Agent review" thread started.
    fn findings_session(&self, terminals: &[start::ClaudeTerminal]) -> Option<Session> {
        let terminal = self.action_terminal(ReviewAction::AgentReview, terminals)?;
        self.state.sessions.iter().find(|session| terminal.owns(session)).cloned()
    }

    /// Opens the findings of the agent review's gate 2 session, or switches to it.
    fn open_findings(&mut self, session: Session, window: &mut Window, cx: &mut Context<Self>) {
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };
        let existing = workspace
            .read(cx)
            .items_of_type::<FindingsView>(cx)
            .find(|view| view.read(cx).session_pid() == Some(session.pid));
        // A tab opened before `agent-review` posted the findings stays empty:
        // it opens again with them.
        let stale = existing.as_ref().is_some_and(|view| {
            view.read(cx).findings().is_empty()
                && self.agent_files.as_ref().is_some_and(|files| files.pid == session.pid && files.count > 0)
        });
        if stale && let Some(view) = existing.clone() {
            workspace.update(cx, |workspace, cx| crate::close_items(workspace, vec![view], window, cx));
        }
        if let Some(view) = existing.filter(|_| !stale) {
            workspace.update(cx, |workspace, cx| workspace.activate_item(&view, true, true, window, cx));
            return;
        }
        let title = match &self.state.pr {
            Some(pr) => format!("Findings · PR #{}", pr.number),
            None => "Findings".to_string(),
        };
        let http = self.http.clone();
        cx.spawn_in(window, async move |this, cx| {
            let url = format!("{}/api/external-annotations", session.url);
            let annotations = crate::client::get_json::<AnnotationsResponse>(&http, &url).await?.annotations;
            let findings = crate::review_state::above_the_floor(&annotations);
            this.update_in(cx, |this, window, cx| {
                let key = format!("findings-{}", session.pid);
                this.add_findings_tab(key, Some(session.pid), title, None, Vec::new(), findings, window, cx);
            })?;
            anyhow::Ok(())
        })
        .detach_and_log_err(cx);
    }

    /// Reads how many findings a new gate 2 session holds, so that a
    /// findings tab opened before they were posted opens again with them.
    fn load_agent_files(&mut self, cx: &mut Context<Self>) {
        let Some(session) = self.findings_session(&self.claude_terminals(cx)) else {
            self.agent_files = None;
            self._agent_files_load = None;
            return;
        };
        let loaded = self
            .agent_files
            .as_ref()
            .is_some_and(|files| files.pid == session.pid && files.loaded_at.elapsed() < AGENT_FILES_RELOAD);
        let loading = self._agent_files_load.as_ref().is_some_and(|(pid, _)| *pid == session.pid);
        if loaded || loading {
            return;
        }
        let http = self.http.clone();
        let pid = session.pid;
        let task = cx.spawn(async move |this, cx| {
            let url = format!("{}/api/external-annotations", session.url);
            let result = crate::client::get_json::<AnnotationsResponse>(&http, &url).await;
            this.update(cx, |this, cx| {
                this._agent_files_load = None;
                match result {
                    Ok(response) => {
                        let count = crate::review_state::above_the_floor(&response.annotations).len();
                        this.agent_files = Some(AgentFiles { pid, count, loaded_at: Instant::now() });
                    }
                    // The session may still be loading its findings: the next poll tries again.
                    Err(error) => log::warn!("plannotator: cannot load the agent review findings: {error:#}"),
                }
                cx.notify();
            })
            .log_err();
        });
        self._agent_files_load = Some((pid, task));
    }

    /// Opens the saved findings of a finished agent review in a findings tab.
    fn open_saved_findings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(workspace), Some(saved)) = (self.workspace.upgrade(), self.state.agent_saved.clone()) else {
            return;
        };
        let pr = self.state.pr.as_ref().map(|pr| pr.number).unwrap_or_default();
        let key = format!("findings-saved-{pr}");
        let existing = workspace.read(cx).items_of_type::<FindingsView>(cx).find(|view| view.read(cx).key() == key);
        if let Some(view) = existing {
            workspace.update(cx, |workspace, cx| workspace.activate_item(&view, true, true, window, cx));
            return;
        }
        let overview = crate::review_state::saved_findings_overview(&saved);
        let title = format!("Findings · PR #{pr}");
        self.add_findings_tab(key, None, title, overview.summary, overview.facts, overview.findings, window, cx);
    }

    fn add_findings_tab(
        &mut self,
        key: String,
        session_pid: Option<i32>,
        title: String,
        summary: Option<String>,
        facts: Vec<crate::review_state::FindingsFact>,
        findings: Vec<findings::ExternalAnnotation>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };
        let page = crate::review_state::findings_page(&self.state, &findings);
        workspace.update(cx, |workspace, cx| {
            let view = cx.new(|cx| FindingsView::new(key, session_pid, title, summary, facts, findings, page, cx));
            workspace.active_pane().update(cx, |pane, cx| {
                pane.add_item(Box::new(view), true, true, None, window, cx);
            });
        });
        // A tick right after the tab opens must reach the draft, before the next poll.
        self.watch_draft_tabs(window, cx);
    }

    /// Opens the result tab of the review thread `terminal_id` in the editor
    /// pane, or focuses it when it is open. The right dock does not change.
    /// A thread that waits on you for a spec opens the spec tab instead.
    pub(crate) fn open_result(&mut self, terminal_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let spec = self
            .spec_gates
            .iter()
            .find(|(owner, _)| owner.to_key_string() == terminal_id)
            .map(|(_, spec)| spec.clone());
        if let Some(spec) = spec {
            self.open_spec(spec, false, window, cx);
            return;
        }
        if let Some(target) = crate::review_state::result_target(&self.state, terminal_id) {
            self.request_open(target, window, cx);
        }
    }

    /// Opens what Up next asked for once the state of this worktree is loaded.
    pub(crate) fn request_open(&mut self, target: crate::OpenReview, window: &mut Window, cx: &mut Context<Self>) {
        self.pending_open = Some(target);
        self.apply_pending_open(window, cx);
    }

    fn apply_pending_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.state.pr.is_none() {
            return;
        }
        let Some(target) = self.pending_open.take() else {
            return;
        };
        use crate::review_state::ReviewTab;
        match target {
            crate::OpenReview::Findings => match self.findings_session(&self.claude_terminals(cx)) {
                Some(session) => self.open_findings(session, window, cx),
                None => {
                    if !self.open_empty_tab(ReviewTab::Findings, window, cx) {
                        self.open_saved_findings(window, cx)
                    }
                }
            },
            crate::OpenReview::AcceptanceTest => {
                if !self.open_empty_tab(ReviewTab::AcceptanceTest, window, cx) {
                    self.open_results(window, cx)
                }
            }
            crate::OpenReview::Guide => {
                if !self.open_empty_tab(ReviewTab::Guide, window, cx) {
                    self.open_guide(window, cx)
                }
            }
            crate::OpenReview::GuideChapter(chapter) => self.show_chapter(chapter, window, cx),
            crate::OpenReview::Draft => self.open_draft_tab(window, cx),
            crate::OpenReview::RunAgentReview => self.start_action(ReviewAction::AgentReview, window, cx),
            crate::OpenReview::RunManualTest => self.start_action(ReviewAction::ManualTest, window, cx),
            crate::OpenReview::RunAll => self.start_review(window, cx),
            crate::OpenReview::Panel => {}
        }
    }

    fn empty_tab_views(&self, cx: &App) -> Vec<Entity<ReviewTabEmpty>> {
        self.workspace
            .upgrade()
            .map(|workspace| workspace.read(cx).items_of_type::<ReviewTabEmpty>(cx).collect())
            .unwrap_or_default()
    }

    /// Opens the tab of `tab` empty, while its review runs or when it found
    /// nothing, or focuses it. False when the tab has content to show.
    fn open_empty_tab(&mut self, tab: crate::review_state::ReviewTab, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let (Some(workspace), Some(content)) =
            (self.workspace.upgrade(), crate::review_state::empty_tab(&self.state, tab))
        else {
            return false;
        };
        let existing = self.empty_tab_views(cx).into_iter().find(|view| view.read(cx).tab() == tab);
        if let Some(view) = existing {
            view.update(cx, |view, cx| view.set_content(content, cx));
            workspace.update(cx, |workspace, cx| workspace.activate_item(&view, true, true, window, cx));
            return true;
        }
        let panel = cx.weak_entity();
        workspace.update(cx, |workspace, cx| {
            let view = cx.new(|cx| ReviewTabEmpty::new(tab, content, panel, cx));
            workspace.active_pane().update(cx, |pane, cx| {
                pane.add_item(Box::new(view), true, true, None, window, cx);
            });
        });
        true
    }

    /// Gives each empty review tab its state as it is now. When the result
    /// of its review comes, the tab closes, and the result tab opens in its
    /// place if it was the tab you looked at.
    fn refresh_empty_tabs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use crate::review_state::ReviewTab;
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };
        for view in self.empty_tab_views(cx) {
            let tab = view.read(cx).tab();
            if let Some(content) = crate::review_state::empty_tab(&self.state, tab) {
                view.update(cx, |view, cx| view.set_content(content, cx));
                continue;
            }
            let was_active = workspace
                .read(cx)
                .active_item(cx)
                .is_some_and(|item| item.item_id() == view.entity_id());
            workspace.update(cx, |workspace, cx| crate::close_items(workspace, vec![view], window, cx));
            if was_active {
                match tab {
                    ReviewTab::Findings => self.open_saved_findings(window, cx),
                    ReviewTab::AcceptanceTest => self.open_results(window, cx),
                    ReviewTab::Guide => self.open_guide(window, cx),
                }
            }
        }
    }

    /// A button of an empty review tab.
    pub(crate) fn run_empty_action(
        &mut self,
        action: crate::review_state::EmptyAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use crate::review_state::{DraftSectionKind, EmptyAction, ReviewTab};
        match action {
            EmptyAction::StartReview => self.request_open(crate::OpenReview::RunAll, window, cx),
            EmptyAction::OpenThread(action) => match self.state.actions.thread(action).map(str::to_string) {
                Some(key) => self.open_agent_thread(&key, window, cx),
                None => self.toast("Zed cannot find the agent thread.", cx),
            },
            EmptyAction::ShowBelowTheFloor => {
                if !self.section_open(DraftSectionKind::BelowTheFloor) {
                    self.toggle_draft_section(DraftSectionKind::BelowTheFloor, cx);
                }
                // Focusing the dock reads this panel, so it waits for this update to end.
                let workspace = self.workspace.clone();
                window.defer(cx, move |window, cx| {
                    workspace
                        .update(cx, |workspace, cx| workspace.focus_panel::<ReviewPanel>(window, cx))
                        .log_err();
                });
            }
            EmptyAction::ShowTheCases => {
                let views: Vec<_> = self
                    .empty_tab_views(cx)
                    .into_iter()
                    .filter(|view| view.read(cx).tab() == ReviewTab::AcceptanceTest)
                    .collect();
                if let Some(workspace) = self.workspace.upgrade() {
                    workspace.update(cx, |workspace, cx| crate::close_items(workspace, views, window, cx));
                }
                self.open_results(window, cx);
            }
            EmptyAction::OpenTheDiff => {
                window.dispatch_action(git_ui::project_diff::Diff.boxed_clone(), cx);
            }
        }
    }

    /// Opens the Guide tab of the worktree's guide, or focuses it.
    fn open_guide(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(workspace), Some(overview)) =
            (self.workspace.upgrade(), crate::review_state::guide_overview(&self.state))
        else {
            return;
        };
        let session_url = self.session().map(|session| session.url.clone());
        let existing = workspace.read(cx).items_of_type::<GuideView>(cx).next();
        if let Some(view) = existing {
            view.update(cx, |view, cx| view.set_overview(overview, session_url, cx));
            workspace.update(cx, |workspace, cx| workspace.activate_item(&view, true, true, window, cx));
            return;
        }
        let pr = self.state.pr.as_ref().map(|pr| pr.number);
        let panel = cx.weak_entity();
        workspace.update(cx, |workspace, cx| {
            let view = cx.new(|cx| GuideView::new(overview, pr, session_url, panel, cx));
            workspace.active_pane().update(cx, |pane, cx| {
                pane.add_item(Box::new(view), true, true, None, window, cx);
            });
        });
    }

    /// Gives an open Guide tab and chapter tab the guide as it is now: its
    /// read chapters, your notes and the findings on its parts.
    pub(crate) fn refresh_guide_tab(&self, cx: &mut Context<Self>) {
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };
        let chapters: Vec<Entity<GuideChapterView>> =
            workspace.read(cx).items_of_type::<GuideChapterView>(cx).collect();
        for view in chapters {
            let chapter = view.read(cx).chapter();
            if let Some(tab) = crate::chapter_state::chapter_tab(&self.state, chapter) {
                view.update(cx, |view, cx| view.set_tab(tab, cx));
            }
        }
        let views: Vec<Entity<GuideView>> = workspace.read(cx).items_of_type::<GuideView>(cx).collect();
        if views.is_empty() {
            return;
        }
        let Some(overview) = crate::review_state::guide_overview(&self.state) else {
            return;
        };
        let session_url = self.session().map(|session| session.url.clone());
        for view in views {
            view.update(cx, |view, cx| view.set_overview(overview.clone(), session_url.clone(), cx));
        }
    }

    /// Results that you have not opened yet, for Needs you.
    fn unseen_results(&self) -> Option<(usize, usize)> {
        let (_, results) = self.state.manual_results.as_ref()?;
        let seen = self.state.actions.seen_results.get(&results.target);
        if seen == Some(&results.ended_at) || results.cases.is_empty() {
            return None;
        }
        let (_, failed, blocked) = results.counts();
        Some((results.cases.len(), failed + blocked))
    }

    fn open_results(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((path, results)) = self.state.manual_results.clone() else {
            return;
        };
        if let Some(root) = self.state.roots.first() {
            self.state.actions.seen_results.insert(results.target.clone(), results.ended_at.clone());
            actions::save_store(&crate::paths::actions_dir(), root, &self.state.actions).log_err();
        }
        let opened = self
            .workspace
            .update(cx, |workspace, cx| {
                let existing = workspace
                    .items_of_type::<ManualTestView>(cx)
                    .find(|view| view.read(cx).path() == path.as_path());
                if let Some(view) = existing {
                    // Results always opens on the cases, also when the tab
                    // was left on the preview of the PR comment.
                    view.update(cx, |view, cx| view.show_cases(cx));
                    workspace.activate_item(&view, true, true, window, cx);
                    return None;
                }
                let view = cx.new(|cx| ManualTestView::new(path.clone(), results, window, cx));
                workspace.active_pane().update(cx, |pane, cx| {
                    pane.add_item(Box::new(view.clone()), true, true, None, window, cx);
                });
                Some(view)
            })
            .log_err()
            .flatten();
        if let Some(view) = opened {
            self._results_subscription = Some(cx.subscribe_in(&view, window, move |this, view, event, window, cx| {
                match event {
                    ManualTestEvent::Post(comment) => {
                        this.post_manual_comment(view.clone(), comment.clone(), window, cx)
                    }
                    ManualTestEvent::Tick { case_id, include } => this.tick_case(case_id, *include, cx),
                    ManualTestEvent::OpenFile(path) => this.open_evidence_file(path.clone(), window, cx),
                }
            }));
        }
        cx.notify();
    }

    /// Opens an evidence file of the acceptance test in its own editor tab.
    pub(crate) fn open_evidence_file(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.workspace
            .update(cx, |workspace, cx| {
                workspace
                    .open_abs_path(path, workspace::OpenOptions::default(), window, cx)
                    .detach_and_log_err(cx);
            })
            .log_err();
    }

    /// Posts the comment of the results tab with `gh`, and tells the tab.
    fn post_manual_comment(
        &mut self,
        view: Entity<ManualTestView>,
        comment: PrComment,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ids = comment.case_ids.clone();
        let (Some(pr), Some(root)) = (self.state.pr.clone(), self.state.roots.first().cloned()) else {
            view.update(cx, |view, cx| {
                view.post_finished(&ids, Err("This branch has no PR on GitHub.".to_string()), cx)
            });
            return;
        };
        let body_file = view.read(cx).path().with_file_name("pr-comment.md");
        let workspace = self.workspace.clone();
        let github = self.github.clone();
        cx.spawn_in(window, async move |_, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    std::fs::write(&body_file, &comment.body)?;
                    github.comment(&root, pr.number, &body_file, &comment.attachments)
                })
                .await;
            let message = match &result {
                Ok(url) => format!("Posted {} cases on PR #{}. {url}", ids.len(), pr.number),
                Err(error) => format!("Post failed: {error:#}"),
            };
            view.update(cx, |view, cx| {
                view.post_finished(&ids, result.map(|_| ()).map_err(|error| format!("{error:#}")), cx)
            });
            workspace
                .update(cx, |workspace, cx| crate::show_toast(workspace, message, cx))
                .log_err();
        })
        .detach();
    }

    pub(crate) fn refresh_results_tab(&self, cx: &mut Context<Self>) {
        let Some((path, results)) = self.state.manual_results.clone() else {
            return;
        };
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };
        let views: Vec<_> = workspace
            .read(cx)
            .items_of_type::<ManualTestView>(cx)
            .filter(|view| view.read(cx).path() == path.as_path())
            .collect();
        let edited: Vec<String> = self
            .open_round()
            .map(|round| {
                round
                    .items
                    .iter()
                    .filter(|item| item.edited && item.key.starts_with("manual:"))
                    .map(|item| item.key.clone())
                    .collect()
            })
            .unwrap_or_default();
        let sent = crate::review_send::sent_manual_cases(&results, &self.state.rounds);
        for view in views {
            view.update(cx, |view, cx| {
                view.set_results(results.clone(), cx);
                view.set_edited_in_draft(edited.clone(), cx);
                view.set_sent_in_round(sent.clone(), cx);
            });
        }
    }

    fn start_create_pr(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(root), Some(branch)) = (self.state.roots.first().cloned(), self.state.branch.clone()) else {
            return;
        };
        let flags = self.state.actions.pending_flags.get(&branch).cloned().unwrap_or_default();
        let ticket = actions::ticket_in_branch(&branch);
        let command = format!("claude {}", shell_quote(&actions::create_pr_prompt(ticket.as_deref(), &flags)));
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };
        let thread = workspace.update(cx, |workspace, cx| {
            let agent_panel = workspace.panel::<agent_ui::AgentPanel>(cx)?;
            let thread = agent_panel.update(cx, |panel, cx| {
                panel.new_named_terminal("Create PR".into(), command, Some(root.clone()), window, cx)
            })?;
            workspace.focus_panel::<agent_ui::AgentPanel>(window, cx);
            Some(thread)
        });
        if let Some(thread) = thread {
            self.state.actions.threads.insert(actions::CREATE_PR_KEY.to_string(), thread.to_key_string());
            actions::save_store(&crate::paths::actions_dir(), &root, &self.state.actions).log_err();
            cx.notify();
        }
    }

    /// The main action of the dock on a branch with no PR: Create PR, which
    /// starts a Claude thread with that name, or that thread once it runs.
    /// None on the main branch.
    fn create_pr_action(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let branch = self.state.branch.as_deref()?;
        if self.state.pr.is_some() || matches!(branch, "HEAD" | "main" | "master") {
            return None;
        }
        let terminals = self.claude_terminals(cx);
        let thread = self.state.actions.threads.get(actions::CREATE_PR_KEY).and_then(|id| {
            terminals
                .iter()
                .find(|terminal| terminal.thread_id.is_some_and(|thread| thread.to_key_string() == *id))
                .cloned()
        });
        Some(match thread {
            Some(thread) => Self::render_thread_label("create-pr-thread", Some(&thread), cx).into_any_element(),
            None => thread_board::empty_state_primary("create-pr", "Create PR")
                .tooltip(Tooltip::text("Starts the Claude thread “Create PR”. It asks before it opens the PR."))
                .on_click(cx.listener(|this, _, window, cx| this.start_create_pr(window, cx)))
                .into_any_element(),
        })
    }

    /// The dock with nothing to list: no PR, no review yet, reviews that run
    /// with an empty draft, or reviews that found nothing.
    fn render_dock_empty(&self, empty: crate::review_state::EmptyView, cx: &mut Context<Self>) -> AnyElement {
        let no_pr = self.state.pr.is_none();
        let mut state = thread_board::EmptyState::new("dock-empty", empty.tone, empty.title, empty.text);
        for action in empty.actions {
            if action == crate::review_state::EmptyAction::StartReview {
                state = state.button(
                    div().debug_selector(|| "dock-start-review".into()).child(
                        thread_board::empty_state_primary("dock-start-review", action.label())
                            .start_icon(Icon::new(IconName::PlayFilled).size(IconSize::XSmall))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.request_open(crate::OpenReview::RunAll, window, cx)
                            })),
                    ),
                );
            }
        }
        if no_pr && let Some(action) = self.create_pr_action(cx) {
            state = state.button(action);
        }
        div()
            .debug_selector(|| "dock-empty".into())
            .flex_1()
            .min_h_0()
            .child(state)
            .into_any_element()
    }

    /// A button for each review under the header, so you can start a review
    /// that did not start, or run one again.
    fn render_review_starts(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let starts = crate::review_state::review_starts(&self.state);
        if starts.is_empty() {
            return None;
        }
        Some(
            h_flex()
                .debug_selector(|| "dock-review-starts".into())
                .w_full()
                .flex_none()
                .flex_wrap()
                .px_2()
                .py_1p5()
                .gap_1p5()
                .border_b_1()
                .border_color(cx.theme().colors().border_variant)
                .children(starts.into_iter().map(|(action, start)| {
                    use crate::review_state::ReviewStart;
                    let selector = format!("dock-start-{}", action.key());
                    let (icon, tooltip) = match start {
                        ReviewStart::Start => (IconName::PlayFilled, format!("Start {}. {}", action.title(), action.description())),
                        ReviewStart::RunAgain => (IconName::RotateCcw, format!("Run {} again. The new run replaces the last one.", action.title())),
                        ReviewStart::Running => (IconName::RotateCcw, format!("{} runs now. A click starts a new run that replaces it.", action.title())),
                    };
                    div().debug_selector(move || selector).child(
                        Button::new(SharedString::from(format!("dock-start-{}", action.key())), action.title())
                            .style(ButtonStyle::Outlined)
                            .size(ButtonSize::Compact)
                            .label_size(LabelSize::Small)
                            .start_icon(Icon::new(icon).size(IconSize::XSmall).color(Color::Muted))
                            .tooltip(Tooltip::text(tooltip))
                            .on_click(cx.listener(move |this, _, window, cx| this.start_action(action, window, cx))),
                    )
                }))
                .into_any_element(),
        )
    }

    fn render_header(&self, cx: &mut Context<Self>) -> AnyElement {
        let mismatch = self.head_mismatch().filter(|_| self.state.rounds.is_empty());
        if let Some(header) = crate::review_state::dock_header(&self.state) {
            return header::DockHeaderBar::new(header).head_mismatch(mismatch).into_any_element();
        }
        let repository = self
            .state
            .roots
            .first()
            .and_then(|root| root.file_name())
            .map(|name| name.to_string_lossy().into_owned());
        let title = match (repository, self.state.branch.clone()) {
            (Some(repository), Some(branch)) => format!("{repository} · {branch}"),
            (Some(name), None) | (None, Some(name)) => name,
            (None, None) => "Review".to_string(),
        };
        v_flex()
            .w_full()
            .flex_none()
            .p(px(7.))
            .gap(px(3.5))
            .border_b_1()
            .border_color(cx.theme().colors().border_variant)
            .child(Label::new(title).weight(FontWeight::SEMIBOLD))
            .child(Label::new("No PR for this branch").size(LabelSize::Small).color(Color::Muted))
            .into_any_element()
    }

    /// The PR head commit when it differs from the local HEAD.
    fn head_mismatch(&self) -> Option<String> {
        let pr = self.state.pr.as_ref()?;
        let head = self.state.head.as_ref()?;
        (&pr.head_ref_oid != head).then(|| pr.head_ref_oid.clone())
    }

}

/// `text` as one single-quoted shell word.
fn shell_quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

impl Render for ReviewPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let panel = v_flex()
            .key_context("PlannotatorReviewPanel")
            .track_focus(&self.focus_handle)
            .size_full()
            .bg(cx.theme().colors().panel_background)
            .children(self.render_top_band(cx))
            .child(self.render_header(cx))
            .children(self.render_review_starts(cx));
        let composer = self.render_composer(window, cx);
        let body = match crate::review_state::dock_empty(&self.state) {
            Some(empty) => {
                // While the reviews run, and after they found nothing, "+ Add" works.
                let draft_line = (empty.tone != thread_board::EmptyTone::NotStarted)
                    .then(|| self.render_draft_line(cx));
                let below_the_floor = (empty.tone == thread_board::EmptyTone::Done)
                    .then(|| self.render_below_the_floor(cx))
                    .flatten();
                v_flex()
                    .id("plannotator-review-body")
                    .flex_1()
                    .min_h_0()
                    .children(draft_line)
                    .children(below_the_floor)
                    .child(self.render_dock_empty(empty, cx))
            }
            None => v_flex()
                .id("plannotator-review-body")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .children(self.render_round_status().map(|line| div().px_2().py_1p5().child(line)))
                .children(self.render_draft_sections(cx)),
        };
        panel.child(body).children(composer)
    }
}

impl Focusable for ReviewPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl EventEmitter<PanelEvent> for ReviewPanel {}

impl Panel for ReviewPanel {
    fn persistent_name() -> &'static str {
        "PlannotatorReviewPanel"
    }

    fn panel_key() -> &'static str {
        "PlannotatorReviewPanel"
    }

    fn position(&self, _: &Window, _: &App) -> DockPosition {
        self.position
    }

    fn position_is_valid(&self, position: DockPosition) -> bool {
        matches!(position, DockPosition::Left | DockPosition::Right)
    }

    fn set_position(&mut self, position: DockPosition, _: &mut Window, cx: &mut Context<Self>) {
        self.position = position;
        cx.notify();
    }

    fn default_size(&self, _: &Window, _: &App) -> Pixels {
        px(340.)
    }

    fn icon(&self, _: &Window, _: &App) -> Option<IconName> {
        Some(IconName::PullRequest)
    }

    fn icon_tooltip(&self, _: &Window, _: &App) -> Option<&'static str> {
        Some("Review")
    }

    /// The count of what waits on you, on the dock button.
    fn icon_label(&self, _: &Window, cx: &App) -> Option<String> {
        let count = self.gates(cx).len();
        (count > 0).then(|| count.to_string())
    }

    fn toggle_action(&self) -> Box<dyn Action> {
        Box::new(ToggleFocus)
    }

    fn activation_priority(&self) -> u32 {
        20
    }
}

#[cfg(test)]
mod result_tab_tests {
    use super::*;
    use crate::{
        github::GlobalGitHub,
        test_support::{FixtureReview, add_review_panel},
    };
    use agent_ui::TerminalId;
    use fs::FakeFs;
    use gpui::{TestAppContext, VisualTestContext};
    use project::Project;
    use settings::SettingsStore;
    use workspace::{Workspace, dock::DockPosition};

    const AGENT_REVIEW: &str = "6f1c1f0e-0000-4000-8000-000000000001";
    const ACCEPTANCE_TEST: &str = "6f1c1f0e-0000-4000-8000-000000000002";
    const GUIDED_REVIEW: &str = "6f1c1f0e-0000-4000-8000-000000000003";
    const PLAIN_TERMINAL: &str = "6f1c1f0e-0000-4000-8000-000000000004";

    #[derive(Debug, PartialEq)]
    enum Tab {
        Findings,
        AcceptanceTest,
        Guide,
        Chapter(usize),
        Other,
    }

    fn active_tab(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Option<Tab> {
        workspace.read_with(cx, |workspace, cx| {
            let item = workspace.active_item(cx)?;
            if item.downcast::<ManualTestView>().is_some() {
                return Some(Tab::AcceptanceTest);
            }
            if item.downcast::<crate::guide_view::GuideView>().is_some() {
                return Some(Tab::Guide);
            }
            if let Some(chapter) = item.downcast::<GuideChapterView>() {
                return Some(Tab::Chapter(chapter.read(cx).chapter()));
            }
            if item.downcast::<FindingsView>().is_some() {
                return Some(Tab::Findings);
            }
            Some(Tab::Other)
        })
    }

    fn tab_count(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> usize {
        workspace.read_with(cx, |workspace, cx| workspace.items(cx).count())
    }

    fn right_dock_open(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> bool {
        workspace.read_with(cx, |workspace, cx| workspace.right_dock().read(cx).is_open())
    }

    /// A click on a review row in the sidebar, as the sidebar sends it.
    fn click_row(workspace: &Entity<Workspace>, thread: &str, cx: &mut VisualTestContext) {
        let terminal_id = TerminalId::from_key_string(thread).unwrap();
        let workspace = workspace.downgrade();
        cx.update(|_, cx| thread_board::open_review_result(workspace, terminal_id, cx));
        cx.run_until_parked();
    }

    /// The Findings tab of PR 47233, opened from its sidebar row.
    async fn open_findings_tab(
        with_thread: bool,
        cx: &mut TestAppContext,
    ) -> Option<(
        (FixtureReview, crate::paths::DataRootGuard),
        Entity<ReviewPanel>,
        Entity<Workspace>,
        Entity<FindingsView>,
        &mut VisualTestContext,
    )> {
        let Some(review) = FixtureReview::load("pr-47233").unwrap() else {
            eprintln!("skipped: zed8/review-cycle/fixtures is missing");
            return None;
        };
        if with_thread {
            review.set_action_thread(ReviewAction::AgentReview, AGENT_REVIEW).unwrap();
        }
        let data = review.use_data();
        cx.update(|cx| {
            let settings = SettingsStore::test(cx);
            cx.set_global(settings);
            theme_settings::init(theme::LoadThemes::JustBase, cx);
            editor::init(cx);
            cx.set_global(GlobalGitHub(Arc::new(review.github())));
        });
        let fs = FakeFs::new(cx.executor());
        fs.insert_tree(&review.worktree, serde_json::json!({})).await;
        let project = Project::test(fs, [review.worktree.as_path()], cx).await;
        let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::test_new(project, window, cx));
        let panel = workspace.update_in(cx, |workspace, window, cx| add_review_panel(workspace, window, cx));
        cx.run_until_parked();
        let view = if with_thread {
            click_row(&workspace, AGENT_REVIEW, cx);
            workspace.read_with(cx, |workspace, cx| workspace.active_item(cx)?.downcast::<FindingsView>())
        } else {
            panel.update_in(cx, |panel, window, cx| panel.request_open(crate::OpenReview::Findings, window, cx));
            cx.run_until_parked();
            workspace.read_with(cx, |workspace, cx| workspace.active_item(cx)?.downcast::<FindingsView>())
        }
        .expect("the findings tab");
        Some(((review, data), panel, workspace, view, cx))
    }

    fn agent_draft_keys(panel: &Entity<ReviewPanel>, cx: &mut VisualTestContext) -> Vec<String> {
        panel.read_with(cx, |panel, _| {
            panel
                .open_round()
                .map(|round| {
                    round
                        .items
                        .iter()
                        .filter(|item| item.key.starts_with("agent:") && item.include)
                        .map(|item| item.key.clone())
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default()
        })
    }

    fn open_finding_tab_key(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Option<String> {
        workspace.read_with(cx, |workspace, cx| {
            let tab = workspace.active_item(cx)?.downcast::<crate::finding_tab::FindingTab>()?;
            Some(tab.read(cx).key().to_string())
        })
    }

    fn click(selector: &'static str, cx: &mut VisualTestContext) {
        let bounds = cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("no {selector} on screen"));
        cx.simulate_click(bounds.center(), gpui::Modifiers::none());
        cx.run_until_parked();
    }

    #[gpui::test]
    async fn the_findings_tab_shows_the_summary_the_facts_and_each_high_finding_with_its_tick(
        cx: &mut TestAppContext,
    ) {
        let Some((_review, panel, _workspace, view, cx)) = open_findings_tab(true, cx).await else {
            return;
        };
        let (has_summary, labels) =
            view.read_with(cx, |view, _| (view.has_summary(), view.facts().iter().map(|fact| fact.label).collect::<Vec<_>>()));
        assert!(has_summary, "the review summary shows on top");
        assert_eq!(labels, vec!["Blast radius", "Requirements", "Below the floor", "For you"]);
        // Three High findings: the "For you" note and the Medium ones are not findings here.
        let draft = |cx: &mut VisualTestContext| view.read_with(cx, |view, _| view.page().draft.clone());
        assert_eq!(view.read_with(cx, |view, _| view.page().cards.len()), 3);
        assert_eq!(draft(cx), "0 of 3 in draft");

        view.update(cx, |view, cx| view.toggle_finding(1, cx));
        cx.run_until_parked();
        assert_eq!(draft(cx), "1 of 3 in draft");
        assert!(view.read_with(cx, |view, _| view.page().cards[0].ticked));
        // The failed acceptance cases are in the draft by default; no finding is.
        assert_eq!(agent_draft_keys(&panel, cx), vec!["agent:br-01".to_string()], "only the ticked finding is in the draft");

        view.update(cx, |view, cx| view.toggle_finding(1, cx));
        cx.run_until_parked();
        assert_eq!(draft(cx), "0 of 3 in draft");
        assert!(agent_draft_keys(&panel, cx).is_empty());
    }

    #[gpui::test]
    async fn edit_on_a_card_opens_the_finding_in_its_own_tab(cx: &mut TestAppContext) {
        let Some((_review, _panel, workspace, _view, cx)) = open_findings_tab(true, cx).await else {
            return;
        };
        click("finding-edit-1", cx);
        assert_eq!(open_finding_tab_key(&workspace, cx).as_deref(), Some("agent:br-01"));
    }

    #[gpui::test]
    async fn a_changed_file_opens_to_list_its_findings_and_one_opens_its_tab(cx: &mut TestAppContext) {
        let Some((_review, _panel, workspace, view, cx)) = open_findings_tab(true, cx).await else {
            return;
        };
        let files = view.read_with(cx, |view, _| {
            view.page().files.iter().map(|file| (file.name.clone(), file.findings.len())).collect::<Vec<_>>()
        });
        assert_eq!(files[0], ("harness.mjs".to_string(), 3));
        assert_eq!(files.len(), 4);
        let harness = ".agents/skills/context-mcp-qa/scripts/harness.mjs";
        view.update(cx, |view, cx| view.toggle_file(harness, cx));
        cx.run_until_parked();
        assert!(cx.debug_bounds("changed-file-finding-2").is_some(), "the open file lists its findings");
        click("changed-file-finding-2", cx);
        assert_eq!(open_finding_tab_key(&workspace, cx).as_deref(), Some("agent:gr-01"));
    }

    #[gpui::test]
    async fn the_agent_terminal_button_shows_only_with_the_agent_review_thread(cx: &mut TestAppContext) {
        let Some((_review, _panel, _workspace, view, cx)) = open_findings_tab(true, cx).await else {
            return;
        };
        assert_eq!(view.read_with(cx, |view, _| view.page().agent_terminal.clone()).as_deref(), Some(AGENT_REVIEW));
        assert!(cx.debug_bounds("findings-agent-terminal").is_some());
    }

    #[gpui::test]
    async fn with_no_agent_review_thread_the_findings_tab_has_no_agent_terminal(cx: &mut TestAppContext) {
        let Some((_review, _panel, _workspace, view, cx)) = open_findings_tab(false, cx).await else {
            return;
        };
        assert_eq!(view.read_with(cx, |view, _| view.page().agent_terminal.clone()), None);
        assert!(cx.debug_bounds("findings-agent-terminal").is_none());
    }

    #[gpui::test]
    async fn a_review_row_opens_its_result_tab_once_and_leaves_the_right_dock(cx: &mut TestAppContext) {
        let Some(review) = FixtureReview::load("pr-47233").unwrap() else {
            eprintln!("skipped: zed8/review-cycle/fixtures is missing");
            return;
        };
        for (action, thread) in [
            (ReviewAction::AgentReview, AGENT_REVIEW),
            (ReviewAction::ManualTest, ACCEPTANCE_TEST),
            (ReviewAction::GuidedReview, GUIDED_REVIEW),
        ] {
            review.set_action_thread(action, thread).unwrap();
        }
        let _data = review.use_data();
        cx.update(|cx| {
            let settings = SettingsStore::test(cx);
            cx.set_global(settings);
            theme_settings::init(theme::LoadThemes::JustBase, cx);
            editor::init(cx);
            cx.set_global(GlobalGitHub(Arc::new(review.github())));
        });
        let fs = FakeFs::new(cx.executor());
        fs.insert_tree(&review.worktree, serde_json::json!({})).await;
        let project = Project::test(fs, [review.worktree.as_path()], cx).await;
        let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::test_new(project, window, cx));
        let panel = workspace.update_in(cx, |workspace, window, cx| add_review_panel(workspace, window, cx));
        cx.run_until_parked();
        let rows = panel.read_with(cx, |panel, _| crate::review_state::review_rows(&panel.state).len());
        assert_eq!(rows, 3, "the panel reports a row for each review");
        assert!(!right_dock_open(&workspace, cx));

        click_row(&workspace, AGENT_REVIEW, cx);
        assert_eq!(active_tab(&workspace, cx), Some(Tab::Findings));
        click_row(&workspace, ACCEPTANCE_TEST, cx);
        assert_eq!(active_tab(&workspace, cx), Some(Tab::AcceptanceTest));
        click_row(&workspace, GUIDED_REVIEW, cx);
        assert_eq!(active_tab(&workspace, cx), Some(Tab::Guide));
        assert_eq!(tab_count(&workspace, cx), 3);
        assert!(!right_dock_open(&workspace, cx), "a click must not open the right dock");

        // A second click focuses the tab that is open.
        click_row(&workspace, AGENT_REVIEW, cx);
        assert_eq!(active_tab(&workspace, cx), Some(Tab::Findings));
        click_row(&workspace, ACCEPTANCE_TEST, cx);
        assert_eq!(active_tab(&workspace, cx), Some(Tab::AcceptanceTest));
        assert_eq!(tab_count(&workspace, cx), 3);

        // A plain terminal has no result.
        click_row(&workspace, PLAIN_TERMINAL, cx);
        assert_eq!(active_tab(&workspace, cx), Some(Tab::AcceptanceTest));

        // An open right dock stays open.
        workspace.update_in(cx, |workspace, window, cx| workspace.open_panel::<ReviewPanel>(window, cx));
        cx.run_until_parked();
        assert!(right_dock_open(&workspace, cx));
        click_row(&workspace, GUIDED_REVIEW, cx);
        assert_eq!(active_tab(&workspace, cx), Some(Tab::Guide));
        assert!(right_dock_open(&workspace, cx), "a click must not close the right dock");
        assert_eq!(
            workspace.read_with(cx, |workspace, cx| workspace.right_dock().read(cx).position()),
            DockPosition::Right
        );
        assert_eq!(tab_count(&workspace, cx), 3);
    }

    fn spec_gate(pid: i32, owner: &str) -> Gate {
        Gate {
            key: format!("spec:{pid}"),
            owner: Some(TerminalId::from_key_string(owner).unwrap()),
            message: "Claude Code waits on you: a spec".to_string(),
            kind: GateKind::Spec(crate::session::Session {
                pid,
                url: "http://fixture.plannotator".to_string(),
                mode: "annotate".to_string(),
                target: Some(format!("/tmp/spec-{pid}.md")),
                started_at: String::new(),
                ancestors: Vec::new(),
                ancestor_cwds: Vec::new(),
            }),
        }
    }

    fn active_spec(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Option<i32> {
        workspace.read_with(cx, |workspace, cx| {
            let view = workspace.active_item(cx)?.downcast::<crate::spec_view::SpecReviewView>()?;
            Some(view.read(cx).session_pid())
        })
    }

    #[gpui::test]
    async fn a_thread_that_waits_on_a_spec_opens_the_spec_tab_on_click_or_when_you_use_it(
        cx: &mut TestAppContext,
    ) {
        let Some(review) = FixtureReview::load("pr-47233").unwrap() else {
            eprintln!("skipped: zed8/review-cycle/fixtures is missing");
            return;
        };
        let _data = review.use_data();
        cx.update(|cx| {
            let settings = SettingsStore::test(cx);
            cx.set_global(settings);
            theme_settings::init(theme::LoadThemes::JustBase, cx);
            editor::init(cx);
            cx.set_global(GlobalGitHub(Arc::new(review.github())));
        });
        let fs = FakeFs::new(cx.executor());
        fs.insert_tree(&review.worktree, serde_json::json!({})).await;
        let project = Project::test(fs, [review.worktree.as_path()], cx).await;
        let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::test_new(project, window, cx));
        let panel = workspace.update_in(cx, |workspace, window, cx| add_review_panel(workspace, window, cx));
        cx.run_until_parked();
        let other_thread = TerminalId::from_key_string(AGENT_REVIEW).unwrap();

        // The wait starts while you use another thread: only the row says so.
        panel.update_in(cx, |panel, window, cx| {
            panel.handle_gates(vec![spec_gate(4242, PLAIN_TERMINAL)], Some(other_thread), window, cx)
        });
        cx.run_until_parked();
        assert_eq!(active_spec(&workspace, cx), None);

        // A click on the waiting thread opens its spec as a tab.
        panel.update_in(cx, |panel, window, cx| panel.open_result(PLAIN_TERMINAL, window, cx));
        cx.run_until_parked();
        assert_eq!(active_spec(&workspace, cx), Some(4242));
        assert!(!right_dock_open(&workspace, cx), "a click must not open the right dock");

        // A new spec of the thread you use opens on its own.
        let waiting = TerminalId::from_key_string(PLAIN_TERMINAL).unwrap();
        workspace.update_in(cx, |workspace, window, cx| {
            let pane = workspace.active_pane().clone();
            pane.update(cx, |pane, cx| pane.close_all_items(&Default::default(), window, cx))
                .detach();
        });
        cx.run_until_parked();
        assert_eq!(active_spec(&workspace, cx), None);
        panel.update_in(cx, |panel, window, cx| {
            panel.handle_gates(vec![spec_gate(4243, PLAIN_TERMINAL)], Some(waiting), window, cx)
        });
        cx.run_until_parked();
        assert_eq!(active_spec(&workspace, cx), Some(4243));
    }

    #[gpui::test]
    async fn the_guide_tab_lights_the_part_of_the_chapter_you_point_at_and_opens_it_on_click(
        cx: &mut TestAppContext,
    ) {
        let Some(review) = FixtureReview::load("pr-47233").unwrap() else {
            eprintln!("skipped: zed8/review-cycle/fixtures is missing");
            return;
        };
        review.set_action_thread(ReviewAction::GuidedReview, GUIDED_REVIEW).unwrap();
        let _data = review.use_data();
        cx.update(|cx| {
            let settings = SettingsStore::test(cx);
            cx.set_global(settings);
            theme_settings::init(theme::LoadThemes::JustBase, cx);
            editor::init(cx);
            cx.set_global(GlobalGitHub(Arc::new(review.github())));
        });
        let fs = FakeFs::new(cx.executor());
        fs.insert_tree(&review.worktree, serde_json::json!({})).await;
        let project = Project::test(fs, [review.worktree.as_path()], cx).await;
        let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::test_new(project, window, cx));
        workspace.update_in(cx, |workspace, window, cx| add_review_panel(workspace, window, cx));
        cx.run_until_parked();

        click_row(&workspace, GUIDED_REVIEW, cx);
        let guide = workspace
            .read_with(cx, |workspace, cx| {
                workspace.active_item(cx)?.downcast::<crate::guide_view::GuideView>()
            })
            .expect("the Guide tab");
        assert_eq!(guide.read_with(cx, |guide, _| guide.lit_parts()), Vec::<String>::new());

        let chapter_2 = cx.debug_bounds("guide-chapter-2").expect("the row of chapter 2");
        cx.simulate_mouse_move(chapter_2.center(), None, gpui::Modifiers::none());
        cx.run_until_parked();
        assert_eq!(guide.read_with(cx, |guide, _| guide.lit_parts()), vec!["harness".to_string()]);

        cx.simulate_click(chapter_2.center(), gpui::Modifiers::none());
        cx.run_until_parked();
        assert_eq!(active_tab(&workspace, cx), Some(Tab::Chapter(1)));
        // The Guide tab stays open beside the chapter.
        assert_eq!(tab_count(&workspace, cx), 2);
    }
}

#[cfg(test)]
mod start_review_tests {
    use super::*;
    use crate::{
        github::GlobalGitHub,
        start::GlobalAgentThreads,
        test_support::{FakeAgentThreads, FixtureReview, StartedThread, add_review_panel},
    };
    use agent_ui::TerminalId;
    use fs::FakeFs;
    use gpui::{Modifiers, TestAppContext, VisualTestContext};
    use project::Project;
    use settings::SettingsStore;
    use std::rc::Rc;
    use thread_board::{ThreadKind, ThreadState};

    struct Dock {
        workspace: Entity<Workspace>,
        threads: Rc<FakeAgentThreads>,
    }

    /// The Review dock of a worktree whose PR has no review yet, open on
    /// the right, with fake agent threads.
    async fn open_dock<'a>(
        review: &FixtureReview,
        cx: &'a mut TestAppContext,
    ) -> (Dock, &'a mut VisualTestContext) {
        let threads = Rc::new(FakeAgentThreads::default());
        cx.update(|cx| {
            let settings = SettingsStore::test(cx);
            cx.set_global(settings);
            theme_settings::init(theme::LoadThemes::JustBase, cx);
            editor::init(cx);
            cx.set_global(GlobalGitHub(Arc::new(review.github())));
            cx.set_global(GlobalAgentThreads(threads.clone()));
        });
        let fs = FakeFs::new(cx.executor());
        fs.insert_tree(&review.worktree, serde_json::json!({})).await;
        let project = Project::test(fs, [review.worktree.as_path()], cx).await;
        let (workspace, cx) =
            cx.add_window_view(|window, cx| Workspace::test_new(project, window, cx));
        workspace.update_in(cx, |workspace, window, cx| {
            add_review_panel(workspace, window, cx);
            workspace.open_panel::<ReviewPanel>(window, cx);
        });
        cx.run_until_parked();
        (
            Dock {
                workspace,
                threads,
            },
            cx,
        )
    }

    fn start_review_button(cx: &mut VisualTestContext) -> Option<gpui::Bounds<Pixels>> {
        cx.debug_bounds("dock-start-review")
    }

    /// Lets the panel read the worktree again, as it does every poll.
    fn poll(cx: &mut VisualTestContext) {
        cx.executor().advance_clock(POLL_INTERVAL);
        cx.run_until_parked();
    }

    fn titles(started: &[StartedThread]) -> Vec<&str> {
        started.iter().map(|thread| thread.title.as_str()).collect()
    }

    #[gpui::test]
    async fn start_review_in_the_dock_starts_three_threads_with_their_rows(
        cx: &mut TestAppContext,
    ) {
        let Some(review) = FixtureReview::load("pr-47233").unwrap() else {
            eprintln!("skipped: zed8/review-cycle/fixtures is missing");
            return;
        };
        let review = review.without_reviews().unwrap();
        let _data = review.use_data();
        let (dock, cx) = open_dock(&review, cx).await;

        let button = start_review_button(cx).expect("Start review shows in the dock");
        cx.simulate_click(button.center(), Modifiers::none());
        cx.run_until_parked();

        let started = dock.threads.started();
        assert_eq!(
            titles(&started),
            ["Acceptance test", "Guided review", "Agent review"]
        );
        assert!(started.iter().all(|thread| thread.root == review.worktree));

        poll(cx);
        assert!(
            start_review_button(cx).is_none(),
            "a started review hides Start review"
        );
        let rows: Vec<_> = (1..=3)
            .map(|ix| {
                let thread = TerminalId::from_key_string(&format!(
                    "fa4e0000-0000-4000-8000-{ix:012}"
                ))
                .unwrap();
                cx.update(|_, cx| thread_board::review_row(thread, cx))
                    .map(|row| (row.kind, row.state))
            })
            .collect();
        assert_eq!(
            rows,
            [
                Some((ThreadKind::AcceptanceTest, ThreadState::Running)),
                Some((ThreadKind::GuidedReview, ThreadState::Running)),
                Some((ThreadKind::AgentReview, ThreadState::Running)),
            ]
        );
    }

    #[gpui::test]
    async fn start_review_in_the_work_tab_starts_the_same_threads_as_the_dock(
        cx: &mut TestAppContext,
    ) {
        let Some(review) = FixtureReview::load("pr-47233").unwrap() else {
            eprintln!("skipped: zed8/review-cycle/fixtures is missing");
            return;
        };
        let review = review.without_reviews().unwrap();
        let _data = review.use_data();
        let (dock, cx) = open_dock(&review, cx).await;

        let button = start_review_button(cx).expect("Start review shows in the dock");
        cx.simulate_click(button.center(), Modifiers::none());
        cx.run_until_parked();
        let from_dock = dock.threads.started();

        // The Work tab opens the worktree's Review panel on this target.
        let from_work_tab = Rc::new(FakeAgentThreads::default());
        cx.update(|_, cx| cx.set_global(GlobalAgentThreads(from_work_tab.clone())));
        let opened = dock.workspace.update_in(cx, |workspace, window, cx| {
            crate::open_review(workspace, crate::OpenReview::RunAll, window, cx)
        });
        assert!(opened);
        cx.run_until_parked();

        assert_eq!(from_work_tab.started(), from_dock);
        assert_eq!(from_dock.len(), 3);
    }

    #[gpui::test]
    async fn each_review_has_a_button_to_start_it_or_run_it_again(cx: &mut TestAppContext) {
        let Some(review) = FixtureReview::load("pr-47233").unwrap() else {
            eprintln!("skipped: zed8/review-cycle/fixtures is missing");
            return;
        };
        let review = review.without_reviews().unwrap();
        review
            .set_action_thread(ReviewAction::AgentReview, "6f1c1f0e-0000-4000-8000-000000000001")
            .unwrap();
        let _data = review.use_data();
        let (dock, cx) = open_dock(&review, cx).await;

        assert!(start_review_button(cx).is_none(), "one review started, so no Start review");
        for selector in ["dock-start-agent-review", "dock-start-acceptance-test", "dock-start-guided-review"] {
            assert!(cx.debug_bounds(selector).is_some(), "{selector} shows");
        }
        let button = cx
            .debug_bounds("dock-start-agent-review")
            .expect("the started review can run again");
        cx.simulate_click(button.center(), Modifiers::none());
        cx.run_until_parked();
        let button = cx
            .debug_bounds("dock-start-guided-review")
            .expect("Guided review shows in the dock");
        cx.simulate_click(button.center(), Modifiers::none());
        cx.run_until_parked();

        let started = dock.threads.started();
        assert_eq!(titles(&started), ["Agent review", "Guided review"]);
        assert!(started[1].command.contains("/sdlc:guided-review"));
        assert_eq!(started[1].root, review.worktree);
        poll(cx);
        assert!(cx.debug_bounds("dock-start-guided-review").is_some(), "a started review keeps its button");
    }

    #[gpui::test]
    async fn a_reviewed_pr_has_no_start_review_in_the_dock(cx: &mut TestAppContext) {
        let Some(review) = FixtureReview::load("pr-47233").unwrap() else {
            eprintln!("skipped: zed8/review-cycle/fixtures is missing");
            return;
        };
        let _data = review.use_data();
        let (_dock, cx) = open_dock(&review, cx).await;
        assert!(start_review_button(cx).is_none());
    }
}

#[cfg(test)]
mod empty_state_tests {
    use super::*;
    use crate::{
        github::GlobalGitHub,
        review_state::ReviewTab,
        start::GlobalAgentThreads,
        test_support::{FakeAgentThreads, FakeGitHub, FixtureReview, GitHubCall, add_review_panel},
    };
    use agent_ui::TerminalId;
    use fs::FakeFs;
    use gpui::{Modifiers, TestAppContext, VisualTestContext};
    use project::Project;
    use settings::SettingsStore;
    use std::rc::Rc;
    use thread_board::StepState;

    struct Dock {
        workspace: Entity<Workspace>,
        panel: Entity<ReviewPanel>,
        github: Arc<FakeGitHub>,
    }

    async fn open_dock<'a>(review: &FixtureReview, cx: &'a mut TestAppContext) -> (Dock, &'a mut VisualTestContext) {
        let github = Arc::new(review.github());
        let threads = Rc::new(FakeAgentThreads::default());
        cx.update(|cx| {
            let settings = SettingsStore::test(cx);
            cx.set_global(settings);
            theme_settings::init(theme::LoadThemes::JustBase, cx);
            editor::init(cx);
            cx.set_global(GlobalGitHub(github.clone()));
            cx.set_global(GlobalAgentThreads(threads));
        });
        let fs = FakeFs::new(cx.executor());
        fs.insert_tree(&review.worktree, serde_json::json!({})).await;
        let project = Project::test(fs, [review.worktree.as_path()], cx).await;
        let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::test_new(project, window, cx));
        let panel = workspace.update_in(cx, |workspace, window, cx| {
            let panel = add_review_panel(workspace, window, cx);
            workspace.open_panel::<ReviewPanel>(window, cx);
            panel
        });
        cx.run_until_parked();
        (Dock { workspace, panel, github }, cx)
    }

    fn poll(cx: &mut VisualTestContext) {
        cx.executor().advance_clock(POLL_INTERVAL);
        cx.run_until_parked();
    }

    fn click(selector: &'static str, cx: &mut VisualTestContext) {
        let bounds = cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("no {selector} shows"));
        cx.simulate_click(bounds.center(), Modifiers::none());
        cx.run_until_parked();
    }

    fn shows(selector: &'static str, cx: &mut VisualTestContext) -> bool {
        cx.debug_bounds(selector).is_some()
    }

    /// The thread that the fake agent threads gave the review started
    /// `index`th: 1 Acceptance test, 2 Guided review, 3 Agent review.
    fn thread(index: usize) -> TerminalId {
        TerminalId::from_key_string(&format!("fa4e0000-0000-4000-8000-{index:012}")).unwrap()
    }

    /// The tab and the status line of the active empty review tab.
    fn active_empty_tab(dock: &Dock, cx: &mut VisualTestContext) -> Option<(ReviewTab, String)> {
        dock.workspace.read_with(cx, |workspace, cx| {
            let view = workspace.active_item(cx)?.downcast::<ReviewTabEmpty>()?;
            let view = view.read(cx);
            Some((view.tab(), view.content().status.line.clone()))
        })
    }

    #[gpui::test]
    async fn while_the_reviews_run_the_dock_says_so_and_each_row_opens_its_tab_naming_the_row_step(
        cx: &mut TestAppContext,
    ) {
        let Some(review) = FixtureReview::load("pr-47233").unwrap() else {
            eprintln!("skipped: zed8/review-cycle/fixtures is missing");
            return;
        };
        let review = review.without_reviews().unwrap();
        let _data = review.use_data();
        let (dock, cx) = open_dock(&review, cx).await;
        assert!(shows("dock-empty", cx), "the dock with no review says so");
        click("dock-start-review", cx);
        poll(cx);

        assert!(shows("dock-empty", cx), "the reviews run with an empty draft");
        assert!(shows("draft-add", cx), "+ Add works while the reviews run");
        assert!(!shows("draft-send", cx), "nothing to send yet");

        for (index, tab, title) in [
            (3, ReviewTab::Findings, "Agent review"),
            (1, ReviewTab::AcceptanceTest, "Acceptance test"),
            (2, ReviewTab::Guide, "Guided review"),
        ] {
            let row = cx
                .update(|_, cx| thread_board::review_row(thread(index), cx))
                .expect("the row of the review");
            let step = row
                .steps
                .iter()
                .find(|step| step.state == StepState::Running)
                .map(|step| step.label.to_string())
                .expect("a running step");
            dock.panel.update_in(cx, |panel, window, cx| {
                panel.open_result(&thread(index).to_key_string(), window, cx)
            });
            cx.run_until_parked();
            assert_eq!(
                active_empty_tab(&dock, cx),
                Some((tab, format!("{title} is running: {step}")))
            );
        }
    }

    #[gpui::test]
    async fn the_empty_acceptance_test_tab_turns_into_the_cases_when_the_results_come(cx: &mut TestAppContext) {
        let Some(review) = FixtureReview::load("pr-47233").unwrap() else {
            eprintln!("skipped: zed8/review-cycle/fixtures is missing");
            return;
        };
        let review = review.without_reviews().unwrap();
        let _data = review.use_data();
        let (dock, cx) = open_dock(&review, cx).await;
        click("dock-start-review", cx);
        poll(cx);
        dock.panel.update_in(cx, |panel, window, cx| {
            panel.open_result(&thread(1).to_key_string(), window, cx)
        });
        cx.run_until_parked();
        assert!(matches!(active_empty_tab(&dock, cx), Some((ReviewTab::AcceptanceTest, _))));

        let source = crate::test_support::fixtures_dir()
            .unwrap()
            .join("n8n-reviews/pr-47233/acceptance-test/results.json");
        let target = review.review_dir().join("acceptance-test");
        std::fs::create_dir_all(&target).unwrap();
        std::fs::copy(source, target.join("results.json")).unwrap();
        poll(cx);

        let active = dock.workspace.read_with(cx, |workspace, cx| {
            workspace
                .active_item(cx)
                .and_then(|item| item.downcast::<crate::manual_test_view::ManualTestView>())
                .is_some()
        });
        assert!(active, "the Acceptance test tab with its cases opens in place of the empty tab");
        let empty_tabs = dock
            .workspace
            .read_with(cx, |workspace, cx| workspace.items_of_type::<ReviewTabEmpty>(cx).count());
        assert_eq!(empty_tabs, 0);
    }

    #[gpui::test]
    async fn reviews_that_found_nothing_offer_approve_on_github_which_posts_an_approval(cx: &mut TestAppContext) {
        let Some(review) = FixtureReview::load("pr-47233").unwrap() else {
            eprintln!("skipped: zed8/review-cycle/fixtures is missing");
            return;
        };
        let review = review.with_nothing_found().unwrap();
        let _data = review.use_data();
        let (dock, cx) = open_dock(&review, cx).await;
        assert!(shows("dock-empty", cx), "Nothing to post");
        assert!(!shows("draft-send", cx), "only Approve on GitHub");

        click("draft-approve", cx);
        let posts: Vec<_> = dock
            .github
            .calls()
            .into_iter()
            .filter_map(|call| match call {
                GitHubCall::Post { endpoint, body } => Some((endpoint, body)),
                GitHubCall::Comment { .. } => None,
            })
            .collect();
        assert_eq!(posts.len(), 1, "one review: {posts:?}");
        assert_eq!(posts[0].0, "repos/{owner}/{repo}/pulls/47233/reviews");
        assert_eq!(posts[0].1["event"], "APPROVE");
        assert!(!shows("draft-approve", cx), "the approval went out");
    }

    #[gpui::test]
    async fn the_findings_tab_with_nothing_above_the_floor_shows_below_the_floor_in_the_dock(
        cx: &mut TestAppContext,
    ) {
        let Some(review) = FixtureReview::load("pr-47233").unwrap() else {
            eprintln!("skipped: zed8/review-cycle/fixtures is missing");
            return;
        };
        let review = review.with_nothing_found().unwrap();
        let _data = review.use_data();
        let (dock, cx) = open_dock(&review, cx).await;
        dock.panel.update_in(cx, |panel, window, cx| {
            panel.request_open(crate::OpenReview::Findings, window, cx)
        });
        cx.run_until_parked();
        assert_eq!(
            active_empty_tab(&dock, cx),
            Some((ReviewTab::Findings, "Done: no High or Critical findings".to_string()))
        );
        assert!(!shows("draft-row-agent:gr-03", cx), "below the floor starts collapsed");
        click("review-tab-empty-0", cx);
        assert!(shows("draft-row-agent:gr-03", cx), "Show below the floor opens the section in the dock");
    }
}

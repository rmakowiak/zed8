//! The Review dock panel: the PR of the current branch and your review draft.
//! The review threads and their result tabs open from the threads sidebar.

use crate::{
    actions::{self, ReviewAction},
    chapter_view::{ChapterDiffView, ChapterIntro, ChapterKey, ChapterNavEvent},
    guide_view::GuideView,
    findings::{self, AnnotationsResponse},
    manual_test_view::{ManualTestEvent, ManualTestView, PrComment},
    guide,
    panel_state::{PanelState, announce_roots, load_state},
    session::Session,
    spec_view::SpecReviewView,
    start,
};
use editor::{EditorEvent, actions::SendReviewToAgent};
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
use ui::{
    ContextMenu, IconPosition, PopoverMenu, TintColor,
    Tooltip, prelude::*,
};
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

/// The `pid` of `AgentFiles` read from a finished review's saved findings.
const SAVED_FINDINGS: i32 = -1;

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

#[derive(Clone)]
pub(crate) struct CodeSent {
    pub message: String,
    pub approved: bool,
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

    /// Unsent inline comments in the open chapter tab.
    comment_count: usize,
    /// Code review feedback sent from Zed, until the next session starts.
    code_sent: Option<CodeSent>,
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
    handled_first_gates: bool,
    _chapter_subscriptions: Vec<Subscription>,
    /// Post to PR of the open Acceptance test results tab.
    _results_subscription: Option<Subscription>,
    /// The files of the agent review's gate 2 session, with its findings.
    agent_files: Option<AgentFiles>,
    /// Loads `agent_files` for the session with this pid.
    _agent_files_load: Option<(i32, Task<()>)>,
    /// The review draft and its composer.
    draft: draft::DraftUi,
    _poll: Task<()>,
    _open_result_requests: Subscription,
}

/// Every changed file of the PR with the agent review's findings on it,
/// files with findings first.
struct AgentFiles {
    pid: i32,
    diffs: Vec<guide::GuideDiff>,
    general: usize,
    loaded_at: Instant,
}

/// `agent-review` posts the findings a few seconds after its session starts,
/// so the panel reads them again while gate 2 waits.
const AGENT_FILES_RELOAD: Duration = Duration::from_secs(10);


/// The state of the guided review session, for its Send feedback and
/// Approve bar in the panel and in the chapter tab.
pub(crate) struct GuidedStatus {
    pub text: String,
    pub color: Color,
    pub has_session: bool,
}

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
                    if session_pid(&state).is_some() && session_pid(&state) != session_pid(&this.state) {
                        this.code_sent = None;
                    }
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
        Self {
            workspace: workspace_handle,
            http,
            github,
            focus_handle: cx.focus_handle(),
            position: DockPosition::Right,
            state: PanelState::default(),
            selected: None,
            expanded: HashSet::default(),
            comment_count: 0,
            code_sent: None,
            chosen_session: None,
            chosen_thread: None,
            known_gates: HashSet::default(),
            handled_first_gates: false,
            _chapter_subscriptions: Vec::new(),
            _results_subscription: None,
            agent_files: None,
            _agent_files_load: None,
            draft: Default::default(),
            pending_open: None,
            _poll: poll,
            _open_result_requests: open_result_requests,
        }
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
        let now_reviewed = *flag;
        guide.envelope.reviewed = reviewed.clone();
        let guide_id = guide.id.clone();
        cx.notify();
        if let Some(workspace) = self.workspace.upgrade() {
            let views: Vec<Entity<ChapterDiffView>> = workspace
                .read(cx)
                .items_of_type::<ChapterDiffView>(cx)
                .filter(|view| {
                    let key = view.read(cx).key();
                    key.guide_id == guide_id && key.chapter == chapter
                })
                .collect();
            for view in views {
                view.update(cx, |view, cx| view.set_reviewed(now_reviewed, cx));
            }
        }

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
        self.refresh_guide_tab(cx);
    }

    fn approve(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(session) = self.session().cloned() else {
            return;
        };
        let http = self.http.clone();
        let workspace = self.workspace.clone();
        cx.spawn_in(window, async move |this, cx| {
            let body = serde_json::json!({ "approved": true, "feedback": "", "annotations": [] });
            let result =
                crate::client::send_json(&http, Method::POST, &format!("{}/api/feedback", session.url), &body).await;
            let message = match &result {
                Ok(()) => "Approved. Plannotator told Claude.".to_string(),
                Err(error) => format!("Approve failed: {error}"),
            };
            if result.is_ok() {
                this.update(cx, |this, cx| {
                    let at = chrono::Local::now().format("%H:%M");
                    this.mark_code_sent(CodeSent { message: format!("Approved at {at}"), approved: true }, cx)
                })
                .log_err();
            }
            workspace
                .update(cx, |workspace, cx| crate::show_toast(workspace, message, cx))
                .log_err();
        })
        .detach();
    }

    /// Opens the chapter's diff tab, or switches to it, and scrolls to `file`.
    fn show_chapter(
        &mut self,
        chapter: usize,
        file: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(guide), Some(root)) = (self.state.guide.as_ref(), self.state.roots.first()) else {
            return;
        };
        let Some(section) = guide.envelope.guide.sections.get(chapter) else {
            return;
        };
        let key = ChapterKey {
            guide_id: guide.id.clone(),
            chapter,
        };
        let title = format!("{}. {}", chapter + 1, section.title);
        let intro = ChapterIntro {
            index: chapter,
            count: guide.envelope.guide.sections.len(),
            title: section.title.clone(),
            overview: section.overview.clone(),
            reviewed: guide.is_reviewed(chapter),
        };
        let diffs = section.diffs.clone();
        let base = guide
            .envelope
            .review
            .as_ref()
            .and_then(|review| review.base.clone())
            .unwrap_or_else(|| "origin/master".to_string());
        let root = root.clone();
        self.selected = Some(chapter);
        self.expanded.insert(chapter);
        let panel = cx.weak_entity();
        let reused = self
            .workspace
            .update(cx, |workspace, cx| {
                let existing = workspace
                    .items_of_type::<ChapterDiffView>(cx)
                    .find(|view| view.read(cx).key() == &key);
                if let Some(view) = existing {
                    workspace.activate_item(&view, true, true, window, cx);
                    if let Some(file) = file {
                        view.update(cx, |view, cx| view.scroll_to_file(&file, window, cx));
                    }
                    return Some(view);
                }
                let open = ChapterDiffView::open(key, title, intro, root, base, diffs, workspace, window, cx);
                cx.spawn_in(window, async move |_, cx| {
                    let view = open.await?;
                    panel.update_in(cx, |panel, window, cx| panel.watch_chapter(&view, window, cx))?;
                    if let Some(file) = file {
                        view.update_in(cx, |view, window, cx| view.scroll_to_file(&file, window, cx))?;
                    }
                    anyhow::Ok(())
                })
                .detach_and_log_err(cx);
                None
            })
            .log_err()
            .flatten();
        // Outside the workspace update: this panel is already being updated here.
        if let Some(view) = reused {
            self.watch_chapter(&view, window, cx);
        }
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

    /// Code review feedback left Zed. The panel shows it until a new session.
    pub(crate) fn mark_code_sent(&mut self, sent: CodeSent, cx: &mut Context<Self>) {
        self.code_sent = Some(sent);
        cx.notify();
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

    /// Keeps the Send feedback count in step with the open chapter tab, and
    /// follows its Previous, Next and Mark reviewed buttons.
    fn watch_chapter(&mut self, view: &Entity<ChapterDiffView>, window: &mut Window, cx: &mut Context<Self>) {
        self.comment_count = view.read(cx).review_comment_count(cx);
        self._chapter_subscriptions = vec![
            cx.subscribe(view, |this, _, event: &EditorEvent, cx| {
                if let EditorEvent::ReviewCommentsChanged { total_count } = event {
                    this.comment_count = *total_count;
                    cx.notify();
                }
            }),
            cx.subscribe_in(view, window, |this, _, event: &ChapterNavEvent, window, cx| match event {
                ChapterNavEvent::Show(chapter) => this.show_chapter(*chapter, None, window, cx),
                ChapterNavEvent::ToggleReviewed(chapter) => this.toggle_reviewed(*chapter, cx),
                ChapterNavEvent::SendFeedback => window.dispatch_action(SendReviewToAgent.boxed_clone(), cx),
                ChapterNavEvent::Approve => this.approve(window, cx),
                // Every tab's draft events go through `watch_draft_tabs`.
                ChapterNavEvent::Draft(_) => {}
            }),
        ];
        let panel = cx.entity();
        view.update(cx, |view, cx| view.follow_panel(&panel, cx));
        cx.notify();
    }

    /// Tells the threads sidebar the row of each review thread and the PR of the worktree.
    fn report_review_rows(&self, cx: &mut Context<Self>) {
        thread_board::set_review_rows(cx.entity_id(), crate::review_state::review_rows(&self.state), cx);
        thread_board::set_worktree_pr(
            cx.entity_id(),
            self.state.roots.clone(),
            crate::review_state::worktree_pr(&self.state),
            cx,
        );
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
        let active = agent_panel.as_ref().and_then(|panel| panel.read(cx).active_terminal_id());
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

    /// Opens the whole PR with the findings of the agent review, or switches to it.
    fn open_findings(&mut self, session: Session, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.state.roots.first().cloned() else {
            return;
        };
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };
        let existing = workspace
            .read(cx)
            .items_of_type::<ChapterDiffView>(cx)
            .find(|view| view.read(cx).findings_session_pid() == Some(session.pid));
        // A tab opened before `agent-review` posted the findings stays empty:
        // it opens again with them.
        let stale = existing.as_ref().is_some_and(|view| {
            view.read(cx).findings_counts(cx).is_some_and(|(count, _)| count == 0)
                && self.agent_files.as_ref().is_some_and(|files| {
                    files.pid == session.pid
                        && files.general + files.diffs.iter().map(|diff| diff.notes.len()).sum::<usize>() > 0
                })
        });
        if stale && let Some(view) = existing.clone() {
            workspace.update(cx, |workspace, cx| crate::close_items(workspace, vec![view], window, cx));
        }
        if let Some(view) = existing.filter(|_| !stale) {
            workspace.update(cx, |workspace, cx| workspace.activate_item(&view, true, true, window, cx));
            return;
        }
        let base = match self.state.pr.as_ref().map(|pr| pr.base_ref_name.as_str()) {
            Some(base) if !base.is_empty() => format!("origin/{base}"),
            _ => "origin/master".to_string(),
        };
        let title = match &self.state.pr {
            Some(pr) => format!("Findings · PR #{}", pr.number),
            None => "Findings".to_string(),
        };
        let http = self.http.clone();
        cx.spawn_in(window, async move |this, cx| {
            let url = format!("{}/api/external-annotations", session.url);
            let annotations = crate::client::get_json::<AnnotationsResponse>(&http, &url).await?.annotations;
            let files = cx
                .background_executor()
                .spawn({
                    let root = root.clone();
                    let base = base.clone();
                    async move { findings::changed_files(&root, &base) }
                })
                .await?;
            let annotations = crate::review_state::above_the_floor(&annotations);
            let (diffs, general) = findings::split(&annotations, &files);
            let key = ChapterKey { guide_id: format!("findings-{}", session.pid), chapter: 0 };
            let intro = ChapterIntro {
                index: 0,
                count: 1,
                title: title.clone(),
                overview: String::new(),
                reviewed: false,
            };
            let task = workspace.update_in(cx, |workspace, window, cx| {
                ChapterDiffView::open(key, title, intro, root.clone(), base, diffs, workspace, window, cx)
            })?;
            let view = task.await?;
            view.update_in(cx, |view, window, cx| {
                view.set_findings(Some(session), http, None, Vec::new(), general, window, cx);
            })?;
            // The poll would subscribe too late for an answer in its first seconds.
            this.update_in(cx, |this, window, cx| this.watch_draft_tabs(window, cx))?;
            anyhow::Ok(())
        })
        .detach_and_log_err(cx);
    }

    /// Loads the files and findings of a new gate 2 session, so that a findings
    /// tab opened before they were posted opens again with them.
    fn load_agent_files(&mut self, cx: &mut Context<Self>) {
        let Some(session) = self.findings_session(&self.claude_terminals(cx)) else {
            self.load_saved_agent_files(cx);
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
        let Some(root) = self.state.roots.first().cloned() else {
            return;
        };
        let base = self.findings_base();
        let http = self.http.clone();
        let pid = session.pid;
        let task = cx.spawn(async move |this, cx| {
            let url = format!("{}/api/external-annotations", session.url);
            let result = async {
                let annotations = crate::client::get_json::<AnnotationsResponse>(&http, &url).await?.annotations;
                let files = cx
                    .background_executor()
                    .spawn(async move { findings::changed_files(&root, &base) })
                    .await?;
                anyhow::Ok(findings::split(&annotations, &files))
            }
            .await;
            this.update(cx, |this, cx| {
                this._agent_files_load = None;
                match result {
                    Ok((diffs, general)) => {
                        this.agent_files = Some(AgentFiles { pid, diffs, general: general.len(), loaded_at: Instant::now() });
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

    /// The files and findings of a finished agent review, from its saved
    /// findings. `pid` -1 marks them.
    fn load_saved_agent_files(&mut self, cx: &mut Context<Self>) {
        let Some(saved) = self.state.agent_saved.clone().filter(|saved| !saved.findings.is_empty()) else {
            self.agent_files = None;
            self._agent_files_load = None;
            return;
        };
        let count = saved.findings.len();
        let loaded = self.agent_files.as_ref().is_some_and(|files| {
            files.pid == SAVED_FINDINGS
                && files.diffs.iter().map(|diff| diff.notes.len()).sum::<usize>() + files.general == count
        });
        let loading = self._agent_files_load.as_ref().is_some_and(|(pid, _)| *pid == SAVED_FINDINGS);
        if loaded || loading {
            return;
        }
        let Some(root) = self.state.roots.first().cloned() else {
            return;
        };
        let base = self.findings_base();
        let task = cx.spawn(async move |this, cx| {
            let files = cx
                .background_executor()
                .spawn(async move { findings::changed_files(&root, &base) })
                .await;
            this.update(cx, |this, cx| {
                this._agent_files_load = None;
                match files {
                    Ok(files) => {
                        let (diffs, general) = findings::split(&saved.findings, &files);
                        this.agent_files =
                            Some(AgentFiles { pid: SAVED_FINDINGS, diffs, general: general.len(), loaded_at: Instant::now() });
                    }
                    Err(error) => log::warn!("plannotator: cannot list the changed files: {error:#}"),
                }
                cx.notify();
            })
            .log_err();
        });
        self._agent_files_load = Some((SAVED_FINDINGS, task));
    }

    /// Opens the saved findings of a finished agent review in a findings tab.
    fn open_saved_findings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(root), Some(workspace), Some(saved)) =
            (self.state.roots.first().cloned(), self.workspace.upgrade(), self.state.agent_saved.clone())
        else {
            return;
        };
        let pr = self.state.pr.as_ref().map(|pr| pr.number).unwrap_or_default();
        let key = ChapterKey { guide_id: format!("findings-saved-{pr}"), chapter: 0 };
        let existing = workspace.read(cx).items_of_type::<ChapterDiffView>(cx).find(|view| view.read(cx).key() == &key);
        if let Some(view) = existing {
            workspace.update(cx, |workspace, cx| workspace.activate_item(&view, true, true, window, cx));
            return;
        }
        let base = self.findings_base();
        let title = format!("Findings · PR #{pr}");
        let http = self.http.clone();
        cx.spawn_in(window, async move |this, cx| {
            let files = cx
                .background_executor()
                .spawn({
                    let root = root.clone();
                    let base = base.clone();
                    async move { findings::changed_files(&root, &base) }
                })
                .await?;
            let overview = crate::review_state::saved_findings_overview(&saved);
            let (diffs, general) = findings::split(&overview.findings, &files);
            let intro = ChapterIntro { index: 0, count: 1, title: title.clone(), overview: String::new(), reviewed: false };
            let task = workspace.update_in(cx, |workspace, window, cx| {
                ChapterDiffView::open(key, title, intro, root.clone(), base, diffs, workspace, window, cx)
            })?;
            let view = task.await?;
            view.update_in(cx, |view, window, cx| {
                view.set_findings(None, http, overview.summary, overview.facts, general, window, cx);
            })?;
            // A tick right after the tab opens must reach the draft, before the next poll.
            this.update_in(cx, |this, window, cx| this.watch_draft_tabs(window, cx))?;
            anyhow::Ok(())
        })
        .detach_and_log_err(cx);
    }

    /// Opens the result tab of the review thread `terminal_id` in the editor
    /// pane, or focuses it when it is open. The right dock does not change.
    pub(crate) fn open_result(&mut self, terminal_id: &str, window: &mut Window, cx: &mut Context<Self>) {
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
        match target {
            crate::OpenReview::Findings => match self.findings_session(&self.claude_terminals(cx)) {
                Some(session) => self.open_findings(session, window, cx),
                None => self.open_saved_findings(window, cx),
            },
            crate::OpenReview::AcceptanceTest => self.open_results(window, cx),
            crate::OpenReview::Guide => self.open_guide(window, cx),
            crate::OpenReview::GuideChapter(chapter) => self.show_chapter(chapter, None, window, cx),
            crate::OpenReview::Draft => self.open_draft_tab(window, cx),
            crate::OpenReview::RunAgentReview => self.start_action(ReviewAction::AgentReview, window, cx),
            crate::OpenReview::RunManualTest => self.start_action(ReviewAction::ManualTest, window, cx),
            crate::OpenReview::RunAll => self.start_review(window, cx),
            crate::OpenReview::Panel => {}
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

    /// Gives an open Guide tab the guide as it is now: its read chapters,
    /// your notes and the findings on its parts.
    fn refresh_guide_tab(&self, cx: &mut Context<Self>) {
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };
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

    fn findings_base(&self) -> String {
        match self.state.pr.as_ref().map(|pr| pr.base_ref_name.as_str()) {
            Some(base) if !base.is_empty() => format!("origin/{base}"),
            _ => "origin/master".to_string(),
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
                }
            }));
        }
        cx.notify();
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

    /// Instead of the PR: the branch, and a Create PR button that starts a
    /// Claude thread with that name.
    fn render_no_pr(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let branch = self.state.branch.clone()?;
        if self.state.pr.is_some() || matches!(branch.as_str(), "HEAD" | "main" | "master") {
            return None;
        }
        let colors = cx.theme().colors().clone();
        let (ahead, pushed) = self.state.branch_ahead.unwrap_or((0, false));
        let ticket = actions::ticket_in_branch(&branch);
        let terminals = self.claude_terminals(cx);
        let thread = self.state.actions.threads.get(actions::CREATE_PR_KEY).and_then(|id| {
            terminals
                .iter()
                .find(|terminal| terminal.thread_id.is_some_and(|thread| thread.to_key_string() == *id))
                .cloned()
        });
        let mut meta = format!("{ahead} commits ahead of master");
        meta.push_str(if pushed { " · pushed" } else { " · not pushed" });
        if let Some(ticket) = &ticket {
            meta.push_str(&format!(" · {ticket}"));
        }
        Some(
            v_flex()
                .m_3()
                .p_3()
                .gap_2()
                .items_center()
                .rounded_md()
                .border_1()
                .border_dashed()
                .border_color(colors.border)
                .child(Icon::new(IconName::GitBranch).size(IconSize::Medium).color(Color::Muted))
                .child(Label::new("No pull request for this branch").weight(FontWeight::SEMIBOLD))
                .child(
                    Label::new("Agent review and Guided review need a PR on GitHub. Acceptance test runs on the local branch.")
                        .size(LabelSize::Small)
                        .color(Color::Muted),
                )
                .child(
                    v_flex()
                        .w_full()
                        .p_1p5()
                        .rounded_sm()
                        .bg(colors.element_background)
                        .child(Label::new(branch).size(LabelSize::Small).buffer_font(cx))
                        .child(Label::new(meta).size(LabelSize::Small).color(Color::Muted)),
                )
                .map(|card| match thread {
                    Some(thread) => card.child(Self::render_thread_label("create-pr-thread", Some(&thread), cx)),
                    None => card.child(
                        Button::new("create-pr", "Create PR")
                            .style(ButtonStyle::Filled)
                            .tooltip(Tooltip::text("Starts the Claude thread “Create PR”. It asks before it opens the PR."))
                            .on_click(cx.listener(|this, _, window, cx| this.start_create_pr(window, cx))),
                    ),
                }),
        )
    }

    /// The dock of a PR with no review yet: what Start review does, and its
    /// button.
    fn render_start_review(&self, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .flex_1()
            .min_h_0()
            .items_center()
            .justify_center()
            .gap(DynamicSpacing::Base12.rems(cx))
            .px(DynamicSpacing::Base24.rems(cx))
            .child(
                Icon::new(IconName::MagnifyingGlass)
                    .size(IconSize::Custom(rems(2.)))
                    .color(Color::Placeholder),
            )
            .child(Label::new("No review of this PR yet").weight(FontWeight::MEDIUM))
            .child(
                div().text_center().child(
                    Label::new(
                        "Start review runs the agent review, the acceptance test and the guided review, \
                         each in its own thread. Their rows show in the sidebar, and their results fill this draft.",
                    )
                    .size(LabelSize::Small)
                    .color(Color::Muted),
                ),
            )
            .child(
                div().debug_selector(|| "dock-start-review".into()).child(
                    Button::new("dock-start-review", "Start review")
                        .style(ButtonStyle::Tinted(TintColor::Accent))
                        .size(ButtonSize::Medium)
                        .start_icon(Icon::new(IconName::PlayFilled).size(IconSize::XSmall))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.request_open(crate::OpenReview::RunAll, window, cx)
                        })),
                ),
            )
    }

    fn render_header(&self, cx: &mut Context<Self>) -> AnyElement {
        let mismatch = self.head_mismatch().filter(|_| self.state.rounds.is_empty());
        if let Some(header) = crate::review_state::dock_header(&self.state) {
            return header::DockHeaderBar::new(header).head_mismatch(mismatch).into_any_element();
        }
        let branch = self.state.branch.clone().unwrap_or_default();
        v_flex()
            .w_full()
            .flex_none()
            .p_2()
            .gap_1()
            .border_b_1()
            .border_color(cx.theme().colors().border_variant)
            .child(Label::new("Review").weight(FontWeight::SEMIBOLD))
            .when(!branch.is_empty(), |header| {
                header.child(
                    h_flex()
                        .gap_1()
                        .child(Icon::new(IconName::GitBranch).size(IconSize::XSmall).color(Color::Muted))
                        .child(Label::new(branch).size(LabelSize::Small).color(Color::Muted)),
                )
            })
            .into_any_element()
    }

    /// The PR head commit when it differs from the local HEAD.
    fn head_mismatch(&self) -> Option<String> {
        let pr = self.state.pr.as_ref()?;
        let head = self.state.head.as_ref()?;
        (&pr.head_ref_oid != head).then(|| pr.head_ref_oid.clone())
    }

    /// The guided review session and what was sent to it.
    pub(crate) fn guided_status(&self, cx: &App) -> GuidedStatus {
        let terminals = self.claude_terminals(cx);
        let session = self.session();
        let busy = session
            .and_then(|session| terminals.iter().find(|terminal| terminal.owns(session)))
            .or_else(|| start::pick_terminal(&terminals, None, self.chosen_thread))
            .is_some_and(|thread| thread.busy);
        let code_sent = self.code_sent.as_ref().filter(|_| session.is_none());
        let (color, text) = match (code_sent, session) {
            (Some(sent), _) if sent.approved => (Color::Success, sent.message.clone()),
            (Some(sent), _) if busy => (Color::Accent, format!("{}. Claude is working on it.", sent.message)),
            (Some(sent), _) => (Color::Accent, format!("{}. Claude has it.", sent.message)),
            (None, Some(_)) => (Color::Warning, "Waits on you".to_string()),
            (None, None) => (Color::Muted, "No review session".to_string()),
        };
        GuidedStatus { text, color, has_session: session.is_some() }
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
            .child(self.render_header(cx));
        if crate::review_state::shows_start_review(&self.state) {
            return panel.child(self.render_start_review(cx));
        }
        let composer = self.render_composer(window, cx);
        panel
            .child(
                v_flex()
                    .id("plannotator-review-body")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .children(self.render_round_status().map(|line| div().px_2().py_1p5().child(line)))
                    .children(self.render_draft_sections(cx))
                    .children(self.render_no_pr(cx)),
            )
            .children(composer)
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
            let Some(chapter) = item.downcast::<ChapterDiffView>() else {
                return Some(Tab::Other);
            };
            let key = chapter.read(cx).key();
            Some(if key.is_findings() {
                Tab::Findings
            } else {
                Tab::Chapter(key.chapter)
            })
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

    #[gpui::test]
    async fn the_findings_tab_shows_the_summary_the_facts_and_each_high_finding_with_its_tick(
        cx: &mut TestAppContext,
    ) {
        let Some(review) = FixtureReview::load("pr-47233").unwrap() else {
            eprintln!("skipped: zed8/review-cycle/fixtures is missing");
            return;
        };
        review.set_action_thread(ReviewAction::AgentReview, AGENT_REVIEW).unwrap();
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

        click_row(&workspace, AGENT_REVIEW, cx);
        let view = workspace
            .read_with(cx, |workspace, cx| workspace.active_item(cx)?.downcast::<ChapterDiffView>())
            .expect("the findings tab");
        let (has_summary, labels) = view.read_with(cx, |view, _| {
            let (has_summary, facts) = view.findings_overview().expect("findings mode");
            (has_summary, facts.iter().map(|fact| fact.label).collect::<Vec<_>>())
        });
        assert!(has_summary, "the review summary shows on top");
        assert_eq!(labels, vec!["Blast radius", "Requirements", "Below the floor", "For you"]);
        // Three High findings: the "For you" note and the Medium ones are not findings here.
        assert_eq!(view.read_with(cx, |view, cx| view.findings_counts(cx)), Some((3, 0)));

        view.update(cx, |view, cx| view.toggle_finding_in_draft(1, cx));
        cx.run_until_parked();
        assert_eq!(view.read_with(cx, |view, cx| view.findings_counts(cx)), Some((3, 1)));
        let draft_keys = panel.read_with(cx, |panel, _| {
            panel
                .open_round()
                .map(|round| {
                    round
                        .items
                        .iter()
                        .filter(|item| item.key.starts_with("agent:"))
                        .map(|item| item.key.clone())
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default()
        });
        // The failed acceptance cases are in the draft by default; no finding is.
        assert_eq!(draft_keys, vec!["agent:br-01".to_string()], "only the ticked finding is in the draft");

        view.update(cx, |view, cx| view.toggle_finding_in_draft(1, cx));
        cx.run_until_parked();
        assert_eq!(view.read_with(cx, |view, cx| view.findings_counts(cx)), Some((3, 0)));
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

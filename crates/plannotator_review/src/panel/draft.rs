//! The review draft in the Review panel: the composer pinned at the bottom,
//! and the round line. See
//! `zed8/REVIEW_FLOW.md`.

use super::*;
use crate::{
    findings_view::DraftChange,
    draft_view::DraftView,
    review_round::{
        self, Block, Decision, Destination, GuardContext, Round, RoundState, Source,
    },
    review_send,
};
use editor::Editor;
use gpui::Div;
use ui::ButtonLike;

/// The summary editor of the open round.
pub(crate) struct SummaryEditor {
    round: u32,
    editor: Entity<Editor>,
    _subscription: Subscription,
}

/// What the panel keeps for the review draft.
#[derive(Default)]
pub(crate) struct DraftUi {
    pub sending: Option<Task<()>>,
    pub summary: Option<SummaryEditor>,
    pub summary_save: Option<Task<()>>,
    /// The menu of "+ Add" in the dock.
    pub add_menu: PopoverMenuHandle<ContextMenu>,
    /// Draft events of every chapter and findings tab, by tab.
    pub tab_subscriptions: HashMap<EntityId, Subscription>,
    /// Sections of the draft list that you opened or closed.
    pub section_open: HashMap<crate::review_state::DraftSectionKind, bool>,
}

fn local_time(rfc3339: &str) -> String {
    chrono::DateTime::parse_from_rfc3339(rfc3339)
        .map(|time| time.with_timezone(&chrono::Local).format("%H:%M").to_string())
        .unwrap_or_default()
}

fn short(sha: &str) -> &str {
    &sha[..sha.len().min(7)]
}

impl ReviewPanel {
    /// The round that takes items: the newest one, unless it was sent.
    pub(crate) fn open_round(&self) -> Option<&Round> {
        self.state.rounds.last().filter(|round| round.state != RoundState::Sent)
    }

    fn last_sent(&self) -> Option<&Round> {
        self.state.rounds.iter().rev().find(|round| round.state == RoundState::Sent)
    }

    fn own_pr(&self) -> bool {
        self.state
            .pr
            .as_ref()
            .is_some_and(|pr| !self.state.me.is_empty() && pr.author_login().eq_ignore_ascii_case(&self.state.me))
    }

    fn destination_of(&self, round: Option<&Round>) -> Destination {
        let author = self.state.pr.as_ref().map(|pr| pr.author_login()).unwrap_or_default();
        review_round::destination(author, &self.state.me, round.and_then(|round| round.destination))
    }

    pub(crate) fn toast(&self, message: impl Into<String>, cx: &mut Context<Self>) {
        let message = message.into();
        self.workspace
            .update(cx, |workspace, cx| crate::show_toast(workspace, message, cx))
            .log_err();
    }

    /// After the round went out the draft is read only: says so and
    /// returns true.
    pub(crate) fn refuse_posted_edit(&self, cx: &mut Context<Self>) -> bool {
        let Some(round) = crate::review_state::posted_round(&self.state) else {
            return false;
        };
        let message = match round.destination {
            Some(Destination::Agent) if round.sent.decision.is_none() => {
                format!("Round {} went to the coding agent. The draft is read only.", round.number)
            }
            _ => format!("Round {} is posted. The draft is read only.", round.number),
        };
        self.toast(message, cx);
        true
    }

    /// Changes the open round, or starts the next one, and saves it.
    pub(crate) fn edit_draft(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut Round)) -> bool {
        let (Some(pr), Some(dir)) = (self.state.pr.clone(), self.state.review_dir.clone()) else {
            self.toast("The review draft needs a PR.", cx);
            return false;
        };
        if self.refuse_posted_edit(cx) {
            return false;
        }
        match self.state.rounds.last() {
            Some(round) if round.is_open() => {}
            Some(round) if round.state != RoundState::Sent => {
                let message = format!(
                    "Round {} is {}. Finish it in the Review panel first.",
                    round.number,
                    state_word(round.state)
                );
                self.toast(message, cx);
                return false;
            }
            last => {
                let number = last.map_or(1, |round| round.number + 1);
                self.state.rounds.push(Round::new(pr.number, number, pr.head_ref_oid));
            }
        }
        let Some(round) = self.state.rounds.last_mut() else {
            return false;
        };
        change(round);
        if let Err(error) = review_send::save_round(&dir, round) {
            self.toast(format!("Cannot save the review draft: {error:#}"), cx);
        }
        self.push_draft_keys(cx);
        cx.notify();
        true
    }

    pub(crate) fn apply_draft_change(&mut self, change: &DraftChange, cx: &mut Context<Self>) {
        match change {
            DraftChange::Add(items) => {
                let count = items.len();
                let added = self.edit_draft(cx, |round| {
                    for item in items {
                        round.add(item.clone());
                    }
                });
                if added && items.iter().any(|item| item.source == Source::You) {
                    self.toast(
                        match count {
                            1 => "Added 1 comment to the review draft.".to_string(),
                            count => format!("Added {count} comments to the review draft."),
                        },
                        cx,
                    );
                }
            }
            DraftChange::Remove(key) => {
                self.edit_draft(cx, |round| round.set_ticked(key, false));
            }
        }
    }

    /// Gives every review tab the draft as it is now.
    pub(crate) fn push_draft_keys(&self, cx: &mut Context<Self>) {
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };
        self.refresh_findings_tabs(cx);
        let draft_views: Vec<Entity<DraftView>> = workspace.read(cx).items_of_type::<DraftView>(cx).collect();
        let rounds = self.state.rounds.clone();
        for view in draft_views {
            view.update(cx, |view, cx| view.set_rounds(rounds.clone(), cx));
        }
        self.refresh_results_tab(cx);
        self.refresh_case_tabs(cx);
        self.refresh_finding_tabs(cx);
        self.refresh_guide_tab(cx);
    }

    /// The draft, your text and the git stats of each open Findings tab.
    pub(crate) fn refresh_findings_tabs(&self, cx: &mut Context<Self>) {
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };
        let views: Vec<Entity<FindingsView>> = workspace.read(cx).items_of_type::<FindingsView>(cx).collect();
        for view in views {
            let page = crate::review_state::findings_page(&self.state, view.read(cx).findings());
            view.update(cx, |view, cx| view.set_page(page, cx));
        }
    }

    /// Follows the events of every Findings tab.
    pub(crate) fn watch_draft_tabs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };
        let views: Vec<Entity<FindingsView>> = workspace.read(cx).items_of_type::<FindingsView>(cx).collect();
        let open: HashSet<EntityId> = views.iter().map(|view| view.entity_id()).collect();
        self.draft.tab_subscriptions.retain(|id, _| open.contains(id));
        let mut new_tab = false;
        for view in views {
            if self.draft.tab_subscriptions.contains_key(&view.entity_id()) {
                continue;
            }
            new_tab = true;
            let subscription = cx.subscribe_in(&view, window, |this, _, event: &FindingsEvent, window, cx| match event {
                FindingsEvent::Draft(change) => this.apply_draft_change(change, cx),
                FindingsEvent::Edit(key) => this.open_finding_tab(key, window, cx),
                FindingsEvent::OpenAgentTerminal => this.open_agent_terminal(window, cx),
                FindingsEvent::MarkDone(done) => this.set_marked_done(ReviewAction::AgentReview, *done, cx),
            });
            self.draft.tab_subscriptions.insert(view.entity_id(), subscription);
        }
        if new_tab {
            self.push_draft_keys(cx);
        }
    }

    fn summary_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<Entity<Editor>> {
        let round = self.open_round()?.clone();
        if let Some(summary) = &self.draft.summary
            && summary.round == round.number
        {
            return Some(summary.editor.clone());
        }
        let editor = cx.new(|cx| {
            let mut editor = Editor::auto_height(4, 8, window, cx);
            editor.set_placeholder_text("Summary for the PR author", window, cx);
            editor.set_text(round.summary.clone(), window, cx);
            editor
        });
        let subscription = cx.subscribe(&editor, |this, editor, event: &EditorEvent, cx| {
            if matches!(event, EditorEvent::BufferEdited) {
                let text = editor.read(cx).text(cx);
                // Saves after you stop typing, not on each key.
                this.draft.summary_save = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(Duration::from_millis(400)).await;
                    this.update(cx, |this, cx| {
                        if this.open_round().is_some_and(|round| round.summary != text) {
                            this.edit_draft(cx, |round| round.summary = text);
                        }
                    })
                    .log_err();
                }));
            }
        });
        self.draft.summary = Some(SummaryEditor { round: round.number, editor: editor.clone(), _subscription: subscription });
        Some(editor)
    }

    fn set_decision(&mut self, decision: Decision, cx: &mut Context<Self>) {
        self.edit_draft(cx, |round| round.decision = decision);
    }

    /// The reviews found nothing to post: approves the PR on GitHub with an
    /// empty review.
    fn approve_on_github(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ready = self.edit_draft(cx, |round| {
            round.destination = Some(Destination::GitHub);
            round.decision = Decision::Approve;
        });
        if ready {
            self.send_draft(false, window, cx);
        }
    }

    fn set_destination(&mut self, destination: Destination, cx: &mut Context<Self>) {
        self.edit_draft(cx, |round| {
            round.destination = Some(destination);
            if destination == Destination::Agent {
                round.decision = Decision::Comment;
            }
        });
    }

    fn replace_round(&mut self, round: Round, cx: &mut Context<Self>) {
        match self.state.rounds.iter_mut().find(|existing| existing.number == round.number) {
            Some(existing) => *existing = round,
            None => self.state.rounds.push(round),
        }
        self.push_draft_keys(cx);
        cx.notify();
    }

    /// Sends the open round to its destination, or saves it as pending.
    pub(crate) fn send_draft(&mut self, pending: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.draft.sending.is_some() {
            return;
        }
        let (Some(mut round), Some(pr), Some(dir), Some(root)) = (
            self.open_round().cloned(),
            self.state.pr.clone(),
            self.state.review_dir.clone(),
            self.state.roots.first().cloned(),
        ) else {
            return;
        };
        if let Some(summary) = &self.draft.summary
            && summary.round == round.number
        {
            round.summary = summary.editor.read(cx).text(cx);
        }
        let destination = self.destination_of(Some(&round));
        let context = GuardContext {
            pr_open: pr.is_open(),
            destination,
            gh_attaches: self.github.attaches(),
            own_pr: self.own_pr(),
        };
        if let Err(block) = review_round::guard(&round, &context) {
            self.show_block(block, cx);
            return;
        }
        if destination == Destination::Agent {
            self.send_to_agent(round, &dir, window, cx);
            return;
        }
        round.state = RoundState::Sending;
        self.replace_round(round.clone(), cx);
        let head = pr.head_ref_oid.clone();
        let sent_head = head.clone();
        let base = pr.base_ref_name;
        let github = self.github.clone();
        self.draft.sending = Some(cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    let save_dir = dir.clone();
                    let save = move |round: &Round| {
                        review_send::save_round(&save_dir, round).log_err();
                    };
                    review_send::send_to_github(github.as_ref(), &root, &dir, &head, &base, round, pending, &save)
                })
                .await;
            this.update(cx, |this, cx| {
                this.draft.sending = None;
                let message = match result.state {
                    RoundState::Sent => format!(
                        "Round {} sent to GitHub: {}.",
                        result.number,
                        result.sent.decision.unwrap_or(result.decision).label()
                    ),
                    RoundState::Pending => "Saved as a pending review. Only you see it on GitHub.".to_string(),
                    RoundState::Partial => format!("Partly sent: {}", result.error),
                    _ => format!("Send failed: {}", result.error),
                };
                // The PR info is old now: GitHub dropped your review request.
                this.state.pr_checked_at = None;
                let result = this.keep_sent_head(result, &sent_head);
                this.replace_round(result, cx);
                this.toast(message, cx);
            })
            .log_err();
        }));
        cx.notify();
    }

    fn show_block(&mut self, block: Block, cx: &mut Context<Self>) {
        let message = block.message().to_string();
        self.edit_draft(cx, |round| round.error = message);
    }

    fn send_to_agent(&mut self, mut round: Round, dir: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let path = review_round::round_path(dir, round.number);
        round.state = RoundState::Sending;
        review_send::save_round(dir, &round).log_err();
        let started = self.start_round_action(ReviewAction::Fix, &path, true, window, cx);
        if started {
            round.state = RoundState::Sent;
            round.error.clear();
            round.sent.at = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
            round.sent.thread = ReviewAction::Fix.title().to_string();
            round.sent.thread_id = self.state.actions.thread(ReviewAction::Fix).unwrap_or_default().to_string();
            round.sent.head = self.state.pr.as_ref().map(|pr| pr.head_ref_oid.clone()).unwrap_or_default();
        } else {
            round.state = RoundState::Failed;
            round.error = "Zed cannot open a Claude thread for the fix.".to_string();
        }
        review_send::save_round(dir, &round).log_err();
        self.replace_round(round, cx);
    }

    fn submit_pending(&mut self, cx: &mut Context<Self>) {
        let (Some(round), Some(dir), Some(root)) =
            (self.open_round().cloned(), self.state.review_dir.clone(), self.state.roots.first().cloned())
        else {
            return;
        };
        let github = self.github.clone();
        let sent_head = self.state.pr.as_ref().map(|pr| pr.head_ref_oid.clone()).unwrap_or_default();
        self.draft.sending = Some(cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    let save_dir = dir.clone();
                    let save = move |round: &Round| {
                        review_send::save_round(&save_dir, round).log_err();
                    };
                    review_send::submit_pending(github.as_ref(), &root, &dir, round, &save)
                })
                .await;
            this.update(cx, |this, cx| {
                this.draft.sending = None;
                this.state.pr_checked_at = None;
                let result = this.keep_sent_head(result, &sent_head);
                this.replace_round(result, cx);
            })
            .log_err();
        }));
    }

    /// Keeps the PR head of a round that went out, so the dock shows it read
    /// only until the PR moves.
    fn keep_sent_head(&self, mut round: Round, head: &str) -> Round {
        if round.state == RoundState::Sent && round.sent.head.is_empty() {
            round.sent.head = head.to_string();
            if let Some(dir) = &self.state.review_dir {
                review_send::save_round(dir, &round).log_err();
            }
        }
        round
    }

    /// Opens the fix thread of a round sent to the coding agent.
    pub(crate) fn open_agent_thread(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        let terminal_id = match agent_ui::TerminalId::from_key_string(key) {
            Ok(terminal_id) => terminal_id,
            Err(error) => {
                log::warn!("plannotator: bad thread key {key}: {error:#}");
                self.toast("Zed cannot find the agent thread.", cx);
                return;
            }
        };
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };
        // A terminal that the Agent panel did not load yet comes back from
        // its saved metadata, as a click on its row in the sidebar does.
        let metadata = agent_ui::terminal_thread_metadata_store::TerminalThreadMetadataStore::try_global(cx)
            .and_then(|store| store.read(cx).entry(terminal_id).cloned());
        let opened = workspace.update(cx, |workspace, cx| {
            let agent_panel = workspace.panel::<agent_ui::AgentPanel>(cx)?;
            let opened = agent_panel.update(cx, |panel, cx| match metadata {
                Some(metadata) => {
                    panel.restore_terminal(metadata, true, agent_ui::AgentThreadSource::Sidebar, None, window, cx);
                    true
                }
                None if panel.has_terminal(terminal_id) => {
                    panel.activate_terminal(terminal_id, true, window, cx);
                    true
                }
                None => false,
            });
            opened.then(|| workspace.focus_panel::<agent_ui::AgentPanel>(window, cx))
        });
        if opened.is_none() {
            self.toast("Zed cannot find the agent thread.", cx);
        }
    }

    /// "Agent terminal" in the Findings tab: the terminal of the agent review.
    pub(crate) fn open_agent_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(key) = self.state.actions.thread(ReviewAction::AgentReview).map(str::to_string) else {
            return;
        };
        self.open_agent_thread(&key, window, cx);
    }

    /// The band at the top of the dock, above the PR: whether the review
    /// went out.
    pub(crate) fn render_top_band(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.state.pr.as_ref()?;
        let band = crate::review_state::dock_band(&self.state, &chrono::Local::now().fixed_offset().timezone())?;
        Some(
            div()
                .w_full()
                .flex_none()
                .px(px(7.))
                .pt(px(7.))
                .child(self.render_band(band, cx))
                .into_any_element(),
        )
    }

    /// The band: yellow until the review goes out, green after, with a link
    /// to the review or the agent thread.
    fn render_band(&self, band: crate::review_state::DockBand, cx: &mut Context<Self>) -> AnyElement {
        let color = match band.tone {
            crate::review_state::BandTone::Idle => Color::Placeholder,
            crate::review_state::BandTone::Attention => Color::Warning,
            crate::review_state::BandTone::Done => Color::Success,
        };
        let tint = color.color(cx);
        let link = band.link.map(|link| {
            div().flex_none().debug_selector(|| "dock-band-link".into()).child(
                Button::new("dock-band-link", link.label())
                    .style(ButtonStyle::Outlined)
                    .size(ButtonSize::Compact)
                    .label_size(LabelSize::Small)
                    .end_icon(Icon::new(IconName::ArrowUpRight).size(IconSize::XSmall))
                    .on_click(cx.listener(move |this, _, window, cx| match &link {
                        crate::review_state::BandLink::GitHubReview(url) => cx.open_url(url),
                        crate::review_state::BandLink::AgentThread(key) => this.open_agent_thread(key, window, cx),
                    })),
            )
        });
        h_flex()
            .debug_selector(|| "dock-band".into())
            .w_full()
            .gap(px(7.))
            .px(px(7.))
            .py(px(5.25))
            .rounded_sm()
            .border_1()
            .border_color(tint.opacity(0.33))
            .bg(tint.opacity(0.1))
            .child(div().flex_none().size(px(7.)).rounded_full().bg(tint))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap(px(1.75))
                    .child(Label::new(band.title).weight(FontWeight::MEDIUM).color(color))
                    // Wraps rather than cut off the count and the time beside the link.
                    .child(Label::new(band.line).size(LabelSize::Small).color(Color::Muted)),
            )
            .children(link)
            .into_any_element()
    }

    /// Starts Fix in its own thread, with the round file.
    pub(crate) fn start_round_action(
        &mut self,
        action: ReviewAction,
        round_path: &Path,
        focus: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(root) = self.state.roots.first().cloned() else {
            return false;
        };
        let progress_file = actions::progress_path(&crate::paths::actions_dir(), &root, action);
        if let Err(error) = std::fs::remove_file(&progress_file)
            && error.kind() != std::io::ErrorKind::NotFound
        {
            log::warn!("plannotator: cannot reset {}: {error}", progress_file.display());
        }
        if let Some(parent) = progress_file.parent() {
            std::fs::create_dir_all(parent).log_err();
        }
        let prompt = format!("{} {}", action.command(&progress_file), round_path.display());
        let command = format!("claude {}", shell_quote(&prompt));
        self.start_thread_with_focus(action, command, focus, window, cx)
    }

    /// A round left in Sending by an earlier run of Zed becomes Unknown, so
    /// the next PR refresh asks GitHub what happened.
    pub(crate) fn recover_sending(&mut self, cx: &mut Context<Self>) {
        if self.draft.sending.is_some() {
            return;
        }
        let Some(dir) = self.state.review_dir.clone() else {
            return;
        };
        let mut changed = false;
        for round in self.state.rounds.iter_mut().filter(|round| round.state == RoundState::Sending) {
            if round.destination == Some(Destination::Agent) {
                continue;
            }
            round.state = review_round::next(round.state, &review_round::SendEvent::Restarted);
            review_send::save_round(&dir, round).log_err();
            changed = true;
        }
        if changed {
            self.state.pr_checked_at = None;
            cx.notify();
        }
    }

    pub(crate) fn render_round_line(&self) -> Option<AnyElement> {
        let last = self.state.rounds.last()?;
        let sent = self.last_sent();
        let commits = self.state.since_sent.as_ref().map_or(0, |(_, count, _)| *count);
        let (text, color) = match (last.state, sent) {
            (RoundState::Draft, Some(sent)) | (RoundState::Failed, Some(sent)) => (
                format!(
                    "Round {} sent {} · {} · round {} in draft",
                    sent.number,
                    local_time(&sent.sent.at),
                    sent.sent.decision.map_or("to the agent", Decision::label),
                    last.number
                ),
                Color::Muted,
            ),
            (RoundState::Sent, _) => (
                format!(
                    "Round {} sent {} · {}{}",
                    last.number,
                    local_time(&last.sent.at),
                    last.sent.decision.map_or("to the agent", Decision::label),
                    match commits {
                        0 => String::new(),
                        1 => " · 1 new commit".to_string(),
                        count => format!(" · {count} new commits"),
                    }
                ),
                if commits > 0 { Color::Warning } else { Color::Muted },
            ),
            (RoundState::Pending, _) => (format!("Round {} · pending on GitHub, only you see it", last.number), Color::Accent),
            (RoundState::Sending, _) => (format!("Round {} · sending", last.number), Color::Accent),
            (RoundState::Partial, _) => (format!("Round {} · partly sent", last.number), Color::Error),
            (RoundState::Unknown, _) => (format!("Round {} · checking GitHub", last.number), Color::Warning),
            (_, None) => {
                let moved = self.state.pr.as_ref().is_some_and(|pr| pr.head_ref_oid != last.sha);
                (
                    if moved {
                        format!("Round {} · drafting · the PR moved since {}", last.number, short(&last.sha))
                    } else {
                        format!("Round {} · drafting at {}", last.number, short(&last.sha))
                    },
                    if moved { Color::Warning } else { Color::Muted },
                )
            }
        };
        let url = sent.map(|sent| sent.sent.review_url.clone()).filter(|url| !url.is_empty());
        Some(
            h_flex()
                .gap_1()
                .child(Icon::new(IconName::Circle).size(IconSize::XSmall).color(color))
                .child(Label::new(text).size(LabelSize::Small).color(color).truncate())
                .when_some(url, |row, url| {
                    row.child(
                        Button::new("open-sent-review", "View")
                            .style(ButtonStyle::Subtle)
                            .label_size(LabelSize::Small)
                            .tooltip(Tooltip::text("Opens the sent review on GitHub"))
                            .on_click(move |_, _, cx| cx.open_url(&url)),
                    )
                })
                .into_any_element(),
        )
    }

    pub(crate) fn open_draft_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(pr), Some(workspace)) = (self.state.pr.clone(), self.workspace.upgrade()) else {
            return;
        };
        let rounds = self.state.rounds.clone();
        let panel = cx.weak_entity();
        workspace.update(cx, |workspace, cx| {
            let existing = workspace.items_of_type::<DraftView>(cx).next();
            if let Some(view) = existing {
                view.update(cx, |view, cx| view.set_rounds(rounds, cx));
                workspace.activate_item(&view, true, true, window, cx);
                return;
            }
            let view = cx.new(|cx| DraftView::new(pr.number, rounds, panel, cx));
            workspace.active_pane().update(cx, |pane, cx| {
                pane.add_item(Box::new(view), true, true, None, window, cx);
            });
        });
    }

    pub(crate) fn set_item_included(&mut self, key: &str, include: bool, cx: &mut Context<Self>) {
        self.edit_draft(cx, |round| {
            if let Some(item) = round.items.iter_mut().find(|item| item.key == key) {
                item.include = include;
            }
        });
    }

    pub(crate) fn set_item_text(&mut self, key: &str, title: Option<String>, body: String, cx: &mut Context<Self>) {
        self.edit_draft(cx, |round| {
            round.edit_item(key, title, body);
        });
    }

    pub(crate) fn undo_item_edit(&mut self, key: &str, cx: &mut Context<Self>) {
        self.edit_draft(cx, |round| round.undo_edit(key));
    }

    /// The footer that sends the draft: Send to, As, the summary, and the
    /// buttons.
    pub(crate) fn render_composer(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let pr = self.state.pr.clone()?;
        let colors = cx.theme().colors().clone();
        // The round went out, or the reviews run with nothing in the draft:
        // only the band at the top shows.
        let footer = crate::review_state::draft_footer(&self.state, self.draft.sending.is_some())?;
        let footer_frame = v_flex()
            .w_full()
            .flex_none()
            .px_3()
            .pt_2()
            .pb_3()
            .gap_2()
            .border_t_1()
            .border_color(colors.border)
            .bg(colors.title_bar_background);
        if footer.approve_only {
            let sending = self.draft.sending.is_some();
            return Some(
                footer_frame
                    .child(
                        h_flex().w_full().child(div().flex_1()).child(
                            div().debug_selector(|| "draft-approve".into()).child(
                                Button::new("draft-approve", footer.primary)
                                    .style(ButtonStyle::Tinted(TintColor::Accent))
                                    .size(ButtonSize::Medium)
                                    .disabled(sending)
                                    .on_click(cx.listener(|this, _, window, cx| this.approve_on_github(window, cx))),
                            ),
                        ),
                    )
                    .into_any_element(),
            );
        }
        let round = self.open_round().cloned();
        let state = round.as_ref().map_or(RoundState::Draft, |round| round.state);
        let sending = footer.primary == "Sending…";
        let pending = state == RoundState::Pending;
        let error = round.as_ref().map(|round| round.error.clone()).filter(|error| !error.is_empty());
        let summary = self.summary_editor(window, cx);
        let moved = round.as_ref().is_some_and(|round| round.sha != pr.head_ref_oid && round.is_open());

        let destinations = [
            (Destination::GitHub, "send-to-github", "GitHub review", IconName::Send),
            (Destination::Agent, "send-to-agent", "Coding agent", IconName::Terminal),
        ]
        .into_iter()
        .map(|(destination, id, label, icon)| {
            let selected = footer.destination == destination;
            let button = ButtonLike::new(id)
                .selected_style(ButtonStyle::Filled)
                .disabled(sending)
                .child(
                    h_flex()
                        .w_full()
                        .justify_center()
                        .gap_1()
                        .child(Icon::new(icon).size(IconSize::XSmall).color(if selected { Color::Default } else { Color::Muted }))
                        .child(Label::new(label).color(if selected { Color::Default } else { Color::Muted })),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    if this.destination_of(this.open_round()) != destination {
                        this.set_destination(destination, cx);
                    }
                }));
            segment(id, selected, 1., button).into_any_element()
        })
        .collect::<Vec<_>>();

        let events = footer
            .events
            .iter()
            .map(|&event| {
                let selected = footer.event == event;
                let (id, _) = event_style(event);
                let mut button = ButtonLike::new(id)
                    .selected_style(ButtonStyle::Filled)
                    .disabled(sending || pending)
                    .child(
                        h_flex().w_full().justify_center().child(
                            Label::new(event_toggle_label(event))
                                .color(if selected { Color::Default } else { Color::Muted })
                                .single_line(),
                        ),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| this.set_decision(event, cx)));
                if event_toggle_label(event) != event.label() {
                    button = button.tooltip(Tooltip::text(event.label()));
                }
                segment(id, selected, 1., button).into_any_element()
            })
            .collect::<Vec<_>>();

        let primary_color = match footer.destination {
            Destination::GitHub => event_style(footer.event).1,
            Destination::Agent => Color::Accent,
        };
        let primary = ButtonLike::new("draft-send")
            .style(ButtonStyle::Filled)
            .size(ButtonSize::Medium)
            .disabled(sending)
            .child(
                h_flex()
                    .gap_1p5()
                    .child(
                        Icon::new(match footer.destination {
                            Destination::GitHub => IconName::Send,
                            Destination::Agent => IconName::Terminal,
                        })
                        .size(IconSize::XSmall)
                        .color(primary_color),
                    )
                    .child(Label::new(footer.primary)),
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                if pending {
                    this.submit_pending(cx)
                } else {
                    this.send_draft(false, window, cx)
                }
            }));

        let field_label = |text: &'static str| Label::new(text).size(LabelSize::Small).color(Color::Muted);
        let segmented = |children: Vec<AnyElement>| {
            h_flex()
                .w_full()
                .p(px(1.75))
                .gap(px(1.75))
                .rounded_md()
                .border_1()
                .border_color(colors.border)
                .bg(colors.panel_background)
                .children(children)
        };

        Some(
            footer_frame
                .when(moved, |footer_element| {
                    footer_element.child(
                        Label::new(format!(
                            "The PR moved since you drafted. Comments point at {}.",
                            short(&round.as_ref().map(|round| round.sha.clone()).unwrap_or_default())
                        ))
                        .size(LabelSize::Small)
                        .color(Color::Warning),
                    )
                })
                .when_some(error, |footer_element, error| {
                    footer_element.child(Label::new(error).size(LabelSize::Small).color(Color::Error))
                })
                .child(v_flex().gap_1().child(field_label("Send to")).child(segmented(destinations)))
                .when(!events.is_empty(), |footer_element| {
                    footer_element.child(v_flex().gap_1().child(field_label("As")).child(segmented(events)))
                })
                .when_some(summary, |footer_element, editor| {
                    let focus = editor.focus_handle(cx);
                    footer_element.child(
                        div()
                            .id("draft-summary")
                            .debug_selector(|| "draft-summary".into())
                            .w_full()
                            .min_h(px(84.))
                            .px(px(7.))
                            .py(px(5.25))
                            .rounded_md()
                            .border_1()
                            .border_color(colors.border_variant)
                            .bg(colors.editor_background)
                            .cursor_text()
                            .on_click(move |_, window, cx| window.focus(&focus, cx))
                            .child(editor),
                    )
                })
                .child(
                    h_flex()
                        .w_full()
                        .gap_1()
                        .when(footer.save_pending, |row| {
                            row.child(
                                div().debug_selector(|| "draft-save-pending".into()).child(
                                    Button::new("draft-save-pending", "Save as pending")
                                        .style(ButtonStyle::Subtle)
                                        .size(ButtonSize::Medium)
                                        .color(Color::Muted)
                                        .disabled(sending)
                                        .tooltip(Tooltip::text("Saves a pending review on GitHub. Only you see it until you submit."))
                                        .on_click(cx.listener(|this, _, window, cx| this.send_draft(true, window, cx))),
                                ),
                            )
                        })
                        .child(div().flex_1())
                        .child(div().debug_selector(|| "draft-send".into()).child(primary)),
                )
                .into_any_element(),
        )
    }
}

/// One choice of a segmented control in the footer. A choice takes `grow`
/// shares of the row, so the picked event gets more width.
fn segment(id: &'static str, selected: bool, grow: f32, button: ButtonLike) -> Div {
    div()
        .flex_grow(grow)
        .flex_basis(px(0.))
        .min_w_0()
        .debug_selector(move || id.to_string())
        .child(button.full_width().toggle_state(selected))
}

/// The label of a review event in the "As" toggle group. Three even
/// segments must fit a narrow dock, so "Request changes" is shortened there
/// and shows its full name in a tooltip.
fn event_toggle_label(event: Decision) -> &'static str {
    match event {
        Decision::RequestChanges => "Changes",
        other => other.label(),
    }
}

/// The selector id and the color of a review event.
fn event_style(event: Decision) -> (&'static str, Color) {
    match event {
        Decision::Comment => ("as-comment", Color::Accent),
        Decision::Approve => ("as-approve", Color::Success),
        Decision::RequestChanges => ("as-request-changes", Color::Error),
    }
}

fn state_word(state: RoundState) -> &'static str {
    match state {
        RoundState::Draft => "a draft",
        RoundState::Pending => "pending on GitHub",
        RoundState::Sending => "sending",
        RoundState::Sent => "sent",
        RoundState::Failed => "failed",
        RoundState::Partial => "partly sent",
        RoundState::Unknown => "being checked on GitHub",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        github::GlobalGitHub,
        start::GlobalAgentThreads,
        test_support::{FakeAgentThreads, FakeGitHub, FixtureReview, GitHubCall, add_review_panel},
    };
    use fs::FakeFs;
    use gpui::{Modifiers, TestAppContext, VisualTestContext};
    use project::Project;
    use settings::SettingsStore;
    use std::rc::Rc;

    struct Dock {
        review: FixtureReview,
        panel: Entity<ReviewPanel>,
        github: Arc<FakeGitHub>,
        threads: Rc<FakeAgentThreads>,
        _data: crate::paths::DataRootGuard,
    }

    /// The Review dock of PR 47233 with a fake GitHub and fake agent
    /// threads. `login` is your GitHub login.
    async fn open_dock<'a>(login: &str, cx: &'a mut TestAppContext) -> Option<(Dock, &'a mut VisualTestContext)> {
        let Some(review) = FixtureReview::load("pr-47233").unwrap() else {
            eprintln!("skipped: zed8/review-cycle/fixtures is missing");
            return None;
        };
        let data = review.use_data();
        let github = Arc::new(review.github());
        github.set_login(login);
        let threads = Rc::new(FakeAgentThreads::default());
        cx.update(|cx| {
            let settings = SettingsStore::test(cx);
            cx.set_global(settings);
            theme_settings::init(theme::LoadThemes::JustBase, cx);
            editor::init(cx);
            cx.set_global(GlobalGitHub(github.clone()));
            cx.set_global(GlobalAgentThreads(threads.clone()));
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
        Some((Dock { review, panel, github, threads, _data: data }, cx))
    }

    fn click(selector: &'static str, cx: &mut VisualTestContext) {
        let bounds = cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("the dock shows no {selector}"));
        cx.simulate_click(bounds.center(), Modifiers::none());
        cx.run_until_parked();
    }

    fn shows(selector: &'static str, cx: &mut VisualTestContext) -> bool {
        cx.debug_bounds(selector).is_some()
    }

    fn saved_round(dock: &Dock) -> Round {
        let json = std::fs::read_to_string(review_round::round_path(&dock.review.review_dir(), 1)).unwrap();
        serde_json::from_str(&json).unwrap()
    }

    fn posts(dock: &Dock) -> Vec<(String, serde_json::Value)> {
        dock.github
            .calls()
            .into_iter()
            .filter_map(|call| match call {
                GitHubCall::Post { endpoint, body } => Some((endpoint, body)),
                GitHubCall::Comment { .. } => None,
            })
            .collect()
    }

    fn comments(dock: &Dock) -> Vec<String> {
        dock.github
            .calls()
            .into_iter()
            .filter_map(|call| match call {
                GitHubCall::Comment { body, .. } => Some(body),
                GitHubCall::Post { .. } => None,
            })
            .collect()
    }

    #[gpui::test]
    async fn submit_review_posts_one_review_and_one_acceptance_test_comment(cx: &mut TestAppContext) {
        let Some((dock, cx)) = open_dock("reviewer", cx).await else {
            return;
        };
        dock.panel.update(cx, |panel, cx| {
            panel.tick_draft_item("agent:br-01", true, cx);
            panel.tick_draft_item("agent:gr-01", true, cx);
            panel.set_finding_lines("agent:gr-01", None, cx);
        });
        cx.run_until_parked();

        click("as-comment", cx);
        click("draft-summary", cx);
        cx.simulate_input("Two things to fix.");
        click("draft-send", cx);

        let comments = comments(&dock);
        assert_eq!(comments.len(), 1, "one acceptance test comment");
        assert!(comments[0].starts_with("Acceptance test: 5 cases to look at."));
        let posts = posts(&dock);
        assert_eq!(posts.len(), 1, "one review: {posts:?}");
        let (endpoint, review) = &posts[0];
        assert_eq!(endpoint, "repos/{owner}/{repo}/pulls/47233/reviews");
        assert_eq!(review["event"], "COMMENT");
        let body = review["body"].as_str().unwrap_or_default();
        assert!(body.contains("Two things to fix."), "{body}");
        assert!(body.contains("Only the main port is picked free here."), "the finding with no lines goes in the body: {body}");
        assert!(!body.contains("### AT3"));
        let inline = review["comments"].as_array().cloned().unwrap_or_default();
        assert_eq!(inline.len(), 1, "{inline:?}");
        assert!(inline[0]["path"].as_str().unwrap_or_default().ends_with("harness.mjs"));
        assert_eq!(inline[0]["line"], 164);
        assert_eq!(inline[0]["start_line"], 161);
        assert_eq!(saved_round(&dock).state, RoundState::Sent);
    }

    #[gpui::test]
    async fn save_as_pending_keeps_the_review_on_github_until_you_submit_it(cx: &mut TestAppContext) {
        let Some((dock, cx)) = open_dock("reviewer", cx).await else {
            return;
        };
        click("draft-save-pending", cx);
        let posts_after_save = posts(&dock);
        assert_eq!(posts_after_save.len(), 1);
        assert!(posts_after_save[0].1.get("event").is_none_or(|event| event.is_null()));
        assert_eq!(saved_round(&dock).state, RoundState::Pending);
        assert!(!shows("draft-save-pending", cx), "a pending review only submits");

        click("draft-send", cx);
        let posts = posts(&dock);
        assert_eq!(posts.len(), 2);
        assert!(posts[1].0.ends_with("/events"), "{}", posts[1].0);
        assert_eq!(posts[1].1["event"], "REQUEST_CHANGES");
        assert_eq!(saved_round(&dock).state, RoundState::Sent);
    }

    #[gpui::test]
    async fn send_to_agent_sends_one_message_to_a_new_agent_thread(cx: &mut TestAppContext) {
        let Some((dock, cx)) = open_dock("reviewer", cx).await else {
            return;
        };
        assert!(shows("as-approve", cx));
        click("send-to-agent", cx);
        assert!(!shows("as-approve", cx), "the agent takes no event");
        assert!(!shows("draft-save-pending", cx));
        let footer = dock
            .panel
            .read_with(cx, |panel, _| crate::review_state::draft_footer(&panel.state, false))
            .unwrap();
        assert_eq!(footer.primary, "Send to agent");

        click("draft-send", cx);
        let started = dock.threads.started();
        assert_eq!(started.len(), 1, "one message to one agent thread");
        assert_eq!(started[0].title, "Fix");
        let round_path = review_round::round_path(&dock.review.review_dir(), 1);
        assert!(started[0].command.contains("/sdlc:review-fix"), "{}", started[0].command);
        assert!(started[0].command.contains(&round_path.display().to_string()), "{}", started[0].command);
        assert!(dock.github.calls().is_empty(), "nothing goes to GitHub");
        let round = saved_round(&dock);
        assert_eq!(round.state, RoundState::Sent);
        assert_eq!(round.destination, Some(Destination::Agent));
        assert_eq!(round.included().count(), 5);
    }

    fn band(dock: &Dock, cx: &mut VisualTestContext) -> crate::review_state::DockBand {
        dock.panel
            .read_with(cx, |panel, _| crate::review_state::dock_band(&panel.state, &chrono::FixedOffset::east_opt(0).unwrap()))
            .expect("the dock band")
    }

    #[gpui::test]
    async fn after_you_post_the_band_turns_green_and_the_draft_is_read_only(cx: &mut TestAppContext) {
        let Some((dock, cx)) = open_dock("reviewer", cx).await else {
            return;
        };
        let before = band(&dock, cx);
        assert_eq!(before.tone, crate::review_state::BandTone::Attention);
        assert_eq!(before.line, "Not posted · round 1 · 5 of 8 in draft");
        assert!(shows("dock-band", cx));

        click("draft-send", cx);
        let after = band(&dock, cx);
        assert_eq!(after.tone, crate::review_state::BandTone::Done);
        assert_eq!(after.title, "Posted to GitHub");
        assert!(after.line.starts_with("Request changes · round 1 · 5 items · "), "{}", after.line);
        assert!(matches!(after.link, Some(crate::review_state::BandLink::GitHubReview(_))));
        assert!(shows("dock-band-link", cx));
        assert!(!shows("draft-send", cx), "nothing more to send");
        assert!(!shows("send-to-github", cx));
        assert!(!shows("draft-add", cx), "no new items");

        let posts_before = posts(&dock).len();
        let saved_before = saved_round(&dock);
        click("draft-tick-agent:gr-01", cx);
        dock.panel.update(cx, |panel, cx| {
            panel.tick_draft_item("agent:br-01", true, cx);
            panel.tick_draft_item("manual:AT3", false, cx);
        });
        cx.run_until_parked();
        assert_eq!(saved_round(&dock), saved_before, "the posted round does not change");
        assert_eq!(dock.panel.read_with(cx, |panel, _| panel.state.rounds.len()), 1, "no new round");
        let draft = dock.panel.read_with(cx, |panel, _| crate::review_state::draft_sections(&panel.state));
        assert!(draft.read_only);
        assert_eq!(draft.count, "5 of 8 posted");
        assert_eq!(posts(&dock).len(), posts_before);
    }

    #[gpui::test]
    async fn after_you_send_to_the_agent_the_band_links_the_agent_thread(cx: &mut TestAppContext) {
        let Some((dock, cx)) = open_dock("reviewer", cx).await else {
            return;
        };
        click("send-to-agent", cx);
        click("draft-send", cx);
        let key = "fa4e0000-0000-4000-8000-000000000001".to_string();
        let after = band(&dock, cx);
        assert_eq!(after.title, "Sent to coding agent");
        assert!(after.line.starts_with("Round 1 · 5 items · "), "{}", after.line);
        assert_eq!(after.link, Some(crate::review_state::BandLink::AgentThread(key.clone())));
        assert_eq!(saved_round(&dock).sent.thread_id, key);
        assert!(!shows("draft-send", cx));
        let draft = dock.panel.read_with(cx, |panel, _| crate::review_state::draft_sections(&panel.state));
        assert_eq!(draft.count, "5 of 8 sent");
    }

    #[gpui::test]
    async fn your_own_pr_offers_only_comment(cx: &mut TestAppContext) {
        let Some((_dock, cx)) = open_dock("scdekov", cx).await else {
            return;
        };
        click("send-to-github", cx);
        assert!(shows("as-comment", cx));
        assert!(!shows("as-approve", cx));
        assert!(!shows("as-request-changes", cx));
    }
}

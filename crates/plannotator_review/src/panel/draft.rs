//! The review draft in the Review panel: the composer pinned at the bottom,
//! the round line and the tool buttons of the header. See
//! `zed8/REVIEW_FLOW.md`.

use super::*;
use crate::{
    chapter_view::DraftChange,
    draft_view::DraftView,
    review_round::{
        self, Block, Decision, Destination, GuardContext, Round, RoundState, Source,
    },
    review_send,
};
use editor::Editor;
use ui::{ButtonLike, PopoverMenuHandle, SplitButton};

/// The tab of the Review panel.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum DockTab {
    #[default]
    Review,
    Tools,
}

/// The summary editor of the open round.
pub(crate) struct SummaryEditor {
    round: u32,
    editor: Entity<Editor>,
    _subscription: Subscription,
}

/// What the panel keeps for the review draft.
#[derive(Default)]
pub(crate) struct DraftUi {
    pub tab: DockTab,
    pub sending: Option<Task<()>>,
    pub summary: Option<SummaryEditor>,
    pub summary_save: Option<Task<()>>,
    pub decision_menu: PopoverMenuHandle<ContextMenu>,
    /// Draft events of every chapter and findings tab, by tab.
    pub tab_subscriptions: HashMap<EntityId, Subscription>,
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

    /// Changes the open round, or starts the next one, and saves it.
    fn edit_draft(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut Round)) -> bool {
        let (Some(pr), Some(dir)) = (self.state.pr.clone(), self.state.review_dir.clone()) else {
            self.toast("The review draft needs a PR.", cx);
            return false;
        };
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
                self.edit_draft(cx, |round| round.remove(key));
            }
        }
    }

    /// The keys of the ticked items, for the checkboxes of every tab.
    pub(crate) fn push_draft_keys(&self, cx: &mut Context<Self>) {
        let keys: std::collections::BTreeSet<String> = self
            .open_round()
            .map(|round| round.included().map(|item| item.key.clone()).collect())
            .unwrap_or_default();
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };
        let views: Vec<Entity<ChapterDiffView>> = workspace.read(cx).items_of_type::<ChapterDiffView>(cx).collect();
        for view in views {
            view.update(cx, |view, cx| view.set_draft_keys(keys.clone(), cx));
        }
        let draft_views: Vec<Entity<DraftView>> = workspace.read(cx).items_of_type::<DraftView>(cx).collect();
        let rounds = self.state.rounds.clone();
        for view in draft_views {
            view.update(cx, |view, cx| view.set_rounds(rounds.clone(), cx));
        }
        self.refresh_results_tab(cx);
    }

    /// Follows the draft events of every chapter and findings tab.
    pub(crate) fn watch_draft_tabs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };
        let views: Vec<Entity<ChapterDiffView>> = workspace.read(cx).items_of_type::<ChapterDiffView>(cx).collect();
        let open: HashSet<EntityId> = views.iter().map(|view| view.entity_id()).collect();
        self.draft.tab_subscriptions.retain(|id, _| open.contains(id));
        let mut new_tab = false;
        for view in views {
            if self.draft.tab_subscriptions.contains_key(&view.entity_id()) {
                continue;
            }
            new_tab = true;
            let subscription = cx.subscribe_in(&view, window, |this, _, event: &ChapterNavEvent, _, cx| match event {
                ChapterNavEvent::Draft(change) => this.apply_draft_change(change, cx),
                ChapterNavEvent::FindingsSent { session, approved } => {
                    this.record_findings_result(session.clone(), *approved, cx)
                }
                _ => {}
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
            let mut editor = Editor::auto_height(2, 8, window, cx);
            editor.set_placeholder_text("Summary for the top of the review", window, cx);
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
                this.replace_round(result, cx);
            })
            .log_err();
        }));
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

    /// Review and Tools, as the Work panel has Up next and Project.
    pub(crate) fn render_dock_tabs(&self, cx: &mut Context<Self>) -> AnyElement {
        let tab_button = |id: &'static str, label: &'static str, tab: DockTab, cx: &mut Context<Self>| {
            let selected = self.draft.tab == tab;
            Button::new(id, label)
                .label_size(LabelSize::Small)
                .style(if selected { ButtonStyle::Outlined } else { ButtonStyle::Subtle })
                .when(!selected, |button| button.color(Color::Muted))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.draft.tab = tab;
                    cx.notify();
                }))
        };
        let running = self.state.local_n8n.as_ref().is_some_and(|local| local.running)
            || self.state.tools.as_ref().is_some_and(|tools| tools.preview.is_some());
        h_flex()
            .w_full()
            .pt_1p5()
            .gap_1()
            .child(tab_button("dock-tab-review", "Review", DockTab::Review, cx))
            .child(
                h_flex()
                    .gap_0p5()
                    .child(tab_button("dock-tab-tools", "Tools", DockTab::Tools, cx))
                    .when(running, |tab| {
                        tab.child(Icon::new(IconName::Circle).size(IconSize::XSmall).color(Color::Success))
                    }),
            )
            .into_any_element()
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

    pub(crate) fn set_item_must_fix(&mut self, key: &str, must_fix: bool, cx: &mut Context<Self>) {
        self.edit_draft(cx, |round| {
            if let Some(item) = round.items.iter_mut().find(|item| item.key == key) {
                item.must_fix = must_fix;
            }
        });
    }

    pub(crate) fn render_composer(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let pr = self.state.pr.clone()?;
        let colors = cx.theme().colors().clone();
        let round = self.open_round().cloned();
        let destination = self.destination_of(round.as_ref());
        let own_pr = self.own_pr();
        let author = pr.author_login().to_string();
        let number = round.as_ref().map_or_else(|| self.state.rounds.last().map_or(1, |round| round.number + 1), |round| round.number);
        let label = match destination {
            Destination::GitHub if author.is_empty() => format!("DRAFT · ROUND {number} · GITHUB REVIEW"),
            Destination::GitHub => format!("DRAFT · ROUND {number} · GITHUB REVIEW FOR {}", author.to_uppercase()),
            Destination::Agent => format!("DRAFT · ROUND {number} · FIX LIST FOR A CODING AGENT"),
        };
        let items: Vec<&review_round::Item> = round.as_ref().map(|round| round.included().collect()).unwrap_or_default();
        let count = |source: Source| items.iter().filter(|item| item.source == source).count();
        let screenshots: usize = items.iter().map(|item| item.attachments.len()).sum();
        let mut chips = Vec::new();
        if count(Source::Agent) > 0 {
            chips.push(format!("{} agent", count(Source::Agent)));
        }
        if count(Source::Manual) > 0 {
            chips.push(match screenshots {
                0 => format!("{} manual", count(Source::Manual)),
                shots => format!("{} manual · {shots} screenshots", count(Source::Manual)),
            });
        }
        if count(Source::You) > 0 {
            chips.push(format!("{} yours", count(Source::You)));
        }
        let state = round.as_ref().map_or(RoundState::Draft, |round| round.state);
        let sending = self.draft.sending.is_some() || state == RoundState::Sending;
        let decision = round.as_ref().map_or(Decision::RequestChanges, |round| round.decision);
        let decision = if own_pr && destination == Destination::GitHub { Decision::Comment } else { decision };
        let primary_label = match (destination, state) {
            (_, _) if sending => "Sending…".to_string(),
            (Destination::Agent, RoundState::Failed) => "Retry: send to agent".to_string(),
            (Destination::Agent, _) => "Send to agent".to_string(),
            (Destination::GitHub, RoundState::Pending) => format!("Submit: {}", decision.label().to_lowercase()),
            (Destination::GitHub, RoundState::Failed | RoundState::Partial | RoundState::Unknown) => {
                format!("Retry: {}", decision.label().to_lowercase())
            }
            (Destination::GitHub, _) => decision.label().to_string(),
        };
        let error = round.as_ref().map(|round| round.error.clone()).filter(|error| !error.is_empty());
        let summary = if round.is_some() { self.summary_editor(window, cx) } else { None };
        let moved = round.as_ref().is_some_and(|round| round.sha != pr.head_ref_oid && round.is_open());
        let pending = state == RoundState::Pending;
        let empty_note = round.is_none() || items.is_empty();

        let menu_handle = self.draft.decision_menu.clone();
        let panel = cx.weak_entity();
        let menu_open = menu_handle.is_deployed();
        let menu = PopoverMenu::new("draft-decision-menu")
            .trigger(
                ButtonLike::new_rounded_right("draft-decision-trigger")
                    .layer(ui::ElevationIndex::ModalSurface)
                    .selected_style(ButtonStyle::Tinted(TintColor::Accent))
                    .width(rems_from_px(20_f32))
                    .height(rems_from_px(20_f32).into())
                    .disabled(sending)
                    .child(Icon::new(if menu_open { IconName::ChevronUp } else { IconName::ChevronDown }).size(IconSize::XSmall)),
            )
            .with_handle(menu_handle)
            .anchor(gpui::Anchor::BottomRight)
            .menu(move |window, cx| {
                let panel = panel.clone();
                Some(ContextMenu::build(window, cx, move |mut menu, _, _| {
                    if destination == Destination::GitHub {
                        let decisions: &[Decision] = if own_pr {
                            &[Decision::Comment]
                        } else {
                            &[Decision::Comment, Decision::Approve, Decision::RequestChanges]
                        };
                        for &choice in decisions {
                            let panel = panel.clone();
                            menu = menu.toggleable_entry(choice.label(), choice == decision, IconPosition::Start, None, move |_, cx| {
                                panel.update(cx, |panel, cx| panel.set_decision(choice, cx)).ok();
                            });
                        }
                        menu = menu.separator();
                        let save_panel = panel.clone();
                        menu = menu.entry("Save as pending review", None, move |window, cx| {
                            save_panel.update(cx, |panel, cx| panel.send_draft(true, window, cx)).ok();
                        });
                        let switch_panel = panel;
                        menu = menu.entry("Send to a coding agent instead", None, move |_, cx| {
                            switch_panel.update(cx, |panel, cx| panel.set_destination(Destination::Agent, cx)).ok();
                        });
                    } else {
                        let switch_panel = panel;
                        menu = menu.entry("Comment on GitHub instead", None, move |_, cx| {
                            switch_panel.update(cx, |panel, cx| panel.set_destination(Destination::GitHub, cx)).ok();
                        });
                    }
                    menu
                }))
            });
        let primary_color = match (destination, decision) {
            (Destination::GitHub, Decision::RequestChanges) => Color::Error,
            (Destination::GitHub, Decision::Approve) => Color::Success,
            _ => Color::Accent,
        };
        let primary = ButtonLike::new_rounded_left("draft-send")
            .layer(ui::ElevationIndex::ModalSurface)
            .size(ButtonSize::Compact)
            .disabled(sending)
            .child(
                h_flex()
                    .gap_1()
                    .child(
                        Icon::new(match destination {
                            Destination::GitHub => IconName::Send,
                            Destination::Agent => IconName::Terminal,
                        })
                        .size(IconSize::XSmall)
                        .color(primary_color),
                    )
                    .child(Label::new(primary_label).size(LabelSize::Small).mr_0p5()),
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                if pending {
                    this.submit_pending(cx)
                } else {
                    this.send_draft(false, window, cx)
                }
            }));

        Some(
            v_flex()
                .w_full()
                .flex_none()
                .px_3()
                .pt_2()
                .pb_3()
                .gap_2()
                .border_t_1()
                .border_color(colors.border)
                .bg(colors.title_bar_background)
                .child(
                    h_flex()
                        .w_full()
                        .gap_2()
                        .child(div().flex_1().min_w_0().child(Label::new(label).size(LabelSize::Small).color(Color::Muted).truncate()))
                        .child(
                            Button::new("open-draft-tab", "Open draft")
                                .style(ButtonStyle::Outlined)
                                .size(ButtonSize::Compact)
                                .label_size(LabelSize::Small)
                                .end_icon(Icon::new(IconName::ArrowUpRight).size(IconSize::XSmall))
                                .on_click(cx.listener(|this, _, window, cx| this.open_draft_tab(window, cx))),
                        ),
                )
                .child(
                    Label::new(if empty_note {
                        "Nothing in the draft yet. Tick findings, flag acceptance test cases, or add your comments."
                            .to_string()
                    } else {
                        chips.join(" · ")
                    })
                    .size(LabelSize::Small)
                    .color(if empty_note { Color::Muted } else { Color::Default }),
                )
                .when(destination == Destination::Agent, |composer| {
                    composer.child(
                        h_flex()
                            .w_full()
                            .gap_2()
                            .px_2()
                            .py_1()
                            .rounded_sm()
                            .border_1()
                            .border_color(colors.border_variant)
                            .child(Label::new("Thread").size(LabelSize::Small).color(Color::Muted))
                            .child(Label::new(format!("New: Fix round {number}")).size(LabelSize::Small)),
                    )
                })
                .when_some(summary, |composer, editor| {
                    composer.child(
                        div()
                            .w_full()
                            .px_2()
                            .py_1p5()
                            .rounded_sm()
                            .border_1()
                            .border_color(colors.border_variant)
                            .bg(colors.editor_background)
                            .child(editor),
                    )
                })
                .when(moved, |composer| {
                    composer.child(
                        Label::new(format!(
                            "The PR moved since you drafted. Comments point at {}.",
                            short(&round.as_ref().map(|round| round.sha.clone()).unwrap_or_default())
                        ))
                        .size(LabelSize::Small)
                        .color(Color::Warning),
                    )
                })
                .when_some(error, |composer, error| {
                    composer.child(Label::new(error).size(LabelSize::Small).color(Color::Error))
                })
                .child(
                    h_flex()
                        .w_full()
                        .gap_2()
                        .when(destination == Destination::GitHub && !pending, |row| {
                            row.child(
                                Button::new("draft-save-pending", "Save as pending")
                                    .style(ButtonStyle::Outlined)
                                    .size(ButtonSize::Compact)
                                    .label_size(LabelSize::Small)
                                    .disabled(sending || round.is_none())
                                    .tooltip(Tooltip::text("Saves a pending review on GitHub. Only you see it until you submit."))
                                    .on_click(cx.listener(|this, _, window, cx| this.send_draft(true, window, cx))),
                            )
                        })
                        .child(div().flex_1())
                        .child(SplitButton::new(primary, menu.into_any_element())),
                )
                .child(
                    Label::new(match destination {
                        Destination::GitHub if own_pr => "Your own PR: GitHub allows only a comment. The menu sends to a coding agent instead.",
                        Destination::GitHub => "One GitHub review: inline comments, the summary, and the acceptance test cases.",
                        Destination::Agent => "A new Claude thread fixes the items and answers each one.",
                    })
                    .size(LabelSize::Small)
                    .color(Color::Muted),
                )
                .into_any_element(),
        )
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

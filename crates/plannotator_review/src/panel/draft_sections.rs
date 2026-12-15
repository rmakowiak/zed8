//! The review draft in the Review dock: one section for each source of
//! items, each item with a tick for the post.

use super::*;
use crate::finding_tab::FindingTab;
use crate::{
    case_view::CaseView,
    manual_test_view::{self, CaseKind},
    review_round::{self, AddKind, Round, RoundState},
    review_state::{self, DraftRow, DraftSection, DraftSectionKind},
};
use ui::{Checkbox, ToggleState};

/// A severity, a case result or "Edited": UI text in a thin border of its color.
fn tag_chip(text: String, color: Color, cx: &App) -> impl IntoElement {
    div()
        .flex_none()
        .px_1()
        .rounded_sm()
        .border_1()
        .border_color(color.color(cx).opacity(0.33))
        .child(Label::new(text).size(LabelSize::Small).color(color))
}

impl ReviewPanel {
    pub(crate) fn section_open(&self, kind: DraftSectionKind) -> bool {
        self.draft
            .section_open
            .get(&kind)
            .copied()
            .unwrap_or(!kind.collapsed_by_default())
    }

    pub(crate) fn toggle_draft_section(&mut self, kind: DraftSectionKind, cx: &mut Context<Self>) {
        let open = self.section_open(kind);
        self.draft.section_open.insert(kind, !open);
        cx.notify();
    }

    /// The round that the dock ticks into: open, or none yet, or sent
    /// before the PR moved on (a tick then starts the next round). A round
    /// that went out at the PR head is read only.
    fn draft_takes_ticks(&self) -> bool {
        review_state::posted_round(&self.state).is_none()
            && self
                .state
                .rounds
                .last()
                .is_none_or(|round| round.is_open() || round.state == RoundState::Sent)
    }

    /// Ticks or unticks one item of the draft. An acceptance case is ticked
    /// in its `results.json`, as in the Acceptance test tab.
    pub(crate) fn tick_draft_item(&mut self, key: &str, ticked: bool, cx: &mut Context<Self>) {
        if let Some(case_id) = key.strip_prefix("manual:") {
            self.tick_case(case_id, ticked, cx);
            return;
        }
        if ticked
            && let Some(finding_id) = key.strip_prefix("agent:")
            && let Some(item) = self.finding_item(finding_id)
        {
            self.edit_draft(cx, |round| round.add(item));
            return;
        }
        self.edit_draft(cx, |round| round.set_ticked(key, ticked));
    }

    /// Makes sure the open round holds the finding `key`, unticked when it
    /// is new, so your text and lines have a place to go.
    fn edit_finding(&mut self, key: &str, cx: &mut Context<Self>, change: impl FnOnce(&mut Round)) {
        let new_item = key
            .strip_prefix("agent:")
            .and_then(|id| self.finding_item(id))
            .map(|mut item| {
                item.include = false;
                item
            });
        self.edit_draft(cx, |round| {
            if !round.items.iter().any(|item| item.key == key)
                && let Some(item) = new_item
            {
                round.items.push(item);
            }
            change(round);
        });
    }

    pub(crate) fn set_finding_text(
        &mut self,
        key: &str,
        title: Option<String>,
        body: String,
        cx: &mut Context<Self>,
    ) {
        if review_round::is_added_comment(key) {
            self.edit_draft(cx, |round| {
                round.set_comment_text(key, title.unwrap_or_default(), body);
            });
            return;
        }
        self.edit_finding(key, cx, |round| {
            round.edit_item(key, title, body);
        });
    }

    pub(crate) fn set_finding_lines(
        &mut self,
        key: &str,
        lines: Option<(u32, u32)>,
        cx: &mut Context<Self>,
    ) {
        self.edit_finding(key, cx, |round| {
            round.set_lines(key, lines);
        });
    }

    /// Opens the finding `key` in its own tab, or focuses its tab.
    pub(crate) fn open_finding_tab(
        &mut self,
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };
        let Some(edit) = review_state::finding_edit(&self.state, key) else {
            return;
        };
        let existing = workspace
            .read(cx)
            .items_of_type::<FindingTab>(cx)
            .find(|tab| tab.read(cx).key() == key);
        if let Some(tab) = existing {
            workspace.update(cx, |workspace, cx| {
                workspace.activate_item(&tab, true, true, window, cx)
            });
            return;
        }
        let root = self.state.roots.first().cloned();
        let file = match (self.state.review_dir.as_deref(), edit.path.as_deref()) {
            (Some(dir), Some(path)) => {
                crate::guide_diff::load_diff_file(dir, root.as_deref(), path)
            }
            _ => None,
        };
        let panel = cx.weak_entity();
        let weak_workspace = self.workspace.clone();
        let review_dir = self.state.review_dir.clone();
        let files = if edit.own { self.changed_files() } else { Vec::new() };
        workspace.update(cx, |workspace, cx| {
            let languages = Some(workspace.project().read(cx).languages().clone());
            let tab = cx.new(|cx| {
                FindingTab::new(
                    edit,
                    file,
                    panel,
                    weak_workspace,
                    root,
                    review_dir,
                    files,
                    languages,
                    window,
                    cx,
                )
            });
            workspace.active_pane().update(cx, |pane, cx| {
                pane.add_item(Box::new(tab), true, true, None, window, cx);
            });
        });
    }

    /// The files that the PR changes, from the diff in the review folder.
    pub(crate) fn changed_files(&self) -> Vec<String> {
        self.state
            .review_dir
            .as_deref()
            .and_then(|dir| std::fs::read_to_string(dir.join("diff.patch")).ok())
            .map(|patch| crate::guide_diff::changed_files(&patch))
            .unwrap_or_default()
    }

    /// "+ Add" in the dock: an empty comment or case of yours, open in its
    /// tab. It stays out of the draft until it has a title.
    pub(crate) fn add_draft_item(
        &mut self,
        kind: AddKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match kind {
            AddKind::InlineComment | AddKind::GeneralComment => {
                let path = match kind {
                    AddKind::InlineComment => self.changed_files().into_iter().next(),
                    _ => None,
                };
                let mut key = None;
                self.edit_draft(cx, |round| {
                    let item = review_round::new_comment(round, path);
                    key = Some(item.key.clone());
                    round.items.push(item);
                });
                if let Some(key) = key {
                    self.open_finding_tab(&key, window, cx);
                }
            }
            AddKind::Case => self.add_your_case(CaseKind::Steps, window, cx),
            AddKind::ScreenshotCase => self.add_your_case(CaseKind::Screenshot, window, cx),
        }
    }

    /// Writes a new case of yours into `results.json`, unticked, and opens
    /// it. Before the acceptance test wrote any results, the file starts
    /// with this case: the test keeps your cases when it runs.
    fn add_your_case(&mut self, kind: CaseKind, window: &mut Window, cx: &mut Context<Self>) {
        if self.refuse_posted_edit(cx) {
            return;
        }
        let target = crate::actions::review_target(
            self.state.pr.as_ref().map(|pr| pr.number),
            self.state.branch.as_deref(),
        );
        let path = match (&self.state.manual_results, target) {
            (Some((path, _)), _) => path.clone(),
            (None, Some(target)) => crate::paths::acceptance_results(&target),
            (None, None) => {
                self.toast("A case of yours needs a PR or a branch.", cx);
                return;
            }
        };
        let mut results = match &self.state.manual_results {
            Some((_, results)) => results.clone(),
            None => {
                let empty = path
                    .parent()
                    .map_or(Ok(()), std::fs::create_dir_all)
                    .and_then(|()| std::fs::write(&path, "{\"cases\": []}\n"));
                if let Err(error) = empty {
                    self.toast(format!("Cannot save the case: {error}"), cx);
                    return;
                }
                manual_test_view::ManualTestResults::default()
            }
        };
        let mut case = manual_test_view::new_your_case(&results, kind);
        case.include = false;
        if let Err(error) = manual_test_view::write_your_case(&path, &case) {
            self.toast(format!("Cannot save the case: {error:#}"), cx);
            return;
        }
        let case_id = case.id.clone();
        results.cases.push(case);
        self.set_manual_results(path, results, cx);
        self.open_case_tab(&case_id, window, cx);
    }

    /// The acceptance test results changed here: the draft and the tabs follow.
    pub(crate) fn set_manual_results(
        &mut self,
        path: PathBuf,
        results: manual_test_view::ManualTestResults,
        cx: &mut Context<Self>,
    ) {
        if let (Some(pr), Some(dir)) = (self.state.pr.clone(), self.state.review_dir.clone()) {
            crate::panel_state::sync_manual_items(&dir, &pr, &mut self.state.rounds, &path, &results);
        }
        self.state.manual_results = Some((path, results));
        self.push_draft_keys(cx);
        cx.notify();
    }

    /// The file of a comment from "+ Add".
    pub(crate) fn set_comment_path(&mut self, key: &str, path: Option<String>, cx: &mut Context<Self>) {
        self.edit_draft(cx, |round| {
            round.set_comment_path(key, path);
        });
    }

    /// Deletes a comment or a case from "+ Add", and closes its tab.
    pub(crate) fn delete_your_item(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.refuse_posted_edit(cx) {
            return;
        }
        if let Some(case_id) = key.strip_prefix("manual:") {
            let Some((path, mut results)) = self.state.manual_results.clone() else {
                return;
            };
            if !results.cases.iter().any(|case| case.id == case_id && case.is_yours()) {
                return;
            }
            if let Err(error) = manual_test_view::delete_case(&path, case_id) {
                self.toast(format!("Cannot delete the case: {error:#}"), cx);
                return;
            }
            results.cases.retain(|case| case.id != case_id);
            self.edit_draft(cx, |round| round.items.retain(|item| item.key != key));
            self.set_manual_results(path, results, cx);
        } else if !self.edit_draft(cx, |round| {
            round.delete_comment(key);
        }) {
            return;
        }
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };
        workspace.update(cx, |workspace, cx| {
            let findings: Vec<Entity<FindingTab>> = workspace
                .items_of_type::<FindingTab>(cx)
                .filter(|tab| tab.read(cx).key() == key)
                .collect();
            crate::close_items(workspace, findings, window, cx);
            let cases: Vec<Entity<CaseView>> = workspace
                .items_of_type::<CaseView>(cx)
                .filter(|view| format!("manual:{}", view.read(cx).case_id()) == key)
                .collect();
            crate::close_items(workspace, cases, window, cx);
        });
    }

    /// Opens an item of the dock in its own tab. Until the comments from a
    /// guide chapter have tabs of their own, they open the Draft tab.
    pub(crate) fn open_draft_item(
        &mut self,
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if key.starts_with("agent:") || review_round::is_added_comment(key) {
            self.open_finding_tab(key, window, cx);
        } else if let Some(case_id) = key.strip_prefix("manual:") {
            self.open_case_tab(case_id, window, cx);
        } else {
            self.open_draft_tab(window, cx);
        }
    }

    /// Gives each open finding tab the finding as the draft holds it now.
    pub(crate) fn refresh_finding_tabs(&self, cx: &mut Context<Self>) {
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };
        let tabs: Vec<Entity<FindingTab>> =
            workspace.read(cx).items_of_type::<FindingTab>(cx).collect();
        for tab in tabs {
            let key = tab.read(cx).key().to_string();
            if let Some(edit) = review_state::finding_edit(&self.state, &key) {
                tab.update(cx, |tab, cx| tab.set_edit(edit, cx));
            }
        }
    }

    fn finding_item(&self, finding_id: &str) -> Option<crate::review_round::Item> {
        let saved = self.state.agent_saved.as_ref()?;
        saved
            .findings
            .iter()
            .chain(saved.below_floor.iter().flatten())
            .find(|finding| finding.id == finding_id)
            .map(crate::findings::draft_item)
    }

    pub(crate) fn tick_case(&mut self, case_id: &str, ticked: bool, cx: &mut Context<Self>) {
        let (Some(pr), Some(dir)) = (self.state.pr.clone(), self.state.review_dir.clone()) else {
            self.toast("The review draft needs a PR.", cx);
            return;
        };
        if self.refuse_posted_edit(cx) {
            return;
        }
        let Some((path, results)) = self.state.manual_results.as_mut() else {
            return;
        };
        if let Err(error) = crate::manual_test_view::write_include(path, case_id, ticked) {
            self.toast(format!("Cannot save the acceptance test case: {error:#}"), cx);
            return;
        }
        for case in results.cases.iter_mut().filter(|case| case.id == case_id) {
            case.include = ticked;
        }
        let (path, results) = (path.clone(), results.clone());
        crate::panel_state::sync_manual_items(&dir, &pr, &mut self.state.rounds, &path, &results);
        self.push_draft_keys(cx);
        cx.notify();
    }

    /// "Your review · round 1", the count of the draft and "+ Add".
    pub(crate) fn render_draft_line(&self, cx: &mut Context<Self>) -> AnyElement {
        let draft = review_state::draft_sections(&self.state);
        let takes_ticks = self.draft_takes_ticks();
        h_flex()
            .h(rems(2.))
            .px_2()
            .gap_1p5()
            .child(
                div().flex_1().min_w_0().child(
                    Label::new(draft.line)
                        .size(LabelSize::Small)
                        .color(Color::Muted)
                        .truncate(),
                ),
            )
            .child(
                div()
                    .debug_selector(|| "draft-count".into())
                    .child(Label::new(draft.count).size(LabelSize::Small).color(Color::Muted)),
            )
            .when(takes_ticks, |line| line.child(self.render_add_menu(cx)))
            .into_any_element()
    }

    pub(crate) fn render_draft_sections(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.state.pr.as_ref()?;
        let draft = review_state::draft_sections(&self.state);
        let takes_ticks = self.draft_takes_ticks();
        Some(
            v_flex()
                .w_full()
                .child(self.render_draft_line(cx))
                .child(
                    v_flex().px_1().children(
                        draft
                            .sections
                            .into_iter()
                            .map(|section| self.render_draft_section(section, takes_ticks, cx)),
                    ),
                )
                .into_any_element(),
        )
    }

    /// The Below the floor section alone, when you opened it from a Findings
    /// tab that has nothing above the floor.
    pub(crate) fn render_below_the_floor(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.section_open(DraftSectionKind::BelowTheFloor) {
            return None;
        }
        let section = review_state::draft_sections(&self.state)
            .sections
            .into_iter()
            .find(|section| section.kind == DraftSectionKind::BelowTheFloor && !section.rows.is_empty())?;
        Some(
            v_flex()
                .px_1()
                .child(self.render_draft_section(section, self.draft_takes_ticks(), cx))
                .into_any_element(),
        )
    }

    /// "+ Add": a comment or a case of your own.
    fn render_add_menu(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let panel = cx.weak_entity();
        div().debug_selector(|| "draft-add".into()).child(
            PopoverMenu::new("draft-add-menu")
                .menu(move |window, cx| {
                    let panel = panel.clone();
                    Some(ContextMenu::build(window, cx, move |mut menu, _, _| {
                        for kind in AddKind::ALL {
                            let panel = panel.clone();
                            menu = menu.entry(kind.label(), None, move |window, cx| {
                                panel
                                    .update(cx, |panel, cx| panel.add_draft_item(kind, window, cx))
                                    .log_err();
                            });
                        }
                        menu
                    }))
                })
                .anchor(gpui::Anchor::TopRight)
                .with_handle(self.draft.add_menu.clone())
                .trigger(
                    Button::new("draft-add", "Add")
                        .style(ButtonStyle::Outlined)
                        .size(ButtonSize::Compact)
                        .label_size(LabelSize::Small)
                        .start_icon(Icon::new(IconName::Plus).size(IconSize::XSmall).color(Color::Muted)),
                ),
        )
    }

    fn render_draft_section(&self, section: DraftSection, takes_ticks: bool, cx: &mut Context<Self>) -> AnyElement {
        let kind = section.kind;
        let open = self.section_open(kind) && !section.rows.is_empty();
        let selector = format!("draft-section-{}", kind.title());
        v_flex()
            .w_full()
            .child(
                h_flex()
                    .id(SharedString::from(selector.clone()))
                    .debug_selector(move || selector.clone())
                    .h(rems(1.75))
                    .px_1()
                    .gap_1p5()
                    .rounded_sm()
                    .cursor_pointer()
                    .hover(|row| row.bg(cx.theme().colors().ghost_element_hover))
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle_draft_section(kind, cx)))
                    .child(
                        Icon::new(if open { IconName::ChevronDown } else { IconName::ChevronRight })
                            .size(IconSize::XSmall)
                            .color(Color::Muted),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Label::new(kind.title()).weight(FontWeight::MEDIUM).truncate()),
                    )
                    .child(Label::new(section.meta).size(LabelSize::Small).color(Color::Muted)),
            )
            .when(open, |list| {
                list.children(
                    section
                        .rows
                        .into_iter()
                        .map(|row| self.render_draft_row(row, takes_ticks, cx)),
                )
            })
            .into_any_element()
    }

    fn render_draft_row(&self, row: DraftRow, takes_ticks: bool, cx: &mut Context<Self>) -> AnyElement {
        let colors = cx.theme().colors();
        let key = row.key.clone();
        let tick = row.tickable.then(|| {
            let key = key.clone();
            div().flex_none().debug_selector(move || format!("draft-tick-{key}")).child(
                Checkbox::new(
                    SharedString::from(format!("draft-tick-{}", row.key)),
                    if row.ticked { ToggleState::Selected } else { ToggleState::Unselected },
                )
                .disabled(!takes_ticks)
                .on_click(cx.listener({
                    let key = row.key.clone();
                    move |this, state: &ToggleState, _, cx| {
                        // The row opens the case tab on a click; a tick does not.
                        cx.stop_propagation();
                        this.tick_draft_item(&key, *state == ToggleState::Selected, cx)
                    }
                })),
            )
        });
        let tag = row.tag.map(|tag| {
            let color = match tag.as_str() {
                "Critical" | "High" | "Fail" => Color::Error,
                "Medium" | "Blocked" => Color::Warning,
                "Pass" => Color::Success,
                _ => Color::Muted,
            };
            tag_chip(tag, color, cx)
        });
        let row_selector = format!("draft-row-{key}");
        let is_case = key.starts_with("manual:");
        let own_tab = is_case || key.starts_with("agent:") || review_round::is_added_comment(&key);
        h_flex()
            .id(SharedString::from(row_selector.clone()))
            .debug_selector(move || row_selector.clone())
            .w_full()
            .items_start()
            .gap_1p5()
            .py_0p5()
            .pr_1()
            .pl(rems(1.25))
            .rounded_sm()
            .cursor_pointer()
            .hover(|style| style.bg(colors.ghost_element_hover))
            .on_click(cx.listener({
                let key = key.clone();
                move |this, _, window, cx| this.open_draft_item(&key, window, cx)
            }))
            .child(tick.unwrap_or_else(|| div().flex_none().w(Checkbox::container_size())))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_0p5()
                    .child(
                        h_flex()
                            .gap_1()
                            .min_w_0()
                            .child(div().min_w_0().child(Label::new(row.title).truncate()))
                            .when(row.edited, |title| {
                                title.child(tag_chip("Edited".to_string(), Color::Info, cx))
                            }),
                    )
                    .when(!row.detail.is_empty(), |text| {
                        text.child(Label::new(row.detail).size(LabelSize::Small).color(Color::Muted).truncate())
                    }),
            )
            .children(tag)
            .when(takes_ticks && (row.ticked || row.edited || is_case || review_round::is_added_comment(&key)), |row_element| {
                let edit = IconButton::new(SharedString::from(format!("draft-edit-{key}")), IconName::Pencil)
                    .icon_size(IconSize::XSmall)
                    .icon_color(Color::Muted)
                    .tooltip(Tooltip::text(if own_tab {
                        "Edit in its own tab"
                    } else {
                        "Edit in the draft tab"
                    }))
                    .on_click(cx.listener({
                        let key = key.clone();
                        move |this, _, window, cx| this.open_draft_item(&key, window, cx)
                    }));
                row_element.child(edit)
            })
            .into_any_element()
    }

    /// The status of the last round while it is on its way: pending,
    /// sending, partly sent, failed or being checked. The dock band says
    /// whether a draft or a sent round went out.
    pub(crate) fn render_round_status(&self) -> Option<AnyElement> {
        let last: &Round = self.state.rounds.last()?;
        if matches!(last.state, RoundState::Draft | RoundState::Sent) {
            return None;
        }
        self.render_round_line()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        github::GlobalGitHub,
        test_support::{FixtureReview, add_review_panel},
    };
    use fs::FakeFs;
    use gpui::{Modifiers, TestAppContext, VisualTestContext};
    use project::Project;
    use settings::SettingsStore;
    use workspace::Workspace;

    struct Dock {
        review: FixtureReview,
        panel: Entity<ReviewPanel>,
        _data: crate::paths::DataRootGuard,
    }

    async fn open_dock(cx: &mut TestAppContext) -> Option<(Dock, &mut VisualTestContext)> {
        open_dock_for("pr-47233", cx).await
    }

    async fn open_dock_for<'a>(
        target: &str,
        cx: &'a mut TestAppContext,
    ) -> Option<(Dock, &'a mut VisualTestContext)> {
        let Some(review) = FixtureReview::load(target).unwrap() else {
            eprintln!("skipped: zed8/review-cycle/fixtures is missing");
            return None;
        };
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
        let panel = workspace.update_in(cx, |workspace, window, cx| {
            let panel = add_review_panel(workspace, window, cx);
            workspace.open_panel::<ReviewPanel>(window, cx);
            panel
        });
        cx.run_until_parked();
        Some((Dock { review, panel, _data: data }, cx))
    }

    fn draft(dock: &Dock, cx: &mut VisualTestContext) -> crate::review_state::DraftSections {
        dock.panel.read_with(cx, |panel, _| review_state::draft_sections(&panel.state))
    }

    fn meta(dock: &Dock, kind: DraftSectionKind, cx: &mut VisualTestContext) -> String {
        draft(dock, cx)
            .sections
            .into_iter()
            .find(|section| section.kind == kind)
            .map(|section| section.meta)
            .unwrap_or_default()
    }

    fn click(selector: &'static str, cx: &mut VisualTestContext) {
        let bounds = cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("the dock shows no {selector}"));
        cx.simulate_click(bounds.center(), Modifiers::none());
        cx.run_until_parked();
    }

    fn saved_round(dock: &Dock) -> Round {
        let json = std::fs::read_to_string(crate::review_round::round_path(&dock.review.review_dir(), 1)).unwrap();
        serde_json::from_str(&json).unwrap()
    }

    #[gpui::test]
    async fn ticking_items_in_the_dock_changes_the_counts_and_the_draft(cx: &mut TestAppContext) {
        let Some((dock, cx)) = open_dock(cx).await else {
            return;
        };
        assert_eq!(draft(&dock, cx).count, "5 of 8 in draft");
        assert!(cx.debug_bounds("draft-count").is_some(), "the dock shows the count");

        click("draft-tick-agent:br-01", cx);
        assert_eq!(draft(&dock, cx).count, "6 of 8 in draft");
        assert_eq!(meta(&dock, DraftSectionKind::Findings, cx), "1 of 3");
        let round = saved_round(&dock);
        let item = round.items.iter().find(|item| item.key == "agent:br-01").expect("the ticked finding");
        assert!(item.include);
        assert!(item.body.starts_with("`setMcpAccess(true)`"));
        assert_eq!(item.line, Some(161));

        click("draft-tick-agent:br-01", cx);
        assert_eq!(draft(&dock, cx).count, "5 of 8 in draft");
        assert_eq!(meta(&dock, DraftSectionKind::Findings, cx), "0 of 3");
        assert_eq!(saved_round(&dock).included().filter(|item| item.key == "agent:br-01").count(), 0);
    }

    #[gpui::test]
    async fn unticking_a_failed_case_takes_it_out_of_the_post(cx: &mut TestAppContext) {
        let Some((dock, cx)) = open_dock(cx).await else {
            return;
        };
        assert_eq!(meta(&dock, DraftSectionKind::AcceptanceCases, cx), "5 of 5");

        click("draft-tick-manual:AT9", cx);
        assert_eq!(meta(&dock, DraftSectionKind::AcceptanceCases, cx), "4 of 5");
        assert_eq!(draft(&dock, cx).count, "4 of 8 in draft");
        let results_path = dock.review.review_dir().join("acceptance-test").join("results.json");
        let results = crate::manual_test_view::load_results(&results_path).unwrap();
        let at9 = results.cases.iter().find(|case| case.id == "AT9").unwrap();
        assert!(!at9.include, "the tick is saved in results.json, as the Acceptance test tab saves it");
        assert!(!saved_round(&dock).included().any(|item| item.key == "manual:AT9"));

        click("draft-tick-manual:AT9", cx);
        assert_eq!(meta(&dock, DraftSectionKind::AcceptanceCases, cx), "5 of 5");
        assert!(saved_round(&dock).included().any(|item| item.key == "manual:AT9"));
    }

    #[gpui::test]
    async fn your_text_stays_when_you_untick_and_tick_an_item(cx: &mut TestAppContext) {
        let Some((dock, cx)) = open_dock(cx).await else {
            return;
        };
        dock.panel.update(cx, |panel, cx| {
            panel.set_item_text("manual:AT5", Some("AT5 · Owner setup fails".into()), "My words".into(), cx)
        });
        cx.run_until_parked();
        let row = |cx: &mut VisualTestContext| {
            draft(&dock, cx)
                .sections
                .into_iter()
                .flat_map(|section| section.rows)
                .find(|row| row.key == "manual:AT5")
                .unwrap()
        };
        assert!(row(cx).edited);
        assert_eq!(row(cx).title, "AT5 · Owner setup fails");

        click("draft-tick-manual:AT5", cx);
        assert!(!row(cx).ticked && row(cx).edited);
        click("draft-tick-manual:AT5", cx);
        assert!(row(cx).ticked);
        let round = saved_round(&dock);
        let item = round.items.iter().find(|item| item.key == "manual:AT5").unwrap();
        assert_eq!(item.body, "My words");
    }

    fn finding_tabs(dock: &Dock, cx: &mut VisualTestContext) -> Vec<Entity<FindingTab>> {
        let workspace = dock
            .panel
            .read_with(cx, |panel, _| panel.workspace.upgrade())
            .unwrap();
        workspace.read_with(cx, |workspace, cx| {
            workspace.items_of_type::<FindingTab>(cx).collect()
        })
    }

    fn finding_row(
        dock: &Dock,
        key: &str,
        cx: &mut VisualTestContext,
    ) -> crate::review_state::DraftRow {
        draft(dock, cx)
            .sections
            .into_iter()
            .flat_map(|section| section.rows)
            .find(|row| row.key == key)
            .unwrap()
    }

    fn center(selector: &'static str, cx: &mut VisualTestContext) -> gpui::Point<gpui::Pixels> {
        cx.debug_bounds(selector)
            .unwrap_or_else(|| panic!("the window shows no {selector}"))
            .center()
    }

    #[gpui::test]
    async fn a_finding_opens_in_its_own_tab_with_its_lines_inside_fold_rows(
        cx: &mut TestAppContext,
    ) {
        let Some((dock, cx)) = open_dock(cx).await else {
            return;
        };
        click("draft-row-agent:br-01", cx);
        let tabs = finding_tabs(&dock, cx);
        assert_eq!(tabs.len(), 1);
        assert_eq!(
            tabs[0].read_with(cx, |tab, _| tab.key().to_string()),
            "agent:br-01"
        );
        for shown in [
            "finding-diff-fold-1",
            "finding-diff-line-156",
            "finding-diff-gutter-161",
            "finding-diff-line-165",
            "finding-diff-fold-166",
        ] {
            assert!(cx.debug_bounds(shown).is_some(), "the tab shows {shown}");
        }
        assert!(
            cx.debug_bounds("finding-diff-line-155").is_none(),
            "line 155 is folded"
        );
        assert_eq!(
            tabs[0].read_with(cx, |tab, _| tab.edit().placement()),
            "Goes inline on harness.mjs:161–164"
        );

        click("draft-row-agent:br-01", cx);
        assert_eq!(
            finding_tabs(&dock, cx).len(),
            1,
            "opening it again focuses its tab"
        );
        click("finding-diff-fold-166", cx);
        assert!(
            cx.debug_bounds("finding-diff-line-200").is_some(),
            "a click on a fold row opens its lines"
        );
    }

    #[gpui::test]
    async fn dragging_the_bar_changes_the_lines_in_the_dock(cx: &mut TestAppContext) {
        let Some((dock, cx)) = open_dock(cx).await else {
            return;
        };
        click("draft-row-agent:br-01", cx);
        let from = center("finding-diff-gutter-164", cx);
        cx.simulate_mouse_down(from, gpui::MouseButton::Left, Modifiers::none());
        // The context below the bar grows as the bar moves down.
        let next = center("finding-diff-gutter-165", cx);
        cx.simulate_mouse_move(next, gpui::MouseButton::Left, Modifiers::none());
        cx.run_until_parked();
        let to = center("finding-diff-gutter-166", cx);
        cx.simulate_mouse_move(to, gpui::MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_up(to, gpui::MouseButton::Left, Modifiers::none());
        cx.run_until_parked();

        assert_eq!(
            finding_row(&dock, "agent:br-01", cx).detail,
            "harness.mjs:161–166"
        );
        let round = saved_round(&dock);
        let item = round
            .items
            .iter()
            .find(|item| item.key == "agent:br-01")
            .expect("the finding is in the draft");
        assert_eq!(
            (item.line, item.line_end, item.include),
            (Some(161), Some(166), false)
        );
        assert!(
            cx.debug_bounds("finding-diff-line-167").is_some(),
            "the context follows the new lines"
        );
    }

    #[gpui::test]
    async fn removing_the_lines_moves_the_finding_to_the_review_body(cx: &mut TestAppContext) {
        let Some((dock, cx)) = open_dock(cx).await else {
            return;
        };
        click("draft-row-agent:br-01", cx);
        click("finding-remove-lines", cx);
        assert_eq!(finding_row(&dock, "agent:br-01", cx).detail, "Review body");
        let tab = finding_tabs(&dock, cx).remove(0);
        assert_eq!(
            tab.read_with(cx, |tab, _| tab.edit().placement()),
            "Goes in the review body"
        );
        click("draft-tick-agent:br-01", cx);
        let round = saved_round(&dock);
        let item = round
            .items
            .iter()
            .find(|item| item.key == "agent:br-01")
            .unwrap();
        assert_eq!((item.line, item.include), (None, true));
        let plan = crate::review_round::plan(
            &round,
            &crate::review_round::PlanContext {
                commentable: &crate::review_round::commentable_lines(""),
                sha_on_github: true,
                pending: false,
            },
        );
        assert!(plan.review.comments.is_empty());
        assert_eq!(plan.moved_to_body, ["agent:br-01"]);
    }

    #[gpui::test]
    async fn your_comment_shows_in_the_dock_and_reset_brings_back_the_agents_text(
        cx: &mut TestAppContext,
    ) {
        let Some((dock, cx)) = open_dock(cx).await else {
            return;
        };
        click("draft-row-agent:br-01", cx);
        let tab = finding_tabs(&dock, cx).remove(0);
        let comment = tab.read_with(cx, |tab, _| tab.comment_editor());
        comment.update_in(cx, |editor, window, cx| {
            editor.select_all(&editor::actions::SelectAll, window, cx);
            editor.insert("Fetch the key only when the instance has none.", window, cx);
        });
        cx.run_until_parked();
        assert!(
            finding_row(&dock, "agent:br-01", cx).edited,
            "the dock shows Edited at once"
        );
        let round = saved_round(&dock);
        let item = round
            .items
            .iter()
            .find(|item| item.key == "agent:br-01")
            .unwrap();
        assert_eq!(item.body, "Fetch the key only when the instance has none.");
        assert_eq!(
            tab.read_with(cx, |tab, _| tab.edit().words_line()),
            "156 words, yours has 9"
        );

        click("finding-reset", cx);
        assert!(!finding_row(&dock, "agent:br-01", cx).edited);
        let text = comment.read_with(cx, |editor, cx| editor.text(cx));
        assert!(text.starts_with("`setMcpAccess(true)` reads"), "{text}");
        let round = saved_round(&dock);
        let item = round
            .items
            .iter()
            .find(|item| item.key == "agent:br-01")
            .unwrap();
        assert!(!item.edited && item.body.starts_with("`setMcpAccess(true)` reads"));
    }

    #[gpui::test]
    async fn below_the_floor_opens_on_a_click(cx: &mut TestAppContext) {
        let Some((dock, cx)) = open_dock(cx).await else {
            return;
        };
        assert!(cx.debug_bounds("draft-row-agent:br-01").is_some());
        assert!(cx.debug_bounds("draft-row-agent:gr-03").is_none(), "below the floor starts collapsed");
        assert_eq!(meta(&dock, DraftSectionKind::BelowTheFloor, cx), "5 Medium and Low");

        click("draft-section-Below the floor", cx);
        assert!(cx.debug_bounds("draft-row-agent:gr-03").is_some());
        assert!(cx.debug_bounds("draft-tick-agent:gr-03").is_none(), "below the floor has no ticks");

        click("draft-section-Findings", cx);
        assert!(cx.debug_bounds("draft-row-agent:br-01").is_none());
    }

    /// Opens the Acceptance test tab, as a click on its sidebar row does.
    fn open_acceptance_tab(
        dock: &Dock,
        cx: &mut VisualTestContext,
    ) -> Entity<crate::manual_test_view::ManualTestView> {
        dock.panel.update_in(cx, |panel, window, cx| {
            panel.request_open(crate::OpenReview::AcceptanceTest, window, cx)
        });
        cx.run_until_parked();
        dock.panel
            .read_with(cx, |panel, cx| {
                panel
                    .workspace
                    .upgrade()
                    .and_then(|workspace| {
                        workspace
                            .read(cx)
                            .items_of_type::<crate::manual_test_view::ManualTestView>(cx)
                            .next()
                    })
            })
            .expect("the Acceptance test tab")
    }

    fn tab_ticked(
        tab: &Entity<crate::manual_test_view::ManualTestView>,
        id: &str,
        cx: &mut VisualTestContext,
    ) -> bool {
        tab.read_with(cx, |tab, _| {
            tab.results().cases.iter().any(|case| case.id == id && case.include)
        })
    }

    #[gpui::test]
    async fn a_tick_in_the_acceptance_tab_shows_in_the_dock_and_the_other_way_round(
        cx: &mut TestAppContext,
    ) {
        let Some((dock, cx)) = open_dock(cx).await else {
            return;
        };
        let tab = open_acceptance_tab(&dock, cx);
        assert!(cx.debug_bounds("acceptance-status-bar").is_some());
        assert!(tab_ticked(&tab, "AT9", cx));

        click("case-tick-AT9", cx);
        assert!(!tab_ticked(&tab, "AT9", cx));
        assert_eq!(meta(&dock, DraftSectionKind::AcceptanceCases, cx), "4 of 5");
        assert!(!saved_round(&dock).included().any(|item| item.key == "manual:AT9"));

        click("draft-tick-manual:AT3", cx);
        assert!(!tab_ticked(&tab, "AT3", cx), "the dock untick shows in the tab");
        assert_eq!(meta(&dock, DraftSectionKind::AcceptanceCases, cx), "3 of 5");

        click("draft-tick-manual:AT9", cx);
        assert!(tab_ticked(&tab, "AT9", cx));
        click("case-tick-AT3", cx);
        assert_eq!(meta(&dock, DraftSectionKind::AcceptanceCases, cx), "5 of 5");
        assert!(saved_round(&dock).included().any(|item| item.key == "manual:AT3"));
    }

    #[gpui::test]
    async fn the_open_case_ticks_into_the_draft_from_its_draft_card(cx: &mut TestAppContext) {
        let Some((dock, cx)) = open_dock(cx).await else {
            return;
        };
        let tab = open_acceptance_tab(&dock, cx);
        // The tab opens on the first failed case, AT3.
        assert!(cx.debug_bounds("case-reason").is_some(), "a failed case shows why it fails");
        click("case-draft-tick", cx);
        assert!(!tab_ticked(&tab, "AT3", cx));
        assert_eq!(meta(&dock, DraftSectionKind::AcceptanceCases, cx), "4 of 5");
    }

    #[gpui::test]
    async fn the_screenshots_of_at2_show_one_large_and_all_of_them_in_a_strip(
        cx: &mut TestAppContext,
    ) {
        let Some((dock, cx)) = open_dock_for("pr-47461", cx).await else {
            return;
        };
        open_acceptance_tab(&dock, cx);
        click("case-row-AT2", cx);
        assert!(cx.debug_bounds("evidence-tab-Screenshots").is_some());
        assert!(cx.debug_bounds("evidence-tab-AT2.txt").is_some());
        assert!(cx.debug_bounds("screenshot-large-1").is_some(), "the first screenshot is large");
        for ix in 1..=4 {
            let selector: &'static str = Box::leak(format!("screenshot-thumb-{ix}").into_boxed_str());
            assert!(cx.debug_bounds(selector).is_some(), "the strip shows screenshot {ix}");
        }

        click("screenshot-thumb-2", cx);
        assert!(cx.debug_bounds("screenshot-large-2").is_some());
        assert!(cx.debug_bounds("screenshot-large-1").is_none());

        click("evidence-tab-AT2.txt", cx);
        assert!(cx.debug_bounds("evidence-text").is_some());
        assert!(cx.debug_bounds("screenshot-large-2").is_none());
    }

    fn case_views(dock: &Dock, cx: &mut VisualTestContext) -> Vec<Entity<CaseView>> {
        let workspace = dock
            .panel
            .read_with(cx, |panel, _| panel.workspace.upgrade())
            .unwrap();
        workspace.read_with(cx, |workspace, cx| workspace.items_of_type::<CaseView>(cx).collect())
    }

    fn add(dock: &Dock, kind: AddKind, cx: &mut VisualTestContext) {
        dock.panel
            .update_in(cx, |panel, window, cx| panel.add_draft_item(kind, window, cx));
        cx.run_until_parked();
    }

    fn type_text(editor: &Entity<editor::Editor>, text: &str, cx: &mut VisualTestContext) {
        editor.update_in(cx, |editor, window, cx| {
            editor.select_all(&editor::actions::SelectAll, window, cx);
            editor.insert(text, window, cx);
        });
        cx.run_until_parked();
    }

    fn row(dock: &Dock, kind: DraftSectionKind, key: &str, cx: &mut VisualTestContext) -> Option<DraftRow> {
        draft(dock, cx)
            .sections
            .into_iter()
            .find(|section| section.kind == kind)?
            .rows
            .into_iter()
            .find(|row| row.key == key)
    }

    #[gpui::test]
    async fn add_opens_each_kind_in_a_tab_with_empty_fields(cx: &mut TestAppContext) {
        let Some((dock, cx)) = open_dock(cx).await else {
            return;
        };
        assert!(cx.debug_bounds("draft-add").is_some(), "the dock shows + Add");

        click("draft-add", cx);
        let menu = dock.panel.read_with(cx, |panel, _| panel.draft.add_menu.clone());
        assert!(menu.is_deployed(), "+ Add opens its menu");
        cx.update(|_, cx| menu.hide(cx));
        assert_eq!(
            AddKind::ALL.map(AddKind::label),
            ["Inline comment", "General comment", "Acceptance case", "Screenshot case"]
        );

        // Each entry of the menu calls `add_draft_item` with its kind.
        add(&dock, AddKind::InlineComment, cx);
        let tabs = finding_tabs(&dock, cx);
        assert_eq!(tabs.len(), 1, "Inline comment opens a tab");
        let first_file = dock.panel.read_with(cx, |panel, _| panel.changed_files().into_iter().next());
        tabs[0].read_with(cx, |tab, cx| {
            let edit = tab.edit();
            assert!(edit.own);
            assert_eq!(edit.key, "you:new-1");
            assert_eq!(edit.path, first_file);
            assert_eq!(edit.lines, None);
            assert_eq!(tab.title_editor().read(cx).text(cx), "");
            assert_eq!(tab.comment_editor().read(cx).text(cx), "");
        });
        assert!(cx.debug_bounds("comment-waits-for-title").is_some());

        add(&dock, AddKind::GeneralComment, cx);
        let tabs = finding_tabs(&dock, cx);
        assert_eq!(tabs.len(), 2);
        let general = tabs
            .iter()
            .find(|tab| tab.read_with(cx, |tab, _| tab.key() == "you:new-2"))
            .expect("the general comment's tab");
        general.read_with(cx, |tab, cx| {
            assert_eq!(tab.edit().path, None);
            assert_eq!(tab.edit().placement(), "Goes in the review body");
            assert_eq!(tab.title_editor().read(cx).text(cx), "");
        });
        assert!(cx.debug_bounds("comment-no-lines").is_some());

        add(&dock, AddKind::Case, cx);
        add(&dock, AddKind::ScreenshotCase, cx);
        let views = case_views(&dock, cx);
        let ids: Vec<String> = views
            .iter()
            .map(|view| view.read_with(cx, |view, _| view.case_id().to_string()))
            .collect();
        assert_eq!(ids, ["Y1", "Y2"]);
        for view in &views {
            view.read_with(cx, |view, cx| {
                for field in crate::review_round::CaseField::ALL {
                    let editor = view.field_editor(field).expect("every field");
                    assert_eq!(editor.read(cx).text(cx), "", "{field:?} is empty");
                }
            });
        }
        assert!(cx.debug_bounds("case-waits-for-title").is_some());

        assert_eq!(draft(&dock, cx).count, "5 of 8 in draft", "no title: nothing joins the draft");
        let comment = row(&dock, DraftSectionKind::YourComments, "you:new-2", cx).expect("in Your comments");
        assert!(!comment.ticked && !comment.tickable);
        let case = row(&dock, DraftSectionKind::AcceptanceCases, "manual:Y2", cx).expect("in Acceptance cases");
        assert_eq!(case.title, "Y2 · New case");
        assert!(!case.ticked);
    }

    #[gpui::test]
    async fn your_comment_joins_the_draft_with_its_title(cx: &mut TestAppContext) {
        let Some((dock, cx)) = open_dock(cx).await else {
            return;
        };
        add(&dock, AddKind::GeneralComment, cx);
        let tab = finding_tabs(&dock, cx).remove(0);
        let (title, body) = tab.read_with(cx, |tab, _| (tab.title_editor(), tab.comment_editor()));
        type_text(&body, "The harness has a client already.", cx);
        assert_eq!(draft(&dock, cx).count, "5 of 8 in draft");

        type_text(&title, "Why a second MCP client?", cx);
        let comment = row(&dock, DraftSectionKind::YourComments, "you:new-1", cx).expect("in Your comments");
        assert_eq!(
            (comment.title.as_str(), comment.detail.as_str(), comment.ticked),
            ("Why a second MCP client?", "Review body", true)
        );
        assert_eq!(draft(&dock, cx).count, "6 of 9 in draft");
        assert_eq!(meta(&dock, DraftSectionKind::YourComments, cx), "1 of 1");
        assert!(cx.debug_bounds("comment-waits-for-title").is_none());
        let saved = saved_round(&dock);
        let item = saved.items.iter().find(|item| item.key == "you:new-1").unwrap();
        assert!(item.include);
        assert_eq!(item.title.as_deref(), Some("Why a second MCP client?"));
        assert_eq!(item.body, "The harness has a client already.");
        assert_eq!(
            tab.read_with(cx, |tab, cx| tab.title_editor().read(cx).text(cx)),
            "Why a second MCP client?"
        );

        type_text(&title, "", cx);
        assert_eq!(draft(&dock, cx).count, "5 of 8 in draft", "with no title it leaves the draft");

        click("comment-delete", cx);
        assert!(finding_tabs(&dock, cx).is_empty(), "Delete closes the tab");
        assert!(row(&dock, DraftSectionKind::YourComments, "you:new-1", cx).is_none());
    }

    #[gpui::test]
    async fn an_inline_comment_goes_on_the_lines_you_drag(cx: &mut TestAppContext) {
        let Some((dock, cx)) = open_dock(cx).await else {
            return;
        };
        add(&dock, AddKind::InlineComment, cx);
        let tab = finding_tabs(&dock, cx).remove(0);
        let title = tab.read_with(cx, |tab, _| tab.title_editor());
        type_text(&title, "Close the client", cx);
        let path = tab.read_with(cx, |tab, _| tab.edit().path.clone()).expect("a file");
        dock.panel.update(cx, |panel, cx| panel.set_finding_lines("you:new-1", Some((2, 3)), cx));
        cx.run_until_parked();
        let name = std::path::Path::new(&path).file_name().unwrap().to_string_lossy().into_owned();
        let comment = row(&dock, DraftSectionKind::YourComments, "you:new-1", cx).expect("in Your comments");
        assert_eq!(comment.detail, format!("{name}:2–3"));
        assert_eq!(
            tab.read_with(cx, |tab, _| tab.edit().placement()),
            format!("Goes inline on {name}:2–3")
        );
    }

    #[gpui::test]
    async fn your_case_joins_acceptance_cases_with_its_title(cx: &mut TestAppContext) {
        let Some((dock, cx)) = open_dock(cx).await else {
            return;
        };
        add(&dock, AddKind::Case, cx);
        let view = case_views(&dock, cx).remove(0);
        let field = |field| view.read_with(cx, |view, _| view.field_editor(field)).expect("the field");
        let title = field(crate::review_round::CaseField::Title);
        let steps = field(crate::review_round::CaseField::Steps);
        type_text(&steps, "Open the page\n2. Click Save", cx);
        assert_eq!(draft(&dock, cx).count, "5 of 8 in draft");
        type_text(&title, "The banner hides the Save button", cx);

        let case = row(&dock, DraftSectionKind::AcceptanceCases, "manual:Y1", cx).expect("in Acceptance cases");
        assert_eq!(case.title, "Y1 · The banner hides the Save button");
        assert!(case.ticked && case.tickable);
        assert_eq!(draft(&dock, cx).count, "6 of 9 in draft");
        let results = dock.panel.read_with(cx, |panel, _| panel.state.manual_results.clone()).expect("results");
        let on_disk = crate::manual_test_view::load_results(&results.0).expect("results.json");
        let y1 = on_disk.cases.iter().find(|case| case.id == "Y1").expect("Y1 on disk");
        assert!(y1.include && y1.is_yours());
        assert_eq!(y1.title, "The banner hides the Save button");
        assert_eq!(y1.steps, ["Open the page", "Click Save"]);
        assert!(cx.debug_bounds("case-waits-for-title").is_none());

        click("case-delete", cx);
        assert!(case_views(&dock, cx).is_empty(), "Delete closes the tab");
        assert!(row(&dock, DraftSectionKind::AcceptanceCases, "manual:Y1", cx).is_none());
        assert_eq!(draft(&dock, cx).count, "5 of 8 in draft");
    }
}

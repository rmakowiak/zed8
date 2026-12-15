//! An acceptance test case of the review draft in its own editor tab: the
//! dock opens it, and the tab writes your text into the draft store.

use super::*;
use crate::{
    case_view::CaseView,
    review_round::{self, CaseField, Item, YourShot},
    review_send, review_state,
};

impl ReviewPanel {
    /// Opens acceptance test case `case_id` in its tab, or focuses the tab
    /// that has it.
    pub(crate) fn open_case_tab(
        &mut self,
        case_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };
        let Some(tab) = review_state::case_tab(&self.state, case_id) else {
            self.toast(format!("The acceptance test has no case {case_id}."), cx);
            return;
        };
        let panel = cx.weak_entity();
        workspace.update(cx, |workspace, cx| {
            let existing = workspace
                .items_of_type::<CaseView>(cx)
                .find(|view| view.read(cx).case_id() == case_id);
            if let Some(view) = existing {
                workspace.activate_item(&view, true, true, window, cx);
                return;
            }
            let view = cx.new(|cx| CaseView::new(tab, panel, window, cx));
            workspace.active_pane().update(cx, |pane, cx| {
                pane.add_item(Box::new(view), true, true, None, window, cx);
            });
        });
    }

    /// Gives every open case tab the newest state of its case.
    pub(crate) fn refresh_case_tabs(&self, cx: &mut Context<Self>) {
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };
        let views: Vec<Entity<CaseView>> =
            workspace.read(cx).items_of_type::<CaseView>(cx).collect();
        for view in views {
            let case_id = view.read(cx).case_id().to_string();
            if let Some(tab) = review_state::case_tab(&self.state, &case_id) {
                view.update(cx, |view, cx| view.set_tab(tab, cx));
            }
        }
    }

    /// Changes your part of case `case_id` in the open round.
    fn edit_case(
        &mut self,
        case_id: &str,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut Item, &Path),
    ) {
        let (Some(dir), Some((path, results))) = (
            self.state.review_dir.clone(),
            self.state.manual_results.as_ref(),
        ) else {
            self.toast("The review draft needs an acceptance test.", cx);
            return;
        };
        let Some(case) = results
            .cases
            .iter()
            .find(|case| case.id == case_id)
            .cloned()
        else {
            return;
        };
        let results_dir = path
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| dir.clone());
        self.edit_draft(cx, |round| {
            let copies = review_send::round_files(&dir, round.number);
            let manual = review_send::manual_case_with_copies(&case, &results_dir, &copies);
            review_round::edit_case(round, &manual, |item| change(item, &copies.join(&case.id)));
        });
    }

    pub(crate) fn set_case_field(
        &mut self,
        case_id: &str,
        field: CaseField,
        text: String,
        cx: &mut Context<Self>,
    ) {
        let own = self.state.manual_results.as_ref().is_some_and(|(_, results)| {
            results
                .cases
                .iter()
                .any(|case| case.id == case_id && case.is_yours())
        });
        if own {
            if self.refuse_posted_edit(cx) {
                return;
            }
            self.set_your_case_field(case_id, field, text, cx);
            return;
        }
        self.edit_case(case_id, cx, |item, _| item.set_case_field(field, text));
    }

    /// A case of yours keeps its text in `results.json`, as in the
    /// Acceptance test tab. Its first title ticks it into the draft, and
    /// with no title it leaves the draft.
    fn set_your_case_field(
        &mut self,
        case_id: &str,
        field: CaseField,
        text: String,
        cx: &mut Context<Self>,
    ) {
        let Some((path, mut results)) = self.state.manual_results.clone() else {
            return;
        };
        let Some(case) = results
            .cases
            .iter_mut()
            .find(|case| case.id == case_id && case.is_yours())
        else {
            return;
        };
        let text = text.trim().to_string();
        match field {
            CaseField::Title => case.set_title(&text),
            CaseField::Expected => case.expected = text,
            CaseField::Observed => case.observed = text,
            CaseField::Steps => {
                case.steps = text
                    .lines()
                    .map(|step| without_step_number(step).to_string())
                    .filter(|step| !step.is_empty())
                    .collect()
            }
            CaseField::WhyItFails => case.error = text,
        }
        if let Err(error) = crate::manual_test_view::write_your_case(&path, case) {
            self.toast(format!("Cannot save the case: {error:#}"), cx);
            return;
        }
        self.set_manual_results(path, results, cx);
    }

    pub(crate) fn set_case_caption(
        &mut self,
        case_id: &str,
        path: PathBuf,
        caption: String,
        cx: &mut Context<Self>,
    ) {
        self.edit_case(case_id, cx, |item, _| item.set_caption(&path, caption));
    }

    pub(crate) fn reset_case_text(&mut self, case_id: &str, cx: &mut Context<Self>) {
        self.edit_case(case_id, cx, |item, _| item.reset_case_text());
    }

    /// Ticks a screenshot of a case for the post. A screenshot of the test
    /// is ticked in `results.json`, as in the Acceptance test tab.
    pub(crate) fn tick_case_shot(
        &mut self,
        case_id: &str,
        shot: &review_state::CaseShot,
        ticked: bool,
        cx: &mut Context<Self>,
    ) {
        if shot.yours {
            let path = shot.path.clone();
            self.edit_case(case_id, cx, |item, _| {
                for your_shot in item
                    .yours
                    .shots
                    .iter_mut()
                    .filter(|your_shot| your_shot.path == path)
                {
                    your_shot.ticked = ticked;
                }
            });
            return;
        }
        let (Some(pr), Some(dir)) = (self.state.pr.clone(), self.state.review_dir.clone()) else {
            return;
        };
        if self.refuse_posted_edit(cx) {
            return;
        }
        let Some((path, results)) = self.state.manual_results.as_mut() else {
            return;
        };
        let Some(case) = results.cases.iter_mut().find(|case| case.id == case_id) else {
            return;
        };
        let mut attach = case.attached();
        attach.retain(|file| *file != shot.file);
        if ticked {
            attach.push(shot.file.clone());
        }
        if let Err(error) = crate::manual_test_view::write_attach(path, case_id, &attach) {
            self.toast(
                format!("Cannot save the acceptance test case: {error:#}"),
                cx,
            );
            return;
        }
        case.attach = Some(attach);
        let (path, results) = (path.clone(), results.clone());
        crate::panel_state::sync_manual_items(&dir, &pr, &mut self.state.rounds, &path, &results);
        self.push_draft_keys(cx);
        cx.notify();
    }

    /// Adds screenshots that you took, pasted or dropped to a case. Zed8
    /// keeps them in the round folder, so a new run of the test keeps them.
    pub(crate) fn add_case_shots(
        &mut self,
        case_id: &str,
        files: Vec<(Vec<u8>, String)>,
        cx: &mut Context<Self>,
    ) {
        if files.is_empty() {
            return;
        }
        let mut error = None;
        self.edit_case(case_id, cx, |item, folder| {
            for (bytes, extension) in files {
                let mut number = item.yours.shots.len() + 1;
                let path = loop {
                    let path = folder.join(format!("you-{number}.{extension}"));
                    if !path.exists() {
                        break path;
                    }
                    number += 1;
                };
                match std::fs::create_dir_all(folder).and_then(|()| std::fs::write(&path, &bytes)) {
                    Ok(()) => item.yours.shots.push(YourShot { path, ticked: true }),
                    Err(write_error) => error = Some(write_error),
                }
            }
        });
        if let Some(error) = error {
            self.toast(format!("Cannot save the screenshot: {error}"), cx);
        }
    }
}

/// "2. Open the page" is the step "Open the page": the tab numbers the steps.
fn without_step_number(step: &str) -> &str {
    let step = step.trim();
    let digits = step.chars().take_while(char::is_ascii_digit).count();
    match step[digits..].strip_prefix('.') {
        Some(rest) if digits > 0 => rest.trim_start(),
        _ => step,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        case_view::CaseView,
        github::GlobalGitHub,
        review_round::{CaseField, Round},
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
        workspace: Entity<Workspace>,
        fs: Arc<FakeFs>,
        _data: crate::paths::DataRootGuard,
    }

    async fn open_dock<'a>(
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
        fs.insert_tree(&review.worktree, serde_json::json!({}))
            .await;
        let project = Project::test(fs.clone(), [review.worktree.as_path()], cx).await;
        let (workspace, cx) =
            cx.add_window_view(|window, cx| Workspace::test_new(project, window, cx));
        let panel = workspace.update_in(cx, |workspace, window, cx| {
            let panel = add_review_panel(workspace, window, cx);
            workspace.open_panel::<ReviewPanel>(window, cx);
            panel
        });
        cx.run_until_parked();
        Some((
            Dock {
                review,
                panel,
                workspace,
                fs,
                _data: data,
            },
            cx,
        ))
    }

    /// Debug selectors live as long as the test.
    fn selector(text: String) -> &'static str {
        text.leak()
    }

    fn click(selector: &str, cx: &mut VisualTestContext) {
        let selector = self::selector(selector.to_string());
        let bounds = cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("nothing on screen is {selector}"));
        cx.simulate_click(bounds.center(), Modifiers::none());
        cx.run_until_parked();
    }

    fn case_tabs(dock: &Dock, cx: &mut VisualTestContext) -> Vec<Entity<CaseView>> {
        dock.workspace.read_with(cx, |workspace, cx| {
            workspace.items_of_type::<CaseView>(cx).collect()
        })
    }

    fn active_case(dock: &Dock, cx: &mut VisualTestContext) -> Option<String> {
        dock.workspace.read_with(cx, |workspace, cx| {
            let item = workspace.active_item(cx)?;
            let view = item.downcast::<CaseView>()?;
            Some(view.read(cx).case_id().to_string())
        })
    }

    fn open_tab(dock: &Dock, case_id: &str, cx: &mut VisualTestContext) -> Entity<CaseView> {
        click(&format!("draft-row-manual:{case_id}"), cx);
        case_tabs(dock, cx)
            .into_iter()
            .find(|view| view.read_with(cx, |view, _| view.case_id() == case_id))
            .expect("the case tab")
    }

    fn type_into(
        view: &Entity<CaseView>,
        field: CaseField,
        text: &str,
        cx: &mut VisualTestContext,
    ) {
        let editor = view.read_with(cx, |view, _| {
            view.field_editor(field).expect("the field editor")
        });
        editor.update_in(cx, |editor, window, cx| editor.set_text(text, window, cx));
        cx.run_until_parked();
    }

    fn saved_round(dock: &Dock) -> Round {
        let json = std::fs::read_to_string(crate::review_round::round_path(
            &dock.review.review_dir(),
            1,
        ))
        .unwrap();
        serde_json::from_str(&json).unwrap()
    }

    fn dock_row(
        dock: &Dock,
        key: &str,
        cx: &mut VisualTestContext,
    ) -> crate::review_state::DraftRow {
        dock.panel.read_with(cx, |panel, _| {
            crate::review_state::draft_sections(&panel.state)
                .sections
                .into_iter()
                .flat_map(|section| section.rows)
                .find(|row| row.key == key)
                .expect("the row in the dock")
        })
    }

    #[gpui::test]
    async fn each_case_opens_in_its_own_tab_and_opening_it_again_focuses_that_tab(
        cx: &mut TestAppContext,
    ) {
        let Some((dock, cx)) = open_dock("pr-47233", cx).await else {
            return;
        };
        click("draft-tick-manual:AT9", cx);
        assert!(case_tabs(&dock, cx).is_empty(), "a tick opens no tab");

        open_tab(&dock, "AT5", cx);
        assert_eq!(case_tabs(&dock, cx).len(), 1);
        assert_eq!(active_case(&dock, cx).as_deref(), Some("AT5"));

        open_tab(&dock, "AT9", cx);
        assert_eq!(case_tabs(&dock, cx).len(), 2, "two cases, two tabs");
        assert_eq!(active_case(&dock, cx).as_deref(), Some("AT9"));

        open_tab(&dock, "AT5", cx);
        assert_eq!(case_tabs(&dock, cx).len(), 2, "no second tab for AT5");
        assert_eq!(active_case(&dock, cx).as_deref(), Some("AT5"));
    }

    #[gpui::test]
    async fn your_text_saves_as_you_type_and_the_dock_shows_it_at_once(cx: &mut TestAppContext) {
        let Some((dock, cx)) = open_dock("pr-47233", cx).await else {
            return;
        };
        let view = open_tab(&dock, "AT5", cx);
        assert!(cx.debug_bounds("case-your-text-Why it fails").is_none());

        type_into(&view, CaseField::WhyItFails, "Only on the first run.", cx);
        let row = dock_row(&dock, "manual:AT5", cx);
        assert!(row.edited, "the dock shows Edited");
        assert_eq!(row.detail, "Only on the first run");
        assert!(
            cx.debug_bounds("case-your-text-Why it fails").is_some(),
            "the field has the blue mark"
        );
        assert!(cx.debug_bounds("case-your-text-Observed").is_none());
        let round = saved_round(&dock);
        let item = round
            .items
            .iter()
            .find(|item| item.key == "manual:AT5")
            .unwrap();
        assert_eq!(
            item.yours.field(CaseField::WhyItFails),
            Some("Only on the first run.")
        );
        assert!(item.body.contains("Why it fails: Only on the first run."));

        type_into(
            &view,
            CaseField::Title,
            "Owner setup fails on the first run",
            cx,
        );
        assert_eq!(
            dock_row(&dock, "manual:AT5", cx).title,
            "AT5 · Owner setup fails on the first run"
        );
    }

    #[gpui::test]
    async fn reset_brings_back_the_test_text(cx: &mut TestAppContext) {
        let Some((dock, cx)) = open_dock("pr-47233", cx).await else {
            return;
        };
        let view = open_tab(&dock, "AT5", cx);
        let source = view.read_with(cx, |view, cx| {
            view.field_editor(CaseField::Observed)
                .expect("the Observed editor")
                .read(cx)
                .text(cx)
        });
        type_into(&view, CaseField::Observed, "My words", cx);
        assert!(dock_row(&dock, "manual:AT5", cx).edited);

        click("case-reset", cx);
        assert!(!dock_row(&dock, "manual:AT5", cx).edited);
        let text = view.read_with(cx, |view, cx| {
            view.field_editor(CaseField::Observed)
                .expect("the Observed editor")
                .read(cx)
                .text(cx)
        });
        assert_eq!(text, source);
        assert!(cx.debug_bounds("case-your-text-Observed").is_none());
        let round = saved_round(&dock);
        let item = round
            .items
            .iter()
            .find(|item| item.key == "manual:AT5")
            .unwrap();
        assert!(!item.edited && item.yours.text.is_empty());
    }

    #[gpui::test]
    async fn at5_of_pr_46664_opens_with_its_three_real_screenshots(cx: &mut TestAppContext) {
        let Some((dock, cx)) = open_dock("pr-46664", cx).await else {
            return;
        };
        open_tab(&dock, "AT5", cx);
        for ix in 0..3 {
            assert!(
                cx.debug_bounds(selector(format!("case-shot-{ix}")))
                    .is_some(),
                "screenshot {ix}"
            );
        }
        assert!(cx.debug_bounds("case-shot-3").is_none());

        click("case-shot-tick-0", cx);
        let results_path = dock
            .review
            .review_dir()
            .join("acceptance-test")
            .join("results.json");
        let results = crate::manual_test_view::load_results(&results_path).unwrap();
        let at5 = results.cases.iter().find(|case| case.id == "AT5").unwrap();
        assert!(
            at5.attached()
                .contains(&"evidence/AT5-1-renamed.jpg".to_string())
        );
        let round = saved_round(&dock);
        let item = round
            .items
            .iter()
            .find(|item| item.key == "manual:AT5")
            .unwrap();
        assert_eq!(item.attachments.len(), 2, "the renamed screenshot goes too");
    }

    /// The test project reads a fake file system: put the evidence file
    /// there, so that the editor tab can open it.
    async fn fake_evidence_file(dock: &Dock, name: &str, cx: &mut VisualTestContext) -> std::path::PathBuf {
        let folder = dock.review.review_dir().join("acceptance-test").join("evidence");
        let path = folder.join(name);
        let text = std::fs::read_to_string(&path).unwrap();
        dock.fs.insert_tree(&folder, serde_json::json!({ name: text })).await;
        cx.run_until_parked();
        path
    }

    fn active_editor_path(dock: &Dock, cx: &mut VisualTestContext) -> Option<std::path::PathBuf> {
        dock.workspace.read_with(cx, |workspace, cx| {
            let editor = workspace.active_item(cx)?.downcast::<editor::Editor>()?;
            let buffer = editor.read(cx).buffer().read(cx).as_singleton()?;
            let file = buffer.read(cx).file()?;
            Some(file.as_local()?.abs_path(cx))
        })
    }

    #[gpui::test]
    async fn the_case_tab_shows_the_proof_and_a_file_opens_in_its_own_tab(cx: &mut TestAppContext) {
        let Some((dock, cx)) = open_dock("pr-47233", cx).await else {
            return;
        };
        let path = fake_evidence_file(&dock, "AT3.txt", cx).await;
        open_tab(&dock, "AT3", cx);
        assert!(cx.debug_bounds("case-proof").is_some());
        assert!(cx.debug_bounds("case-failing-lines").is_some());
        assert!(cx.debug_bounds("case-evidence-AT3-run2.txt").is_some());

        click("case-evidence-AT3.txt", cx);
        assert_eq!(active_editor_path(&dock, cx), Some(path));
    }

    #[gpui::test]
    async fn the_footer_tick_takes_the_case_out_of_the_draft(cx: &mut TestAppContext) {
        let Some((dock, cx)) = open_dock("pr-47233", cx).await else {
            return;
        };
        open_tab(&dock, "AT3", cx);
        click("case-tab-draft-tick", cx);
        assert!(!dock_row(&dock, "manual:AT3", cx).ticked);
        assert!(!saved_round(&dock).included().any(|item| item.key == "manual:AT3"));
    }

    fn open_acceptance_tab(dock: &Dock, cx: &mut VisualTestContext) {
        dock.panel.update_in(cx, |panel, window, cx| {
            panel.request_open(crate::OpenReview::AcceptanceTest, window, cx)
        });
        cx.run_until_parked();
    }

    #[gpui::test]
    async fn the_acceptance_case_reads_in_one_column_with_one_evidence_row(cx: &mut TestAppContext) {
        let Some((dock, cx)) = open_dock("pr-47233", cx).await else {
            return;
        };
        let path = fake_evidence_file(&dock, "AT3.txt", cx).await;
        open_acceptance_tab(&dock, cx);
        assert!(cx.debug_bounds("case-reason").is_some(), "the tab opens on AT3");
        assert!(cx.debug_bounds("case-small-facts").is_some());
        assert!(cx.debug_bounds("evidence-row").is_some());
        assert!(cx.debug_bounds("evidence-failing-lines").is_none(), "the row starts closed");

        assert!(cx.debug_bounds("case-more-steps").is_some(), "AT3 has nine steps");
        click("case-more-steps", cx);
        assert!(cx.debug_bounds("case-more-steps").is_none());

        click("evidence-row", cx);
        assert!(cx.debug_bounds("evidence-failing-lines").is_some());

        click("evidence-file-AT3.txt", cx);
        assert_eq!(active_editor_path(&dock, cx), Some(path));
    }
}

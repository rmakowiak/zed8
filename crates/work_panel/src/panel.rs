use crate::{
    LIST_CONTEXT, SwapFlags, chip, group_by_status, is_ready, pr_chip, priority_label,
    preview::{IssuePreview, ProjectPreview},
    section, start, swap_rows, worktree_chip,
};
use editor::{Editor, EditorEvent};
use gpui::{
    Action, App, AppContext as _, Bounds, ClipboardItem, Context, DismissEvent, Entity,
    EventEmitter, FocusHandle, Focusable, MouseButton, Pixels, Point, Render, Subscription, Task,
    WeakEntity, Window, actions, anchored, canvas, deferred, point, px,
};
use n8n_worktree_manager::{
    Manager,
    github::PrStatus,
    linear::{IssueRow, ProjectSummary, ProjectView},
    settings::Settings,
    system::RealSystem,
};
use n8n_worktree_manager::reviews::ReviewCache;
use std::{
    cell::Cell,
    collections::{HashMap, HashSet},
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};
use ui::{Checkbox, CommonAnimationExt as _, ContextMenu, ToggleState, Tooltip, prelude::*};
use util::ResultExt as _;
use workspace::{
    StatusItemView, Workspace,
    dock::{DockPosition, Panel, PanelEvent},
};

mod reviews;

pub(crate) use reviews::ReviewEntry;
use reviews::{ReviewEntries, compute_entries, swap_entries};

actions!(
    work_panel,
    [
        /// Opens or focuses the Work panel: your Linear issues and their worktrees.
        ToggleFocus,
        /// Opens the worktree of the selected issue, or creates it.
        StartWork,
        /// Shows the selected issue in the preview tab.
        OpenPreview,
        /// Shows the actions of the selected issue.
        ToggleActions,
        /// Opens the selected issue in Linear.
        OpenInLinear,
        /// Starts Claude Code about the selected issue, with no worktree.
        AskClaude,
        /// Copies the Linear branch name of the selected issue.
        CopyBranch,
        /// Copies the key and the title of the selected issue.
        CopyKeyAndTitle,
        /// Copies the Linear URL of the selected issue.
        CopyUrl,
        /// Starts the agent review of the selected review row in its worktree.
        RunAgentReview,
        /// Starts the acceptance test of the selected review row in its worktree.
        RunManualTest,
        /// Opens the "Files changed" tab of the selected review PR on GitHub.
        OpenFilesChanged,
        /// Copies the link of the selected review PR.
        CopyPrLink,
        /// Hides the selected review until GitHub asks you again.
        HideReview,
    ]
);

/// Linear is asked again this often while Zed8 runs.
const REFRESH_INTERVAL: Duration = Duration::from_secs(5 * 60);
/// The worktrees' setup progress is read from meta.json this often.
const LOCAL_INTERVAL: Duration = Duration::from_secs(3);
/// The project search waits this long after the last key.
const SEARCH_DELAY: Duration = Duration::from_millis(300);
/// A row that changed in a swap is highlighted this long.
const FLASH: Duration = Duration::from_millis(1200);

/// The call that a sync runs now. Linear goes first, because the reviews
/// join my issues.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SyncCall {
    Linear,
    GitHub,
}

impl SyncCall {
    fn loading_text(self) -> &'static str {
        match self {
            SyncCall::Linear => "Loading your issues from Linear…",
            SyncCall::GitHub => "Loading your reviews from GitHub…",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    UpNext,
    Project,
}

struct ActionsMenu {
    menu: Entity<ContextMenu>,
    position: Point<Pixels>,
    _subscription: Subscription,
}

pub struct WorkPanel {
    workspace: WeakEntity<Workspace>,
    focus_handle: FocusHandle,
    position: DockPosition,
    /// Made on a background thread, because loading the settings starts a
    /// process.
    manager: Option<Arc<Manager>>,
    rows: Vec<IssueRow>,
    /// When Linear answered last.
    synced_at: Option<Instant>,
    /// The call that runs now, while a sync runs.
    sync_call: Option<SyncCall>,
    /// The caches were read. Until then the list is empty, so a later start
    /// does not show placeholders for a moment.
    cache_read: bool,
    /// The issues came from the cache or from Linear. Until then their
    /// sections show placeholders.
    issues_loaded: bool,
    /// The reviews came from the cache or from GitHub.
    reviews_loaded: bool,
    /// The rows that the last swap added, which show a "New" tag.
    new_keys: HashSet<String>,
    /// The rows that the last swap changed, while they flash.
    flashing: HashSet<String>,
    /// Counts the swaps, so a local poll that read the data from before a
    /// swap does not put it back.
    swaps: u64,
    error: Option<String>,
    tab: Tab,
    filter: Entity<Editor>,
    /// The key of the selected issue.
    selected: Option<String>,
    /// Where the selected row was drawn last, for the actions menu.
    selected_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    actions_menu: Option<ActionsMenu>,
    /// The PR of each worktree, by worktree name.
    prs: HashMap<String, PrStatus>,
    my_projects: Option<Vec<ProjectSummary>>,
    picker_open: bool,
    search: Entity<Editor>,
    /// The projects that match the search text, mine first.
    search_results: Option<Vec<ProjectSummary>>,
    project: Option<(ProjectView, Vec<IssueRow>)>,
    project_loading: bool,
    show_finished: bool,
    /// The last fetch of review requests, from the cache at start.
    reviews: Option<ReviewCache>,
    /// Why the last GitHub fetch failed.
    review_error: Option<String>,
    review_entries: ReviewEntries,
    /// "Reviewed, waiting on author" is open.
    waiting_open: bool,
    _refresh_task: Task<()>,
    _local_task: Task<()>,
    _search_task: Task<()>,
    _project_task: Task<()>,
    _pr_task: Task<()>,
    _flash_task: Task<()>,
    _subscriptions: Vec<Subscription>,
}

impl WorkPanel {
    pub fn new(workspace: WeakEntity<Workspace>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let filter = cx.new(|cx| {
            let mut editor = Editor::single_line(window, cx);
            editor.set_placeholder_text("Filter issues and reviews", window, cx);
            editor
        });
        let search = cx.new(|cx| {
            let mut editor = Editor::single_line(window, cx);
            editor.set_placeholder_text("Search projects", window, cx);
            editor
        });
        let subscriptions = vec![
            cx.subscribe(&filter, |_, _, event: &EditorEvent, cx| {
                if matches!(event, EditorEvent::BufferEdited) {
                    cx.notify();
                }
            }),
            cx.subscribe(&search, |panel, _, event: &EditorEvent, cx| {
                if matches!(event, EditorEvent::BufferEdited) {
                    panel.search_projects(cx);
                }
            }),
        ];
        let refresh_task = cx.spawn_in(window, async move |this, cx| {
            util::shell_env_loaded().await;
            let (manager, issues_cached, rows, reviews, entries) = cx
                .background_spawn(async move {
                    let manager = Arc::new(Manager::new(Settings::load(), Arc::new(RealSystem)));
                    let wt_home = &manager.settings().wt_home;
                    let issues_cached = n8n_worktree_manager::linear::cache_path(wt_home).is_file();
                    let rows = manager.cached_issues();
                    let reviews = n8n_worktree_manager::reviews::read_cache(wt_home);
                    let entries = match (&rows, &reviews) {
                        (Ok(rows), Some(cache)) => compute_entries(&manager, cache, rows),
                        _ => ReviewEntries::default(),
                    };
                    (manager, issues_cached, rows, reviews, entries)
                })
                .await;
            let updated = this.update(cx, |panel, cx| {
                panel.manager = Some(manager);
                panel.cache_read = true;
                panel.reviews_loaded = reviews.is_some();
                panel.reviews = reviews;
                panel.review_entries = entries;
                match rows {
                    Ok(rows) => {
                        panel.issues_loaded = issues_cached;
                        panel.set_rows(rows, cx);
                    }
                    Err(error) => panel.error = Some(format!("{error:#}")),
                }
                panel._local_task = panel.poll_local(cx);
                cx.notify();
            });
            if updated.is_err() {
                return;
            }
            loop {
                let Ok(task) = this.update(cx, |panel, cx| panel.refresh(cx)) else {
                    return;
                };
                task.await;
                this.update_in(cx, |panel, window, cx| {
                    if let Some(manager) = panel.manager.clone() {
                        crate::cleanup::clean_up_merged(panel.workspace.clone(), manager, window, cx);
                    }
                })
                .log_err();
                cx.background_executor().timer(REFRESH_INTERVAL).await;
            }
        });
        Self {
            workspace,
            focus_handle: cx.focus_handle(),
            position: DockPosition::Right,
            manager: None,
            rows: Vec::new(),
            synced_at: None,
            sync_call: None,
            cache_read: false,
            issues_loaded: false,
            reviews_loaded: false,
            new_keys: HashSet::new(),
            flashing: HashSet::new(),
            swaps: 0,
            error: None,
            tab: Tab::UpNext,
            filter,
            selected: None,
            selected_bounds: Rc::new(Cell::new(None)),
            actions_menu: None,
            prs: HashMap::new(),
            my_projects: None,
            picker_open: false,
            search,
            search_results: None,
            project: None,
            project_loading: false,
            show_finished: false,
            reviews: None,
            review_error: None,
            review_entries: ReviewEntries::default(),
            waiting_open: false,
            _refresh_task: refresh_task,
            _local_task: Task::ready(()),
            _search_task: Task::ready(()),
            _project_task: Task::ready(()),
            _pr_task: Task::ready(()),
            _flash_task: Task::ready(()),
            _subscriptions: subscriptions,
        }
    }

    /// "Linear: synced 1m ago", for the status bar.
    pub fn sync_text(&self) -> String {
        if self.sync_call.is_some() {
            return "Linear: syncing…".to_string();
        }
        if self.error.is_some() && self.synced_at.is_none() {
            return "Linear: not synced".to_string();
        }
        match self.synced_at {
            Some(at) => match at.elapsed().as_secs() / 60 {
                0 => "Linear: synced just now".to_string(),
                minutes => format!("Linear: synced {minutes}m ago"),
            },
            None => "Linear: from the cache".to_string(),
        }
    }

    fn set_rows(&mut self, rows: Vec<IssueRow>, cx: &mut Context<Self>) {
        self.rows = rows;
        if self.selected.is_none() {
            self.selected = self.visible_rows(cx).first().map(|row| row.issue.identifier.clone());
        }
    }

    /// The first start, with no cache: sections show placeholders, and a
    /// section fills as soon as its call returns.
    fn first_start(&self) -> bool {
        !self.issues_loaded || !self.reviews_loaded
    }

    /// Asks Linear for your open issues and joins them with the worktrees,
    /// then GitHub for the reviews. Data that showed before is swapped for
    /// the new data in one step, when all calls are done.
    pub fn refresh(&mut self, cx: &mut Context<Self>) -> Task<()> {
        let Some(manager) = self.manager.clone() else {
            return Task::ready(());
        };
        if self.sync_call.is_some() {
            return Task::ready(());
        }
        self.sync_call = Some(SyncCall::Linear);
        cx.notify();
        cx.spawn(async move |this, cx| {
            let rows = cx
                .background_spawn({
                    let manager = manager.clone();
                    async move { manager.issues(&manager.linear()).map_err(|error| format!("{error:#}")) }
                })
                .await;
            let Ok(held_rows) = this.update(cx, |panel, cx| {
                panel.sync_call = Some(SyncCall::GitHub);
                cx.notify();
                if panel.issues_loaded {
                    return Some(rows.clone());
                }
                panel.take_rows(rows.clone(), cx);
                None
            }) else {
                return;
            };
            let (reviews, entries) = cx
                .background_spawn(async move {
                    // Without Linear, the cached issues still join the reviews.
                    let mine = match rows {
                        Ok(rows) => rows,
                        Err(_) => manager.cached_issues().unwrap_or_default(),
                    };
                    let issues: Vec<_> = mine.iter().map(|row| row.issue.clone()).collect();
                    let reviews = manager.fetch_reviews(&manager.linear(), &issues);
                    let entries = reviews.as_ref().ok().map(|cache| compute_entries(&manager, cache, &mine));
                    (reviews.map_err(|error| format!("{error:#}")), entries)
                })
                .await;
            this.update(cx, |panel, cx| panel.finish_sync(held_rows, reviews, entries, cx))
                .ok();
        })
    }

    /// The issues that Linear returned, or its error, with no swap.
    fn take_rows(&mut self, rows: Result<Vec<IssueRow>, String>, cx: &mut Context<Self>) {
        self.swaps += 1;
        match rows {
            Ok(rows) => {
                self.set_rows(rows, cx);
                self.synced_at = Some(Instant::now());
                self.error = None;
                self.load_prs(cx);
            }
            Err(error) => self.error = Some(error),
        }
        self.issues_loaded = true;
    }

    /// All calls are done: the new data replaces the old in one step. Rows
    /// keep their order, new rows go to the end of their section, and the
    /// rows that changed flash once.
    fn finish_sync(
        &mut self,
        rows: Option<Result<Vec<IssueRow>, String>>,
        reviews: Result<ReviewCache, String>,
        entries: Option<ReviewEntries>,
        cx: &mut Context<Self>,
    ) {
        self.sync_call = None;
        self.swaps += 1;
        let mut flags = SwapFlags::default();
        match reviews {
            Ok(cache) => {
                self.reviews = Some(cache);
                self.review_error = None;
            }
            Err(error) => self.review_error = Some(error),
        }
        if let Some(entries) = entries {
            if self.reviews_loaded {
                let (entries, review_flags) = swap_entries(&self.review_entries, entries);
                self.review_entries = entries;
                flags.extend(review_flags);
            } else {
                self.review_entries = entries;
            }
        }
        self.reviews_loaded = true;
        match rows {
            Some(Ok(rows)) => {
                let (rows, row_flags) =
                    swap_rows(&self.rows, rows, |row| &row.issue.identifier, |row| &row.issue.status);
                flags.extend(row_flags);
                self.take_rows(Ok(rows), cx);
            }
            Some(Err(error)) => self.take_rows(Err(error), cx),
            None => {}
        }
        self.show_swap(flags, cx);
        cx.notify();
    }

    fn show_swap(&mut self, flags: SwapFlags, cx: &mut Context<Self>) {
        self.new_keys = flags.new;
        self.flashing = flags.changed;
        if self.flashing.is_empty() {
            return;
        }
        self._flash_task = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(FLASH).await;
            this.update(cx, |panel, cx| {
                panel.flashing.clear();
                cx.notify();
            })
            .ok();
        });
    }

    /// Reads the setup progress of the worktrees from meta.json, so a row
    /// shows "setting up 3/6" while `provision` runs. The issues and the
    /// reviews stay the ones on screen, so nothing moves between swaps.
    fn poll_local(&mut self, cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(LOCAL_INTERVAL).await;
                let Ok((Some(manager), reviews, issues, swaps)) = this.read_with(cx, |panel, _| {
                    let issues: Vec<_> = panel.rows.iter().map(|row| row.issue.clone()).collect();
                    (panel.manager.clone(), panel.reviews.clone(), issues, panel.swaps)
                }) else {
                    return;
                };
                let (rows, entries) = cx
                    .background_spawn(async move {
                        let rows = manager
                            .list()
                            .map(|worktrees| n8n_worktree_manager::linear::join(issues, &worktrees));
                        let entries = match (&rows, &reviews) {
                            (Ok(rows), Some(cache)) => Some(compute_entries(&manager, cache, rows)),
                            _ => None,
                        };
                        (rows, entries)
                    })
                    .await;
                let updated = this.update(cx, |panel, cx| {
                    if panel.swaps == swaps {
                        if let Some(entries) = entries {
                            let (entries, _) = swap_entries(&panel.review_entries, entries);
                            if entries != panel.review_entries {
                                panel.review_entries = entries;
                            }
                        }
                        if let Ok(rows) = rows
                            && rows != panel.rows
                        {
                            panel.set_rows(rows, cx);
                        }
                    }
                    // Also moves "synced 1m ago" along.
                    cx.notify();
                });
                if updated.is_err() {
                    return;
                }
            }
        })
    }

    /// The PR and CI state of every worktree in the lists.
    fn load_prs(&mut self, cx: &mut Context<Self>) {
        let Some(manager) = self.manager.clone() else {
            return;
        };
        let mut names: HashSet<String> =
            self.rows.iter().filter_map(|row| row.worktree.clone()).collect();
        if let Some((_, rows)) = &self.project {
            names.extend(rows.iter().filter_map(|row| row.worktree.clone()));
        }
        self._pr_task = cx.spawn(async move |this, cx| {
            let prs = cx
                .background_spawn(async move {
                    names
                        .into_iter()
                        .filter_map(|name| {
                            let pr = manager.pr_status(&name).log_err().flatten()?;
                            Some((name, pr))
                        })
                        .collect::<HashMap<_, _>>()
                })
                .await;
            this.update(cx, |panel, cx| {
                panel.prs.extend(prs);
                cx.notify();
            })
            .ok();
        });
    }

    /// The rows of the open tab, in the order they show.
    fn visible_rows(&self, cx: &App) -> Vec<IssueRow> {
        match self.tab {
            Tab::UpNext => {
                let filter = self.filter.read(cx).text(cx).trim().to_lowercase();
                let own = self.review_entries.own_keys();
                let requested = self.filtered_reviews(false, &filter).into_iter().map(|entry| entry.row);
                let issues = group_by_status(&self.rows)
                    .into_iter()
                    .flat_map(|(_, rows)| rows)
                    .filter(|row| !own.contains(&row.issue.identifier))
                    .filter(|row| filter.is_empty() || matches_filter(row, &filter));
                let waiting = self
                    .waiting_open
                    .then(|| self.filtered_reviews(true, &filter))
                    .unwrap_or_default()
                    .into_iter()
                    .map(|entry| entry.row);
                requested.chain(issues).chain(waiting).collect()
            }
            Tab::Project => self
                .project_groups()
                .into_iter()
                .flat_map(|(_, rows)| rows)
                .collect(),
        }
    }

    /// The visible issues of the project, by milestone. Issues without a
    /// milestone come last.
    fn project_groups(&self) -> Vec<(String, Vec<IssueRow>)> {
        let Some((project, rows)) = &self.project else {
            return Vec::new();
        };
        let mut groups: Vec<(Option<String>, String, Vec<IssueRow>)> = project
            .milestones
            .iter()
            .map(|milestone| {
                let title = format!("{} · {:.0}%", milestone.name, milestone.percent);
                (Some(milestone.name.clone()), title, Vec::new())
            })
            .collect();
        groups.push((None, "No milestone".to_string(), Vec::new()));
        for (issue, row) in project.issues.iter().zip(rows) {
            if issue.finished && !self.show_finished {
                continue;
            }
            if let Some((_, _, group)) = groups.iter_mut().find(|(name, _, _)| *name == issue.milestone) {
                group.push(row.clone());
            }
        }
        groups
            .into_iter()
            .filter(|(_, _, rows)| !rows.is_empty())
            .map(|(_, title, rows)| (title, rows))
            .collect()
    }

    fn selected_row(&self, cx: &App) -> Option<IssueRow> {
        let key = self.selected.as_ref()?;
        self.visible_rows(cx)
            .into_iter()
            .find(|row| &row.issue.identifier == key)
    }

    fn select_offset(&mut self, offset: isize, cx: &mut Context<Self>) {
        let rows = self.visible_rows(cx);
        if rows.is_empty() {
            return;
        }
        let current = self
            .selected
            .as_ref()
            .and_then(|key| rows.iter().position(|row| &row.issue.identifier == key));
        let next = match current {
            Some(ix) => ix.saturating_add_signed(offset).min(rows.len() - 1),
            None => 0,
        };
        self.selected = rows.get(next).map(|row| row.issue.identifier.clone());
        cx.notify();
    }

    fn start_work(&mut self, _: &StartWork, window: &mut Window, cx: &mut Context<Self>) {
        if self.start_selected_review(None, window, cx) {
            return;
        }
        let (Some(manager), Some(row)) = (self.manager.clone(), self.selected_row(cx)) else {
            return;
        };
        // Up next lists only the issues assigned to you.
        let mine = self
            .rows
            .iter()
            .any(|mine| mine.issue.identifier == row.issue.identifier);
        start::start_work(self.workspace.clone(), manager, row, mine, None, window, cx);
    }

    fn open_preview(&mut self, _: &OpenPreview, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(manager), Some(row)) = (self.manager.clone(), self.selected_row(cx)) else {
            return;
        };
        let pr = row.worktree.as_ref().and_then(|name| self.prs.get(name).cloned());
        let review = self.selected_review().cloned();
        let handle = self.workspace.clone();
        self.workspace
            .update(cx, |workspace, cx| {
                let existing = workspace.items_of_type::<IssuePreview>(cx).next();
                match existing {
                    Some(preview) => {
                        preview.update(cx, |preview, cx| preview.show(row, pr, review, cx));
                        workspace.activate_item(&preview, true, false, window, cx);
                    }
                    None => {
                        let preview = cx.new(|cx| IssuePreview::new(row, pr, review, manager, handle, cx));
                        workspace.add_item_to_active_pane(Box::new(preview), None, false, window, cx);
                    }
                }
            })
            .log_err();
    }

    fn open_in_linear(&mut self, _: &OpenInLinear, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(row) = self.selected_row(cx) {
            cx.open_url(&row.issue.url);
        }
    }

    fn ask_claude(&mut self, _: &AskClaude, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(row) = self.selected_row(cx) {
            start::ask_claude(self.workspace.clone(), &row, window, cx);
        }
    }

    fn copy(&mut self, text: Option<String>, cx: &mut Context<Self>) {
        if let Some(text) = text {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    fn toggle_actions(&mut self, _: &ToggleActions, window: &mut Window, cx: &mut Context<Self>) {
        if self.actions_menu.take().is_some() {
            cx.notify();
            return;
        }
        let position = self
            .selected_bounds
            .get()
            .map(|bounds| bounds.bottom_left() + point(px(14.), px(-4.)))
            .unwrap_or_else(|| point(px(0.), px(0.)));
        self.deploy_actions(position, window, cx);
    }

    fn deploy_actions(&mut self, position: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(row) = self.selected_row(cx) else {
            return;
        };
        let focus = self.focus_handle.clone();
        let review = self.selected_review().cloned();
        let start_label = worktree_label(&row);
        let menu = ContextMenu::build(window, cx, |menu, _, _| {
            if let Some(entry) = review {
                let requested = entry.review.requested();
                let pr = entry.pr().map(|pr| pr.number).unwrap_or_default();
                return menu
                    .context(focus)
                    .header(format!("{} · #{pr} · ⌘.", entry.review.id))
                    .action(entry.start_label(), Box::new(StartWork))
                    .action("Open preview", Box::new(OpenPreview))
                    .action("Run agent review", Box::new(RunAgentReview))
                    .action("Run acceptance test", Box::new(RunManualTest))
                    .separator()
                    .action("Files changed on GitHub", Box::new(OpenFilesChanged))
                    .when(entry.review.issue.is_some(), |menu| menu.action("Open in Linear", Box::new(OpenInLinear)))
                    .action("Ask Claude about it", Box::new(AskClaude))
                    .separator()
                    .action("Copy branch", Box::new(CopyBranch))
                    .action("Copy PR link", Box::new(CopyPrLink))
                    .when(requested, |menu| menu.action("Hide until re-requested", Box::new(HideReview)));
            }
            menu.context(focus)
                .header(format!("{} · ⌘.", row.issue.identifier))
                .action(start_label, Box::new(StartWork))
                .action("Open preview", Box::new(OpenPreview))
                .action("Open in Linear", Box::new(OpenInLinear))
                .action("Ask Claude about it, no worktree", Box::new(AskClaude))
                .separator()
                .action("Copy branch name", Box::new(CopyBranch))
                .action("Copy key and title", Box::new(CopyKeyAndTitle))
                .action("Copy URL", Box::new(CopyUrl))
        });
        window.focus(&menu.focus_handle(cx), cx);
        let subscription = cx.subscribe_in(&menu, window, |panel, _, _: &DismissEvent, window, cx| {
            panel.actions_menu = None;
            window.focus(&panel.focus_handle, cx);
            cx.notify();
        });
        self.actions_menu = Some(ActionsMenu {
            menu,
            position,
            _subscription: subscription,
        });
        cx.notify();
    }

    fn show_tab(&mut self, tab: Tab, cx: &mut Context<Self>) {
        self.tab = tab;
        self.picker_open = false;
        if tab == Tab::Project && self.my_projects.is_none() {
            self.load_my_projects(cx);
        }
        self.selected = self.visible_rows(cx).first().map(|row| row.issue.identifier.clone());
        cx.notify();
    }

    fn load_my_projects(&mut self, cx: &mut Context<Self>) {
        let Some(manager) = self.manager.clone() else {
            return;
        };
        self._search_task = cx.spawn(async move |this, cx| {
            let projects = cx
                .background_spawn(async move { manager.linear().projects(None) })
                .await;
            this.update(cx, |panel, cx| {
                match projects {
                    Ok(projects) => {
                        // The first of my projects shows until you pick another.
                        if panel.project.is_none()
                            && let Some(first) = projects.first()
                        {
                            panel.select_project(first.id.clone(), false, cx);
                        }
                        panel.my_projects = Some(projects);
                    }
                    Err(error) => panel.error = Some(format!("{error:#}")),
                }
                cx.notify();
            })
            .ok();
        });
    }

    /// Searches all projects of the workspace, a moment after the last key.
    fn search_projects(&mut self, cx: &mut Context<Self>) {
        let text = self.search.read(cx).text(cx).trim().to_string();
        if text.is_empty() {
            self.search_results = None;
            self._search_task = Task::ready(());
            cx.notify();
            return;
        }
        let Some(manager) = self.manager.clone() else {
            return;
        };
        self._search_task = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SEARCH_DELAY).await;
            let projects = cx
                .background_spawn(async move { manager.linear().projects(Some(&text)) })
                .await;
            this.update(cx, |panel, cx| {
                match projects {
                    Ok(projects) => panel.search_results = Some(projects),
                    Err(error) => panel.error = Some(format!("{error:#}")),
                }
                cx.notify();
            })
            .ok();
        });
    }

    /// Loads a project into the Project tab. With `open_tab`, it also shows
    /// the project in its tab of the center pane.
    fn select_project(&mut self, id: String, open_tab: bool, cx: &mut Context<Self>) {
        let Some(manager) = self.manager.clone() else {
            return;
        };
        self.picker_open = false;
        self.search_results = None;
        self.project_loading = true;
        cx.notify();
        self._project_task = cx.spawn(async move |this, cx| {
            let project = cx
                .background_spawn(async move { manager.project(&manager.linear(), &id) })
                .await;
            this.update(cx, |panel, cx| {
                panel.project_loading = false;
                match project {
                    Ok(project) => {
                        panel.project = Some(project);
                        if panel.tab == Tab::Project {
                            panel.selected =
                                panel.visible_rows(cx).first().map(|row| row.issue.identifier.clone());
                        }
                        panel.load_prs(cx);
                        if open_tab {
                            panel.open_project_tab(cx);
                        }
                    }
                    Err(error) => panel.error = Some(format!("{error:#}")),
                }
                cx.notify();
            })
            .ok();
        });
    }

    /// Shows the project in its tab of the center pane, without focus.
    fn open_project_tab(&mut self, cx: &mut Context<Self>) {
        let Some((project, rows)) = self.project.clone() else {
            return;
        };
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };
        let Some(window) = window_of(&workspace, cx) else {
            return;
        };
        cx.defer(move |cx| {
            window
                .update(cx, |_, window, cx| {
                    workspace.update(cx, |workspace, cx| {
                        let existing = workspace.items_of_type::<ProjectPreview>(cx).next();
                        match existing {
                            Some(preview) => {
                                preview.update(cx, |preview, cx| preview.show(project, rows, cx));
                                workspace.activate_item(&preview, true, false, window, cx);
                            }
                            None => {
                                let preview = cx.new(|cx| ProjectPreview::new(project, rows, cx));
                                workspace.add_item_to_active_pane(Box::new(preview), None, false, window, cx);
                            }
                        }
                    })
                })
                .log_err();
        });
    }

    fn toggle_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.picker_open = !self.picker_open;
        if self.picker_open {
            self.search.update(cx, |search, cx| search.clear(window, cx));
            self.search_results = None;
            window.focus(&self.search.focus_handle(cx), cx);
        }
        cx.notify();
    }

    fn render_header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tab_button = |id: &'static str, label: &'static str, tab: Tab, cx: &mut Context<Self>| {
            let selected = self.tab == tab;
            Button::new(id, label)
                .label_size(LabelSize::Small)
                .style(if selected { ButtonStyle::Outlined } else { ButtonStyle::Subtle })
                .when(!selected, |button| button.color(Color::Muted))
                .on_click(cx.listener(move |panel, _, _, cx| panel.show_tab(tab, cx)))
        };
        h_flex()
            .px_2p5()
            .py_2()
            .gap_1()
            .border_b_1()
            .border_color(cx.theme().colors().border_variant)
            .child(
                div()
                    .mr_auto()
                    .child(Label::new("Work").weight(gpui::FontWeight::SEMIBOLD)),
            )
            .when(self.sync_call.is_some() && !self.first_start(), |this| {
                this.child(
                    h_flex()
                        .id("work-panel-syncing")
                        .mr_1()
                        .gap_1()
                        .child(spinner())
                        .child(Label::new("Syncing").size(LabelSize::Small).color(Color::Muted))
                        .tooltip(Tooltip::text("Asking Linear and GitHub. The new data shows when both answer.")),
                )
            })
            .child(tab_button("work-panel-tab-up-next", "Up next", Tab::UpNext, cx))
            .child(tab_button("work-panel-tab-project", "Project", Tab::Project, cx))
    }

    fn input_box(&self, editor: &Entity<Editor>, cx: &App) -> Div {
        h_flex()
            .gap_2()
            .px_2p5()
            .py_1p5()
            .rounded_md()
            .border_1()
            .border_color(cx.theme().colors().border)
            .bg(cx.theme().colors().editor_background)
            .child(
                Icon::new(IconName::MagnifyingGlass)
                    .size(IconSize::Small)
                    .color(Color::Muted),
            )
            .child(div().flex_1().child(editor.clone()))
    }

    fn render_row(&self, ix: usize, row: &IssueRow, in_project: bool, cx: &mut Context<Self>) -> AnyElement {
        let key = row.issue.identifier.clone();
        let selected = self.selected.as_deref() == Some(key.as_str());
        let finished = in_project
            && self
                .project
                .as_ref()
                .and_then(|(project, _)| {
                    project
                        .issues
                        .iter()
                        .find(|issue| issue.issue.identifier == key)
                        .map(|issue| issue.finished)
                })
                .unwrap_or(false);
        let right_chip = if in_project {
            if is_ready(&row.issue.status) {
                Some(chip("Ready for pick up", Some(Color::Warning), cx))
            } else {
                Some(chip(row.issue.status.clone(), None, cx))
            }
        } else if matches!(row.issue.priority, 1 | 2) {
            Some(chip(priority_label(row.issue.priority), Some(Color::Error), cx))
        } else {
            row.issue.project.clone().map(|project| chip(project, None, cx))
        };
        let mut chips: Vec<AnyElement> = Vec::new();
        if let Some(worktree) = worktree_chip(row, cx) {
            chips.push(worktree.into_any_element());
        }
        if let Some(pr) = row.worktree.as_ref().and_then(|name| self.prs.get(name)) {
            chips.push(pr_chip(pr, cx).into_any_element());
        }
        let is_new = !in_project && self.new_keys.contains(&key);
        let flashing = !in_project && self.flashing.contains(&key);
        let click_key = key.clone();
        let menu_key = key.clone();
        let button_key = key.clone();
        let bounds = self.selected_bounds.clone();
        v_flex()
            .id(("work-panel-issue", ix))
            .group("work-panel-row")
            .relative()
            .mx_1p5()
            .px_3()
            .py_2()
            .gap_1()
            .rounded_md()
            .cursor_pointer()
            .when(selected, |this| this.bg(cx.theme().colors().element_selected))
            // Half of the hover colour, because `element_background` is the
            // panel colour in many themes and leaves the card invisible.
            .when(!selected, |this| {
                this.bg(cx.theme().colors().element_hover.opacity(0.5))
                    .hover(|style| style.bg(cx.theme().colors().element_hover))
            })
            .when(flashing, |this| this.bg(flash_color(cx)))
            .on_click(cx.listener(move |panel, _, window, cx| {
                panel.selected = Some(click_key.clone());
                window.focus(&panel.focus_handle, cx);
                panel.open_preview(&OpenPreview, window, cx);
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |panel, event: &gpui::MouseDownEvent, window, cx| {
                    panel.selected = Some(menu_key.clone());
                    window.focus(&panel.focus_handle, cx);
                    panel.deploy_actions(event.position, window, cx);
                }),
            )
            .when(selected, |this| {
                this.child(
                    canvas(
                        move |row_bounds, _, _| bounds.set(Some(row_bounds)),
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .size_full(),
                )
            })
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Label::new(key)
                            .size(LabelSize::Small)
                            .color(Color::Muted)
                            .buffer_font(cx),
                    )
                    .when(is_new, |this| this.child(new_chip(cx)))
                    .when_some(right_chip, |this, right_chip| {
                        this.child(div().ml_auto().child(right_chip))
                    }),
            )
            .child(
                Label::new(row.issue.title.clone())
                    .when(finished, |label| label.color(Color::Muted)),
            )
            // The button stays in the layout while hidden, so the row does not
            // change height when the pointer enters it.
            .child(
                h_flex()
                    .gap_1p5()
                    .items_end()
                    .child(h_flex().gap_1p5().flex_wrap().children(chips))
                    .child(
                        div()
                            .ml_auto()
                            .flex_none()
                            .invisible()
                            .group_hover("work-panel-row", |style| style.visible())
                            .child(
                                Button::new(("work-panel-row-worktree", ix), worktree_label(row))
                                    .label_size(LabelSize::Small)
                                    .style(ButtonStyle::Filled)
                                    .on_click(cx.listener(move |panel, _, window, cx| {
                                        panel.selected = Some(button_key.clone());
                                        panel.start_work(&StartWork, window, cx);
                                        cx.stop_propagation();
                                    })),
                            ),
                    ),
            )
            .into_any_element()
    }

    fn render_up_next(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        if !self.cache_read {
            return Vec::new();
        }
        let filter = self.filter.read(cx).text(cx).trim().to_lowercase();
        let mut ix = 0;
        let mut elements = self.render_requested(&filter, &mut ix, cx);
        if !self.issues_loaded {
            for (status, _) in group_by_status(&[]) {
                elements.push(section(status).into_any_element());
                elements.extend((0..2).map(|_| placeholder_row(false, cx)));
            }
            return elements;
        }
        let own = self.review_entries.own_keys();
        for (status, rows) in group_by_status(&self.rows) {
            let rows: Vec<IssueRow> = rows
                .into_iter()
                .filter(|row| !own.contains(&row.issue.identifier))
                .filter(|row| filter.is_empty() || matches_filter(row, &filter))
                .collect();
            elements.push(section(format!("{status} · {}", rows.len())).into_any_element());
            if rows.is_empty() {
                elements.push(
                    div()
                        .px_3()
                        .pb_1p5()
                        .child(
                            Label::new(format!("Nothing {}", status.to_lowercase()))
                                .size(LabelSize::Small)
                                .color(Color::Muted),
                        )
                        .into_any_element(),
                );
            }
            for row in &rows {
                elements.push(self.render_row(ix, row, false, cx));
                ix += 1;
            }
        }
        elements.extend(self.render_waiting(&filter, &mut ix, cx));
        elements
    }

    fn render_project_rows(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut elements = Vec::new();
        if self.project_loading {
            elements.push(section("Loading the project…").into_any_element());
            return elements;
        }
        if self.project.is_none() {
            let text = if self.my_projects.is_some() {
                "Pick a project above."
            } else {
                "Loading your projects…"
            };
            elements.push(section(text).into_any_element());
            return elements;
        }
        let mut ix = 10_000;
        for (title, rows) in self.project_groups() {
            elements.push(section(title).into_any_element());
            for row in &rows {
                elements.push(self.render_row(ix, row, true, cx));
                ix += 1;
            }
        }
        elements.push(
            div()
                .px_3()
                .py_2()
                .child(
                    Checkbox::new("work-panel-show-finished", ToggleState::from(self.show_finished))
                        .label("Show finished issues")
                        .label_size(LabelSize::Small)
                        .on_click(cx.listener(|panel, state: &ToggleState, _, cx| {
                            panel.show_finished = state.selected();
                            cx.notify();
                        })),
                )
                .into_any_element(),
        );
        elements
    }

    fn render_picker_button(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let name = self
            .project
            .as_ref()
            .map(|(project, _)| project.name.clone())
            .unwrap_or_else(|| "Pick a project".to_string());
        let border = if self.picker_open {
            cx.theme().colors().border_focused
        } else {
            cx.theme().colors().border
        };
        div().p_2p5().child(
            h_flex()
                .id("work-panel-project-picker")
                .gap_2()
                .px_2p5()
                .py_1p5()
                .rounded_md()
                .border_1()
                .border_color(border)
                .bg(cx.theme().colors().editor_background)
                .cursor_pointer()
                .on_click(cx.listener(|panel, _, window, cx| panel.toggle_picker(window, cx)))
                .child(Label::new(format!("▣ {name}")))
                .child(
                    div()
                        .ml_auto()
                        .child(Label::new("▾").color(Color::Muted)),
                ),
        )
    }

    fn render_picker_rows(
        &self,
        id: &'static str,
        projects: &[ProjectSummary],
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let current = self.project.as_ref().map(|(project, _)| project.summary.id.clone());
        projects
            .iter()
            .enumerate()
            .map(|(ix, project)| {
                let project_id = project.id.clone();
                let note = if project.mine {
                    if project.lead_is_me { "lead" } else { "member" }.to_string()
                } else {
                    project.team.clone().unwrap_or_default()
                };
                h_flex()
                    .id((id, ix))
                    .mx_1p5()
                    .px_2()
                    .py_1p5()
                    .gap_2()
                    .rounded_sm()
                    .cursor_pointer()
                    .when(current.as_ref() == Some(&project.id), |this| {
                        this.bg(cx.theme().colors().element_selected)
                    })
                    .hover(|style| style.bg(cx.theme().colors().element_hover))
                    .on_click(cx.listener(move |panel, _, window, cx| {
                        panel.select_project(project_id.clone(), true, cx);
                        window.focus(&panel.focus_handle, cx);
                    }))
                    .child(Label::new(format!("▣ {}", project.name)))
                    .child(
                        div()
                            .ml_auto()
                            .child(Label::new(note).size(LabelSize::Small).color(Color::Muted)),
                    )
                    .into_any_element()
            })
            .collect()
    }

    fn render_picker(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut list: Vec<AnyElement> = Vec::new();
        match &self.search_results {
            Some(results) => {
                let (mine, others): (Vec<_>, Vec<_>) =
                    results.iter().cloned().partition(|project| project.mine);
                if results.is_empty() {
                    list.push(section("No project matches").into_any_element());
                }
                if !mine.is_empty() {
                    list.push(section("My projects").into_any_element());
                    list.extend(self.render_picker_rows("work-panel-picker-mine", &mine, cx));
                }
                if !others.is_empty() {
                    list.push(section("Other projects in Linear").into_any_element());
                    list.extend(self.render_picker_rows("work-panel-picker-other", &others, cx));
                }
            }
            None => {
                list.push(section("My projects").into_any_element());
                match &self.my_projects {
                    Some(projects) => {
                        list.extend(self.render_picker_rows("work-panel-picker-mine", projects, cx))
                    }
                    None => list.push(
                        div()
                            .px_3()
                            .child(Label::new("Loading…").size(LabelSize::Small).color(Color::Muted))
                            .into_any_element(),
                    ),
                }
            }
        }
        deferred(
            v_flex()
                .id("work-panel-picker")
                .occlude()
                .absolute()
                .top(px(92.))
                .left_2p5()
                .right_2p5()
                .max_h(px(420.))
                .overflow_y_scroll()
                .pb_1p5()
                .elevation_3(cx)
                .child(div().p_2().child(self.input_box(&self.search, cx)))
                .children(list)
                .child(
                    div().px_3().pt_1p5().child(
                        Label::new("My projects come first. Typing searches all projects of the workspace.")
                            .size(LabelSize::Small)
                            .color(Color::Muted),
                    ),
                ),
        )
        .with_priority(1)
    }

    fn render_footer(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let hint = |text: &'static str| Label::new(text).size(LabelSize::Small).color(Color::Muted);
        h_flex()
            .px_3()
            .py_2()
            .gap_2p5()
            .border_t_1()
            .border_color(cx.theme().colors().border_variant)
            .child(hint(match self.selected_review() {
                Some(entry) => match entry.start_label() {
                    "Open review" => "↵ Open review",
                    _ => "↵ Start review",
                },
                None => "↵ Open or create worktree",
            }))
            .child(hint("Space preview"))
            .child(hint("⌘. actions"))
    }
}

fn spinner() -> impl IntoElement {
    Icon::new(IconName::LoadCircle)
        .size(IconSize::XSmall)
        .color(Color::Muted)
        .with_rotate_animation(2)
}

/// The tag of a row that the last swap added.
pub(crate) fn new_chip(cx: &App) -> ui::Chip {
    chip("New", Some(Color::Accent), cx)
}

/// The fill of a row that the last swap changed, while it flashes.
pub(crate) fn flash_color(cx: &App) -> gpui::Hsla {
    Color::Accent.color(cx).opacity(0.18)
}

/// A row with no data yet. It has the lines of a real row, with the same
/// text, chips and button in it but hidden, so it has the same height and a
/// row that arrives takes its place without a jump. `review` adds the
/// author line of a review row.
pub(crate) fn placeholder_row(review: bool, cx: &App) -> AnyElement {
    let bar_color = cx.theme().colors().border;
    let line = |content: AnyElement, bars: &[(f32, f32)]| {
        let mut line = h_flex().relative().child(div().invisible().child(content));
        for &(left, width) in bars {
            line = line.child(
                h_flex()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(gpui::relative(left))
                    .w(gpui::relative(width))
                    .child(div().w_full().h(px(8.)).rounded_sm().bg(bar_color)),
            );
        }
        line
    };
    let hidden_chip = || chip("CONTEXT", None, cx).into_any_element();
    v_flex()
        .mx_1p5()
        .px_3()
        .py_2()
        .gap_1()
        .rounded_md()
        .bg(cx.theme().colors().element_hover.opacity(0.5))
        .child(line(
            h_flex()
                .gap_2()
                .child(Label::new("CONTEXT-000").size(LabelSize::Small).buffer_font(cx))
                .child(hidden_chip())
                .into_any_element(),
            &[(0.0, 0.25), (0.8, 0.2)],
        ))
        .child(line(Label::new("Title").into_any_element(), &[(0.0, 0.75)]))
        .child(line(
            h_flex()
                .gap_1p5()
                .child(hidden_chip())
                .child(Button::new("work-panel-placeholder", "Open").label_size(LabelSize::Small))
                .into_any_element(),
            &[(0.0, 0.4)],
        ))
        .when(review, |this| {
            this.child(line(
                Label::new("author").size(LabelSize::Small).into_any_element(),
                &[(0.0, 0.5)],
            ))
        })
        .into_any_element()
}

fn worktree_label(row: &IssueRow) -> &'static str {
    if row.worktree.is_some() {
        "Open worktree"
    } else {
        "Create worktree"
    }
}

/// The window that shows `workspace`.
fn window_of(
    workspace: &Entity<Workspace>,
    cx: &App,
) -> Option<gpui::WindowHandle<workspace::MultiWorkspace>> {
    cx.windows().into_iter().find_map(|window| {
        let multi = window.downcast::<workspace::MultiWorkspace>()?;
        let shows = multi
            .read(cx)
            .ok()?
            .workspaces()
            .any(|shown| shown == workspace);
        shows.then_some(multi)
    })
}

fn matches_filter(row: &IssueRow, filter: &str) -> bool {
    row.issue.identifier.to_lowercase().contains(filter)
        || row.issue.title.to_lowercase().contains(filter)
        || row
            .issue
            .project
            .as_ref()
            .is_some_and(|project| project.to_lowercase().contains(filter))
}

impl Render for WorkPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = match self.tab {
            Tab::UpNext => self.render_up_next(cx),
            Tab::Project => self.render_project_rows(cx),
        };
        let loading = self
            .sync_call
            .filter(|_| self.first_start())
            .map(SyncCall::loading_text);
        let top = match self.tab {
            Tab::UpNext => v_flex()
                .p_2p5()
                .gap_2()
                .child(self.input_box(&self.filter, cx))
                .when_some(loading, |this, text| {
                    this.child(
                        h_flex()
                            .px_2()
                            .py_1p5()
                            .gap_2()
                            .rounded_sm()
                            .bg(cx.theme().colors().element_hover.opacity(0.5))
                            .child(spinner())
                            .child(Label::new(text).size(LabelSize::Small)),
                    )
                })
                .into_any_element(),
            Tab::Project => self.render_picker_button(cx).into_any_element(),
        };
        v_flex()
            .key_context("WorkPanel")
            .relative()
            .size_full()
            .bg(cx.theme().colors().panel_background)
            .child(self.render_header(cx))
            .child(top)
            .when_some(self.error.clone(), |this, error| {
                this.child(
                    div()
                        .px_3()
                        .py_1()
                        .child(Label::new(error).size(LabelSize::Small).color(Color::Error)),
                )
            })
            .child(
                v_flex()
                    .id("work-panel-list")
                    .key_context(LIST_CONTEXT)
                    .track_focus(&self.focus_handle)
                    .on_action(cx.listener(|panel, _: &menu::SelectNext, _, cx| panel.select_offset(1, cx)))
                    .on_action(cx.listener(|panel, _: &menu::SelectPrevious, _, cx| {
                        panel.select_offset(-1, cx)
                    }))
                    .on_action(cx.listener(Self::start_work))
                    .on_action(cx.listener(Self::open_preview))
                    .on_action(cx.listener(Self::toggle_actions))
                    .on_action(cx.listener(Self::open_in_linear))
                    .on_action(cx.listener(Self::ask_claude))
                    .on_action(cx.listener(|panel, _: &CopyBranch, _, cx| {
                        let text = match panel.selected_review() {
                            Some(entry) => entry.pr().map(|pr| pr.head_ref.clone()),
                            None => panel.selected_row(cx).and_then(|row| row.issue.branch_name),
                        };
                        panel.copy(text, cx);
                    }))
                    .on_action(cx.listener(|panel, _: &RunAgentReview, window, cx| {
                        panel.start_selected_review(Some(plannotator_review::OpenReview::RunAgentReview), window, cx);
                    }))
                    .on_action(cx.listener(|panel, _: &RunManualTest, window, cx| {
                        panel.start_selected_review(Some(plannotator_review::OpenReview::RunManualTest), window, cx);
                    }))
                    .on_action(cx.listener(|panel, _: &OpenFilesChanged, _, cx| {
                        if let Some(pr) = panel.selected_review().and_then(|entry| entry.pr()) {
                            cx.open_url(&format!("{}/files", pr.url));
                        }
                    }))
                    .on_action(cx.listener(|panel, _: &CopyPrLink, _, cx| {
                        let text = panel.selected_review().and_then(|entry| entry.pr()).map(|pr| pr.url.clone());
                        panel.copy(text, cx);
                    }))
                    .on_action(cx.listener(|panel, _: &HideReview, _, cx| panel.hide_selected_review(cx)))
                    .on_action(cx.listener(|panel, _: &CopyKeyAndTitle, _, cx| {
                        let text = panel
                            .selected_row(cx)
                            .map(|row| format!("{} {}", row.issue.identifier, row.issue.title));
                        panel.copy(text, cx);
                    }))
                    .on_action(cx.listener(|panel, _: &CopyUrl, _, cx| {
                        let text = panel.selected_row(cx).map(|row| row.issue.url);
                        panel.copy(text, cx);
                    }))
                    .flex_1()
                    .overflow_y_scroll()
                    .pb_2()
                    // The cards have a fill, so they need a gap to stay apart.
                    .gap_1()
                    .children(body),
            )
            .child(self.render_footer(cx))
            .when(self.tab == Tab::Project && self.picker_open, |this| {
                this.child(self.render_picker(cx))
            })
            .children(self.actions_menu.as_ref().map(|actions| {
                deferred(
                    anchored()
                        .position(actions.position)
                        .anchor(gpui::Anchor::TopLeft)
                        .child(actions.menu.clone()),
                )
                .with_priority(2)
            }))
    }
}

impl Focusable for WorkPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl EventEmitter<PanelEvent> for WorkPanel {}

impl Panel for WorkPanel {
    fn persistent_name() -> &'static str {
        "WorkPanel"
    }

    fn panel_key() -> &'static str {
        "WorkPanel"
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
        px(360.)
    }

    fn icon(&self, _: &Window, _: &App) -> Option<IconName> {
        Some(IconName::TodoProgress)
    }

    fn icon_tooltip(&self, _: &Window, _: &App) -> Option<&'static str> {
        Some("Work")
    }

    fn icon_label(&self, _: &Window, _: &App) -> Option<String> {
        let count = self.review_entries.requested.len();
        (count > 0).then(|| count.to_string())
    }

    fn toggle_action(&self) -> Box<dyn Action> {
        Box::new(ToggleFocus)
    }

    fn activation_priority(&self) -> u32 {
        21
    }
}

/// "Linear: synced 1m ago" on the right of the status bar. A click asks
/// Linear again.
pub struct LinearStatus {
    panel: Entity<WorkPanel>,
    _observe: Subscription,
}

impl LinearStatus {
    pub fn new(panel: Entity<WorkPanel>, cx: &mut Context<Self>) -> Self {
        let observe = cx.observe(&panel, |_, _, cx| cx.notify());
        Self {
            panel,
            _observe: observe,
        }
    }
}

impl Render for LinearStatus {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let text = self.panel.read(cx).sync_text();
        let panel = self.panel.clone();
        Button::new("work-panel-linear-status", text)
            .label_size(LabelSize::Small)
            .color(Color::Muted)
            .style(ButtonStyle::Transparent)
            .tooltip(Tooltip::text("Ask Linear again"))
            .on_click(move |_, _, cx| {
                panel.update(cx, |panel, cx| panel.refresh(cx).detach());
            })
    }
}

impl StatusItemView for LinearStatus {
    fn set_active_pane_item(
        &mut self,
        _active_pane_item: Option<&dyn workspace::ItemHandle>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) {
    }

    fn hide_setting(&self, _: &App) -> Option<workspace::HideStatusItem> {
        None
    }
}

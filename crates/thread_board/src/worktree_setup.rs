//! The Setup row of an n8n worktree that Zed builds: its six steps, the step
//! that runs and its time, a failed step with its error, or the total time
//! when it is ready. The Work panel adds a pending worktree at the click;
//! [`watch_setups`] reads `meta.json` of every worktree while one builds.

use crate::{
    ThreadState,
    review_row::{ReviewStep, StepState},
};
use gpui::{
    AnyWindowHandle, App, AppContext as _, Entity, EventEmitter, Global, SharedString, WeakEntity,
    Window,
};
use n8n_worktree_manager::model::{Meta, Setup, SetupStatus, Step};
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::Arc,
    time::Duration,
};
use util::ResultExt as _;
use workspace::Workspace;

const STEP_LABELS: [&str; 6] = [
    "Checkout",
    "Containers",
    "Postgres",
    "Install",
    "Build",
    "Badge",
];
const BUILDING_POLL_INTERVAL: Duration = Duration::from_secs(1);
const IDLE_POLL_INTERVAL: Duration = Duration::from_secs(5);

/// What the right end of the Setup row shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SetupEnd {
    Nothing,
    /// How long ago the setup ended, such as "now" or "4m".
    Age(SharedString),
    Retry,
}

/// The Setup row at one moment. Every state has the same three lines: the
/// title, `line` and the step bar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SetupRow {
    pub state: ThreadState,
    pub line: SharedString,
    pub steps: Vec<ReviewStep>,
    pub end: SetupEnd,
}

/// The status that the worktree heading shows next to the name while the
/// setup is not done.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SetupHeadingStatus {
    CreatingCheckout,
    Building,
    Failed,
}

impl SetupHeadingStatus {
    pub fn label(self) -> &'static str {
        match self {
            SetupHeadingStatus::CreatingCheckout => "Creating checkout…",
            SetupHeadingStatus::Building => "Building",
            SetupHeadingStatus::Failed => "Setup failed",
        }
    }
}

pub fn setup_heading_status(setup: &Setup) -> Option<SetupHeadingStatus> {
    match setup.status {
        SetupStatus::Pending => Some(SetupHeadingStatus::CreatingCheckout),
        SetupStatus::Running => Some(SetupHeadingStatus::Building),
        SetupStatus::Failed => Some(SetupHeadingStatus::Failed),
        SetupStatus::Done => None,
    }
}

fn step_index(step: Step) -> usize {
    match step {
        Step::Files => 0,
        Step::ComposeUp => 1,
        Step::WaitPostgres => 2,
        Step::Install => 3,
        Step::Build => 4,
        Step::BadgeBuild => 5,
    }
}

/// "12s", "2m 10s", "1h 5m".
pub fn setup_duration(seconds: i64) -> String {
    let seconds = seconds.max(0);
    if seconds < 60 {
        format!("{seconds}s")
    } else if seconds < 60 * 60 {
        format!("{}m {:02}s", seconds / 60, seconds % 60)
    } else {
        format!("{}h {}m", seconds / 3600, (seconds % 3600) / 60)
    }
}

fn age(seconds: i64) -> SharedString {
    let minutes = seconds.max(0) / 60;
    if minutes < 1 {
        "now".into()
    } else if minutes < 60 {
        format!("{minutes}m").into()
    } else if minutes < 60 * 24 {
        format!("{}h", minutes / 60).into()
    } else {
        format!("{}d", minutes / (60 * 24)).into()
    }
}

/// The Setup row of `setup` at `now` (Unix seconds).
pub fn setup_row(setup: &Setup, now: i64) -> SetupRow {
    let mut states = [StepState::ToDo; 6];
    for step in &setup.done {
        states[step_index(*step)] = StepState::Done;
    }
    let step_time = setup
        .step_started_at
        .or(setup.started_at)
        .map(|started| setup_duration(now - started));
    let with_time = |label: &str| match &step_time {
        Some(time) => format!("{label} · {time}"),
        None => label.to_string(),
    };
    let (state, line, end) = match setup.status {
        SetupStatus::Pending => {
            states[0] = StepState::Running;
            (
                ThreadState::Running,
                with_time(STEP_LABELS[0]),
                SetupEnd::Nothing,
            )
        }
        SetupStatus::Running => {
            let line = match setup.step {
                Some(step) => {
                    states[step_index(step)] = StepState::Running;
                    with_time(STEP_LABELS[step_index(step)])
                }
                None => "Setting up".to_string(),
            };
            (ThreadState::Running, line, SetupEnd::Nothing)
        }
        SetupStatus::Failed => {
            if let Some(step) = setup.step {
                states[step_index(step)] = StepState::Failed;
            }
            let error = setup
                .error
                .as_deref()
                .and_then(|error| error.lines().map(str::trim).find(|line| !line.is_empty()))
                .map(str::to_string);
            let line = error.unwrap_or_else(|| match setup.step {
                Some(step) => format!("Failed at {}", STEP_LABELS[step_index(step)]),
                None => "The setup failed".to_string(),
            });
            (ThreadState::Stuck, line, SetupEnd::Retry)
        }
        SetupStatus::Done => {
            states = [StepState::Done; 6];
            let line = match (setup.started_at, setup.finished_at) {
                (Some(started), Some(finished)) => {
                    format!("Ready · built in {}", setup_duration(finished - started))
                }
                _ => "Ready".to_string(),
            };
            let end = match setup.finished_at {
                Some(finished) => SetupEnd::Age(age(now - finished)),
                None => SetupEnd::Nothing,
            };
            (ThreadState::Done, line, end)
        }
    };
    SetupRow {
        state,
        line: line.into(),
        steps: STEP_LABELS
            .iter()
            .zip(states)
            .map(|(label, state)| ReviewStep {
                label: SharedString::new_static(label),
                state,
            })
            .collect(),
        end,
    }
}

/// One worktree with a Setup row in the sidebar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorktreeSetup {
    pub name: SharedString,
    /// Such as "CONTEXT-812 Upload in Create skills menu".
    pub title: Option<SharedString>,
    pub checkout: PathBuf,
    /// The main n8n checkout: the project group of the worktree.
    pub source_repo: PathBuf,
    pub branch: Option<SharedString>,
    pub setup: Setup,
}

impl WorktreeSetup {
    /// None for a worktree without a setup: the Bash version made it.
    pub fn from_meta(meta: &Meta, checkout: PathBuf) -> Option<Self> {
        Some(Self {
            name: meta.name.clone().into(),
            title: None,
            checkout,
            source_repo: PathBuf::from(&meta.source_repo),
            branch: (!meta.branch.is_empty()).then(|| meta.branch.clone().into()),
            setup: meta.setup.clone()?,
        })
    }
}

/// Asks the Work panel to open the setup terminal of a worktree, or with
/// `retry`, to run its setup again from the failed step.
#[derive(Clone, Debug)]
pub struct OpenSetup {
    pub name: SharedString,
    pub retry: bool,
    pub window: AnyWindowHandle,
    pub workspace: WeakEntity<Workspace>,
}

/// The worktrees whose Setup row shows: pending ones that the Work panel
/// adds at the click, then every worktree whose setup is not done, and the
/// ones that got ready since Zed started until you open them.
#[derive(Default)]
pub struct WorktreeSetups {
    pending: Vec<WorktreeSetup>,
    watched: Vec<WorktreeSetup>,
    titles: HashMap<SharedString, SharedString>,
    seen_unfinished: HashSet<SharedString>,
    dismissed: HashSet<SharedString>,
    /// Changes when the rows or their states change, not when only the time
    /// moves on.
    revision: u64,
    /// Changes when the Work panel adds or resolves a pending worktree. A
    /// poll that read the disk before that change is stale.
    local_changes: u64,
    watching: bool,
}

impl EventEmitter<OpenSetup> for WorktreeSetups {}

struct GlobalWorktreeSetups(Entity<WorktreeSetups>);

impl Global for GlobalWorktreeSetups {}

impl WorktreeSetups {
    /// The store, made on first use.
    pub fn global(cx: &mut App) -> Entity<Self> {
        if let Some(global) = cx.try_global::<GlobalWorktreeSetups>() {
            return global.0.clone();
        }
        let setups = cx.new(|_| WorktreeSetups::default());
        cx.set_global(GlobalWorktreeSetups(setups.clone()));
        setups
    }

    pub fn try_global(cx: &App) -> Option<Entity<Self>> {
        cx.try_global::<GlobalWorktreeSetups>()
            .map(|global| global.0.clone())
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// The worktrees with a Setup row, the newest pending ones first.
    pub fn setups(&self) -> Vec<WorktreeSetup> {
        let pending = self.pending.iter().rev().filter(|pending| {
            !self
                .watched
                .iter()
                .any(|watched| watched.name == pending.name)
        });
        pending
            .chain(&self.watched)
            .map(|setup| {
                let mut setup = setup.clone();
                if setup.title.is_none() {
                    setup.title = self.titles.get(&setup.name).cloned();
                }
                setup
            })
            .collect()
    }

    pub fn is_building(&self) -> bool {
        !self.pending.is_empty()
            || self
                .watched
                .iter()
                .any(|watched| watched.setup.status != SetupStatus::Done)
    }

    pub fn add_pending(&mut self, pending: WorktreeSetup) {
        if let Some(title) = &pending.title {
            self.titles.insert(pending.name.clone(), title.clone());
        }
        self.pending.retain(|known| known.name != pending.name);
        self.pending.push(pending);
        self.local_changes += 1;
        self.revision += 1;
    }

    /// The Work panel finished the call that makes the worktree: the
    /// pending row `name` goes, and `created` takes its place at once.
    pub fn resolve_pending(&mut self, name: &str, created: Option<WorktreeSetup>) {
        let title = self.titles.get(name).cloned();
        self.pending.retain(|pending| pending.name.as_ref() != name);
        // A worktree that was there already, with its setup done, has no row.
        if let Some(created) = created.filter(|created| created.setup.status != SetupStatus::Done) {
            if let Some(title) = title {
                self.titles.entry(created.name.clone()).or_insert(title);
            }
            self.seen_unfinished.insert(created.name.clone());
            self.dismissed.remove(&created.name);
            self.watched.retain(|watched| watched.name != created.name);
            self.watched.push(created);
        }
        self.local_changes += 1;
        self.revision += 1;
    }

    /// Takes the worktrees read from disk. Returns whether a row or its
    /// state changed.
    pub fn apply(&mut self, worktrees: Vec<WorktreeSetup>) -> bool {
        let mut watched = Vec::new();
        for worktree in worktrees {
            let finished = worktree.setup.status == SetupStatus::Done;
            if !finished {
                self.seen_unfinished.insert(worktree.name.clone());
                self.dismissed.remove(&worktree.name);
            } else if !self.seen_unfinished.contains(&worktree.name)
                || self.dismissed.contains(&worktree.name)
            {
                continue;
            }
            watched.push(worktree);
        }
        self.pending
            .retain(|pending| !watched.iter().any(|worktree| worktree.name == pending.name));
        if watched == self.watched {
            return false;
        }
        self.watched = watched;
        self.revision += 1;
        true
    }

    /// The Setup row of a ready worktree goes: you opened the worktree, or
    /// a thread started in it.
    pub fn dismiss(&mut self, name: &str) {
        let Some(position) = self.watched.iter().position(|watched| {
            watched.name.as_ref() == name && watched.setup.status == SetupStatus::Done
        }) else {
            return;
        };
        self.watched.remove(position);
        self.dismissed.insert(name.into());
        self.revision += 1;
    }
}

/// The worktrees with a Setup row.
pub fn worktree_setups(cx: &App) -> Vec<WorktreeSetup> {
    WorktreeSetups::try_global(cx)
        .map(|setups| setups.read(cx).setups())
        .unwrap_or_default()
}

/// The Work panel starts to make the worktree `pending.name`.
pub fn add_pending_setup(pending: WorktreeSetup, cx: &mut App) {
    WorktreeSetups::global(cx).update(cx, |setups, cx| {
        setups.add_pending(pending);
        cx.notify();
    });
}

pub fn resolve_pending_setup(name: &str, created: Option<WorktreeSetup>, cx: &mut App) {
    WorktreeSetups::global(cx).update(cx, |setups, cx| {
        setups.resolve_pending(name, created);
        cx.notify();
    });
}

pub fn dismiss_setups(names: &[SharedString], cx: &mut App) {
    if names.is_empty() {
        return;
    }
    WorktreeSetups::global(cx).update(cx, |setups, cx| {
        let before = setups.revision;
        for name in names {
            setups.dismiss(name);
        }
        if setups.revision != before {
            cx.notify();
        }
    });
}

/// A click on the Setup row of `name`: the Work panel opens its setup
/// terminal, or with `retry`, runs the setup again.
pub fn open_setup(
    name: SharedString,
    retry: bool,
    workspace: WeakEntity<Workspace>,
    window: &Window,
    cx: &mut App,
) {
    let window = window.window_handle();
    WorktreeSetups::global(cx).update(cx, |_, cx| {
        cx.emit(OpenSetup {
            name,
            retry,
            window,
            workspace,
        })
    });
}

/// Reads the worktrees with `list` every second while one builds, and
/// every few seconds otherwise, so a setup that a terminal starts shows too.
/// Runs once, however often it is called.
pub fn watch_setups(
    list: impl Fn() -> anyhow::Result<Vec<WorktreeSetup>> + Send + Sync + 'static,
    cx: &mut App,
) {
    let store = WorktreeSetups::global(cx);
    let started = store.update(cx, |setups, _| {
        std::mem::replace(&mut setups.watching, true)
    });
    if started {
        return;
    }
    let list = Arc::new(list);
    let store = store.downgrade();
    cx.spawn(async move |cx| {
        loop {
            let Ok(local_changes) = store.read_with(cx, |setups, _| setups.local_changes) else {
                return;
            };
            let read = cx
                .background_spawn({
                    let list = list.clone();
                    async move { list() }
                })
                .await;
            let worktrees = read.log_err();
            let Ok(building) = store.update(cx, |setups, cx| {
                let stale = setups.local_changes != local_changes;
                let changed = match worktrees {
                    Some(worktrees) if !stale => setups.apply(worktrees),
                    _ => false,
                };
                // The time of a building row moves on every second.
                if changed || setups.is_building() {
                    cx.notify();
                }
                setups.is_building()
            }) else {
                return;
            };
            let interval = if building {
                BUILDING_POLL_INTERVAL
            } else {
                IDLE_POLL_INTERVAL
            };
            cx.background_executor().timer(interval).await;
        }
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn steps(states: [StepState; 6]) -> Vec<ReviewStep> {
        STEP_LABELS
            .iter()
            .zip(states)
            .map(|(label, state)| ReviewStep {
                label: SharedString::new_static(label),
                state,
            })
            .collect()
    }

    fn setup(status: SetupStatus, done: &[Step], step: Option<Step>) -> Setup {
        Setup {
            status,
            done: done.to_vec(),
            step,
            started_at: Some(1_000),
            step_started_at: Some(1_000),
            ..Setup::pending(true)
        }
    }

    use StepState::{Done, Failed, Running, ToDo};

    #[test]
    fn a_pending_setup_runs_its_checkout() {
        let row = setup_row(&Setup::pending_since(true, 1_000), 1_003);
        assert_eq!(
            row,
            SetupRow {
                state: ThreadState::Running,
                line: "Checkout · 3s".into(),
                steps: steps([Running, ToDo, ToDo, ToDo, ToDo, ToDo]),
                end: SetupEnd::Nothing,
            }
        );
    }

    #[test]
    fn a_running_setup_shows_its_step_and_the_time_of_the_step() {
        let mut running = setup(
            SetupStatus::Running,
            &[Step::Files, Step::ComposeUp, Step::WaitPostgres],
            Some(Step::Install),
        );
        running.step_started_at = Some(1_200);
        let row = setup_row(&running, 1_330);
        assert_eq!(row.state, ThreadState::Running);
        assert_eq!(row.line.as_ref(), "Install · 2m 10s");
        assert_eq!(row.steps, steps([Done, Done, Done, Running, ToDo, ToDo]));
        assert_eq!(row.end, SetupEnd::Nothing);
    }

    #[test]
    fn a_failed_setup_shows_the_failed_step_in_red_the_error_and_retry() {
        let mut failed = setup(
            SetupStatus::Failed,
            &[Step::Files, Step::ComposeUp, Step::WaitPostgres],
            Some(Step::Install),
        );
        failed.error = Some("\nERR_PNPM_FETCH_404 @n8n/api-types\nmore lines".to_string());
        let row = setup_row(&failed, 2_000);
        assert_eq!(
            row,
            SetupRow {
                state: ThreadState::Stuck,
                line: "ERR_PNPM_FETCH_404 @n8n/api-types".into(),
                steps: steps([Done, Done, Done, Failed, ToDo, ToDo]),
                end: SetupEnd::Retry,
            }
        );

        failed.error = None;
        assert_eq!(setup_row(&failed, 2_000).line.as_ref(), "Failed at Install");
    }

    #[test]
    fn a_ready_setup_shows_every_step_green_and_the_total_time() {
        let mut ready = setup(SetupStatus::Done, &Step::ALL, None);
        ready.finished_at = Some(1_402);
        let row = setup_row(&ready, 1_402 + 30);
        assert_eq!(
            row,
            SetupRow {
                state: ThreadState::Done,
                line: "Ready · built in 6m 42s".into(),
                steps: steps([Done; 6]),
                end: SetupEnd::Age("now".into()),
            }
        );
        assert_eq!(
            setup_row(&ready, 1_402 + 125).end,
            SetupEnd::Age("2m".into())
        );
    }

    #[test]
    fn a_setup_from_an_old_meta_without_times_has_no_time() {
        let running = Setup {
            started_at: None,
            step_started_at: None,
            ..setup(SetupStatus::Running, &[Step::Files], Some(Step::ComposeUp))
        };
        assert_eq!(setup_row(&running, 5_000).line.as_ref(), "Containers");
        let ready = Setup {
            started_at: None,
            ..setup(SetupStatus::Done, &Step::ALL, None)
        };
        let row = setup_row(&ready, 5_000);
        assert_eq!(row.line.as_ref(), "Ready");
        assert_eq!(row.end, SetupEnd::Nothing);
    }

    #[test]
    fn every_state_has_the_six_steps() {
        for status in [
            SetupStatus::Pending,
            SetupStatus::Running,
            SetupStatus::Failed,
            SetupStatus::Done,
        ] {
            let row = setup_row(&setup(status, &[], Some(Step::Build)), 1_000);
            assert_eq!(row.steps.len(), 6, "{status:?}");
        }
    }

    #[test]
    fn durations_read_like_the_mockup() {
        assert_eq!(setup_duration(3), "3s");
        assert_eq!(setup_duration(130), "2m 10s");
        assert_eq!(setup_duration(228), "3m 48s");
        assert_eq!(setup_duration(3_900), "1h 5m");
    }

    fn worktree(name: &str, status: SetupStatus) -> WorktreeSetup {
        WorktreeSetup {
            name: name.to_string().into(),
            title: None,
            checkout: PathBuf::from(format!("/wt/n8n/{name}/n8n")),
            source_repo: PathBuf::from("/src/n8n"),
            branch: None,
            setup: setup(status, &[], None),
        }
    }

    fn names(setups: &WorktreeSetups) -> Vec<String> {
        setups
            .setups()
            .iter()
            .map(|setup| setup.name.to_string())
            .collect()
    }

    #[test]
    fn a_worktree_that_was_done_before_zed_started_has_no_row() {
        let mut setups = WorktreeSetups::default();
        setups.apply(vec![
            worktree("old", SetupStatus::Done),
            worktree("broken", SetupStatus::Failed),
            worktree("building", SetupStatus::Running),
        ]);
        assert_eq!(names(&setups), ["broken", "building"]);
    }

    #[test]
    fn a_ready_worktree_keeps_its_row_until_you_open_it() {
        let mut setups = WorktreeSetups::default();
        setups.apply(vec![worktree("context-812", SetupStatus::Running)]);
        assert!(setups.is_building());
        assert!(setups.apply(vec![worktree("context-812", SetupStatus::Done)]));
        assert_eq!(names(&setups), ["context-812"]);
        assert!(!setups.is_building());

        setups.dismiss("context-812");
        assert!(names(&setups).is_empty());
        assert!(!setups.apply(vec![worktree("context-812", SetupStatus::Done)]));
        assert!(names(&setups).is_empty());
    }

    #[test]
    fn a_pending_worktree_shows_until_its_meta_is_there() {
        let mut setups = WorktreeSetups::default();
        let mut pending = worktree("context-812", SetupStatus::Pending);
        pending.title = Some("CONTEXT-812 Upload in Create skills menu".into());
        setups.add_pending(pending);
        assert_eq!(names(&setups), ["context-812"]);
        assert!(setups.is_building());

        setups.apply(Vec::new());
        assert_eq!(names(&setups), ["context-812"]);

        setups.apply(vec![worktree("context-812", SetupStatus::Pending)]);
        let shown = setups.setups();
        assert_eq!(shown.len(), 1);
        assert_eq!(
            shown[0].title.as_ref().map(|title| title.as_ref()),
            Some("CONTEXT-812 Upload in Create skills menu")
        );
    }

    #[test]
    fn the_created_worktree_takes_the_place_of_the_pending_one_at_once() {
        let mut setups = WorktreeSetups::default();
        setups.add_pending(worktree("context-812", SetupStatus::Pending));
        setups.resolve_pending(
            "context-812",
            Some(worktree("context-812-reused", SetupStatus::Pending)),
        );
        assert_eq!(names(&setups), ["context-812-reused"]);

        setups.add_pending(worktree("pr-47233", SetupStatus::Pending));
        setups.resolve_pending("pr-47233", None);
        assert_eq!(names(&setups), ["context-812-reused"]);

        setups.add_pending(worktree("context-9", SetupStatus::Pending));
        setups.resolve_pending("context-9", Some(worktree("context-9", SetupStatus::Done)));
        assert_eq!(names(&setups), ["context-812-reused"]);
    }
}

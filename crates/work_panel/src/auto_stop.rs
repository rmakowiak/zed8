//! Every minute, Zed8 stops the worktrees that nobody works on: their dev
//! servers and their containers. `n8n_worktree_manager::idle` says what
//! counts as idle.
//!
//! Language servers follow focus instead, because one n8n checkout runs a
//! tsserver and an ESLint server of up to 8 GB each. Only the project in
//! front and the one shown before it keep them. A project starts them again
//! when it comes to the front.

use gpui::{App, AppContext as _, AsyncApp, Entity, EntityId};
use n8n_worktree_manager::{
    Manager,
    idle::IDLE_AFTER,
    settings::Settings,
    system::RealSystem,
};
use notifications::status_toast::StatusToast;
use project::Project;
use std::{
    collections::{HashMap, HashSet},
    path::Path,
    sync::Arc,
    time::{Duration, SystemTime},
};
use util::ResultExt as _;
use workspace::MultiWorkspace;

const TICK: Duration = Duration::from_secs(60);

/// The projects that keep their language servers: the one in front and the
/// one before it, so a switch back and forth restarts nothing.
const WARM_PROJECTS: usize = 2;

#[derive(Default)]
struct AutoStop {
    /// The last time the front window of Zed showed each worktree, by name.
    focus: HashMap<String, SystemTime>,
    /// The worktrees in the front window at the last tick that had one.
    last_shown: Vec<String>,
    /// The last time each project was in the front window.
    project_focus: HashMap<EntityId, SystemTime>,
    /// The projects whose language servers this job stopped.
    cold_projects: HashSet<EntityId>,
}

pub(crate) fn init(cx: &mut App) {
    cx.spawn(async move |cx| {
        util::shell_env_loaded().await;
        let manager = cx
            .background_spawn(async move {
                Arc::new(Manager::new(Settings::load(), Arc::new(RealSystem)))
            })
            .await;
        let mut state = AutoStop::default();
        loop {
            cx.background_executor().timer(TICK).await;
            tick(&manager, &mut state, cx).await.log_err();
        }
    })
    .detach();
}

async fn tick(manager: &Arc<Manager>, state: &mut AutoStop, cx: &mut AsyncApp) -> anyhow::Result<()> {
    let now = SystemTime::now();
    let envs = manager.settings().envs_dir();
    // With Zed in the background, for example during an acceptance test in the
    // browser, the worktree you looked at last stays active.
    if let Some(shown) = cx.update(|cx| shown_worktrees(&envs, cx)) {
        state.last_shown = shown;
    }
    for name in &state.last_shown {
        state.focus.insert(name.clone(), now);
    }
    cx.update(|cx| cool_background_projects(state, now, cx));

    let idle = cx
        .background_spawn({
            let manager = manager.clone();
            let focus = state.focus.clone();
            let claude_dir = util::paths::home_dir().join(".claude");
            async move { manager.idle_worktrees(now, &focus, &claude_dir) }
        })
        .await?;
    let mut stopped = Vec::new();
    let mut failed = Vec::new();
    for worktree in idle {
        let mut parts = Vec::new();
        if worktree.runs_something() {
            let result = cx
                .background_spawn({
                    let manager = manager.clone();
                    let worktree = worktree.clone();
                    async move { manager.stop_idle(&worktree) }
                })
                .await;
            match result {
                Ok(()) => {
                    if !worktree.processes.is_empty() {
                        parts.push("dev servers");
                    }
                    if worktree.containers {
                        parts.push("containers");
                    }
                }
                Err(error) => failed.push(format!("{}: {error:#}", worktree.name)),
            }
        }
        if !parts.is_empty() {
            log::info!("auto-stop: {} is idle, stopped {}", worktree.name, parts.join(", "));
            stopped.push(format!("{} ({})", worktree.name, parts.join(", ")));
        }
    }

    let minutes = IDLE_AFTER.as_secs() / 60;
    let message = match (stopped.is_empty(), failed.is_empty()) {
        (true, true) => return Ok(()),
        (false, true) => format!(
            "No work for {minutes} min, so Zed8 stopped: {}. The data stays.",
            stopped.join("; ")
        ),
        (true, false) => format!("The stop of idle worktrees failed: {}", failed.join("; ")),
        (false, false) => format!(
            "Stopped idle worktrees: {}. Failed: {}",
            stopped.join("; "),
            failed.join("; ")
        ),
    };
    cx.update(|cx| show_toast(message, cx));
    Ok(())
}

/// The worktrees in the front workspace of the front window. `None` when no
/// Zed window is in front.
fn shown_worktrees(envs: &Path, cx: &App) -> Option<Vec<String>> {
    let window = cx.active_window()?.downcast::<MultiWorkspace>()?;
    let multi_workspace = window.read(cx).ok()?;
    let paths = multi_workspace.workspace().read(cx).root_paths(cx);
    Some(
        paths
            .iter()
            .filter_map(|path| crate::cleanup::worktree_name(envs, path))
            .collect(),
    )
}

/// Stops the language servers of every project that is not warm, and starts
/// them again in a cold project that comes to the front.
fn cool_background_projects(state: &mut AutoStop, now: SystemTime, cx: &mut App) {
    // With Zed in the background, the project in front stays the last one.
    if let Some(front) = front_project(cx) {
        state.project_focus.insert(front.entity_id(), now);
    }
    let projects = all_projects(cx);
    let open: HashSet<EntityId> = projects.iter().map(|project| project.entity_id()).collect();
    state.project_focus.retain(|id, _| open.contains(id));
    state.cold_projects.retain(|id| open.contains(id));

    let mut recent: Vec<(EntityId, SystemTime)> =
        state.project_focus.iter().map(|(id, time)| (*id, *time)).collect();
    recent.sort_by_key(|entry| std::cmp::Reverse(entry.1));
    let warm: HashSet<EntityId> = recent.iter().take(WARM_PROJECTS).map(|(id, _)| *id).collect();

    for project in projects {
        let id = project.entity_id();
        let is_warm = warm.contains(&id);
        if is_warm == state.cold_projects.contains(&id) {
            let name = project_name(&project, cx);
            project.read(cx).lsp_store().update(cx, |store, cx| {
                if is_warm {
                    store.restart_all_language_servers(cx);
                } else {
                    store.stop_all_language_servers(cx);
                }
            });
            if is_warm {
                state.cold_projects.remove(&id);
                log::info!("auto-stop: {name} is in front again, language servers restart");
            } else {
                state.cold_projects.insert(id);
                log::info!("auto-stop: {name} is in the background, stopped its language servers");
            }
        }
    }
}

fn front_project(cx: &App) -> Option<Entity<Project>> {
    let window = cx.active_window()?.downcast::<MultiWorkspace>()?;
    let multi_workspace = window.read(cx).ok()?;
    Some(multi_workspace.workspace().read(cx).project().clone())
}

fn all_projects(cx: &App) -> Vec<Entity<Project>> {
    let mut seen = HashSet::new();
    cx.windows()
        .into_iter()
        .filter_map(|window| window.downcast::<MultiWorkspace>())
        .filter_map(|window| window.read(cx).ok())
        .flat_map(|multi_workspace| multi_workspace.workspaces())
        .map(|workspace| workspace.read(cx).project().clone())
        .filter(|project| seen.insert(project.entity_id()))
        .collect()
}

fn project_name(project: &Entity<Project>, cx: &App) -> String {
    project
        .read(cx)
        .visible_worktrees(cx)
        .map(|worktree| worktree.read(cx).abs_path().display().to_string())
        .collect::<Vec<_>>()
        .join(", ")
}

fn show_toast(message: String, cx: &mut App) {
    let window = cx
        .active_window()
        .and_then(|window| window.downcast::<MultiWorkspace>())
        .or_else(|| {
            cx.windows()
                .into_iter()
                .find_map(|window| window.downcast::<MultiWorkspace>())
        });
    let Some(window) = window else {
        log::info!("auto-stop: {message}");
        return;
    };
    window
        .update(cx, |multi_workspace, _, cx| {
            multi_workspace.workspace().update(cx, |workspace, cx| {
                let toast = StatusToast::new(message, cx, |this, _| this);
                workspace.toggle_status_toast(toast, cx);
            });
        })
        .log_err();
}

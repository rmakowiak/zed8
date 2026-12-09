//! The automatic cleanup of merged worktrees. When the PR of a worktree is
//! merged and nothing in the worktree would be lost, Zed8 closes it in the
//! window, removes its threads from the thread dock, and tears it down.

use agent_ui::{terminal_thread_metadata_store::TerminalThreadMetadataStore, thread_metadata_store::ThreadMetadataStore};
use gpui::{App, AppContext as _, TaskExt as _, WeakEntity, Window};
use n8n_worktree_manager::{Manager, TeardownOptions, prune::to_clean_up};
use notifications::status_toast::StatusToast;
use std::{
    path::Path,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use util::ResultExt as _;
use workspace::{MultiWorkspace, PathList, RemovalIntent, Workspace};

/// `gh` runs once per worktree, so the check runs at most this often.
const INTERVAL: Duration = Duration::from_secs(30 * 60);

/// Every workspace has a Work panel, but one check covers them all.
static LAST_RUN: Mutex<Option<Instant>> = Mutex::new(None);

pub(crate) fn clean_up_merged(
    workspace: WeakEntity<Workspace>,
    manager: Arc<Manager>,
    window: &mut Window,
    cx: &mut App,
) {
    match LAST_RUN.lock() {
        Ok(mut last) => {
            if last.is_some_and(|last| last.elapsed() < INTERVAL) {
                return;
            }
            *last = Some(Instant::now());
        }
        Err(error) => {
            log::error!("work panel: cleanup lock: {error}");
            return;
        }
    }
    window
        .spawn(cx, async move |cx| {
            let merged = cx
                .background_spawn({
                    let manager = manager.clone();
                    async move { manager.merged() }
                })
                .await?;
            let envs = manager.settings().envs_dir();
            let in_front = cx.update(|window, cx| {
                let multi_workspace = window.root::<MultiWorkspace>().flatten()?;
                let front = multi_workspace.read(cx).workspace().read(cx).root_paths(cx);
                front.iter().find_map(|path| worktree_name(&envs, path))
            })?;
            let names: Vec<(String, u32)> = to_clean_up(&merged, in_front.as_deref())
                .into_iter()
                .map(|worktree| (worktree.name.clone(), worktree.pr))
                .collect();
            let mut done = Vec::new();
            let mut failed = Vec::new();
            for (name, pr) in names {
                let checkout = manager.checkout_dir(&name);
                let closing = cx.update(|window, cx| {
                    let multi_workspace = window.root::<MultiWorkspace>().flatten()?;
                    Some(multi_workspace.update(cx, |multi_workspace, cx| {
                        let open: Vec<_> = multi_workspace
                            .workspaces()
                            .filter(|workspace| {
                                workspace.read(cx).root_paths(cx).iter().any(|path| path.starts_with(&checkout))
                            })
                            .cloned()
                            .collect();
                        let was_open = !open.is_empty();
                        (was_open, multi_workspace.remove(open, RemovalIntent::CloseProject, window, cx))
                    }))
                })?;
                if let Some((true, closing)) = closing {
                    // Unsaved files: you cancelled the close, so the worktree stays.
                    if !closing.await.unwrap_or(false) {
                        failed.push(format!("{name}: still open"));
                        continue;
                    }
                }
                cx.update(|_, cx| remove_threads(&checkout, cx))?;
                let torn_down = cx
                    .background_spawn({
                        let manager = manager.clone();
                        let name = name.clone();
                        async move { manager.teardown(&name, TeardownOptions::default()) }
                    })
                    .await;
                match torn_down {
                    Ok(()) => done.push(format!("{} (#{pr})", name.to_uppercase())),
                    Err(error) => failed.push(format!("{name}: {error:#}")),
                }
            }
            let message = match (done.is_empty(), failed.is_empty()) {
                (true, true) => return anyhow::Ok(()),
                (false, true) => format!("Merged, so cleaned up: {}", done.join(", ")),
                (true, false) => format!("Cleanup of merged worktrees failed: {}", failed.join("; ")),
                (false, false) => {
                    format!("Cleaned up {}. Failed: {}", done.join(", "), failed.join("; "))
                }
            };
            cx.update(|_, cx| {
                workspace
                    .update(cx, |workspace, cx| {
                        let toast = StatusToast::new(message, cx, |this, _| this);
                        workspace.toggle_status_toast(toast, cx);
                    })
                    .log_err();
            })?;
            anyhow::Ok(())
        })
        .detach_and_log_err(cx);
}

/// The worktree that holds `path`: the folder right under the envs folder.
pub(crate) fn worktree_name(envs: &Path, path: &Path) -> Option<String> {
    let rest = path.strip_prefix(envs).ok()?;
    Some(rest.components().next()?.as_os_str().to_str()?.to_string())
}

/// Removes the threads of the worktree from the thread dock: terminal
/// threads go, agent threads go to the archive.
fn remove_threads(checkout: &Path, cx: &mut App) {
    let paths = PathList::new(&[checkout.to_path_buf()]);
    if let Some(store) = TerminalThreadMetadataStore::try_global(cx) {
        let ids: Vec<_> = store.read(cx).entries_for_path(&paths, None).map(|terminal| terminal.terminal_id).collect();
        store.update(cx, |store, cx| {
            for id in ids {
                store.delete(id, cx);
            }
        });
    }
    if let Some(store) = ThreadMetadataStore::try_global(cx) {
        let ids: Vec<_> = store.read(cx).entries_for_path(&paths, None).map(|thread| thread.thread_id).collect();
        store.update(cx, |store, cx| {
            for id in ids {
                store.archive(id, None, cx);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_in_a_worktree_names_the_worktree() {
        let envs = Path::new("/wt/n8n");
        assert_eq!(worktree_name(envs, Path::new("/wt/n8n/context-430/n8n")).as_deref(), Some("context-430"));
        assert_eq!(worktree_name(envs, Path::new("/Users/me/workspace/zed")), None);
    }
}

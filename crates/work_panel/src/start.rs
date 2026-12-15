use crate::chip;
use gpui::{
    App, AppContext as _, Context, DismissEvent, Entity, EventEmitter, FocusHandle, Focusable,
    Render, WeakEntity, Window,
};
use crate::panel::ReviewEntry;
use n8n_worktree_manager::{
    Manager,
    linear::IssueRow,
    model::{Meta, Setup},
    settings::Settings,
    slugify,
    system::RealSystem,
};
use plannotator_review::OpenReview;
use notifications::status_toast::StatusToast;
use std::{
    path::PathBuf,
    sync::{Arc, OnceLock},
    time::Duration,
};
use task::{RevealStrategy, SpawnInTerminal};
use terminal_view::{TerminalView, terminal_panel::TerminalPanel};
use thread_board::{OpenSetup, WorktreeSetup};
use ui::{Checkbox, ToggleState, prelude::*};
use util::ResultExt as _;
use workspace::{ModalView, MultiWorkspace, OpenMode, PathList, Workspace};

/// Opens or creates the worktree of an issue. An issue that has a worktree opens it, with no
/// question, because nothing is written. Otherwise a dialog asks first. `mine` is true for an
/// issue assigned to you: only then does the dialog offer the move to In Progress by default.
pub(crate) fn start_work(
    workspace: WeakEntity<Workspace>,
    manager: Arc<Manager>,
    row: IssueRow,
    mine: bool,
    then: Option<OpenReview>,
    window: &mut Window,
    cx: &mut App,
) {
    if let Some(name) = row.worktree.clone() {
        // A setup that is not done resumes from its failed step.
        let provision = row.setup.as_deref().is_some_and(|setup| setup != "done");
        open_worktree(workspace, manager, name, provision, false, then, window, cx);
        return;
    }
    workspace
        .update(cx, |workspace, cx| {
            let handle = cx.entity().downgrade();
            workspace.toggle_modal(window, cx, |_, cx| StartWorkModal {
                focus_handle: cx.focus_handle(),
                workspace: handle,
                manager,
                move_issue: mine && !is_started(&row),
                row,
                claude_after_setup: then.is_none(),
                then,
            });
        })
        .log_err();
}

/// Enter on a review row of Up next: opens the worktree of the review, or
/// makes it on the PR head branch, then opens the Review panel on `target`.
pub(crate) fn start_review(
    workspace: WeakEntity<Workspace>,
    manager: Arc<Manager>,
    entry: &ReviewEntry,
    target: OpenReview,
    window: &mut Window,
    cx: &mut App,
) {
    if entry.review.issue.is_some() || entry.row.worktree.is_some() {
        start_work(workspace, manager, entry.row.clone(), entry.review.own_issue, Some(target), window, cx);
        return;
    }
    let Some(pr) = entry.review.prs.first().cloned() else {
        return;
    };
    let pending_name = add_pending(
        &manager,
        &format!("pr-{}", pr.number),
        format!("#{} {}", pr.number, pr.title),
        cx,
    );
    window
        .spawn(cx, async move |cx| {
            let created = cx
                .background_spawn({
                    let manager = manager.clone();
                    async move { manager.start_review_pr(pr.number, &pr.head_ref) }
                })
                .await;
            match created {
                Ok(meta) => cx.update(|window, cx| {
                    resolve_pending(&manager, &pending_name, Some(&meta), cx);
                    open_worktree(workspace, manager, meta.name, true, false, Some(target), window, cx)
                }),
                Err(error) => cx.update(|_, cx| {
                    resolve_pending(&manager, &pending_name, None, cx);
                    toast(&workspace, format!("Could not create the worktree for PR #{}: {error:#}", pr.number), cx)
                }),
            }
        })
        .detach_and_log_err(cx);
}

/// Starts Claude Code in a new terminal of the current worktree, about an
/// issue, with no new worktree.
pub(crate) fn ask_claude(
    workspace: WeakEntity<Workspace>,
    row: &IssueRow,
    window: &mut Window,
    cx: &mut App,
) {
    let Some(workspace) = workspace.upgrade() else {
        return;
    };
    let prompt = if row.issue.identifier.starts_with("PR #") {
        format!(
            "Read the GitHub PR {} with `gh pr view` and `gh pr diff`. Tell me what it changes and what you would look at first in a review.",
            row.issue.url
        )
    } else {
        format!(
            "Read the Linear issue {} with the Linear MCP (get_issue and list_comments). Tell me what it asks for and what you would look at first in this code.",
            row.issue.identifier
        )
    };
    let cwd = workspace.read_with(cx, |workspace, cx| {
        workspace
            .root_paths(cx)
            .into_iter()
            .next()
            .map(|path| path.to_path_buf())
    });
    spawn_claude(&workspace, row.issue.identifier.clone(), cwd, Some(prompt), window, cx);
}

/// Starts Claude Code as a thread in the agent dock, named `title`. A
/// project whose agent dock cannot hold a terminal thread gets a terminal tab.
fn spawn_claude(
    workspace: &Entity<Workspace>,
    title: String,
    cwd: Option<PathBuf>,
    prompt: Option<String>,
    window: &mut Window,
    cx: &mut App,
) {
    let command = match &prompt {
        Some(prompt) => format!("claude '{}'", prompt.replace('\'', "'\\''")),
        None => "claude".to_string(),
    };
    let started = workspace.update(cx, |workspace, cx| {
        let agent_panel = workspace.panel::<agent_ui::AgentPanel>(cx)?;
        let thread = agent_panel.update(cx, |panel, cx| {
            panel.new_named_terminal(title.clone().into(), command, cwd.clone(), window, cx)
        })?;
        workspace.focus_panel::<agent_ui::AgentPanel>(window, cx);
        Some(thread)
    });
    if started.is_some() {
        return;
    }
    let Some(panel) = workspace.read_with(cx, |workspace, cx| workspace.panel::<TerminalPanel>(cx)) else {
        toast(&workspace.downgrade(), "Zed cannot open a terminal in this project.", cx);
        return;
    };
    let task = SpawnInTerminal {
        label: title,
        full_label: "claude".to_string(),
        command_label: "claude".to_string(),
        command: Some("claude".to_string()),
        args: prompt.into_iter().collect(),
        cwd,
        use_new_terminal: true,
        allow_concurrent_runs: true,
        reveal: RevealStrategy::Always,
        ..SpawnInTerminal::default()
    };
    let spawn = panel.update(cx, |panel, cx| panel.spawn_task(&task, window, cx));
    cx.spawn(async move |_| spawn.await.log_err()).detach();
}

/// The same rule as `Linear::start_issue`: a started issue never moves.
fn is_started(row: &IssueRow) -> bool {
    matches!(
        row.issue.status_type.as_str(),
        "started" | "completed" | "canceled"
    )
}

/// Creates the worktree on a background thread, and with `move_issue` moves
/// the issue to In Progress first. Then it opens the worktree and runs its
/// setup.
fn confirm_start(
    workspace: WeakEntity<Workspace>,
    manager: Arc<Manager>,
    row: IssueRow,
    move_issue: bool,
    claude_after_setup: bool,
    then: Option<OpenReview>,
    window: &mut Window,
    cx: &mut App,
) {
    let key = row.issue.identifier;
    let pending_name = add_pending(&manager, &key, format!("{key} {}", row.issue.title), cx);
    window
        .spawn(cx, async move |cx| {
            let started = cx
                .background_spawn({
                    let manager = manager.clone();
                    let key = key.clone();
                    async move { manager.start(&manager.linear(), &key, move_issue) }
                })
                .await;
            match started {
                Ok(meta) => cx.update(|window, cx| {
                    resolve_pending(&manager, &pending_name, Some(&meta), cx);
                    open_worktree(workspace, manager, meta.name, true, claude_after_setup, then, window, cx)
                }),
                Err(error) => cx.update(|_, cx| {
                    resolve_pending(&manager, &pending_name, None, cx);
                    toast(&workspace, format!("Could not create the worktree for {key}: {error:#}"), cx)
                }),
            }
        })
        .detach_and_log_err(cx);
}

/// Opens the worktree as a group of this window and focuses it. It never
/// opens a new window. With `provision`, the setup runs in a terminal there,
/// and with `claude_after_setup`, Claude Code starts when the setup succeeds.
/// With `then`, the Review panel of the worktree opens on that target. A
/// target that starts review threads waits for the setup to succeed.
#[allow(clippy::too_many_arguments)]
pub(crate) fn open_worktree(
    workspace: WeakEntity<Workspace>,
    manager: Arc<Manager>,
    name: String,
    provision: bool,
    claude_after_setup: bool,
    then: Option<OpenReview>,
    window: &mut Window,
    cx: &mut App,
) {
    // A worktree whose checkout folder was deleted would open as an empty
    // folder. Its checkout comes back on its branch first, and then the
    // setup runs again, because the old install and build went with it.
    if !manager.checkout_dir(&name).is_dir() {
        toast(&workspace, format!("The checkout of {name} is gone. Zed makes it again on its branch…"), cx);
        window
            .spawn(cx, async move |cx| {
                let restored = cx
                    .background_spawn({
                        let manager = manager.clone();
                        let name = name.clone();
                        async move { manager.restore_checkout(&name) }
                    })
                    .await;
                match restored {
                    Ok(_) => cx.update(|window, cx| {
                        open_worktree_now(workspace, manager, name, true, claude_after_setup, then, window, cx)
                    }),
                    Err(error) => cx.update(|_, cx| {
                        toast(&workspace, format!("Could not make the checkout of {name} again: {error:#}"), cx)
                    }),
                }
            })
            .detach_and_log_err(cx);
        return;
    }
    // Up next calls this while it updates its panel. Activating the worktree
    // reads every panel of that workspace, Up next too, which would panic.
    window.defer(cx, move |window, cx| {
        open_worktree_now(workspace, manager, name, provision, claude_after_setup, then, window, cx)
    });
}

#[allow(clippy::too_many_arguments)]
fn open_worktree_now(
    workspace: WeakEntity<Workspace>,
    manager: Arc<Manager>,
    name: String,
    provision: bool,
    claude_after_setup: bool,
    then: Option<OpenReview>,
    window: &mut Window,
    cx: &mut App,
) {
    let checkout = manager.checkout_dir(&name);
    let Some(multi_workspace) = window.root::<MultiWorkspace>().flatten() else {
        toast(&workspace, "This window cannot hold another worktree.", cx);
        return;
    };
    let opened = multi_workspace.update(cx, |multi_workspace, cx| {
        multi_workspace.find_or_create_local_workspace(
            PathList::new(std::slice::from_ref(&checkout)),
            None,
            None,
            OpenMode::Activate,
            Some(workspace.clone()),
            window,
            cx,
        )
    });
    window
        .spawn(cx, async move |cx| {
            let opened = opened.await?;
            // The review threads run on the built worktree: the acceptance
            // test starts the instance. So they wait for the setup.
            let after_setup = then.filter(|target| provision && target.starts_threads());
            if after_setup.is_some() {
                open_review_when_loaded(&opened, OpenReview::Panel, cx).await?;
            }
            if let Some(target) = then.filter(|_| after_setup.is_none()) {
                open_review_when_loaded(&opened, target, cx).await?;
                // A review gets a Claude thread, so the worktree shows in the
                // thread dock.
                let starts_own_thread = target.starts_threads();
                let has_thread = cx.update(|_, cx| {
                    agent_ui::terminal_thread_metadata_store::TerminalThreadMetadataStore::try_global(cx)
                        .is_some_and(|store| {
                            let paths = PathList::new(std::slice::from_ref(&checkout));
                            let store = store.read(cx);
                            store.entries_for_path(&paths, None).next().is_some()
                                || store.entries_for_main_worktree_path(&paths, None).next().is_some()
                        })
                })?;
                if !starts_own_thread && !has_thread {
                    // A new workspace loads its panels after it opens.
                    for _ in 0..50 {
                        if cx.update(|_, cx| opened.read(cx).panel::<agent_ui::AgentPanel>(cx).is_some())? {
                            break;
                        }
                        cx.background_executor().timer(Duration::from_millis(100)).await;
                    }
                    let title = format!("Review {}", name.to_uppercase());
                    cx.update(|window, cx| spawn_claude(&opened, title, Some(checkout.clone()), None, window, cx))?;
                    // The Review panel stays in front: it is where the review starts.
                    open_review_when_loaded(&opened, OpenReview::Panel, cx).await?;
                }
            }
            if !provision {
                return Ok(());
            }
            // A new workspace loads its panels after it opens.
            let mut panel = None;
            for _ in 0..50 {
                panel = cx.update(|_, cx| opened.read(cx).panel::<TerminalPanel>(cx))?;
                if panel.is_some() {
                    break;
                }
                cx.background_executor().timer(Duration::from_millis(100)).await;
            }
            let Some(panel) = panel else {
                anyhow::bail!(
                    "The terminal of {name} did not open. Run: n8n-worktree-manager provision {name}"
                );
            };
            let task = provision_task(&manager, &name);
            let spawn = cx.update(|window, cx| {
                panel.update(cx, |panel, cx| panel.spawn_task(&task, window, cx))
            })?;
            let terminal = spawn.await?;
            if !claude_after_setup && after_setup.is_none() {
                return Ok(());
            }
            let Some(terminal) = terminal.upgrade() else {
                return Ok(());
            };
            let finished = cx.update(|_, cx| terminal.read(cx).wait_for_completed_task(cx))?;
            let status = finished.await;
            if !status.is_some_and(|status| status.success()) {
                if after_setup.is_some() {
                    cx.update(|_, cx| {
                        toast(
                            &opened.downgrade(),
                            format!("The setup of {name} failed, so the reviews did not start. Fix the setup, then start them in the Review panel."),
                            cx,
                        )
                    })?;
                }
                return Ok(());
            }
            if let Some(target) = after_setup {
                open_review_when_loaded(&opened, target, cx).await?;
            } else {
                cx.update(|window, cx| spawn_claude(&opened, name.to_uppercase(), Some(checkout), None, window, cx))?;
            }
            Ok(())
        })
        .detach_and_log_err(cx);
}

/// Opens `target` in the Review panel of `workspace`, once the panel is
/// loaded: a new workspace loads its panels after it opens.
async fn open_review_when_loaded(
    workspace: &Entity<Workspace>,
    target: OpenReview,
    cx: &mut gpui::AsyncWindowContext,
) -> anyhow::Result<()> {
    for _ in 0..50 {
        let opened = cx.update(|window, cx| {
            workspace.update(cx, |workspace, cx| plannotator_review::open_review(workspace, target, window, cx))
        })?;
        if opened {
            return Ok(());
        }
        cx.background_executor().timer(Duration::from_millis(100)).await;
    }
    anyhow::bail!("The Review panel did not load, so {target:?} did not open")
}

/// The worktree shows in the threads sidebar at the click, with its Setup
/// row, before the checkout exists. Returns the name it shows under.
fn add_pending(manager: &Manager, name: &str, title: String, cx: &mut App) -> String {
    let name = slugify(name);
    thread_board::add_pending_setup(
        WorktreeSetup {
            name: name.clone().into(),
            title: Some(title.into()),
            checkout: manager.checkout_dir(&name),
            source_repo: manager.settings().default_source_repo.clone(),
            branch: None,
            setup: Setup::pending_since(true, chrono::Utc::now().timestamp()),
        },
        cx,
    );
    name
}

/// The call that makes the worktree ended: the worktree it made takes the
/// place of the pending one, or after an error the pending one goes.
fn resolve_pending(manager: &Manager, pending_name: &str, created: Option<&Meta>, cx: &mut App) {
    let created =
        created.and_then(|meta| WorktreeSetup::from_meta(meta, manager.checkout_dir(&meta.name)));
    thread_board::resolve_pending_setup(pending_name, created, cx);
}

/// Reads the setup of every worktree for the Setup rows of the threads
/// sidebar, and opens the setup terminal when you click one.
pub(crate) fn init_setup_rows(cx: &mut App) {
    let manager = OnceLock::new();
    thread_board::watch_setups(
        move || {
            let manager =
                manager.get_or_init(|| Manager::new(Settings::load(), Arc::new(RealSystem)));
            Ok(manager
                .list()?
                .iter()
                .filter_map(|meta| WorktreeSetup::from_meta(meta, manager.checkout_dir(&meta.name)))
                .collect())
        },
        cx,
    );
    let setups = thread_board::WorktreeSetups::global(cx);
    cx.subscribe(&setups, |_, event: &OpenSetup, cx| {
        open_setup(event.clone(), cx)
    })
    .detach();
}

/// A click on a Setup row: opens the worktree and its setup terminal, or
/// with `retry` runs the setup again from the failed step.
fn open_setup(event: OpenSetup, cx: &mut App) {
    let OpenSetup {
        name,
        retry,
        window,
        workspace,
    } = event;
    let name = name.to_string();
    cx.spawn(async move |cx| {
        let manager = cx
            .background_spawn(async {
                Arc::new(Manager::new(Settings::load(), Arc::new(RealSystem)))
            })
            .await;
        window.update(cx, |_, window, cx| {
            if retry {
                open_worktree(workspace, manager, name, true, false, None, window, cx);
            } else {
                show_setup_terminal(workspace, manager, name, window, cx);
            }
        })
    })
    .detach_and_log_err(cx);
}

fn show_setup_terminal(
    workspace: WeakEntity<Workspace>,
    manager: Arc<Manager>,
    name: String,
    window: &mut Window,
    cx: &mut App,
) {
    let checkout = manager.checkout_dir(&name);
    if !checkout.is_dir() {
        toast(
            &workspace,
            format!("Zed still makes the checkout of {name}."),
            cx,
        );
        return;
    }
    let Some(multi_workspace) = window.root::<MultiWorkspace>().flatten() else {
        toast(&workspace, "This window cannot hold another worktree.", cx);
        return;
    };
    let opened = multi_workspace.update(cx, |multi_workspace, cx| {
        multi_workspace.find_or_create_local_workspace(
            PathList::new(std::slice::from_ref(&checkout)),
            None,
            None,
            OpenMode::Activate,
            Some(workspace.clone()),
            window,
            cx,
        )
    });
    window
        .spawn(cx, async move |cx| {
            let opened = opened.await?;
            let label = setup_label(&name);
            // A new workspace loads its panels after it opens.
            for _ in 0..50 {
                match cx
                    .update(|window, cx| reveal_terminal_of_task(&opened, &label, window, cx))?
                {
                    Some(true) => return Ok(()),
                    Some(false) => break,
                    None => {
                        cx.background_executor()
                            .timer(Duration::from_millis(100))
                            .await
                    }
                }
            }
            let logs = manager.worktree_dir(&name);
            cx.update(|_, cx| {
                toast(
                    &opened.downgrade(),
                    format!(
                        "The setup of {name} did not run in this window. Its logs are in {}.",
                        logs.display()
                    ),
                    cx,
                )
            })?;
            anyhow::Ok(())
        })
        .detach_and_log_err(cx);
}

/// Focuses the terminal of the task `label` in the terminal panel of
/// `workspace`. None while the panel is not loaded, false when no terminal
/// runs that task.
fn reveal_terminal_of_task(
    workspace: &Entity<Workspace>,
    label: &str,
    window: &mut Window,
    cx: &mut App,
) -> Option<bool> {
    let panel = workspace.read(cx).panel::<TerminalPanel>(cx)?;
    let panes: Vec<_> = panel.read(cx).panes().into_iter().cloned().collect();
    let found = panes.into_iter().find_map(|pane| {
        let index = pane.read(cx).items().position(|item| {
            item.act_as::<TerminalView>(cx).is_some_and(|view| {
                view.read(cx)
                    .terminal()
                    .read(cx)
                    .task()
                    .is_some_and(|task| task.spawned_task.label == label)
            })
        })?;
        Some((pane, index))
    });
    let Some((pane, index)) = found else {
        return Some(false);
    };
    workspace.update(cx, |workspace, cx| {
        workspace.focus_panel::<TerminalPanel>(window, cx);
    });
    pane.update(cx, |pane, cx| {
        pane.activate_item(index, true, true, window, cx)
    });
    Some(true)
}

fn setup_label(name: &str) -> String {
    format!("Setup: {name}")
}

fn provision_task(manager: &Manager, name: &str) -> SpawnInTerminal {
    let binary = manager_binary();
    let command = format!("{} provision {name}", binary.display());
    SpawnInTerminal {
        label: setup_label(name),
        full_label: command.clone(),
        command_label: command,
        command: Some(binary.display().to_string()),
        args: vec!["provision".to_string(), name.to_string()],
        cwd: Some(manager.checkout_dir(name)),
        use_new_terminal: false,
        allow_concurrent_runs: false,
        reveal: RevealStrategy::Always,
        ..SpawnInTerminal::default()
    }
}

/// The binary next to the Zed8 executable, as `bundle.sh` puts it, else the
/// one on PATH.
fn manager_binary() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|exe| Some(exe.parent()?.join("n8n-worktree-manager")))
        .filter(|binary| binary.is_file())
        .unwrap_or_else(|| PathBuf::from("n8n-worktree-manager"))
}

pub(crate) fn toast(workspace: &WeakEntity<Workspace>, message: impl Into<String>, cx: &mut App) {
    let message = message.into();
    workspace
        .update(cx, |workspace, cx| {
            let toast = StatusToast::new(message, cx, |this, _| this);
            workspace.toggle_status_toast(toast, cx);
        })
        .log_err();
}

struct StartWorkModal {
    focus_handle: FocusHandle,
    workspace: WeakEntity<Workspace>,
    manager: Arc<Manager>,
    row: IssueRow,
    move_issue: bool,
    claude_after_setup: bool,
    then: Option<OpenReview>,
}

impl StartWorkModal {
    fn confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        confirm_start(
            self.workspace.clone(),
            self.manager.clone(),
            self.row.clone(),
            self.move_issue,
            self.claude_after_setup,
            self.then,
            window,
            cx,
        );
        cx.emit(DismissEvent);
    }

    fn worktree_name(&self) -> String {
        self.row.issue.identifier.to_lowercase()
    }
}

/// A numbered step of the dialog.
fn step(number: &'static str, cx: &App) -> Div {
    div()
        .size_5()
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .bg(cx.theme().colors().element_selected)
        .child(
            Label::new(number)
                .size(LabelSize::XSmall)
                .weight(gpui::FontWeight::SEMIBOLD)
                .color(Color::Accent),
        )
}

impl Render for StartWorkModal {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let issue = self.row.issue.clone();
        let branch = issue
            .branch_name
            .clone()
            .unwrap_or_else(|| self.worktree_name());
        let note = |text: String| Label::new(text).size(LabelSize::Small).color(Color::Muted);
        let started = is_started(&self.row);
        v_flex()
            .key_context("StartWorkModal")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|modal, _: &menu::Confirm, window, cx| modal.confirm(window, cx)))
            .on_action(cx.listener(|_, _: &menu::Cancel, _, cx| cx.emit(DismissEvent)))
            .w(px(560.))
            .px_5()
            .py_5()
            .gap_4()
            .elevation_3(cx)
            .child(
                v_flex()
                    .gap_1()
                    .child(
                        Label::new(issue.identifier.clone())
                            .color(Color::Muted)
                            .buffer_font(cx),
                    )
                    .child(
                        div()
                            .text_size(rems_from_px(17_f32))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(format!("Create a worktree for “{}”", issue.title)),
                    ),
            )
            .child(
                v_flex()
                    .gap_3()
                    .child(
                        h_flex()
                            .items_start()
                            .gap_2p5()
                            .child(step("1", cx))
                            .child(
                                v_flex()
                                    .gap_0p5()
                                    .child(if started {
                                        h_flex()
                                            .gap_1()
                                            .flex_wrap()
                                            .child(Label::new("Keep the status"))
                                            .child(
                                                Label::new(issue.status.clone())
                                                    .weight(gpui::FontWeight::SEMIBOLD),
                                            )
                                            .into_any_element()
                                    } else {
                                        Checkbox::new("start-work-move", ToggleState::from(self.move_issue))
                                            .label("Move the issue to In Progress")
                                            .on_click(cx.listener(|modal, state: &ToggleState, _, cx| {
                                                modal.move_issue = state.selected();
                                                cx.notify();
                                            }))
                                            .into_any_element()
                                    })
                                    .child(note(if started {
                                        "The issue is started already, so nothing is written to Linear."
                                            .to_string()
                                    } else if self.move_issue {
                                        format!("Linear write. Today: {}.", issue.status)
                                    } else {
                                        format!(
                                            "Nothing is written to Linear. The issue stays {}.",
                                            issue.status
                                        )
                                    })),
                            ),
                    )
                    .child(
                        h_flex()
                            .items_start()
                            .gap_2p5()
                            .child(step("2", cx))
                            .child(
                                v_flex()
                                    .gap_1()
                                    .child(
                                        h_flex()
                                            .gap_1()
                                            .flex_wrap()
                                            .child(Label::new("Create worktree"))
                                            .child(Label::new(self.worktree_name()).buffer_font(cx))
                                            .child(Label::new("on the Linear branch")),
                                    )
                                    .child(div().child(chip(branch, None, cx)))
                                    .child(note(
                                        "n8n-worktree-manager makes the branch from origin/master, starts the DB, installs and builds. About 4 minutes."
                                            .to_string(),
                                    )),
                            ),
                    )
                    .child(
                        h_flex()
                            .items_start()
                            .gap_2p5()
                            .child(step("3", cx))
                            .child(
                                v_flex()
                                    .gap_0p5()
                                    .child(
                                        h_flex()
                                            .gap_1()
                                            .flex_wrap()
                                            .child(Label::new("Open it in"))
                                            .child(Label::new("this window").weight(gpui::FontWeight::SEMIBOLD))
                                            .child(Label::new("and focus it")),
                                    )
                                    .child(note(
                                        "A new worktree group in the threads sidebar. The setup runs in a terminal tab there."
                                            .to_string(),
                                    )),
                            ),
                    ),
            )
            .child(
                Checkbox::new(
                    "start-work-claude",
                    ToggleState::from(self.claude_after_setup),
                )
                .label("Start a Claude thread when the setup ends")
                .on_click(cx.listener(|modal, state: &ToggleState, _, cx| {
                    modal.claude_after_setup = state.selected();
                    cx.notify();
                })),
            )
            .child(
                h_flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("start-work-cancel", "Cancel")
                            .style(ButtonStyle::Outlined)
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(DismissEvent))),
                    )
                    .child(
                        Button::new("start-work-confirm", "Create worktree ↵")
                            .style(ButtonStyle::Tinted(ui::TintColor::Accent))
                            .on_click(cx.listener(|modal, _, window, cx| modal.confirm(window, cx))),
                    ),
            )
    }
}

impl Focusable for StartWorkModal {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl EventEmitter<DismissEvent> for StartWorkModal {}

impl ModalView for StartWorkModal {}


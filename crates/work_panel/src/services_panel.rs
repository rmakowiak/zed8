//! The Services panel (Zed8): every worktree with its containers and n8n
//! processes, their health, and the log of the selected one.

use crate::start;
use gpui::{
    Action, App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable, Pixels,
    Render, Task, WeakEntity, Window, actions, px,
};
use n8n_worktree_manager::{
    Manager,
    health::{
        ContainerAction, ContainerGroup, EDITOR, Health, N8N, ServiceHealth, ServiceSource,
        ServiceState, TELEMETRY, WorktreeHealth, WorktreeState, container_logs_command,
        file_logs_command,
    },
    settings::Settings,
    system::{Command, RealSystem},
};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Duration,
};
use task::{RevealStrategy, SpawnInTerminal, TaskId};
use terminal_view::TerminalView;
use ui::{Disclosure, Indicator, Tooltip, prelude::*};
use workspace::{
    Workspace,
    dock::{DockPosition, Panel, PanelEvent},
};

actions!(
    services_panel,
    [
        /// Shows or hides the Services panel.
        ToggleFocus
    ]
);

pub(crate) const TREE_CONTEXT: &str = "ServicesPanelTree";

/// How often the states are read while the panel shows.
const ACTIVE_INTERVAL: Duration = Duration::from_secs(4);
/// How often they are read for the count on the dock button.
const IDLE_INTERVAL: Duration = Duration::from_secs(60);

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum NodeId {
    Worktree(String),
    WorktreeService { worktree: String, service: String },
    Shared(String),
    OtherGroup(String),
    Other { project: String, service: String },
}

/// What the log side shows for a node.
enum LogSource {
    Command { label: String, command: Command },
    Message(String),
}

enum LogContent {
    Loading,
    View(Entity<TerminalView>),
    Message(SharedString),
}

struct Log {
    node: NodeId,
    /// The command line, so a new container id or a new setup step opens a
    /// new log.
    key: String,
    content: LogContent,
}

struct TreeRow {
    node: Option<NodeId>,
    depth: usize,
    label: SharedString,
    port: Option<u16>,
    state: SharedString,
    color: Color,
    tooltip: SharedString,
    expanded: Option<bool>,
}

pub struct ServicesPanel {
    workspace: WeakEntity<Workspace>,
    focus_handle: FocusHandle,
    position: DockPosition,
    /// Made on a background thread, because loading the settings starts a
    /// process.
    manager: Option<Arc<Manager>>,
    health: Option<Health>,
    error: Option<String>,
    expanded: HashSet<NodeId>,
    selected: Option<NodeId>,
    log: Option<Log>,
    /// The terminals of the n8n processes that this panel started.
    processes: HashMap<NodeId, Entity<TerminalView>>,
    /// The nodes with an action that still runs.
    busy: HashSet<NodeId>,
    starting_docker: bool,
    active: bool,
    _poll_task: Task<()>,
    _log_task: Task<()>,
}

fn worktree_color(state: WorktreeState) -> Color {
    match state {
        WorktreeState::Running => Color::Success,
        WorktreeState::Ready => Color::Info,
        WorktreeState::Degraded => Color::Warning,
        WorktreeState::Down => Color::Muted,
        WorktreeState::SettingUp => Color::Accent,
        WorktreeState::Failed => Color::Error,
    }
}

fn service_color(state: ServiceState) -> Color {
    match state {
        ServiceState::Healthy | ServiceState::Running => Color::Success,
        ServiceState::Starting => Color::Accent,
        ServiceState::Unhealthy => Color::Error,
        ServiceState::Stopped => Color::Muted,
        ServiceState::Missing => Color::Warning,
    }
}

/// A short line for the Docker error. The Docker client explains a missing
/// daemon in five lines; the full text stays in the tooltip.
fn docker_message(error: &str) -> String {
    let lower = error.to_lowercase();
    let daemon_down = ["cannot connect", "failed to connect", "connection refused", "no such file"]
        .iter()
        .any(|sign| lower.contains(sign));
    if daemon_down {
        return "Docker does not answer. Colima is probably stopped.".to_string();
    }
    let first_line = error.lines().next().unwrap_or(error);
    format!("Docker did not answer: {first_line}")
}

/// The manager writes its summaries for the CLI, after a colon, so they
/// start in lowercase. A tooltip starts a sentence.
fn sentence(text: &str) -> String {
    let mut characters = text.chars();
    match characters.next() {
        Some(first) => first.to_uppercase().chain(characters).collect(),
        None => String::new(),
    }
}

fn group_label(project: &str) -> String {
    if project.is_empty() {
        "no compose project".to_string()
    } else {
        project.to_string()
    }
}

fn is_container(service: &ServiceHealth) -> bool {
    matches!(service.source, ServiceSource::Container { .. })
}

impl ServicesPanel {
    pub fn new(
        workspace: WeakEntity<Workspace>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let poll_task = cx.spawn_in(window, async move |this, cx| {
            util::shell_env_loaded().await;
            let manager = cx
                .background_spawn(async move {
                    Arc::new(Manager::new(Settings::load(), Arc::new(RealSystem)))
                })
                .await;
            let started = this.update_in(cx, |panel, window, cx| {
                panel.manager = Some(manager);
                panel._poll_task = panel.poll(window, cx);
            });
            started.ok();
        });
        Self {
            workspace,
            focus_handle: cx.focus_handle(),
            position: DockPosition::Bottom,
            manager: None,
            health: None,
            error: None,
            expanded: HashSet::new(),
            selected: None,
            log: None,
            processes: HashMap::new(),
            busy: HashSet::new(),
            starting_docker: false,
            active: false,
            _poll_task: poll_task,
            _log_task: Task::ready(()),
        }
    }

    /// Reads the states now, then again and again. A new call replaces the
    /// loop, so the first read is immediate.
    fn poll(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Task<()> {
        cx.spawn_in(window, async move |this, cx| {
            loop {
                let Ok(Some(manager)) = this.read_with(cx, |panel, _| panel.manager.clone())
                else {
                    return;
                };
                let health = cx
                    .background_spawn(async move { manager.health() })
                    .await;
                let Ok(active) = this.update_in(cx, |panel, window, cx| {
                    panel.set_health(health, window, cx);
                    panel.active
                }) else {
                    return;
                };
                let interval = if active {
                    ACTIVE_INTERVAL
                } else {
                    IDLE_INTERVAL
                };
                cx.background_executor().timer(interval).await;
            }
        })
    }

    fn set_health(
        &mut self,
        health: anyhow::Result<Health>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match health {
            Ok(health) => {
                if self.health.is_none() {
                    self.expand_current_worktree(&health, cx);
                }
                self.health = Some(health);
                self.error = None;
            }
            Err(error) => self.error = Some(format!("{error:#}")),
        }
        self.sync_log(window, cx);
        cx.notify();
    }

    /// The worktree of this window starts open, the others closed.
    fn expand_current_worktree(&mut self, health: &Health, cx: &App) {
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };
        let project = workspace.read(cx).project().read(cx);
        let roots: Vec<_> = project
            .visible_worktrees(cx)
            .map(|worktree| worktree.read(cx).abs_path())
            .collect();
        for worktree in &health.worktrees {
            if roots
                .iter()
                .any(|root| root.starts_with(&worktree.checkout))
            {
                self.expanded
                    .insert(NodeId::Worktree(worktree.name.clone()));
            }
        }
    }

    fn worktree(&self, name: &str) -> Option<&WorktreeHealth> {
        self.health
            .as_ref()?
            .worktrees
            .iter()
            .find(|worktree| worktree.name == name)
    }

    fn service(&self, node: &NodeId) -> Option<&ServiceHealth> {
        let health = self.health.as_ref()?;
        match node {
            NodeId::WorktreeService { worktree, service } => self
                .worktree(worktree)?
                .services
                .iter()
                .find(|candidate| &candidate.name == service),
            NodeId::Shared(name) => health.shared.iter().find(|service| &service.name == name),
            NodeId::Other { project, service } => health
                .other
                .iter()
                .find(|group| &group.project == project)?
                .services
                .iter()
                .find(|candidate| &candidate.name == service),
            NodeId::Worktree(_) | NodeId::OtherGroup(_) => None,
        }
    }

    fn service_row(&self, node: NodeId, depth: usize, service: &ServiceHealth) -> TreeRow {
        // A process that this panel started has no port until it is ready.
        let starting = service.state == ServiceState::Stopped && self.processes.contains_key(&node);
        let state = if starting {
            ServiceState::Starting
        } else {
            service.state
        };
        TreeRow {
            node: Some(node),
            depth,
            label: service.name.clone().into(),
            port: service.port,
            state: state.label().into(),
            color: service_color(state),
            tooltip: service.detail.clone().into(),
            expanded: None,
        }
    }

    fn group_rows(&self, group: &ContainerGroup, rows: &mut Vec<TreeRow>) {
        let node = NodeId::OtherGroup(group.project.clone());
        let expanded = self.expanded.contains(&node);
        let up = group
            .services
            .iter()
            .filter(|service| service.state.is_up())
            .count();
        rows.push(TreeRow {
            node: Some(node),
            depth: 0,
            label: group_label(&group.project).into(),
            port: None,
            state: format!("{up}/{} up", group.services.len()).into(),
            color: if up > 0 { Color::Success } else { Color::Muted },
            tooltip: "Containers that belong to no worktree".into(),
            expanded: Some(expanded),
        });
        if expanded {
            for service in &group.services {
                let node = NodeId::Other {
                    project: group.project.clone(),
                    service: service.name.clone(),
                };
                rows.push(self.service_row(node, 1, service));
            }
        }
    }

    /// The rows of the tree in the order they show. A row without a node is
    /// a section title.
    fn rows(&self) -> Vec<TreeRow> {
        let Some(health) = &self.health else {
            return Vec::new();
        };
        let section = |label: &'static str| TreeRow {
            node: None,
            depth: 0,
            label: label.into(),
            port: None,
            state: SharedString::default(),
            color: Color::Muted,
            tooltip: SharedString::default(),
            expanded: None,
        };
        let mut rows = vec![section("Worktrees")];
        for worktree in &health.worktrees {
            let node = NodeId::Worktree(worktree.name.clone());
            let expanded = self.expanded.contains(&node);
            rows.push(TreeRow {
                node: Some(node),
                depth: 0,
                label: worktree.name.clone().into(),
                port: None,
                state: worktree.state.label().into(),
                color: worktree_color(worktree.state),
                tooltip: sentence(&worktree.summary).into(),
                expanded: Some(expanded),
            });
            if expanded {
                for service in &worktree.services {
                    let node = NodeId::WorktreeService {
                        worktree: worktree.name.clone(),
                        service: service.name.clone(),
                    };
                    rows.push(self.service_row(node, 1, service));
                }
            }
        }
        rows.push(section("Shared"));
        for service in &health.shared {
            rows.push(self.service_row(NodeId::Shared(service.name.clone()), 0, service));
        }
        if !health.other.is_empty() {
            rows.push(section("Other containers"));
            for group in &health.other {
                self.group_rows(group, &mut rows);
            }
        }
        rows
    }

    fn log_source(&self, node: &NodeId) -> LogSource {
        let Some(manager) = &self.manager else {
            return LogSource::Message("Loading".to_string());
        };
        let docker_error = self
            .health
            .as_ref()
            .and_then(|health| health.docker_error.clone());
        let container_or_message = |label: &str, service: &ServiceHealth| match &service.source {
            ServiceSource::Container { id, .. } if !id.is_empty() => LogSource::Command {
                label: label.to_string(),
                command: container_logs_command(id),
            },
            ServiceSource::Container { .. } => LogSource::Message(match &docker_error {
                Some(error) => format!("Docker did not answer: {error}"),
                None => format!(
                    "Docker has no container for {}. Start the services of the worktree.",
                    service.name
                ),
            }),
            ServiceSource::Process { .. } => match &service.log {
                Some(log) => LogSource::Command {
                    label: label.to_string(),
                    command: file_logs_command(log),
                },
                None => LogSource::Message(match service.source {
                    ServiceSource::Process { pid: Some(pid) } => format!(
                        "{} runs with pid {pid}. It was not started from this panel, so its output is in the terminal that started it. Stop it and start it here to see its output.",
                        service.name
                    ),
                    _ => format!("{} is not started.", service.name),
                }),
            },
        };
        match node {
            NodeId::Worktree(name) => {
                let Some(worktree) = self.worktree(name) else {
                    return LogSource::Message(format!("The worktree {name} is gone."));
                };
                if matches!(
                    worktree.state,
                    WorktreeState::SettingUp | WorktreeState::Failed
                ) {
                    return match &worktree.setup_log {
                        Some(log) => LogSource::Command {
                            label: format!("{name} setup"),
                            command: file_logs_command(log),
                        },
                        None => LogSource::Message(
                            worktree
                                .setup_error
                                .clone()
                                .unwrap_or_else(|| worktree.summary.clone()),
                        ),
                    };
                }
                if let Some(error) = docker_error {
                    return LogSource::Message(format!("Docker did not answer: {error}"));
                }
                LogSource::Command {
                    label: format!("{name} containers"),
                    command: manager.worktree_logs_command(name),
                }
            }
            NodeId::WorktreeService { worktree, service } => match self.service(node) {
                Some(health) => container_or_message(&format!("{worktree} {service}"), health),
                None => LogSource::Message(format!("{service} is gone.")),
            },
            NodeId::Shared(name) => match self.service(node) {
                Some(health) => container_or_message(name, health),
                None => LogSource::Message(format!("{name} is gone.")),
            },
            NodeId::Other { service, .. } => match self.service(node) {
                Some(health) => container_or_message(service, health),
                None => LogSource::Message(format!("{service} is gone.")),
            },
            NodeId::OtherGroup(_) => {
                LogSource::Message("Select a container to see its log.".to_string())
            }
        }
    }

    fn open_terminal(
        &self,
        spawn: SpawnInTerminal,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Task<anyhow::Result<Entity<TerminalView>>> {
        let Some(workspace) = self.workspace.upgrade() else {
            return Task::ready(Err(anyhow::anyhow!("The window is gone.")));
        };
        let project = workspace.read(cx).project().clone();
        let terminal = project.update(cx, |project, cx| project.create_terminal_task(spawn, cx));
        let workspace = self.workspace.clone();
        cx.spawn_in(window, async move |_, cx| {
            let terminal = terminal.await?;
            cx.update(|window, cx| {
                cx.new(|cx| {
                    let mut view = TerminalView::new(
                        terminal,
                        workspace,
                        None,
                        project.downgrade(),
                        window,
                        cx,
                    );
                    view.set_show_workspace_actions(false, cx);
                    view
                })
            })
        })
    }

    /// Makes the log side show the selected node. It keeps the terminal that
    /// already follows the same command.
    fn sync_log(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(node) = self.selected.clone().filter(|_| self.active) else {
            self.log = None;
            return;
        };
        if self.processes.contains_key(&node) {
            self.log = None;
            return;
        }
        let source = self.log_source(&node);
        let key = match &source {
            LogSource::Command { command, .. } => format!("{:?} {}", command.cwd, command.line()),
            LogSource::Message(message) => message.clone(),
        };
        if self
            .log
            .as_ref()
            .is_some_and(|log| log.node == node && log.key == key)
        {
            return;
        }
        let (label, command) = match source {
            LogSource::Message(message) => {
                self.log = Some(Log {
                    node,
                    key,
                    content: LogContent::Message(message.into()),
                });
                return;
            }
            LogSource::Command { label, command } => (label, command),
        };
        self.log = Some(Log {
            node: node.clone(),
            key: key.clone(),
            content: LogContent::Loading,
        });
        let spawn = SpawnInTerminal {
            id: TaskId(format!("zed8-services-log: {label}")),
            full_label: command.line(),
            label,
            command_label: command.line(),
            command: Some(command.program.clone()),
            args: command.args.clone(),
            cwd: command.cwd.clone(),
            use_new_terminal: true,
            allow_concurrent_runs: true,
            reveal: RevealStrategy::Never,
            show_summary: false,
            show_command: false,
            show_rerun: false,
            ..SpawnInTerminal::default()
        };
        let opened = self.open_terminal(spawn, window, cx);
        self._log_task = cx.spawn(async move |this, cx| {
            let content = match opened.await {
                Ok(view) => LogContent::View(view),
                Err(error) => LogContent::Message(format!("The log did not open: {error:#}").into()),
            };
            this.update(cx, |panel, cx| {
                if let Some(log) = &mut panel.log
                    && log.node == node
                    && log.key == key
                {
                    log.content = content;
                    cx.notify();
                }
            })
            .ok();
        });
    }

    fn reload_log(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.log = None;
        self.sync_log(window, cx);
        cx.notify();
    }

    fn select(&mut self, node: NodeId, window: &mut Window, cx: &mut Context<Self>) {
        // A click shows that the panel is in front, also when the dock did
        // not say so.
        self.active = true;
        self.selected = Some(node);
        self.sync_log(window, cx);
        cx.notify();
    }

    fn toggle_expanded(&mut self, node: &NodeId, cx: &mut Context<Self>) {
        if !self.expanded.remove(node) {
            self.expanded.insert(node.clone());
        }
        cx.notify();
    }

    fn select_offset(&mut self, offset: isize, window: &mut Window, cx: &mut Context<Self>) {
        let nodes: Vec<NodeId> = self.rows().into_iter().filter_map(|row| row.node).collect();
        if nodes.is_empty() {
            return;
        }
        let current = self
            .selected
            .as_ref()
            .and_then(|selected| nodes.iter().position(|node| node == selected));
        let next = match current {
            Some(index) => (index as isize + offset).clamp(0, nodes.len() as isize - 1) as usize,
            None => 0,
        };
        if let Some(node) = nodes.get(next) {
            self.select(node.clone(), window, cx);
        }
    }

    fn confirm(&mut self, _: &menu::Confirm, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(node) = self.selected.clone()
            && matches!(node, NodeId::Worktree(_) | NodeId::OtherGroup(_))
        {
            self.toggle_expanded(&node, cx);
        }
    }

    /// Runs a blocking call of the manager off the main thread, then reads
    /// the states again and opens the log again.
    fn run(
        &mut self,
        node: NodeId,
        work: impl FnOnce(&Manager) -> anyhow::Result<()> + Send + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(manager) = self.manager.clone() else {
            return;
        };
        self.busy.insert(node.clone());
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let result = cx.background_spawn(async move { work(&manager) }).await;
            this.update_in(cx, |panel, window, cx| {
                panel.busy.remove(&node);
                if let Err(error) = result {
                    start::toast(&panel.workspace, format!("{error:#}"), cx);
                }
                panel.log = None;
                panel._poll_task = panel.poll(window, cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Starts Colima, then reads the states again.
    fn start_docker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(manager) = self.manager.clone() else {
            return;
        };
        if self.starting_docker {
            return;
        }
        self.starting_docker = true;
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_spawn(async move { manager.start_docker() })
                .await;
            this.update_in(cx, |panel, window, cx| {
                panel.starting_docker = false;
                match result {
                    Ok(true) => {}
                    Ok(false) => start::toast(
                        &panel.workspace,
                        "Docker still does not answer, and Colima is not stopped or not installed."
                            .to_string(),
                        cx,
                    ),
                    Err(error) => start::toast(&panel.workspace, format!("{error:#}"), cx),
                }
                panel._poll_task = panel.poll(window, cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Starts `pnpm dev:be` or `pnpm dev:fe:editor` of a worktree in a
    /// terminal that this panel keeps, so its output shows here.
    fn start_process(
        &mut self,
        worktree: String,
        service: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(manager) = self.manager.clone() else {
            return;
        };
        let Some(script) = manager.process_start_script(&worktree, &service) else {
            return;
        };
        let node = NodeId::WorktreeService {
            worktree: worktree.clone(),
            service: service.clone(),
        };
        let spawn = SpawnInTerminal {
            id: TaskId(format!("zed8-services: {worktree} {service}")),
            full_label: script.clone(),
            label: format!("{worktree} {service}"),
            command_label: script.clone(),
            command: Some(script),
            cwd: Some(manager.checkout_dir(&worktree)),
            use_new_terminal: true,
            allow_concurrent_runs: false,
            reveal: RevealStrategy::Never,
            show_summary: true,
            show_command: true,
            show_rerun: false,
            ..SpawnInTerminal::default()
        };
        self.busy.insert(node.clone());
        let opened = self.open_terminal(spawn, window, cx);
        cx.spawn_in(window, async move |this, cx| {
            let opened = opened.await;
            this.update_in(cx, |panel, window, cx| {
                panel.busy.remove(&node);
                match opened {
                    Ok(view) => {
                        panel.processes.insert(node, view);
                        panel.sync_log(window, cx);
                    }
                    Err(error) => start::toast(
                        &panel.workspace,
                        format!("{service} of {worktree} did not start: {error:#}"),
                        cx,
                    ),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn stop_process(
        &mut self,
        node: NodeId,
        pid: Option<u32>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Dropping the terminal ends the process that it started.
        self.processes.remove(&node);
        match pid {
            Some(pid) => self.run(node, move |manager| manager.stop_process(pid), window, cx),
            None => {
                self.sync_log(window, cx);
                cx.notify();
            }
        }
    }

    fn open_worktree(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(manager) = self.manager.clone() else {
            return;
        };
        start::open_worktree(
            self.workspace.clone(),
            manager,
            name,
            false,
            false,
            None,
            window,
            cx,
        );
    }

    fn action_button(
        &self,
        id: &'static str,
        label: &'static str,
        cx: &mut Context<Self>,
        on_click: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> AnyElement {
        Button::new(id, label)
            .label_size(LabelSize::Small)
            .style(ButtonStyle::Subtle)
            .on_click(cx.listener(move |panel, _, window, cx| on_click(panel, window, cx)))
            .into_any_element()
    }

    fn open_url_button(&self, url: String, cx: &mut Context<Self>) -> AnyElement {
        Button::new("open-url", "Open in Browser")
            .label_size(LabelSize::Small)
            .style(ButtonStyle::Subtle)
            .end_icon(
                Icon::new(IconName::ArrowUpRight)
                    .size(IconSize::XSmall)
                    .color(Color::Muted),
            )
            .on_click(cx.listener(move |_, _, _, cx| cx.open_url(&url)))
            .into_any_element()
    }

    fn container_buttons(
        &self,
        node: &NodeId,
        service: &ServiceHealth,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let ServiceSource::Container { id, .. } = &service.source else {
            return Vec::new();
        };
        if id.is_empty() {
            return Vec::new();
        }
        let action = |id: &'static str,
                      label: &'static str,
                      action: ContainerAction,
                      cx: &mut Context<Self>| {
            let node = node.clone();
            let container = match &service.source {
                ServiceSource::Container { id, .. } => id.clone(),
                ServiceSource::Process { .. } => String::new(),
            };
            self.action_button(id, label, cx, move |panel, window, cx| {
                let container = container.clone();
                panel.run(
                    node.clone(),
                    move |manager| manager.container_action(action, &container),
                    window,
                    cx,
                );
            })
        };
        if service.state.is_up() || service.state == ServiceState::Unhealthy {
            vec![
                action("restart", "Restart", ContainerAction::Restart, cx),
                action("stop", "Stop", ContainerAction::Stop, cx),
            ]
        } else {
            vec![action("start", "Start", ContainerAction::Start, cx)]
        }
    }

    /// The buttons for the selected node, by what it is and its state.
    fn buttons(&self, node: &NodeId, cx: &mut Context<Self>) -> Vec<AnyElement> {
        if self.busy.contains(node) {
            return vec![
                Label::new("Working")
                    .size(LabelSize::Small)
                    .color(Color::Muted)
                    .into_any_element(),
            ];
        }
        let mut buttons = Vec::new();
        match node {
            NodeId::Worktree(name) => {
                let Some(worktree) = self.worktree(name) else {
                    return buttons;
                };
                let containers_up = worktree
                    .services
                    .iter()
                    .any(|service| is_container(service) && service.state.is_up());
                if matches!(
                    worktree.state,
                    WorktreeState::Down | WorktreeState::Degraded
                ) {
                    let (node, name) = (node.clone(), name.clone());
                    buttons.push(self.action_button(
                        "up",
                        "Start Services",
                        cx,
                        move |panel, window, cx| {
                            let name = name.clone();
                            panel.run(
                                node.clone(),
                                move |manager| manager.worktree_up(&name),
                                window,
                                cx,
                            );
                        },
                    ));
                }
                if containers_up && worktree.state != WorktreeState::SettingUp {
                    let (node, name) = (node.clone(), name.clone());
                    buttons.push(self.action_button(
                        "stop",
                        "Stop Services",
                        cx,
                        move |panel, window, cx| {
                            let name = name.clone();
                            panel.run(
                                node.clone(),
                                move |manager| manager.worktree_stop(&name),
                                window,
                                cx,
                            );
                        },
                    ));
                }
                let name_for_open = name.clone();
                buttons.push(self.action_button(
                    "open-worktree",
                    "Open Worktree",
                    cx,
                    move |panel, window, cx| {
                        panel.open_worktree(name_for_open.clone(), window, cx);
                    },
                ));
                let page = [EDITOR, N8N].into_iter().find_map(|name| {
                    worktree
                        .services
                        .iter()
                        .find(|service| service.name == name && service.state.is_up())
                        .and_then(|service| service.url.clone())
                });
                if let Some(url) = page {
                    buttons.push(self.open_url_button(url, cx));
                }
            }
            NodeId::WorktreeService { worktree, service } => {
                let Some(health) = self.service(node) else {
                    return buttons;
                };
                match health.source {
                    ServiceSource::Container { .. } => {
                        buttons.extend(self.container_buttons(node, health, cx));
                    }
                    ServiceSource::Process { pid } => {
                        let owned = self.processes.contains_key(node);
                        if pid.is_some() || owned {
                            let node = node.clone();
                            buttons.push(self.action_button(
                                "stop",
                                "Stop",
                                cx,
                                move |panel, window, cx| {
                                    panel.stop_process(node.clone(), pid, window, cx);
                                },
                            ));
                        } else {
                            let (worktree, service) = (worktree.clone(), service.clone());
                            buttons.push(self.action_button(
                                "start",
                                "Start",
                                cx,
                                move |panel, window, cx| {
                                    panel.start_process(
                                        worktree.clone(),
                                        service.clone(),
                                        window,
                                        cx,
                                    );
                                },
                            ));
                        }
                    }
                }
                if health.state.is_up()
                    && let Some(url) = health.url.clone()
                {
                    buttons.push(self.open_url_button(url, cx));
                }
            }
            NodeId::Shared(name) => {
                let Some(health) = self.service(node) else {
                    return buttons;
                };
                // Telemetry and a sandbox with no container start through
                // the manager, which also waits until they are ready.
                let managed = match &health.source {
                    ServiceSource::Process { .. } => Some(TELEMETRY),
                    ServiceSource::Container { id, .. } if id.is_empty() => Some("sandbox"),
                    ServiceSource::Container { .. } => None,
                };
                match managed {
                    Some(service) if health.state.is_up() => {
                        let node = node.clone();
                        buttons.push(self.action_button(
                            "stop",
                            "Stop",
                            cx,
                            move |panel, window, cx| {
                                panel.run(
                                    node.clone(),
                                    move |manager| manager.service_down(service),
                                    window,
                                    cx,
                                );
                            },
                        ));
                    }
                    Some(service) => {
                        let node = node.clone();
                        buttons.push(self.action_button(
                            "start",
                            "Start",
                            cx,
                            move |panel, window, cx| {
                                panel.run(
                                    node.clone(),
                                    move |manager| manager.service_up(service),
                                    window,
                                    cx,
                                );
                            },
                        ));
                    }
                    None => buttons.extend(self.container_buttons(node, health, cx)),
                }
                if name == TELEMETRY
                    && health.state.is_up()
                    && let Some(url) = health.url.clone()
                {
                    buttons.push(self.open_url_button(url, cx));
                }
            }
            NodeId::Other { .. } => {
                if let Some(health) = self.service(node) {
                    buttons.extend(self.container_buttons(node, health, cx));
                }
            }
            NodeId::OtherGroup(_) => {}
        }
        buttons
    }

    fn render_row(&self, index: usize, row: TreeRow, cx: &mut Context<Self>) -> AnyElement {
        let Some(node) = row.node.clone() else {
            return h_flex()
                .px_2()
                .pt_2()
                .pb_1()
                .child(
                    Label::new(row.label.to_uppercase())
                        .size(LabelSize::Small)
                        .weight(gpui::FontWeight::SEMIBOLD)
                        .color(Color::Muted),
                )
                .into_any_element();
        };
        let selected = self.selected.as_ref() == Some(&node);
        let colors = cx.theme().colors();
        let tooltip = row.tooltip.clone();
        let toggles = row.expanded.is_some();
        h_flex()
            .id(("services-row", index))
            .w_full()
            .h(px(24.))
            .px_2()
            .pl(px(8. + 26. * row.depth as f32))
            .gap_1p5()
            .rounded_sm()
            .cursor_pointer()
            .hover(|style| style.bg(colors.ghost_element_hover))
            .when(selected, |this| this.bg(colors.ghost_element_selected))
            .map(|this| match row.expanded {
                Some(expanded) => {
                    let node = node.clone();
                    this.child(
                        Disclosure::new(("services-disclosure", index), expanded).on_click(
                            cx.listener(move |panel, _, _, cx| {
                                panel.toggle_expanded(&node, cx);
                                cx.stop_propagation();
                            }),
                        ),
                    )
                }
                None => this,
            })
            .child(Indicator::dot().color(row.color))
            .child(
                Label::new(row.label)
                    .truncate(),
            )
            .when_some(row.port, |this, port| {
                this.child(
                    Label::new(format!(":{port}")).color(Color::Muted),
                )
            })
            .child(div().flex_1())
            .child(
                Label::new(row.state).color(row.color),
            )
            .when(!tooltip.is_empty(), |this| {
                this.tooltip(Tooltip::text(tooltip))
            })
            .on_click(cx.listener(move |panel, event: &gpui::ClickEvent, window, cx| {
                let was_selected = panel.selected.as_ref() == Some(&node);
                panel.select(node.clone(), window, cx);
                // A second click on a worktree opens or closes it.
                if toggles && (was_selected || event.click_count() > 1) {
                    panel.toggle_expanded(&node, cx);
                }
            }))
            .into_any_element()
    }

    fn render_tree(&self, cx: &mut Context<Self>) -> AnyElement {
        let rows = self.rows();
        let docker_error = self
            .health
            .as_ref()
            .and_then(|health| health.docker_error.clone());
        v_flex()
            .id("services-tree")
            .key_context(TREE_CONTEXT)
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|panel, _: &menu::SelectNext, window, cx| {
                panel.select_offset(1, window, cx);
            }))
            .on_action(cx.listener(|panel, _: &menu::SelectPrevious, window, cx| {
                panel.select_offset(-1, window, cx);
            }))
            .on_action(cx.listener(Self::confirm))
            .size_full()
            .overflow_y_scroll()
            .p_1()
            .when_some(self.error.clone(), |this, error| {
                this.child(
                    div().p_2().child(
                        Label::new(error)
                            .size(LabelSize::Small)
                            .color(Color::Error),
                    ),
                )
            })
            .when_some(docker_error, |this, error| {
                let start_button = if self.starting_docker {
                    Label::new("Starting Colima…")
                        .color(Color::Muted)
                        .into_any_element()
                } else {
                    self.action_button("start-docker", "Start Colima", cx, |panel, window, cx| {
                        panel.start_docker(window, cx)
                    })
                };
                this.child(
                    v_flex()
                        .p_2()
                        .gap_1()
                        .child(
                            div()
                                .id("docker-error")
                                .child(Label::new(docker_message(&error)).color(Color::Warning))
                                .tooltip(Tooltip::text(error)),
                        )
                        .child(start_button),
                )
            })
            .when(self.health.is_none() && self.error.is_none(), |this| {
                this.child(
                    div().p_2().child(
                        Label::new("Reading the worktrees").color(Color::Muted),
                    ),
                )
            })
            .children(
                rows.into_iter()
                    .enumerate()
                    .map(|(index, row)| self.render_row(index, row, cx)),
            )
            .into_any_element()
    }

    /// The title, the state and the reason of the selected node.
    fn describe(&self, node: &NodeId) -> (SharedString, SharedString, Color, SharedString) {
        match node {
            NodeId::Worktree(name) => match self.worktree(name) {
                Some(worktree) => (
                    worktree.name.clone().into(),
                    worktree.state.label().into(),
                    worktree_color(worktree.state),
                    worktree.summary.clone().into(),
                ),
                None => (name.clone().into(), "gone".into(), Color::Muted, "".into()),
            },
            NodeId::OtherGroup(project) => (
                group_label(project).into(),
                "".into(),
                Color::Muted,
                "".into(),
            ),
            NodeId::WorktreeService { service, .. }
            | NodeId::Shared(service)
            | NodeId::Other { service, .. } => {
                let title: SharedString = match node {
                    NodeId::WorktreeService { worktree, .. } => {
                        format!("{worktree} / {service}").into()
                    }
                    _ => service.clone().into(),
                };
                match self.service(node) {
                    Some(health) => (
                        title,
                        health.state.label().into(),
                        service_color(health.state),
                        health.detail.clone().into(),
                    ),
                    None => (title, "gone".into(), Color::Muted, "".into()),
                }
            }
        }
    }

    fn render_detail(&self, cx: &mut Context<Self>) -> AnyElement {
        let placeholder = |text: SharedString| {
            div()
                .size_full()
                .p_4()
                .child(Label::new(text).size(LabelSize::Small).color(Color::Muted))
                .into_any_element()
        };
        let Some(node) = self.selected.clone() else {
            return placeholder(
                "Select a worktree or a service to see its state and its log.".into(),
            );
        };
        let (title, state, color, detail) = self.describe(&node);
        let follows_command = matches!(
            self.log.as_ref().map(|log| &log.content),
            Some(LogContent::View(_) | LogContent::Loading)
        );
        let body = match self.processes.get(&node) {
            Some(view) => view.clone().into_any_element(),
            None => match self.log.as_ref().map(|log| &log.content) {
                Some(LogContent::View(view)) => view.clone().into_any_element(),
                Some(LogContent::Message(message)) => placeholder(message.clone()),
                Some(LogContent::Loading) | None => placeholder("Opening the log".into()),
            },
        };
        v_flex()
            .size_full()
            .min_w_0()
            .child(
                h_flex()
                    .flex_none()
                    .h(px(32.))
                    .px_2()
                    .gap_2()
                    .border_b_1()
                    .border_color(cx.theme().colors().border)
                    .child(Indicator::dot().color(color))
                    .child(Label::new(title))
                    .child(Label::new(state).size(LabelSize::Small).color(color))
                    .child(
                        div().flex_1().min_w_0().child(
                            Label::new(detail)
                                .size(LabelSize::Small)
                                .color(Color::Muted)
                                .truncate(),
                        ),
                    )
                    .children(self.buttons(&node, cx))
                    .when(follows_command, |this| {
                        this.child(
                            IconButton::new("reload-log", IconName::RotateCw)
                                .icon_size(IconSize::Small)
                                .tooltip(Tooltip::text("Open the Log Again"))
                                .on_click(cx.listener(|panel, _, window, cx| {
                                    panel.reload_log(window, cx);
                                })),
                        )
                    }),
            )
            .child(div().flex_1().min_h_0().w_full().child(body))
            .into_any_element()
    }
}

impl Render for ServicesPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let border = cx.theme().colors().border;
        let tree = self.render_tree(cx);
        let detail = self.render_detail(cx);
        let base = div()
            .size_full()
            .bg(cx.theme().colors().panel_background);
        if self.position == DockPosition::Bottom {
            base.flex()
                .flex_row()
                .child(
                    div()
                        .flex_none()
                        .w(px(320.))
                        .h_full()
                        .border_r_1()
                        .border_color(border)
                        .child(tree),
                )
                .child(div().flex_1().min_w_0().h_full().child(detail))
        } else {
            base.flex()
                .flex_col()
                .child(
                    div()
                        .flex_none()
                        .w_full()
                        .h(gpui::relative(0.45))
                        .border_b_1()
                        .border_color(border)
                        .child(tree),
                )
                .child(div().flex_1().min_h_0().w_full().child(detail))
        }
    }
}

impl Focusable for ServicesPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl EventEmitter<PanelEvent> for ServicesPanel {}

impl Panel for ServicesPanel {
    fn persistent_name() -> &'static str {
        "ServicesPanel"
    }

    fn panel_key() -> &'static str {
        "ServicesPanel"
    }

    fn position(&self, _: &Window, _: &App) -> DockPosition {
        self.position
    }

    fn position_is_valid(&self, _: DockPosition) -> bool {
        true
    }

    fn set_position(&mut self, position: DockPosition, _: &mut Window, cx: &mut Context<Self>) {
        self.position = position;
        cx.notify();
    }

    fn default_size(&self, _: &Window, _: &App) -> Pixels {
        if self.position == DockPosition::Bottom {
            px(320.)
        } else {
            px(420.)
        }
    }

    fn icon(&self, _: &Window, _: &App) -> Option<IconName> {
        Some(IconName::Server)
    }

    fn icon_tooltip(&self, _: &Window, _: &App) -> Option<&'static str> {
        Some("Services")
    }

    /// The number of worktrees that need a look.
    fn icon_label(&self, _: &Window, _: &App) -> Option<String> {
        let count = self
            .health
            .as_ref()?
            .worktrees
            .iter()
            .filter(|worktree| {
                matches!(
                    worktree.state,
                    WorktreeState::Failed | WorktreeState::Degraded
                )
            })
            .count();
        (count > 0).then(|| count.to_string())
    }

    fn toggle_action(&self) -> Box<dyn Action> {
        Box::new(ToggleFocus)
    }

    fn set_active(&mut self, active: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.active == active {
            return;
        }
        self.active = active;
        if active {
            if self.manager.is_some() {
                self._poll_task = self.poll(window, cx);
            }
        } else {
            // The log terminals follow a command, so they end with the view.
            self.log = None;
        }
        cx.notify();
    }

    fn activation_priority(&self) -> u32 {
        22
    }
}

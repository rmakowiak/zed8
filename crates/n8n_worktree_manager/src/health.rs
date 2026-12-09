//! What runs for each worktree: the containers of its compose project and
//! the n8n processes on its ports. One `docker ps` and one `lsof` cover all
//! worktrees, so a poll stays cheap with many of them.

use anyhow::Result;
use serde::Serialize;
use std::collections::HashMap;
use std::path::PathBuf;

use crate::model::{Meta, SetupStatus, Step, TELEMETRY_PORT};
use crate::render::compose_project;
use crate::services::SANDBOX_PROJECT;
use crate::system::Command;
use crate::{CHECKOUT, Manager};

/// The backend of a worktree, started with `pnpm dev:be`.
pub const N8N: &str = "n8n";
/// The Vite dev server of a worktree, started with `pnpm dev:fe:editor`.
pub const EDITOR: &str = "editor";
pub const TELEMETRY: &str = "telemetry";

const WORKTREE_CONTAINERS: [&str; 4] = ["postgres", "pgweb", "pgweb-theme", "mailpit"];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ServiceState {
    /// Up, and its health check passes.
    Healthy,
    /// Up, and it has no health check.
    Running,
    Starting,
    Unhealthy,
    Stopped,
    /// The worktree needs this container, and Docker does not have it.
    Missing,
}

impl ServiceState {
    pub fn is_up(self) -> bool {
        matches!(self, Self::Healthy | Self::Running | Self::Starting)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Healthy => "healthy",
            Self::Running => "running",
            Self::Starting => "starting",
            Self::Unhealthy => "unhealthy",
            Self::Stopped => "stopped",
            Self::Missing => "missing",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ServiceSource {
    Container { id: String, container: String },
    Process { pid: Option<u32> },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ServiceHealth {
    pub name: String,
    pub source: ServiceSource,
    pub state: ServiceState,
    /// The status line of Docker ("Up 10 hours (healthy)"), or what the
    /// process check found.
    pub detail: String,
    /// The port on this machine.
    pub port: Option<u16>,
    /// The page of the service, when it has one.
    pub url: Option<String>,
    /// The log file, for a process that writes one.
    pub log: Option<PathBuf>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WorktreeState {
    /// The containers are up and n8n answers.
    Running,
    /// The containers are up and n8n is not started.
    Ready,
    /// A part that must be up is down or unhealthy.
    Degraded,
    Down,
    SettingUp,
    Failed,
}

impl WorktreeState {
    pub fn label(self) -> &'static str {
        match self {
            Self::Running => "up",
            Self::Ready => "ready",
            Self::Degraded => "degraded",
            Self::Down => "down",
            Self::SettingUp => "setting up",
            Self::Failed => "failed",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct WorktreeHealth {
    pub name: String,
    pub issue: Option<String>,
    pub branch: String,
    pub state: WorktreeState,
    /// One line that says why the worktree has this state.
    pub summary: String,
    pub setup_error: Option<String>,
    /// The log of the setup step that runs or failed.
    pub setup_log: Option<PathBuf>,
    pub dir: PathBuf,
    pub checkout: PathBuf,
    pub services: Vec<ServiceHealth>,
}

/// Containers that belong to no worktree, by compose project.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ContainerGroup {
    pub project: String,
    pub services: Vec<ServiceHealth>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Health {
    pub worktrees: Vec<WorktreeHealth>,
    /// The services that all worktrees share: sandbox and telemetry.
    pub shared: Vec<ServiceHealth>,
    pub other: Vec<ContainerGroup>,
    /// Why Docker did not answer. The container states are unknown then.
    pub docker_error: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Container {
    id: String,
    name: String,
    state: String,
    status: String,
    project: String,
    service: String,
    ports: String,
}

const PS_FORMAT: &str = "{{.ID}}\t{{.Names}}\t{{.State}}\t{{.Status}}\t{{.Label \"com.docker.compose.project\"}}\t{{.Label \"com.docker.compose.service\"}}\t{{.Ports}}";

fn parse_containers(text: &str) -> Vec<Container> {
    text.lines()
        .filter_map(|line| {
            let mut fields = line.split('\t');
            let mut next = || fields.next().map(|field| field.trim().to_string());
            Some(Container {
                id: next().filter(|id| !id.is_empty())?,
                name: next()?,
                state: next()?,
                status: next()?,
                project: next().unwrap_or_default(),
                service: next().unwrap_or_default(),
                ports: next().unwrap_or_default(),
            })
        })
        .collect()
}

fn container_state(container: &Container) -> ServiceState {
    match container.state.as_str() {
        "running" if container.status.contains("(healthy)") => ServiceState::Healthy,
        "running" if container.status.contains("(unhealthy)") => ServiceState::Unhealthy,
        "running" if container.status.contains("(health: starting)") => ServiceState::Starting,
        "running" => ServiceState::Running,
        "restarting" => ServiceState::Starting,
        _ => ServiceState::Stopped,
    }
}

/// The first port that the container publishes on this machine, from text
/// like "80/tcp, 0.0.0.0:27440->8081/tcp".
fn published_port(ports: &str) -> Option<u16> {
    ports.split(',').find_map(|mapping| {
        let (host, _) = mapping.trim().split_once("->")?;
        host.rsplit_once(':')?.1.parse().ok()
    })
}

/// The pid that listens on each TCP port, from `lsof -Fpn`.
pub(crate) fn parse_listeners(text: &str) -> HashMap<u16, u32> {
    let mut listeners = HashMap::new();
    let mut pid = None;
    for line in text.lines() {
        if let Some(value) = line.strip_prefix('p') {
            pid = value.parse::<u32>().ok();
        } else if let Some(address) = line.strip_prefix('n')
            && let Some(pid) = pid
            && let Some(port) = address
                .rsplit_once(':')
                .and_then(|(_, port)| port.parse::<u16>().ok())
        {
            listeners.entry(port).or_insert(pid);
        }
    }
    listeners
}

fn container_service(
    name: &str,
    container: &Container,
    port: Option<u16>,
    url: Option<String>,
) -> ServiceHealth {
    ServiceHealth {
        name: name.to_string(),
        source: ServiceSource::Container {
            id: container.id.clone(),
            container: container.name.clone(),
        },
        state: container_state(container),
        detail: container.status.clone(),
        port: port.or_else(|| published_port(&container.ports)),
        url,
        log: None,
    }
}

fn missing_container(name: &str, port: Option<u16>) -> ServiceHealth {
    ServiceHealth {
        name: name.to_string(),
        source: ServiceSource::Container {
            id: String::new(),
            container: String::new(),
        },
        state: ServiceState::Missing,
        detail: "no container".to_string(),
        port,
        url: None,
        log: None,
    }
}

fn local_url(port: u16) -> String {
    format!("http://localhost:{port}")
}

fn setup_log(meta: &Meta, dir: &std::path::Path) -> Option<PathBuf> {
    let setup = meta.setup.as_ref()?;
    if setup.status == SetupStatus::Done {
        return None;
    }
    let file = match setup.step? {
        Step::Install => "install.log",
        Step::Build => "build.log",
        Step::BadgeBuild => "build-badge.log",
        Step::Files | Step::ComposeUp | Step::WaitPostgres => return None,
    };
    Some(dir.join(file))
}

/// The state of a worktree from its setup and its services, with the reason
/// in one line.
fn worktree_state(meta: &Meta, services: &[ServiceHealth]) -> (WorktreeState, String) {
    if let Some(setup) = &meta.setup {
        match setup.status {
            SetupStatus::Failed => {
                return (WorktreeState::Failed, format!("setup {}", setup.summary()));
            }
            SetupStatus::Pending | SetupStatus::Running => {
                let (done, total) = setup.progress();
                let step = setup
                    .step
                    .map(|step| format!(": {}", step.label()))
                    .unwrap_or_default();
                return (
                    WorktreeState::SettingUp,
                    format!("setting up {done}/{total}{step}"),
                );
            }
            SetupStatus::Done => {}
        }
    }
    let is_container =
        |service: &&ServiceHealth| matches!(service.source, ServiceSource::Container { .. });
    let broken: Vec<&str> = services
        .iter()
        .filter(is_container)
        .filter(|service| !service.state.is_up() || service.state == ServiceState::Unhealthy)
        .map(|service| service.name.as_str())
        .collect();
    let containers = services.iter().filter(is_container).count();
    let n8n = services
        .iter()
        .find(|service| service.name == N8N)
        .map(|service| service.state)
        .unwrap_or(ServiceState::Stopped);
    if broken.len() == containers && !n8n.is_up() && n8n != ServiceState::Unhealthy {
        return (WorktreeState::Down, "the containers are stopped".to_string());
    }
    if !broken.is_empty() {
        let verb = if broken.len() == 1 { "is" } else { "are" };
        return (
            WorktreeState::Degraded,
            format!("{} {verb} down", broken.join(", ")),
        );
    }
    match n8n {
        ServiceState::Healthy | ServiceState::Running => {
            (WorktreeState::Running, "n8n is up".to_string())
        }
        ServiceState::Starting => (WorktreeState::Running, "n8n is starting".to_string()),
        ServiceState::Unhealthy => (
            WorktreeState::Degraded,
            "n8n does not answer".to_string(),
        ),
        ServiceState::Stopped | ServiceState::Missing => (
            WorktreeState::Ready,
            "the containers are up, n8n is not started".to_string(),
        ),
    }
}

impl Manager {
    /// The state of every worktree, of the shared services, and of the
    /// other containers on this machine.
    pub fn health(&self) -> Result<Health> {
        let metas = self.list()?;
        let ps = self
            .system
            .run(&Command::new("docker").args(["ps", "-a", "--format", PS_FORMAT]))?;
        let docker_error = (!ps.success).then(|| {
            let error = ps.stderr.trim();
            if error.is_empty() {
                "docker ps failed".to_string()
            } else {
                error.to_string()
            }
        });
        let mut containers = if ps.success {
            parse_containers(&ps.stdout)
        } else {
            Vec::new()
        };
        let listeners = self
            .system
            .run(&Command::new("lsof").args(["-nP", "-iTCP", "-sTCP:LISTEN", "-Fpn"]))
            .map(|output| parse_listeners(&output.stdout))
            .unwrap_or_default();

        let mut worktrees = Vec::new();
        for meta in &metas {
            let project = compose_project(&meta.name);
            let (mine, rest): (Vec<_>, Vec<_>) = containers
                .into_iter()
                .partition(|container| container.project == project);
            containers = rest;
            worktrees.push(self.worktree_health(meta, mine, &listeners));
        }

        let (sandbox, rest): (Vec<_>, Vec<_>) = containers
            .into_iter()
            .partition(|container| container.project == SANDBOX_PROJECT);
        let mut shared: Vec<ServiceHealth> = sandbox
            .iter()
            .map(|container| container_service(&container.service, container, None, None))
            .collect();
        if shared.is_empty() && metas.iter().any(|meta| meta.sandbox) {
            shared.push(missing_container("sandbox", Some(crate::model::SANDBOX_PORT)));
        }
        shared.sort_by(|a, b| a.name.cmp(&b.name));
        shared.push(self.telemetry_health(&listeners));

        let mut other: Vec<ContainerGroup> = Vec::new();
        for container in &rest {
            let name = if container.service.is_empty() {
                container.name.as_str()
            } else {
                container.service.as_str()
            };
            let service = container_service(name, container, None, None);
            match other
                .iter_mut()
                .find(|group| group.project == container.project)
            {
                Some(group) => group.services.push(service),
                None => other.push(ContainerGroup {
                    project: container.project.clone(),
                    services: vec![service],
                }),
            }
        }
        other.sort_by(|a, b| a.project.cmp(&b.project));

        Ok(Health {
            worktrees,
            shared,
            other,
            docker_error,
        })
    }

    fn worktree_health(
        &self,
        meta: &Meta,
        mut containers: Vec<Container>,
        listeners: &HashMap<u16, u32>,
    ) -> WorktreeHealth {
        let ports = &meta.ports;
        let mut services = vec![
            self.process_health(N8N, ports.n8n, Some("healthz"), listeners),
            self.process_health(EDITOR, ports.editor, None, listeners),
        ];
        let mut expected: Vec<&str> = WORKTREE_CONTAINERS.to_vec();
        if meta.queue {
            expected.push("redis");
        }
        for name in expected {
            let (port, url) = match name {
                "postgres" => (Some(ports.postgres), None),
                "pgweb-theme" => (Some(ports.pgweb), Some(local_url(ports.pgweb))),
                "mailpit" => (Some(ports.mailpit_http), Some(local_url(ports.mailpit_http))),
                "redis" => (Some(ports.redis), None),
                _ => (None, None),
            };
            let found = containers
                .iter()
                .position(|container| container.service == name)
                .map(|index| containers.remove(index));
            services.push(match found {
                Some(container) => container_service(name, &container, port, url),
                None => missing_container(name, port),
            });
        }
        // A container that the template does not know, for example redis
        // after the queue was switched off.
        for container in &containers {
            services.push(container_service(&container.service, container, None, None));
        }

        let dir = self.worktree_dir(&meta.name);
        let (state, summary) = worktree_state(meta, &services);
        WorktreeHealth {
            name: meta.name.clone(),
            issue: meta.issue.clone(),
            branch: meta.branch.clone(),
            state,
            summary,
            setup_error: meta.setup.as_ref().and_then(|setup| setup.error.clone()),
            setup_log: setup_log(meta, &dir),
            checkout: dir.join(CHECKOUT),
            dir,
            services,
        }
    }

    /// A process counts as running when something listens on its port. With
    /// a health path, it is healthy only when that path answers.
    fn process_health(
        &self,
        name: &str,
        port: u16,
        health_path: Option<&str>,
        listeners: &HashMap<u16, u32>,
    ) -> ServiceHealth {
        let pid = listeners.get(&port).copied();
        let (state, detail) = match (pid, health_path) {
            (None, _) => (ServiceState::Stopped, "not started".to_string()),
            (Some(pid), None) => (ServiceState::Running, format!("pid {pid}")),
            (Some(pid), Some(path)) => {
                let url = format!("http://localhost:{port}/{path}");
                let answers = self
                    .system
                    .run(&Command::new("curl").args(["-fsS", "-m", "2", "-o", "/dev/null", &url]))
                    .is_ok_and(|output| output.success);
                if answers {
                    (ServiceState::Healthy, format!("pid {pid}"))
                } else {
                    (
                        ServiceState::Unhealthy,
                        format!("pid {pid}, /{path} does not answer"),
                    )
                }
            }
        };
        ServiceHealth {
            name: name.to_string(),
            source: ServiceSource::Process { pid },
            state,
            detail,
            port: Some(port),
            url: Some(local_url(port)),
            log: None,
        }
    }

    fn telemetry_health(&self, listeners: &HashMap<u16, u32>) -> ServiceHealth {
        let mut service = self.process_health(TELEMETRY, TELEMETRY_PORT, Some("health"), listeners);
        service.log = Some(self.settings.shared_dir(TELEMETRY).join("telemetry.log"));
        service
    }

    /// Starts the containers of a worktree.
    pub fn worktree_up(&self, name: &str) -> Result<()> {
        let meta = self.show(name)?;
        self.compose_up(&meta).map(|_| ())
    }

    /// Stops the containers of a worktree and keeps their data.
    pub fn worktree_stop(&self, name: &str) -> Result<()> {
        let meta = self.show(name)?;
        self.run(&self.compose().arg("stop").cwd(self.worktree_dir(&meta.name)))
            .map(|_| ())
    }

    /// `docker start`, `docker stop` or `docker restart` on one container.
    pub fn container_action(&self, action: ContainerAction, id: &str) -> Result<()> {
        self.run_docker(&Command::new("docker").args([action.verb(), id]))
            .map(|_| ())
    }

    pub fn stop_process(&self, pid: u32) -> Result<()> {
        self.run(&Command::new("kill").arg(pid.to_string()))
            .map(|_| ())
    }

    /// The command that follows the logs of all containers of a worktree.
    pub fn worktree_logs_command(&self, name: &str) -> Command {
        self.compose()
            .args(["logs", "--follow", "--tail", "200"])
            .cwd(self.worktree_dir(name))
    }

    /// The shell line that starts a process of a worktree in its checkout,
    /// the same line as the Zed task of the worktree.
    pub fn process_start_script(&self, name: &str, service: &str) -> Option<String> {
        let script = match service {
            N8N => "dev:be",
            EDITOR => "dev:fe:editor",
            _ => return None,
        };
        let env = self.worktree_dir(name).join("env.sh");
        Some(format!("source \"{}\" && pnpm {script}", env.display()))
    }
}

/// The command that follows the log of one container.
pub fn container_logs_command(id: &str) -> Command {
    Command::new("docker").args(["logs", "--follow", "--tail", "500", id])
}

/// The command that follows a log file.
pub fn file_logs_command(path: &std::path::Path) -> Command {
    Command::new("tail").args(["-n", "500", "-F"]).arg(path.to_string_lossy())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContainerAction {
    Start,
    Stop,
    Restart,
}

impl ContainerAction {
    fn verb(self) -> &'static str {
        match self {
            Self::Start => "start",
            Self::Stop => "stop",
            Self::Restart => "restart",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    #[test]
    fn a_container_state_comes_from_the_state_and_the_health_in_the_status() {
        let state = |state: &str, status: &str| {
            container_state(&Container {
                id: "1".to_string(),
                name: String::new(),
                state: state.to_string(),
                status: status.to_string(),
                project: String::new(),
                service: String::new(),
                ports: String::new(),
            })
        };

        assert_eq!(state("running", "Up 10 hours (healthy)"), ServiceState::Healthy);
        assert_eq!(state("running", "Up 2 minutes (unhealthy)"), ServiceState::Unhealthy);
        assert_eq!(
            state("running", "Up 2 seconds (health: starting)"),
            ServiceState::Starting
        );
        assert_eq!(state("running", "Up 4 days"), ServiceState::Running);
        assert_eq!(state("restarting", "Restarting (1) 2 seconds ago"), ServiceState::Starting);
        assert_eq!(state("exited", "Exited (127) 3 weeks ago"), ServiceState::Stopped);
    }

    #[test]
    fn the_published_port_is_the_host_side_of_the_first_mapping() {
        assert_eq!(
            published_port("80/tcp, 0.0.0.0:27440->8081/tcp, [::]:27440->8081/tcp"),
            Some(27440)
        );
        assert_eq!(published_port("8081/tcp"), None);
        assert_eq!(published_port(""), None);
    }

    #[test]
    fn listeners_map_each_port_to_the_pid_above_it() {
        let text = "p630\nn*:7000\nn*:5000\np908\nn127.0.0.1:7265\nn[::1]:25686\n";

        let listeners = parse_listeners(text);

        assert_eq!(listeners.get(&7000), Some(&630));
        assert_eq!(listeners.get(&5000), Some(&630));
        assert_eq!(listeners.get(&7265), Some(&908));
        assert_eq!(listeners.get(&25686), Some(&908));
    }
}

use n8n_worktree_manager::health::{ContainerAction, ServiceSource, ServiceState, WorktreeState};
use n8n_worktree_manager::model::{Meta, Setup, SetupStatus, Step};
use n8n_worktree_manager::settings::{Secrets, Settings};
use n8n_worktree_manager::store::Store;
use n8n_worktree_manager::system::{FakeSystem, Output};
use n8n_worktree_manager::Manager;
use pretty_assertions::assert_eq;
use std::path::PathBuf;
use std::sync::Arc;

struct Setup_ {
    _home: tempfile::TempDir,
    wt_home: PathBuf,
    system: Arc<FakeSystem>,
    manager: Manager,
}

fn setup() -> Setup_ {
    let home = tempfile::tempdir().expect("temp dir");
    let wt_home = home.path().join("wt");
    let settings = Settings::new(wt_home.clone(), Secrets::default());
    let system = Arc::new(FakeSystem::default());
    let manager = Manager::new(settings, system.clone());
    Setup_ {
        _home: home,
        wt_home,
        system,
        manager,
    }
}

fn add_worktree(setup: &Setup_, name: &str, slot: u16, change: impl FnOnce(&mut Meta)) -> Meta {
    let mut meta = Meta::new(name, slot, name, "master", "/source");
    meta.sandbox = false;
    change(&mut meta);
    std::fs::create_dir_all(setup.wt_home.join("n8n").join(name)).expect("worktree dir");
    Store::new(setup.wt_home.clone())
        .write(&meta)
        .expect("write meta");
    meta
}

fn container(id: &str, project: &str, service: &str, state: &str, status: &str) -> String {
    format!("{id}\t{project}-{service}-1\t{state}\t{status}\t{project}\t{service}\t\n")
}

fn healthy_containers(project: &str) -> String {
    [
        container("a1", project, "postgres", "running", "Up 2 hours (healthy)"),
        container("a2", project, "pgweb", "running", "Up 2 hours"),
        container("a3", project, "pgweb-theme", "running", "Up 2 hours"),
        container("a4", project, "mailpit", "running", "Up 2 hours (healthy)"),
    ]
    .concat()
}

#[test]
fn a_worktree_with_its_containers_up_and_no_n8n_is_ready() {
    let setup = setup();
    add_worktree(&setup, "one", 0, |_| {});
    setup
        .system
        .respond("docker ps", Output::ok(&healthy_containers("n8n-wt-one")));

    let health = setup.manager.health().expect("health");

    let worktree = &health.worktrees[0];
    assert_eq!(worktree.state, WorktreeState::Ready);
    assert_eq!(worktree.summary, "the containers are up, n8n is not started");
    let names: Vec<_> = worktree
        .services
        .iter()
        .map(|service| (service.name.as_str(), service.state))
        .collect();
    assert_eq!(
        names,
        [
            ("n8n", ServiceState::Stopped),
            ("editor", ServiceState::Stopped),
            ("postgres", ServiceState::Healthy),
            ("pgweb", ServiceState::Running),
            ("pgweb-theme", ServiceState::Running),
            ("mailpit", ServiceState::Healthy),
        ]
    );
    assert_eq!(health.docker_error, None);
}

#[test]
fn a_worktree_is_up_when_n8n_listens_and_its_health_path_answers() {
    let setup = setup();
    let meta = add_worktree(&setup, "one", 0, |_| {});
    setup
        .system
        .respond("docker ps", Output::ok(&healthy_containers("n8n-wt-one")));
    setup.system.respond(
        "lsof",
        Output::ok(&format!("p4242\nn*:{}\n", meta.ports.n8n)),
    );

    let health = setup.manager.health().expect("health");

    let worktree = &health.worktrees[0];
    assert_eq!(worktree.state, WorktreeState::Running);
    let n8n = &worktree.services[0];
    assert_eq!(n8n.state, ServiceState::Healthy);
    assert_eq!(n8n.source, ServiceSource::Process { pid: Some(4242) });
    assert!(
        setup
            .system
            .commands()
            .iter()
            .any(|line| line.ends_with(&format!("http://localhost:{}/healthz", meta.ports.n8n)))
    );
}

#[test]
fn n8n_that_listens_and_does_not_answer_makes_the_worktree_degraded() {
    let setup = setup();
    let meta = add_worktree(&setup, "one", 0, |_| {});
    setup
        .system
        .respond("docker ps", Output::ok(&healthy_containers("n8n-wt-one")));
    setup.system.respond(
        "lsof",
        Output::ok(&format!("p4242\nn*:{}\n", meta.ports.n8n)),
    );
    setup.system.fail("curl");

    let health = setup.manager.health().expect("health");

    assert_eq!(health.worktrees[0].state, WorktreeState::Degraded);
    assert_eq!(health.worktrees[0].summary, "n8n does not answer");
}

#[test]
fn an_exited_container_makes_the_worktree_degraded_and_names_it() {
    let setup = setup();
    add_worktree(&setup, "one", 0, |_| {});
    let containers = [
        container("a1", "n8n-wt-one", "postgres", "running", "Up 2 hours (healthy)"),
        container("a2", "n8n-wt-one", "pgweb", "running", "Up 2 hours"),
        container("a3", "n8n-wt-one", "pgweb-theme", "exited", "Exited (127) 3 weeks ago"),
    ]
    .concat();
    setup.system.respond("docker ps", Output::ok(&containers));

    let health = setup.manager.health().expect("health");

    let worktree = &health.worktrees[0];
    assert_eq!(worktree.state, WorktreeState::Degraded);
    assert_eq!(worktree.summary, "pgweb-theme, mailpit are down");
    let mailpit = worktree
        .services
        .iter()
        .find(|service| service.name == "mailpit")
        .expect("mailpit");
    assert_eq!(mailpit.state, ServiceState::Missing);
}

#[test]
fn a_worktree_without_running_containers_is_down() {
    let setup = setup();
    add_worktree(&setup, "one", 0, |_| {});

    let health = setup.manager.health().expect("health");

    assert_eq!(health.worktrees[0].state, WorktreeState::Down);
}

#[test]
fn the_setup_state_wins_over_the_containers() {
    let setup = setup();
    add_worktree(&setup, "running", 0, |meta| {
        meta.setup = Some(Setup {
            status: SetupStatus::Running,
            done: vec![Step::Files, Step::ComposeUp, Step::WaitPostgres],
            step: Some(Step::Install),
            error: None,
            build: true,
            ..Setup::pending(true)
        });
    });
    add_worktree(&setup, "broken", 1, |meta| {
        meta.setup = Some(Setup {
            status: SetupStatus::Failed,
            done: vec![Step::Files],
            step: Some(Step::Build),
            error: Some("pnpm build failed".to_string()),
            build: true,
            ..Setup::pending(true)
        });
    });

    let health = setup.manager.health().expect("health");

    let broken = &health.worktrees[0];
    assert_eq!(broken.state, WorktreeState::Failed);
    assert_eq!(broken.summary, "setup failed at build");
    assert_eq!(broken.setup_error.as_deref(), Some("pnpm build failed"));
    assert_eq!(
        broken.setup_log,
        Some(setup.wt_home.join("n8n/broken/build.log"))
    );
    let running = &health.worktrees[1];
    assert_eq!(running.state, WorktreeState::SettingUp);
    assert_eq!(running.summary, "setting up 3/6: install");
}

#[test]
fn containers_of_no_worktree_are_grouped_by_compose_project() {
    let setup = setup();
    add_worktree(&setup, "one", 0, |_| {});
    let containers = [
        healthy_containers("n8n-wt-one"),
        container("b1", "n8n-wt-gone", "postgres", "running", "Up 4 days (healthy)"),
        container("b2", "n8n-wt-gone", "mailpit", "exited", "Exited (0) 4 days ago"),
        "c1\tloose\trunning\tUp 1 hour\t\t\t0.0.0.0:9000->9000/tcp\n".to_string(),
    ]
    .concat();
    setup.system.respond("docker ps", Output::ok(&containers));

    let health = setup.manager.health().expect("health");

    let groups: Vec<_> = health
        .other
        .iter()
        .map(|group| {
            let services: Vec<_> = group
                .services
                .iter()
                .map(|service| (service.name.as_str(), service.state, service.port))
                .collect();
            (group.project.as_str(), services)
        })
        .collect();
    assert_eq!(
        groups,
        [
            ("", vec![("loose", ServiceState::Running, Some(9000))]),
            (
                "n8n-wt-gone",
                vec![
                    ("postgres", ServiceState::Healthy, None),
                    ("mailpit", ServiceState::Stopped, None),
                ]
            ),
        ]
    );
}

#[test]
fn a_docker_that_does_not_answer_is_reported_and_is_no_error() {
    let setup = setup();
    add_worktree(&setup, "one", 0, |_| {});
    setup.system.respond(
        "docker ps",
        Output::failed("Cannot connect to the Docker daemon"),
    );

    let health = setup.manager.health().expect("health");

    assert_eq!(
        health.docker_error.as_deref(),
        Some("Cannot connect to the Docker daemon")
    );
    assert_eq!(health.worktrees.len(), 1);
}

#[test]
fn the_shared_services_are_the_sandbox_containers_and_telemetry() {
    let setup = setup();
    add_worktree(&setup, "one", 0, |meta| meta.sandbox = true);
    setup.system.respond("lsof", Output::ok("p77\nn*:19081\n"));

    let health = setup.manager.health().expect("health");

    let shared: Vec<_> = health
        .shared
        .iter()
        .map(|service| (service.name.as_str(), service.state))
        .collect();
    assert_eq!(
        shared,
        [
            ("sandbox", ServiceState::Missing),
            ("telemetry", ServiceState::Healthy),
        ]
    );
    assert_eq!(
        health.shared[1].log,
        Some(setup.wt_home.join("shared/telemetry/telemetry.log"))
    );
}

#[test]
fn the_actions_run_compose_in_the_worktree_folder_and_docker_on_a_container() {
    let setup = setup();
    add_worktree(&setup, "one", 0, |_| {});

    setup.manager.worktree_up("one").expect("up");
    setup.manager.worktree_stop("one").expect("stop");
    setup
        .manager
        .container_action(ContainerAction::Restart, "a1")
        .expect("restart");
    setup.manager.stop_process(4242).expect("kill");

    assert_eq!(
        setup.system.commands(),
        [
            "docker compose up -d",
            "docker compose stop",
            "docker restart a1",
            "kill 4242",
        ]
    );
    let dir = setup.wt_home.join("n8n/one");
    assert_eq!(setup.system.recorded()[1].cwd, Some(dir.clone()));
    assert_eq!(
        setup.manager.worktree_logs_command("one").line(),
        "docker compose logs --follow --tail 200"
    );
    assert_eq!(
        setup.manager.process_start_script("one", "n8n"),
        Some(format!("source \"{}\" && pnpm dev:be", dir.join("env.sh").display()))
    );
}

#[test]
fn a_stopped_colima_starts_when_compose_up_fails_and_compose_up_runs_again() {
    let setup = setup();
    add_worktree(&setup, "one", 0, |_| {});
    setup.system.fail("docker compose up");
    setup.system.fail("docker info");
    setup.system.fail("colima status");

    let result = setup.manager.worktree_up("one");

    assert!(result.is_err(), "the fake fails the second compose up too");
    assert_eq!(
        setup.system.commands(),
        [
            "docker compose up -d",
            "docker info",
            "colima status",
            "colima start",
            "docker compose up -d",
        ]
    );
}

#[test]
fn a_compose_failure_with_docker_up_does_not_touch_colima() {
    let setup = setup();
    add_worktree(&setup, "one", 0, |_| {});
    setup.system.fail("docker compose up");

    let error = setup.manager.worktree_up("one").expect_err("compose up fails");

    assert!(format!("{error:#}").contains("docker compose up -d failed"));
    assert_eq!(setup.system.commands(), ["docker compose up -d", "docker info"]);
}

#[test]
fn a_running_colima_is_not_started_again() {
    let setup = setup();
    setup.system.fail("docker info");

    assert!(!setup.manager.start_docker().expect("start docker"));
    assert_eq!(setup.system.commands(), ["docker info", "colima status"]);
}

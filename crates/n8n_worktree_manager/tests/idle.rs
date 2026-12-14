use n8n_worktree_manager::Manager;
use n8n_worktree_manager::model::{Meta, Setup};
use n8n_worktree_manager::settings::{Secrets, Settings};
use n8n_worktree_manager::store::Store;
use n8n_worktree_manager::system::{FakeSystem, Output};
use pretty_assertions::assert_eq;
use std::collections::HashMap;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

struct Fixture {
    _home: tempfile::TempDir,
    wt_home: PathBuf,
    claude_dir: PathBuf,
    claude_projects: PathBuf,
    system: Arc<FakeSystem>,
    manager: Manager,
}

fn fixture() -> Fixture {
    let home = tempfile::tempdir().expect("temp dir");
    let wt_home = home.path().join("wt");
    let claude_dir = home.path().join("claude");
    let claude_projects = claude_dir.join("projects");
    std::fs::create_dir_all(&claude_projects).expect("claude projects dir");
    std::fs::create_dir_all(claude_dir.join("sessions")).expect("claude sessions dir");
    let settings = Settings::new(wt_home.clone(), Secrets::default());
    let system = Arc::new(FakeSystem::default());
    let manager = Manager::new(settings, system.clone());
    Fixture {
        _home: home,
        wt_home,
        claude_dir,
        claude_projects,
        system,
        manager,
    }
}

fn add_worktree(fixture: &Fixture, name: &str, slot: u16, change: impl FnOnce(&mut Meta)) -> Meta {
    let mut meta = Meta::new(name, slot, name, "master", "/source");
    meta.created_at = "2026-01-01T10:00:00Z".to_string();
    change(&mut meta);
    std::fs::create_dir_all(fixture.wt_home.join("n8n").join(name)).expect("worktree dir");
    Store::new(fixture.wt_home.clone())
        .write(&meta)
        .expect("write meta");
    meta
}

fn checkout(fixture: &Fixture, name: &str) -> PathBuf {
    fixture.wt_home.join("n8n").join(name).join("n8n")
}

/// A transcript of a Claude session in `cwd`, last written at `modified`.
fn transcript(fixture: &Fixture, cwd: &Path, modified: SystemTime) {
    session_transcript(fixture, cwd, "session", modified);
}

fn session_transcript(fixture: &Fixture, cwd: &Path, session: &str, modified: SystemTime) {
    let folder = fixture
        .claude_projects
        .join(n8n_worktree_manager::idle::claude_project_dir_name(cwd));
    std::fs::create_dir_all(&folder).expect("project folder");
    let file = File::create(folder.join(format!("{session}.jsonl"))).expect("transcript");
    file.set_modified(modified).expect("set mtime");
}

fn now() -> SystemTime {
    SystemTime::now()
}

fn minutes_ago(minutes: u64) -> SystemTime {
    now() - Duration::from_secs(minutes * 60)
}

fn names(fixture: &Fixture, focus: &HashMap<String, SystemTime>) -> Vec<String> {
    fixture
        .manager
        .idle_worktrees(now(), focus, &fixture.claude_dir)
        .expect("idle worktrees")
        .into_iter()
        .map(|worktree| worktree.name)
        .collect()
}

#[test]
fn a_recent_transcript_or_a_recent_focus_keeps_a_worktree_active() {
    let fixture = fixture();
    add_worktree(&fixture, "busy", 0, |_| {});
    add_worktree(&fixture, "focused", 1, |_| {});
    add_worktree(&fixture, "stale", 2, |_| {});
    add_worktree(&fixture, "untouched", 3, |_| {});
    let busy = checkout(&fixture, "busy").join("packages").join("cli");
    transcript(&fixture, &busy, minutes_ago(5));
    transcript(&fixture, &checkout(&fixture, "stale"), minutes_ago(45));
    let focus = HashMap::from([("focused".to_string(), minutes_ago(10))]);

    assert_eq!(names(&fixture, &focus), ["stale", "untouched"]);
}

#[test]
fn a_tool_that_reports_use_keeps_a_worktree_active() {
    let fixture = fixture();
    add_worktree(&fixture, "video", 0, |_| {});
    let file = fixture
        .wt_home
        .join("n8n")
        .join("video")
        .join(n8n_worktree_manager::idle::IN_USE_FILE);
    let report = |modified| {
        File::create(&file)
            .expect("in-use file")
            .set_modified(modified)
            .expect("set mtime");
    };

    report(minutes_ago(10));
    assert!(names(&fixture, &HashMap::new()).is_empty());

    report(minutes_ago(45));
    assert_eq!(names(&fixture, &HashMap::new()), ["video"]);
}

#[test]
fn a_new_worktree_is_not_idle() {
    let fixture = fixture();
    add_worktree(&fixture, "new", 0, |meta| {
        meta.created_at = chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string();
    });

    assert!(names(&fixture, &HashMap::new()).is_empty());
}

#[test]
fn a_busy_claude_session_in_another_worktree_keeps_the_dev_servers_it_started() {
    let fixture = fixture();
    let meta = add_worktree(&fixture, "pr-1", 0, |_| {});
    let elsewhere = fixture.wt_home.join("n8n").join("author").join("n8n");
    session_transcript(&fixture, &elsewhere, "acceptance-test", minutes_ago(2));
    std::fs::write(
        fixture.claude_dir.join("sessions").join("130.json"),
        r#"{"pid":130,"sessionId":"acceptance-test"}"#,
    )
    .expect("session file");
    fixture.system.respond(
        "ps -axo",
        Output::ok("130 1 S claude /acceptance-test\n140 130 Ss /bin/zsh -c pnpm dev:be\n150 140 S node ./bin/n8n\n"),
    );
    fixture
        .system
        .respond("lsof", Output::ok(&format!("p150\nn*:{}\n", meta.ports.n8n)));

    assert!(names(&fixture, &HashMap::new()).is_empty());

    session_transcript(&fixture, &elsewhere, "acceptance-test", minutes_ago(40));
    assert_eq!(names(&fixture, &HashMap::new()), ["pr-1"]);
}

#[test]
fn a_worktree_that_sets_up_is_never_idle() {
    let fixture = fixture();
    add_worktree(&fixture, "new", 0, |meta| meta.setup = Some(Setup::pending(true)));

    assert!(names(&fixture, &HashMap::new()).is_empty());
}

#[test]
fn an_idle_worktree_lists_its_dev_tree_and_its_running_containers() {
    let fixture = fixture();
    let meta = add_worktree(&fixture, "one", 0, |_| {});
    add_worktree(&fixture, "two", 1, |_| {});
    let checkout_one = checkout(&fixture, "one");
    fixture.system.respond(
        "ps -axo",
        Output::ok(&format!(
            "1 0 Ss /sbin/launchd\n\
             130 1 S claude\n\
             150 130 S /bin/sh /bin/pnpm dev:be\n\
             190 150 S node ./bin/n8n\n\
             200 1 S {}/node_modules/.bin/vite dev\n",
            checkout_one.display()
        )),
    );
    fixture.system.respond(
        "lsof",
        Output::ok(&format!("p190\nn*:{}\n", meta.ports.n8n)),
    );
    fixture
        .system
        .respond("docker ps", Output::ok("n8n-wt-one\nn8n-wt-one\nother\n"));

    let idle = fixture
        .manager
        .idle_worktrees(now(), &HashMap::new(), &fixture.claude_dir)
        .expect("idle worktrees");

    let found: Vec<_> = idle
        .iter()
        .map(|worktree| (worktree.name.as_str(), worktree.processes.clone(), worktree.containers))
        .collect();
    assert_eq!(found, [("one", vec![150, 190, 200], true), ("two", vec![], false)]);
    assert!(!idle[1].runs_something());
}

#[test]
fn the_stop_terms_then_kills_survivors_then_stops_the_containers() {
    let fixture = fixture();
    add_worktree(&fixture, "one", 0, |_| {});
    let worktree = n8n_worktree_manager::idle::IdleWorktree {
        name: "one".to_string(),
        checkout: checkout(&fixture, "one"),
        last_activity: None,
        processes: vec![150, 190],
        containers: true,
    };
    fixture.system.respond("ps -o pid=", Output::ok("  190\n"));

    fixture.manager.stop_idle(&worktree).expect("stop");

    let commands = fixture.system.commands();
    assert_eq!(commands[0], "kill -TERM 150 190");
    assert_eq!(commands[1], "ps -o pid= -p 150,190");
    assert_eq!(commands[2], "kill -KILL 190");
    assert!(commands[3].ends_with("compose stop"), "{commands:?}");
}

#[test]
fn the_stop_uses_docker_compose_standalone_when_the_plugin_is_missing() {
    let fixture = fixture();
    add_worktree(&fixture, "one", 0, |_| {});
    let mut settings = Settings::new(fixture.wt_home.clone(), Secrets::default());
    settings.compose_command = Vec::new();
    let system = Arc::new(FakeSystem::default());
    system.respond(
        "docker compose version",
        Output::failed("docker: unknown command: docker compose"),
    );
    let manager = Manager::new(settings, system.clone());
    let worktree = n8n_worktree_manager::idle::IdleWorktree {
        name: "one".to_string(),
        checkout: checkout(&fixture, "one"),
        last_activity: None,
        processes: Vec::new(),
        containers: true,
    };

    manager.stop_idle(&worktree).expect("first stop");
    manager.stop_idle(&worktree).expect("second stop");

    assert_eq!(
        system.commands(),
        [
            "docker compose version",
            "docker-compose version",
            "docker-compose stop",
            "docker-compose stop",
        ]
    );
}

#[test]
fn a_compose_check_before_the_login_shell_path_runs_again_at_the_next_use() {
    let fixture = fixture();
    let mut settings = Settings::new(fixture.wt_home, Secrets::default());
    settings.compose_command = Vec::new();
    let system = Arc::new(FakeSystem::default());
    system.fail("docker compose version");
    system.fail("docker-compose version");
    let manager = Manager::new(settings, system.clone());

    assert_eq!(manager.compose_command(), ["docker", "compose"]);

    system.clear_rules();
    system.fail("docker compose version");
    assert_eq!(manager.compose_command(), ["docker-compose"]);
    assert_eq!(manager.compose_command(), ["docker-compose"]);
    assert_eq!(system.commands().len(), 4);
}

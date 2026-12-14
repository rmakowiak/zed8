//! The auto-stop of idle worktrees. A worktree is idle when no Claude Code
//! transcript in it changed and no Zed window showed it for `IDLE_AFTER`.
//! A tool that uses a worktree with no Claude Code session and no Zed window
//! writes the file `in-use` in the worktree folder, and writes it again while
//! the use goes on.
//! Then its dev servers stop and its containers stop. The data of the
//! containers stays, so `pnpm dev:be` and `compose up` bring it back.

use anyhow::Result;
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use crate::model::SetupStatus;
use crate::render::compose_project;
use crate::system::Command;
use crate::{CHECKOUT, Manager};

pub const IDLE_AFTER: Duration = Duration::from_secs(30 * 60);

/// The file in the worktree folder, next to the checkout, that another tool
/// writes to report use. Montage does this for the n8n of a video.
pub const IN_USE_FILE: &str = "in-use";

/// The last time that another tool reported use of the worktree in `dir`.
pub fn last_reported_use(dir: &Path) -> Option<SystemTime> {
    dir.join(IN_USE_FILE).metadata().ok()?.modified().ok()
}

/// After SIGTERM, the dev servers get this long before SIGKILL.
const TERM_GRACE: Duration = Duration::from_secs(5);

/// One line of `ps -axo pid=,ppid=,stat=,command=`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProcessRow {
    pub pid: u32,
    pub ppid: u32,
    pub stat: String,
    pub command: String,
}

pub fn parse_processes(text: &str) -> Vec<ProcessRow> {
    text.lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            let pid = fields.next()?.parse().ok()?;
            let ppid = fields.next()?.parse().ok()?;
            let stat = fields.next()?.to_string();
            let command = fields.collect::<Vec<_>>().join(" ");
            Some(ProcessRow {
                pid,
                ppid,
                stat,
                command,
            })
        })
        .collect()
}

/// A process that the stop never ends, and above which it never climbs:
/// Claude Code, Zed, a login shell, or a session leader such as the shell of
/// a terminal. Ending one of them would close a terminal or a session.
fn is_boundary(row: &ProcessRow) -> bool {
    row.pid <= 1
        || row.stat.contains('s')
        || row.command.starts_with('-')
        || matches!(program_name(row), "claude" | "zed" | "login" | "launchd")
}

fn program_name(row: &ProcessRow) -> &str {
    let program = row.command.split_whitespace().next().unwrap_or_default();
    Path::new(program)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default()
}

/// The Claude Code processes above `pids`: the sessions that started the
/// dev servers. An acceptance test runs in the worktree of the PR author or of
/// the review, and starts the servers of another worktree.
pub fn claude_owners(rows: &[ProcessRow], pids: &[u32]) -> Vec<u32> {
    let by_pid: HashMap<u32, &ProcessRow> = rows.iter().map(|row| (row.pid, row)).collect();
    let mut owners = HashSet::new();
    for pid in pids {
        let mut current = by_pid.get(pid).copied();
        while let Some(row) = current {
            if program_name(row) == "claude" {
                owners.insert(row.pid);
                break;
            }
            current = by_pid.get(&row.ppid).copied().filter(|parent| parent.pid != row.pid);
        }
    }
    let mut owners: Vec<u32> = owners.into_iter().collect();
    owners.sort_unstable();
    owners
}

/// The last change of the transcript of the Claude Code process `pid`.
/// Claude Code writes `sessions/<pid>.json` with the session ID of each
/// process, and the transcript is `projects/<folder>/<session>.jsonl`.
pub fn claude_process_activity(claude_dir: &Path, pid: u32) -> Option<SystemTime> {
    #[derive(serde::Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct ClaudeProcess {
        session_id: String,
    }
    let file = claude_dir.join("sessions").join(format!("{pid}.json"));
    let process: ClaudeProcess = serde_json::from_slice(&std::fs::read(file).ok()?).ok()?;
    let transcript = format!("{}.jsonl", process.session_id);
    std::fs::read_dir(claude_dir.join("projects"))
        .ok()?
        .flatten()
        .find_map(|project| project.path().join(&transcript).metadata().ok()?.modified().ok())
}

/// The processes that run the dev servers of a worktree: the whole tree of
/// each process that listens on one of its ports, from the top process that
/// is not a boundary. `pnpm dev:be` runs n8n under nodemon and `tsc --watch`
/// under turbo, so a stop of the listener alone would restart it and leave
/// the compiler. Orphans whose command line is in the checkout also count,
/// for example a `tsc --watch` whose Claude session ended.
pub fn processes_to_stop(rows: &[ProcessRow], listeners: &[u32], checkout: &Path) -> Vec<u32> {
    let by_pid: HashMap<u32, &ProcessRow> = rows.iter().map(|row| (row.pid, row)).collect();
    let mut children: HashMap<u32, Vec<u32>> = HashMap::new();
    for row in rows {
        children.entry(row.ppid).or_default().push(row.pid);
    }

    let mut roots = Vec::new();
    for pid in listeners {
        let Some(mut current) = by_pid.get(pid).copied() else {
            continue;
        };
        if is_boundary(current) {
            continue;
        }
        while let Some(parent) = by_pid.get(&current.ppid).copied() {
            if is_boundary(parent) {
                break;
            }
            current = parent;
        }
        roots.push(current.pid);
    }
    let checkout_prefix = format!("{}/", checkout.display());
    roots.extend(
        rows.iter()
            .filter(|row| row.ppid == 1 && !is_boundary(row))
            .filter(|row| row.command.contains(&checkout_prefix))
            .map(|row| row.pid),
    );

    let mut found = HashSet::new();
    let mut queue = roots;
    while let Some(pid) = queue.pop() {
        let Some(row) = by_pid.get(&pid) else {
            continue;
        };
        if is_boundary(row) || !found.insert(pid) {
            continue;
        }
        if let Some(kids) = children.get(&pid) {
            queue.extend(kids);
        }
    }
    let mut pids: Vec<u32> = found.into_iter().collect();
    pids.sort_unstable();
    pids
}

/// The folder name that Claude Code gives the transcripts of a working
/// directory: every character that is not a letter or a digit becomes `-`.
pub fn claude_project_dir_name(path: &Path) -> String {
    path.to_string_lossy()
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() {
                character
            } else {
                '-'
            }
        })
        .collect()
}

/// The last change of a Claude Code transcript whose working directory is
/// the checkout or a folder in it.
pub fn last_claude_activity(claude_projects: &Path, checkout: &Path) -> Option<SystemTime> {
    let name = claude_project_dir_name(checkout);
    let nested = format!("{name}-");
    std::fs::read_dir(claude_projects)
        .ok()?
        .flatten()
        .filter(|project| {
            let folder = project.file_name();
            let folder = folder.to_string_lossy();
            folder == name || folder.starts_with(&nested)
        })
        .filter_map(|project| std::fs::read_dir(project.path()).ok())
        .flat_map(|transcripts| transcripts.flatten())
        .filter(|transcript| transcript.path().extension().is_some_and(|ext| ext == "jsonl"))
        .filter_map(|transcript| transcript.metadata().ok()?.modified().ok())
        .max()
}

/// No activity at all counts as idle.
pub fn is_idle(now: SystemTime, last_activity: Option<SystemTime>, idle_after: Duration) -> bool {
    match last_activity {
        None => true,
        Some(last) => now
            .duration_since(last)
            .is_ok_and(|elapsed| elapsed >= idle_after),
    }
}

/// An idle worktree and what still runs in it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct IdleWorktree {
    pub name: String,
    pub checkout: PathBuf,
    pub last_activity: Option<SystemTime>,
    /// The dev server processes, with their whole trees.
    pub processes: Vec<u32>,
    /// Some container of the worktree runs.
    pub containers: bool,
}

impl IdleWorktree {
    pub fn runs_something(&self) -> bool {
        !self.processes.is_empty() || self.containers
    }
}

impl Manager {
    /// The worktrees with no activity for `IDLE_AFTER`. Activity is a change
    /// of a Claude Code transcript in the checkout, a change of the
    /// transcript of the Claude session that started its dev servers, the
    /// last time a Zed window showed it (`focus`, by name), and its
    /// creation. A worktree that sets up never counts as idle.
    pub fn idle_worktrees(
        &self,
        now: SystemTime,
        focus: &HashMap<String, SystemTime>,
        claude_dir: &Path,
    ) -> Result<Vec<IdleWorktree>> {
        let claude_projects = claude_dir.join("projects");
        let idle: Vec<_> = self
            .list()?
            .into_iter()
            .filter(|meta| {
                meta.setup
                    .as_ref()
                    .is_none_or(|setup| setup.status == SetupStatus::Done)
            })
            .filter_map(|meta| {
                let checkout = self.worktree_dir(&meta.name).join(CHECKOUT);
                let created = chrono::DateTime::parse_from_rfc3339(&meta.created_at)
                    .ok()
                    .map(SystemTime::from);
                let last_activity = [
                    last_claude_activity(&claude_projects, &checkout),
                    last_reported_use(&self.worktree_dir(&meta.name)),
                    focus.get(&meta.name).copied(),
                    created,
                ]
                .into_iter()
                .flatten()
                .max();
                is_idle(now, last_activity, IDLE_AFTER).then_some((meta, checkout, last_activity))
            })
            .collect();
        if idle.is_empty() {
            return Ok(Vec::new());
        }

        let processes = self
            .system
            .run(&Command::new("ps").args(["-axo", "pid=,ppid=,stat=,command="]))?;
        let rows = parse_processes(&processes.stdout);
        let listeners = self
            .system
            .run(&Command::new("lsof").args(["-nP", "-iTCP", "-sTCP:LISTEN", "-Fpn"]))
            .map(|output| crate::health::parse_listeners(&output.stdout))
            .unwrap_or_default();
        let projects = self.system.run(&Command::new("docker").args([
            "ps",
            "--filter",
            "status=running",
            "--format",
            "{{.Label \"com.docker.compose.project\"}}",
        ]));
        let running_projects: HashSet<String> = match projects {
            Ok(output) if output.success => {
                output.stdout.lines().map(|line| line.trim().to_string()).collect()
            }
            _ => HashSet::new(),
        };

        Ok(idle
            .into_iter()
            .filter_map(|(meta, checkout, last_activity)| {
                let ports = [meta.ports.n8n, meta.ports.editor];
                let listening: Vec<u32> = ports
                    .iter()
                    .filter_map(|port| listeners.get(port).copied())
                    .collect();
                let processes = processes_to_stop(&rows, &listening, &checkout);
                let last_activity = claude_owners(&rows, &processes)
                    .into_iter()
                    .filter_map(|pid| claude_process_activity(claude_dir, pid))
                    .chain(last_activity)
                    .max();
                is_idle(now, last_activity, IDLE_AFTER).then(|| IdleWorktree {
                    processes,
                    containers: running_projects.contains(&compose_project(&meta.name)),
                    name: meta.name,
                    checkout,
                    last_activity,
                })
            })
            .collect())
    }

    /// Ends the dev servers of an idle worktree, SIGTERM first and SIGKILL
    /// after `TERM_GRACE`, then stops its containers.
    pub fn stop_idle(&self, worktree: &IdleWorktree) -> Result<()> {
        if !worktree.processes.is_empty() {
            let pids: Vec<String> = worktree.processes.iter().map(u32::to_string).collect();
            // A process can exit on its own before the kill, so a failed kill
            // is no error. The check below finds what still runs.
            self.system
                .run(&Command::new("kill").arg("-TERM").args(pids.iter().cloned()))?;
            self.system.sleep(TERM_GRACE);
            let alive = self
                .system
                .run(&Command::new("ps").args(["-o", "pid=", "-p", &pids.join(",")]))?;
            let survivors: Vec<String> = alive
                .stdout
                .split_whitespace()
                .filter(|pid| pids.iter().any(|stopped| stopped == pid))
                .map(str::to_string)
                .collect();
            if !survivors.is_empty() {
                self.system
                    .run(&Command::new("kill").arg("-KILL").args(survivors))?;
            }
        }
        if worktree.containers {
            self.worktree_stop(&worktree.name)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    fn row(pid: u32, ppid: u32, stat: &str, command: &str) -> ProcessRow {
        ProcessRow {
            pid,
            ppid,
            stat: stat.to_string(),
            command: command.to_string(),
        }
    }

    const CHECKOUT_PATH: &str = "/wt/n8n/context-554/n8n";

    /// The tree of `pnpm dev:be` that Claude Code starts with its Bash tool.
    fn dev_tree() -> Vec<ProcessRow> {
        vec![
            row(1, 0, "Ss", "/sbin/launchd"),
            row(100, 1, "S", "/Applications/Zed8.app/Contents/MacOS/zed"),
            row(110, 100, "Ss", "/usr/bin/login -flp me /bin/zsh"),
            row(120, 110, "S", "-zsh"),
            row(130, 120, "S+", "claude /acceptance-test --state x.json"),
            row(140, 130, "S", "/bin/zsh -c source snapshot.sh && pnpm dev:be"),
            row(150, 140, "S", "/bin/sh /bin/pnpm dev:be"),
            row(160, 150, "S", "node /wt/n8n/context-554/n8n/node_modules/.bin/turbo run dev"),
            row(170, 160, "S", "/wt/n8n/context-554/n8n/node_modules/@typescript/lib/tsc -p tsconfig.build.json --watch"),
            row(180, 160, "S", "node /wt/n8n/context-554/n8n/node_modules/nodemon/bin/nodemon.js"),
            row(190, 180, "S", "node ./bin/n8n"),
        ]
    }

    #[test]
    fn ps_lines_keep_the_whole_command() {
        let rows = parse_processes("  140   130 S    /bin/zsh -c pnpm dev:be\nbad line\n");

        assert_eq!(rows, vec![row(140, 130, "S", "/bin/zsh -c pnpm dev:be")]);
    }

    #[test]
    fn the_stop_takes_the_whole_dev_tree_up_to_claude() {
        let pids = processes_to_stop(&dev_tree(), &[190], Path::new(CHECKOUT_PATH));

        assert_eq!(pids, vec![140, 150, 160, 170, 180, 190]);
    }

    #[test]
    fn the_stop_never_climbs_into_a_terminal_shell() {
        let rows = vec![
            row(100, 1, "S", "/Applications/Zed8.app/Contents/MacOS/zed"),
            row(120, 100, "Ss", "/bin/zsh"),
            row(150, 120, "S+", "/bin/sh /bin/pnpm dev:fe:editor"),
            row(160, 150, "S+", "node vite.js dev"),
        ];

        assert_eq!(processes_to_stop(&rows, &[160], Path::new(CHECKOUT_PATH)), vec![150, 160]);
    }

    #[test]
    fn an_orphan_in_the_checkout_stops_and_one_in_another_worktree_does_not() {
        let mut rows = dev_tree();
        rows.push(row(300, 1, "S", "/wt/n8n/context-554/n8n/node_modules/@typescript/lib/tsc --watch"));
        rows.push(row(301, 1, "S", "/wt/n8n/context-5540/n8n/node_modules/@typescript/lib/tsc --watch"));
        rows.push(row(302, 100, "S", "node /wt/n8n/context-554/n8n/node_modules/typescript/lib/tsserver.js"));

        assert_eq!(processes_to_stop(&rows, &[], Path::new(CHECKOUT_PATH)), vec![300]);
    }

    #[test]
    fn a_listener_that_is_a_boundary_is_left_alone() {
        let rows = vec![row(100, 1, "S", "/Applications/Zed8.app/Contents/MacOS/zed")];

        assert!(processes_to_stop(&rows, &[100], Path::new(CHECKOUT_PATH)).is_empty());
    }

    #[test]
    fn the_owner_of_a_dev_tree_is_the_claude_process_above_it() {
        assert_eq!(claude_owners(&dev_tree(), &[150, 190]), vec![130]);
        assert!(claude_owners(&dev_tree(), &[100]).is_empty());
    }

    #[test]
    fn the_claude_folder_name_replaces_every_symbol() {
        assert_eq!(
            claude_project_dir_name(Path::new("/Users/me/n8n-worktrees/n8n/context-554/n8n")),
            "-Users-me-n8n-worktrees-n8n-context-554-n8n"
        );
        assert_eq!(claude_project_dir_name(Path::new("/Users/me/.claude")), "-Users-me--claude");
    }

    #[test]
    fn idle_needs_the_full_time_without_activity() {
        let now = SystemTime::UNIX_EPOCH + Duration::from_secs(10_000);
        let ago = |seconds| Some(now - Duration::from_secs(seconds));

        assert!(is_idle(now, None, IDLE_AFTER));
        assert!(is_idle(now, ago(30 * 60), IDLE_AFTER));
        assert!(!is_idle(now, ago(29 * 60), IDLE_AFTER));
    }
}

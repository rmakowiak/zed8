//! What the Review panel shows, loaded off the main thread: the branch, the
//! PR, the review sessions, the spec reviews, the guide and its file stats.

use crate::{
    actions::{self, ActionProgress, ActionStore, ReviewAction},
    manual_test_view::{self, ManualTestResults},
    review_round::{self, Round, RoundState},
    review_send,
    tools::{self, PrTools},
    guide::{self, LoadedGuide},
    session::{self, Session},
    start::PullRequest,
};
use util::ResultExt as _;
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    path::PathBuf,
    time::{Duration, Instant},
};

/// `gh` calls GitHub, so the PR is looked up less often than local state.
const PR_REFRESH_INTERVAL: Duration = Duration::from_secs(60);

#[derive(Clone, Default, PartialEq)]
pub struct PanelState {
    pub roots: Vec<PathBuf>,
    pub branch: Option<String>,
    /// Live review sessions of the worktree, newest first.
    pub sessions: Vec<Session>,
    pub guide: Option<LoadedGuide>,
    /// Git status and line counts of the guide's files, by path.
    pub file_stats: HashMap<String, FileStat>,
    /// Live spec reviews (annotate sessions on markdown), oldest first.
    pub specs: Vec<Session>,
    /// The local HEAD commit.
    pub head: Option<String>,
    /// The GitHub PR of the branch, from `gh`. See `PR_REFRESH_INTERVAL`.
    pub pr: Option<PullRequest>,
    pub pr_checked_at: Option<Instant>,
    /// When `gh` last read the PR, to tell an old review request from a new one.
    pub pr_fetched_at: Option<chrono::DateTime<chrono::Utc>>,
    /// The threads and hidden actions of the worktree.
    pub actions: ActionStore,
    /// The progress that each started action reports.
    pub progress: BTreeMap<ReviewAction, ActionProgress>,
    /// The `results.json` of the acceptance test of this branch, and its path.
    pub manual_results: Option<(PathBuf, ManualTestResults)>,
    /// The labels and the preview of the PR. Refreshed with the PR.
    pub tools: Option<PrTools>,
    /// The Linear issue key of the worktree, such as CONTEXT-429.
    pub linear_issue: Option<String>,
    /// Without a PR: the commits ahead of the base and whether the branch
    /// has an upstream.
    pub branch_ahead: Option<(u32, bool)>,
    /// The review folder of the PR, with the rounds of the review draft.
    pub review_dir: Option<PathBuf>,
    /// Every round of the PR, oldest first.
    pub rounds: Vec<Round>,
    /// Your GitHub login.
    pub me: String,
    /// For the newest sent round: commits on the PR since its commit, and
    /// whether that commit is still in the PR. Refreshed with the PR.
    pub since_sent: Option<(String, u32, bool)>,
    /// What a finished agent review saved in the review folder.
    pub agent_saved: Option<SavedAgentReview>,
    /// The sidebar row of each review that started or left a result.
    pub review_rows: BTreeMap<ReviewAction, thread_board::ReviewRow>,
    /// The acceptance test cases that each file failed, by path, from the
    /// acceptance test's findings in the review folder.
    pub acceptance_findings: BTreeMap<String, BTreeSet<String>>,
    /// The same findings with their lines, for the cards of the chapter diff.
    pub acceptance_finding_lines: Vec<crate::findings::AcceptanceFinding>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SavedAgentReview {
    pub summary: Option<String>,
    pub findings: Vec<crate::findings::ExternalAnnotation>,
    /// None when the review folder has no `findings-below-floor.json`.
    pub below_floor: Option<Vec<crate::findings::ExternalAnnotation>>,
    pub blast_radius: Option<crate::findings::BlastRadius>,
    /// The requirements in a few words, such as "10 met · 4 partial".
    pub requirements: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FileStat {
    /// The `git diff --name-status` letter: A, M, D or R.
    pub status: char,
    pub added: u32,
    pub removed: u32,
}

/// Tells the browser hook (`zed8/plannotator-browser`) which worktrees this
/// window has open, so Plannotator sessions there stay in Zed.
pub fn announce_roots(window_key: &str, roots: &[PathBuf]) {
    let dir = crate::paths::windows_dir();
    let body = serde_json::json!({ "pid": std::process::id(), "roots": roots });
    let result = std::fs::create_dir_all(&dir)
        .and_then(|()| std::fs::write(dir.join(format!("{window_key}.json")), body.to_string()));
    if let Err(error) = result {
        log::warn!("plannotator: cannot announce worktrees: {error}");
    }
}

#[allow(clippy::disallowed_methods, reason = "synchronous Zed8 review helper, called from background work")]
pub fn load_state(github: &dyn crate::github::GitHub, roots: Vec<PathBuf>, previous: PanelState) -> PanelState {
    let root = roots.first().cloned();
    let git = |args: &[&str]| -> Option<String> {
        let output = std::process::Command::new("git")
            .arg("-C")
            .arg(root.as_ref()?)
            .args(args)
            .output()
            .ok()?;
        output
            .status
            .success()
            .then(|| String::from_utf8_lossy(&output.stdout).trim().to_string())
    };
    let branch = git(&["rev-parse", "--abbrev-ref", "HEAD"]);
    let head = git(&["rev-parse", "HEAD"]);
    let mut sessions = session::find_review_sessions(&crate::paths::sessions_dir(), &roots);
    let mut specs = session::find_spec_sessions(&crate::paths::sessions_dir());
    session::add_ancestors(&mut sessions);
    session::add_ancestors(&mut specs);
    specs.retain(|spec| session::spec_belongs_to(spec, &roots));
    let guide = guide::find_guide(&crate::paths::guides_dir(), branch.as_deref(), head.as_deref());
    let pr_is_fresh = branch.is_some()
        && branch == previous.branch
        && head == previous.head
        && previous
            .pr_checked_at
            .is_some_and(|checked| checked.elapsed() < PR_REFRESH_INTERVAL);
    let pr_fetched_at = if pr_is_fresh { previous.pr_fetched_at } else { Some(chrono::Utc::now()) };
    let (pr, pr_checked_at, tools) = if pr_is_fresh {
        (previous.pr, previous.pr_checked_at, previous.tools)
    } else {
        let pr = root.as_deref().and_then(|root| github.pull_request(root));
        let tools = match (root.as_deref(), pr.as_ref()) {
            (Some(root), Some(pr)) => github.pr_tools(root, pr.number)
                .map_err(|error| log::warn!("plannotator: no PR labels: {error:#}"))
                .ok(),
            _ => None,
        };
        (pr, Some(Instant::now()), tools)
    };
    let mut file_stats = HashMap::default();
    // The guide and the Findings tab show these counts.
    let base = guide
        .as_ref()
        .and_then(|guide| guide.envelope.review.as_ref()?.base.clone())
        .or_else(|| pr.as_ref().map(|pr| format!("origin/{}", pr.base_ref_name)).filter(|base| base != "origin/"))
        .unwrap_or_else(|| "origin/master".to_string());
    if (guide.is_some() || pr.is_some())
        && let Some(merge_base) = git(&["merge-base", "HEAD", &base])
    {
        for line in git(&["diff", "--name-status", &merge_base]).unwrap_or_default().lines() {
            let mut parts = line.split('\t');
            let (Some(status), Some(path)) = (parts.next(), parts.next_back()) else {
                continue;
            };
            file_stats.entry(path.to_string()).or_insert(FileStat::default()).status =
                status.chars().next().unwrap_or('M');
        }
        for line in git(&["diff", "--numstat", &merge_base]).unwrap_or_default().lines() {
            let mut parts = line.split('\t');
            let (Some(added), Some(removed), Some(path)) = (parts.next(), parts.next(), parts.next_back())
            else {
                continue;
            };
            let stat = file_stats.entry(path.to_string()).or_insert(FileStat::default());
            stat.added = added.parse().unwrap_or(0);
            stat.removed = removed.parse().unwrap_or(0);
        }
    }
    let linear_issue = tools::linear_issue(
        root.as_deref(),
        branch.as_deref(),
        pr.as_ref().map(|pr| pr.title.as_str()),
        pr.as_ref().map(|pr| pr.body.as_str()),
    );
    let branch_ahead = pr.is_none().then(|| {
        let ahead = git(&["rev-list", "--count", "origin/master..HEAD"])
            .and_then(|count| count.parse().ok())
            .unwrap_or(0);
        let pushed = git(&["rev-parse", "--abbrev-ref", "@{u}"]).is_some();
        (ahead, pushed)
    });
    let (actions, progress) = match root.as_deref() {
        Some(root) => {
            let dir = crate::paths::actions_dir();
            (actions::load_store(&dir, root), actions::load_progress(&dir, root))
        }
        None => Default::default(),
    };
    let manual_results = actions::review_target(pr.as_ref().map(|pr| pr.number), branch.as_deref())
        .map(|target| crate::paths::acceptance_results(&target))
        .and_then(|path| Some((path.clone(), manual_test_view::load_results(&path)?)));
    let me = root.as_deref().filter(|_| pr.is_some()).map(|root| github.login(root)).unwrap_or_default();
    let review_dir = pr.as_ref().map(|pr| review_send::review_dir(pr.number));
    let mut rounds = review_dir.as_deref().map(review_send::load_rounds).unwrap_or_default();
    if let (Some(dir), Some(pr), Some((results_path, results))) = (&review_dir, &pr, &manual_results) {
        sync_manual_items(dir, pr, &mut rounds, results_path, results);
    }
    // Pending and unknown rounds follow GitHub: you may submit or delete a
    // pending review in the browser.
    if !pr_is_fresh && let (Some(root), Some(dir)) = (root.as_deref(), &review_dir) {
        for round in rounds.iter_mut().filter(|round| matches!(round.state, RoundState::Pending | RoundState::Unknown)) {
            let reconciled = review_send::reconcile(github, root, round.clone());
            if &reconciled != round {
                review_send::save_round(dir, &reconciled).log_err();
                *round = reconciled;
            }
        }
    }
    let last_sent = rounds.iter().rev().find(|round| round.state == RoundState::Sent);
    let since_sent = match (last_sent, &pr, root.as_deref()) {
        (Some(round), Some(pr), Some(root)) => {
            let cached = previous
                .since_sent
                .filter(|(sha, _, _)| pr_is_fresh && *sha == round.sha);
            cached.or_else(|| {
                let (count, in_history) = github.compare(root, &round.sha, &pr.head_ref_oid)
                    .map_err(|error| log::warn!("plannotator: cannot compare commits: {error:#}"))
                    .ok()?;
                Some((round.sha.clone(), count, in_history))
            })
        }
        _ => None,
    };
    let agent_dir = match (&pr, root.as_deref()) {
        (Some(pr), Some(root)) => crate::findings::agent_review_dir(&crate::paths::reviews_dir(), pr.number, root),
        _ => None,
    };
    let agent_saved = agent_dir.as_deref().and_then(|dir| {
        let findings = std::fs::read_to_string(dir.join("findings-merged.json"))
            .ok()
            .and_then(|json| {
                crate::findings::saved_findings(&json)
                    .map_err(|error| log::warn!("plannotator: cannot read findings-merged.json: {error:#}"))
                    .ok()
            })
            .unwrap_or_default();
        let review_md = std::fs::read_to_string(dir.join("review.md")).ok();
        let summary = review_md.as_deref().and_then(crate::findings::saved_summary);
        let below_floor = std::fs::read_to_string(dir.join("findings-below-floor.json"))
            .ok()
            .and_then(|json| {
                crate::findings::saved_findings(&json)
                    .map_err(|error| log::warn!("plannotator: cannot read findings-below-floor.json: {error:#}"))
                    .ok()
            });
        let blast_radius = review_md
            .as_deref()
            .and_then(crate::findings::saved_blast_radius)
            .or_else(|| {
                let json = std::fs::read_to_string(dir.join("findings").join("blast-radius-level.json")).ok()?;
                crate::findings::blast_radius_from_level_json(&json)
                    .map_err(|error| log::warn!("plannotator: cannot read blast-radius-level.json: {error:#}"))
                    .ok()
            });
        let requirements = review_md.as_deref().and_then(crate::findings::saved_requirements);
        (!findings.is_empty() || summary.is_some()).then_some(SavedAgentReview {
            summary,
            findings,
            below_floor,
            blast_radius,
            requirements,
        })
    });
    if let (Some(dir), Some(saved), Some(round)) =
        (&review_dir, &agent_saved, rounds.last_mut().filter(|round| round.is_open()))
    {
        let items: Vec<review_round::Item> =
            saved.findings.iter().chain(saved.below_floor.iter().flatten()).map(crate::findings::draft_item).collect();
        let before = round.clone();
        review_round::sync_findings(round, &items);
        if *round != before {
            review_send::save_round(dir, round).log_err();
        }
    }
    let acceptance_json = review_dir
        .as_deref()
        .and_then(|dir| std::fs::read_to_string(dir.join("findings").join("acceptance-test.json")).ok());
    let acceptance_findings = acceptance_json
        .as_deref()
        .and_then(|json| {
            crate::findings::failed_cases_by_file(json)
                .map_err(|error| log::warn!("plannotator: cannot read findings/acceptance-test.json: {error:#}"))
                .ok()
        })
        .unwrap_or_default();
    let acceptance_finding_lines = acceptance_json
        .as_deref()
        .and_then(|json| crate::findings::acceptance_findings(json).log_err())
        .unwrap_or_default();
    let review_rows = ReviewAction::ALL
        .into_iter()
        .filter_map(|action| {
            let action_progress = progress.get(&action);
            let waits = action_progress.is_some_and(|progress| progress.waits(None));
            let row = match action {
                ReviewAction::AgentReview => {
                    crate::review_state::agent_review_row(agent_dir.as_deref(), action_progress, waits)
                }
                ReviewAction::ManualTest => crate::review_state::acceptance_test_row(
                    manual_results.as_ref().map(|(_, results)| results),
                    action_progress,
                    waits,
                ),
                ReviewAction::GuidedReview => {
                    crate::review_state::guided_review_row(guide.as_ref(), action_progress, waits)
                }
                ReviewAction::Fix => None,
            };
            // A thread that started and has not written its progress yet.
            let row = row.or_else(|| {
                actions.thread(action)?;
                crate::review_state::started_row(action)
            })?;
            Some((action, crate::review_state::with_mark(&actions, action, row)))
        })
        .collect();
    PanelState {
        acceptance_findings,
        acceptance_finding_lines,
        review_rows,
        agent_saved,
        review_dir,
        rounds,
        me,
        since_sent,
        branch_ahead,
        tools,
        linear_issue,
        manual_results,
        actions,
        progress,
        roots,
        branch,
        sessions,
        guide,
        file_stats,
        specs,
        head,
        pr,
        pr_checked_at,
        pr_fetched_at,
    }
}



/// Keeps the manual items of the open round equal to the flagged cases that
/// no sent round took yet. Such a case starts the next round when no round
/// is open.
pub(crate) fn sync_manual_items(
    dir: &std::path::Path,
    pr: &PullRequest,
    rounds: &mut Vec<Round>,
    results_path: &std::path::Path,
    results: &ManualTestResults,
) {
    let sent = review_send::sent_manual_cases(results, rounds);
    let flagged = results.cases.iter().any(|case| case.to_post() && !sent.contains(&case.id));
    let open = rounds.last().is_some_and(Round::is_open);
    if !open && !flagged {
        return;
    }
    if !open {
        if rounds.last().is_some_and(|round| round.state != RoundState::Sent) {
            // A round that is sending, failed or pending takes no new items.
            return;
        }
        let number = rounds.last().map_or(1, |round| round.number + 1);
        rounds.push(Round::new(pr.number, number, pr.head_ref_oid.clone()));
    }
    let Some(round) = rounds.last_mut() else {
        return;
    };
    let results_dir = results_path.parent().unwrap_or(dir);
    let copies = review_send::round_files(dir, round.number);
    let before = round.clone();
    let mut waiting = results.clone();
    waiting.cases.retain(|case| !sent.contains(&case.id));
    review_round::sync_manual(round, &review_send::manual_cases(&waiting, results_dir, &copies));
    if *round != before {
        review_send::save_round(dir, round).log_err();
    }
}

//! Review data for tests and the visual runner: a copy of a fixture review
//! from `zed8/review-cycle/fixtures`, a git worktree with the PR's diff, a
//! fake GitHub client and fake agent threads.

use crate::{
    github::GitHub,
    panel::ReviewPanel,
    panel_state::{PanelState, load_state},
    paths::DataRootGuard,
    review_round::GitHubReview,
    start::{AgentThreads, PullRequest},
    tools::PrTools,
};
use anyhow::{Context as _, Result};
use gpui::{AppContext as _, Context, Entity, Window};
use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    process::Command,
    sync::Mutex,
};
use workspace::Workspace;

/// The fixture folder of the review cycle work: `n8n-reviews/` and
/// `plannotator-guides/`. It is not in git, so it may be missing.
pub fn fixtures_dir() -> Option<PathBuf> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../zed8/review-cycle/fixtures");
    let dir = dir.canonicalize().ok()?;
    dir.join("n8n-reviews").is_dir().then_some(dir)
}

/// Where a fixture round went out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SentTo {
    GitHub,
    Agent,
}

/// A copy of one fixture review in a temp folder, so a test may write to it.
pub struct FixtureReview {
    pub target: String,
    /// The folder for `ZED8_REVIEW_DATA`.
    pub data_root: PathBuf,
    /// A git worktree on the PR branch, with the PR's diff when the fixture has `diff.patch`.
    pub worktree: PathBuf,
    pub pull_request: PullRequest,
    _temp: tempfile::TempDir,
}

impl FixtureReview {
    /// Copies `target`, such as `pr-47233`, and its guides. Returns None when
    /// the fixtures are missing.
    pub fn load(target: &str) -> Result<Option<Self>> {
        let Some(fixtures) = fixtures_dir() else {
            return Ok(None);
        };
        Self::load_from(&fixtures, target).map(Some)
    }

    pub fn load_from(fixtures: &Path, target: &str) -> Result<Self> {
        let temp = tempfile::tempdir()?;
        let base = temp.path().canonicalize()?;
        let data_root = base.join("data");
        let source = fixtures.join("n8n-reviews").join(target);
        anyhow::ensure!(source.is_dir(), "no fixture review {}", source.display());
        copy_dir(&source, &data_root.join("n8n-reviews").join(target))?;

        let guides = data_root.join("plannotator-guides");
        std::fs::create_dir_all(&guides)?;
        let needle = format!("-{target}-");
        for entry in std::fs::read_dir(fixtures.join("plannotator-guides"))?.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let is_backup = name.ends_with(".orig.json");
            if name.contains(&needle) && !is_backup {
                let target = guides.join(&name);
                std::fs::copy(entry.path(), &target)?;
                if name.ends_with(".json") {
                    pin_guide_age(&target)?;
                }
            }
        }

        let pr_json = match std::fs::read_to_string(source.join("pr.json")) {
            Ok(json) => json,
            Err(_) => {
                let json = stand_in_pr_json(&source, target)?;
                std::fs::write(data_root.join("n8n-reviews").join(target).join("pr.json"), &json)?;
                json
            }
        };
        let pull_request: PullRequest = serde_json::from_str(&pr_json).context("parse pr.json")?;
        let pr_value: serde_json::Value = serde_json::from_str(&pr_json)?;
        let branch = pr_value["headRefName"]
            .as_str()
            .unwrap_or("review-fixture")
            .to_string();
        let patch = std::fs::read_to_string(source.join("diff.patch")).ok();
        let worktree = base.join("worktrees").join(target).join("n8n");
        make_worktree(&worktree, &branch, patch.as_deref())?;

        Ok(Self {
            target: target.to_string(),
            data_root,
            worktree,
            pull_request,
            _temp: temp,
        })
    }

    pub fn review_dir(&self) -> PathBuf {
        self.data_root.join("n8n-reviews").join(&self.target)
    }

    /// The same PR before any review: only its `pr.json` and `diff.patch`
    /// stay in the review folder, and its guides go.
    pub fn without_reviews(self) -> Result<Self> {
        let keep = ["pr.json", "diff.patch"];
        for entry in std::fs::read_dir(self.review_dir())?.flatten() {
            if keep.iter().any(|name| entry.file_name() == *name) {
                continue;
            }
            let path = entry.path();
            if path.is_dir() {
                std::fs::remove_dir_all(&path)?;
            } else {
                std::fs::remove_file(&path)?;
            }
        }
        let guides = self.data_root.join("plannotator-guides");
        std::fs::remove_dir_all(&guides)?;
        std::fs::create_dir_all(&guides)?;
        Ok(self)
    }

    /// The same PR right after Start review: its three review threads run,
    /// and none wrote anything yet.
    pub fn with_reviews_running(self) -> Result<Self> {
        let review = self.without_reviews()?;
        let threads = [
            (crate::actions::ReviewAction::AgentReview, "6f1c1f0e-0000-4000-8000-000000000001"),
            (crate::actions::ReviewAction::ManualTest, "6f1c1f0e-0000-4000-8000-000000000002"),
            (crate::actions::ReviewAction::GuidedReview, "6f1c1f0e-0000-4000-8000-000000000003"),
        ];
        for (action, thread) in threads {
            review.set_action_thread(action, thread)?;
        }
        Ok(review)
    }

    /// The worktree on `master`, which has no PR.
    pub fn on_master(self) -> Result<Self> {
        git(&self.worktree, &["checkout", "--quiet", "master"])?;
        Ok(self)
    }

    /// The same PR as if its reviews found nothing: no High or Critical
    /// finding (the Medium and Low ones stay below the floor), every
    /// acceptance case passed, and no draft yet.
    pub fn with_nothing_found(self) -> Result<Self> {
        let dir = self.review_dir();
        let merged = dir.join("findings-merged.json");
        let mut findings: Vec<serde_json::Value> = serde_json::from_slice(&std::fs::read(&merged)?)?;
        findings.retain(|finding| {
            let severity = finding["severity"].as_str().unwrap_or_default();
            crate::findings::severity_rank(severity) < 4
        });
        std::fs::write(&merged, serde_json::to_vec_pretty(&findings)?)?;

        let results_path = dir.join("acceptance-test").join("results.json");
        let mut results: serde_json::Value = serde_json::from_slice(&std::fs::read(&results_path)?)?;
        for case in results["cases"].as_array_mut().into_iter().flatten() {
            case["status"] = "pass".into();
            case["include"] = false.into();
            case["error"] = "".into();
        }
        std::fs::write(&results_path, serde_json::to_vec_pretty(&results)?)?;

        for gone in [dir.join("rounds"), dir.join("findings").join("acceptance-test.json")] {
            if gone.is_dir() {
                std::fs::remove_dir_all(&gone)?;
            } else if gone.exists() {
                std::fs::remove_file(&gone)?;
            }
        }
        Ok(self)
    }

    /// Points the review folders of this thread at the copy.
    pub fn use_data(&self) -> DataRootGuard {
        crate::paths::override_data_root(self.data_root.clone())
    }

    /// Keeps `thread` as the thread of `action` in this worktree, as starting
    /// the action does.
    pub fn set_action_thread(&self, action: crate::actions::ReviewAction, thread: &str) -> Result<()> {
        let _data = self.use_data();
        let dir = crate::paths::actions_dir();
        let mut store = crate::actions::load_store(&dir, &self.worktree);
        store.threads.insert(action.key().to_string(), thread.to_string());
        crate::actions::save_store(&dir, &self.worktree, &store)
    }

    /// Marks `action` done in this worktree, as its done control does.
    pub fn mark_done(&self, action: crate::actions::ReviewAction) -> Result<()> {
        let _data = self.use_data();
        let dir = crate::paths::actions_dir();
        let mut store = crate::actions::load_store(&dir, &self.worktree);
        store.marked_done.insert(action.key().to_string());
        crate::actions::save_store(&dir, &self.worktree, &store)
    }

    /// Round 1 gone out at 3:12 PM local time, with br-01 and the five
    /// failed cases, as the ReviewDockPosted and ReviewDockAgent boards show it.
    pub fn sent_at_3_12_pm(self, to: SentTo) -> Result<Self> {
        use crate::review_round::{Decision, Destination, RoundState};
        use chrono::TimeZone as _;

        let github = self.github();
        let state = self.panel_state(&github);
        let finding = state
            .agent_saved
            .as_ref()
            .and_then(|saved| saved.findings.iter().find(|finding| finding.id == "br-01"))
            .map(crate::findings::draft_item)
            .context("no finding br-01")?;
        let mut round = state.rounds.last().cloned().context("no round 1")?;
        round.add(finding);
        round.state = RoundState::Sent;
        let three_twelve = chrono::Local::now()
            .date_naive()
            .and_hms_opt(15, 12, 0)
            .and_then(|time| chrono::Local.from_local_datetime(&time).single())
            .context("no 3:12 PM today")?;
        round.sent.at = three_twelve
            .with_timezone(&chrono::Utc)
            .to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
        round.sent.head = self.pull_request.head_ref_oid.clone();
        match to {
            SentTo::GitHub => {
                round.destination = Some(Destination::GitHub);
                round.decision = Decision::RequestChanges;
                round.sent.decision = Some(Decision::RequestChanges);
                round.sent.review_url =
                    format!("{}#pullrequestreview-1", self.pull_request.url);
            }
            SentTo::Agent => {
                round.destination = Some(Destination::Agent);
                round.decision = Decision::Comment;
                round.sent.thread = crate::ReviewAction::Fix.title().to_string();
                round.sent.thread_id = "fa4e0000-0000-4000-8000-000000000001".to_string();
            }
        }
        crate::review_send::save_round(&self.review_dir(), &round)?;
        Ok(self)
    }

    /// A fake GitHub that knows this PR and its diff.
    pub fn github(&self) -> FakeGitHub {
        let patch =
            std::fs::read_to_string(self.review_dir().join("diff.patch")).unwrap_or_default();
        FakeGitHub::new(Some(self.pull_request.clone()), patch)
    }

    /// What the Review panel loads for the worktree, with `github`.
    pub fn panel_state(&self, github: &dyn GitHub) -> PanelState {
        let _data = self.use_data();
        load_state(github, vec![self.worktree.clone()], PanelState::default())
    }
}

/// A review folder with no `pr.json`, such as PR 46664: a PR with the
/// number of the folder and the commit of its first round or its acceptance test.
fn stand_in_pr_json(source: &Path, target: &str) -> Result<String> {
    let number: u64 = target
        .strip_prefix("pr-")
        .and_then(|number| number.parse().ok())
        .with_context(|| format!("no pr.json and no PR number in {target}"))?;
    let sha_in = |path: PathBuf| -> Option<String> {
        let value: serde_json::Value = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
        value["sha"].as_str().map(str::to_string)
    };
    let sha = sha_in(source.join("rounds").join("round-1.json"))
        .or_else(|| sha_in(source.join("acceptance-test").join("results.json")))
        .unwrap_or_default();
    Ok(serde_json::json!({
        "number": number,
        "url": format!("https://github.com/n8n-io/n8n/pull/{number}"),
        "title": format!("PR {number}"),
        "headRefOid": sha,
        "headRefName": format!("review-{target}"),
        "baseRefName": "master",
        "author": { "login": "fixture-author" },
        "state": "OPEN",
    })
    .to_string())
}

/// The Review panel shows the guide's age, such as "5 h ago". A fixed age
/// keeps screenshots of the copy the same from day to day.
const GUIDE_AGE_MS: u64 = 5 * 60 * 60 * 1000 + 60 * 1000;

fn pin_guide_age(path: &Path) -> Result<()> {
    let mut envelope: serde_json::Value = serde_json::from_slice(&std::fs::read(path)?)?;
    envelope["savedAt"] = serde_json::json!(crate::now_ms().saturating_sub(GUIDE_AGE_MS));
    std::fs::write(path, serde_json::to_vec_pretty(&envelope)?)?;
    Ok(())
}

fn copy_dir(from: &Path, to: &Path) -> Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)?.flatten() {
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), &target)?;
        }
    }
    Ok(())
}

#[allow(clippy::disallowed_methods, reason = "test helper")]
fn git(dir: &Path, args: &[&str]) -> Result<()> {
    let output = Command::new("git")
        .current_dir(dir)
        .args([
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.com",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .output()
        .context("run git")?;
    anyhow::ensure!(
        output.status.success(),
        "git {}: {}",
        args.join(" "),
        String::from_utf8_lossy(&output.stderr).trim()
    );
    Ok(())
}

/// A repo whose `master` and `origin/master` hold the old side of `patch`,
/// and whose `branch` holds the new side.
fn make_worktree(dir: &Path, branch: &str, patch: Option<&str>) -> Result<()> {
    std::fs::create_dir_all(dir)?;
    git(dir, &["init", "--quiet", "--initial-branch=master"])?;
    if let Some(patch) = patch {
        for (path, text) in old_sides(patch) {
            let file = dir.join(&path);
            if let Some(parent) = file.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::write(file, text)?;
        }
    }
    git(dir, &["add", "-A"])?;
    git(dir, &["commit", "--quiet", "--allow-empty", "-m", "base"])?;
    git(dir, &["update-ref", "refs/remotes/origin/master", "HEAD"])?;
    git(dir, &["checkout", "--quiet", "-b", branch])?;
    if let Some(patch) = patch {
        let patch_file = dir.join(".git").join("fixture.patch");
        std::fs::write(&patch_file, patch)?;
        git(
            dir,
            &[
                "apply",
                "--whitespace=nowarn",
                &patch_file.display().to_string(),
            ],
        )?;
    }
    git(dir, &["add", "-A"])?;
    git(dir, &["commit", "--quiet", "--allow-empty", "-m", "PR"])?;
    Ok(())
}

/// The old text of each changed file that the patch shows, enough for `git
/// apply`: the hunk lines sit at their line numbers, and the lines that no
/// hunk shows are empty.
fn old_sides(patch: &str) -> Vec<(String, String)> {
    let mut files: Vec<(String, Vec<Option<String>>)> = Vec::new();
    let mut old_line = 0usize;
    let mut in_file = false;
    for line in patch.lines() {
        if line.starts_with("diff --git ") {
            in_file = false;
        } else if let Some(path) = line.strip_prefix("--- a/") {
            files.push((path.to_string(), Vec::new()));
            in_file = true;
        } else if line.starts_with("--- /dev/null") {
            in_file = false;
        } else if let Some(header) = line.strip_prefix("@@ -") {
            let start = header
                .split([',', ' '])
                .next()
                .and_then(|start| start.parse::<usize>().ok())
                .unwrap_or(1);
            old_line = start.max(1);
        } else if in_file
            && !line.starts_with("+++ ")
            && let Some((_, lines)) = files.last_mut()
        {
            let text = match line.chars().next() {
                Some(' ') | Some('-') => &line[1..],
                None => "",
                _ => continue,
            };
            if lines.len() < old_line {
                lines.resize(old_line, None);
            }
            lines[old_line - 1] = Some(text.to_string());
            old_line += 1;
        }
    }
    files
        .into_iter()
        .map(|(path, lines)| {
            let mut text = lines
                .into_iter()
                .map(Option::unwrap_or_default)
                .collect::<Vec<_>>()
                .join("\n");
            text.push('\n');
            (path, text)
        })
        .collect()
}

/// One call that changed something on the fake GitHub.
#[derive(Clone, Debug, PartialEq)]
pub enum GitHubCall {
    Post {
        endpoint: String,
        body: serde_json::Value,
    },
    Comment {
        pr: u64,
        body: String,
        attachments: Vec<PathBuf>,
    },
}

/// A GitHub that answers from memory and records what Zed posts.
pub struct FakeGitHub {
    state: Mutex<FakeGitHubState>,
}

struct FakeGitHubState {
    pull_request: Option<PullRequest>,
    login: String,
    patch: String,
    reviews: Vec<GitHubReview>,
    calls: Vec<GitHubCall>,
    next_id: u64,
}

impl FakeGitHub {
    pub fn new(pull_request: Option<PullRequest>, patch: String) -> Self {
        Self {
            state: Mutex::new(FakeGitHubState {
                pull_request,
                login: "reviewer".to_string(),
                patch,
                reviews: Vec::new(),
                calls: Vec::new(),
                next_id: 1000,
            }),
        }
    }

    pub fn set_login(&self, login: &str) {
        if let Ok(mut state) = self.state.lock() {
            state.login = login.to_string();
        }
    }

    pub fn calls(&self) -> Vec<GitHubCall> {
        self.state
            .lock()
            .map(|state| state.calls.clone())
            .unwrap_or_default()
    }
}

impl GitHub for FakeGitHub {
    fn pull_request(&self, _root: &Path) -> Option<PullRequest> {
        self.state.lock().ok()?.pull_request.clone()
    }

    fn pr_tools(&self, _root: &Path, _pr: u64) -> Result<PrTools> {
        Ok(PrTools::default())
    }

    fn login(&self, _root: &Path) -> String {
        self.state
            .lock()
            .map(|state| state.login.clone())
            .unwrap_or_default()
    }

    fn attaches(&self) -> bool {
        true
    }

    fn compare(&self, _root: &Path, sha: &str, head: &str) -> Result<(u32, bool)> {
        Ok((u32::from(sha != head), true))
    }

    fn patch(&self, _root: &Path, _pr: u64, _sha: &str, _base: &str) -> Result<String> {
        self.state
            .lock()
            .map(|state| state.patch.clone())
            .map_err(|_| anyhow::anyhow!("fake GitHub poisoned"))
    }

    fn reviews(&self, _root: &Path, _pr: u64) -> Result<Vec<GitHubReview>> {
        self.state
            .lock()
            .map(|state| state.reviews.clone())
            .map_err(|_| anyhow::anyhow!("fake GitHub poisoned"))
    }

    fn find_comment(&self, _root: &Path, _pr: u64, marker: &str) -> Option<String> {
        let state = self.state.lock().ok()?;
        state.calls.iter().find_map(|call| match call {
            GitHubCall::Comment { pr, body, .. } if body.contains(marker) => Some(format!(
                "https://github.com/n8n-io/n8n/pull/{pr}#issuecomment"
            )),
            _ => None,
        })
    }

    fn review_comment_ids(&self, _root: &Path, _pr: u64, _review_id: u64) -> Result<Vec<u64>> {
        Ok(Vec::new())
    }

    fn post(
        &self,
        _root: &Path,
        endpoint: &str,
        body: &serde_json::Value,
        _scratch: &Path,
    ) -> Result<String> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| anyhow::anyhow!("fake GitHub poisoned"))?;
        state.calls.push(GitHubCall::Post {
            endpoint: endpoint.to_string(),
            body: body.clone(),
        });
        state.next_id += 1;
        let id = state.next_id;
        if endpoint.ends_with("/reviews") {
            state.reviews.push(GitHubReview {
                id,
                body: body["body"].as_str().unwrap_or_default().to_string(),
                state: if body["event"].is_string() {
                    "COMMENTED".to_string()
                } else {
                    "PENDING".to_string()
                },
                html_url: format!("https://github.com/n8n-io/n8n/pull/0#pullrequestreview-{id}"),
                submitted_at: None,
            });
        }
        Ok(serde_json::json!({ "id": id, "html_url": format!("https://github.com/n8n-io/n8n/pull/0#pullrequestreview-{id}") })
            .to_string())
    }

    fn comment(
        &self,
        _root: &Path,
        pr: u64,
        body_file: &Path,
        attachments: &[PathBuf],
    ) -> Result<String> {
        let body = std::fs::read_to_string(body_file)?;
        let mut state = self
            .state
            .lock()
            .map_err(|_| anyhow::anyhow!("fake GitHub poisoned"))?;
        state.calls.push(GitHubCall::Comment {
            pr,
            body,
            attachments: attachments.to_vec(),
        });
        Ok(format!(
            "https://github.com/n8n-io/n8n/pull/{pr}#issuecomment-1"
        ))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct StartedThread {
    pub title: String,
    pub command: String,
    pub root: PathBuf,
}

/// Agent threads that only record what they were asked to start.
#[derive(Default)]
pub struct FakeAgentThreads {
    started: RefCell<Vec<StartedThread>>,
}

impl FakeAgentThreads {
    pub fn started(&self) -> Vec<StartedThread> {
        self.started.borrow().clone()
    }
}

impl AgentThreads for FakeAgentThreads {
    fn start(&self, title: &str, command: &str, root: &Path) -> Option<String> {
        let mut started = self.started.borrow_mut();
        started.push(StartedThread {
            title: title.to_string(),
            command: command.to_string(),
            root: root.to_path_buf(),
        });
        // A terminal id, so the sidebar store takes the rows of these threads.
        Some(format!("fa4e0000-0000-4000-8000-{:012}", started.len()))
    }
}

/// A review view that the visual runner renders.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReviewView {
    /// The saved findings of the agent review.
    Findings,
    AcceptanceTest,
    /// The Guide tab of the guided review, with a chapter (from 1) pointed at.
    Guide(Option<usize>),
    /// A chapter of the guided review, from 0.
    GuideChapter(usize),
    /// The diff of the first file of a chapter, from 0, with the guide's picks.
    GuideChapterDiff(usize),
    /// The review draft tab, where the items are edited today.
    Draft,
    /// An acceptance test case of the draft in its own tab, by case id.
    AcceptanceCase(&'static str),
    /// An item of the draft in its own tab, by its key, such as `agent:br-01`.
    Item(&'static str),
    /// A new general comment from "+ Add" in the dock.
    NewComment,
}

/// Opens `view` from the Review panel, as its buttons do.
pub fn open_review_view(
    panel: &Entity<ReviewPanel>,
    view: ReviewView,
    window: &mut Window,
    cx: &mut gpui::App,
) {
    panel.update(cx, |panel, cx| match view {
        ReviewView::Findings => panel.request_open(crate::OpenReview::Findings, window, cx),
        ReviewView::AcceptanceTest => {
            panel.request_open(crate::OpenReview::AcceptanceTest, window, cx)
        }
        ReviewView::Guide(_) => panel.request_open(crate::OpenReview::Guide, window, cx),
        ReviewView::GuideChapter(chapter) => {
            panel.request_open(crate::OpenReview::GuideChapter(chapter), window, cx)
        }
        ReviewView::GuideChapterDiff(chapter) => {
            panel.request_open(crate::OpenReview::GuideChapter(chapter), window, cx);
            panel.open_chapter_diff(chapter, 0, cx);
        }
        ReviewView::Draft => panel.open_draft_tab(window, cx),
        ReviewView::AcceptanceCase(case_id) => panel.open_case_tab(case_id, window, cx),
        ReviewView::Item(key) => panel.open_draft_item(key, window, cx),
        ReviewView::NewComment => {
            panel.add_draft_item(crate::review_round::AddKind::GeneralComment, window, cx)
        }
    });
}

/// Points at chapter `chapter` (from 1) in the Guide tab of `workspace`, as
/// the mouse over its row does.
pub fn point_at_guide_chapter(
    workspace: &mut Workspace,
    chapter: Option<usize>,
    cx: &mut Context<Workspace>,
) -> Result<()> {
    let view = workspace
        .items_of_type::<crate::guide_view::GuideView>(cx)
        .next()
        .context("no Guide tab")?;
    view.update(cx, |view, cx| view.point_at(chapter, cx));
    Ok(())
}

/// Opens case `id` in the Acceptance test tab of `workspace`.
pub fn select_acceptance_case(
    workspace: &mut Workspace,
    id: &str,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> Result<()> {
    let view = workspace
        .items_of_type::<crate::manual_test_view::ManualTestView>(cx)
        .next()
        .context("no Acceptance test tab")?;
    view.update(cx, |view, cx| view.select_case(id, window, cx));
    Ok(())
}

/// Opens a spec review tab for `spec`, served by a fake Plannotator session.
pub fn open_spec_review(
    workspace: &mut Workspace,
    spec_path: &Path,
    spec: String,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> Entity<crate::spec_view::SpecReviewView> {
    let plan = serde_json::json!({ "plan": spec, "filePath": spec_path.display().to_string() })
        .to_string();
    let http = http_client::FakeHttpClient::create(move |request| {
        let plan = plan.clone();
        async move {
            let body = if request.uri().path() == "/api/plan" {
                plan
            } else {
                "{}".to_string()
            };
            Ok(http_client::Response::builder()
                .status(200)
                .body(body.into())?)
        }
    });
    let session = crate::session::Session {
        pid: 0,
        url: "http://fixture.plannotator".to_string(),
        mode: "annotate".to_string(),
        target: Some(spec_path.display().to_string()),
        started_at: String::new(),
        ancestors: Vec::new(),
        ancestor_cwds: Vec::new(),
    };
    let view = cx.new(|cx| crate::spec_view::SpecReviewView::new(session, http, window, cx));
    workspace.active_pane().update(cx, |pane, cx| {
        pane.add_item(Box::new(view.clone()), true, true, None, window, cx);
    });
    view
}

/// Adds the Review panel to `workspace`, as `init` does for every workspace.
pub fn add_review_panel(
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> Entity<ReviewPanel> {
    let panel = cx.new(|cx| ReviewPanel::new(workspace, window, cx));
    workspace.add_panel(panel.clone(), window, cx);
    panel
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{review_round::RoundState, review_send};

    fn fixture(target: &str) -> Option<FixtureReview> {
        let review = FixtureReview::load(target).unwrap();
        if review.is_none() {
            eprintln!("skipped: zed8/review-cycle/fixtures is missing");
        }
        review
    }

    #[test]
    fn pr_47233_loads_its_agent_review_acceptance_test_and_guide() {
        let Some(review) = fixture("pr-47233") else {
            return;
        };
        let github = review.github();
        let state = review.panel_state(&github);

        assert_eq!(state.pr.as_ref().map(|pr| pr.number), Some(47233));
        assert_eq!(state.branch.as_deref(), Some("context-mcp-qa-skill"));
        let saved = state.agent_saved.expect("the agent review of PR 47233");
        let high = saved
            .findings
            .iter()
            .filter(|finding| finding.severity.as_deref() == Some("High"))
            .count();
        assert_eq!(high, 3);
        let (_, results) = state
            .manual_results
            .expect("the acceptance test of PR 47233");
        assert_eq!(results.cases.len(), 12);
        assert_eq!(
            results
                .cases
                .iter()
                .filter(|case| case.status == "fail")
                .count(),
            5
        );
        let guide = state.guide.expect("the guide of PR 47233");
        assert_eq!(guide.envelope.guide.sections.len(), 3);
        assert_eq!(state.rounds.len(), 1);
        assert_eq!(state.me, "reviewer");
    }

    #[allow(clippy::disallowed_methods, reason = "test helper")]
    #[test]
    fn the_worktree_of_a_fixture_holds_the_pr_diff() {
        let Some(review) = fixture("pr-47461") else {
            return;
        };
        let output = Command::new("git")
            .current_dir(&review.worktree)
            .args(["diff", "--name-only", "origin/master"])
            .output()
            .unwrap();
        let changed = String::from_utf8_lossy(&output.stdout).lines().count();
        let pr: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(review.review_dir().join("pr.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(changed, pr["files"].as_array().unwrap().len());
    }

    #[test]
    fn loading_a_fixture_writes_nothing_into_the_fixtures() {
        let Some(fixtures) = fixtures_dir() else {
            return;
        };
        let review = FixtureReview::load_from(&fixtures, "pr-47233").unwrap();
        assert!(!review.data_root.starts_with(&fixtures));
        assert!(!review.worktree.starts_with(&fixtures));
        let github = review.github();
        let state = review.panel_state(&github);
        assert!(state.review_dir.unwrap().starts_with(&review.data_root));
    }

    /// The ticked acceptance cases post as one comment of their own, even
    /// with no screenshots, and the review links to it.
    #[test]
    fn sending_the_draft_of_pr_47233_posts_its_acceptance_cases_as_one_comment_and_one_review() {
        let Some(review) = fixture("pr-47233") else {
            return;
        };
        let github = review.github();
        let state = review.panel_state(&github);
        let round = state.rounds.last().cloned().expect("the open round");
        let pr = state.pr.expect("the PR");

        let _data = review.use_data();
        let sent = review_send::send_to_github(
            &github,
            &review.worktree,
            &review.review_dir(),
            &pr.head_ref_oid,
            &pr.base_ref_name,
            round,
            false,
            &|_| {},
        );

        assert_eq!(sent.state, RoundState::Sent, "{}", sent.error);
        let calls = github.calls();
        let comments: Vec<&String> = calls
            .iter()
            .filter_map(|call| match call {
                GitHubCall::Comment { pr: 47233, body, .. } => Some(body),
                _ => None,
            })
            .collect();
        assert_eq!(comments.len(), 1);
        assert!(comments[0].starts_with("Acceptance test: 5 cases to look at."));
        for case in ["AT3", "AT5", "AT8", "AT9", "X1"] {
            assert!(comments[0].contains(&format!("### {case} ·")), "the comment misses {case}");
        }
        let reviews: Vec<&serde_json::Value> = calls
            .iter()
            .filter_map(|call| match call {
                GitHubCall::Post { endpoint, body }
                    if endpoint.ends_with("/pulls/47233/reviews") =>
                {
                    Some(body)
                }
                _ => None,
            })
            .collect();
        assert_eq!(reviews.len(), 1);
        let body = reviews[0]["body"].as_str().unwrap_or_default();
        assert!(body.starts_with("Acceptance test cases: https://github.com/n8n-io/n8n/pull/47233#issuecomment-1"));
        assert!(!body.contains("### AT3"));
        assert_eq!(reviews[0]["event"], "REQUEST_CHANGES");
    }

    /// A round file from before Verify was removed: a sent round 1 with a
    /// finished verify run, and round 2 with an item that Verify carried
    /// over. Round 2 posts as a plain review, with no reply on a thread.
    #[test]
    fn a_round_that_verify_carried_over_posts_without_a_verify_run() {
        let Some(review) = fixture("pr-47233") else {
            return;
        };
        let github = review.github();
        let pr = review.pull_request.clone();
        let rounds = review.review_dir().join("rounds");
        let sent = serde_json::json!({
            "pr": 47233, "number": 1, "sha": pr.head_ref_oid, "state": "sent",
            "decision": "requestChanges",
            "items": [{ "key": "agent:f1", "source": "agent", "body": "Finding f1" }],
            "sent": { "at": "2026-12-01T10:00:00Z", "decision": "requestChanges", "reviewId": 1, "commentIds": { "agent:f1": 77 } },
            "verify": { "run": "done", "head": pr.head_ref_oid },
        });
        let carried = serde_json::json!({
            "pr": 47233, "number": 2, "sha": pr.head_ref_oid, "state": "draft",
            "decision": "requestChanges",
            "items": [{
                "key": "agent:f1", "source": "agent", "body": "Still open",
                "carried": { "round": 1, "commentId": 77, "result": "partly", "evidence": "half done" },
            }],
        });
        std::fs::write(rounds.join("round-1.json"), sent.to_string()).unwrap();
        std::fs::write(rounds.join("round-2.json"), carried.to_string()).unwrap();

        let state = review.panel_state(&github);
        assert_eq!(state.rounds.len(), 2);
        let round = state.rounds.last().cloned().expect("round 2");
        let _data = review.use_data();
        let posted = review_send::send_to_github(
            &github,
            &review.worktree,
            &review.review_dir(),
            &pr.head_ref_oid,
            &pr.base_ref_name,
            round,
            false,
            &|round| review_send::save_round(&review.review_dir(), round).unwrap(),
        );

        assert_eq!(posted.state, RoundState::Sent, "{}", posted.error);
        let endpoints: Vec<String> = github
            .calls()
            .into_iter()
            .filter_map(|call| match call {
                GitHubCall::Post { endpoint, .. } => Some(endpoint),
                GitHubCall::Comment { .. } => None,
            })
            .collect();
        assert_eq!(endpoints, ["repos/{owner}/{repo}/pulls/47233/reviews"]);
        let saved = std::fs::read_to_string(rounds.join("round-2.json")).unwrap();
        assert!(!saved.contains("verify") && !saved.contains("carried"), "{saved}");
    }

    #[test]
    fn fake_agent_threads_record_what_they_start() {
        let threads = FakeAgentThreads::default();
        let key = threads.start("Fix", "claude /fix", Path::new("/worktree"));
        assert_eq!(key.as_deref(), Some("fa4e0000-0000-4000-8000-000000000001"));
        assert_eq!(
            threads.started(),
            vec![StartedThread {
                title: "Fix".into(),
                command: "claude /fix".into(),
                root: "/worktree".into()
            }]
        );
    }
}

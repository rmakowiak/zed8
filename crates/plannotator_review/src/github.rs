//! Every GitHub call of the Review panel and the review draft. `GhCli` asks
//! the `gh` CLI. With `ZED8_REVIEW_DATA`, `FixtureGitHub` answers from the
//! review folders and posts nothing. Tests set a fake with `GlobalGitHub`.

use crate::{review_round::GitHubReview, start::PullRequest, tools::PrTools};
use anyhow::{Context as _, Result};
use gpui::{App, Global};
use serde::Deserialize;
use std::{
    path::{Path, PathBuf},
    process::Command,
    sync::{Arc, Mutex, OnceLock},
};

pub trait GitHub: Send + Sync {
    /// The open PR of the branch checked out in `root`.
    fn pull_request(&self, root: &Path) -> Option<PullRequest>;
    /// The labels and the preview of the PR.
    fn pr_tools(&self, root: &Path, pr: u64) -> Result<PrTools>;
    /// Your GitHub login, or an empty string.
    fn login(&self, root: &Path) -> String;
    /// Whether a PR comment can upload screenshots.
    fn attaches(&self) -> bool;
    /// The commits from `sha` to `head`, and whether `sha` is still in the PR's history.
    fn compare(&self, root: &Path, sha: &str, head: &str) -> Result<(u32, bool)>;
    /// The PR diff at the commit `sha`.
    fn patch(&self, root: &Path, pr: u64, sha: &str, base: &str) -> Result<String>;
    /// Your reviews of the PR, oldest first.
    fn reviews(&self, root: &Path, pr: u64) -> Result<Vec<GitHubReview>>;
    /// The URL of the PR comment whose body has `marker`.
    fn find_comment(&self, root: &Path, pr: u64, marker: &str) -> Option<String>;
    /// The ids of the inline comments of a review, in order.
    fn review_comment_ids(&self, root: &Path, pr: u64, review_id: u64) -> Result<Vec<u64>>;
    /// Posts `body` to the REST `endpoint`, such as
    /// `repos/{owner}/{repo}/pulls/1/reviews`. `scratch` may hold the request file.
    fn post(
        &self,
        root: &Path,
        endpoint: &str,
        body: &serde_json::Value,
        scratch: &Path,
    ) -> Result<String>;
    /// Posts the file `body_file` as a PR comment with `attachments`. Returns its URL.
    fn comment(
        &self,
        root: &Path,
        pr: u64,
        body_file: &Path,
        attachments: &[PathBuf],
    ) -> Result<String>;
}

pub struct GlobalGitHub(pub Arc<dyn GitHub>);

impl Global for GlobalGitHub {}

/// The GitHub client of this app: the fake that a test set, else the
/// review data of a dev run, else `gh`.
pub fn github(cx: &App) -> Arc<dyn GitHub> {
    if let Some(global) = cx.try_global::<GlobalGitHub>() {
        return global.0.clone();
    }
    if std::env::var_os(crate::paths::REVIEW_DATA_ENV).is_some_and(|value| !value.is_empty()) {
        return Arc::new(FixtureGitHub {
            reviews: crate::paths::reviews_dir(),
            log: crate::paths::dev_github_log(),
        });
    }
    Arc::new(GhCli)
}

/// GitHub for a dev run on review data: a PR is the review folder whose
/// `pr.json` names the checked-out branch. What Zed would post goes to `log`.
pub struct FixtureGitHub {
    pub reviews: PathBuf,
    pub log: PathBuf,
}

impl FixtureGitHub {
    #[allow(clippy::disallowed_methods, reason = "synchronous Zed8 review helper, called from background work")]
    fn pr_folder(&self, root: &Path) -> Option<PathBuf> {
        let output = Command::new("git")
            .current_dir(root)
            .args(["rev-parse", "--abbrev-ref", "HEAD"])
            .output()
            .ok()?;
        let branch = String::from_utf8_lossy(&output.stdout).trim().to_string();
        std::fs::read_dir(&self.reviews)
            .ok()?
            .flatten()
            .map(|entry| entry.path())
            .find(|dir| {
                std::fs::read_to_string(dir.join("pr.json"))
                    .ok()
                    .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
                    .is_some_and(|pr| pr["headRefName"].as_str() == Some(branch.as_str()))
            })
    }

    fn pr_folder_of(&self, pr: u64) -> PathBuf {
        self.reviews.join(format!("pr-{pr}"))
    }

    fn record(&self, entry: serde_json::Value) -> Result<()> {
        use std::io::Write as _;
        if let Some(parent) = self.log.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.log)?;
        writeln!(file, "{entry}")?;
        Ok(())
    }
}

impl GitHub for FixtureGitHub {
    fn pull_request(&self, root: &Path) -> Option<PullRequest> {
        let text = std::fs::read_to_string(self.pr_folder(root)?.join("pr.json")).ok()?;
        serde_json::from_str(&text).ok()
    }

    fn pr_tools(&self, _root: &Path, pr: u64) -> Result<PrTools> {
        let text = std::fs::read_to_string(self.pr_folder_of(pr).join("pr.json"))?;
        let pr: serde_json::Value = serde_json::from_str(&text)?;
        let labels = pr["labels"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|label| label["name"].as_str().map(str::to_string))
            .collect();
        Ok(PrTools {
            labels,
            preview: None,
        })
    }

    fn login(&self, _root: &Path) -> String {
        "dev-reviewer".to_string()
    }

    fn attaches(&self) -> bool {
        true
    }

    fn compare(&self, _root: &Path, sha: &str, head: &str) -> Result<(u32, bool)> {
        Ok((u32::from(sha != head), true))
    }

    fn patch(&self, _root: &Path, pr: u64, _sha: &str, _base: &str) -> Result<String> {
        Ok(std::fs::read_to_string(
            self.pr_folder_of(pr).join("diff.patch"),
        )?)
    }

    fn reviews(&self, _root: &Path, _pr: u64) -> Result<Vec<GitHubReview>> {
        Ok(Vec::new())
    }

    fn find_comment(&self, _root: &Path, _pr: u64, _marker: &str) -> Option<String> {
        None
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
        self.record(serde_json::json!({ "post": endpoint, "body": body }))?;
        Ok(
            serde_json::json!({ "id": 1, "html_url": "https://github.com/dev-run/not-posted" })
                .to_string(),
        )
    }

    fn comment(
        &self,
        _root: &Path,
        pr: u64,
        body_file: &Path,
        attachments: &[PathBuf],
    ) -> Result<String> {
        let body = std::fs::read_to_string(body_file)?;
        self.record(
            serde_json::json!({ "comment": pr, "body": body, "attachments": attachments }),
        )?;
        Ok("https://github.com/dev-run/not-posted".to_string())
    }
}

pub struct GhCli;

#[allow(clippy::disallowed_methods, reason = "synchronous Zed8 review helper, called from background work")]
fn gh(root: &Path, args: &[&str]) -> Result<String> {
    let output = Command::new("gh")
        .current_dir(root)
        .args(args)
        .output()
        .context("run gh")?;
    anyhow::ensure!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
            .trim()
            .lines()
            .last()
            .unwrap_or("gh failed")
    );
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

#[derive(Deserialize)]
struct CompareResponse {
    status: String,
    #[serde(default)]
    ahead_by: u32,
}

#[derive(Deserialize)]
struct IssueComment {
    #[serde(default)]
    body: String,
    #[serde(default)]
    html_url: String,
}

#[derive(Deserialize)]
struct ReviewComment {
    id: u64,
}

impl GitHub for GhCli {
    fn pull_request(&self, root: &Path) -> Option<PullRequest> {
        crate::start::find_pull_request(root)
    }

    fn pr_tools(&self, root: &Path, pr: u64) -> Result<PrTools> {
        crate::tools::fetch_pr_tools(root, pr)
    }

    /// Asked once per run of Zed.
    fn login(&self, root: &Path) -> String {
        static LOGIN: OnceLock<Mutex<Option<String>>> = OnceLock::new();
        let cell = LOGIN.get_or_init(|| Mutex::new(None));
        let Ok(mut login) = cell.lock() else {
            return String::new();
        };
        if login.is_none() {
            *login = gh(root, &["api", "user", "--jq", ".login"])
                .map(|text| text.trim().to_string())
                .map_err(|error| log::warn!("plannotator: no GitHub login: {error:#}"))
                .ok();
        }
        login.clone().unwrap_or_default()
    }

    /// `--attach` needs gh 2.99 or newer.
    #[allow(clippy::disallowed_methods, reason = "synchronous Zed8 review helper, called from background work")]
    fn attaches(&self) -> bool {
        static ATTACHES: OnceLock<bool> = OnceLock::new();
        *ATTACHES.get_or_init(|| {
            Command::new("gh")
                .args(["pr", "comment", "--help"])
                .output()
                .is_ok_and(|output| String::from_utf8_lossy(&output.stdout).contains("--attach"))
        })
    }

    fn compare(&self, root: &Path, sha: &str, head: &str) -> Result<(u32, bool)> {
        if sha == head {
            return Ok((0, true));
        }
        let json = gh(
            root,
            &[
                "api",
                &format!("repos/{{owner}}/{{repo}}/compare/{sha}...{head}"),
            ],
        )?;
        let compare: CompareResponse = serde_json::from_str(&json)?;
        let in_history = matches!(compare.status.as_str(), "ahead" | "identical");
        Ok((compare.ahead_by, in_history))
    }

    /// From git when the worktree has the commit, else from GitHub (the PR head).
    #[allow(clippy::disallowed_methods, reason = "synchronous Zed8 review helper, called from background work")]
    fn patch(&self, root: &Path, pr: u64, sha: &str, base: &str) -> Result<String> {
        let git = |args: &[&str]| -> Option<String> {
            let output = Command::new("git")
                .current_dir(root)
                .args(args)
                .output()
                .ok()?;
            output
                .status
                .success()
                .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
        };
        let base = if base.is_empty() { "master" } else { base };
        if let Some(merge_base) = git(&["merge-base", &format!("origin/{base}"), sha])
            && let Some(patch) = git(&[
                "diff",
                "--no-color",
                "--no-ext-diff",
                merge_base.trim(),
                sha,
            ])
        {
            return Ok(patch);
        }
        gh(root, &["pr", "diff", &pr.to_string(), "--color", "never"])
    }

    fn reviews(&self, root: &Path, pr: u64) -> Result<Vec<GitHubReview>> {
        let json = gh(
            root,
            &[
                "api",
                "--paginate",
                "--slurp",
                &format!("repos/{{owner}}/{{repo}}/pulls/{pr}/reviews"),
            ],
        )?;
        let pages: Vec<Vec<GitHubReview>> = serde_json::from_str(&json)?;
        Ok(pages.into_iter().flatten().collect())
    }

    fn find_comment(&self, root: &Path, pr: u64, marker: &str) -> Option<String> {
        let json = gh(
            root,
            &[
                "api",
                "--paginate",
                "--slurp",
                &format!("repos/{{owner}}/{{repo}}/issues/{pr}/comments"),
            ],
        )
        .ok()?;
        let pages: Vec<Vec<IssueComment>> = serde_json::from_str(&json).ok()?;
        pages
            .into_iter()
            .flatten()
            .find(|comment| comment.body.contains(marker))
            .map(|comment| comment.html_url)
    }

    fn review_comment_ids(&self, root: &Path, pr: u64, review_id: u64) -> Result<Vec<u64>> {
        let json = gh(
            root,
            &[
                "api",
                "--paginate",
                "--slurp",
                &format!("repos/{{owner}}/{{repo}}/pulls/{pr}/reviews/{review_id}/comments"),
            ],
        )?;
        let pages: Vec<Vec<ReviewComment>> = serde_json::from_str(&json)?;
        Ok(pages.into_iter().flatten().map(|comment| comment.id).collect())
    }

    fn post(
        &self,
        root: &Path,
        endpoint: &str,
        body: &serde_json::Value,
        scratch: &Path,
    ) -> Result<String> {
        std::fs::create_dir_all(scratch)?;
        let file = scratch.join("request.json");
        std::fs::write(&file, serde_json::to_vec(body)?)?;
        let file = file.display().to_string();
        gh(
            root,
            &["api", "--method", "POST", endpoint, "--input", &file],
        )
    }

    fn comment(
        &self,
        root: &Path,
        pr: u64,
        body_file: &Path,
        attachments: &[PathBuf],
    ) -> Result<String> {
        crate::tools::post_pr_comment(root, pr, body_file, attachments)
    }
}

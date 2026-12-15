//! Review requests from GitHub, joined with Linear issues and worktrees, for
//! the Up next list of Zed8. The rules are in `zed8/UP_NEXT_REVIEWS.md`.

use crate::Manager;
use crate::github::Checks;
use crate::linear::{IssueRow, IssueSummary, Linear, issue_key_from_branch};
use crate::model::Meta;
use crate::system::Command;
use anyhow::{Context as _, Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

const REPO: &str = "n8n-io/n8n";

const PR_FIELDS: &str = "number title url body isDraft updatedAt headRefName headRefOid additions deletions \
author { login } autoMergeRequest { enabledAt } mergeQueueEntry { enqueuedAt } \
reviewRequests(first: 20) { nodes { requestedReviewer { ... on User { login } ... on Team { name } } } } \
latestReviews(first: 20) { nodes { author { login } state submittedAt } } \
timelineItems(last: 30, itemTypes: [REVIEW_REQUESTED_EVENT]) { nodes { ... on ReviewRequestedEvent { createdAt requestedReviewer { ... on User { login } } } } } \
commits(last: 50) { nodes { commit { committedDate statusCheckRollup { state } } } }";

/// An open PR of another person that asks for my review, or that I reviewed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewPr {
    pub number: u32,
    pub title: String,
    pub url: String,
    pub author: String,
    pub head_ref: String,
    pub head_oid: String,
    pub additions: u32,
    pub deletions: u32,
    pub checks: Checks,
    /// The Linear keys that the PR names: the branch, then the title, then the body.
    pub keys: Vec<String>,
    /// GitHub asks me by name now. A request to a team does not count.
    pub requested: bool,
    /// The newest request to me, RFC 3339.
    pub requested_at: Option<String>,
    /// My newest review, RFC 3339.
    pub my_last_review_at: Option<String>,
    pub commits_since_review: u32,
    /// In the merge queue, or auto-merge is on.
    pub in_merge_queue: bool,
    pub updated_at: String,
    /// Each reviewer with a request or a review: `you (requested)`, `kim (approved)`.
    pub reviewers: Vec<String>,
}

impl ReviewPr {
    /// I reviewed before, and GitHub asks me again.
    pub fn re_requested(&self) -> bool {
        self.requested && self.my_last_review_at.is_some()
    }
}

/// The last fetch of review requests, kept on disk so Up next shows at once.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewCache {
    /// RFC 3339.
    pub fetched_at: String,
    pub prs: Vec<ReviewPr>,
    /// The issues of other people that the PRs name.
    pub issues: Vec<IssueSummary>,
}

pub fn cache_path(wt_home: &Path) -> PathBuf {
    wt_home.join("cache").join("github-reviews.json")
}

fn hidden_path(wt_home: &Path) -> PathBuf {
    wt_home.join("cache").join("hidden-reviews.json")
}

pub fn read_cache(wt_home: &Path) -> Option<ReviewCache> {
    let text = std::fs::read_to_string(cache_path(wt_home)).ok()?;
    serde_json::from_str(&text).ok()
}

impl Manager {
    /// Asks GitHub for the PRs that request my review or that I reviewed,
    /// then Linear for the issues they name that are not in `mine`. Writes
    /// the cache.
    pub fn fetch_reviews(&self, linear: &Linear, mine: &[IssueSummary]) -> Result<ReviewCache> {
        let query = format!(
            r#"query {{ viewer {{ login }} requested: search(type: ISSUE, first: 30, query: "repo:{REPO} is:open is:pr user-review-requested:@me") {{ nodes {{ ... on PullRequest {{ {PR_FIELDS} }} }} }} reviewed: search(type: ISSUE, first: 30, query: "repo:{REPO} is:open is:pr reviewed-by:@me -author:@me") {{ nodes {{ ... on PullRequest {{ {PR_FIELDS} }} }} }} }}"#
        );
        let output = self
            .system
            .run(&Command::new("gh").args(["api", "graphql", "-f"]).arg(format!("query={query}")))?;
        if !output.success {
            bail!("gh: {}", output.stderr.trim());
        }
        let answer: Value = serde_json::from_str(&output.stdout).context("reading the GitHub answer")?;
        let prs = parse_reviews(&answer)?;
        let mut wanted: Vec<String> = prs
            .iter()
            .flat_map(|pr| pr.keys.iter().cloned())
            .filter(|key| !mine.iter().any(|issue| &issue.identifier == key))
            .collect();
        wanted.sort();
        wanted.dedup();
        let issues = if wanted.is_empty() {
            Vec::new()
        } else {
            linear.issues_by_keys(&wanted).unwrap_or_else(|error| {
                eprintln!("warning: Linear issues of the reviews: {error:#}");
                Vec::new()
            })
        };
        let cache = ReviewCache {
            fetched_at: chrono::Utc::now().to_rfc3339(),
            prs,
            issues,
        };
        crate::store::write_atomic(
            &cache_path(&self.settings.wt_home),
            &(serde_json::to_string_pretty(&cache)? + "\n"),
        )?;
        Ok(cache)
    }

    /// The PRs hidden with "Hide until re-requested", by number, with the
    /// request time they were hidden at.
    pub fn hidden_reviews(&self) -> BTreeMap<u32, Option<String>> {
        std::fs::read_to_string(hidden_path(&self.settings.wt_home))
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    /// Hides a review PR until GitHub asks again with a newer request.
    pub fn hide_review(&self, number: u32, requested_at: Option<String>) -> Result<()> {
        let mut hidden = self.hidden_reviews();
        hidden.insert(number, requested_at);
        crate::store::write_atomic(
            &hidden_path(&self.settings.wt_home),
            &(serde_json::to_string_pretty(&hidden)? + "\n"),
        )
    }

    /// The worktree for a review PR with no Linear issue: `pr-<number>` on
    /// the PR head branch. Setup is the next step.
    pub fn start_review_pr(&self, number: u32, head_ref: &str) -> Result<Meta> {
        let mut options = crate::CreateOptions::new(&format!("pr-{number}"));
        options.branch = Some(head_ref.to_string());
        self.create(options)
    }
}

/// The PRs of both searches, each once.
pub fn parse_reviews(answer: &Value) -> Result<Vec<ReviewPr>> {
    if let Some(errors) = answer.get("errors").and_then(Value::as_array) {
        let messages: Vec<&str> = errors.iter().filter_map(|error| error["message"].as_str()).collect();
        bail!("GitHub: {}", messages.join("; "));
    }
    let data = &answer["data"];
    let me = data["viewer"]["login"].as_str().context("the GitHub answer has no login")?;
    let mut prs: Vec<ReviewPr> = Vec::new();
    for search in ["requested", "reviewed"] {
        for node in data[search]["nodes"].as_array().map(Vec::as_slice).unwrap_or_default() {
            let Some(pr) = parse_pr(node, me) else {
                continue;
            };
            if !prs.iter().any(|known| known.number == pr.number) {
                prs.push(pr);
            }
        }
    }
    Ok(prs)
}

fn nodes(value: &Value) -> &[Value] {
    value["nodes"].as_array().map(Vec::as_slice).unwrap_or_default()
}

fn text(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_string()
}

fn count(value: &Value) -> u32 {
    value.as_u64().and_then(|number| u32::try_from(number).ok()).unwrap_or_default()
}

fn parse_pr(node: &Value, me: &str) -> Option<ReviewPr> {
    let number = count(&node["number"]);
    if number == 0 {
        return None;
    }
    let requested_logins: Vec<String> = nodes(&node["reviewRequests"])
        .iter()
        .filter_map(|request| request["requestedReviewer"]["login"].as_str().map(str::to_string))
        .collect();
    let requested = requested_logins.iter().any(|login| login == me);
    let requested_at = nodes(&node["timelineItems"])
        .iter()
        .filter(|event| event["requestedReviewer"]["login"].as_str() == Some(me))
        .filter_map(|event| event["createdAt"].as_str())
        .max()
        .map(str::to_string)
        .filter(|_| requested);
    let reviews = nodes(&node["latestReviews"]);
    let my_last_review_at = reviews
        .iter()
        .filter(|review| review["author"]["login"].as_str() == Some(me))
        .filter_map(|review| review["submittedAt"].as_str())
        .max()
        .map(str::to_string);
    let commits = nodes(&node["commits"]);
    let commits_since_review = my_last_review_at.as_deref().map_or(0, |reviewed| {
        let newer = commits
            .iter()
            .filter(|commit| commit["commit"]["committedDate"].as_str().is_some_and(|at| at > reviewed))
            .count();
        u32::try_from(newer).unwrap_or(u32::MAX)
    });
    let checks = match commits.last().map(|commit| &commit["commit"]["statusCheckRollup"]["state"]) {
        Some(Value::String(state)) => match state.as_str() {
            "SUCCESS" => Checks::Passing,
            "FAILURE" | "ERROR" => Checks::Failing,
            _ => Checks::Pending,
        },
        _ => Checks::None,
    };
    let label = |login: &str| if login == me { "you".to_string() } else { login.to_string() };
    let mut reviewers: Vec<String> = nodes(&node["reviewRequests"])
        .iter()
        .filter_map(|request| {
            let reviewer = &request["requestedReviewer"];
            reviewer["login"].as_str().or_else(|| reviewer["name"].as_str())
        })
        .map(|login| format!("{} (requested)", label(login)))
        .collect();
    for review in reviews {
        let login = review["author"]["login"].as_str().unwrap_or_default();
        if login.is_empty() || requested_logins.iter().any(|requested| requested == login) {
            continue;
        }
        let state = review["state"].as_str().unwrap_or_default().to_lowercase().replace('_', " ");
        reviewers.push(format!("{} ({state})", label(login)));
    }
    let title = text(&node["title"]);
    let head_ref = text(&node["headRefName"]);
    Some(ReviewPr {
        number,
        keys: linear_keys(&head_ref, &title, node["body"].as_str().unwrap_or_default()),
        title,
        url: text(&node["url"]),
        author: text(&node["author"]["login"]),
        head_ref,
        head_oid: text(&node["headRefOid"]),
        additions: count(&node["additions"]),
        deletions: count(&node["deletions"]),
        checks,
        requested,
        requested_at,
        my_last_review_at,
        commits_since_review,
        in_merge_queue: !node["mergeQueueEntry"].is_null() || !node["autoMergeRequest"].is_null(),
        updated_at: text(&node["updatedAt"]),
        reviewers,
    })
}

/// Linear keys in priority order: the branch, then the title, then the body.
pub fn linear_keys(branch: &str, title: &str, body: &str) -> Vec<String> {
    let mut keys: Vec<String> = issue_key_from_branch(branch).into_iter().collect();
    for text in [title, body] {
        for key in keys_in(text) {
            if !keys.contains(&key) {
                keys.push(key);
            }
        }
    }
    keys
}

/// Words like `CONTEXT-430`: letters and digits that start with a letter,
/// a dash, and up to six digits, with no letter or digit around them.
fn keys_in(text: &str) -> Vec<String> {
    let characters: Vec<char> = text.chars().collect();
    let mut keys = Vec::new();
    let mut index = 0;
    while index < characters.len() {
        let starts_word = index == 0 || !characters[index - 1].is_ascii_alphanumeric();
        if !starts_word || !characters[index].is_ascii_alphabetic() {
            index += 1;
            continue;
        }
        let mut end = index;
        while end < characters.len() && characters[end].is_ascii_alphanumeric() {
            end += 1;
        }
        if characters.get(end) == Some(&'-') {
            let digits_start = end + 1;
            let mut digits_end = digits_start;
            while digits_end < characters.len() && characters[digits_end].is_ascii_digit() {
                digits_end += 1;
            }
            let digits = digits_end - digits_start;
            let ends_word = characters.get(digits_end).is_none_or(|next| !next.is_ascii_alphanumeric());
            if (1..=6).contains(&digits) && ends_word {
                let team: String = characters[index..end].iter().collect();
                let number: String = characters[digits_start..digits_end].iter().collect();
                keys.push(format!("{}-{number}", team.to_uppercase()));
            }
            index = digits_end.max(end + 1);
        } else {
            index = end;
        }
    }
    keys
}

/// A row of Up next for review PRs: one Linear issue and its PRs, or one PR
/// with no issue.
#[derive(Clone, Debug, PartialEq)]
pub struct ReviewRow {
    /// The issue key, or `PR #<number>`.
    pub id: String,
    pub issue: Option<IssueSummary>,
    /// The issue is assigned to me.
    pub own_issue: bool,
    pub prs: Vec<ReviewPr>,
    pub worktree: Option<String>,
}

impl ReviewRow {
    pub fn re_requested(&self) -> bool {
        self.prs.iter().any(ReviewPr::re_requested)
    }

    pub fn requested(&self) -> bool {
        self.prs.iter().any(|pr| pr.requested)
    }

    pub fn title(&self) -> String {
        match &self.issue {
            Some(issue) => issue.title.clone(),
            None => display_title(self.prs.first().map(|pr| pr.title.as_str()).unwrap_or_default()),
        }
    }

    /// The oldest open request of the row.
    fn oldest_request(&self) -> Option<&str> {
        self.prs.iter().filter(|pr| pr.requested).filter_map(|pr| pr.requested_at.as_deref()).min()
    }

    fn newest_update(&self) -> &str {
        self.prs.iter().map(|pr| pr.updated_at.as_str()).max().unwrap_or_default()
    }

    /// The tag of a row in "Reviewed, waiting on author".
    pub fn waiting_tag(&self) -> String {
        if self.prs.iter().any(|pr| pr.in_merge_queue) {
            return "In merge queue".to_string();
        }
        format!("Waiting on {}", self.prs.first().map(|pr| pr.author.as_str()).unwrap_or("author"))
    }
}

/// Drops the conventional-commit prefix and the changelog marker.
pub fn display_title(title: &str) -> String {
    let mut short = title.trim();
    if let Some((prefix, rest)) = short.split_once(':') {
        let kind = prefix.split('(').next().unwrap_or_default().trim_end_matches('!');
        if !kind.is_empty() && kind.chars().all(|character| character.is_ascii_alphabetic()) && !prefix.contains(' ') {
            short = rest.trim();
        }
    }
    let short = short.strip_suffix("(no-changelog)").unwrap_or(short).trim();
    let mut characters = short.chars();
    match characters.next() {
        Some(first) => first.to_uppercase().chain(characters).collect(),
        None => title.to_string(),
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ReviewView {
    /// Re-requests first, then the oldest request first.
    pub requested: Vec<ReviewRow>,
    /// Rows I reviewed, with no open request. The newest activity first.
    pub waiting: Vec<ReviewRow>,
}

impl ReviewView {
    /// The keys of my own issues that sit in Review requested, so their
    /// status group leaves them out.
    pub fn own_keys(&self) -> Vec<String> {
        self.requested.iter().filter(|row| row.own_issue).map(|row| row.id.clone()).collect()
    }
}

/// Joins the review PRs with the issues and the worktrees.
///
/// `hidden` maps a PR number to the request time it was hidden at. The PR
/// stays hidden until GitHub asks again with a newer request.
/// `review_folder_of` tells whether the review folder named like a worktree
/// belongs to the PR.
pub fn build_review_view(
    prs: &[ReviewPr],
    others: &[IssueSummary],
    mine: &[IssueRow],
    worktrees: &[Meta],
    hidden: &BTreeMap<u32, Option<String>>,
    review_folder_of: &dyn Fn(&str, u32) -> bool,
) -> ReviewView {
    let mut rows: Vec<ReviewRow> = Vec::new();
    for pr in prs {
        if hidden.get(&pr.number).is_some_and(|at| *at == pr.requested_at) {
            continue;
        }
        let own = pr.keys.iter().find_map(|key| mine.iter().find(|row| &row.issue.identifier == key));
        let other = || pr.keys.iter().find_map(|key| others.iter().find(|issue| &issue.identifier == key));
        let (id, issue, own_issue, issue_worktree) = match (own, other()) {
            (Some(row), _) => (row.issue.identifier.clone(), Some(row.issue.clone()), true, row.worktree.clone()),
            (None, Some(issue)) => (issue.identifier.clone(), Some(issue.clone()), false, None),
            (None, None) => (format!("PR #{}", pr.number), None, false, None),
        };
        let worktree = issue_worktree.or_else(|| {
            worktrees
                .iter()
                .find(|meta| meta.branch == pr.head_ref)
                .or_else(|| worktrees.iter().find(|meta| meta.name == format!("pr-{}", pr.number)))
                .or_else(|| worktrees.iter().find(|meta| review_folder_of(&meta.name, pr.number)))
                .map(|meta| meta.name.clone())
        });
        match rows.iter_mut().find(|row| row.id == id) {
            Some(row) => {
                row.prs.push(pr.clone());
                if row.worktree.is_none() {
                    row.worktree = worktree;
                }
            }
            None => rows.push(ReviewRow {
                id,
                issue,
                own_issue,
                prs: vec![pr.clone()],
                worktree,
            }),
        }
    }
    let (mut requested, rest): (Vec<_>, Vec<_>) = rows.into_iter().partition(ReviewRow::requested);
    // After my review, my own issue goes back to its status group.
    let mut waiting: Vec<ReviewRow> = rest
        .into_iter()
        .filter(|row| !row.own_issue && row.prs.iter().any(|pr| pr.my_last_review_at.is_some()))
        .collect();
    requested.sort_by(|left, right| {
        right
            .re_requested()
            .cmp(&left.re_requested())
            .then_with(|| left.oldest_request().cmp(&right.oldest_request()))
    });
    waiting.sort_by(|left, right| right.newest_update().cmp(left.newest_update()));
    ReviewView { requested, waiting }
}

impl Linear {
    /// The issues with these keys, from any team. Keys that name no issue
    /// give nothing.
    pub fn issues_by_keys(&self, keys: &[String]) -> Result<Vec<IssueSummary>> {
        let filters: Vec<Value> = keys
            .iter()
            .filter_map(|key| {
                let (team, number) = key.split_once('-')?;
                let number: u64 = number.parse().ok()?;
                // Linear joins two fields of one `or` branch with "or", so
                // each branch needs its own `and`.
                Some(json!({ "and": [{ "team": { "key": { "eq": team } } }, { "number": { "eq": number } }] }))
            })
            .collect();
        if filters.is_empty() {
            return Ok(Vec::new());
        }
        let data = self.query(
            &format!(
                "query($filter: IssueFilter) {{ issues(first: 100, filter: $filter) {{ nodes {{ {} }} }} }}",
                crate::linear::ISSUE_FIELDS
            ),
            json!({ "filter": { "or": filters } }),
        )?;
        Ok(data["issues"]["nodes"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default()
            .iter()
            .map(crate::linear::issue_summary)
            .collect())
    }
}

/// The title to show for each worktree, by worktree name: the title of its
/// Linear issue, else the title of the PR on its branch.
pub fn worktree_titles(
    worktrees: &[Meta],
    issues: &[IssueSummary],
    prs: &[ReviewPr],
) -> BTreeMap<String, String> {
    worktrees
        .iter()
        .filter_map(|worktree| {
            let issue_title = worktree
                .issue
                .clone()
                .or_else(|| issue_key_from_branch(&worktree.branch))
                .and_then(|key| issues.iter().find(|issue| issue.identifier == key))
                .map(|issue| issue.title.clone());
            let pr_title = || {
                prs.iter()
                    .find(|pr| {
                        pr.head_ref == worktree.branch
                            || worktree.name == format!("pr-{}", pr.number)
                    })
                    .map(|pr| display_title(&pr.title))
            };
            let title = issue_title.or_else(pr_title)?;
            Some((worktree.name.clone(), title))
        })
        .collect()
}

/// `worktree_titles` from the worktrees on disk and the Linear and review
/// caches, by worktree folder.
pub fn load_worktree_titles(settings: &crate::settings::Settings) -> Vec<(PathBuf, String)> {
    let worktrees = crate::store::Store::new(settings.wt_home.clone())
        .list()
        .unwrap_or_default();
    let mut issues = crate::linear::read_cache(&settings.wt_home);
    let prs = match read_cache(&settings.wt_home) {
        Some(cache) => {
            issues.extend(cache.issues);
            cache.prs
        }
        None => Vec::new(),
    };
    worktree_titles(&worktrees, &issues, &prs)
        .into_iter()
        .map(|(name, title)| (settings.worktree_dir(&name), title))
        .collect()
}

/// Saves the PR of the worktree whose checkout is `checkout` in its
/// `meta.json`. Returns whether the file changed: a folder that is not the
/// checkout of a worktree, or a PR that is saved already, writes nothing.
pub fn save_worktree_pr(checkout: &Path, pr: &crate::model::SavedPr) -> Result<bool> {
    let Some(meta_path) = checkout.parent().map(|folder| folder.join("meta.json")) else {
        return Ok(false);
    };
    if !meta_path.is_file() {
        return Ok(false);
    }
    let mut meta = crate::store::read_meta(&meta_path)?;
    if meta.pr.as_ref() == Some(pr) {
        return Ok(false);
    }
    meta.pr = Some(pr.clone());
    crate::store::write_atomic(&meta_path, &(serde_json::to_string_pretty(&meta)? + "\n"))?;
    Ok(true)
}

/// The saved PR of each worktree, by worktree folder, with the title as
/// lists show it.
pub fn load_worktree_prs(settings: &crate::settings::Settings) -> Vec<(PathBuf, crate::model::SavedPr)> {
    crate::store::Store::new(settings.wt_home.clone())
        .list()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|meta| {
            let pr = meta.pr?;
            let saved = crate::model::SavedPr {
                number: pr.number,
                title: display_title(&pr.title),
            };
            Some((settings.worktree_dir(&meta.name), saved))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::linear::FakeTransport;
    use pretty_assertions::assert_eq;

    fn pr(number: u32) -> ReviewPr {
        ReviewPr {
            number,
            title: format!("feat: PR {number}"),
            url: format!("https://github.com/n8n-io/n8n/pull/{number}"),
            author: "alex".to_string(),
            head_ref: format!("alex/branch-{number}"),
            head_oid: "abc".to_string(),
            additions: 10,
            deletions: 2,
            checks: Checks::Passing,
            keys: Vec::new(),
            requested: true,
            requested_at: Some("2026-11-10T10:00:00Z".to_string()),
            my_last_review_at: None,
            commits_since_review: 0,
            in_merge_queue: false,
            updated_at: "2026-11-10T10:00:00Z".to_string(),
            reviewers: Vec::new(),
        }
    }

    fn issue(key: &str) -> IssueSummary {
        IssueSummary {
            identifier: key.to_string(),
            title: format!("Issue {key}"),
            status: "In Progress".to_string(),
            status_type: "started".to_string(),
            project: None,
            url: String::new(),
            branch_name: None,
            assignee: None,
            priority: 0,
            team: None,
        }
    }

    fn meta(name: &str, branch: &str) -> Meta {
        Meta::new(name, 1, branch, "master", "/repo")
    }

    fn view(prs: &[ReviewPr], others: &[IssueSummary], mine: &[IssueRow], worktrees: &[Meta]) -> ReviewView {
        build_review_view(prs, others, mine, worktrees, &BTreeMap::new(), &|_, _| false)
    }

    fn ids(rows: &[ReviewRow]) -> Vec<&str> {
        rows.iter().map(|row| row.id.as_str()).collect()
    }

    #[test]
    fn a_worktree_shows_its_issue_title_then_its_pr_title() {
        let mut keyed = meta("context-430", "roman/some-branch");
        keyed.issue = Some("CONTEXT-430".to_string());
        let worktrees = [
            keyed,
            meta("ado-12", "roman/ado-12-faster-list"),
            meta("pr-44017", "alex/unrelated"),
            meta("review-head", "alex/branch-43846"),
            meta("scratch", "roman/scratch"),
        ];
        let issues = [issue("CONTEXT-430"), issue("ADO-12")];
        let mut first = pr(44017);
        first.title = "fix(core): Stop the crash (no-changelog)".to_string();
        let titles = worktree_titles(&worktrees, &issues, &[first, pr(43846)]);
        assert_eq!(
            titles,
            BTreeMap::from([
                ("ado-12".to_string(), "Issue ADO-12".to_string()),
                ("context-430".to_string(), "Issue CONTEXT-430".to_string()),
                ("pr-44017".to_string(), "Stop the crash".to_string()),
                ("review-head".to_string(), "PR 43846".to_string()),
            ])
        );
    }

    #[test]
    fn finds_linear_keys_in_branch_then_title_then_body() {
        assert_eq!(
            linear_keys("alex/context-441-connect", "feat: Thing (ADO-12)", "Fixes CONTEXT-441 and context-9. Not UTF8-x or a-1b."),
            vec!["CONTEXT-441", "ADO-12", "CONTEXT-9"]
        );
        assert_eq!(linear_keys("cat-bot/run-43863207955-1", "feat: Import skills", "Closes https://linear.app/n8n/issue/CONTEXT-430/import"), vec!["CONTEXT-430"]);
    }

    #[test]
    fn reads_the_github_answer() {
        let answer = json!({ "data": {
            "viewer": { "login": "me" },
            "requested": { "nodes": [{
                "number": 44017, "title": "feat: Import skills", "url": "u", "body": "CONTEXT-430",
                "updatedAt": "2026-11-16T10:00:00Z", "headRefName": "cat-bot/run-43863207955-1", "headRefOid": "def",
                "additions": 412, "deletions": 86, "author": { "login": "n8n-cat-bot" },
                "autoMergeRequest": null, "mergeQueueEntry": null,
                "reviewRequests": { "nodes": [
                    { "requestedReviewer": { "name": "migrations-review" } },
                    { "requestedReviewer": { "login": "me" } }
                ] },
                "latestReviews": { "nodes": [
                    { "author": { "login": "me" }, "state": "CHANGES_REQUESTED", "submittedAt": "2026-11-14T10:00:00Z" },
                    { "author": { "login": "kim" }, "state": "APPROVED", "submittedAt": "2026-11-15T10:00:00Z" }
                ] },
                "timelineItems": { "nodes": [
                    { "createdAt": "2026-11-13T10:00:00Z", "requestedReviewer": { "login": "me" } },
                    { "createdAt": "2026-11-16T08:00:00Z", "requestedReviewer": { "login": "me" } },
                    { "createdAt": "2026-11-16T09:00:00Z", "requestedReviewer": { "name": "migrations-review" } }
                ] },
                "commits": { "nodes": [
                    { "commit": { "committedDate": "2026-11-13T10:00:00Z", "statusCheckRollup": null } },
                    { "commit": { "committedDate": "2026-11-15T10:00:00Z", "statusCheckRollup": null } },
                    { "commit": { "committedDate": "2026-11-16T07:00:00Z", "statusCheckRollup": { "state": "FAILURE" } } }
                ] }
            }] },
            "reviewed": { "nodes": [{ "number": 44017 }] }
        } });
        let prs = parse_reviews(&answer).unwrap();
        assert_eq!(prs.len(), 1);
        let pr = &prs[0];
        assert_eq!(pr.keys, vec!["CONTEXT-430"]);
        assert!(pr.requested);
        assert!(pr.re_requested());
        assert_eq!(pr.requested_at.as_deref(), Some("2026-11-16T08:00:00Z"));
        assert_eq!(pr.commits_since_review, 2);
        assert_eq!(pr.checks, Checks::Failing);
        assert_eq!(pr.reviewers, vec!["migrations-review (requested)", "you (requested)", "kim (approved)"]);
    }

    #[test]
    fn a_team_request_is_not_a_request_to_me() {
        let answer = json!({ "data": { "viewer": { "login": "me" }, "requested": { "nodes": [] }, "reviewed": { "nodes": [{
            "number": 5, "title": "t", "headRefName": "b",
            "reviewRequests": { "nodes": [{ "requestedReviewer": { "name": "core" } }] },
            "latestReviews": { "nodes": [{ "author": { "login": "me" }, "state": "COMMENTED", "submittedAt": "2026-11-14T10:00:00Z" }] }
        }] } } });
        let prs = parse_reviews(&answer).unwrap();
        assert!(!prs[0].requested);
        assert_eq!(prs[0].requested_at, None);
    }

    #[test]
    fn prs_of_one_issue_share_a_row_and_a_pr_with_no_issue_is_its_own_row() {
        let mut first = pr(1);
        first.keys = vec!["CONTEXT-1".to_string()];
        let mut second = pr(2);
        second.keys = vec!["CONTEXT-1".to_string()];
        let mut lone = pr(3);
        lone.title = "chore(deps): Bump vite to 6.3 (no-changelog)".to_string();
        let view = view(&[first, second, lone], &[issue("CONTEXT-1")], &[], &[]);
        assert_eq!(ids(&view.requested), vec!["CONTEXT-1", "PR #3"]);
        assert_eq!(view.requested[0].prs.len(), 2);
        assert_eq!(view.requested[0].title(), "Issue CONTEXT-1");
        assert_eq!(view.requested[1].title(), "Bump vite to 6.3");
    }

    #[test]
    fn re_requests_come_first_then_the_oldest_request() {
        let mut new = pr(1);
        new.requested_at = Some("2026-11-16T10:00:00Z".to_string());
        let mut old = pr(2);
        old.requested_at = Some("2026-11-10T10:00:00Z".to_string());
        let mut again = pr(3);
        again.requested_at = Some("2026-11-16T12:00:00Z".to_string());
        again.my_last_review_at = Some("2026-11-12T10:00:00Z".to_string());
        let view = view(&[new, old, again], &[], &[], &[]);
        assert_eq!(ids(&view.requested), vec!["PR #3", "PR #2", "PR #1"]);
    }

    #[test]
    fn a_reviewed_pr_waits_on_the_author_and_my_own_issue_goes_back() {
        let mut reviewed = pr(1);
        reviewed.requested = false;
        reviewed.requested_at = None;
        reviewed.my_last_review_at = Some("2026-11-12T10:00:00Z".to_string());
        reviewed.updated_at = "2026-11-12T10:00:00Z".to_string();
        let mut queued = reviewed.clone();
        queued.number = 2;
        queued.in_merge_queue = true;
        queued.updated_at = "2026-11-15T10:00:00Z".to_string();
        let mut on_mine = reviewed.clone();
        on_mine.number = 3;
        on_mine.keys = vec!["CONTEXT-9".to_string()];
        let mine = IssueRow { issue: issue("CONTEXT-9"), worktree: None, setup: None, setup_progress: None };
        let view = view(&[reviewed, queued, on_mine], &[], &[mine], &[]);
        assert!(view.requested.is_empty());
        assert_eq!(ids(&view.waiting), vec!["PR #2", "PR #1"]);
        assert_eq!(view.waiting[0].waiting_tag(), "In merge queue");
        assert_eq!(view.waiting[1].waiting_tag(), "Waiting on alex");
    }

    #[test]
    fn a_pr_on_my_own_issue_moves_the_issue_into_review_requested() {
        let mut on_mine = pr(1);
        on_mine.keys = vec!["CONTEXT-9".to_string()];
        let mine = IssueRow {
            issue: issue("CONTEXT-9"),
            worktree: Some("context-9".to_string()),
            setup: None,
            setup_progress: None,
        };
        let view = view(&[on_mine], &[], &[mine], &[]);
        assert_eq!(ids(&view.requested), vec!["CONTEXT-9"]);
        assert!(view.requested[0].own_issue);
        assert_eq!(view.requested[0].worktree.as_deref(), Some("context-9"));
        assert_eq!(view.own_keys(), vec!["CONTEXT-9"]);
    }

    #[test]
    fn a_worktree_joins_by_head_branch_then_old_name_then_review_folder() {
        let by_branch = pr(1);
        let by_name = pr(2);
        let by_folder = pr(3);
        let worktrees = [
            meta("context-1", "alex/branch-1"),
            meta("pr-2", "something"),
            meta("context-3", "other"),
        ];
        let view = build_review_view(
            &[by_branch, by_name, by_folder],
            &[],
            &[],
            &worktrees,
            &BTreeMap::new(),
            &|name, number| name == "context-3" && number == 3,
        );
        let worktrees: Vec<Option<&str>> = view.requested.iter().map(|row| row.worktree.as_deref()).collect();
        assert_eq!(worktrees, vec![Some("context-1"), Some("pr-2"), Some("context-3")]);
    }

    #[test]
    fn a_hidden_pr_comes_back_on_a_new_request() {
        let hidden_pr = pr(1);
        let hidden = BTreeMap::from([(1, hidden_pr.requested_at.clone())]);
        let none = build_review_view(std::slice::from_ref(&hidden_pr), &[], &[], &[], &hidden, &|_, _| false);
        assert!(none.requested.is_empty() && none.waiting.is_empty());
        let mut again = hidden_pr;
        again.requested_at = Some("2026-11-17T10:00:00Z".to_string());
        let back = build_review_view(&[again], &[], &[], &[], &hidden, &|_, _| false);
        assert_eq!(ids(&back.requested), vec!["PR #1"]);
    }

    #[test]
    fn asks_linear_for_the_issues_by_team_and_number() {
        let transport = FakeTransport::with_answers([r#"{"data":{"issues":{"nodes":[{"identifier":"ADO-12","title":"T","url":"u","state":{"name":"Todo","type":"unstarted"},"team":{"name":"Workflow Engine"},"priority":0}]}}}"#]);
        let linear = Linear::new(Box::new(transport.clone()));
        let issues = linear.issues_by_keys(&["ADO-12".to_string(), "UTF-8".to_string()]).unwrap();
        assert_eq!(issues[0].identifier, "ADO-12");
        assert_eq!(issues[0].team.as_deref(), Some("Workflow Engine"));
        let request = &transport.requests()[0];
        assert!(request.contains(r#"{"and":[{"team":{"key":{"eq":"ADO"}}},{"number":{"eq":12}}]}"#), "{request}");
    }
}

//! PR helpers of the Review panel: the labels and preview of a PR, PR
//! comments through `gh`, and the Linear issue of a worktree.
//!
//! - Each flag of a preview is a `flag:<key>` label on the PR (`=false` and
//!   `=<variant>` also work). The `cloud-preview` label starts a preview.
//! - The n8n-assistant comment that starts with `<!-- pr-preview -->` has the
//!   URL of the preview and the flags that it runs with.

use anyhow::{Context as _, Result};
use serde::Deserialize;
use std::{
    collections::BTreeSet,
    path::Path,
    process::Command,
};

pub const PREVIEW_LABEL: &str = "cloud-preview";
const FLAG_PREFIX: &str = "flag:";
const PREVIEW_MARKER: &str = "<!-- pr-preview -->";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PrTools {
    pub labels: Vec<String>,
    pub preview: Option<Preview>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Preview {
    pub url: String,
    /// The flags that the running preview has on.
    pub flags: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FlagState {
    /// The label is on the PR and the preview runs with the flag.
    InPreview,
    /// The label is on the PR, but the preview does not have it yet.
    Pending,
    /// The label is on the PR and no preview runs.
    NoPreview,
}

/// The flag key of a `flag:<key>`, `flag:<key>=false` or `flag:<key>=<variant>` label.
pub fn flag_of(label: &str) -> Option<&str> {
    let rest = label.strip_prefix(FLAG_PREFIX)?;
    rest.split('=').next().filter(|key| !key.is_empty())
}

impl PrTools {
    pub fn has_preview(&self) -> bool {
        self.preview.is_some() || self.labels.iter().any(|label| label == PREVIEW_LABEL)
    }

    pub fn flag_labels(&self) -> Vec<(String, FlagState)> {
        self.labels
            .iter()
            .filter_map(|label| {
                let key = flag_of(label)?;
                let state = match &self.preview {
                    Some(preview) if preview.flags.iter().any(|flag| flag == key) => FlagState::InPreview,
                    Some(_) => FlagState::Pending,
                    None => FlagState::NoPreview,
                };
                Some((label.clone(), state))
            })
            .collect()
    }

    /// The labels to add and remove so that the PR has a preview with
    /// exactly `picked` flags. A running preview picks up label changes by
    /// itself, so it needs no new `cloud-preview`.
    pub fn label_change(&self, picked: &[String]) -> LabelChange {
        let current: BTreeSet<&str> = self.labels.iter().filter_map(|label| flag_of(label)).collect();
        let mut add: Vec<String> = Vec::new();
        if !self.has_preview() {
            add.push(PREVIEW_LABEL.to_string());
        }
        add.extend(
            picked
                .iter()
                .filter(|flag| !current.contains(flag_of(&format!("{FLAG_PREFIX}{flag}")).unwrap_or(flag)))
                .map(|flag| format!("{FLAG_PREFIX}{flag}")),
        );
        let picked_keys: BTreeSet<&str> = picked.iter().map(|flag| flag.split('=').next().unwrap_or(flag)).collect();
        let remove = self
            .labels
            .iter()
            .filter(|label| flag_of(label).is_some_and(|key| !picked_keys.contains(key)))
            .cloned()
            .collect();
        LabelChange { add, remove }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct LabelChange {
    pub add: Vec<String>,
    pub remove: Vec<String>,
}

impl LabelChange {
    pub fn is_empty(&self) -> bool {
        self.add.is_empty() && self.remove.is_empty()
    }
}

/// Reads the preview comment: the URL row and the JSON of the Flags row.
pub fn parse_preview(body: &str) -> Option<Preview> {
    if !body.starts_with(PREVIEW_MARKER) {
        return None;
    }
    let row = |name: &str| {
        body.lines().find_map(|line| {
            let cells: Vec<&str> = line.split('|').map(str::trim).collect();
            (cells.len() >= 3 && cells[1] == name).then(|| cells[2].to_string())
        })
    };
    let url = row("URL").filter(|url| url.starts_with("https://"))?;
    let flags = row("Flags")
        .map(|cell| cell.trim_matches('`').to_string())
        .and_then(|json| serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(&json).ok())
        .map(|map| {
            map.into_iter()
                .filter(|(_, value)| value != &serde_json::Value::Bool(false))
                .map(|(key, _)| key)
                .collect()
        })
        .unwrap_or_default();
    Some(Preview { url, flags })
}

#[derive(Deserialize)]
struct GhPr {
    #[serde(default)]
    labels: Vec<GhLabel>,
    #[serde(default)]
    comments: Vec<GhComment>,
}

#[derive(Deserialize)]
struct GhLabel {
    name: String,
}

#[derive(Deserialize)]
struct GhComment {
    #[serde(default)]
    author: Option<GhAuthor>,
    #[serde(default)]
    body: String,
}

#[derive(Deserialize)]
struct GhAuthor {
    login: String,
}

#[allow(clippy::disallowed_methods, reason = "synchronous Zed8 review helper, called from background work")]
fn gh(root: &Path, args: &[&str]) -> Result<String> {
    let output = Command::new("gh").current_dir(root).args(args).output().context("run gh")?;
    anyhow::ensure!(
        output.status.success(),
        "gh {}: {}",
        args.first().copied().unwrap_or_default(),
        String::from_utf8_lossy(&output.stderr).trim()
    );
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// Posts `body_file` as a comment on the PR, with `attachments` uploaded
/// by `gh pr comment --attach` (gh 2.99 or newer). Returns the comment URL.
pub fn post_pr_comment(root: &Path, pr: u64, body_file: &Path, attachments: &[std::path::PathBuf]) -> Result<String> {
    let mut args = vec!["pr".to_string(), "comment".to_string(), pr.to_string(), "--body-file".to_string()];
    args.push(body_file.display().to_string());
    for attachment in attachments {
        args.push("--attach".to_string());
        args.push(attachment.display().to_string());
    }
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match gh(root, &args) {
        Ok(output) => Ok(output.trim().to_string()),
        Err(error) if error.to_string().contains("unknown flag: --attach") => Err(anyhow::anyhow!(
            "This gh is too old to attach screenshots. Update gh to 2.99 or newer."
        )),
        Err(error) => Err(error),
    }
}

/// The labels and the preview of the PR, from `gh`.
pub fn fetch_pr_tools(root: &Path, pr: u64) -> Result<PrTools> {
    let json = gh(root, &["pr", "view", &pr.to_string(), "--json", "labels,comments"])?;
    let pr: GhPr = serde_json::from_str(&json)?;
    let preview = pr
        .comments
        .iter()
        .filter(|comment| comment.author.as_ref().is_some_and(|author| author.login.starts_with("n8n-assistant")))
        .filter_map(|comment| parse_preview(&comment.body))
        .next_back();
    Ok(PrTools {
        labels: pr.labels.into_iter().map(|label| label.name).collect(),
        preview,
    })
}

/// The Linear workspace of the issue links.
const LINEAR_WORKSPACE: &str = "n8n";

pub fn linear_issue_url(key: &str) -> String {
    format!("https://linear.app/{LINEAR_WORKSPACE}/issue/{key}")
}

/// The Linear issue of the worktree: the `issue` field of its `meta.json`,
/// else the key in the branch name, else a key in the PR title, else a key
/// that the PR body links or closes. The same order as
/// `n8n-worktree-manager context`, plus the title and the body for a PR
/// whose branch has no key.
pub fn linear_issue(
    root: Option<&Path>,
    branch: Option<&str>,
    pr_title: Option<&str>,
    pr_body: Option<&str>,
) -> Option<String> {
    let from_meta = root
        .and_then(|root| root.parent())
        .and_then(|dir| std::fs::read(dir.join("meta.json")).ok())
        .and_then(|text| serde_json::from_slice::<serde_json::Value>(&text).ok())
        .and_then(|meta| meta.get("issue")?.as_str().map(str::to_string));
    from_meta
        .or_else(|| branch.and_then(n8n_worktree_manager::linear::issue_key_from_branch))
        .or_else(|| words(pr_title?).find_map(n8n_worktree_manager::linear::issue_key_from_branch))
        .or_else(|| issue_in_body(pr_body?))
}

fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|character: char| !character.is_ascii_alphanumeric() && character != '-')
        .filter(|word| !word.is_empty())
}

/// Words that Linear's GitHub integration reads as "this PR is about the issue".
const CLOSING_WORDS: &[&str] = &[
    "close", "closes", "closed", "fix", "fixes", "fixed", "resolve", "resolves", "resolved", "ref", "refs",
];

/// A body mentions many words that look like keys, such as `UTF-8`, so only
/// a Linear link or a key after a closing word counts.
fn issue_in_body(body: &str) -> Option<String> {
    let linked = body.split("linear.app/").skip(1).find_map(|rest| {
        let mut parts = rest.split('/');
        parts.next()?;
        if parts.next()? != "issue" {
            return None;
        }
        words(parts.next()?).next().and_then(n8n_worktree_manager::linear::issue_key_from_branch)
    });
    linked.or_else(|| {
        let words: Vec<&str> = words(body).collect();
        words.windows(2).find_map(|pair| {
            CLOSING_WORDS
                .contains(&pair[0].to_ascii_lowercase().as_str())
                .then(|| n8n_worktree_manager::linear::issue_key_from_branch(pair[1]))
                .flatten()
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_linear_issue_comes_from_meta_then_the_branch_then_the_pr_title() {
        let home = tempfile::tempdir().expect("temp dir");
        let root = home.path().join("context-429").join("n8n");
        std::fs::create_dir_all(&root).expect("checkout");
        let title = Some("feat(core): Review updates (CONTEXT-431)");

        assert_eq!(
            linear_issue(Some(&root), Some("cat-bot/run-43401128653-1"), title, None).as_deref(),
            Some("CONTEXT-431")
        );
        assert_eq!(
            linear_issue(Some(&root), Some("context-428-show-each-source"), title, None).as_deref(),
            Some("CONTEXT-428")
        );
        std::fs::write(root.parent().expect("dir").join("meta.json"), r#"{"issue":"CONTEXT-429"}"#)
            .expect("meta");
        assert_eq!(
            linear_issue(Some(&root), Some("context-428-show-each-source"), title, None).as_deref(),
            Some("CONTEXT-429")
        );
        assert_eq!(linear_issue(None, Some("main"), Some("chore: Bump deps"), None), None);
    }

    #[test]
    fn the_pr_body_names_the_linear_issue_by_its_link_or_a_closing_word() {
        let issue = |body: &str| linear_issue(None, Some("main"), Some("chore: Bump deps"), Some(body));
        assert_eq!(
            issue("## Related tickets\n\nhttps://linear.app/n8n/issue/NODE-1234/fix-the-node\n").as_deref(),
            Some("NODE-1234")
        );
        assert_eq!(issue("Closes CONTEXT-431.").as_deref(), Some("CONTEXT-431"));
        assert_eq!(issue("fixes: ai-77").as_deref(), Some("AI-77"));
        assert_eq!(issue("Reads UTF-8 files and keeps round-1 data."), None);
        assert_eq!(issue(""), None);
        assert_eq!(
            linear_issue(None, Some("context-428-show-each-source"), None, Some("Closes CONTEXT-431")).as_deref(),
            Some("CONTEXT-428")
        );
    }

    #[test]
    fn reads_the_preview_comment() {
        let body = "<!-- pr-preview -->\n| Key | Value |\n|---|---|\n| URL | https://pr-1.app.n8n.cloud |\n| Flags | `{\"136_skill_sync\":true,\"old\":false,\"ab\":\"test\"}` |\n";
        let preview = parse_preview(body).unwrap();
        assert_eq!(preview.url, "https://pr-1.app.n8n.cloud");
        assert_eq!(preview.flags, vec!["136_skill_sync".to_string(), "ab".to_string()]);
        assert!(parse_preview("no marker").is_none());
    }

    #[test]
    fn flag_states_and_label_change() {
        let tools = PrTools {
            labels: vec!["flag:a".into(), "flag:b=test".into(), "bug".into()],
            preview: Some(Preview { url: "https://x".into(), flags: vec!["a".into()] }),
        };
        assert_eq!(
            tools.flag_labels(),
            vec![("flag:a".into(), FlagState::InPreview), ("flag:b=test".into(), FlagState::Pending)]
        );
        let change = tools.label_change(&["a".into(), "c".into()]);
        assert_eq!(change.add, vec!["flag:c".to_string()]);
        assert_eq!(change.remove, vec!["flag:b=test".to_string()]);

        let no_preview = PrTools { labels: vec![], preview: None };
        assert_eq!(no_preview.label_change(&["x".into()]).add, vec!["cloud-preview".to_string(), "flag:x".into()]);
    }

}

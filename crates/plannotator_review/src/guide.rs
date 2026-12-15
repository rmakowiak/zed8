//! Reads Plannotator's saved guided reviews from `~/.plannotator/guides/`.
//!
//! Each repo has a folder (for example `github.com__n8n-io__n8n`) with one
//! `<id>.json` envelope and one `<id>.patch` for each guide.

use anyhow::{Context as _, Result};
use serde::Deserialize;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct GuideEnvelope {
    #[serde(default)]
    pub saved_at: u64,
    #[serde(default)]
    pub head_sha: Option<String>,
    /// The agent that wrote the guide, such as `claude`.
    #[serde(default)]
    pub engine: Option<String>,
    #[serde(default)]
    pub review: Option<GuideReview>,
    pub guide: Guide,
    #[serde(default)]
    pub reviewed: Vec<bool>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct GuideReview {
    #[serde(default)]
    pub git_ref: Option<String>,
    /// The compare target, such as `origin/master`.
    #[serde(default)]
    pub base: Option<String>,
    #[serde(default)]
    pub source: Option<GuideSource>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct GuideSource {
    #[serde(default)]
    pub branch: Option<String>,
    #[serde(default)]
    pub head_sha: Option<String>,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Guide {
    pub title: String,
    #[serde(default)]
    pub intent: String,
    #[serde(default)]
    pub sections: Vec<GuideSection>,
    /// The visual of the whole PR, which `sdlc:guided-review` writes for Zed8.
    #[serde(default)]
    pub diagram: Option<Diagram>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct Diagram {
    /// The one sentence above the map that says where the change lives.
    #[serde(default)]
    pub summary: Option<String>,
    #[serde(default)]
    pub parts: Vec<DiagramPart>,
    #[serde(default)]
    pub links: Vec<DiagramLink>,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct DiagramPart {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub detail: Option<String>,
    /// `new`, `changed`, `removed`, `affected` or `used`. The older
    /// `existing` reads as `used` and `later` as `new`.
    #[serde(default)]
    pub kind: String,
    /// The layer row: `repo-tooling`, `editor-ui`, `api`, `services`,
    /// `engine` or `database`. Without it, the first file gives the row.
    #[serde(default)]
    pub layer: Option<String>,
    /// The short path that the box shows.
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub files: Vec<String>,
    /// The chapter that explains the part, from 1.
    #[serde(default)]
    pub chapter: Option<usize>,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DiagramLink {
    pub from: String,
    pub to: String,
    #[serde(default)]
    pub label: Option<String>,
    /// `flow` (the default) or `affects`.
    #[serde(default)]
    pub kind: Option<String>,
    /// Routes of `to` that `from` depends on and that are not a public contract.
    #[serde(default)]
    pub internal_routes: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct GuideSection {
    pub title: String,
    #[serde(default)]
    pub overview: String,
    #[serde(default)]
    pub diffs: Vec<GuideDiff>,
    /// The places of the chapter's files that the diff shows by default.
    #[serde(default)]
    pub picks: Vec<GuidePick>,
}

/// One of the guide's picks: lines of a file, with why to look there.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct GuidePick {
    pub file: String,
    pub line_start: u32,
    pub line_end: u32,
    #[serde(default)]
    pub heading: String,
    #[serde(default)]
    pub reason: String,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct GuideDiff {
    pub file: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub notes: Vec<GuideNote>,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct GuideNote {
    pub line_start: u32,
    pub line_end: u32,
    #[serde(default)]
    pub side: Option<String>,
    pub text: String,
    /// Set for a finding of the agent review, which is not part of a guide.
    #[serde(skip)]
    pub finding_id: Option<String>,
    /// The severity of an agent review finding: Critical, High, Medium, Low or Nit.
    #[serde(skip)]
    pub severity: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LoadedGuide {
    /// The file stem. A session knows it as `saved:<id>`.
    pub id: String,
    pub path: PathBuf,
    pub envelope: GuideEnvelope,
}

impl LoadedGuide {
    /// When the skill wrote the guide: Plannotator starts the file name
    /// with that time in milliseconds. None for a name without it.
    pub fn written_at(&self) -> Option<std::time::SystemTime> {
        let digits: String = self.id.chars().take_while(char::is_ascii_digit).collect();
        let millis: u64 = digits.parse().ok()?;
        std::time::UNIX_EPOCH.checked_add(std::time::Duration::from_millis(millis))
    }

    pub fn is_reviewed(&self, chapter: usize) -> bool {
        self.envelope.reviewed.get(chapter).copied().unwrap_or(false)
    }

    /// The reviewed flags with one entry for each chapter.
    pub fn reviewed_flags(&self) -> Vec<bool> {
        (0..self.envelope.guide.sections.len())
            .map(|chapter| self.is_reviewed(chapter))
            .collect()
    }
}

/// The newest saved guide made for `branch` or for the commit `head_sha`.
/// Plannotator keeps guides in one folder for each repository. A copy of
/// guides, such as the review fixtures, may keep them in `dir` itself.
pub fn find_guide(dir: &Path, branch: Option<&str>, head_sha: Option<&str>) -> Option<LoadedGuide> {
    let entries: Vec<PathBuf> = std::fs::read_dir(dir).ok()?.flatten().map(|entry| entry.path()).collect();
    let in_repo_dirs = entries
        .iter()
        .filter(|path| path.is_dir())
        .filter_map(|repo_dir| std::fs::read_dir(repo_dir).ok())
        .flatten()
        .flatten()
        .map(|entry| entry.path());
    entries
        .iter()
        .filter(|path| path.is_file())
        .cloned()
        .chain(in_repo_dirs)
        .filter_map(|path| {
            if path.extension()? != "json" {
                return None;
            }
            let envelope = serde_json::from_slice::<GuideEnvelope>(&std::fs::read(&path).ok()?).ok()?;
            let id = path.file_stem()?.to_str()?.to_string();
            Some(LoadedGuide { id, path, envelope })
        })
        .filter(|guide| matches(&guide.envelope, branch, head_sha))
        .max_by_key(|guide| guide.envelope.saved_at)
}

fn matches(envelope: &GuideEnvelope, branch: Option<&str>, head_sha: Option<&str>) -> bool {
    let review = envelope.review.clone().unwrap_or_default();
    let source = review.source.unwrap_or_default();
    let same_branch = branch.is_some_and(|branch| {
        source.branch.as_deref() == Some(branch)
            || review
                .git_ref
                .as_deref()
                .is_some_and(|git_ref| git_ref.split(':').next() == Some(branch))
    });
    let same_head = head_sha.is_some_and(|head| {
        envelope.head_sha.as_deref() == Some(head) || source.head_sha.as_deref() == Some(head)
    });
    same_branch || same_head
}

/// Writes the reviewed flags into the saved envelope. Other fields stay as they are.
pub fn write_reviewed(path: &Path, reviewed: &[bool]) -> Result<()> {
    let mut envelope: serde_json::Value =
        serde_json::from_slice(&std::fs::read(path).context("read guide")?)?;
    envelope["reviewed"] = serde_json::json!(reviewed);
    std::fs::write(path, serde_json::to_vec_pretty(&envelope)?)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_guide(dir: &Path, name: &str, branch: &str, saved_at: u64) {
        let json = serde_json::json!({
            "version": 1,
            "savedAt": saved_at,
            "headSha": "abc",
            "review": { "gitRef": format!("{branch}: A"), "source": { "kind": "local", "branch": branch } },
            "guide": {
                "title": format!("Guide {name}"),
                "intent": "Why",
                "sections": [
                    { "title": "One", "overview": "First", "diffs": [
                        { "file": "a.ts", "summary": "Adds a", "notes": [
                            { "lineStart": 3, "lineEnd": 5, "side": "new", "text": "Note" }
                        ] }
                    ] },
                    { "title": "Two", "overview": "Second", "diffs": [] }
                ]
            },
            "reviewed": [true]
        });
        std::fs::write(dir.join(format!("{name}.json")), json.to_string()).unwrap();
    }

    #[test]
    fn finds_newest_guide_for_branch_and_writes_reviewed() {
        let root = tempfile::tempdir().unwrap();
        let repo = root.path().join("github.com__acme__app");
        std::fs::create_dir(&repo).unwrap();
        write_guide(&repo, "old", "feature", 1);
        write_guide(&repo, "new", "feature", 2);
        write_guide(&repo, "other", "main", 3);

        let guide = find_guide(root.path(), Some("feature"), None).unwrap();
        assert_eq!(guide.id, "new");
        assert_eq!(guide.reviewed_flags(), vec![true, false]);
        assert_eq!(guide.envelope.guide.sections[0].diffs[0].notes[0].line_start, 3);

        write_reviewed(&guide.path, &[true, true]).unwrap();
        let again = find_guide(root.path(), Some("feature"), None).unwrap();
        assert_eq!(again.reviewed_flags(), vec![true, true]);
        let raw: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&again.path).unwrap()).unwrap();
        assert_eq!(raw["version"], 1);

        assert!(find_guide(root.path(), Some("nope"), None).is_none());
        assert_eq!(find_guide(root.path(), None, Some("abc")).unwrap().id, "other");
    }

    #[test]
    fn finds_a_guide_that_sits_in_the_guides_folder_itself() {
        let root = tempfile::tempdir().unwrap();
        write_guide(root.path(), "flat", "feature", 1);
        assert_eq!(find_guide(root.path(), Some("feature"), None).unwrap().id, "flat");
    }
}

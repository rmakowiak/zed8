//! Folders in Plannotator's data folder (`~/.plannotator`). Plannotator owns
//! `sessions` and `guides`. The `zed-*` folders belong to this crate.
//!
//! `ZED8_REVIEW_DATA` moves all of them, and the review folders, into one
//! folder, so a dev build never reads or writes a real review.

use std::path::{Path, PathBuf};

/// Names a folder with `n8n-reviews/` and `plannotator-guides/`, such as
/// `zed8/review-cycle/fixtures`. Zed's own Plannotator files go to its
/// `plannotator/` folder.
pub const REVIEW_DATA_ENV: &str = "ZED8_REVIEW_DATA";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DataDirs {
    /// Plannotator's sessions and Zed's `zed-*` files.
    pub plannotator: PathBuf,
    pub guides: PathBuf,
    pub reviews: PathBuf,
}

pub fn data_dirs_for(home: &Path, data_root: Option<&Path>) -> DataDirs {
    match data_root {
        Some(root) => DataDirs {
            plannotator: root.join("plannotator"),
            guides: root.join("plannotator-guides"),
            reviews: root.join("n8n-reviews"),
        },
        None => DataDirs {
            plannotator: home.join(".plannotator"),
            guides: home.join(".plannotator").join("guides"),
            reviews: home.join("workspace").join("n8n-reviews"),
        },
    }
}

#[cfg(any(test, feature = "test-support"))]
thread_local! {
    static DATA_ROOT_OVERRIDE: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
}

/// Points this thread at `root` until the guard drops. GPUI tests run all
/// their tasks on the test thread, so parallel tests keep their own data.
#[cfg(any(test, feature = "test-support"))]
/// A guard inside another one gives the outer folder back when it drops.
pub fn override_data_root(root: PathBuf) -> DataRootGuard {
    DataRootGuard(DATA_ROOT_OVERRIDE.with(|cell| cell.replace(Some(root))))
}

#[cfg(any(test, feature = "test-support"))]
pub struct DataRootGuard(Option<PathBuf>);

#[cfg(any(test, feature = "test-support"))]
impl Drop for DataRootGuard {
    fn drop(&mut self) {
        let previous = self.0.take();
        DATA_ROOT_OVERRIDE.with(|cell| cell.replace(previous));
    }
}

fn data_root() -> Option<PathBuf> {
    #[cfg(any(test, feature = "test-support"))]
    if let Some(root) = DATA_ROOT_OVERRIDE.with(|cell| cell.borrow().clone()) {
        return Some(root);
    }
    std::env::var_os(REVIEW_DATA_ENV)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

fn dirs() -> DataDirs {
    data_dirs_for(util::paths::home_dir(), data_root().as_deref())
}

fn plannotator_dir() -> PathBuf {
    dirs().plannotator
}

/// One `<pid>.json` for each running Plannotator server.
pub fn sessions_dir() -> PathBuf {
    plannotator_dir().join("sessions")
}

/// Saved guided reviews, in one folder for each repository.
pub fn guides_dir() -> PathBuf {
    dirs().guides
}

/// Unsent replies to guide notes, and spec review drafts and rounds.
pub fn drafts_dir() -> PathBuf {
    plannotator_dir().join("zed-drafts")
}

/// Code review comments that could not be sent.
pub fn unsent_dir() -> PathBuf {
    plannotator_dir().join("zed-unsent")
}

/// The worktrees of each Zed window, for `zed8/plannotator-browser`.
pub fn windows_dir() -> PathBuf {
    plannotator_dir().join("zed-windows")
}

/// The Claude Code session of each terminal thread, so a restored thread resumes it.
pub fn claude_terminal_sessions_file() -> PathBuf {
    plannotator_dir().join("zed-claude-terminal-sessions.json")
}

/// The review folders of the `agent-review` and `acceptance-test` skills, one for
/// each target such as `pr-43508`.
pub fn reviews_dir() -> PathBuf {
    dirs().reviews
}

/// The `results.json` of the acceptance test of `target`. A review from
/// before the skill was renamed keeps its results in `manual-test`.
pub fn acceptance_results(target: &str) -> PathBuf {
    let review = reviews_dir().join(target);
    let current = review.join("acceptance-test").join("results.json");
    let old = review.join("manual-test").join("results.json");
    if !current.exists() && old.exists() { old } else { current }
}

/// What a dev run on review data would have posted to GitHub.
pub fn dev_github_log() -> PathBuf {
    plannotator_dir().join("zed-dev-github.jsonl")
}

/// The review actions of each worktree: their threads and their progress.
pub fn actions_dir() -> PathBuf {
    plannotator_dir().join("zed-actions")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn without_a_data_folder_the_real_folders_are_used() {
        let dirs = data_dirs_for(Path::new("/Users/me"), None);
        assert_eq!(dirs.reviews, Path::new("/Users/me/workspace/n8n-reviews"));
        assert_eq!(dirs.guides, Path::new("/Users/me/.plannotator/guides"));
        assert_eq!(dirs.plannotator, Path::new("/Users/me/.plannotator"));
    }

    #[test]
    fn a_data_folder_holds_every_folder_and_nothing_stays_under_home() {
        let dirs = data_dirs_for(Path::new("/Users/me"), Some(Path::new("/dev/fixtures")));
        assert_eq!(dirs.reviews, Path::new("/dev/fixtures/n8n-reviews"));
        assert_eq!(dirs.guides, Path::new("/dev/fixtures/plannotator-guides"));
        assert_eq!(dirs.plannotator, Path::new("/dev/fixtures/plannotator"));
    }

    #[test]
    fn an_inner_data_root_gives_the_outer_one_back() {
        let outer = tempfile::tempdir().unwrap();
        let inner = tempfile::tempdir().unwrap();
        let _outer = override_data_root(outer.path().to_path_buf());
        drop(override_data_root(inner.path().to_path_buf()));
        assert!(reviews_dir().starts_with(outer.path()));
    }

    #[test]
    fn every_folder_follows_the_data_root() {
        let root = tempfile::tempdir().unwrap();
        let _guard = override_data_root(root.path().to_path_buf());
        let all = [
            sessions_dir(),
            guides_dir(),
            drafts_dir(),
            unsent_dir(),
            windows_dir(),
            claude_terminal_sessions_file(),
            reviews_dir(),
            actions_dir(),
            acceptance_results("pr-1"),
        ];
        for path in all {
            assert!(path.starts_with(root.path()), "{} is outside the data folder", path.display());
        }
    }
}

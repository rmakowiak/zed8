#!/bin/sh
# Builds the dev Zed8 of this worktree and starts it on the review fixtures.
#
# - Plain `cargo build`: nothing goes into /Applications.
# - Own user data folder: ~/workspace/zed-dev-data, as zed8/run.sh.
# - ZED8_REVIEW_DATA points the review folders and the Plannotator guides at
#   zed8/review-cycle/fixtures. Zed's own Plannotator files go to
#   fixtures/plannotator, and GitHub posts go to
#   fixtures/plannotator/zed-dev-github.jsonl. Nothing is written under
#   ~/workspace/n8n-reviews or ~/.plannotator.
#
# Usage: zed8/review-cycle/dev.sh [path]
# Without a path, it opens a worktree of PR 47233 that it makes from the
# fixture's diff.patch in ~/workspace/zed-dev-data/review-worktrees.
cd "$(dirname "$0")/../.." || exit 1
for var in $(env | grep -Eo "^(CLAUDE[A-Z_]*|AI_AGENT)=" | tr -d =); do unset "$var"; done

fixtures="$(cd zed8/review-cycle/fixtures 2>/dev/null && pwd -P)"
if [ -z "$fixtures" ] || [ ! -d "$fixtures/n8n-reviews" ]; then
    echo "No review fixtures in zed8/review-cycle/fixtures." >&2
    exit 1
fi

data_dir="$HOME/workspace/zed-dev-data"
worktree="$data_dir/review-worktrees/pr-47233/n8n"
if [ -z "$1" ] && [ ! -d "$worktree/.git" ]; then
    mkdir -p "$worktree" || exit 1
    (
        cd "$worktree" &&
        git init --quiet --initial-branch=master &&
        git -c user.name=Fixture -c user.email=fixture@example.com commit --quiet --allow-empty -m base &&
        git update-ref refs/remotes/origin/master HEAD &&
        git checkout --quiet -b context-mcp-qa-skill &&
        git apply "$fixtures/n8n-reviews/pr-47233/diff.patch" &&
        git add -A &&
        git -c user.name=Fixture -c user.email=fixture@example.com commit --quiet -m "PR 47233"
    ) || { echo "Cannot make the PR 47233 worktree in $worktree" >&2; exit 1; }
fi

cargo build -p zed --features gpui_platform/runtime_shaders || exit 1

export ZED8_REVIEW_DATA="$fixtures"
exec "${CARGO_TARGET_DIR:-target}/debug/zed" --user-data-dir "$data_dir" "${1:-$worktree}"

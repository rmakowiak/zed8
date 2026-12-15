#!/bin/sh
# Builds the dev Zed8 of this worktree and starts it on the review fixtures.
#
# - Plain `cargo build`: nothing goes into /Applications.
# - Own user data folder: ~/workspace/zed-dev-data, as zed8/run.sh.
# - ZED8_REVIEW_DATA points the review folders and the Plannotator guides at
#   ~/workspace/zed-dev-data/review-data, a copy of zed8/review-cycle/fixtures
#   made on the first start. The dev build writes there, so the fixtures the
#   tests read stay as they are. Delete review-data to start over from the
#   fixtures. GitHub posts go to review-data/plannotator/zed-dev-github.jsonl.
#   Nothing is written under ~/workspace/n8n-reviews or ~/.plannotator.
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
review_data="$data_dir/review-data"
if [ ! -d "$review_data" ]; then
    mkdir -p "$review_data" &&
    cp -R "$fixtures/n8n-reviews" "$fixtures/plannotator" "$fixtures/plannotator-guides" "$review_data/" ||
    { echo "Cannot copy the fixtures to $review_data" >&2; exit 1; }
fi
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

# Gives the PR 47233 worktree a thread of each review type, so the threads
# sidebar and the Review dock show them without a live Claude. Agent review and
# Acceptance test are done, Guided review waits for you, and Fix runs. Each
# start puts the rows back with fresh times and states.
if [ -z "$1" ]; then
    db="$data_dir/db/0-dev/db.sqlite"
    actions="$review_data/plannotator/zed-actions"
    key="$(printf '%s' "$worktree" | tr -c '[:alnum:]' '-' | sed 's/^-*//; s/-*$//')"
    mkdir -p "$(dirname "$db")" "$actions/$key" || exit 1
    sqlite3 "$db" "CREATE TABLE IF NOT EXISTS sidebar_terminal_threads(
        terminal_id TEXT PRIMARY KEY, title TEXT NOT NULL, custom_title TEXT,
        created_at TEXT NOT NULL, working_directory TEXT, folder_paths TEXT,
        folder_paths_order TEXT, main_worktree_paths TEXT,
        main_worktree_paths_order TEXT, remote_connection TEXT) STRICT;" || exit 1
    store=""
    for row in \
        "agent-review|6f1c1f0e-0000-4000-8000-000000000001|Agent review|40" \
        "acceptance-test|6f1c1f0e-0000-4000-8000-000000000002|Acceptance test|25" \
        "guided-review|6f1c1f0e-0000-4000-8000-000000000003|Guided review|12" \
        "fix|6f1c1f0e-0000-4000-8000-000000000004|Fix|3"; do
        IFS='|' read -r action id title minutes <<EOF
$row
EOF
        created="$(date -u -v-"${minutes}"M +%Y-%m-%dT%H:%M:%S+00:00)"
        sqlite3 "$db" "INSERT OR REPLACE INTO sidebar_terminal_threads
            (terminal_id, title, created_at, working_directory, folder_paths,
             folder_paths_order, main_worktree_paths, main_worktree_paths_order)
            VALUES ('$id', '$title', '$created', '$worktree', '$worktree', '0',
                    '$worktree', '0');" || exit 1
        store="$store${store:+,}\"$action\": \"$id\""
    done
    printf '{ "threads": { %s } }\n' "$store" > "$actions/$key.json" || exit 1
    cat > "$actions/$key/agent-review.json" <<'EOF'
{ "steps": ["Plan", "Lenses", "Verify", "Findings"], "step": 3, "summary": "3 High findings", "done": true }
EOF
    cat > "$actions/$key/acceptance-test.json" <<'EOF'
{ "steps": ["Charter", "Instance", "Run", "Results"], "step": 3, "summary": "7 passed, 5 failed", "done": true }
EOF
    cat > "$actions/$key/guided-review.json" <<'EOF'
{ "steps": ["Guide", "Chapters", "Feedback"], "step": 2, "detail": "Feedback", "summary": "3 chapters to read", "waiting": true }
EOF
    cat > "$actions/$key/fix.json" <<'EOF'
{ "steps": ["Read", "Fix", "Push", "Answers"], "step": 1, "detail": "Fix 1/2" }
EOF
fi

export ZED8_REVIEW_DATA="$review_data"
exec "${CARGO_TARGET_DIR:-target}/debug/zed" --user-data-dir "$data_dir" "${1:-$worktree}"

//! Files and GitHub calls for the review draft: the round files in the PR's
//! review folder, and the send to GitHub step by step. Each step saves the
//! round, so a crash leaves a round that reconcile can finish.

use crate::{
    github::GitHub,
    manual_test_view::ManualTestResults,
    review_round::{self, ManualCase, Plan, PlanContext, Round, RoundState, SendEvent},
};
use anyhow::{Context as _, Result};
use std::path::{Path, PathBuf};

/// The review folder of a PR, shared with the `agent-review` and `acceptance-test` skills.
pub fn review_dir(pr: u64) -> PathBuf {
    crate::paths::reviews_dir().join(format!("pr-{pr}"))
}

/// Every round of the PR, oldest first.
pub fn load_rounds(review_dir: &Path) -> Vec<Round> {
    let Ok(entries) = std::fs::read_dir(review_dir.join("rounds")) else {
        return Vec::new();
    };
    let mut rounds: Vec<Round> = entries
        .filter_map(|entry| {
            let path = entry.ok()?.path();
            let name = path.file_name()?.to_str()?;
            if !(name.starts_with("round-") && name.ends_with(".json") && name.matches('.').count() == 1) {
                return None;
            }
            let text = std::fs::read_to_string(&path).ok()?;
            serde_json::from_str(&text)
                .map_err(|error| log::warn!("plannotator: cannot read {}: {error}", path.display()))
                .ok()
        })
        .collect();
    rounds.sort_by_key(|round| round.number);
    rounds
}

pub fn save_round(review_dir: &Path, round: &Round) -> Result<()> {
    let path = review_round::round_path(review_dir, round.number);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    // Write and rename, so a crash never leaves half a round.
    let temp = path.with_extension("json.tmp");
    std::fs::write(&temp, serde_json::to_vec_pretty(round)?)?;
    std::fs::rename(&temp, &path).with_context(|| format!("save {}", path.display()))
}

/// The folder for the round's own copies of screenshots and its comment body.
pub fn round_files(review_dir: &Path, number: u32) -> PathBuf {
    review_dir.join("rounds").join(format!("round-{number}"))
}

/// The flagged cases of the acceptance test, with their screenshots copied into
/// the round folder.
pub fn manual_cases(results: &ManualTestResults, results_dir: &Path, copies: &Path) -> Vec<ManualCase> {
    results
        .cases
        .iter()
        .map(|case| manual_case_with_copies(case, results_dir, copies))
        .collect()
}

/// One case of the acceptance test, with its ticked screenshots copied into
/// the round folder when it goes into the post.
pub fn manual_case_with_copies(
    case: &crate::manual_test_view::TestCase,
    results_dir: &Path,
    copies: &Path,
) -> ManualCase {
    let attachments = if case.include && case.posted_at.is_empty() {
        case.attached()
            .iter()
            .filter_map(|file| copy_into(&results_dir.join(file), &copies.join(&case.id)))
            .collect()
    } else {
        Vec::new()
    };
    manual_case(case, attachments)
}

fn manual_case(case: &crate::manual_test_view::TestCase, attachments: Vec<PathBuf>) -> ManualCase {
    ManualCase {
        id: case.id.clone(),
        title: format!("{} · {}", case.id, case.title),
        status: case.status.clone(),
        include: case.include,
        posted: !case.posted_at.is_empty(),
        body: case_body(case),
        attachments,
        text: case_text(case),
    }
}

/// The test's text of a case, field by field.
pub fn case_text(case: &crate::manual_test_view::TestCase) -> review_round::CaseText {
    review_round::CaseText {
        title: case.title.clone(),
        expected: case.expected.clone(),
        observed: case.observed.clone(),
        steps: case
            .steps
            .iter()
            .enumerate()
            .map(|(ix, step)| format!("{}. {step}", ix + 1))
            .collect::<Vec<_>>()
            .join("\n"),
        why_it_fails: case.error.clone(),
        note: case.note.clone(),
    }
}

/// The ids of the cases that a sent round already took as they are now.
/// They wait on nobody, and they stay out of the next draft. Your edit of
/// the item in the open draft is new input, so that case still waits.
pub fn sent_manual_cases(results: &ManualTestResults, rounds: &[Round]) -> Vec<String> {
    let draft = rounds.last().filter(|round| round.is_open());
    results
        .cases
        .iter()
        .filter(|case| {
            let key = format!("manual:{}", case.id);
            let edited_in_draft = draft.is_some_and(|round| round.items.iter().any(|item| item.edited && item.key == key));
            !edited_in_draft && review_round::manual_case_sent(rounds, &manual_case(case, Vec::new()))
        })
        .map(|case| case.id.clone())
        .collect()
}

fn copy_into(source: &Path, folder: &Path) -> Option<PathBuf> {
    let target = folder.join(source.file_name()?);
    if target.exists() {
        return Some(target);
    }
    std::fs::create_dir_all(folder)
        .and_then(|()| std::fs::copy(source, &target))
        .map_err(|error| log::warn!("plannotator: cannot copy {}: {error}", source.display()))
        .ok()?;
    Some(target)
}

fn case_body(case: &crate::manual_test_view::TestCase) -> String {
    let mut parts = vec![format!("### {} · {}", case.id, case.title)];
    let outcome = [("Expected", &case.expected), ("Observed", &case.observed)]
        .into_iter()
        .filter(|(_, text)| !text.is_empty())
        .map(|(label, text)| format!("{label}: {text}"))
        .collect::<Vec<_>>()
        .join("<br>");
    let note = case.note.trim();
    if note.is_empty() {
        parts.push(outcome.clone());
    } else {
        parts.push(note.to_string());
    }
    if !case.steps.is_empty() {
        let mut details = "<details><summary>Steps</summary>\n\n".to_string();
        for (ix, step) in case.steps.iter().enumerate() {
            details.push_str(&format!("{}. {step}\n", ix + 1));
        }
        if !note.is_empty() && !outcome.is_empty() {
            details.push_str(&format!("\n{outcome}\n"));
        }
        details.push_str("\n</details>");
        parts.push(details);
    }
    parts.retain(|part| !part.is_empty());
    parts.join("\n\n")
}

#[derive(serde::Deserialize)]
struct PostedReview {
    id: u64,
    #[serde(default)]
    html_url: String,
}

/// Looks for the round on GitHub by its marker, and sets its state from what
/// it finds. Returns the round unchanged when GitHub cannot be asked.
pub fn reconcile(github: &dyn GitHub, root: &Path, mut round: Round) -> Round {
    let reviews = match github.reviews(root, round.pr) {
        Ok(reviews) => reviews,
        Err(error) => {
            log::warn!("plannotator: cannot reconcile round {}: {error:#}", round.number);
            return round;
        }
    };
    match review_round::find_review(&round, &reviews) {
        Some(review) => {
            let pending = review.state == "PENDING";
            round.state = review_round::next(round.state, &SendEvent::FoundOnGitHub { pending });
            round.sent.review_id = Some(review.id);
            round.sent.review_url = review.html_url.clone();
            if !pending && round.sent.at.is_empty() {
                round.sent.at = review.submitted_at.clone().unwrap_or_default();
                round.sent.decision = Some(match review.state.as_str() {
                    "APPROVED" => review_round::Decision::Approve,
                    "CHANGES_REQUESTED" => review_round::Decision::RequestChanges,
                    _ => review_round::Decision::Comment,
                });
            }
        }
        None => round.state = review_round::next(round.state, &SendEvent::NotOnGitHub),
    }
    round
}

/// Sends the round to GitHub: the acceptance test comment, then the review.
/// Calls `save` after each step.
pub fn send_to_github(
    github: &dyn GitHub,
    root: &Path,
    review_dir: &Path,
    pr_head: &str,
    base: &str,
    mut round: Round,
    pending: bool,
    save: &dyn Fn(&Round),
) -> Round {
    // A retry never posts twice: GitHub may already have this round.
    if matches!(round.state, RoundState::Failed | RoundState::Partial | RoundState::Unknown)
        && let Ok(reviews) = github.reviews(root, round.pr)
        && let Some(review) = review_round::find_review(&round, &reviews)
    {
        let pending_found = review.state == "PENDING";
        round.sent.review_id = Some(review.id);
        round.sent.review_url = review.html_url.clone();
        round.state = if pending_found { RoundState::Pending } else { RoundState::Sent };
        round.error.clear();
        save(&round);
        return round;
    }
    round.state = review_round::next(round.state, &SendEvent::Start);
    round.error.clear();
    save(&round);

    let files = round_files(review_dir, round.number);
    let fail = |mut round: Round, error: anyhow::Error, posted_something: bool| {
        let event = if posted_something { SendEvent::PartlyFailed } else { SendEvent::Failed };
        round.state = review_round::next(round.state, &event);
        round.error = format!("{error:#}");
        save(&round);
        round
    };

    let (_, sha_on_github) = github.compare(root, &round.sha, pr_head).unwrap_or((0, false));
    let patch = match github.patch(root, round.pr, &round.sha, base) {
        Ok(patch) => patch,
        Err(error) => return fail(round, error.context("read the PR diff"), false),
    };
    let commentable = review_round::commentable_lines(&patch);
    let plan: Plan = review_round::plan(&round, &PlanContext { commentable: &commentable, sha_on_github, pending });

    if let Some(manual) = plan.manual.as_ref().filter(|_| round.sent.manual_comment_url.is_empty()) {
        let marker = format!("<!-- zed8 pr-{} round-{} manual -->", round.pr, round.number);
        if let Some(url) = github.find_comment(root, round.pr, &marker) {
            round.sent.manual_comment_url = url;
        } else {
            let body_file = files.join("manual-comment.md");
            let posted = std::fs::create_dir_all(&files)
                .map_err(anyhow::Error::from)
                .and_then(|()| Ok(std::fs::write(&body_file, &manual.body)?))
                .and_then(|()| github.comment(root, round.pr, &body_file, &manual.attachments));
            match posted {
                Ok(url) => round.sent.manual_comment_url = url,
                Err(error) => return fail(round, error.context("post the acceptance test cases"), false),
            }
        }
        save(&round);
    }

    let posted_before = !round.sent.manual_comment_url.is_empty();
    if round.sent.review_id.is_none() {
        let mut review = plan.review.clone();
        if posted_before {
            review.body = format!(
                "Acceptance test cases with screenshots: {}\n\n{}",
                round.sent.manual_comment_url, review.body
            );
        }
        let result = github
            .post(
                root,
                &format!("repos/{{owner}}/{{repo}}/pulls/{}/reviews", round.pr),
                &serde_json::to_value(&review).unwrap_or_default(),
                &files,
            )
            .and_then(|json| Ok(serde_json::from_str::<PostedReview>(&json)?));
        match result {
            Ok(posted) => {
                round.sent.review_id = Some(posted.id);
                round.sent.review_url = posted.html_url;
                if let Ok(ids) = github.review_comment_ids(root, round.pr, posted.id) {
                    for (key, id) in plan.inline_keys.iter().zip(ids) {
                        round.sent.comment_ids.insert(key.clone(), id);
                    }
                }
                save(&round);
            }
            Err(error) => return fail(round, error.context("post the review"), posted_before),
        }
    }

    round.state = review_round::next(round.state, if pending { &SendEvent::SavedPending } else { &SendEvent::Succeeded });
    if !pending {
        round.sent.at = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
        round.sent.decision = Some(round.decision);
    }
    save(&round);
    round
}

/// Submits a pending review with the round's decision.
pub fn submit_pending(
    github: &dyn GitHub,
    root: &Path,
    review_dir: &Path,
    mut round: Round,
    save: &dyn Fn(&Round),
) -> Round {
    let Some(review_id) = round.sent.review_id else {
        return round;
    };
    let event = match round.decision {
        review_round::Decision::Comment => "COMMENT",
        review_round::Decision::Approve => "APPROVE",
        review_round::Decision::RequestChanges => "REQUEST_CHANGES",
    };
    let result = github.post(
        root,
        &format!("repos/{{owner}}/{{repo}}/pulls/{}/reviews/{review_id}/events", round.pr),
        &serde_json::json!({ "event": event }),
        &round_files(review_dir, round.number),
    );
    match result {
        Ok(_) => {
            round.state = RoundState::Sent;
            round.error.clear();
            round.sent.at = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
            round.sent.decision = Some(round.decision);
        }
        Err(error) => round.error = format!("Submit failed: {error:#}"),
    }
    save(&round);
    round
}

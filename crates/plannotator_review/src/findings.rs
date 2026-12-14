//! The findings of the agent review in Zed. `agent-review` ends when it
//! writes them to `findings-merged.json`, with no findings gate.
//!
//! An older `agent-review` still opens gate 2: it posts the findings into its
//! Plannotator code review session as external annotations
//! (`GET /api/external-annotations`) and waits for the message that Approve
//! and Send feedback send back. The message has the shape of Plannotator's
//! own export, which that skill reads.

use crate::guide::{GuideDiff, GuideNote};
use editor::ExportedReviewComment;
use serde::Deserialize;
use std::{collections::BTreeMap, path::Path};

/// The first line of Done at gate 2. `agent-review` reads it and posts nothing,
/// because the Zed8 review draft posts.
pub const ZED8_DRAFT_NOTE: &str = "ZED8-DRAFT: Gate 2 is done. The Zed8 review draft posts to GitHub, so do not post anything. Save the findings as step 4 says, mark the run done, and stop.";

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ExternalAnnotation {
    pub id: String,
    #[serde(default)]
    pub source: Option<String>,
    /// `line`, `file` or `general`.
    #[serde(default)]
    pub scope: Option<String>,
    #[serde(default)]
    pub file_path: Option<String>,
    #[serde(default)]
    pub line_start: Option<u32>,
    #[serde(default)]
    pub line_end: Option<u32>,
    #[serde(default)]
    pub side: Option<String>,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub suggested_code: Option<String>,
    #[serde(default)]
    pub severity: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct AnnotationsResponse {
    #[serde(default)]
    pub annotations: Vec<ExternalAnnotation>,
}

impl ExternalAnnotation {
    fn is_inline(&self) -> bool {
        self.scope.as_deref().unwrap_or("line") == "line"
            && self.file_path.is_some()
            && self.line_start.is_some()
    }

    /// The text with the suggested code under it, as the browser shows it.
    fn full_text(&self) -> String {
        match self.suggested_code.as_deref().filter(|code| !code.trim().is_empty()) {
            Some(code) => format!("{}\n\n```suggestion\n{code}\n```", self.text),
            None => self.text.clone(),
        }
    }
}

/// The findings split into one `GuideDiff` for each changed file (inline
/// findings become notes) and the general ones (the review body and the
/// findings that are not on a diff line).
pub fn split(
    annotations: &[ExternalAnnotation],
    changed_files: &[String],
) -> (Vec<GuideDiff>, Vec<ExternalAnnotation>) {
    let mut notes: BTreeMap<&str, Vec<GuideNote>> = BTreeMap::new();
    let mut general = Vec::new();
    for annotation in annotations {
        match (annotation.is_inline(), annotation.file_path.as_deref()) {
            (true, Some(file)) if changed_files.iter().any(|changed| changed == file) => {
                let line_start = annotation.line_start.unwrap_or(1);
                notes.entry(file).or_default().push(GuideNote {
                    line_start,
                    line_end: annotation.line_end.unwrap_or(line_start),
                    side: annotation.side.clone(),
                    text: annotation.full_text(),
                    finding_id: Some(annotation.id.clone()),
                    severity: annotation.severity.clone(),
                });
            }
            _ => general.push(annotation.clone()),
        }
    }
    // Files with findings come first, so they are at the top of the tab.
    let mut diffs: Vec<GuideDiff> = changed_files
        .iter()
        .map(|file| GuideDiff {
            file: file.clone(),
            summary: String::new(),
            notes: notes.remove(file.as_str()).unwrap_or_default(),
        })
        .collect();
    diffs.sort_by_key(|diff| diff.notes.is_empty());
    (diffs, general)
}

/// A general finding as a note with no lines, for its thread.
pub fn general_note(annotation: &ExternalAnnotation) -> GuideNote {
    GuideNote {
        line_start: 0,
        line_end: 0,
        side: None,
        text: match annotation.file_path.as_deref() {
            Some(file) if !annotation.text.starts_with("Not on a diff line") => {
                format!("{file}: {}", annotation.full_text())
            }
            _ => annotation.full_text(),
        },
        finding_id: Some(annotation.id.clone()),
        severity: annotation.severity.clone(),
    }
}

/// 5 for Critical down to 1 for Nit, 0 for a severity the scale does not have.
pub fn severity_rank(severity: &str) -> u8 {
    match severity.to_lowercase().as_str() {
        "critical" => 5,
        "high" => 4,
        "medium" => 3,
        "low" => 2,
        "nit" => 1,
        _ => 0,
    }
}

/// The result of a finished agent review in words, such as "Done: 3 High
/// findings". Only Critical and High findings count: the review shows
/// nothing under the floor, and the guided review flag is not a finding.
pub fn result_line<'a>(severities: impl Iterator<Item = &'a str>) -> String {
    let (mut critical, mut high) = (0, 0);
    for severity in severities {
        match severity_rank(severity) {
            5 => critical += 1,
            4 => high += 1,
            _ => {}
        }
    }
    let total = critical + high;
    let counts = [(critical, "Critical"), (high, "High")]
        .into_iter()
        .filter(|(count, _)| *count > 0)
        .map(|(count, name)| format!("{count} {name}"))
        .collect::<Vec<_>>()
        .join(", ");
    match total {
        0 => "Done: No findings".to_string(),
        1 => format!("Done: {counts} finding"),
        _ => format!("Done: {counts} findings"),
    }
}

/// The message for `POST /api/feedback`: the inline comments by file, then
/// the general comments, in the format of `feedback.rs`.
pub fn message(inline: &[ExportedReviewComment], general: &[String], worktree: &str) -> String {
    let mut output = crate::feedback::markdown(inline, worktree);
    if inline.is_empty() {
        output = format!("# Code Review Feedback\n\n**Diff:** Branch diff _(worktree: {worktree})_\n\n");
    }
    if !general.is_empty() {
        output.push_str("## General\n\n");
        for text in general {
            output.push_str(text);
            output.push_str("\n\n");
        }
    }
    output
}

/// The message of Done at gate 2: `message` behind the note that stops
/// `agent-review` from posting.
pub fn approval(message: &str) -> String {
    format!("{ZED8_DRAFT_NOTE}\n\n{message}")
}

/// The message for an Approve with no findings tab open: every finding as
/// the session has it, in the shape that the tab sends.
pub fn untouched_message(annotations: &[ExternalAnnotation], changed_files: &[String], worktree: &str) -> String {
    let (diffs, general) = split(annotations, changed_files);
    let inline: Vec<ExportedReviewComment> = diffs
        .iter()
        .flat_map(|diff| {
            diff.notes.iter().map(|note| ExportedReviewComment {
                file_path: diff.file.clone(),
                line_start: note.line_start,
                line_end: note.line_end,
                text: note.text.clone(),
            })
        })
        .collect();
    let general: Vec<String> = general.iter().map(|annotation| general_note(annotation).text).collect();
    message(&inline, &general, worktree)
}

/// The findings that `agent-review` saved in `findings-merged.json`, as the
/// annotations of a gate 2 session, so the card shows them after the session.
pub fn saved_findings(json: &str) -> anyhow::Result<Vec<ExternalAnnotation>> {
    // Lines are numbers or strings, depending on the run that wrote the file.
    fn line(value: &serde_json::Value) -> Option<u32> {
        match value {
            serde_json::Value::Number(number) => number.as_u64().and_then(|line| u32::try_from(line).ok()),
            serde_json::Value::String(text) => text.trim().parse().ok(),
            _ => None,
        }
        .filter(|line| *line > 0)
    }
    // The skill writes this file by hand, so key names change between runs.
    fn first<'a>(finding: &'a serde_json::Value, keys: &[&str]) -> Option<&'a serde_json::Value> {
        keys.iter().find_map(|key| finding.get(*key).filter(|value| !value.is_null()))
    }
    fn first_text(finding: &serde_json::Value, keys: &[&str]) -> String {
        keys.iter()
            .filter_map(|key| finding.get(*key)?.as_str())
            .map(str::trim)
            .find(|text| !text.is_empty())
            .unwrap_or_default()
            .to_string()
    }
    fn is_anchored(finding: &serde_json::Value) -> bool {
        let flag = |key: &str| finding.get(key).and_then(|value| value.as_bool());
        if [flag("anchor"), flag("anchorable"), flag("inline")].contains(&Some(false)) {
            return false;
        }
        let off_diff = |key: &str| {
            finding
                .get(key)
                .and_then(|value| value.as_str())
                .is_some_and(|scope| matches!(scope, "body" | "file" | "general" | "pr-comment"))
        };
        !off_diff("anchor") && !off_diff("scope")
    }
    let findings: Vec<serde_json::Value> = serde_json::from_str(json)?;
    Ok(findings
        .iter()
        .map(|finding| {
            let file = Some(first_text(finding, &["file"])).filter(|file| !file.is_empty());
            let line_start = file
                .as_ref()
                .filter(|_| is_anchored(finding))
                .and(first(finding, &["line"]).and_then(line));
            let mut text = first_text(finding, &["comment", "text", "posted_text"]);
            if text.is_empty() {
                text = ["what", "why", "fix"]
                    .iter()
                    .map(|key| first_text(finding, &[key]))
                    .filter(|part| !part.is_empty())
                    .collect::<Vec<_>>()
                    .join("\n\n");
            }
            ExternalAnnotation {
                id: first_text(finding, &["id"]),
                source: Some("agent-review".to_string()),
                scope: Some(match (&file, line_start) {
                    (Some(_), Some(_)) => "line",
                    (Some(_), None) => "file",
                    (None, _) => "general",
                }
                .to_string()),
                line_start,
                line_end: line_start.and(first(finding, &["end_line", "end"]).and_then(line)).or(line_start),
                file_path: file,
                side: Some("new".to_string()),
                text,
                suggested_code: Some(first_text(finding, &["suggestedCode", "suggested", "code"]))
                    .filter(|code| !code.is_empty()),
                severity: Some(first_text(finding, &["severity", "sev"])).filter(|severity| !severity.is_empty()),
            }
        })
        .collect())
}

/// The folder where `agent-review` keeps the agent review of PR `pr`. A review
/// of an existing worktree uses the worktree name as its folder, not
/// `pr-<n>`, so the folder of the worktree counts when its `pr.json` names
/// the same PR.
pub fn agent_review_dir(reviews: &Path, pr: u64, root: &Path) -> Option<std::path::PathBuf> {
    let has_review = |dir: &Path| ["review.md", "findings-merged.json"].iter().any(|file| dir.join(file).is_file());
    let by_pr = reviews.join(format!("pr-{pr}"));
    if has_review(&by_pr) {
        return Some(by_pr);
    }
    let same_pr = |dir: &Path| {
        let Ok(json) = std::fs::read_to_string(dir.join("pr.json")) else {
            return false;
        };
        serde_json::from_str::<serde_json::Value>(&json)
            .ok()
            .and_then(|value| value.get("number")?.as_u64())
            == Some(pr)
    };
    // Worktrees are `<repo>/<name>/n8n`: the name is the root or its parent.
    [root.file_name(), root.parent().and_then(Path::file_name)]
        .into_iter()
        .flatten()
        .filter(|name| *name != "n8n")
        .map(|name| reviews.join(name))
        .find(|dir| has_review(dir) && same_pr(dir))
}

/// The "Summary" section of `review.md`, without its heading.
pub fn saved_summary(review_md: &str) -> Option<String> {
    let start = review_md.find("\n## Summary")?;
    let body = &review_md[start + "\n## Summary".len()..];
    let end = body.find("\n## ").unwrap_or(body.len());
    let summary = body[..end].trim();
    (!summary.is_empty()).then(|| summary.to_string())
}

/// The files that differ between the merge base of HEAD and `base`, in git order.
pub fn changed_files(root: &Path, base: &str) -> anyhow::Result<Vec<String>> {
    let git = |args: &[&str]| -> anyhow::Result<String> {
        let output = std::process::Command::new("git").arg("-C").arg(root).args(args).output()?;
        anyhow::ensure!(output.status.success(), "git {} failed", args.join(" "));
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
    };
    let merge_base = git(&["merge-base", "HEAD", base])?;
    Ok(git(&["diff", "--name-only", "--diff-filter=d", &merge_base])?
        .lines()
        .map(str::to_string)
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn annotation(json: &str) -> ExternalAnnotation {
        serde_json::from_str(json).unwrap()
    }

    #[test]
    fn finds_the_agent_review_folder_of_the_pr() {
        let reviews = tempfile::tempdir().unwrap();
        let root = Path::new("/worktrees/n8n/context-430/n8n");
        assert_eq!(agent_review_dir(reviews.path(), 44017, root), None);

        let by_worktree = reviews.path().join("context-430");
        std::fs::create_dir_all(&by_worktree).unwrap();
        std::fs::write(by_worktree.join("review.md"), "## Summary\n\nOk.").unwrap();
        std::fs::write(by_worktree.join("pr.json"), r#"{"number":44017}"#).unwrap();
        // The pr-<n> folder holds only the rounds and the acceptance test.
        std::fs::create_dir_all(reviews.path().join("pr-44017").join("rounds")).unwrap();
        assert_eq!(agent_review_dir(reviews.path(), 44017, root), Some(by_worktree));
        // A worktree folder of an older PR is not this review.
        assert_eq!(agent_review_dir(reviews.path(), 44100, root), None);

        let by_pr = reviews.path().join("pr-44017");
        std::fs::write(by_pr.join("findings-merged.json"), "[]").unwrap();
        assert_eq!(agent_review_dir(reviews.path(), 44017, root), Some(by_pr));
    }

    #[test]
    fn splits_inline_and_general_findings() {
        let annotations = vec![
            annotation(r#"{"id":"1","scope":"line","filePath":"a.ts","lineStart":4,"lineEnd":5,"side":"new","text":"Loop","suggestedCode":"break;"}"#),
            annotation(r#"{"id":"2","scope":"general","text":"Review body: Good."}"#),
            annotation(r#"{"id":"3","scope":"file","filePath":"b.ts","text":"Not on a diff line: owners"}"#),
            annotation(r#"{"id":"4","scope":"line","filePath":"gone.ts","lineStart":1,"text":"Not in the diff"}"#),
        ];
        let (diffs, general) = split(&annotations, &["b.ts".into(), "a.ts".into()]);
        assert_eq!(diffs[0].file, "a.ts");
        assert_eq!(diffs[0].notes[0].finding_id.as_deref(), Some("1"));
        assert!(diffs[0].notes[0].text.contains("```suggestion\nbreak;\n```"));
        assert_eq!(general.iter().map(|a| a.id.as_str()).collect::<Vec<_>>(), vec!["2", "3", "4"]);
        assert_eq!(general_note(&general[1]).text, "Not on a diff line: owners");
    }

    #[test]
    fn an_approve_without_the_tab_sends_every_finding() {
        let annotations = vec![
            annotation(r#"{"id":"1","scope":"line","filePath":"a.ts","lineStart":4,"lineEnd":5,"text":"Loop"}"#),
            annotation(r#"{"id":"2","scope":"general","text":"Review body: Good."}"#),
            annotation(r#"{"id":"3","scope":"file","filePath":"b.ts","text":"Owners"}"#),
        ];
        let message = untouched_message(&annotations, &["a.ts".into(), "b.ts".into()], "/worktree");
        assert!(message.contains("a.ts"));
        assert!(message.contains("Loop"));
        assert!(message.contains("## General\n\nReview body: Good.\n\nb.ts: Owners"));
        assert!(approval(&message).starts_with(ZED8_DRAFT_NOTE));
        assert!(approval(&message).ends_with(&message));
    }

    #[test]
    fn findings_keep_their_severity() {
        let annotations = vec![
            annotation(r#"{"id":"1","scope":"line","filePath":"a.ts","lineStart":4,"severity":"High","text":"Loop"}"#),
            annotation(r#"{"id":"2","scope":"line","filePath":"a.ts","lineStart":9,"text":"No severity"}"#),
            annotation(r#"{"id":"3","scope":"file","filePath":"a.ts","severity":"Low","text":"Not on a diff line: owners"}"#),
        ];
        let (diffs, general) = split(&annotations, &["a.ts".into()]);
        assert_eq!(diffs[0].notes[0].severity.as_deref(), Some("High"));
        assert_eq!(diffs[0].notes[1].severity, None);
        assert_eq!(general_note(&general[0]).severity.as_deref(), Some("Low"));
    }

    #[test]
    fn saved_findings_read_like_session_annotations() {
        let json = r#"[
            {"id":"rq-01","lens":"requirements","severity":"Medium","file":"a.vue","line":"163","end_line":"164","comment":"Clash first."},
            {"id":"gr-02","severity":"Low","file":"b.ts","line":12,"comment":"Name it."},
            {"id":"x","severity":"Low","file":"","line":"","comment":"General note."}
        ]"#;
        let findings = saved_findings(json).unwrap();
        assert_eq!(findings.len(), 3);
        assert_eq!(findings[0].id, "rq-01");
        assert_eq!(findings[0].file_path.as_deref(), Some("a.vue"));
        assert_eq!((findings[0].line_start, findings[0].line_end), (Some(163), Some(164)));
        assert_eq!(findings[0].severity.as_deref(), Some("Medium"));
        assert_eq!(findings[0].text, "Clash first.");
        assert_eq!(findings[1].line_start, Some(12));
        assert_eq!(findings[2].file_path, None);
        assert_eq!(findings[2].scope.as_deref(), Some("general"));
        let (diffs, general) = split(&findings, &["a.vue".into(), "b.ts".into()]);
        assert_eq!(diffs.len(), 2);
        assert_eq!(general.len(), 1);
    }

    #[test]
    fn saved_findings_read_the_other_key_names() {
        let json = r#"[
            {"id":"tg-01","sev":"High","file":"a.ts","line":901,"end":902,"anchor":true,"text":"Make it async.","suggested":"async () => {"},
            {"id":"if-01","sev":"High","file":"b.ts","line":20,"end":37,"anchor":false,"text":"Not on a diff line: b.ts:20-37."},
            {"id":"c","severity":"Low","file":"a.ts","line":3,"anchor":"general","what":"What.","why":"Why."},
            {"id":"d","severity":"Low","file":"a.ts","line":4,"anchorable":false,"posted_text":"Posted."}
        ]"#;
        let findings = saved_findings(json).unwrap();
        assert_eq!(findings[0].severity.as_deref(), Some("High"));
        assert_eq!((findings[0].line_start, findings[0].line_end), (Some(901), Some(902)));
        assert_eq!(findings[0].full_text(), "Make it async.\n\n```suggestion\nasync () => {\n```");
        assert_eq!(findings[1].scope.as_deref(), Some("file"));
        assert_eq!(findings[1].line_start, None);
        assert_eq!(general_note(&findings[1]).text, "Not on a diff line: b.ts:20-37.");
        assert_eq!(findings[2].line_start, None);
        assert_eq!(findings[2].text, "What.\n\nWhy.");
        assert_eq!(findings[3].line_start, None);
        assert_eq!(findings[3].text, "Posted.");
    }

    #[test]
    fn the_summary_is_the_section_under_its_heading() {
        let md = "# Review: pr-1\n\nIntro.\n\n## Summary\n\nFirst.\n\nSecond.\n\n## Requirements\n\nNo.\n";
        assert_eq!(saved_summary(md).as_deref(), Some("First.\n\nSecond."));
        assert_eq!(saved_summary("# Review\n\nNo summary.\n"), None);
    }

    fn fixture_result(target: &str) -> Option<String> {
        let review = crate::test_support::FixtureReview::load(target).unwrap()?;
        let github = review.github();
        let state = review.panel_state(&github);
        let findings = state.agent_saved.map(|saved| saved.findings).unwrap_or_default();
        Some(result_line(findings.iter().filter_map(|finding| finding.severity.as_deref())))
    }

    #[test]
    fn the_result_of_pr_47233_is_three_high_findings() {
        let Some(result) = fixture_result("pr-47233") else {
            eprintln!("skipped: zed8/review-cycle/fixtures is missing");
            return;
        };
        assert_eq!(result, "Done: 3 High findings");
    }

    #[test]
    fn a_review_with_only_the_guided_review_flag_found_nothing() {
        let Some(result) = fixture_result("pr-47461") else {
            eprintln!("skipped: zed8/review-cycle/fixtures is missing");
            return;
        };
        assert_eq!(result, "Done: No findings");
    }

    #[test]
    fn the_result_counts_critical_and_high_findings_only() {
        assert_eq!(result_line(["High", "Critical", "Look", "high", "Medium"].into_iter()), "Done: 1 Critical, 2 High findings");
        assert_eq!(result_line(["High"].into_iter()), "Done: 1 High finding");
        assert_eq!(result_line(["Critical"].into_iter()), "Done: 1 Critical finding");
        assert_eq!(result_line(std::iter::empty()), "Done: No findings");
    }

    #[test]
    fn severities_rank_from_critical_to_nit() {
        let ranked: Vec<_> = ["nit", "Low", "Medium", "High", "Critical", "odd"]
            .into_iter()
            .map(severity_rank)
            .collect();
        assert_eq!(ranked, [1, 2, 3, 4, 5, 0]);
    }

    #[test]
    fn message_has_inline_then_general() {
        let inline = vec![ExportedReviewComment {
            file_path: "a.ts".into(),
            line_start: 4,
            line_end: 4,
            text: "Loop".into(),
        }];
        let text = message(&inline, &["Review body: Good.".into()], "/w");
        assert!(text.contains("## a.ts\n\n### Line 4 (new)\nLoop\n\n## General\n\nReview body: Good.\n\n"));
    }
}

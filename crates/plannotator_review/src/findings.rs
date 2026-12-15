//! The findings of the agent review in Zed. `agent-review` ends when it
//! writes them to `findings-merged.json`, with no findings gate.
//!
//! An older `agent-review` still opens gate 2: it posts the findings into its
//! Plannotator code review session as external annotations
//! (`GET /api/external-annotations`). Zed shows them, but sends nothing back:
//! you talk to Claude in the agent terminal.

use crate::guide::{GuideDiff, GuideNote};
use serde::Deserialize;
use std::{collections::BTreeMap, path::Path};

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

/// The acceptance test cases behind each finding of the acceptance test, by
/// the file of the finding. A case shows in the evidence file names, such as
/// `evidence/AT8-run-6s.txt` for case AT8.
pub fn failed_cases_by_file(
    json: &str,
) -> anyhow::Result<BTreeMap<String, std::collections::BTreeSet<String>>> {
    #[derive(Deserialize)]
    struct AcceptanceFinding {
        file: Option<String>,
        /// A comma separated string, or a list.
        #[serde(default)]
        evidence: serde_json::Value,
    }
    let findings: Vec<AcceptanceFinding> = serde_json::from_str(json)?;
    let mut cases: BTreeMap<String, std::collections::BTreeSet<String>> = BTreeMap::new();
    for finding in findings {
        let Some(file) = finding.file else {
            continue;
        };
        cases.entry(file).or_default().extend(evidence_cases(&finding.evidence));
    }
    Ok(cases)
}

/// A finding of the acceptance test: its lines and the cases behind it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AcceptanceFinding {
    pub file: String,
    pub line: u32,
    pub end_line: u32,
    pub what: String,
    pub cases: Vec<String>,
}

/// The findings of the acceptance test that sit on lines of a file.
pub fn acceptance_findings(json: &str) -> anyhow::Result<Vec<AcceptanceFinding>> {
    #[derive(Deserialize)]
    struct Raw {
        file: Option<String>,
        line: Option<u32>,
        end_line: Option<u32>,
        #[serde(default)]
        what: String,
        #[serde(default)]
        evidence: serde_json::Value,
    }
    let raw: Vec<Raw> = serde_json::from_str(json)?;
    Ok(raw
        .into_iter()
        .filter_map(|finding| {
            let file = finding.file?;
            let line = finding.line?;
            let mut cases: Vec<String> = evidence_cases(&finding.evidence);
            cases.dedup();
            Some(AcceptanceFinding {
                file,
                line,
                end_line: finding.end_line.unwrap_or(line).max(line),
                what: finding.what,
                cases,
            })
        })
        .collect())
}

/// The case ids in the evidence file names, in their order.
fn evidence_cases(evidence: &serde_json::Value) -> Vec<String> {
    let paths: Vec<String> = match evidence {
        serde_json::Value::String(text) => text.split(',').map(str::to_string).collect(),
        serde_json::Value::Array(values) => values
            .iter()
            .filter_map(|value| value.as_str().map(str::to_string))
            .collect(),
        _ => Vec::new(),
    };
    paths
        .iter()
        .filter_map(|path| {
            let name = Path::new(path.trim()).file_stem()?.to_str()?;
            let case = name.split('-').next()?;
            (!case.is_empty()).then(|| case.to_string())
        })
        .collect()
}

/// A finding as an item of the review draft, with the agent's text.
pub fn draft_item(annotation: &ExternalAnnotation) -> crate::review_round::Item {
    let line = annotation.file_path.as_ref().and(annotation.line_start);
    crate::review_round::Item {
        key: format!("agent:{}", annotation.id),
        source: crate::review_round::Source::Agent,
        path: annotation.file_path.clone(),
        line,
        line_end: line.and(annotation.line_end).filter(|end| Some(*end) > line),
        severity: annotation.severity.clone(),
        body: annotation.full_text(),
        include: true,
        ..Default::default()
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

/// The section `heading` of `review.md`, without its heading.
fn review_section<'a>(review_md: &'a str, heading: &str) -> Option<&'a str> {
    let marker = format!("## {heading}");
    let mut offset = 0;
    let mut start = None;
    for line in review_md.split_inclusive('\n') {
        let after = offset + line.len();
        match start {
            None if line.trim_end() == marker => start = Some(after),
            Some(start) if line.starts_with("## ") => {
                return Some(review_md[start..offset].trim()).filter(|section| !section.is_empty());
            }
            _ => {}
        }
        offset = after;
    }
    Some(review_md[start?..].trim()).filter(|section| !section.is_empty())
}

/// The "Summary" section of `review.md`, without its heading.
pub fn saved_summary(review_md: &str) -> Option<String> {
    review_section(review_md, "Summary").map(str::to_string)
}

/// The blast radius level of the agent review and the first reason for it.
#[derive(Clone, Debug, PartialEq)]
pub struct BlastRadius {
    pub level: String,
    pub reason: Option<String>,
}

fn first_sentence(text: &str) -> &str {
    let text = text.trim();
    match text.find(". ") {
        Some(end) => &text[..end],
        None => text.trim_end_matches('.'),
    }
}

/// The blast radius from the "Blast radius" section of `review.md`, which
/// starts with "Level: high. Reason: ...".
pub fn saved_blast_radius(review_md: &str) -> Option<BlastRadius> {
    let section = review_section(review_md, "Blast radius")?;
    let rest = section.strip_prefix("Level:")?.trim_start();
    let (level, rest) = rest.split_once('.').unwrap_or((rest, ""));
    let reason = rest
        .trim_start()
        .strip_prefix("Reasons:")
        .or_else(|| rest.trim_start().strip_prefix("Reason:"))
        .map(|reason| first_sentence(reason.lines().next().unwrap_or_default()).to_string())
        .filter(|reason| !reason.is_empty());
    Some(BlastRadius { level: level.trim().to_lowercase(), reason })
}

/// The blast radius from `findings/blast-radius-level.json`, for a review
/// folder with no `review.md`.
pub fn blast_radius_from_level_json(json: &str) -> anyhow::Result<BlastRadius> {
    #[derive(Deserialize)]
    struct Level {
        level: String,
        #[serde(default)]
        reasons: Vec<String>,
    }
    let level: Level = serde_json::from_str(json)?;
    Ok(BlastRadius {
        level: level.level.trim().to_lowercase(),
        reason: level.reasons.first().map(|reason| first_sentence(reason).to_string()),
    })
}

/// The requirements of the agent review in a few words: the count of each
/// status in the table of the "Requirements" section, such as "10 met · 4
/// partial", or the first line of the section when it has no table.
pub fn saved_requirements(review_md: &str) -> Option<String> {
    let section = review_section(review_md, "Requirements")?;
    let cells = |line: &str| -> Vec<String> {
        line.trim()
            .trim_matches('|')
            .split('|')
            .map(|cell| cell.trim().to_lowercase())
            .collect()
    };
    let mut rows = section.lines().filter(|line| line.trim_start().starts_with('|'));
    let status_column = rows
        .next()
        .and_then(|header| cells(header).iter().position(|cell| cell == "status"));
    let Some(status_column) = status_column else {
        return Some(first_sentence(section.lines().next().unwrap_or_default()).to_string());
    };
    let mut counts: Vec<(String, usize)> = Vec::new();
    for row in rows.filter(|row| !row.contains("---")) {
        let Some(status) = cells(row).into_iter().nth(status_column).filter(|status| !status.is_empty()) else {
            continue;
        };
        match counts.iter_mut().find(|(name, _)| *name == status) {
            Some((_, count)) => *count += 1,
            None => counts.push((status, 1)),
        }
    }
    let order = |status: &str| match status {
        "met" => 0,
        "partial" => 1,
        _ => 2,
    };
    counts.sort_by_key(|(status, _)| order(status));
    Some(
        counts
            .iter()
            .map(|(status, count)| format!("{count} {status}"))
            .collect::<Vec<_>>()
            .join(" · "),
    )
}

/// The findings below the floor by severity, highest first, such as "4
/// Medium · 1 Low".
pub fn severity_counts(findings: &[ExternalAnnotation]) -> String {
    let mut counts: Vec<(u8, String, usize)> = Vec::new();
    for severity in findings.iter().filter_map(|finding| finding.severity.as_deref()) {
        let rank = severity_rank(severity);
        match counts.iter_mut().find(|(other, _, _)| *other == rank) {
            Some((_, _, count)) => *count += 1,
            None => {
                let mut name = severity.to_lowercase();
                if let Some(first) = name.get_mut(0..1) {
                    first.make_ascii_uppercase();
                }
                counts.push((rank, name, 1));
            }
        }
    }
    if counts.is_empty() {
        return "none".to_string();
    }
    counts.sort_by_key(|(rank, _, _)| std::cmp::Reverse(*rank));
    counts
        .iter()
        .map(|(_, name, count)| format!("{count} {name}"))
        .collect::<Vec<_>>()
        .join(" · ")
}

/// The "For you" note of the agent review: the text of the finding that
/// starts with "For you:", which is a note and not a finding.
pub fn for_you_note(findings: &[ExternalAnnotation]) -> Option<String> {
    findings.iter().find_map(|finding| {
        let note = finding.text.trim().strip_prefix("For you:")?.trim();
        (!note.is_empty()).then(|| note.to_string())
    })
}

/// The first sentence of the "For you" note, for its short line.
pub fn for_you_headline(note: &str) -> String {
    first_sentence(note).to_string()
}

/// The files that differ between the merge base of HEAD and `base`, in git order.
#[allow(clippy::disallowed_methods, reason = "synchronous Zed8 review helper, called from background work")]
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

    #[test]
    fn a_summary_heading_with_trailing_space_or_crlf_is_found() {
        let md = "# Review\r\n\r\n## Summary \r\n\r\nFirst.\r\n\r\n## Requirements\r\n\r\nNo.\r\n";
        assert_eq!(saved_summary(md).as_deref(), Some("First."));
        assert_eq!(saved_summary("## Summary\n\nAt the top.\n").as_deref(), Some("At the top."));
        assert_eq!(saved_summary("## Summary of it\n\nNo.\n"), None);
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
}

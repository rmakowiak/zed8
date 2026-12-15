//! What the chapter tab of the guided review shows: the chapter text, its
//! diagram, its concepts and files, your notes on it, and the diff of a file
//! with the guide's picks and the findings on their lines. Pure functions of
//! the review state, so the tests run on the fixture review folders.

use crate::{
    findings::AcceptanceFinding,
    guide::{GuideSection, LoadedGuide},
    guide_diff::{
        DiffFile, DiffRow, FindingCard, LineMark, Mark, diff_rows, with_headings_and_cards,
    },
    panel_state::PanelState,
    review_round::{Item, Source},
    review_state::{GuideVisual, above_the_floor, file_name, finding_edit, guide_visual, plural},
};
use std::{collections::BTreeSet, ops::RangeInclusive};

/// A paragraph of the chapter text. Markdown with inline code only.
#[derive(Clone, Debug, PartialEq)]
pub struct ChapterParagraph {
    pub text: String,
    /// It names routes that are not a public contract: it shows orange.
    pub warns: bool,
}

/// One arrow of a chapter diagram, between two of its lanes.
#[derive(Clone, Debug, PartialEq)]
pub struct DiagramStep {
    pub from: usize,
    pub to: usize,
    pub text: String,
    /// The step calls a route that is not a public contract.
    pub warns: bool,
}

/// The mermaid diagram of a chapter as lanes and arrows: a sequence diagram
/// keeps its participants, and a flowchart has one lane for each node.
#[derive(Clone, Debug, PartialEq)]
pub struct ChapterDiagram {
    pub title: String,
    pub lanes: Vec<String>,
    pub steps: Vec<DiagramStep>,
}

/// A file of the chapter, with the problems that the other reviews found on it.
#[derive(Clone, Debug, PartialEq)]
pub struct ChapterFile {
    pub path: String,
    pub name: String,
    /// The folder of the file, ending with "/".
    pub dir: String,
    pub added: Option<u32>,
    pub summary: String,
    /// "3 High findings: lines 97, 99, 161" and "Failed cases: AT5, AT8".
    pub problems: Vec<String>,
}

/// What the main button of the chapter tab opens after it marks the chapter read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChapterNext {
    /// The chapter from 0.
    Chapter(usize),
    Guide,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ChapterTab {
    /// From 0.
    pub chapter: usize,
    pub count: usize,
    pub title: String,
    /// "Chapter 2 of 3".
    pub position: String,
    /// The chapter before and after, from 0, with "1 · The skill and its plugin link".
    pub previous: Option<(usize, String)>,
    pub next: Option<(usize, String)>,
    /// The visual of the whole PR. The parts of this chapter are lit.
    pub visual: Option<GuideVisual>,
    pub paragraphs: Vec<ChapterParagraph>,
    pub diagram: Option<ChapterDiagram>,
    pub concepts: Vec<String>,
    pub files: Vec<ChapterFile>,
    /// Your notes on this chapter in the review draft.
    pub notes: Vec<String>,
    pub read: bool,
    /// "1 of 3 read".
    pub read_line: String,
    /// "Mark as read, go to chapter 3".
    pub main_button: String,
    pub main_next: ChapterNext,
}

impl ChapterTab {
    /// The parts of the visual that this chapter explains.
    pub fn lit_parts(&self) -> Vec<usize> {
        self.visual
            .as_ref()
            .map(|visual| visual.parts_of_chapter(self.chapter + 1))
            .unwrap_or_default()
    }
}

/// The title of your note on a chapter in the review draft.
pub fn note_title(chapter: usize, title: &str) -> String {
    format!("Chapter {} · {title}", chapter + 1)
}

fn chapter_name(chapter: usize, section: &GuideSection) -> String {
    format!("{} · {}", chapter + 1, section.title)
}

/// The routes that the guide's diagram names as not a public contract.
fn internal_routes(guide: &LoadedGuide) -> Vec<String> {
    guide
        .envelope
        .guide
        .diagram
        .iter()
        .flat_map(|diagram| diagram.links.iter())
        .flat_map(|link| link.internal_routes.iter().cloned())
        .collect()
}

/// Whether a diagram step such as "POST owner setup" calls `route` such as
/// `/rest/owner/setup`: every part of the route after `/rest` is a word of the step.
fn step_calls(text: &str, route: &str) -> bool {
    let words: Vec<String> = text
        .split(|character: char| {
            !(character.is_alphanumeric() || character == '-' || character == '_')
        })
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
        .collect();
    let parts: Vec<String> = route
        .split('/')
        .filter(|part| !part.is_empty() && *part != "rest" && *part != "api")
        .map(str::to_lowercase)
        .collect();
    !parts.is_empty() && parts.iter().all(|part| words.contains(part))
}

fn lane(lanes: &mut Vec<String>, name: &str) -> usize {
    match lanes.iter().position(|existing| existing == name) {
        Some(ix) => ix,
        None => {
            lanes.push(name.to_string());
            lanes.len() - 1
        }
    }
}

/// A mermaid sequence diagram or flowchart as lanes and steps.
fn parse_mermaid(source: &str, routes: &[String]) -> Option<(Vec<String>, Vec<DiagramStep>)> {
    let mut lines = source
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty());
    let kind = lines.next()?;
    let mut lanes: Vec<String> = Vec::new();
    let mut steps = Vec::new();
    let warns = |text: &str| routes.iter().any(|route| step_calls(text, route));
    if kind.starts_with("sequenceDiagram") {
        let mut aliases: Vec<(String, String)> = Vec::new();
        for line in lines {
            if let Some(rest) = line
                .strip_prefix("participant ")
                .or_else(|| line.strip_prefix("actor "))
            {
                let (id, name) = match rest.split_once(" as ") {
                    Some((id, name)) => (id.trim(), name.trim()),
                    None => (rest.trim(), rest.trim()),
                };
                aliases.push((id.to_string(), name.to_string()));
                lane(&mut lanes, name);
                continue;
            }
            let Some((arrow, text)) = line.split_once(':') else {
                continue;
            };
            let Some(arrow_at) = arrow.find(['-', '=']) else {
                continue;
            };
            let from = arrow[..arrow_at].trim();
            let to = arrow[arrow_at..]
                .trim_start_matches(['-', '>', 'x', ')', '=', '+'])
                .trim();
            if from.is_empty() || to.is_empty() {
                continue;
            }
            let name = |id: &str| {
                aliases
                    .iter()
                    .find(|(alias, _)| alias == id)
                    .map_or(id.to_string(), |(_, name)| name.clone())
            };
            let from = lane(&mut lanes, &name(from));
            let to = lane(&mut lanes, &name(to));
            let text = text.trim().to_string();
            steps.push(DiagramStep {
                from,
                to,
                warns: warns(&text),
                text,
            });
        }
    } else if kind.starts_with("graph") || kind.starts_with("flowchart") {
        for line in lines {
            let tokens: Vec<&str> = line.split_whitespace().collect();
            if tokens.len() < 3 {
                continue;
            }
            let (Some(from), Some(to)) = (tokens.first(), tokens.last()) else {
                continue;
            };
            let middle = tokens[1..tokens.len() - 1].join(" ");
            if !middle.contains("--") && !middle.contains("==") && !middle.contains(".-") {
                continue;
            }
            let text = middle
                .split('|')
                .nth(1)
                .map(|label| label.trim().to_string())
                .unwrap_or_default();
            let from = lane(&mut lanes, from);
            let to = lane(&mut lanes, to);
            steps.push(DiagramStep {
                from,
                to,
                warns: warns(&text),
                text,
            });
        }
    } else {
        return None;
    }
    (!steps.is_empty()).then_some((lanes, steps))
}

/// The chapter overview split into its text, its diagram and its concepts.
fn split_overview(
    overview: &str,
    routes: &[String],
) -> (Vec<ChapterParagraph>, Option<ChapterDiagram>, Vec<String>) {
    let mut blocks: Vec<String> = Vec::new();
    let mut fence: Option<String> = None;
    for line in overview.lines() {
        if let Some(current) = fence.as_mut() {
            current.push('\n');
            current.push_str(line);
            if line.trim_start().starts_with("```") {
                if let Some(done) = fence.take() {
                    blocks.push(done);
                }
            }
            continue;
        }
        if line.trim_start().starts_with("```") {
            fence = Some(line.to_string());
        } else if line.trim().is_empty() {
            blocks.push(String::new());
        } else {
            match blocks.last_mut() {
                Some(last) if !last.is_empty() && !last.starts_with("```") => {
                    last.push('\n');
                    last.push_str(line);
                }
                _ => blocks.push(line.to_string()),
            }
        }
    }
    blocks.extend(fence);
    let blocks: Vec<String> = blocks
        .into_iter()
        .filter(|block| !block.trim().is_empty())
        .collect();

    let mut paragraphs = Vec::new();
    let mut diagram = None;
    let mut concepts = Vec::new();
    let mut in_concepts = false;
    for (ix, block) in blocks.iter().enumerate() {
        let trimmed = block.trim();
        if let Some(body) = trimmed.strip_prefix("```mermaid") {
            let body = body.trim_end().trim_end_matches("```");
            if diagram.is_none()
                && let Some((lanes, steps)) = parse_mermaid(body, routes)
            {
                let title = ix
                    .checked_sub(1)
                    .and_then(|before| blocks.get(before))
                    .map(|before| before.trim())
                    .filter(|before| before.ends_with(':') && !before.contains('\n'))
                    .map(|before| before.trim_end_matches(':').to_string())
                    .unwrap_or_else(|| "How the parts connect".to_string());
                diagram = Some(ChapterDiagram {
                    title,
                    lanes,
                    steps,
                });
            }
            continue;
        }
        if trimmed.starts_with("```") {
            continue;
        }
        let heading = trimmed.trim_matches('*').trim_start_matches('#').trim();
        if heading.eq_ignore_ascii_case("concepts") {
            in_concepts = true;
            continue;
        }
        if in_concepts
            && trimmed
                .lines()
                .all(|line| line.trim_start().starts_with(['-', '*']))
        {
            concepts.extend(trimmed.lines().map(|line| {
                line.trim_start()
                    .trim_start_matches(['-', '*'])
                    .trim()
                    .to_string()
            }));
            continue;
        }
        in_concepts = false;
        // The title line of the diagram that follows.
        let next_is_diagram = blocks
            .get(ix + 1)
            .is_some_and(|next| next.trim_start().starts_with("```mermaid"));
        if next_is_diagram && trimmed.ends_with(':') && !trimmed.contains('\n') {
            continue;
        }
        let text = trimmed.split_whitespace().collect::<Vec<_>>().join(" ");
        let warns = text.contains("not a public contract");
        paragraphs.push(ChapterParagraph { text, warns });
    }
    (paragraphs, diagram, concepts)
}

/// The failed acceptance cases, by id.
fn failed_cases(state: &PanelState) -> BTreeSet<&str> {
    state
        .manual_results
        .iter()
        .flat_map(|(_, results)| results.cases.iter())
        .filter(|case| case.status == "fail")
        .map(|case| case.id.as_str())
        .collect()
}

fn file_problems(state: &PanelState, path: &str) -> Vec<String> {
    let mut problems = Vec::new();
    if let Some(saved) = &state.agent_saved {
        let on_file: Vec<_> = above_the_floor(&saved.findings)
            .into_iter()
            .filter(|finding| finding.file_path.as_deref() == Some(path))
            .collect();
        for severity in ["Critical", "High"] {
            let mut lines: Vec<u32> = on_file
                .iter()
                .filter(|finding| finding.severity.as_deref() == Some(severity))
                .filter_map(|finding| finding.line_start)
                .collect();
            let count = on_file
                .iter()
                .filter(|finding| finding.severity.as_deref() == Some(severity))
                .count();
            if count == 0 {
                continue;
            }
            lines.sort_unstable();
            let name = plural(
                count,
                &format!("{severity} finding"),
                &format!("{severity} findings"),
            );
            problems.push(match lines.as_slice() {
                [] => name,
                [line] => format!("{name}: line {line}"),
                lines => format!(
                    "{name}: lines {}",
                    lines
                        .iter()
                        .map(u32::to_string)
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
            });
        }
    }
    let failed = failed_cases(state);
    let cases: Vec<&str> = state
        .acceptance_findings
        .get(path)
        .into_iter()
        .flatten()
        .map(String::as_str)
        .filter(|case| failed.contains(case))
        .collect();
    if !cases.is_empty() {
        problems.push(format!("Failed cases: {}", cases.join(", ")));
    }
    problems
}

/// Your notes on chapter `chapter` in the open round of the draft.
fn chapter_notes(state: &PanelState, title: &str) -> Vec<String> {
    state
        .rounds
        .last()
        .filter(|round| round.is_open())
        .map(|round| {
            round
                .items
                .iter()
                .filter(|item: &&Item| {
                    item.source == Source::You && item.title.as_deref() == Some(title)
                })
                .map(|item| item.body.trim().to_string())
                .collect()
        })
        .unwrap_or_default()
}

/// The chapter tab of chapter `chapter` (from 0). None without a guide or
/// with no such chapter.
pub fn chapter_tab(state: &PanelState, chapter: usize) -> Option<ChapterTab> {
    let loaded = state.guide.as_ref()?;
    let guide = &loaded.envelope.guide;
    let section = guide.sections.get(chapter)?;
    let count = guide.sections.len();
    let routes = internal_routes(loaded);
    let (paragraphs, diagram, concepts) = split_overview(&section.overview, &routes);
    let files = section
        .diffs
        .iter()
        .map(|diff| {
            let name = file_name(&diff.file);
            let dir = diff
                .file
                .strip_suffix(name.as_str())
                .unwrap_or_default()
                .to_string();
            ChapterFile {
                path: diff.file.clone(),
                name,
                dir,
                added: state.file_stats.get(&diff.file).map(|stat| stat.added),
                summary: diff.summary.replace('`', ""),
                problems: file_problems(state, &diff.file),
            }
        })
        .collect();
    let read = loaded.is_reviewed(chapter);
    let read_count = (0..count).filter(|ix| loaded.is_reviewed(*ix)).count();
    let next_chapter = chapter + 1 < count;
    let (main_button, main_next) = match (read, next_chapter) {
        (false, true) => (
            format!("Mark as read, go to chapter {}", chapter + 2),
            ChapterNext::Chapter(chapter + 1),
        ),
        (false, false) => (
            "Mark as read, back to the guide".to_string(),
            ChapterNext::Guide,
        ),
        (true, true) => (
            format!("Go to chapter {}", chapter + 2),
            ChapterNext::Chapter(chapter + 1),
        ),
        (true, false) => ("Back to the guide".to_string(), ChapterNext::Guide),
    };
    Some(ChapterTab {
        chapter,
        count,
        title: section.title.clone(),
        position: format!("Chapter {} of {count}", chapter + 1),
        previous: chapter
            .checked_sub(1)
            .and_then(|before| Some((before, chapter_name(before, guide.sections.get(before)?)))),
        next: guide
            .sections
            .get(chapter + 1)
            .map(|after| (chapter + 1, chapter_name(chapter + 1, after))),
        visual: guide
            .diagram
            .as_ref()
            .map(|diagram| guide_visual(state, diagram)),
        paragraphs,
        diagram,
        concepts,
        files,
        notes: chapter_notes(state, &note_title(chapter, &section.title)),
        read,
        read_line: format!("{read_count} of {count} read"),
        main_button,
        main_next,
    })
}

/// What the diff of a chapter file shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DiffShow {
    /// The guide's picks and the lines of the findings, the rest folded.
    #[default]
    Picks,
    WholeFile,
}

/// The diff of one file of a chapter.
#[derive(Clone, Debug, PartialEq)]
pub struct ChapterDiff {
    pub path: String,
    pub name: String,
    /// "new file" or "changed".
    pub kind: &'static str,
    pub added: u32,
    /// "Guide's picks · 3 places".
    pub picks_label: String,
    pub rows: Vec<DiffRow>,
}

/// The significant words of a text, for matching a finding with the
/// acceptance finding that it explains.
fn words(text: &str) -> BTreeSet<String> {
    text.split(|character: char| !character.is_alphanumeric())
        .filter(|word| word.len() >= 4)
        .map(str::to_lowercase)
        .collect()
}

/// The failed case that a finding on `lines` explains: of the acceptance
/// findings on the same lines with a failed case, the one whose text shares
/// the most words with the finding.
fn explained_case(
    acceptance: &[AcceptanceFinding],
    failed: &BTreeSet<&str>,
    path: &str,
    lines: (u32, u32),
    text: &str,
) -> Option<String> {
    let finding_words = words(text);
    acceptance
        .iter()
        .filter(|finding| {
            finding.file == path && finding.line <= lines.1 && finding.end_line >= lines.0
        })
        .filter_map(|finding| {
            let case = finding
                .cases
                .iter()
                .find(|case| failed.contains(case.as_str()))?;
            let shared = words(&finding.what).intersection(&finding_words).count();
            Some((shared, finding.end_line - finding.line, case.clone()))
        })
        // The most shared words first, then the narrowest lines.
        .min_by(|left, right| right.0.cmp(&left.0).then(left.1.cmp(&right.1)))
        .map(|(_, _, case)| case)
}

/// The lines of `file` that call one of `routes`.
fn route_lines(file: &DiffFile, routes: &[String]) -> Vec<u32> {
    file.lines
        .iter()
        .enumerate()
        .filter(|(_, text)| {
            routes.iter().any(|route| {
                text.match_indices(route.as_str()).any(|(at, _)| {
                    !text[at + route.len()..].chars().next().is_some_and(|next| {
                        next.is_alphanumeric() || next == '/' || next == '-' || next == '_'
                    })
                })
            })
        })
        .map(|(ix, _)| ix as u32 + 1)
        .collect()
}

/// The first two sentences of a finding's first paragraph, without
/// backticks: the finding tab has the whole text.
fn card_text(text: &str) -> String {
    let paragraph = text
        .split("\n\n")
        .map(str::trim)
        .find(|paragraph| !paragraph.is_empty())
        .unwrap_or_default()
        .replace('`', "")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let mut end = paragraph.len();
    let mut found = 0;
    for (at, _) in paragraph.match_indices(['.', '?', '!']) {
        let next = paragraph[at + 1..].chars().next();
        if next.is_none_or(char::is_whitespace) {
            found += 1;
            if found == 2 {
                end = at + 1;
                break;
            }
        }
    }
    paragraph[..end].to_string()
}

/// The diff of `path` in chapter `chapter`: the guide's picks under their
/// headings, or the whole file, with the findings above the floor as red
/// bars and cards, and the calls of internal routes as orange bars. `opened`
/// are the folds that you opened.
pub fn chapter_diff(
    state: &PanelState,
    chapter: usize,
    path: &str,
    file: &DiffFile,
    show: DiffShow,
    opened: &[RangeInclusive<u32>],
) -> Option<ChapterDiff> {
    let loaded = state.guide.as_ref()?;
    let section = loaded.envelope.guide.sections.get(chapter)?;
    let picks: Vec<_> = section
        .picks
        .iter()
        .filter(|pick| pick.file == path)
        .collect();
    let routes = internal_routes(loaded);
    let failed = failed_cases(state);

    let findings: Vec<_> = state
        .agent_saved
        .as_ref()
        .map(|saved| above_the_floor(&saved.findings))
        .unwrap_or_default()
        .into_iter()
        .filter(|finding| finding.file_path.as_deref() == Some(path))
        .filter_map(|finding| {
            let key = format!("agent:{}", finding.id);
            let edit = finding_edit(state, &key);
            // Your lines in the draft win over the agent's lines.
            let lines = match &edit {
                Some(edit) => edit.lines?,
                None => {
                    let first = finding.line_start?;
                    (first, finding.line_end.unwrap_or(first).max(first))
                }
            };
            let case = explained_case(
                &state.acceptance_finding_lines,
                &failed,
                path,
                lines,
                &finding.text,
            )
            .map(|case| format!("{case} failed"));
            let card = FindingCard {
                key: key.into(),
                severity: finding.severity.clone().map(Into::into),
                case: case.clone().map(Into::into),
                lines: FindingCard::lines_label(lines.0, lines.1).into(),
                text: card_text(&finding.text).into(),
                ticked: edit.as_ref().is_some_and(|edit| edit.ticked),
            };
            Some((lines, case, card))
        })
        .collect();

    let mut shown: Vec<RangeInclusive<u32>> = opened.to_vec();
    match show {
        DiffShow::WholeFile => shown.push(1..=file.line_count()),
        DiffShow::Picks => {
            shown.extend(
                picks
                    .iter()
                    .map(|pick| pick.line_start..=pick.line_end.max(pick.line_start)),
            );
            shown.extend(findings.iter().map(|((first, last), _, _)| *first..=*last));
        }
    }
    let mut marks: Vec<Mark> = findings
        .iter()
        .map(|((first, last), case, _)| Mark {
            lines: *first..=*last,
            kind: LineMark::Finding,
            tag: case.clone().map(Into::into),
        })
        .collect();
    marks.extend(route_lines(file, &routes).into_iter().map(|line| Mark {
        lines: line..=line,
        kind: LineMark::InternalRoute,
        tag: Some("internal route".into()),
    }));
    let rows = diff_rows(file, &shown, &marks);
    let headings = picks
        .iter()
        .enumerate()
        .map(|(ix, pick)| {
            (
                pick.line_start,
                DiffRow::Heading {
                    title: format!("{} · {}", ix + 1, pick.heading).into(),
                    why: pick.reason.clone().into(),
                },
            )
        })
        .collect();
    let cards = findings
        .into_iter()
        .map(|((_, last), _, card)| (last, DiffRow::Card(card)))
        .collect();
    Some(ChapterDiff {
        path: path.to_string(),
        name: file_name(path),
        kind: file.kind(),
        added: state
            .file_stats
            .get(path)
            .map(|stat| stat.added)
            .unwrap_or(file.added.len() as u32),
        picks_label: format!("Guide's picks · {}", plural(picks.len(), "place", "places")),
        rows: with_headings_and_cards(rows, headings, cards),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{guide_diff::row_summary, test_support::FixtureReview};

    const HARNESS: &str = ".agents/skills/context-mcp-qa/scripts/harness.mjs";

    fn state_of(target: &str) -> Option<(FixtureReview, PanelState)> {
        let Some(review) = FixtureReview::load(target).expect("load the fixture") else {
            eprintln!("skipped: zed8/review-cycle/fixtures is missing");
            return None;
        };
        let github = review.github();
        let state = review.panel_state(&github);
        Some((review, state))
    }

    #[test]
    fn chapter_2_of_pr_47233_shows_its_text_its_diagram_its_concepts_and_its_file() {
        let Some((_review, state)) = state_of("pr-47233") else {
            return;
        };
        let tab = chapter_tab(&state, 1).expect("chapter 2");
        assert_eq!(tab.title, "The harness");
        assert_eq!(tab.position, "Chapter 2 of 3");
        assert_eq!(
            tab.previous,
            Some((0, "1 · The skill and its plugin link".to_string()))
        );
        assert_eq!(tab.next, Some((2, "3 · The smoke check".to_string())));

        let paragraphs: Vec<(&str, bool)> = tab
            .paragraphs
            .iter()
            .map(|paragraph| (&paragraph.text[..20], paragraph.warns))
            .collect();
        assert_eq!(
            paragraphs,
            vec![
                ("`harness.mjs` holds ", false),
                ("The harness calls in", true)
            ]
        );

        let diagram = tab.diagram.as_ref().expect("the sequence diagram");
        assert_eq!(diagram.title, "The instance lifecycle");
        assert_eq!(diagram.lanes, vec!["harness", "n8n"]);
        let steps: Vec<(&str, usize, usize, bool)> = diagram
            .steps
            .iter()
            .map(|step| (step.text.as_str(), step.from, step.to, step.warns))
            .collect();
        assert_eq!(
            steps,
            vec![
                ("spawn n8n start", 0, 1, false),
                ("poll readiness and settings", 0, 1, false),
                ("POST owner setup", 0, 1, true),
                ("PATCH mcp settings", 0, 1, true),
                ("GET mcp api-key", 0, 1, true),
                ("MCP over client or rawMcp", 0, 1, false),
                ("SIGTERM, delete folder", 0, 1, false),
            ]
        );
        assert_eq!(tab.concepts.len(), 2);
        assert!(tab.concepts[0].starts_with("`availableInMCP` is a workflow setting."));

        assert_eq!(
            tab.files,
            vec![ChapterFile {
                path: HARNESS.to_string(),
                name: "harness.mjs".to_string(),
                dir: ".agents/skills/context-mcp-qa/scripts/".to_string(),
                added: Some(480),
                summary: "New harness module with eight exports for scenario scripts.".to_string(),
                problems: vec![
                    "3 High findings: lines 97, 99, 161".to_string(),
                    "Failed cases: AT5, AT8, AT9, X1".to_string(),
                ],
            }]
        );
        assert_eq!(tab.read_line, "0 of 3 read");
        assert_eq!(tab.main_button, "Mark as read, go to chapter 3");
        assert_eq!(tab.main_next, ChapterNext::Chapter(2));
        assert!(tab.notes.is_empty());
    }

    #[test]
    fn chapter_2_sits_on_the_harness_of_the_small_visual() {
        let Some((_review, state)) = state_of("pr-47233") else {
            return;
        };
        let tab = chapter_tab(&state, 1).expect("chapter 2");
        let visual = tab.visual.as_ref().expect("the visual");
        let lit: Vec<&str> = tab
            .lit_parts()
            .into_iter()
            .map(|ix| visual.parts[ix].id.as_str())
            .collect();
        assert_eq!(lit, vec!["harness"]);
    }

    #[test]
    fn a_flowchart_has_one_lane_per_node_and_the_last_chapter_goes_back_to_the_guide() {
        let Some((_review, mut state)) = state_of("pr-47233") else {
            return;
        };
        let tab = chapter_tab(&state, 0).expect("chapter 1");
        let diagram = tab.diagram.as_ref().expect("the flowchart");
        assert_eq!(
            diagram.lanes,
            vec![
                "SKILL.md",
                "smoke.mjs",
                "scenario",
                "harness.mjs",
                "n8n",
                "cli_deps"
            ]
        );
        assert_eq!(diagram.steps.len(), 6);
        assert_eq!(
            (
                diagram.steps[0].from,
                diagram.steps[0].to,
                diagram.steps[0].text.as_str()
            ),
            (0, 1, "new")
        );
        assert_eq!(tab.previous, None);
        assert_eq!(tab.files.len(), 2);
        assert!(
            tab.paragraphs
                .iter()
                .any(|paragraph| paragraph.text.starts_with("Start here: read"))
        );
        assert_eq!(tab.concepts.len(), 1);

        state.guide.as_mut().expect("the guide").envelope.reviewed = vec![true, true, false];
        let last = chapter_tab(&state, 2).expect("chapter 3");
        assert_eq!(last.diagram, None);
        assert_eq!(last.next, None);
        assert_eq!(last.read_line, "2 of 3 read");
        assert_eq!(last.main_button, "Mark as read, back to the guide");
        assert_eq!(last.main_next, ChapterNext::Guide);
        assert_eq!(chapter_tab(&state, 3), None);
    }

    fn harness_file(review: &FixtureReview) -> DiffFile {
        crate::guide_diff::load_diff_file(&review.review_dir(), None, HARNESS)
            .expect("harness.mjs in the diff")
    }

    #[test]
    fn the_diff_of_the_harness_shows_the_three_picks_with_the_findings_under_their_lines() {
        let Some((review, state)) = state_of("pr-47233") else {
            return;
        };
        let file = harness_file(&review);
        let diff = chapter_diff(&state, 1, HARNESS, &file, DiffShow::Picks, &[]).expect("the diff");
        assert_eq!(diff.name, "harness.mjs");
        assert_eq!(diff.kind, "new file");
        assert_eq!(diff.added, 480);
        assert_eq!(diff.picks_label, "Guide's picks · 3 places");
        assert_eq!(
            row_summary(&diff.rows),
            [
                "Lines 1 to 93",
                "# 1 · How n8n starts",
                "94",
                "95",
                "96",
                "97 red [AT5 failed]",
                "card agent:gr-02",
                "98",
                "99 red [AT9 failed]",
                "card agent:gr-01",
                "Lines 100 to 155",
                "# 2 · MCP access",
                "156",
                "157 orange [internal route]",
                "158",
                "159",
                "160",
                "161 red",
                "162 red [internal route]",
                "163 red",
                "164 red [X1 failed]",
                "card agent:br-01",
                "Lines 165 to 181",
                "# 3 · Owner setup",
                "182 orange [internal route]",
                "183",
                "184",
                "185",
                "186",
                "187",
                "188",
                "189",
                "190",
                "191",
                "192",
                "193",
                "194",
                "Lines 195 to 480",
            ]
        );
        let cards: Vec<&FindingCard> = diff
            .rows
            .iter()
            .filter_map(|row| match row {
                DiffRow::Card(card) => Some(card),
                _ => None,
            })
            .collect();
        assert_eq!(cards[2].lines.as_ref(), "lines 161 to 164");
        assert_eq!(cards[2].severity.as_deref(), Some("High"));
        assert_eq!(cards[2].case.as_deref(), Some("X1 failed"));
        assert!(
            cards[0]
                .text
                .starts_with("What happens here when the shell is set up for a dev n8n?")
        );
        assert!(!cards[0].text.contains('`'));
    }

    #[test]
    fn the_whole_file_and_an_opened_fold_show_more_lines() {
        let Some((review, state)) = state_of("pr-47233") else {
            return;
        };
        let file = harness_file(&review);
        let whole =
            chapter_diff(&state, 1, HARNESS, &file, DiffShow::WholeFile, &[]).expect("the diff");
        let summary = row_summary(&whole.rows);
        assert!(
            !summary.iter().any(|row| row.starts_with("Line")),
            "no fold in the whole file"
        );
        assert_eq!(
            summary.iter().filter(|row| row.starts_with("card")).count(),
            3
        );
        assert_eq!(summary.iter().filter(|row| row.starts_with('#')).count(), 3);

        let opened =
            chapter_diff(&state, 1, HARNESS, &file, DiffShow::Picks, &[1..=93]).expect("the diff");
        let summary = row_summary(&opened.rows);
        assert_eq!(summary[0], "1");
        assert!(!summary.contains(&"Lines 1 to 93".to_string()));
    }
}

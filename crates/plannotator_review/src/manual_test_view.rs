//! The Acceptance test results tab: every test case of the `acceptance-test` skill
//! with its proof. The skill writes `results.json` into the `acceptance-test`
//! folder of the review. The tab reads it, shows the evidence files, and
//! writes back the "Include in the PR review" box of each case.

use editor::{Editor, EditorEvent};
use gpui::{
    App, AppContext as _, ClipboardEntry, ClipboardItem, Context, Entity, EventEmitter, FocusHandle, Focusable,
    FontWeight, ObjectFit, PathPromptOptions, Render, Subscription, Window, img, px,
};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use crate::review_state::{AcceptanceOverview, CaseDetail, CaseTone, EvidenceTab, acceptance_overview, case_detail};
use std::collections::HashSet;
use theme::ThemeColors;
use ui::{Checkbox, ContextMenu, PopoverMenu, ToggleState, Tooltip, prelude::*};
use util::ResultExt as _;
use workspace::item::{Item, ItemEvent};

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManualTestResults {
    #[serde(default)]
    pub target: String,
    #[serde(default)]
    pub sha: String,
    #[serde(default)]
    pub instance: String,
    #[serde(default)]
    pub started_at: String,
    #[serde(default)]
    pub ended_at: String,
    #[serde(default)]
    pub cases: Vec<TestCase>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TestCase {
    pub id: String,
    #[serde(default)]
    pub title: String,
    /// The inventory items of the charter that this case covers, such as
    /// `R1`, `B3` or `E-roles`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub covers: Vec<String>,
    #[serde(default)]
    pub precondition: String,
    #[serde(default)]
    pub steps: Vec<String>,
    #[serde(default)]
    pub expected: String,
    #[serde(default)]
    pub observed: String,
    #[serde(default)]
    pub telemetry: String,
    /// `pass`, `fail` or `blocked`.
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub error: String,
    /// `high`, `medium` or `low`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub priority: String,
    /// The result of each run of a case that ran more than once.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub runs: Vec<String>,
    /// The evidence files of each step, by step. The skill may leave it out.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub step_evidence: Vec<Vec<String>>,
    /// Paths relative to the `acceptance-test` folder.
    #[serde(default)]
    pub evidence: Vec<String>,
    /// Flagged for the PR: Post to PR sends it, and `agent-review` puts it in
    /// its review body until it is posted.
    #[serde(default)]
    pub include: bool,
    /// Your comment for the PR author.
    #[serde(default)]
    pub note: String,
    /// The evidence files that go with the comment. `None` means the first
    /// image or GIF of the case.
    #[serde(default)]
    pub attach: Option<Vec<String>>,
    /// When the Acceptance test thread posted the case on the PR.
    #[serde(default)]
    pub posted_at: String,
    /// `you` for a case that you reported in the tab. The skill keeps
    /// these cases when it runs again.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub by: String,
    /// `note` for a screenshot with your text and no steps.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub kind: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaseKind {
    Steps,
    Screenshot,
}

impl TestCase {
    pub fn failed(&self) -> bool {
        !self.is_note() && self.status != "pass"
    }

    pub fn is_yours(&self) -> bool {
        self.by == "you"
    }

    pub fn is_note(&self) -> bool {
        self.kind == "note"
    }

    /// The title of your own case. Its first title puts it in the review
    /// draft, and with no title it leaves the draft.
    pub fn set_title(&mut self, title: &str) {
        let had_title = !self.title.trim().is_empty();
        self.title = title.trim().to_string();
        match (had_title, !self.title.is_empty()) {
            (false, true) => self.include = true,
            (_, false) => self.include = false,
            (true, true) => {}
        }
    }

    /// The images and GIFs of the case, frames last.
    pub fn images(&self) -> Vec<&str> {
        let mut images: Vec<&str> = self.evidence.iter().map(String::as_str).filter(|path| is_image(Path::new(path))).collect();
        images.sort_by_key(|path| is_frame(path));
        images
    }

    /// The evidence files that go with the comment.
    pub fn attached(&self) -> Vec<String> {
        match &self.attach {
            Some(attach) => attach.clone(),
            None => self.images().first().map(|path| vec![path.to_string()]).unwrap_or_default(),
        }
    }

    /// Flagged and not yet posted. Your own cases post only with the round.
    pub fn to_post(&self) -> bool {
        self.include && self.posted_at.is_empty() && !self.is_yours()
    }
}

impl ManualTestResults {
    pub fn counts(&self) -> (usize, usize, usize) {
        let count = |status: &str| self.cases.iter().filter(|case| case.status == status).count();
        (count("pass"), count("fail"), count("blocked"))
    }
}

/// Reads `results.json`. A failed case with no `include` is ticked: it goes
/// into the review draft until you untick it.
pub fn load_results(path: &Path) -> Option<ManualTestResults> {
    let bytes = std::fs::read(path).ok()?;
    let parse = || -> serde_json::Result<ManualTestResults> {
        let mut value: serde_json::Value = serde_json::from_slice(&bytes)?;
        if let Some(cases) = value.get_mut("cases").and_then(|cases| cases.as_array_mut()) {
            for case in cases.iter_mut().filter_map(|case| case.as_object_mut()) {
                if !case.contains_key("include") {
                    let failed = case.get("status").and_then(|status| status.as_str()) == Some("fail");
                    case.insert("include".to_string(), serde_json::Value::Bool(failed));
                }
            }
        }
        serde_json::from_value(value)
    };
    parse()
        .map_err(|error| log::warn!("plannotator: cannot read {}: {error}", path.display()))
        .ok()
}

/// Ticks or unticks one case for the review draft, and keeps every other field.
pub fn write_include(path: &Path, id: &str, include: bool) -> anyhow::Result<()> {
    let mut value: serde_json::Value = serde_json::from_slice(&std::fs::read(path)?)?;
    let cases = value
        .get_mut("cases")
        .and_then(|cases| cases.as_array_mut())
        .ok_or_else(|| anyhow::anyhow!("no cases in {}", path.display()))?;
    let case = cases
        .iter_mut()
        .find(|case| case.get("id").and_then(|case_id| case_id.as_str()) == Some(id))
        .ok_or_else(|| anyhow::anyhow!("no case {id} in {}", path.display()))?;
    case["include"] = serde_json::Value::Bool(include);
    std::fs::write(path, serde_json::to_vec_pretty(&value)?)?;
    Ok(())
}

/// Sets which screenshots of one case go with the post, and keeps every other field.
pub fn write_attach(path: &Path, id: &str, attach: &[String]) -> anyhow::Result<()> {
    let mut value: serde_json::Value = serde_json::from_slice(&std::fs::read(path)?)?;
    let case = value
        .get_mut("cases")
        .and_then(|cases| cases.as_array_mut())
        .and_then(|cases| {
            cases
                .iter_mut()
                .find(|case| case.get("id").and_then(|case_id| case_id.as_str()) == Some(id))
        })
        .ok_or_else(|| anyhow::anyhow!("no case {id} in {}", path.display()))?;
    case["attach"] = serde_json::json!(attach);
    std::fs::write(path, serde_json::to_vec_pretty(&value)?)?;
    Ok(())
}

/// Sets `postedAt` of the posted cases, keeping every other field.
fn write_posted(path: &Path, case_ids: &[String], at: &str) -> anyhow::Result<()> {
    let mut value: serde_json::Value = serde_json::from_slice(&std::fs::read(path)?)?;
    if let Some(cases) = value.get_mut("cases").and_then(|cases| cases.as_array_mut()) {
        for entry in cases {
            let id = entry.get("id").and_then(|id| id.as_str()).map(str::to_string);
            if id.is_some_and(|id| case_ids.contains(&id)) {
                entry["postedAt"] = serde_json::Value::String(at.to_string());
            }
        }
    }
    std::fs::write(path, serde_json::to_vec_pretty(&value)?)?;
    Ok(())
}

/// A new case of yours with the next free id: `Y1`, `Y2`, and so on. It
/// stays out of the review draft until it has a title.
pub fn new_your_case(results: &ManualTestResults, kind: CaseKind) -> TestCase {
    let next = results
        .cases
        .iter()
        .filter_map(|case| case.id.strip_prefix('Y')?.parse::<u32>().ok())
        .max()
        .unwrap_or(0)
        + 1;
    TestCase {
        id: format!("Y{next}"),
        by: "you".to_string(),
        kind: match kind {
            CaseKind::Steps => String::new(),
            CaseKind::Screenshot => "note".to_string(),
        },
        status: match kind {
            CaseKind::Steps => "fail".to_string(),
            CaseKind::Screenshot => "note".to_string(),
        },
        include: false,
        attach: Some(Vec::new()),
        ..Default::default()
    }
}

/// Writes all of your own case: replaces the entry with its id, or adds it.
pub fn write_your_case(path: &Path, case: &TestCase) -> anyhow::Result<()> {
    let mut value: serde_json::Value = serde_json::from_slice(&std::fs::read(path)?)?;
    let entry = serde_json::to_value(case)?;
    let cases = value
        .as_object_mut()
        .ok_or_else(|| anyhow::anyhow!("{} is not an object", path.display()))?
        .entry("cases")
        .or_insert_with(|| serde_json::json!([]))
        .as_array_mut()
        .ok_or_else(|| anyhow::anyhow!("no cases in {}", path.display()))?;
    match cases.iter_mut().find(|existing| existing.get("id").and_then(|id| id.as_str()) == Some(case.id.as_str())) {
        Some(existing) => *existing = entry,
        None => cases.push(entry),
    }
    std::fs::write(path, serde_json::to_vec_pretty(&value)?)?;
    Ok(())
}

pub fn delete_case(path: &Path, id: &str) -> anyhow::Result<()> {
    let mut value: serde_json::Value = serde_json::from_slice(&std::fs::read(path)?)?;
    if let Some(cases) = value.get_mut("cases").and_then(|cases| cases.as_array_mut()) {
        cases.retain(|case| case.get("id").and_then(|id| id.as_str()) != Some(id));
    }
    std::fs::write(path, serde_json::to_vec_pretty(&value)?)?;
    Ok(())
}

/// Writes your part of one case (`include`, `note`, `attach`) into the
/// file, and keeps every other field as the skill wrote it.
fn write_case(path: &Path, case: &TestCase) -> anyhow::Result<()> {
    let mut value: serde_json::Value = serde_json::from_slice(&std::fs::read(path)?)?;
    let cases = value
        .get_mut("cases")
        .and_then(|cases| cases.as_array_mut())
        .ok_or_else(|| anyhow::anyhow!("no cases in {}", path.display()))?;
    for entry in cases {
        if entry.get("id").and_then(|id| id.as_str()) == Some(case.id.as_str()) {
            entry["include"] = serde_json::Value::Bool(case.include);
            entry["note"] = serde_json::Value::String(case.note.clone());
            if let Some(attach) = &case.attach {
                entry["attach"] = serde_json::json!(attach);
            }
        }
    }
    std::fs::write(path, serde_json::to_vec_pretty(&value)?)?;
    Ok(())
}

/// One PR comment with the flagged cases that are not posted yet.
#[derive(Clone, Debug, PartialEq)]
pub struct PrComment {
    pub body: String,
    /// Absolute paths, as `gh pr comment --attach` takes them. The body
    /// links each one by the same path, and `gh` swaps in the uploaded URL.
    pub attachments: Vec<PathBuf>,
    pub case_ids: Vec<String>,
}

pub fn pr_comment(results: &ManualTestResults, folder: &Path) -> PrComment {
    let cases: Vec<&TestCase> = results.cases.iter().filter(|case| case.to_post()).collect();
    let sha = &results.sha[..results.sha.len().min(7)];
    let place = if results.instance.is_empty() || results.instance.contains("localhost") || results.instance.contains("127.0.0.1") {
        format!("a local build of `{sha}`")
    } else {
        format!("{} at `{sha}`", results.instance)
    };
    let count = match cases.len() {
        1 => "1 case to look at".to_string(),
        count => format!("{count} cases to look at"),
    };
    let mut parts = vec![format!("Acceptance test on {place}. {count}.")];
    let mut attachments = Vec::new();
    for case in &cases {
        parts.push(format!("### {} · {}", case.id, case.title));
        let outcome = [("Expected", &case.expected), ("Observed", &case.observed)]
            .into_iter()
            .filter(|(_, text)| !text.is_empty())
            .map(|(label, text)| format!("{label}: {text}"))
            .collect::<Vec<_>>()
            .join("<br>");
        let note = case.note.trim();
        let details_outcome = if note.is_empty() {
            if !outcome.is_empty() {
                parts.push(outcome.clone());
            }
            String::new()
        } else {
            parts.push(note.to_string());
            outcome
        };
        if !case.steps.is_empty() || !details_outcome.is_empty() {
            let mut details = "<details><summary>Steps</summary>\n\n".to_string();
            for (ix, step) in case.steps.iter().enumerate() {
                details.push_str(&format!("{}. {step}\n", ix + 1));
            }
            if !details_outcome.is_empty() {
                details.push_str(&format!("\n{details_outcome}\n"));
            }
            details.push_str("\n</details>");
            parts.push(details);
        }
        let images: Vec<String> = case
            .attached()
            .iter()
            .map(|file| {
                let path = folder.join(file);
                let link = format!("![{}](<{}>)", case.id, path.display());
                attachments.push(path);
                link
            })
            .collect();
        if !images.is_empty() {
            parts.push(images.join("\n"));
        }
    }
    PrComment {
        body: parts.join("\n\n") + "\n",
        attachments,
        case_ids: cases.iter().map(|case| case.id.clone()).collect(),
    }
}

pub(crate) fn is_image(path: &Path) -> bool {
    matches!(
        path.extension().and_then(|ext| ext.to_str()).map(|ext| ext.to_ascii_lowercase()).as_deref(),
        Some("png" | "jpg" | "jpeg" | "gif" | "webp")
    )
}

#[derive(Debug, PartialEq)]
enum EvidenceBlock {
    Text(String),
    Code(String),
}

/// Splits an evidence file into runs of prose and runs of code or log lines.
/// The acceptance test writes its transcripts as notes ("# AT3 on …",
/// "Run 1: open …") mixed with JSON, requests and command output. Notes read
/// better in the UI font; only the code and logs keep the buffer font.
/// Scripts and data files are code as a whole.
fn evidence_blocks(path: &Path, text: &str) -> Vec<EvidenceBlock> {
    let prose_file = matches!(
        path.extension().and_then(|ext| ext.to_str()).map(|ext| ext.to_ascii_lowercase()).as_deref(),
        Some("txt" | "md") | None
    );
    if !prose_file {
        return vec![EvidenceBlock::Code(text.trim_end().to_string())];
    }
    let mut blocks: Vec<EvidenceBlock> = Vec::new();
    for line in text.trim_end().lines() {
        let code = if line.trim().is_empty() {
            // A blank line stays with the run before it.
            matches!(blocks.last(), Some(EvidenceBlock::Code(_)))
        } else {
            is_code_line(line)
        };
        match (blocks.last_mut(), code) {
            (Some(EvidenceBlock::Code(run)), true) | (Some(EvidenceBlock::Text(run)), false) => {
                run.push('\n');
                run.push_str(line);
            }
            (_, true) => blocks.push(EvidenceBlock::Code(line.to_string())),
            (_, false) => blocks.push(EvidenceBlock::Text(line.to_string())),
        }
    }
    for block in &mut blocks {
        let (EvidenceBlock::Code(run) | EvidenceBlock::Text(run)) = block;
        let trimmed_length = run.trim_end().len();
        run.truncate(trimmed_length);
    }
    blocks
}

fn is_code_line(line: &str) -> bool {
    if line.starts_with(char::is_whitespace) {
        return true;
    }
    let line = line.trim_end();
    if line.starts_with('#') {
        return false;
    }
    if line.starts_with(['{', '}', '[', ']', '"', '\'', '<', '>', '$', '|', '`']) {
        return true;
    }
    let first_word = line.split_whitespace().next().unwrap_or_default();
    if matches!(first_word, "GET" | "POST" | "PUT" | "PATCH" | "DELETE" | "HEAD" | "OPTIONS") {
        return true;
    }
    // A single token, such as a status code, or a table or log row.
    !line.contains(' ') || line.contains(" | ")
}

fn is_frame(path: &str) -> bool {
    path.contains("-frame-")
}

/// Post comment in the preview: the Review panel posts it with `gh`. A
/// tick puts a case in the review draft or takes it out, as the dock does.
pub enum ManualTestEvent {
    Post(PrComment),
    Tick { case_id: String, include: bool },
}

enum PostState {
    Idle,
    Posting,
    Failed(String),
}

pub struct ManualTestView {
    path: PathBuf,
    results: ManualTestResults,
    selected: usize,
    /// The evidence tab of the open case, by its index.
    evidence_tab: usize,
    /// The large screenshot of the Screenshots tab, by its index.
    shot: usize,
    /// The case groups that you closed, by title.
    collapsed: HashSet<&'static str>,
    /// Edit on the draft card shows your comment and the screenshots.
    editing: bool,
    /// Your comment on the selected case.
    note_editor: Entity<Editor>,
    /// The tab shows the PR comment instead of the cases.
    preview: bool,
    post_state: PostState,
    /// Set while the editor gets the text of a newly selected case, so that
    /// the text is not saved back as an edit.
    loading_note: bool,
    /// The fields of your own case.
    fields: YourFields,
    /// Keys of manual items that you changed in the Draft tab.
    edited_in_draft: Vec<String>,
    /// Ids of the cases that a sent round already took as they are now.
    sent_in_round: Vec<String>,
    error: Option<String>,
    focus_handle: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

struct YourFields {
    title: Entity<Editor>,
    steps: Entity<Editor>,
    expected: Entity<Editor>,
    observed: Entity<Editor>,
}

impl ManualTestView {
    pub fn new(path: PathBuf, results: ManualTestResults, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let selected = results.cases.iter().position(TestCase::failed).unwrap_or(0);
        let note_editor = cx.new(|cx| {
            let mut editor = Editor::auto_height(3, 12, window, cx);
            editor.set_placeholder_text(
                "What should the PR author know about this case? The steps and the screenshots go with it.",
                window,
                cx,
            );
            editor
        });
        let note_subscription = cx.subscribe(&note_editor, |this, _, event: &EditorEvent, cx| {
            if matches!(event, EditorEvent::BufferEdited) && !this.loading_note {
                this.save_note(cx);
            }
        });
        let field = |placeholder: &str, single_line: bool, window: &mut Window, cx: &mut Context<Self>| {
            let placeholder = placeholder.to_string();
            cx.new(|cx| {
                let mut editor =
                    if single_line { Editor::single_line(window, cx) } else { Editor::auto_height(2, 10, window, cx) };
                editor.set_placeholder_text(&placeholder, window, cx);
                editor
            })
        };
        let fields = YourFields {
            title: field("What is wrong, in a few words", true, window, cx),
            steps: field("One step per line", false, window, cx),
            expected: field("What should happen", false, window, cx),
            observed: field("What happens", false, window, cx),
        };
        let mut subscriptions = vec![note_subscription];
        for editor in [&fields.title, &fields.steps, &fields.expected, &fields.observed] {
            subscriptions.push(cx.subscribe(editor, |this, _, event: &EditorEvent, cx| {
                if matches!(event, EditorEvent::BufferEdited) && !this.loading_note {
                    this.save_fields(cx);
                }
            }));
        }
        let mut view = Self {
            path,
            results,
            selected,
            evidence_tab: 0,
            shot: 0,
            collapsed: HashSet::new(),
            editing: false,
            note_editor,
            preview: false,
            post_state: PostState::Idle,
            loading_note: false,
            fields,
            edited_in_draft: Vec::new(),
            sent_in_round: Vec::new(),
            error: None,
            focus_handle: cx.focus_handle(),
            _subscriptions: subscriptions,
        };
        view.load_note(window, cx);
        view
    }

    fn load_note(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let case = self.results.cases.get(self.selected).cloned().unwrap_or_default();
        self.loading_note = true;
        self.note_editor.update(cx, |editor, cx| {
            editor.set_placeholder_text(
                if case.is_yours() {
                    "Your text for the PR author: what you see, and what you expect instead."
                } else {
                    "What should the PR author know about this case? The steps and the screenshots go with it."
                },
                window,
                cx,
            );
            editor.set_text(case.note.clone(), window, cx)
        });
        if case.is_yours() {
            let texts = [
                (&self.fields.title, case.title.clone()),
                (&self.fields.steps, case.steps.join("\n")),
                (&self.fields.expected, case.expected.clone()),
                (&self.fields.observed, case.observed.clone()),
            ];
            for (editor, text) in texts {
                editor.update(cx, |editor, cx| editor.set_text(text, window, cx));
            }
        }
        self.loading_note = false;
    }

    /// Saves the fields of your own case.
    fn save_fields(&mut self, cx: &mut Context<Self>) {
        let text = |editor: &Entity<Editor>| editor.read(cx).text(cx);
        let (title, steps, expected, observed) =
            (text(&self.fields.title), text(&self.fields.steps), text(&self.fields.expected), text(&self.fields.observed));
        self.change_your_case(cx, |case| {
            case.set_title(&title);
            case.steps = steps.lines().map(str::trim).filter(|step| !step.is_empty()).map(str::to_string).collect();
            case.expected = expected.trim().to_string();
            case.observed = observed.trim().to_string();
        });
    }

    /// Changes the selected case when it is yours, and writes it.
    fn change_your_case(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut TestCase)) {
        let Some(case) = self.results.cases.get_mut(self.selected).filter(|case| case.is_yours()) else {
            return;
        };
        let before = case.clone();
        change(case);
        if *case == before {
            return;
        }
        self.error = write_your_case(&self.path, case).err().map(|error| format!("Cannot save the case: {error:#}"));
        cx.notify();
    }

    pub fn new_case(&mut self, kind: CaseKind, window: &mut Window, cx: &mut Context<Self>) {
        self.save_note(cx);
        let case = new_your_case(&self.results, kind);
        if let Err(error) = write_your_case(&self.path, &case) {
            self.error = Some(format!("Cannot save the case: {error:#}"));
            cx.notify();
            return;
        }
        self.results.cases.push(case);
        self.preview = false;
        self.selected = self.results.cases.len() - 1;
        self.evidence_tab = 0;
        self.shot = 0;
        self.load_note(window, cx);
        window.focus(&self.fields.title.focus_handle(cx), cx);
        cx.notify();
    }

    fn delete_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(case) = self.results.cases.get(self.selected).filter(|case| case.is_yours()).cloned() else {
            return;
        };
        if let Err(error) = delete_case(&self.path, &case.id) {
            self.error = Some(format!("Cannot delete the case: {error:#}"));
            cx.notify();
            return;
        }
        self.results.cases.remove(self.selected);
        self.selected = self.selected.min(self.results.cases.len().saturating_sub(1));
        self.load_note(window, cx);
        cx.notify();
    }

    fn set_status(&mut self, status: &str, cx: &mut Context<Self>) {
        let status = status.to_string();
        self.change_your_case(cx, |case| case.status = status);
    }

    /// The folder for the screenshots of your cases.
    fn your_folder(&self) -> PathBuf {
        self.folder().join("you")
    }

    /// Adds image files to your selected case: Zed8 keeps its own copy, so
    /// the case does not depend on the source file.
    fn add_images(&mut self, files: Vec<(Vec<u8>, String)>, cx: &mut Context<Self>) {
        let Some(case) = self.results.cases.get(self.selected).filter(|case| case.is_yours()).cloned() else {
            return;
        };
        let folder = self.your_folder();
        let mut added = Vec::new();
        for (bytes, extension) in files {
            let mut number = case.evidence.len() + added.len() + 1;
            let name = loop {
                let name = format!("{}-{number}.{extension}", case.id);
                if !folder.join(&name).exists() {
                    break name;
                }
                number += 1;
            };
            match std::fs::create_dir_all(&folder).and_then(|()| std::fs::write(folder.join(&name), &bytes)) {
                Ok(()) => added.push(format!("you/{name}")),
                Err(error) => self.error = Some(format!("Cannot save the screenshot: {error}")),
            }
        }
        self.change_your_case(cx, |case| {
            case.evidence.extend(added.iter().cloned());
            case.attach = Some(case.images().into_iter().map(str::to_string).collect());
        });
    }

    fn add_image_files(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        let mut files = Vec::new();
        for path in paths.into_iter().filter(|path| is_image(path)) {
            let extension = path.extension().and_then(|ext| ext.to_str()).unwrap_or("png").to_ascii_lowercase();
            match std::fs::read(&path) {
                Ok(bytes) => files.push((bytes, extension)),
                Err(error) => self.error = Some(format!("Cannot read {}: {error}", path.display())),
            }
        }
        self.add_images(files, cx);
    }

    fn remove_image(&mut self, file: String, cx: &mut Context<Self>) {
        self.change_your_case(cx, |case| {
            case.evidence.retain(|path| *path != file);
            case.attach = Some(case.images().into_iter().map(str::to_string).collect());
        });
    }

    /// `screencapture -i`: you select the area or the window yourself.
    fn take_screenshot(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let target = std::env::temp_dir().join(format!("zed8-screenshot-{}.png", std::process::id()));
        std::fs::remove_file(&target).ok();
        cx.spawn_in(window, async move |this, cx| {
            let status = util::command::new_command("screencapture").arg("-i").arg(&target).status().await;
            this.update(cx, |this, cx| match status {
                Ok(_) if target.exists() => {
                    this.add_image_files(vec![target.clone()], cx);
                    std::fs::remove_file(&target).log_err();
                }
                // Esc in screencapture: no file, and nothing to add.
                Ok(_) => {}
                Err(error) => {
                    this.error = Some(format!("Cannot run screencapture: {error}"));
                    cx.notify();
                }
            })
            .log_err();
        })
        .detach();
    }

    fn paste_image(&mut self, cx: &mut Context<Self>) {
        let images: Vec<(Vec<u8>, String)> = cx
            .read_from_clipboard()
            .map(|item| {
                item.entries()
                    .iter()
                    .filter_map(|entry| match entry {
                        ClipboardEntry::Image(image) => {
                            Some((image.bytes.clone(), image.format.extension().to_string()))
                        }
                        _ => None,
                    })
                    .collect()
            })
            .unwrap_or_default();
        if images.is_empty() {
            self.error = Some("The clipboard has no image.".to_string());
            cx.notify();
            return;
        }
        self.error = None;
        self.add_images(images, cx);
    }

    fn add_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Add screenshots".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = paths.await {
                this.update(cx, |this, cx| this.add_image_files(paths, cx)).log_err();
            }
        })
        .detach();
    }

    /// Manual items of the open round that you changed in the Draft tab.
    pub fn set_edited_in_draft(&mut self, keys: Vec<String>, cx: &mut Context<Self>) {
        if self.edited_in_draft != keys {
            self.edited_in_draft = keys;
            cx.notify();
        }
    }

    fn is_edited_in_draft(&self, case: &TestCase) -> bool {
        self.edited_in_draft.iter().any(|key| *key == format!("manual:{}", case.id))
    }

    pub fn set_sent_in_round(&mut self, case_ids: Vec<String>, cx: &mut Context<Self>) {
        if self.sent_in_round != case_ids {
            self.sent_in_round = case_ids;
            cx.notify();
        }
    }

    fn is_sent_in_round(&self, case: &TestCase) -> bool {
        self.sent_in_round.contains(&case.id)
    }

    fn save_note(&mut self, cx: &mut Context<Self>) {
        let note = self.note_editor.read(cx).text(cx);
        let Some(case) = self.results.cases.get_mut(self.selected) else {
            return;
        };
        if case.note == note {
            return;
        }
        case.note = note;
        write_case(&self.path, case).log_err();
        cx.notify();
    }

    fn toggle_attach(&mut self, file: String, cx: &mut Context<Self>) {
        let Some(case) = self.results.cases.get_mut(self.selected) else {
            return;
        };
        let mut attach = case.attached();
        match attach.iter().position(|attached| *attached == file) {
            Some(ix) => {
                attach.remove(ix);
            }
            None => attach.push(file),
        }
        case.attach = Some(attach);
        write_case(&self.path, case).log_err();
        cx.notify();
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The file changed on disk. Your comment in the editor stays: it is
    /// the newest text, and the file has it a moment later.
    pub fn set_results(&mut self, mut results: ManualTestResults, cx: &mut Context<Self>) {
        if results != self.results {
            self.selected = self.selected.min(results.cases.len().saturating_sub(1));
            let note = self.note_editor.read(cx).text(cx);
            if let Some(case) = results.cases.get_mut(self.selected) {
                case.note = note;
            }
            self.results = results;
            // Posted from elsewhere, for example by Claude: the preview has
            // nothing left to show, so the tab goes back to the cases.
            if self.preview && !self.results.cases.iter().any(TestCase::to_post) {
                self.show_cases(cx);
            }
            cx.notify();
        }
    }

    /// Leaves the preview of the PR comment.
    pub fn show_cases(&mut self, cx: &mut Context<Self>) {
        self.preview = false;
        self.post_state = PostState::Idle;
        cx.notify();
    }

    fn folder(&self) -> PathBuf {
        self.path.parent().map(Path::to_path_buf).unwrap_or_default()
    }

    fn select(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.save_note(cx);
        self.selected = ix;
        self.evidence_tab = 0;
        self.shot = 0;
        self.editing = false;
        self.load_note(window, cx);
        cx.notify();
    }

    #[cfg(any(test, feature = "test-support"))]
    /// Opens the case with `id`, as a click on its row does.
    pub fn select_case(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(index) = self.results.cases.iter().position(|case| case.id == id) {
            self.select(index, window, cx);
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    #[cfg(test)]
    pub fn results(&self) -> &ManualTestResults {
        &self.results
    }

    /// Ticks or unticks a case for the review draft. The Review panel puts
    /// it in the draft, so the dock shows the tick at once.
    fn set_ticked(&mut self, index: usize, include: bool, cx: &mut Context<Self>) {
        let Some(case) = self.results.cases.get_mut(index) else {
            return;
        };
        if case.include == include {
            return;
        }
        case.include = include;
        let case_id = case.id.clone();
        if let Err(error) = write_include(&self.path, &case_id, include) {
            self.error = Some(format!("Cannot save the tick: {error:#}"));
        }
        cx.emit(ManualTestEvent::Tick { case_id, include });
        cx.notify();
    }

    fn post(&mut self, cx: &mut Context<Self>) {
        let comment = pr_comment(&self.results, &self.folder());
        if comment.case_ids.is_empty() {
            return;
        }
        self.post_state = PostState::Posting;
        cx.emit(ManualTestEvent::Post(comment));
        cx.notify();
    }

    /// The panel posted the comment, or failed to.
    pub fn post_finished(&mut self, case_ids: &[String], result: Result<(), String>, cx: &mut Context<Self>) {
        match result {
            Ok(()) => {
                let at = chrono::Utc::now().to_rfc3339();
                for case in self.results.cases.iter_mut().filter(|case| case_ids.contains(&case.id)) {
                    case.posted_at = at.clone();
                }
                write_posted(&self.path, case_ids, &at).log_err();
                self.preview = false;
                self.post_state = PostState::Idle;
            }
            Err(error) => self.post_state = PostState::Failed(error),
        }
        cx.notify();
    }

    fn copy_repro(&self, cx: &mut Context<Self>) {
        let Some(case) = self.results.cases.get(self.selected) else {
            return;
        };
        let mut text = format!("{} · {}\n\nPrecondition: {}\n\n", case.id, case.title, case.precondition);
        for (ix, step) in case.steps.iter().enumerate() {
            text.push_str(&format!("{}. {step}\n", ix + 1));
        }
        text.push_str(&format!("\nExpected: {}\nObserved: {}\n", case.expected, case.observed));
        if !case.error.is_empty() {
            text.push_str(&format!("Error: {}\n", case.error));
        }
        cx.write_to_clipboard(ClipboardItem::new_string(text));
    }

    fn tone_color(tone: CaseTone) -> Color {
        match tone {
            CaseTone::Pass => Color::Success,
            CaseTone::Fail => Color::Error,
            CaseTone::Blocked => Color::Warning,
            CaseTone::Note => Color::Accent,
            CaseTone::Pending => Color::Muted,
        }
    }

    fn status_label(status: &str) -> (&'static str, Color) {
        let tone = CaseTone::of(status);
        let label = match tone {
            CaseTone::Note => "Note",
            CaseTone::Pass => "Pass",
            CaseTone::Fail => "Fail",
            CaseTone::Blocked => "Blocked",
            CaseTone::Pending => "Pending",
        };
        (label, Self::tone_color(tone))
    }

    /// A result or a count in a thin border of its color.
    fn status_chip(text: &'static str, color: Color, cx: &App) -> impl IntoElement {
        div()
            .flex_none()
            .px(px(3.5))
            .rounded_sm()
            .border_1()
            .border_color(color.color(cx).opacity(0.33))
            .child(Label::new(text).size(LabelSize::Small).color(color))
    }

    fn render_new_case_menu(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let view = cx.entity().downgrade();
        PopoverMenu::new("new-case-menu")
            .menu(move |window, cx| {
                let view = view.clone();
                Some(ContextMenu::build(window, cx, move |menu, _, _| {
                    let steps_view = view.clone();
                    let screenshot_view = view;
                    menu.entry("Case", None, move |window, cx| {
                        steps_view
                            .update(cx, |this, cx| this.new_case(CaseKind::Steps, window, cx))
                            .log_err();
                    })
                    .entry("Screenshot case", None, move |window, cx| {
                        screenshot_view
                            .update(cx, |this, cx| this.new_case(CaseKind::Screenshot, window, cx))
                            .log_err();
                    })
                }))
            })
            .trigger(
                Button::new("new-case", "New case")
                    .style(ButtonStyle::Subtle)
                    .start_icon(Icon::new(IconName::Plus).size(IconSize::XSmall).color(Color::Muted))
                    .end_icon(Icon::new(IconName::ChevronDown).size(IconSize::XSmall).color(Color::Muted)),
            )
    }

    /// The status bar: the result and the draft count, New case and the
    /// evidence folder. Under it, the line of the run.
    fn render_toolbar(&self, overview: &AcceptanceOverview, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.theme().colors().clone();
        let folder = self.folder();
        let charter = folder.join("charter.md");
        let result_color = if overview.done { Color::Success } else { Color::Accent };
        v_flex()
            .w_full()
            .flex_none()
            .child(
                h_flex()
                    .debug_selector(|| "acceptance-status-bar".into())
                    .h(px(32.))
                    .pl(px(10.5))
                    .pr(px(5.25))
                    .gap(px(7.))
                    .border_b_1()
                    .border_color(colors.border_variant)
                    .child(div().size(px(5.25)).flex_none().rounded_full().bg(result_color.color(cx)))
                    .child(Label::new(overview.result.clone()).color(result_color))
                    .when_some(overview.blocked.clone(), |bar, blocked| {
                        bar.child(Label::new(blocked).color(Color::Warning))
                    })
                    .child(Label::new(overview.draft.clone()).color(Color::Accent))
                    .child(div().flex_1())
                    .child(self.render_new_case_menu(cx))
                    .child(
                        IconButton::new("evidence-folder", IconName::Folder)
                            .icon_size(IconSize::Small)
                            .icon_color(Color::Muted)
                            .tooltip(Tooltip::text("Open the evidence folder"))
                            .on_click(move |_, _, cx| cx.reveal_path(&folder)),
                    ),
            )
            .child(
                h_flex()
                    .px(px(10.5))
                    .py(px(7.))
                    .gap_1()
                    .border_b_1()
                    .border_color(colors.border_variant)
                    .child(
                        div().min_w_0().child(
                            Label::new(overview.run_line.clone())
                                .size(LabelSize::Small)
                                .color(Color::Muted)
                                .truncate(),
                        ),
                    )
                    .when(charter.exists(), |line| {
                        line.child(Label::new("·").size(LabelSize::Small).color(Color::Muted)).child(
                            Button::new("open-charter", "charter.md")
                                .style(ButtonStyle::Transparent)
                                .label_size(LabelSize::Small)
                                .color(Color::Muted)
                                .tooltip(Tooltip::text("Open the charter of the run"))
                                .on_click(move |_, _, cx| cx.open_with_system(&charter)),
                        )
                    }),
            )
    }

    fn render_list(&self, overview: &AcceptanceOverview, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.theme().colors().clone();
        let selected_bg = colors.element_selected;
        let hover = colors.ghost_element_hover;
        let groups = overview.groups.iter().map(|group| {
            let title = group.title;
            let open = !self.collapsed.contains(title);
            let rows = group.cases.iter().map(|row| {
                let index = row.index;
                let tick_selector = format!("case-tick-{}", row.id);
                let row_selector = format!("case-row-{}", row.id);
                h_flex()
                    .id(SharedString::from(row_selector.clone()))
                    .debug_selector(move || row_selector)
                    .w_full()
                    .h(px(24.5))
                    .pl(px(17.5))
                    .pr(px(3.5))
                    .gap(px(7.))
                    .rounded_sm()
                    .cursor_pointer()
                    .when(index == self.selected, |row| row.bg(selected_bg))
                    .hover(move |style| style.bg(hover))
                    .on_click(cx.listener(move |this, _, window, cx| this.select(index, window, cx)))
                    .child(
                        div().flex_none().debug_selector(move || tick_selector).child(
                            Checkbox::new(
                                SharedString::from(format!("case-tick-{}", row.id)),
                                if row.ticked { ToggleState::Selected } else { ToggleState::Unselected },
                            )
                            .on_click(cx.listener(move |this, state: &ToggleState, _, cx| {
                                this.set_ticked(index, *state == ToggleState::Selected, cx)
                            })),
                        ),
                    )
                    .child(div().min_w(px(30.)).flex_none().child(Label::new(row.id.clone()).color(Color::Muted).single_line()))
                    .child(div().flex_1().min_w_0().child(Label::new(row.title.clone()).truncate()))
                    .when(row.shots > 0, |line| {
                        line.child(
                            h_flex()
                                .flex_none()
                                .gap(px(1.75))
                                .child(Icon::new(IconName::Image).size(IconSize::XSmall).color(Color::Muted))
                                .child(Label::new(row.shots.to_string()).size(LabelSize::Small).color(Color::Muted)),
                        )
                    })
                    .child(
                        Label::new(row.run.clone())
                            .size(LabelSize::Small)
                            .color(Self::tone_color(row.tone)),
                    )
            });
            let header_selector = format!("case-group-{title}");
            v_flex()
                .w_full()
                .child(
                    h_flex()
                        .id(SharedString::from(header_selector.clone()))
                        .debug_selector(move || header_selector)
                        .h(px(24.5))
                        .px(px(3.5))
                        .gap(px(5.25))
                        .rounded_sm()
                        .cursor_pointer()
                        .hover(move |style| style.bg(hover))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if !this.collapsed.remove(title) {
                                this.collapsed.insert(title);
                            }
                            cx.notify();
                        }))
                        .child(
                            Icon::new(if open { IconName::ChevronDown } else { IconName::ChevronRight })
                                .size(IconSize::XSmall)
                                .color(Color::Muted),
                        )
                        .child(div().flex_1().child(Label::new(title).weight(FontWeight::MEDIUM)))
                        .child(Label::new(group.meta.clone()).size(LabelSize::Small).color(Color::Muted)),
                )
                .when(open, |group| group.children(rows))
        });
        // 300 px as on the board, and less in a narrow pane, so the open
        // case keeps most of the width.
        v_flex()
            .w(relative(0.35))
            .max_w(px(300.))
            .min_w(px(180.))
            .flex_none()
            .h_full()
            .p(px(3.5))
            .border_r_1()
            .border_color(colors.border_variant)
            .child(
                v_flex()
                    .id("cases")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .children(groups),
            )
            .when_some(overview.hint.clone(), |list, hint| {
                list.child(
                    div()
                        .flex_none()
                        .px(px(3.5))
                        .py(px(7.))
                        .child(Label::new(hint).size(LabelSize::Small).color(Color::Muted)),
                )
            })
    }

    fn render_field(label: &str, body: impl IntoElement) -> impl IntoElement {
        v_flex()
            .min_w_0()
            .child(Label::new(label.to_uppercase()).size(LabelSize::Small).color(Color::Muted))
            .child(body)
    }

    fn render_steps(&self, detail: &CaseDetail, selected_step: Option<usize>) -> impl IntoElement {
        v_flex().children(detail.steps.iter().enumerate().map(|(ix, step)| {
            let number = ix + 1;
            h_flex()
                .items_start()
                .gap(px(7.))
                .child(div().w(px(12.)).flex_none().child(Label::new(number.to_string()).color(Color::Muted)))
                .child(div().flex_1().min_w_0().child(Label::new(step.text.clone())))
                .when_some(step.evidence.clone(), |line, evidence| {
                    line.child(Label::new(evidence).size(LabelSize::Small).color(
                        if selected_step == Some(number) { Color::Accent } else { Color::Muted },
                    ))
                })
        }))
    }

    fn render_facts(&self, case: &TestCase, detail: &CaseDetail, selected_step: Option<usize>) -> AnyElement {
        let text = |text: &str| Label::new(text.to_string()).into_any_element();
        let mut cells: Vec<(&'static str, AnyElement, bool)> = Vec::new();
        if !case.precondition.is_empty() {
            cells.push(("Precondition", text(&case.precondition), false));
        }
        if detail.screenshots.is_empty() {
            if !detail.steps.is_empty() {
                cells.push(("Steps", self.render_steps(detail, selected_step).into_any_element(), false));
            }
            if !case.expected.is_empty() {
                cells.push(("Expected", text(&case.expected), false));
            }
            if !case.observed.is_empty() {
                cells.push(("Observed", text(&case.observed), false));
            }
            if !case.covers.is_empty() {
                cells.push(("Covers", text(&case.covers.join(", ")), false));
            }
            if !case.telemetry.is_empty() {
                cells.push(("Telemetry", text(&case.telemetry), false));
            }
        } else {
            let mut covers = case.covers.join(", ");
            if !case.telemetry.is_empty() {
                covers = format!("{covers} · telemetry: {}", case.telemetry);
            }
            cells.push(("Covers", text(&covers), false));
            if !case.expected.is_empty() {
                cells.push(("Expected", text(&case.expected), true));
            }
            if case.failed() && !case.observed.is_empty() {
                cells.push(("Observed", text(&case.observed), true));
            }
        }
        let grid = div()
            .grid()
            .grid_cols(2)
            .gap_x(px(21.))
            .gap_y(px(7.))
            .children(cells.into_iter().map(|(label, body, full)| {
                div().min_w_0().when(full, |cell| cell.col_span(2)).child(Self::render_field(label, body))
            }));
        v_flex()
            .id("case-facts")
            .flex_none()
            .max_h(relative(0.45))
            .overflow_y_scroll()
            .px(px(14.))
            .pb(px(7.))
            .gap(px(7.))
            .child(grid)
            .when(!detail.screenshots.is_empty() && !detail.steps.is_empty(), |facts| {
                facts.child(Self::render_field("Steps", self.render_steps(detail, selected_step)))
            })
            .into_any_element()
    }

    fn render_evidence_tabs(&self, detail: &CaseDetail, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.theme().colors().clone();
        let accent = colors.text_accent;
        let tabs = detail.tabs.iter().enumerate().map(|(ix, tab)| {
            let active = ix == self.evidence_tab;
            let selector = format!("evidence-tab-{}", tab.label());
            h_flex()
                .id(SharedString::from(selector.clone()))
                .debug_selector(move || selector)
                .h_full()
                .px(px(10.5))
                .gap(px(5.25))
                .cursor_pointer()
                .when(active, |tab| tab.border_b_1().border_color(accent))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.evidence_tab = ix;
                    cx.notify();
                }))
                .child(Label::new(tab.label()).color(if active { Color::Default } else { Color::Muted }))
                .when_some(
                    match tab {
                        EvidenceTab::Screenshots(count) => Some(*count),
                        EvidenceTab::File(_) => None,
                    },
                    |tab, count| tab.child(Label::new(count.to_string()).size(LabelSize::Small).color(Color::Muted)),
                )
        });
        h_flex()
            .h(px(28.))
            .flex_none()
            .pl(px(7.))
            .border_t_1()
            .border_b_1()
            .border_color(colors.border_variant)
            .bg(colors.tab_bar_background)
            .children(tabs)
    }

    fn render_screenshots(&self, detail: &CaseDetail, cx: &mut Context<Self>) -> AnyElement {
        let colors = cx.theme().colors().clone();
        let folder = self.folder();
        let count = detail.screenshots.len();
        let shot_ix = self.shot.min(count.saturating_sub(1));
        let Some(shot) = detail.screenshots.get(shot_ix) else {
            return div().into_any_element();
        };
        let number = shot_ix + 1;
        let large_path = folder.join(&shot.path);
        let open = large_path.clone();
        let mut place = format!("{number} of {count}");
        if let Some(step) = shot.step {
            place.push_str(&format!(" · Step {step}"));
        }
        let file = Path::new(&shot.path).file_name().and_then(|name| name.to_str()).unwrap_or("").to_string();
        let large_selector = format!("screenshot-large-{number}");
        let thumbs = detail.screenshots.iter().enumerate().map(|(ix, thumb)| {
            let picked = ix == shot_ix;
            let selector = format!("screenshot-thumb-{}", ix + 1);
            v_flex()
                .id(SharedString::from(selector.clone()))
                .debug_selector(move || selector)
                .flex_none()
                .gap(px(2.))
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.shot = ix;
                    cx.notify();
                }))
                .child(
                    div()
                        .w(px(116.))
                        .h(px(96.))
                        .rounded_sm()
                        .overflow_hidden()
                        .border_1()
                        .border_color(if picked { colors.border_focused } else { colors.border_variant })
                        .bg(colors.panel_background)
                        .child(img(folder.join(&thumb.path)).size_full().object_fit(ObjectFit::Cover)),
                )
                .child(
                    div().w(px(116.)).child(
                        Label::new(format!("{} · {}", ix + 1, thumb.caption))
                            .size(LabelSize::Small)
                            .color(if picked { Color::Default } else { Color::Muted })
                            .truncate(),
                    ),
                )
        });
        h_flex()
            .flex_1()
            .min_h_0()
            .items_start()
            .gap(px(10.5))
            .px(px(14.))
            .py(px(10.5))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .gap(px(5.25))
                    .child(
                        div()
                            .id(SharedString::from(large_selector.clone()))
                            .debug_selector(move || large_selector)
                            .flex_1()
                            .min_h_0()
                            .rounded_sm()
                            .overflow_hidden()
                            .border_1()
                            .border_color(colors.border_variant)
                            .bg(colors.panel_background)
                            .cursor_pointer()
                            .tooltip(Tooltip::text("Open full size"))
                            .on_click(move |_, _, cx| cx.open_with_system(&open))
                            .child(img(large_path).size_full().object_fit(ObjectFit::Contain)),
                    )
                    .child(
                        h_flex()
                            .gap(px(7.))
                            .child(Label::new(place).size(LabelSize::Small))
                            .child(
                                div().flex_1().min_w_0().child(
                                    Label::new(shot.caption.clone())
                                        .size(LabelSize::Small)
                                        .color(Color::Muted)
                                        .truncate(),
                                ),
                            )
                            .child(Label::new(file).size(LabelSize::Small).color(Color::Muted)),
                    ),
            )
            .child(
                v_flex()
                    .id("screenshot-strip")
                    .flex_none()
                    .h_full()
                    .gap(px(7.))
                    .overflow_y_scroll()
                    .children(thumbs),
            )
            .into_any_element()
    }

    fn render_evidence_body(&self, detail: &CaseDetail, cx: &mut Context<Self>) -> AnyElement {
        let tab = detail.tabs.get(self.evidence_tab.min(detail.tabs.len().saturating_sub(1)));
        match tab {
            Some(EvidenceTab::Screenshots(_)) => self.render_screenshots(detail, cx),
            Some(EvidenceTab::File(path)) => {
                let text = std::fs::read_to_string(self.folder().join(path))
                    .map(|text| text.chars().take(20_000).collect::<String>())
                    .unwrap_or_else(|error| format!("Cannot read {path}: {error}"));
                let blocks = evidence_blocks(Path::new(path), &text);
                v_flex()
                    .id("evidence-text")
                    .debug_selector(|| "evidence-text".into())
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px(px(14.))
                    .py(px(7.))
                    .gap(px(3.5))
                    .children(blocks.into_iter().map(|block| match block {
                        EvidenceBlock::Text(text) => Label::new(text).size(LabelSize::Small).into_any_element(),
                        EvidenceBlock::Code(text) => {
                            Label::new(text).size(LabelSize::Small).buffer_font(cx).into_any_element()
                        }
                    }))
                    .into_any_element()
            }
            None => div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .child(Label::new("This case has no evidence file.").color(Color::Muted))
                .into_any_element(),
        }
    }

    fn render_detail(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(case) = self.results.cases.get(self.selected).cloned() else {
            return v_flex()
                .flex_1()
                .p_6()
                .gap_1()
                .child(Label::new("No test cases yet.").color(Color::Muted))
                .child(
                    Label::new("Start the acceptance test, or add a case with New case.")
                        .size(LabelSize::Small)
                        .color(Color::Muted),
                )
                .into_any_element();
        };
        if case.is_yours() {
            return self.render_your_case(&case, cx);
        }
        let colors = cx.theme().colors().clone();
        let detail = case_detail(&case);
        let (status, color) = Self::status_label(&case.status);
        let selected_step = matches!(detail.tabs.get(self.evidence_tab), Some(EvidenceTab::Screenshots(_)))
            .then(|| detail.screenshots.get(self.shot).and_then(|shot| shot.step))
            .flatten();
        let band_color = if case.status == "blocked" { cx.theme().status().warning } else { cx.theme().status().error };
        v_flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(
                h_flex()
                    .flex_none()
                    .pt(px(10.5))
                    .pb(px(7.))
                    .px(px(14.))
                    .gap(px(7.))
                    .child(Label::new(case.id.clone()).color(Color::Muted))
                    .child(
                        div().min_w_0().child(
                            Label::new(case.title.clone())
                                .size(LabelSize::Large)
                                .weight(FontWeight::SEMIBOLD)
                                .truncate(),
                        ),
                    )
                    .child(Self::status_chip(status, color, cx))
                    .when(!detail.meta.is_empty(), |header| {
                        header.child(Label::new(detail.meta.clone()).size(LabelSize::Small).color(Color::Muted))
                    })
                    .child(div().flex_1())
                    .child(
                        Button::new("copy-repro", "Copy repro steps")
                            .style(ButtonStyle::Subtle)
                            .color(Color::Muted)
                            .on_click(cx.listener(|this, _, _, cx| this.copy_repro(cx))),
                    ),
            )
            .when_some(detail.reason.clone(), |pane, reason| {
                pane.child(
                    div()
                        .debug_selector(|| "case-reason".into())
                        .flex_none()
                        .mx(px(14.))
                        .mb(px(10.5))
                        .px(px(10.5))
                        .py(px(7.))
                        .rounded_sm()
                        .bg(band_color.opacity(0.1))
                        .border_1()
                        .border_color(band_color.opacity(0.25))
                        .child(Label::new(reason)),
                )
            })
            .child(self.render_facts(&case, &detail, selected_step))
            .child(self.render_evidence_tabs(&detail, cx))
            .child(self.render_evidence_body(&detail, cx))
            .child(self.render_draft_card(&case, &colors, cx))
            .into_any_element()
    }
}

impl ManualTestView {
    /// The tick of the open case: "In the review draft" with Edit, which
    /// shows your comment and the screenshots that go with it.
    fn render_draft_card(&self, case: &TestCase, colors: &ThemeColors, cx: &mut Context<Self>) -> impl IntoElement {
        let ticked = case.include;
        let posted = !case.posted_at.is_empty();
        let sent = ticked && !posted && self.is_sent_in_round(case);
        let attached = case.attached();
        let folder = self.folder();
        let index = self.selected;
        let hint = match (ticked, posted) {
            (_, true) => format!("Posted on the PR at {}", short_time(&case.posted_at)),
            (true, false) if sent => "Sent with a round. A change here puts it in the next draft".to_string(),
            (true, false) if self.is_edited_in_draft(case) => {
                "Edited in draft, so changes here do not reach it".to_string()
            }
            _ => "Add a comment and screenshots for the PR author".to_string(),
        };
        let thumbnails = case.images().into_iter().enumerate().map(|(ix, file)| {
            let picked = attached.iter().any(|attached| attached == file);
            let file = file.to_string();
            let name = Path::new(&file).file_name().and_then(|name| name.to_str()).unwrap_or("").to_string();
            div()
                .id(("attach", ix))
                .relative()
                .w(px(96.))
                .h(px(60.))
                .flex_none()
                .rounded_md()
                .overflow_hidden()
                .border_2()
                .border_color(if picked { colors.border_focused } else { colors.border_transparent })
                .cursor_pointer()
                .when(!picked, |thumb| thumb.opacity(0.55))
                .hover(|style| style.opacity(1.))
                .tooltip(Tooltip::text(if picked { format!("{name}\nAttached. Click to remove.") } else { format!("{name}\nClick to attach") }))
                .child(img(folder.join(&file)).size_full().object_fit(ObjectFit::Cover))
                .on_click(cx.listener(move |this, _, _, cx| this.toggle_attach(file.clone(), cx)))
        });
        let images = case.images().len();
        v_flex()
            .flex_none()
            .mx(px(14.))
            .mb(px(10.5))
            .px(px(10.5))
            .py(px(7.))
            .gap(px(7.))
            .rounded_md()
            .border_1()
            .border_color(colors.border_variant)
            .bg(colors.surface_background)
            .child(
                h_flex()
                    .gap(px(7.))
                    .child(
                        div().flex_none().debug_selector(|| "case-draft-tick".into()).child(
                            Checkbox::new("case-draft-tick", if ticked { ToggleState::Selected } else { ToggleState::Unselected })
                                .on_click(cx.listener(move |this, state: &ToggleState, _, cx| {
                                    this.set_ticked(index, *state == ToggleState::Selected, cx)
                                })),
                        ),
                    )
                    .child(
                        Label::new(if ticked { "In the review draft" } else { "Add to review draft" })
                            .weight(FontWeight::MEDIUM),
                    )
                    .child(
                        div().flex_1().min_w_0().child(
                            Label::new(hint)
                                .color(if posted || sent { Color::Success } else { Color::Muted })
                                .truncate(),
                        ),
                    )
                    .when(ticked && !posted, |line| {
                        line.child(
                            Button::new("edit-draft-case", if self.editing { "Done" } else { "Edit" })
                                .style(ButtonStyle::Subtle)
                                .label_size(LabelSize::Small)
                                .color(Color::Muted)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.editing = !this.editing;
                                    if this.editing {
                                        window.focus(&this.note_editor.focus_handle(cx), cx);
                                    }
                                    cx.notify();
                                })),
                        )
                    }),
            )
            .when(ticked && !posted && self.editing, |card| {
                card.child(
                    div()
                        .w_full()
                        .px_2()
                        .py_1p5()
                        .rounded_md()
                        .border_1()
                        .border_color(colors.border)
                        .bg(colors.editor_background)
                        .child(self.note_editor.clone()),
                )
                .child(
                    v_flex()
                        .gap_1()
                        .child(
                            Label::new(match images {
                                0 => "No screenshots in this case".to_string(),
                                _ => format!("SCREENSHOTS · {} OF {images} ATTACHED", attached.len()),
                            })
                            .size(LabelSize::Small)
                            .color(Color::Muted),
                        )
                        .child(h_flex().flex_wrap().gap_1p5().children(thumbnails)),
                )
            })
    }
}

impl ManualTestView {
    /// Your own case: its fields, your text and its screenshots, all saved as
    /// you type.
    fn render_your_case(&self, case: &TestCase, cx: &mut Context<Self>) -> AnyElement {
        let colors = cx.theme().colors().clone();
        let folder = self.folder();
        let field = |label: &'static str, editor: Entity<Editor>| {
            Self::render_field(
                label,
                div()
                    .w_full()
                    .px_2()
                    .py_1p5()
                    .rounded_md()
                    .border_1()
                    .border_color(colors.border)
                    .bg(colors.editor_background)
                    .child(editor),
            )
        };
        let mut form = v_flex().w(px(360.)).flex_none().gap_3().child(field("Title", self.fields.title.clone()));
        if !case.is_note() {
            let result = h_flex().gap_1().children([("fail", "Fail"), ("blocked", "Blocked"), ("pass", "Pass")].map(
                |(status, label)| {
                    Button::new(SharedString::from(format!("status-{status}")), label)
                        .style(if case.status == status { ButtonStyle::Filled } else { ButtonStyle::Subtle })
                        .label_size(LabelSize::Small)
                        .on_click(cx.listener(move |this, _, _, cx| this.set_status(status, cx)))
                },
            ));
            form = form
                .child(field("Steps", self.fields.steps.clone()))
                .child(field("Expected", self.fields.expected.clone()))
                .child(field("Observed", self.fields.observed.clone()))
                .child(Self::render_field("Result", result));
        }
        form = form.child(field(if case.is_note() { "Your text" } else { "Your comment" }, self.note_editor.clone()));

        let images: Vec<String> = case.images().into_iter().map(str::to_string).collect();
        let main = images.first().map(|file| folder.join(file));
        let thumbnails = images.iter().enumerate().map(|(ix, file)| {
            let remove = file.clone();
            div()
                .id(("your-shot", ix))
                .relative()
                .w(px(120.))
                .h(px(76.))
                .flex_none()
                .rounded_md()
                .overflow_hidden()
                .border_1()
                .border_color(colors.border)
                .child(img(folder.join(file)).size_full().object_fit(ObjectFit::Cover))
                .child(
                    div().absolute().top_1().right_1().child(
                        IconButton::new(("remove-shot", ix), IconName::Close)
                            .icon_size(IconSize::XSmall)
                            .style(ButtonStyle::Filled)
                            .tooltip(Tooltip::text("Remove from the case"))
                            .on_click(cx.listener(move |this, _, _, cx| this.remove_image(remove.clone(), cx))),
                    ),
                )
        });
        let skill_images: Vec<(String, String)> = self
            .results
            .cases
            .iter()
            .filter(|other| !other.is_yours())
            .flat_map(|other| other.images().into_iter().map(move |file| (other.id.clone(), file.to_string())))
            .collect();
        let view = cx.entity().downgrade();
        let from_skill = PopoverMenu::new("from-skill-evidence")
            .menu(move |window, cx| {
                let (view, skill_images) = (view.clone(), skill_images.clone());
                Some(ContextMenu::build(window, cx, move |mut menu, _, _| {
                    if skill_images.is_empty() {
                        return menu.header("The acceptance test has no screenshots yet");
                    }
                    for (id, file) in skill_images {
                        let name = Path::new(&file).file_name().and_then(|name| name.to_str()).unwrap_or("").to_string();
                        let view = view.clone();
                        menu = menu.entry(format!("{id} · {name}"), None, move |_, cx| {
                            let file = file.clone();
                            view.update(cx, |this, cx| {
                                let path = this.folder().join(&file);
                                this.add_image_files(vec![path], cx);
                            })
                            .ok();
                        });
                    }
                    menu
                }))
            })
            .trigger(
                Button::new("from-skill", "From the test run")
                    .style(ButtonStyle::Subtle)
                    .label_size(LabelSize::Small)
                    .end_icon(Icon::new(IconName::ChevronDown).size(IconSize::XSmall).color(Color::Muted)),
            );
        let add_buttons = h_flex()
            .gap_1()
            .flex_wrap()
            .child(
                Button::new("take-screenshot", "Take screenshot")
                    .style(ButtonStyle::Outlined)
                    .label_size(LabelSize::Small)
                    .start_icon(Icon::new(IconName::Screen).size(IconSize::XSmall))
                    .tooltip(Tooltip::text("Select an area or a window. Esc cancels."))
                    .on_click(cx.listener(|this, _, window, cx| this.take_screenshot(window, cx))),
            )
            .child(
                Button::new("paste-screenshot", "Paste")
                    .style(ButtonStyle::Subtle)
                    .label_size(LabelSize::Small)
                    .tooltip(Tooltip::text("Adds the image on the clipboard"))
                    .on_click(cx.listener(|this, _, _, cx| this.paste_image(cx))),
            )
            .child(
                Button::new("add-screenshot-file", "Add file")
                    .style(ButtonStyle::Subtle)
                    .label_size(LabelSize::Small)
                    .on_click(cx.listener(|this, _, window, cx| this.add_file(window, cx))),
            )
            .child(from_skill);
        let viewer: AnyElement = match main {
            Some(path) => div()
                .flex_1()
                .min_h_0()
                .rounded_md()
                .border_1()
                .border_color(colors.border)
                .overflow_hidden()
                .child(img(path).size_full().object_fit(ObjectFit::Contain))
                .into_any_element(),
            None => div()
                .flex_1()
                .min_h(px(160.))
                .flex()
                .items_center()
                .justify_center()
                .rounded_md()
                .border_1()
                .border_dashed()
                .border_color(colors.border)
                .child(Label::new("No screenshot yet").color(Color::Muted))
                .into_any_element(),
        };
        let (status, color) = Self::status_label(&case.status);
        let draft_line = if !case.posted_at.is_empty() {
            format!("Posted on the PR at {}", short_time(&case.posted_at))
        } else if self.is_sent_in_round(case) {
            "Sent with a round · A change here puts it in the next draft".to_string()
        } else if self.is_edited_in_draft(case) {
            "In the review draft · Edited in draft, so changes here do not reach it".to_string()
        } else {
            "In the review draft · It posts with the round".to_string()
        };
        v_flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(
                h_flex()
                    .px_4()
                    .py_2p5()
                    .gap_2()
                    .border_b_1()
                    .border_color(colors.border_variant)
                    .child(Label::new(case.id.clone()).color(Color::Muted))
                    .child(
                        div().flex_1().min_w_0().child(
                            Label::new(if case.title.is_empty() { "New case".to_string() } else { case.title.clone() })
                                .weight(FontWeight::SEMIBOLD)
                                .truncate(),
                        ),
                    )
                    .child(Label::new(status).size(LabelSize::Small).color(color))
                    .child(
                        Button::new("delete-your-case", "Delete")
                            .style(ButtonStyle::Subtle)
                            .label_size(LabelSize::Small)
                            .on_click(cx.listener(|this, _, window, cx| this.delete_selected(window, cx))),
                    ),
            )
            .when_some(self.error.clone(), |pane, error| {
                pane.child(div().px_4().pt_2().child(Label::new(error).size(LabelSize::Small).color(Color::Error)))
            })
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .items_start()
                    .gap_4()
                    .p_4()
                    .child(div().id("your-form").h_full().overflow_y_scroll().child(form))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .gap_2()
                            .child(viewer)
                            .child(h_flex().flex_wrap().gap_1p5().children(thumbnails))
                            .child(add_buttons),
                    ),
            )
            .child(
                h_flex()
                    .mx_4()
                    .mb_4()
                    .p_3()
                    .gap_2()
                    .rounded_lg()
                    .border_1()
                    .border_color(colors.border_variant)
                    .bg(colors.surface_background)
                    .child(Label::new("⚑").color(Color::Warning))
                    .child(Label::new(draft_line).size(LabelSize::Small).color(Color::Muted)),
            )
            .into_any_element()
    }

    /// The PR comment as it will be posted: each flagged case with your
    /// comment and screenshots, then Back and Post comment.
    fn render_preview(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.theme().colors().clone();
        let folder = self.folder();
        let comment = pr_comment(&self.results, &folder);
        let pr = self.results.target.strip_prefix("pr-").map(|number| format!("PR #{number}")).unwrap_or_else(|| "the PR".to_string());
        let cases: Vec<TestCase> = self.results.cases.iter().filter(|case| case.to_post()).cloned().collect();
        let sections = cases.iter().enumerate().map(|(ix, case)| {
            let (status, color) = Self::status_label(&case.status);
            let note = case.note.trim().to_string();
            let fallback = [("Expected", &case.expected), ("Observed", &case.observed)]
                .into_iter()
                .filter(|(_, text)| !text.is_empty())
                .map(|(label, text)| format!("{label}: {text}"))
                .collect::<Vec<_>>()
                .join("\n");
            let images = case.attached();
            let case_ix = self.results.cases.iter().position(|candidate| candidate.id == case.id).unwrap_or(0);
            v_flex()
                .gap_2()
                .p_3()
                .rounded_lg()
                .border_1()
                .border_color(colors.border_variant)
                .bg(colors.surface_background)
                .child(
                    h_flex()
                        .gap_2()
                        .child(Label::new(case.id.clone()).color(Color::Muted))
                        .child(div().flex_1().min_w_0().child(Label::new(case.title.clone()).weight(FontWeight::SEMIBOLD).truncate()))
                        .child(Label::new(status).size(LabelSize::Small).color(color))
                        .child(
                            Button::new(("edit-case", ix), "Edit")
                                .style(ButtonStyle::Subtle)
                                .label_size(LabelSize::Small)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.preview = false;
                                    this.select(case_ix, window, cx);
                                })),
                        ),
                )
                .child(if note.is_empty() {
                    v_flex()
                        .gap_0p5()
                        .child(Label::new(fallback).size(LabelSize::Small))
                        .child(Label::new("No comment from you: the expected and observed results stand in.").size(LabelSize::Small).color(Color::Warning))
                        .into_any_element()
                } else {
                    Label::new(note).into_any_element()
                })
                .when(!case.steps.is_empty(), |section| {
                    section.child(
                        Label::new(format!("▸ Steps ({}), expected and observed, folded", case.steps.len()))
                            .size(LabelSize::Small)
                            .color(Color::Muted),
                    )
                })
                .when(!images.is_empty(), |section| {
                    section.child(h_flex().flex_wrap().gap_2().children(images.iter().map(|file| {
                        div()
                            .w(px(220.))
                            .h(px(138.))
                            .rounded_md()
                            .overflow_hidden()
                            .border_1()
                            .border_color(colors.border)
                            .child(img(folder.join(file)).size_full().object_fit(ObjectFit::Contain))
                    })))
                })
        });
        let (status, status_color) = match &self.post_state {
            PostState::Idle => (
                format!(
                    "One comment on {pr} with {} screenshot{}, posted with gh under your account.",
                    comment.attachments.len(),
                    if comment.attachments.len() == 1 { "" } else { "s" }
                ),
                Color::Muted,
            ),
            PostState::Posting => ("Uploading the screenshots and posting…".to_string(), Color::Accent),
            PostState::Failed(error) => (error.clone(), Color::Error),
        };
        let posting = matches!(self.post_state, PostState::Posting);
        let body = comment.body.clone();
        v_flex()
            .flex_1()
            .min_h_0()
            .w_full()
            .child(
                div().id("pr-comment-preview").flex_1().min_h_0().overflow_y_scroll().child(
                    v_flex()
                        .max_w(px(860.))
                        .mx_auto()
                        .p_4()
                        .gap_3()
                        .child(
                            v_flex()
                                .gap_0p5()
                                .child(Label::new(format!("Comment for {pr}")).size(LabelSize::Large).weight(FontWeight::SEMIBOLD))
                                .child(Label::new(comment.body.lines().next().unwrap_or("").replace('`', "")).size(LabelSize::Small).color(Color::Muted)),
                        )
                        .children(sections),
                ),
            )
            .child(
                h_flex()
                    .w_full()
                    .px_4()
                    .py_2()
                    .gap_2()
                    .border_t_1()
                    .border_color(colors.border_variant)
                    .bg(colors.title_bar_background)
                    .child(div().flex_1().min_w_0().child(Label::new(status).size(LabelSize::Small).color(status_color).truncate()))
                    .child(
                        Button::new("copy-comment", "Copy Markdown")
                            .style(ButtonStyle::Subtle)
                            .label_size(LabelSize::Small)
                            .on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(body.clone()))),
                    )
                    .child(
                        Button::new("preview-back", "Back")
                            .style(ButtonStyle::Outlined)
                            .label_size(LabelSize::Small)
                            .on_click(cx.listener(|this, _, _, cx| this.show_cases(cx))),
                    )
                    .child(
                        Button::new("post-comment", if posting { "Posting…" } else { "Post comment" })
                            .style(ButtonStyle::Filled)
                            .label_size(LabelSize::Small)
                            .start_icon(Icon::new(IconName::Send).size(IconSize::XSmall))
                            .disabled(posting || cases.is_empty())
                            .on_click(cx.listener(|this, _, _, cx| this.post(cx))),
                    ),
            )
    }
}

/// `10:02` from an RFC 3339 time, else the text as it is.
fn short_time(time: &str) -> String {
    chrono::DateTime::parse_from_rfc3339(time)
        .map(|time| time.with_timezone(&chrono::Local).format("%H:%M").to_string())
        .unwrap_or_else(|_| time.to_string())
}

impl EventEmitter<ManualTestEvent> for ManualTestView {}

impl Focusable for ManualTestView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Item for ManualTestView {
    type Event = ManualTestEvent;

    fn tab_icon(&self, _window: &Window, _cx: &App) -> Option<Icon> {
        Some(Icon::new(IconName::PlayFilled).color(Color::Accent))
    }

    fn tab_content_text(&self, _detail: usize, _cx: &App) -> SharedString {
        format!("Acceptance test · {}", self.results.target).into()
    }

    fn tab_tooltip_text(&self, _cx: &App) -> Option<SharedString> {
        Some(self.path.display().to_string().into())
    }

    fn to_item_events(_event: &ManualTestEvent, _f: &mut dyn FnMut(ItemEvent)) {}
}

impl Render for ManualTestView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let overview = acceptance_overview(&self.results, chrono::Local::now().offset());
        v_flex()
            .key_context("PlannotatorManualTest")
            .track_focus(&self.focus_handle)
            .size_full()
            .bg(cx.theme().colors().editor_background)
            .child(self.render_toolbar(&overview, cx))
            .child(if self.preview && self.results.cases.iter().any(TestCase::to_post) {
                self.render_preview(cx).into_any_element()
            } else {
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .items_start()
                    .child(self.render_list(&overview, cx))
                    .child(self.render_detail(cx))
                    .into_any_element()
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evidence_notes_are_text_and_logs_are_code() {
        let text = "# AT3 on http://localhost:1\nRun 1: open the dialog, press Escape.\n\n{\n  \"ok\": true\n}\n POST /rest/x -> 200\nPASS | rest() throws\n200\nThe dialog stays open.\n";
        assert_eq!(
            evidence_blocks(Path::new("AT3.txt"), text),
            vec![
                EvidenceBlock::Text("# AT3 on http://localhost:1\nRun 1: open the dialog, press Escape.".into()),
                EvidenceBlock::Code("{\n  \"ok\": true\n}\n POST /rest/x -> 200\nPASS | rest() throws\n200".into()),
                EvidenceBlock::Text("The dialog stays open.".into()),
            ]
        );
        assert_eq!(
            evidence_blocks(Path::new("at3.mjs"), "// Run it.\nimport x from 'y';\n"),
            vec![EvidenceBlock::Code("// Run it.\nimport x from 'y';".into())]
        );
    }

    #[test]
    fn include_is_written_back_and_other_fields_stay() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("results.json");
        std::fs::write(
            &path,
            r#"{"target":"pr-1","cases":[{"id":"MT1","status":"fail","include":true,"extra":"kept"},{"id":"MT2","status":"pass"}]}"#,
        )
        .unwrap();
        let mut case = load_results(&path).unwrap().cases[0].clone();
        case.include = false;
        write_case(&path, &case).unwrap();
        let results = load_results(&path).unwrap();
        assert!(!results.cases[0].include);
        assert_eq!(results.counts(), (1, 1, 0));
        let raw = std::fs::read_to_string(&path).unwrap();
        assert!(raw.contains("\"extra\": \"kept\""));
    }

    #[test]
    fn a_failed_case_is_ticked_until_you_untick_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("results.json");
        std::fs::write(
            &path,
            r#"{"cases":[{"id":"AT1","status":"fail"},{"id":"AT2","status":"pass"},{"id":"AT3","status":"blocked"},{"id":"AT4","status":"fail","include":false}]}"#,
        )
        .unwrap();
        let ticked = |results: &ManualTestResults| -> Vec<bool> { results.cases.iter().map(|case| case.include).collect() };
        assert_eq!(ticked(&load_results(&path).unwrap()), [true, false, false, false]);

        write_include(&path, "AT1", false).unwrap();
        write_include(&path, "AT2", true).unwrap();
        assert_eq!(ticked(&load_results(&path).unwrap()), [false, true, false, false]);
    }

    #[test]
    fn note_and_attachments_are_written_back() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("results.json");
        std::fs::write(
            &path,
            r#"{"cases":[{"id":"MT1","status":"pass","evidence":["evidence/MT1-frame-1.png","evidence/MT1.gif","evidence/MT1.txt"]}]}"#,
        )
        .unwrap();
        let mut case = load_results(&path).unwrap().cases[0].clone();
        assert_eq!(case.attached(), ["evidence/MT1.gif"]);
        case.include = true;
        case.note = "The empty state needs a hint.".into();
        case.attach = Some(vec!["evidence/MT1-frame-1.png".into()]);
        write_case(&path, &case).unwrap();
        let case = &load_results(&path).unwrap().cases[0];
        assert_eq!(case.note, "The empty state needs a hint.");
        assert_eq!(case.attached(), ["evidence/MT1-frame-1.png"]);
        assert!(case.to_post());
    }

    #[test]
    fn the_pr_comment_has_each_flagged_case_with_its_images() {
        let results: ManualTestResults = serde_json::from_str(
            r#"{"sha":"abc1234def","instance":"http://localhost:5679","cases":[
                {"id":"MT1","title":"Rename","status":"fail","include":true,"note":"Rename loses the text.",
                 "steps":["Open a skill.","Rename it."],"expected":"New name","observed":"Old name",
                 "evidence":["evidence/MT1.gif"]},
                {"id":"MT2","title":"Sync","status":"pass","include":false,"evidence":["evidence/MT2.png"]},
                {"id":"MT3","title":"Done","status":"fail","include":true,"postedAt":"2026-11-16T10:00:00Z"},
                {"id":"MT4","title":"Empty","status":"blocked","include":true,"expected":"A hint","observed":"Blank"}
            ]}"#,
        )
        .unwrap();
        let comment = pr_comment(&results, Path::new("/r/acceptance-test"));
        assert_eq!(comment.case_ids, ["MT1", "MT4"]);
        assert_eq!(comment.attachments, [PathBuf::from("/r/acceptance-test/evidence/MT1.gif")]);
        assert_eq!(
            comment.body,
            "Acceptance test on a local build of `abc1234`. 2 cases to look at.\n\n\
             ### MT1 · Rename\n\nRename loses the text.\n\n\
             <details><summary>Steps</summary>\n\n1. Open a skill.\n2. Rename it.\n\n\
             Expected: New name<br>Observed: Old name\n\n</details>\n\n\
             ![MT1](</r/acceptance-test/evidence/MT1.gif>)\n\n\
             ### MT4 · Empty\n\nExpected: A hint<br>Observed: Blank\n"
        );
    }

    #[test]
    fn your_case_is_saved_next_to_the_skill_cases() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("acceptance-test").join("results.json");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(
            &path,
            r#"{"target":"pr-1","cases":[{"id":"MT1","status":"fail","extra":"kept"},{"id":"Y1","by":"you","title":"Old"}]}"#,
        )
        .unwrap();

        let results = load_results(&path).unwrap();
        let mut case = new_your_case(&results, CaseKind::Screenshot);
        assert_eq!(case.id, "Y2");
        assert!(!case.include && case.is_yours() && case.is_note(), "out of the draft until it has a title");
        case.set_title("The save button jumps");
        assert!(case.include, "the first title puts it in the draft");
        case.include = false;
        case.set_title("The save button still jumps");
        assert!(!case.include, "a new title keeps your untick");
        case.set_title(" ");
        assert!(!case.include);
        case.set_title("The save button jumps");
        case.note = "It moves when the name is long.".into();
        write_your_case(&path, &case).unwrap();
        case.title = "The save button moves".into();
        write_your_case(&path, &case).unwrap();

        let results = load_results(&path).unwrap();
        let ids: Vec<&str> = results.cases.iter().map(|case| case.id.as_str()).collect();
        assert_eq!(ids, ["MT1", "Y1", "Y2"]);
        assert_eq!(results.cases[2].title, "The save button moves");
        assert!(std::fs::read_to_string(&path).unwrap().contains("\"extra\": \"kept\""));

        delete_case(&path, "Y1").unwrap();
        let ids: Vec<String> = load_results(&path).unwrap().cases.into_iter().map(|case| case.id).collect();
        assert_eq!(ids, ["MT1", "Y2"]);
    }

    #[test]
    fn your_case_goes_with_the_round_and_not_in_the_comment_of_the_tab() {
        let results: ManualTestResults = serde_json::from_str(
            r#"{"cases":[
                {"id":"Y1","by":"you","kind":"note","title":"Long names","status":"note","include":true,
                 "note":"The label wraps.","evidence":["you/Y1-1.png"],"attach":["you/Y1-1.png"]}
            ]}"#,
        )
        .unwrap();
        let case = &results.cases[0];
        assert!(!case.to_post());
        assert!(!case.failed());
        assert!(pr_comment(&results, Path::new("/r/acceptance-test")).case_ids.is_empty());
        let dir = tempfile::tempdir().unwrap();
        let cases = crate::review_send::manual_cases(&results, dir.path(), &dir.path().join("copies"));
        assert!(cases[0].include && !cases[0].posted);
        assert_eq!(cases[0].body, "### Y1 · Long names\n\nThe label wraps.");
    }

    #[test]
    fn a_case_that_a_round_sent_waits_again_only_after_a_change() {
        use crate::review_round::{Round, RoundState, sync_manual};
        let mut results: ManualTestResults = serde_json::from_str(
            r#"{"cases":[
                {"id":"MT1","title":"Rename","status":"fail","include":true,"note":"Rename loses the text."},
                {"id":"MT2","title":"Sync","status":"fail","include":true}
            ]}"#,
        )
        .unwrap();
        let dir = tempfile::tempdir().unwrap();
        let cases = crate::review_send::manual_cases(&results, dir.path(), &dir.path().join("copies"));
        let mut sent = Round::new(1, 1, "abc");
        sync_manual(&mut sent, &cases);
        assert!(crate::review_send::sent_manual_cases(&results, std::slice::from_ref(&sent)).is_empty());
        sent.state = RoundState::Sent;

        let mut stale = Round::new(1, 2, "abc");
        sync_manual(&mut stale, &cases);
        let mut rounds = vec![sent, stale];
        assert_eq!(crate::review_send::sent_manual_cases(&results, &rounds), ["MT1", "MT2"]);

        results.cases[0].note = "Rename still loses the text.".into();
        results.cases[1].status = "pass".into();
        assert!(crate::review_send::sent_manual_cases(&results, &rounds).is_empty());

        results.cases[1].status = "fail".into();
        assert_eq!(crate::review_send::sent_manual_cases(&results, &rounds), ["MT2"]);
        rounds[1].edit_item("manual:MT2", None, "My words".into());
        assert!(crate::review_send::sent_manual_cases(&results, &rounds).is_empty());
    }

    #[test]
    fn a_posted_case_is_not_posted_again() {
        let case: TestCase =
            serde_json::from_str(r#"{"id":"MT1","include":true,"postedAt":"2026-11-16T10:00:00Z"}"#).unwrap();
        assert!(!case.to_post());
    }
}

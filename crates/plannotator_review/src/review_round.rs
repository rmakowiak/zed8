//! The review draft and its rounds (`zed8/REVIEW_FLOW.md`). One draft per PR
//! collects items from the agent review, the acceptance test and your own
//! comments. Only the draft sends, and each send is a round. Everything here
//! is plain data, so the rules are tested without GitHub or a window.

use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Source {
    #[default]
    Agent,
    Manual,
    /// Your own inline comments from a guide chapter or the findings tab.
    You,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Destination {
    GitHub,
    Agent,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Decision {
    Comment,
    Approve,
    #[default]
    RequestChanges,
}

impl Decision {
    pub fn label(self) -> &'static str {
        match self {
            Decision::Comment => "Comment",
            Decision::Approve => "Approve",
            Decision::RequestChanges => "Request changes",
        }
    }

    fn github_event(self) -> &'static str {
        match self {
            Decision::Comment => "COMMENT",
            Decision::Approve => "APPROVE",
            Decision::RequestChanges => "REQUEST_CHANGES",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum RoundState {
    #[default]
    Draft,
    Pending,
    Sending,
    Sent,
    Failed,
    Partial,
    Unknown,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    /// Stable across reruns of the source: `agent:<finding>`, `manual:<case>`,
    /// or `you:<file>:<line>:<hash>`.
    pub key: String,
    pub source: Source,
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub line: Option<u32>,
    #[serde(default)]
    pub line_end: Option<u32>,
    #[serde(default)]
    pub severity: Option<String>,
    /// An acceptance test case: "MT4 · Blocked update cannot be ticked".
    #[serde(default)]
    pub title: Option<String>,
    pub body: String,
    /// Copies in the round folder, so a new acceptance test run cannot remove them.
    #[serde(default)]
    pub attachments: Vec<PathBuf>,
    /// The result of an acceptance test case when it joined the round: `pass`,
    /// `fail` or `blocked`. The body does not say it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub case_status: Option<String>,
    #[serde(default = "yes")]
    pub include: bool,
    /// For a coding agent: must fix, or the agent decides.
    #[serde(default)]
    pub must_fix: bool,
    /// You changed the text in the draft, so a source refresh keeps it.
    #[serde(default)]
    pub edited: bool,
    /// The text before your first edit, so Undo edit can put it back.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub original: Option<OriginalText>,
    /// The lines of the source before you changed them in the finding tab,
    /// so a new run keeps your lines.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub original_lines: Option<OriginalLines>,
    /// The source no longer has it, after a rerun.
    #[serde(default)]
    pub orphaned: bool,
    /// The text of an acceptance test case as the test wrote it, field by field.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub case: Option<CaseText>,
    /// Your text of an acceptance test case, field by field, and your screenshots.
    #[serde(default, skip_serializing_if = "CaseEdits::is_empty")]
    pub yours: CaseEdits,
}

/// The fields of an acceptance test case that you can edit in its tab.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum CaseField {
    Title,
    Expected,
    Observed,
    Steps,
    WhyItFails,
}

impl CaseField {
    pub const ALL: [CaseField; 5] =
        [CaseField::Title, CaseField::Expected, CaseField::Observed, CaseField::Steps, CaseField::WhyItFails];

    pub fn label(self) -> &'static str {
        match self {
            CaseField::Title => "Title",
            CaseField::Expected => "Expected",
            CaseField::Observed => "Observed",
            CaseField::Steps => "Steps",
            CaseField::WhyItFails => "Why it fails",
        }
    }
}

/// The text of an acceptance test case. The steps are one per line, numbered.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CaseText {
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub expected: String,
    #[serde(default)]
    pub observed: String,
    #[serde(default)]
    pub steps: String,
    #[serde(default)]
    pub why_it_fails: String,
    /// Your comment from the Acceptance test tab. The case tab does not edit it.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
}

impl CaseText {
    pub fn field(&self, field: CaseField) -> &str {
        match field {
            CaseField::Title => &self.title,
            CaseField::Expected => &self.expected,
            CaseField::Observed => &self.observed,
            CaseField::Steps => &self.steps,
            CaseField::WhyItFails => &self.why_it_fails,
        }
    }

    fn field_mut(&mut self, field: CaseField) -> &mut String {
        match field {
            CaseField::Title => &mut self.title,
            CaseField::Expected => &mut self.expected,
            CaseField::Observed => &mut self.observed,
            CaseField::Steps => &mut self.steps,
            CaseField::WhyItFails => &mut self.why_it_fails,
        }
    }
}

/// A screenshot that you added to a case: taken, pasted or dropped. Zed8
/// keeps it in the round folder.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
pub struct YourShot {
    pub path: PathBuf,
    #[serde(default = "yes")]
    pub ticked: bool,
}

/// Your part of an acceptance test case. A field that you did not change has
/// no text here, so a new run of the test still changes it.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CaseEdits {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub text: BTreeMap<String, String>,
    /// Your caption of each screenshot, by file name.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub captions: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shots: Vec<YourShot>,
}

impl CaseEdits {
    pub fn is_empty(&self) -> bool {
        self.text.is_empty() && self.captions.is_empty() && self.shots.is_empty()
    }

    /// You changed a field or a caption.
    pub fn has_text(&self) -> bool {
        !self.text.is_empty() || !self.captions.is_empty()
    }

    pub fn field(&self, field: CaseField) -> Option<&str> {
        self.text.get(field_key(field)).map(String::as_str)
    }
}

fn field_key(field: CaseField) -> &'static str {
    match field {
        CaseField::Title => "title",
        CaseField::Expected => "expected",
        CaseField::Observed => "observed",
        CaseField::Steps => "steps",
        CaseField::WhyItFails => "whyItFails",
    }
}

/// The caption that a screenshot has until you write one: its file name
/// without the case id and the step number, such as "Broken chip" for
/// `AT5-2-broken-chip.jpg`. Empty when the name says nothing more.
pub fn default_caption(case_id: &str, file: &Path) -> String {
    let stem = file.file_stem().and_then(|stem| stem.to_str()).unwrap_or_default();
    let rest = stem.strip_prefix(case_id).unwrap_or(stem);
    let rest = rest.trim_start_matches(|character: char| character == '-' || character.is_ascii_digit());
    let words = rest.replace(['-', '_'], " ");
    let mut characters = words.trim().chars();
    match characters.next() {
        Some(first) => first.to_uppercase().chain(characters).collect(),
        None => String::new(),
    }
}

impl Item {
    /// The text of the case as it goes out: your text where you wrote one,
    /// the test's text elsewhere.
    pub fn case_text(&self) -> Option<CaseText> {
        let mut text = self.case.clone()?;
        for field in CaseField::ALL {
            if let Some(yours) = self.yours.field(field) {
                *text.field_mut(field) = yours.to_string();
            }
        }
        Some(text)
    }

    /// Your text for one field of a case. Text equal to the test's text is
    /// no edit.
    pub fn set_case_field(&mut self, field: CaseField, text: String) {
        let had_text = self.yours.has_text();
        let source = self.case.as_ref().map(|case| case.field(field)).unwrap_or_default();
        if text.trim() == source.trim() {
            self.yours.text.remove(field_key(field));
        } else {
            self.yours.text.insert(field_key(field).to_string(), text);
        }
        self.forget_field_edit(had_text);
    }

    /// While you have text in the fields, the title and body come from the
    /// fields, so the last field edit undone is no edit: `follow_case` then
    /// puts back the test's title and body.
    fn forget_field_edit(&mut self, had_text: bool) {
        if had_text && !self.yours.has_text() {
            self.edited = false;
            self.original = None;
        }
    }

    /// Your caption of a screenshot. The default caption is no edit.
    pub fn set_caption(&mut self, file: &Path, caption: String) {
        let Some(name) = file.file_name().and_then(|name| name.to_str()) else {
            return;
        };
        let had_text = self.yours.has_text();
        let id = self.key.trim_start_matches("manual:");
        if caption.trim() == default_caption(id, file) {
            self.yours.captions.remove(name);
        } else {
            self.yours.captions.insert(name.to_string(), caption);
        }
        self.forget_field_edit(had_text);
    }

    /// The caption of a screenshot in the post.
    pub fn caption(&self, file: &Path) -> String {
        let name = file.file_name().and_then(|name| name.to_str()).unwrap_or_default();
        let id = self.key.trim_start_matches("manual:");
        match self.yours.captions.get(name) {
            Some(caption) => caption.clone(),
            None => default_caption(id, file),
        }
    }

    /// Puts back the test's text of every field and caption. Your screenshots stay.
    pub fn reset_case_text(&mut self) {
        self.yours.text.clear();
        self.yours.captions.clear();
        self.edited = false;
    }

    /// Follows the case: the test's text, your text over it, and the
    /// screenshots that go. `case.attachments` are the copies of the ticked
    /// screenshots of the test.
    pub fn follow_case(&mut self, case: &ManualCase) {
        self.case = Some(case.text.clone());
        self.case_status = Some(case.status.clone());
        self.attachments = case.attachments.clone();
        self.attachments
            .extend(self.yours.shots.iter().filter(|shot| shot.ticked).map(|shot| shot.path.clone()));
        let source = OriginalText { title: Some(case.title.clone()), body: case.body.clone() };
        if self.yours.has_text() {
            let text = self.case_text().unwrap_or_default();
            self.title = Some(format!("{} · {}", case.id, text.title.trim()));
            self.body = case_body_from_fields(&case.id, &text);
            self.edited = true;
            self.original = Some(source);
        } else if self.edited {
            // A whole-text edit from the Draft tab: `manual_case_sent`
            // compares the case with the text before your edit, so that
            // text follows the case.
            self.original = Some(source);
        } else {
            self.title = source.title;
            self.body = source.body;
            self.edited = false;
            self.original = None;
        }
    }
}

/// The case as it reads in the acceptance test comment, from its fields.
fn case_body_from_fields(id: &str, text: &CaseText) -> String {
    let mut parts = vec![format!("### {id} · {}", text.title.trim())];
    if !text.note.trim().is_empty() {
        parts.push(text.note.trim().to_string());
    }
    let outcome = [("Expected", &text.expected), ("Observed", &text.observed)]
        .into_iter()
        .filter(|(_, text)| !text.trim().is_empty())
        .map(|(label, text)| format!("{label}: {}", text.trim()))
        .collect::<Vec<_>>()
        .join("<br>");
    parts.push(outcome);
    if !text.why_it_fails.trim().is_empty() {
        parts.push(format!("Why it fails: {}", text.why_it_fails.trim()));
    }
    let steps: Vec<&str> = text.steps.lines().map(str::trim).filter(|step| !step.is_empty()).collect();
    if !steps.is_empty() {
        let mut details = "<details><summary>Steps</summary>\n\n".to_string();
        for (ix, step) in steps.iter().enumerate() {
            if starts_with_number(step) {
                details.push_str(&format!("{step}\n"));
            } else {
                details.push_str(&format!("{}. {step}\n", ix + 1));
            }
        }
        details.push_str("\n</details>");
        parts.push(details);
    }
    parts.retain(|part| !part.is_empty());
    parts.join("\n\n")
}

fn starts_with_number(step: &str) -> bool {
    let digits = step.chars().take_while(char::is_ascii_digit).count();
    digits > 0 && step[digits..].starts_with('.')
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
pub struct OriginalText {
    #[serde(default)]
    pub title: Option<String>,
    pub body: String,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OriginalLines {
    #[serde(default)]
    pub line: Option<u32>,
    #[serde(default)]
    pub line_end: Option<u32>,
}

impl Item {
    /// The text that posts: your title of a finding or comment on top.
    fn post_body(&self) -> String {
        match self
            .title
            .as_deref()
            .map(str::trim)
            .filter(|title| !title.is_empty())
        {
            Some(title) if self.source != Source::Manual => {
                format!("**{title}**\n\n{}", self.body.trim())
            }
            _ => self.body.trim().to_string(),
        }
    }
}

fn yes() -> bool {
    true
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SentInfo {
    #[serde(default)]
    pub at: String,
    #[serde(default)]
    pub decision: Option<Decision>,
    #[serde(default)]
    pub review_id: Option<u64>,
    #[serde(default)]
    pub review_url: String,
    /// The acceptance test cases, posted as their own comment before the review.
    #[serde(default)]
    pub manual_comment_url: String,
    /// GitHub review comment of each inline item, by item key.
    #[serde(default)]
    pub comment_ids: BTreeMap<String, u64>,
    /// The terminal title of the fix thread.
    #[serde(default)]
    pub thread: String,
    /// The thread key of the fix thread, to open it from the dock.
    #[serde(default)]
    pub thread_id: String,
    /// The PR head when the round went out. The posted draft stays read
    /// only until the PR moves past it.
    #[serde(default)]
    pub head: String,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Round {
    pub pr: u64,
    pub number: u32,
    /// The commit the items point at: the PR head when the draft began.
    pub sha: String,
    /// Set when you switch the destination by hand.
    #[serde(default)]
    pub destination: Option<Destination>,
    #[serde(default)]
    pub decision: Decision,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub items: Vec<Item>,
    #[serde(default)]
    pub state: RoundState,
    #[serde(default)]
    pub error: String,
    #[serde(default)]
    pub sent: SentInfo,
}

/// The hidden line in every review body and acceptance test comment of a round,
/// so Zed8 finds its own posts after a crash or a timeout.
pub fn marker(pr: u64, round: u32) -> String {
    format!("<!-- zed8 pr-{pr} round-{round} -->")
}

fn manual_marker(pr: u64, round: u32) -> String {
    format!("<!-- zed8 pr-{pr} round-{round} manual -->")
}

impl Round {
    pub fn new(pr: u64, number: u32, sha: impl Into<String>) -> Self {
        Self { pr, number, sha: sha.into(), ..Default::default() }
    }

    pub fn included(&self) -> impl Iterator<Item = &Item> {
        self.items.iter().filter(|item| item.include)
    }

    /// The ticked items that post: an item of yours with no title never does.
    pub fn to_post(&self) -> impl Iterator<Item = &Item> {
        self.included().filter(|item| !item.waits_for_title())
    }

    pub fn is_open(&self) -> bool {
        matches!(self.state, RoundState::Draft | RoundState::Failed)
    }

    /// Ticks an item. An item already in the draft keeps your edits.
    pub fn add(&mut self, item: Item) {
        match self.items.iter_mut().find(|existing| existing.key == item.key) {
            Some(existing) => existing.include = true,
            None => self.items.push(item),
        }
    }

    /// Ticks or unticks an item. An unticked item keeps your text, so a new
    /// tick brings it back.
    pub fn set_ticked(&mut self, key: &str, ticked: bool) {
        if let Some(item) = self.items.iter_mut().find(|item| item.key == key) {
            item.include = ticked;
        }
    }

    /// Your text for an item. False when the round cannot change or has no
    /// such item. Text equal to the source text is no edit.
    pub fn edit_item(&mut self, key: &str, title: Option<String>, body: String) -> bool {
        if !self.is_open() {
            return false;
        }
        let Some(item) = self.items.iter_mut().find(|item| item.key == key) else {
            return false;
        };
        let original = item
            .original
            .take()
            .unwrap_or_else(|| OriginalText { title: item.title.clone(), body: item.body.clone() });
        item.title = title;
        item.body = body;
        item.edited = item.title != original.title || item.body != original.body;
        item.original = item.edited.then_some(original);
        true
    }

    /// The lines an item comments on, `(first, last)`. None puts it in the
    /// review body. Lines equal to the source lines are no change of yours.
    pub fn set_lines(&mut self, key: &str, lines: Option<(u32, u32)>) -> bool {
        if !self.is_open() {
            return false;
        }
        let Some(item) = self.items.iter_mut().find(|item| item.key == key) else {
            return false;
        };
        let original = item.original_lines.take().unwrap_or(OriginalLines {
            line: item.line,
            line_end: item.line_end,
        });
        let (line, line_end) = match lines {
            Some((first, last)) => {
                let (first, last) = (first.min(last), first.max(last));
                (Some(first), (last > first).then_some(last))
            }
            None => (None, None),
        };
        item.line = line;
        item.line_end = line_end;
        let changed = OriginalLines { line, line_end } != original;
        item.original_lines = changed.then_some(original);
        true
    }

    /// Puts back the source text of an item.
    pub fn undo_edit(&mut self, key: &str) {
        if !self.is_open() {
            return;
        }
        if let Some(item) = self.items.iter_mut().find(|item| item.key == key)
            && let Some(original) = item.original.take()
        {
            item.title = original.title;
            item.body = original.body;
            item.edited = false;
        }
    }
}

/// When the newest sent round with acceptance test cases left Zed8, to GitHub or
/// to the fix thread.
pub fn manual_cases_sent_at(rounds: &[Round]) -> Option<std::time::SystemTime> {
    rounds
        .iter()
        .filter(|round| round.state == RoundState::Sent && round.included().any(|item| item.source == Source::Manual))
        .filter_map(|round| chrono::DateTime::parse_from_rfc3339(&round.sent.at).ok())
        .max()
        .map(std::time::SystemTime::from)
}

/// A sent round already took the case as it is now, to GitHub or to the fix
/// thread: the same result and the same title and body. Your edit in the
/// draft changed the item, not the case, so the text before the edit
/// decides. A round from before `case_status` has no result to compare.
pub fn manual_case_sent(rounds: &[Round], case: &ManualCase) -> bool {
    let key = format!("manual:{}", case.id);
    rounds
        .iter()
        .filter(|round| round.state == RoundState::Sent)
        .flat_map(Round::included)
        .filter(|item| item.source == Source::Manual && item.key == key)
        .any(|item| {
            let (title, body) = match &item.original {
                Some(original) => (&original.title, &original.body),
                None => (&item.title, &item.body),
            };
            title.as_deref() == Some(case.title.as_str())
                && *body == case.body
                && item.case_status.as_ref().is_none_or(|status| *status == case.status)
        })
}

/// An acceptance test case as the draft sees it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ManualCase {
    pub id: String,
    pub title: String,
    /// `pass`, `fail` or `blocked`.
    pub status: String,
    pub include: bool,
    pub posted: bool,
    /// The case as it reads in the comment: note or outcome, then steps.
    pub body: String,
    pub attachments: Vec<PathBuf>,
    /// The test's text, field by field, for the case tab.
    pub text: CaseText,
}

impl ManualCase {
    /// A case of yours with no title yet: it stays out of the draft.
    pub fn waits_for_title(&self) -> bool {
        is_your_case_id(&self.id) && self.text.title.trim().is_empty()
    }
}

/// Your own cases have the ids `Y1`, `Y2`, and so on.
pub fn is_your_case_id(id: &str) -> bool {
    id.strip_prefix('Y')
        .is_some_and(|number| !number.is_empty() && number.chars().all(|character| character.is_ascii_digit()))
}

/// Keeps the manual items of an open round equal to the flagged cases.
/// Attachments are copied into `folder` by the caller; here they are
/// already the copies.
pub fn sync_manual(round: &mut Round, cases: &[ManualCase]) {
    let wanted: Vec<&ManualCase> = cases
        .iter()
        .filter(|case| case.include && !case.posted && !case.waits_for_title())
        .collect();
    let unticked: Vec<String> = cases
        .iter()
        .filter(|case| (!case.include || case.waits_for_title()) && !case.posted)
        .map(|case| format!("manual:{}", case.id))
        .collect();
    round.items.retain_mut(|item| {
        if item.source != Source::Manual || wanted.iter().any(|case| item.key == format!("manual:{}", case.id)) {
            return true;
        }
        // An unticked case keeps your text and screenshots for when you tick it again.
        let keep = (item.edited || !item.yours.is_empty()) && unticked.contains(&item.key);
        item.include = false;
        keep
    });
    for case in wanted {
        let key = format!("manual:{}", case.id);
        match round.items.iter_mut().find(|item| item.key == key) {
            Some(item) => {
                item.include = true;
                item.follow_case(case);
            }
            None => {
                let mut item = Item { key, source: Source::Manual, include: true, ..Default::default() };
                item.follow_case(case);
                round.items.push(item);
            }
        }
    }
}

/// Changes your part of one acceptance test case in an open round. A case
/// that is not in the draft yet joins it unticked, so your text stays.
pub fn edit_case(round: &mut Round, case: &ManualCase, change: impl FnOnce(&mut Item)) -> bool {
    if !round.is_open() {
        return false;
    }
    let key = format!("manual:{}", case.id);
    let ix = match round.items.iter().position(|item| item.key == key) {
        Some(ix) => ix,
        None => {
            round.items.push(Item {
                key,
                source: Source::Manual,
                include: case.include && !case.posted,
                ..Default::default()
            });
            round.items.len() - 1
        }
    };
    let Some(item) = round.items.get_mut(ix) else {
        return false;
    };
    change(item);
    item.follow_case(case);
    true
}

/// Keeps the agent review findings of an open round equal to a new run of
/// the review: the source text, the lines and the severity follow the run,
/// and your text stays. `findings` are the items of the run.
pub fn sync_findings(round: &mut Round, findings: &[Item]) {
    if !round.is_open() {
        return;
    }
    for item in round.items.iter_mut().filter(|item| item.source == Source::Agent) {
        let Some(finding) = findings.iter().find(|finding| finding.key == item.key) else {
            continue;
        };
        item.path = finding.path.clone();
        let source_lines = OriginalLines {
            line: finding.line,
            line_end: finding.line_end,
        };
        match item.original_lines.as_mut() {
            Some(original) => *original = source_lines,
            None => {
                item.line = finding.line;
                item.line_end = finding.line_end;
            }
        }
        item.severity = finding.severity.clone();
        if item.edited {
            item.original = Some(OriginalText { title: finding.title.clone(), body: finding.body.clone() });
        } else {
            item.title = finding.title.clone();
            item.body = finding.body.clone();
        }
    }
}

/// The key of a comment of yours from an inline review comment, as older
/// rounds hold it: the same comment added twice is one item.
#[cfg(test)]
pub fn your_key(path: &str, line: u32, text: &str) -> String {
    // FNV-1a: stable across builds, unlike the standard hasher.
    let hash = text.trim().bytes().fold(0xcbf29ce484222325u64, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3)
    });
    format!("you:{path}:{line}:{:08x}", hash as u32)
}

/// What "+ Add" in the dock makes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AddKind {
    InlineComment,
    GeneralComment,
    Case,
    ScreenshotCase,
}

impl AddKind {
    pub const ALL: [AddKind; 4] = [
        AddKind::InlineComment,
        AddKind::GeneralComment,
        AddKind::Case,
        AddKind::ScreenshotCase,
    ];

    pub fn label(self) -> &'static str {
        match self {
            AddKind::InlineComment => "Inline comment",
            AddKind::GeneralComment => "General comment",
            AddKind::Case => "Acceptance case",
            AddKind::ScreenshotCase => "Screenshot case",
        }
    }
}

const ADDED_COMMENT_PREFIX: &str = "you:new-";

/// A comment that you made with "+ Add", not from a line of a guide chapter.
pub fn is_added_comment(key: &str) -> bool {
    key.starts_with(ADDED_COMMENT_PREFIX)
}

fn has_title(title: Option<&str>) -> bool {
    title.is_some_and(|title| !title.trim().is_empty())
}

impl Item {
    /// A comment from "+ Add" or a case of yours with no title yet: it
    /// never posts.
    pub fn waits_for_title(&self) -> bool {
        if is_added_comment(&self.key) {
            return !has_title(self.title.as_deref());
        }
        let Some(id) = self.key.strip_prefix("manual:").filter(|id| is_your_case_id(id)) else {
            return false;
        };
        let title = match self.case_text() {
            Some(text) => text.title,
            None => {
                let title = self.title.as_deref().unwrap_or_default();
                title.strip_prefix(id).map(|rest| rest.trim_start_matches([' ', '·'])).unwrap_or(title).to_string()
            }
        };
        title.trim().is_empty()
    }
}

/// An empty comment of yours from "+ Add", out of the draft until it has a
/// title. An inline comment starts on `path`, with no lines yet.
pub fn new_comment(round: &Round, path: Option<String>) -> Item {
    let next = round
        .items
        .iter()
        .filter_map(|item| item.key.strip_prefix(ADDED_COMMENT_PREFIX)?.parse::<u32>().ok())
        .max()
        .unwrap_or(0)
        + 1;
    Item {
        key: format!("{ADDED_COMMENT_PREFIX}{next}"),
        source: Source::You,
        path,
        include: false,
        ..Default::default()
    }
}

impl Round {
    /// The title and text of a comment from "+ Add". Its first title puts it
    /// in the draft, and with no title it leaves the draft.
    pub fn set_comment_text(&mut self, key: &str, title: String, body: String) -> bool {
        if !self.is_open() || !is_added_comment(key) {
            return false;
        }
        let Some(item) = self.items.iter_mut().find(|item| item.key == key) else {
            return false;
        };
        let had_title = has_title(item.title.as_deref());
        let title = title.trim().to_string();
        item.title = (!title.is_empty()).then_some(title);
        item.body = body;
        match (had_title, has_title(item.title.as_deref())) {
            (false, true) => item.include = true,
            (_, false) => item.include = false,
            (true, true) => {}
        }
        true
    }

    /// The file of a comment from "+ Add". A new file drops the lines.
    pub fn set_comment_path(&mut self, key: &str, path: Option<String>) -> bool {
        if !self.is_open() || !is_added_comment(key) {
            return false;
        }
        let Some(item) = self.items.iter_mut().find(|item| item.key == key) else {
            return false;
        };
        if item.path != path {
            item.path = path;
            item.line = None;
            item.line_end = None;
        }
        true
    }

    /// Deletes a comment from "+ Add". Other items only untick.
    pub fn delete_comment(&mut self, key: &str) -> bool {
        if !self.is_open() || !is_added_comment(key) {
            return false;
        }
        let before = self.items.len();
        self.items.retain(|item| item.key != key);
        self.items.len() != before
    }
}

/// GitHub for someone else's PR, the coding agent for your own. Your pick wins.
pub fn destination(author: &str, me: &str, picked: Option<Destination>) -> Destination {
    match picked {
        Some(picked) => picked,
        None if !me.is_empty() && author.eq_ignore_ascii_case(me) => Destination::Agent,
        None => Destination::GitHub,
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Block {
    PrClosed,
    Busy,
    Empty,
    NeedsSummary,
    OldGh,
    OwnPrDecision,
}

impl Block {
    pub fn message(&self) -> &'static str {
        match self {
            Block::PrClosed => "The PR is merged or closed.",
            Block::Busy => "This round is already sending.",
            Block::Empty => "Add an item or a summary first.",
            Block::NeedsSummary => "Request changes needs a summary or an item.",
            Block::OldGh => "This gh is too old to attach screenshots. Update gh to 2.99 or newer.",
            Block::OwnPrDecision => "GitHub does not allow Approve or Request changes on your own PR.",
        }
    }
}

pub struct GuardContext {
    pub pr_open: bool,
    pub destination: Destination,
    pub gh_attaches: bool,
    pub own_pr: bool,
}

pub fn guard(round: &Round, context: &GuardContext) -> Result<(), Block> {
    if round.state == RoundState::Sending {
        return Err(Block::Busy);
    }
    if !context.pr_open {
        return Err(Block::PrClosed);
    }
    let empty = round.to_post().next().is_none() && round.summary.trim().is_empty();
    if context.destination == Destination::Agent {
        return if empty { Err(Block::Empty) } else { Ok(()) };
    }
    if context.own_pr && round.decision != Decision::Comment {
        return Err(Block::OwnPrDecision);
    }
    if empty {
        return match round.decision {
            Decision::Approve => Ok(()),
            Decision::RequestChanges => Err(Block::NeedsSummary),
            Decision::Comment => Err(Block::Empty),
        };
    }
    let attaches = round.to_post().any(|item| !item.attachments.is_empty());
    if attaches && !context.gh_attaches {
        return Err(Block::OldGh);
    }
    Ok(())
}

/// The lines of each file that a GitHub review comment can sit on: the
/// added and context lines of the PR diff, on the new side.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Commentable(BTreeMap<String, BTreeSet<u32>>);

impl Commentable {
    pub fn contains(&self, path: &str, line: u32) -> bool {
        self.0.get(path).is_some_and(|lines| lines.contains(&line))
    }
}

pub fn commentable_lines(patch: &str) -> Commentable {
    let mut lines: BTreeMap<String, BTreeSet<u32>> = BTreeMap::new();
    let mut file: Option<String> = None;
    let mut in_hunk = false;
    let mut new_line = 0u32;
    for text in patch.lines() {
        if text.starts_with("diff --git ") {
            file = None;
            in_hunk = false;
        } else if !in_hunk && let Some(path) = text.strip_prefix("+++ ") {
            file = path.strip_prefix("b/").map(str::to_string);
        } else if let Some(header) = text.strip_prefix("@@ ") {
            // "-1,3 +1,4 @@ context": the new side starts at 1.
            new_line = header
                .split_whitespace()
                .find_map(|part| part.strip_prefix('+'))
                .and_then(|range| range.split(',').next()?.parse().ok())
                .unwrap_or(1);
            in_hunk = true;
        } else if in_hunk && let Some(path) = &file {
            match text.chars().next() {
                Some(' ') | Some('+') | None => {
                    lines.entry(path.clone()).or_default().insert(new_line);
                    new_line += 1;
                }
                _ => {}
            }
        }
    }
    Commentable(lines)
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct InlineComment {
    pub path: String,
    pub line: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start_line: Option<u32>,
    pub side: &'static str,
    pub body: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ReviewRequest {
    pub commit_id: String,
    pub body: String,
    /// `None` saves a pending review.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub event: Option<&'static str>,
    pub comments: Vec<InlineComment>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ManualComment {
    pub body: String,
    pub attachments: Vec<PathBuf>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    /// Posted first, because the review body cannot carry uploads (O1).
    pub manual: Option<ManualComment>,
    pub review: ReviewRequest,
    /// Item keys keyed by the index of their inline comment.
    pub inline_keys: Vec<String>,
    /// Items that could not sit on a diff line and went into the body.
    pub moved_to_body: Vec<String>,
}

pub struct PlanContext<'a> {
    pub commentable: &'a Commentable,
    /// GitHub still has the round's commit (no force-push removed it).
    pub sha_on_github: bool,
    pub pending: bool,
}

pub fn plan(round: &Round, context: &PlanContext) -> Plan {
    let included: Vec<&Item> = round.to_post().collect();
    let manual: Vec<&Item> = included.iter().copied().filter(|item| item.source == Source::Manual).collect();
    // The acceptance test posts as one comment of its own. A pending review
    // keeps the cases in its body, which only you see, unless a screenshot
    // needs the comment: the review body cannot carry uploads.
    let manual_alone = !context.pending || manual.iter().any(|item| !item.attachments.is_empty());
    let mut comments = Vec::new();
    let mut inline_keys = Vec::new();
    let mut moved_to_body = Vec::new();
    let mut body_parts: Vec<String> = Vec::new();
    if !round.summary.trim().is_empty() {
        body_parts.push(round.summary.trim().to_string());
    }
    for item in &included {
        if item.source == Source::Manual {
            if !manual_alone {
                body_parts.push(item.body.trim().to_string());
            }
            continue;
        }
        match (item.path.as_deref(), item.line) {
            (Some(path), Some(line)) if context.sha_on_github && context.commentable.contains(path, line) => {
                let start_line = item
                    .line_end
                    .filter(|end| *end > line && context.commentable.contains(path, *end))
                    .map(|_| line);
                comments.push(InlineComment {
                    path: path.to_string(),
                    line: start_line.and(item.line_end).unwrap_or(line),
                    start_line,
                    side: "RIGHT",
                    body: item.post_body(),
                });
                inline_keys.push(item.key.clone());
            }
            (Some(path), line) => {
                let place = line.map(|line| format!("{path}:{line}")).unwrap_or_else(|| path.to_string());
                body_parts.push(format!("`{place}`
{}", item.post_body()));
                moved_to_body.push(item.key.clone());
            }
            (None, _) => body_parts.push(item.post_body()),
        }
    }
    body_parts.push(marker(round.pr, round.number));
    let manual = (manual_alone && !manual.is_empty()).then(|| {
        let mut parts = vec![match manual.len() {
            1 => "Acceptance test: 1 case to look at.".to_string(),
            count => format!("Acceptance test: {count} cases to look at."),
        }];
        let mut attachments = Vec::new();
        for item in &manual {
            parts.push(item.body.trim().to_string());
            let id = item.key.trim_start_matches("manual:");
            let images: Vec<String> = item
                .attachments
                .iter()
                .map(|path| {
                    attachments.push(path.clone());
                    let caption = item.caption(path);
                    let alt = if caption.is_empty() { id } else { caption.as_str() };
                    format!("![{alt}](<{}>)", path.display())
                })
                .collect();
            if !images.is_empty() {
                parts.push(images.join("\n"));
            }
        }
        parts.push(manual_marker(round.pr, round.number));
        ManualComment { body: parts.join("\n\n"), attachments }
    });
    Plan {
        manual,
        review: ReviewRequest {
            commit_id: round.sha.clone(),
            body: body_parts.join("\n\n"),
            event: (!context.pending).then(|| round.decision.github_event()),
            comments,
        },
        inline_keys,
        moved_to_body,
    }
}

/// Something that happened to a send.
#[derive(Clone, Debug, PartialEq)]
pub enum SendEvent {
    Start,
    SavedPending,
    Succeeded,
    /// Nothing reached GitHub or the agent.
    Failed,
    /// Some steps posted, the rest did not.
    PartlyFailed,
    /// Zed8 started and found the round still sending.
    Restarted,
    /// Reconcile found the review with the round's marker.
    FoundOnGitHub { pending: bool },
    /// Reconcile found nothing.
    NotOnGitHub,
}

pub fn next(state: RoundState, event: &SendEvent) -> RoundState {
    use RoundState::*;
    match (state, event) {
        (Draft | Failed | Partial, SendEvent::Start) => Sending,
        (Sending, SendEvent::SavedPending) => Pending,
        (Sending | Unknown, SendEvent::Succeeded) => Sent,
        (Sending, SendEvent::Failed) => Failed,
        (Sending, SendEvent::PartlyFailed) => Partial,
        (Sending, SendEvent::Restarted) => Unknown,
        (Sending | Unknown | Pending | Failed, SendEvent::FoundOnGitHub { pending }) => {
            if *pending { Pending } else { Sent }
        }
        (Unknown, SendEvent::NotOnGitHub) => Failed,
        (Pending, SendEvent::NotOnGitHub) => Draft,
        (state, _) => state,
    }
}

/// One of your reviews on the PR, from `GET /pulls/{n}/reviews`.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct GitHubReview {
    pub id: u64,
    #[serde(default)]
    pub body: String,
    /// `PENDING`, `COMMENTED`, `APPROVED`, `CHANGES_REQUESTED` or `DISMISSED`.
    pub state: String,
    #[serde(default)]
    pub html_url: String,
    #[serde(default)]
    pub submitted_at: Option<String>,
}

/// The review of `round` on GitHub, found by its marker.
pub fn find_review<'a>(round: &Round, reviews: &'a [GitHubReview]) -> Option<&'a GitHubReview> {
    let marker = marker(round.pr, round.number);
    reviews.iter().rev().find(|review| review.body.contains(&marker))
}

/// The chip of a review row in Up next (`zed8/UP_NEXT_REVIEWS.md`). The
/// first match wins. `agent` is the progress of the agent review, and
/// `findings` the number of its findings at or above the floor.
pub fn up_next_chip(
    rounds: &[Round],
    agent: Option<&crate::actions::ActionProgress>,
    findings: Option<usize>,
) -> Option<String> {
    if let Some(round) = rounds.last() {
        if round.state == RoundState::Pending {
            return Some("Pending on GitHub".into());
        }
        let items = round.to_post().count();
        if round.state == RoundState::Draft && items > 0 {
            return Some(format!("Draft · {items} {}", if items == 1 { "item" } else { "items" }));
        }
    }
    let agent = agent?;
    let counted = |count: usize| format!("Agent review · {count} {}", if count == 1 { "finding" } else { "findings" });
    if agent.done {
        // A sent or pending round acted on the findings already.
        let acted = rounds.last().is_some_and(|round| round.state != RoundState::Draft);
        return findings.filter(|count| *count > 0 && !acted).map(counted);
    }
    let findings_step = agent.steps.iter().position(|step| step == "Findings").unwrap_or(2);
    if agent.step == Some(findings_step) {
        return Some(match findings {
            Some(count) => counted(count),
            None => "Agent review · findings".into(),
        });
    }
    Some("Agent review · running".into())
}

/// The round file of round `number`, in the review folder of the PR.
pub fn round_path(review_dir: &Path, number: u32) -> PathBuf {
    review_dir.join("rounds").join(format!("round-{number}.json"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn progress(step: usize, done: bool) -> crate::actions::ActionProgress {
        crate::actions::ActionProgress {
            steps: vec!["Plan".into(), "Lenses".into(), "Findings".into(), "Post".into()],
            step: Some(step),
            done,
            ..Default::default()
        }
    }

    #[test]
    fn up_next_chip_follows_the_spec_order() {
        assert_eq!(up_next_chip(&[], None, None), None);
        assert_eq!(up_next_chip(&[], Some(&progress(0, false)), None).as_deref(), Some("Agent review · running"));
        assert_eq!(up_next_chip(&[], Some(&progress(2, false)), Some(14)).as_deref(), Some("Agent review · 14 findings"));
        assert_eq!(up_next_chip(&[], Some(&progress(3, true)), Some(3)).as_deref(), Some("Agent review · 3 findings"));
        assert_eq!(up_next_chip(&[Round::new(1, 1, "a")], Some(&progress(3, true)), Some(1)).as_deref(), Some("Agent review · 1 finding"));
        assert_eq!(up_next_chip(&[], Some(&progress(3, true)), Some(0)), None);
        assert_eq!(up_next_chip(&[], Some(&progress(3, true)), None), None);

        let mut draft = Round::new(1, 1, "a");
        draft.add(agent("1", "a.ts", 1));
        draft.add(agent("2", "a.ts", 2));
        assert_eq!(up_next_chip(&[draft.clone()], Some(&progress(2, false)), Some(14)).as_deref(), Some("Draft · 2 items"));

        let mut pending = draft.clone();
        pending.state = RoundState::Pending;
        assert_eq!(up_next_chip(&[pending], None, None).as_deref(), Some("Pending on GitHub"));

        let mut sent = draft;
        sent.state = RoundState::Sent;
        assert_eq!(up_next_chip(&[sent.clone()], None, None), None);
        assert_eq!(up_next_chip(&[sent], Some(&progress(3, true)), Some(3)), None, "you acted on the findings");
    }

    #[test]
    fn a_sent_round_never_shows_a_verify_chip() {
        let mut sent = Round::new(1, 1, "a");
        sent.add(agent("1", "a.ts", 1));
        sent.state = RoundState::Sent;
        sent.sent.decision = Some(Decision::RequestChanges);
        let round_file = serde_json::json!({
            "pr": 1, "number": 1, "sha": "a", "state": "sent",
            "items": [{ "key": "agent:1", "source": "agent", "body": "Finding 1" }],
            "verify": { "run": "done", "head": "b" },
        });
        let from_file: Round = serde_json::from_value(round_file).expect("a round file with a verify run");
        for rounds in [vec![sent], vec![from_file]] {
            assert_eq!(up_next_chip(&rounds, None, None), None);
        }
    }

    fn agent(id: &str, path: &str, line: u32) -> Item {
        Item {
            key: format!("agent:{id}"),
            source: Source::Agent,
            path: Some(path.into()),
            line: Some(line),
            severity: Some("Medium".into()),
            body: format!("Finding {id}"),
            include: true,
            ..Default::default()
        }
    }

    fn case(id: &str, include: bool) -> ManualCase {
        ManualCase {
            id: id.into(),
            title: format!("Case {id}"),
            status: "fail".into(),
            include,
            posted: false,
            body: format!("### {id}\n\nNote for {id}"),
            attachments: vec![PathBuf::from(format!("/r/rounds/round-1/{id}.jpg"))],
            text: CaseText { title: format!("Case {id}"), ..Default::default() },
        }
    }

    fn sent_round() -> Round {
        let mut round = Round::new(43539, 1, "a3ede3e");
        round.add(agent("f1", "a.ts", 3));
        round.state = RoundState::Sent;
        round
    }

    // Your text of a case

    fn case_with_text(id: &str, observed: &str) -> ManualCase {
        ManualCase {
            text: CaseText {
                title: format!("Case {id}"),
                expected: "It works".into(),
                observed: observed.into(),
                steps: "1. Open it".into(),
                why_it_fails: String::new(),
                note: String::new(),
            },
            ..case(id, true)
        }
    }

    #[test]
    fn a_new_run_of_the_test_keeps_your_text_and_your_captions() {
        let mut round = Round::new(43539, 1, "a3ede3e");
        sync_manual(&mut round, &[case_with_text("MT4", "It breaks")]);
        edit_case(&mut round, &case_with_text("MT4", "It breaks"), |item| {
            item.set_case_field(CaseField::Expected, "It saves".into());
            item.set_caption(Path::new("/r/rounds/round-1/MT4.jpg"), "The saved form".into());
        });

        sync_manual(&mut round, &[case_with_text("MT4", "It breaks on save")]);
        let item = &round.items[0];
        let text = item.case_text().unwrap();
        assert_eq!(text.expected, "It saves", "your text stays");
        assert_eq!(text.observed, "It breaks on save", "the new run's text comes in");
        assert!(item.edited);
        assert!(item.body.contains("Expected: It saves<br>Observed: It breaks on save"));
        let plan = plan(&round, &plan_context(&commentable_lines(PATCH)));
        assert!(plan.manual.unwrap().body.contains("![The saved form](</r/rounds/round-1/MT4.jpg>)"));
    }

    #[test]
    fn a_field_edited_back_to_the_test_text_posts_the_test_text() {
        let mut round = Round::new(43539, 1, "a3ede3e");
        let case = case_with_text("MT4", "It breaks");
        sync_manual(&mut round, std::slice::from_ref(&case));
        let before = round.items[0].body.clone();
        edit_case(&mut round, &case, |item| item.set_case_field(CaseField::Expected, "It saves".into()));
        assert!(round.items[0].body.contains("Expected: It saves"));

        edit_case(&mut round, &case, |item| item.set_case_field(CaseField::Expected, "It works".into()));
        let item = &round.items[0];
        assert_eq!(item.body, before);
        assert!(!item.edited);
        assert_eq!(item.original, None);
    }

    // Collect

    #[test]
    fn a_ticked_finding_joins_the_draft_once() {
        let mut round = Round::new(1, 1, "abc");
        round.add(agent("f1", "a.ts", 3));
        round.add(agent("f1", "a.ts", 3));
        assert_eq!(round.items.len(), 1);
        assert!(round.items[0].include);
    }

    #[test]
    fn ticking_again_keeps_your_edit() {
        let mut round = Round::new(1, 1, "abc");
        round.add(agent("f1", "a.ts", 3));
        round.items[0].body = "My words".into();
        round.items[0].edited = true;
        round.add(agent("f1", "a.ts", 3));
        assert_eq!(round.items[0].body, "My words");
    }

    #[test]
    fn an_edit_keeps_the_source_text_for_undo() {
        let mut round = Round::new(1, 1, "abc");
        sync_manual(&mut round, &[case("MT4", true)]);
        assert!(round.edit_item("manual:MT4", Some("MT4 · Shorter".into()), "My words".into()));
        assert_eq!(round.items[0].title.as_deref(), Some("MT4 · Shorter"));
        assert_eq!(round.items[0].body, "My words");
        assert!(round.items[0].edited);

        assert!(round.edit_item("manual:MT4", Some("MT4 · Shorter".into()), "My better words".into()));
        round.undo_edit("manual:MT4");
        assert_eq!(round.items[0].title.as_deref(), Some("Case MT4"));
        assert_eq!(round.items[0].body, "### MT4\n\nNote for MT4");
        assert!(!round.items[0].edited);
        assert_eq!(round.items[0].original, None);
    }

    #[test]
    fn an_edit_back_to_the_source_text_is_no_edit() {
        let mut round = Round::new(1, 1, "abc");
        round.add(agent("f1", "a.ts", 3));
        let body = round.items[0].body.clone();
        round.edit_item("agent:f1", None, "Mine".into());
        round.edit_item("agent:f1", None, body);
        assert!(!round.items[0].edited);
        assert_eq!(round.items[0].original, None);
    }

    #[test]
    fn a_sent_round_cannot_be_edited() {
        let mut round = sent_round();
        assert!(!round.edit_item("agent:f1", None, "Mine".into()));
        assert!(!round.items[0].edited);
    }

    #[test]
    fn a_source_refresh_keeps_an_edited_title() {
        let mut round = Round::new(1, 1, "abc");
        sync_manual(&mut round, &[case("MT4", true)]);
        round.edit_item("manual:MT4", Some("MT4 · Mine".into()), "Body".into());
        sync_manual(&mut round, &[case("MT4", true)]);
        assert_eq!(round.items[0].title.as_deref(), Some("MT4 · Mine"));
    }

    #[test]
    fn a_new_agent_review_run_updates_the_source_text_and_keeps_yours() {
        let mut round = Round::new(1, 1, "abc");
        round.add(agent("f1", "a.ts", 3));
        round.add(agent("f2", "a.ts", 5));
        round.edit_item("agent:f2", Some("Mine".into()), "My words".into());
        let mut rerun_f1 = agent("f1", "a.ts", 4);
        rerun_f1.body = "Finding f1, said again".into();
        let mut rerun_f2 = agent("f2", "a.ts", 6);
        rerun_f2.body = "Finding f2, said again".into();
        sync_findings(&mut round, &[rerun_f1, rerun_f2, agent("f3", "b.ts", 1)]);

        assert_eq!(round.items.len(), 2, "a new finding is not ticked for you");
        assert_eq!(round.items[0].body, "Finding f1, said again");
        assert_eq!(round.items[0].line, Some(4));
        assert_eq!(round.items[1].body, "My words");
        assert_eq!(round.items[1].title.as_deref(), Some("Mine"));
        assert_eq!(round.items[1].line, Some(6));
        round.undo_edit("agent:f2");
        assert_eq!(round.items[1].body, "Finding f2, said again");
        assert_eq!(round.items[1].title, None);
    }

    #[test]
    fn a_new_agent_review_run_keeps_the_lines_you_set() {
        let mut round = Round::new(1, 1, "abc");
        round.add(agent("f1", "a.ts", 3));
        round.add(agent("f2", "a.ts", 5));
        round.set_lines("agent:f1", Some((2, 4)));
        round.set_lines("agent:f2", None);
        sync_findings(
            &mut round,
            &[agent("f1", "a.ts", 7), agent("f2", "a.ts", 8)],
        );
        assert_eq!(
            (round.items[0].line, round.items[0].line_end),
            (Some(2), Some(4))
        );
        assert_eq!((round.items[1].line, round.items[1].line_end), (None, None));
        assert_eq!(
            round.items[1].path.as_deref(),
            Some("a.ts"),
            "the file stays, so the tab can show it"
        );
    }

    #[test]
    fn setting_the_source_lines_again_is_no_change_of_yours() {
        let mut round = Round::new(1, 1, "abc");
        round.add(agent("f1", "a.ts", 3));
        round.set_lines("agent:f1", Some((3, 5)));
        round.set_lines("agent:f1", Some((3, 3)));
        sync_findings(&mut round, &[agent("f1", "a.ts", 7)]);
        assert_eq!(
            round.items[0].line,
            Some(7),
            "lines equal to the source follow a new run"
        );
    }

    #[test]
    fn a_finding_without_lines_posts_in_the_review_body_under_your_title() {
        let commentable = commentable_lines(PATCH);
        let mut round = Round::new(43539, 1, "a3ede3e");
        round.add(agent("f1", "a.ts", 2));
        round.edit_item("agent:f1", Some("Redacted key".into()), "Finding f1".into());
        round.set_lines("agent:f1", None);
        let in_body = plan(&round, &plan_context(&commentable));
        assert!(in_body.review.comments.is_empty());
        assert_eq!(in_body.moved_to_body, ["agent:f1"]);
        assert!(
            in_body
                .review
                .body
                .contains("**Redacted key**\n\nFinding f1")
        );
        round.set_lines("agent:f1", Some((2, 2)));
        let inline = plan(&round, &plan_context(&commentable));
        assert_eq!(
            inline.review.comments[0].body,
            "**Redacted key**\n\nFinding f1"
        );
    }

    #[test]
    fn an_unticked_case_keeps_your_text_for_the_next_tick() {
        let mut round = Round::new(1, 1, "abc");
        sync_manual(&mut round, &[case("MT4", true), case("MT5", true)]);
        round.edit_item("manual:MT4", Some("MT4 · Mine".into()), "My words".into());
        sync_manual(&mut round, &[case("MT4", false), case("MT5", false)]);
        let keys: Vec<(&str, bool)> = round.items.iter().map(|item| (item.key.as_str(), item.include)).collect();
        assert_eq!(keys, [("manual:MT4", false)]);
        assert_eq!(round.included().count(), 0);

        sync_manual(&mut round, &[case("MT4", true)]);
        assert!(round.items[0].include);
        assert_eq!(round.items[0].body, "My words");
    }

    #[test]
    fn unticking_keeps_the_item_and_your_edit() {
        let mut round = Round::new(1, 1, "abc");
        round.add(agent("f1", "a.ts", 3));
        round.edit_item("agent:f1", None, "My words".into());
        round.set_ticked("agent:f1", false);
        assert_eq!(round.included().count(), 0);
        round.add(agent("f1", "a.ts", 3));
        assert!(round.items[0].include);
        assert_eq!(round.items[0].body, "My words");
    }

    #[test]
    fn flagged_cases_become_items_and_unflagged_ones_leave() {
        let mut round = Round::new(1, 1, "abc");
        sync_manual(&mut round, &[case("MT4", true), case("MT10", true), case("MT1", false)]);
        let keys: Vec<&str> = round.items.iter().map(|item| item.key.as_str()).collect();
        assert_eq!(keys, ["manual:MT4", "manual:MT10"]);
        assert_eq!(round.items[0].title.as_deref(), Some("Case MT4"));
        assert_eq!(round.items[0].attachments, [PathBuf::from("/r/rounds/round-1/MT4.jpg")]);

        sync_manual(&mut round, &[case("MT4", false), case("MT10", true)]);
        let keys: Vec<&str> = round.items.iter().map(|item| item.key.as_str()).collect();
        assert_eq!(keys, ["manual:MT10"]);
    }

    #[test]
    fn a_new_note_updates_the_item_unless_you_edited_it_in_the_draft() {
        let mut round = Round::new(1, 1, "abc");
        sync_manual(&mut round, &[case("MT4", true)]);
        let mut changed = case("MT4", true);
        changed.body = "### MT4\n\nNew note".into();
        sync_manual(&mut round, &[changed.clone()]);
        assert_eq!(round.items[0].body, "### MT4\n\nNew note");

        round.items[0].body = "Mine".into();
        round.items[0].edited = true;
        changed.body = "### MT4\n\nNewer note".into();
        sync_manual(&mut round, &[changed]);
        assert_eq!(round.items[0].body, "Mine");
    }

    #[test]
    fn a_case_posted_by_hand_does_not_join_the_draft() {
        let mut round = Round::new(1, 1, "abc");
        let mut posted = case("MT4", true);
        posted.posted = true;
        sync_manual(&mut round, &[posted]);
        assert!(round.items.is_empty());
    }

    fn sent_with(cases: &[ManualCase]) -> Round {
        let mut round = Round::new(43539, 1, "a3ede3e");
        sync_manual(&mut round, cases);
        round.state = RoundState::Sent;
        round
    }

    #[test]
    fn a_sent_case_does_not_come_back_into_a_new_draft() {
        let rounds = [sent_with(&[case("MT4", true)])];
        assert!(manual_case_sent(&rounds, &case("MT4", true)));
        assert!(!manual_case_sent(&rounds, &case("MT5", true)));

        let mut draft = Round::new(43539, 1, "a3ede3e");
        sync_manual(&mut draft, &[case("MT4", true)]);
        assert!(!manual_case_sent(&[draft.clone()], &case("MT4", true)));

        draft.state = RoundState::Sent;
        draft.items[0].include = false;
        assert!(!manual_case_sent(&[draft], &case("MT4", true)));
    }

    #[test]
    fn a_changed_case_comes_back_into_the_next_draft() {
        let rounds = [sent_with(&[case("MT4", true)])];
        let mut other_note = case("MT4", true);
        other_note.body = "### MT4\n\nNew note".into();
        assert!(!manual_case_sent(&rounds, &other_note));

        let mut other_result = case("MT4", true);
        other_result.status = "pass".into();
        assert!(!manual_case_sent(&rounds, &other_result));

        let mut next = Round::new(43539, 2, "b4");
        let pending: Vec<ManualCase> =
            [other_note, case("MT4", true)].into_iter().filter(|case| !manual_case_sent(&rounds, case)).collect();
        sync_manual(&mut next, &pending);
        assert_eq!(next.items.len(), 1);
        assert_eq!(next.items[0].body, "### MT4\n\nNew note");
    }

    #[test]
    fn a_draft_edit_before_the_send_does_not_make_the_case_new() {
        let mut round = Round::new(43539, 1, "a3ede3e");
        sync_manual(&mut round, &[case("MT4", true)]);
        round.edit_item("manual:MT4", Some("MT4 · Mine".into()), "My words".into());
        let mut newer = case("MT4", true);
        newer.body = "### MT4\n\nNewer note".into();
        sync_manual(&mut round, &[newer.clone()]);
        assert_eq!(round.items[0].body, "My words");
        round.state = RoundState::Sent;
        assert!(manual_case_sent(std::slice::from_ref(&round), &newer));
        assert!(!manual_case_sent(&[round], &case("MT4", true)));
    }

    #[test]
    fn a_round_from_before_the_result_was_saved_compares_the_text() {
        let mut round = sent_with(&[case("MT4", true)]);
        round.items[0].case_status = None;
        let mut other_result = case("MT4", true);
        other_result.status = "pass".into();
        assert!(manual_case_sent(&[round], &other_result));
    }

    #[test]
    fn a_stale_duplicate_draft_loses_the_sent_cases() {
        let sent = sent_with(&[case("MT4", true), case("MT5", true)]);
        let mut stale = Round::new(43539, 2, "a3ede3e");
        sync_manual(&mut stale, &[case("MT4", true), case("MT5", true)]);
        let rounds = [sent, stale.clone()];
        let cases = [case("MT4", true), case("MT5", true), case("MT6", true)];
        let pending: Vec<ManualCase> = cases.into_iter().filter(|case| !manual_case_sent(&rounds, case)).collect();
        assert_eq!(pending.iter().map(|case| case.id.as_str()).collect::<Vec<_>>(), ["MT6"]);

        sync_manual(&mut stale, &pending);
        let keys: Vec<&str> = stale.items.iter().map(|item| item.key.as_str()).collect();
        assert_eq!(keys, ["manual:MT6"]);

    }

    #[test]
    fn your_comment_has_one_key_for_the_same_text_and_line() {
        assert_eq!(your_key("a.ts", 3, "Why?"), your_key("a.ts", 3, "Why?"));
        assert_ne!(your_key("a.ts", 3, "Why?"), your_key("a.ts", 4, "Why?"));
        assert!(your_key("a.ts", 3, "Why?").starts_with("you:a.ts:3:"));
    }

    #[test]
    fn an_added_comment_joins_the_draft_with_its_first_title() {
        let mut round = Round::new(1, 1, "abc");
        let comment = new_comment(&round, None);
        assert_eq!(comment.key, "you:new-1");
        round.items.push(comment);
        assert_eq!(new_comment(&round, None).key, "you:new-2");

        round.set_comment_text("you:new-1", "  ".into(), "Some text".into());
        assert!(!round.items[0].include, "no title: out of the draft");
        assert!(round.items[0].waits_for_title());

        round.set_comment_text("you:new-1", "Why a new client?".into(), "Some text".into());
        assert!(round.items[0].include);
        round.set_ticked("you:new-1", false);
        round.set_comment_text("you:new-1", "Why a new client here?".into(), "Some text".into());
        assert!(!round.items[0].include, "your untick stays while you type");

        round.set_ticked("you:new-1", true);
        round.set_comment_text("you:new-1", String::new(), "Some text".into());
        assert!(!round.items[0].include, "a cleared title takes it out");
        assert!(round.delete_comment("you:new-1"));
        assert!(round.items.is_empty());
    }

    #[test]
    fn an_added_comment_with_no_title_never_posts() {
        let mut round = Round::new(1, 1, "abc");
        let mut comment = new_comment(&round, None);
        comment.include = true;
        comment.body = "Text with no title".into();
        round.items.push(comment);
        let plan = plan(&round, &plan_context(&Commentable::default()));
        assert!(!plan.review.body.contains("Text with no title"));
    }

    #[test]
    fn a_case_of_yours_with_no_title_never_posts() {
        let untitled = ManualCase {
            id: "Y1".into(),
            title: "Y1 · ".into(),
            body: "### Y1 · ".into(),
            attachments: Vec::new(),
            text: CaseText::default(),
            ..case("Y1", true)
        };
        let mut round = Round::new(1, 1, "abc");
        sync_manual(&mut round, std::slice::from_ref(&untitled));
        assert_eq!(round.included().count(), 0);

        // A round file from before the fix may hold the case ticked.
        round.items.push(Item { key: "manual:Y1".into(), source: Source::Manual, include: true, ..Default::default() });
        round.items.last_mut().unwrap().follow_case(&untitled);
        assert_eq!(plan(&round, &plan_context(&Commentable::default())).manual, None);
        round.decision = Decision::Comment;
        assert_eq!(guard(&round, &context()), Err(Block::Empty));
        assert_eq!(up_next_chip(&[round], None, None), None);
    }

    #[test]
    fn an_inline_comment_loses_its_lines_on_a_new_file() {
        let mut round = Round::new(1, 1, "abc");
        round.items.push(new_comment(&round, Some("a.ts".into())));
        round.set_lines("you:new-1", Some((3, 5)));
        round.set_comment_path("you:new-1", Some("a.ts".into()));
        assert_eq!(round.items[0].line, Some(3));
        round.set_comment_path("you:new-1", Some("b.ts".into()));
        assert_eq!(
            (round.items[0].path.as_deref(), round.items[0].line),
            (Some("b.ts"), None)
        );
    }

    // Decide

    #[test]
    fn someone_elses_pr_goes_to_github_and_yours_to_the_agent() {
        assert_eq!(destination("arvin", "roman", None), Destination::GitHub);
        assert_eq!(destination("roman", "roman", None), Destination::Agent);
        assert_eq!(destination("Roman", "roman", None), Destination::Agent);
        assert_eq!(destination("arvin", "roman", Some(Destination::Agent)), Destination::Agent);
    }

    fn context() -> GuardContext {
        GuardContext { pr_open: true, destination: Destination::GitHub, gh_attaches: true, own_pr: false }
    }

    #[test]
    fn an_empty_approve_can_send_but_an_empty_request_cannot() {
        let mut round = Round::new(1, 1, "abc");
        round.decision = Decision::Approve;
        assert_eq!(guard(&round, &context()), Ok(()));
        round.decision = Decision::RequestChanges;
        assert_eq!(guard(&round, &context()), Err(Block::NeedsSummary));
        round.decision = Decision::Comment;
        assert_eq!(guard(&round, &context()), Err(Block::Empty));
        round.summary = "Looks fine.".into();
        assert_eq!(guard(&round, &context()), Ok(()));
    }

    #[test]
    fn a_closed_pr_a_busy_round_and_an_old_gh_block_the_send() {
        let mut round = Round::new(1, 1, "abc");
        round.add(agent("f1", "a.ts", 3));
        assert_eq!(guard(&round, &GuardContext { pr_open: false, ..context() }), Err(Block::PrClosed));
        round.state = RoundState::Sending;
        assert_eq!(guard(&round, &context()), Err(Block::Busy));
        round.state = RoundState::Draft;
        round.items.push(Item {
            key: "manual:MT4".into(),
            source: Source::Manual,
            body: "x".into(),
            attachments: vec!["/x.jpg".into()],
            include: true,
            ..Default::default()
        });
        assert_eq!(guard(&round, &GuardContext { gh_attaches: false, ..context() }), Err(Block::OldGh));
    }

    #[test]
    fn the_agent_needs_no_decision_and_your_own_pr_cannot_approve_on_github() {
        let mut round = Round::new(1, 1, "abc");
        round.add(agent("f1", "a.ts", 3));
        let agent_context = GuardContext { destination: Destination::Agent, own_pr: true, ..context() };
        assert_eq!(guard(&round, &agent_context), Ok(()));
        let own_github = GuardContext { own_pr: true, ..context() };
        assert_eq!(guard(&round, &own_github), Err(Block::OwnPrDecision));
        round.decision = Decision::Comment;
        assert_eq!(guard(&round, &own_github), Ok(()));
    }

    // Send plan

    const PATCH: &str = "diff --git a/a.ts b/a.ts\n\
--- a/a.ts\n\
+++ b/a.ts\n\
@@ -1,3 +1,4 @@\n\
\x20one\n\
+two\n\
\x20three\n\
-gone\n\
+four\n\
diff --git a/b.ts b/b.ts\n\
new file mode 100644\n\
--- /dev/null\n\
+++ b/b.ts\n\
@@ -0,0 +1,2 @@\n\
+x\n\
+y\n";

    #[test]
    fn commentable_lines_are_the_new_side_of_each_hunk() {
        let lines = commentable_lines(PATCH);
        assert!(lines.contains("a.ts", 1));
        assert!(lines.contains("a.ts", 2));
        assert!(lines.contains("a.ts", 4));
        assert!(!lines.contains("a.ts", 9));
        assert!(lines.contains("b.ts", 2));
        assert!(!lines.contains("c.ts", 1));
    }

    fn plan_context(commentable: &Commentable) -> PlanContext<'_> {
        PlanContext { commentable, sha_on_github: true, pending: false }
    }

    #[test]
    fn items_on_diff_lines_go_inline_and_the_rest_into_the_body() {
        let commentable = commentable_lines(PATCH);
        let mut round = Round::new(43539, 1, "a3ede3e");
        round.summary = "Two things.".into();
        round.add(agent("f1", "a.ts", 2));
        round.add(agent("f2", "a.ts", 9));
        round.add(Item { key: "agent:g".into(), body: "General note".into(), include: true, ..Default::default() });
        let plan = plan(&round, &plan_context(&commentable));
        assert_eq!(plan.review.commit_id, "a3ede3e");
        assert_eq!(plan.review.event, Some("REQUEST_CHANGES"));
        assert_eq!(plan.review.comments.len(), 1);
        assert_eq!(plan.review.comments[0].path, "a.ts");
        assert_eq!(plan.review.comments[0].line, 2);
        assert_eq!(plan.review.comments[0].side, "RIGHT");
        assert_eq!(plan.review.comments[0].body, "Finding f1");
        assert_eq!(plan.inline_keys, ["agent:f1"]);
        assert_eq!(plan.moved_to_body, ["agent:f2"]);
        assert!(plan.review.body.starts_with("Two things."));
        assert!(plan.review.body.contains("`a.ts:9`"));
        assert!(plan.review.body.contains("Finding f2"));
        assert!(plan.review.body.contains("General note"));
        assert!(plan.review.body.ends_with(&marker(43539, 1)));
    }

    #[test]
    fn a_force_push_moves_every_inline_item_into_the_body() {
        let commentable = commentable_lines(PATCH);
        let mut round = Round::new(1, 1, "gone");
        round.add(agent("f1", "a.ts", 2));
        let plan = plan(&round, &PlanContext { sha_on_github: false, ..plan_context(&commentable) });
        assert!(plan.review.comments.is_empty());
        assert_eq!(plan.moved_to_body, ["agent:f1"]);
    }

    #[test]
    fn manual_cases_with_screenshots_post_first_as_their_own_comment() {
        let commentable = commentable_lines(PATCH);
        let mut round = Round::new(43539, 1, "a3ede3e");
        sync_manual(&mut round, &[case("MT4", true)]);
        let plan = plan(&round, &plan_context(&commentable));
        let manual = plan.manual.expect("manual comment");
        assert!(manual.body.contains("### MT4"));
        assert!(manual.body.contains("![MT4](</r/rounds/round-1/MT4.jpg>)"));
        assert!(manual.body.ends_with(&manual_marker(43539, 1)));
        assert_eq!(manual.attachments, [PathBuf::from("/r/rounds/round-1/MT4.jpg")]);
        assert!(!plan.review.body.contains("### MT4"));
    }

    #[test]
    fn manual_cases_without_screenshots_also_post_as_their_own_comment() {
        let commentable = commentable_lines(PATCH);
        let mut round = Round::new(43539, 1, "a3ede3e");
        sync_manual(&mut round, &[ManualCase { attachments: Vec::new(), ..case("MT4", true) }]);
        round.add(agent("f1", "a.ts", 2));
        let plan = plan(&round, &plan_context(&commentable));
        let manual = plan.manual.expect("manual comment");
        assert!(manual.body.starts_with("Acceptance test: 1 case to look at."));
        assert!(manual.body.contains("### MT4"));
        assert!(manual.attachments.is_empty());
        assert!(!plan.review.body.contains("### MT4"));
        assert_eq!(plan.review.comments.len(), 1);
    }

    #[test]
    fn a_pending_review_keeps_cases_without_screenshots_in_its_body() {
        let commentable = commentable_lines(PATCH);
        let mut round = Round::new(43539, 1, "a3ede3e");
        sync_manual(&mut round, &[ManualCase { attachments: Vec::new(), ..case("MT4", true) }]);
        let plan = plan(&round, &PlanContext { pending: true, ..plan_context(&commentable) });
        assert_eq!(plan.manual, None, "nothing public before the review is submitted");
        assert!(plan.review.body.contains("### MT4"));
    }

    #[test]
    fn unticked_items_stay_out_and_pending_has_no_event() {
        let commentable = commentable_lines(PATCH);
        let mut round = Round::new(1, 1, "abc");
        round.add(agent("f1", "a.ts", 2));
        round.items[0].include = false;
        round.decision = Decision::Approve;
        let plan = plan(&round, &PlanContext { pending: true, ..plan_context(&commentable) });
        assert!(plan.review.comments.is_empty());
        assert_eq!(plan.review.event, None);
    }

    // Round state

    #[test]
    fn a_send_moves_through_its_states() {
        use RoundState::*;
        assert_eq!(next(Draft, &SendEvent::Start), Sending);
        assert_eq!(next(Failed, &SendEvent::Start), Sending);
        assert_eq!(next(Partial, &SendEvent::Start), Sending);
        assert_eq!(next(Sending, &SendEvent::Succeeded), Sent);
        assert_eq!(next(Sending, &SendEvent::SavedPending), Pending);
        assert_eq!(next(Sending, &SendEvent::Failed), Failed);
        assert_eq!(next(Sending, &SendEvent::PartlyFailed), Partial);
        assert_eq!(next(Sending, &SendEvent::Restarted), Unknown);
        assert_eq!(next(Unknown, &SendEvent::FoundOnGitHub { pending: false }), Sent);
        assert_eq!(next(Unknown, &SendEvent::NotOnGitHub), Failed);
        assert_eq!(next(Pending, &SendEvent::FoundOnGitHub { pending: false }), Sent);
        assert_eq!(next(Pending, &SendEvent::NotOnGitHub), Draft);
        assert_eq!(next(Pending, &SendEvent::FoundOnGitHub { pending: true }), Pending);
    }

    #[test]
    fn a_sent_round_and_a_busy_one_ignore_a_second_send() {
        use RoundState::*;
        assert_eq!(next(Sent, &SendEvent::Start), Sent);
        assert_eq!(next(Sending, &SendEvent::Start), Sending);
        assert_eq!(next(Sent, &SendEvent::Failed), Sent);
    }

    #[test]
    fn the_review_is_found_by_its_marker() {
        let round = Round::new(43539, 1, "abc");
        let reviews = [
            GitHubReview { id: 1, body: "Other".into(), state: "COMMENTED".into(), html_url: String::new(), submitted_at: None },
            GitHubReview {
                id: 2,
                body: format!("Text\n\n{}", marker(43539, 1)),
                state: "CHANGES_REQUESTED".into(),
                html_url: "u".into(),
                submitted_at: None,
            },
            GitHubReview { id: 3, body: marker(43539, 2), state: "COMMENTED".into(), html_url: String::new(), submitted_at: None },
        ];
        assert_eq!(find_review(&round, &reviews).map(|review| review.id), Some(2));
        assert_eq!(find_review(&Round::new(43539, 3, "x"), &reviews), None);
    }

    #[test]
    fn only_a_sent_round_with_manual_cases_says_when_they_left() {
        let mut round = Round::new(43539, 1, "a3ede3e");
        sync_manual(&mut round, &[case("MT4", true)]);
        round.sent.at = "2026-11-20T07:15:15Z".into();
        assert_eq!(manual_cases_sent_at(std::slice::from_ref(&round)), None);

        round.state = RoundState::Sent;
        let sent_at = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_795_158_915);
        assert_eq!(manual_cases_sent_at(std::slice::from_ref(&round)), Some(sent_at));

        let mut without_cases = sent_round();
        without_cases.sent.at = "2026-11-20T09:00:00Z".into();
        assert_eq!(manual_cases_sent_at(&[round, without_cases]), Some(sent_at));
    }
}

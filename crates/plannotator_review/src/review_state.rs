//! The review state: what the threads sidebar shows for each review thread,
//! read from the review folder and the progress that the skill writes.

use crate::{
    actions::{ActionProgress, ReviewAction},
    guide::LoadedGuide,
    manual_test_view::ManualTestResults,
    panel_state::PanelState,
    review_round::CaseField,
};
use agent_ui::TerminalId;
use gpui::SharedString;
use std::path::{Path, PathBuf};
pub use thread_board::EmptyTone;
use thread_board::{ReviewRow, ReviewStep, StepState, ThreadKind, ThreadState, WorktreePr};
use util::ResultExt as _;

/// The sidebar row of each review thread of the worktree, by thread.
pub fn review_rows(state: &PanelState) -> Vec<(TerminalId, ReviewRow)> {
    ReviewAction::ALL
        .iter()
        .filter_map(|action| {
            let row = state.review_rows.get(action)?;
            let thread = state.actions.thread(*action)?;
            let thread = TerminalId::from_key_string(thread).log_err()?;
            Some((thread, row.clone()))
        })
        .collect()
}

/// The name of each thread that runs a review action, Fix included, so the
/// sidebar shows "Agent review" and not the title that Claude Code sets.
pub fn review_thread_titles(state: &PanelState) -> Vec<(TerminalId, SharedString)> {
    ReviewAction::TRACKED
        .iter()
        .filter_map(|action| {
            let thread = state.actions.thread(*action)?;
            let thread = TerminalId::from_key_string(thread).log_err()?;
            Some((thread, SharedString::from(action.title())))
        })
        .collect()
}

/// The result tab of the review thread `terminal_id`, which a click on its
/// row and its next action open. None for a thread that is not a review.
pub fn result_target(state: &PanelState, terminal_id: &str) -> Option<crate::OpenReview> {
    let action = ReviewAction::ALL
        .iter()
        .find(|action| state.actions.thread(**action) == Some(terminal_id))?;
    match action {
        ReviewAction::AgentReview => Some(crate::OpenReview::Findings),
        ReviewAction::ManualTest => Some(crate::OpenReview::AcceptanceTest),
        ReviewAction::GuidedReview => Some(crate::OpenReview::Guide),
        ReviewAction::Fix => None,
    }
}

/// How a fact of the findings tab shows its value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FactTone {
    Plain,
    /// The blast radius level, as a severity rank: 4 for high.
    Level(u8),
    /// The "For you" note.
    Accent,
}

/// One short fact beside the review summary in the findings tab.
#[derive(Clone, Debug, PartialEq)]
pub struct FindingsFact {
    pub label: &'static str,
    pub value: String,
    pub tone: FactTone,
    /// The full text, for the tooltip.
    pub detail: Option<String>,
}

/// The top of the findings tab: the review summary, the facts beside it,
/// and the findings above the floor (High and Critical) that you tick.
#[derive(Clone, Debug, PartialEq)]
pub struct FindingsOverview {
    pub summary: Option<String>,
    pub facts: Vec<FindingsFact>,
    pub findings: Vec<crate::findings::ExternalAnnotation>,
}

#[cfg(test)]
/// The findings tab of the finished agent review of the worktree.
pub fn findings_overview(state: &PanelState) -> Option<FindingsOverview> {
    let saved = state.agent_saved.as_ref()?;
    Some(saved_findings_overview(saved))
}

pub fn saved_findings_overview(saved: &crate::panel_state::SavedAgentReview) -> FindingsOverview {
    let mut facts = Vec::new();
    if let Some(blast_radius) = &saved.blast_radius {
        let value = match &blast_radius.reason {
            Some(reason) => format!("{} · {reason}", blast_radius.level),
            None => blast_radius.level.clone(),
        };
        facts.push(FindingsFact {
            label: "Blast radius",
            detail: Some(value.clone()),
            value,
            tone: FactTone::Level(blast_radius_rank(&blast_radius.level)),
        });
    }
    if let Some(requirements) = &saved.requirements {
        facts.push(FindingsFact {
            label: "Requirements",
            value: requirements.clone(),
            tone: FactTone::Plain,
            detail: None,
        });
    }
    if let Some(below_floor) = &saved.below_floor {
        facts.push(FindingsFact {
            label: "Below the floor",
            value: crate::findings::severity_counts(below_floor),
            tone: FactTone::Plain,
            detail: None,
        });
    }
    if let Some(note) = crate::findings::for_you_note(&saved.findings) {
        facts.push(FindingsFact {
            label: "For you",
            value: crate::findings::for_you_headline(&note),
            tone: FactTone::Accent,
            detail: Some(note),
        });
    }
    FindingsOverview {
        summary: saved.summary.clone(),
        facts,
        findings: above_the_floor(&saved.findings),
    }
}

/// The findings of Critical and High severity. The rest are below the floor,
/// and the "For you" note is not a finding.
pub fn above_the_floor(findings: &[crate::findings::ExternalAnnotation]) -> Vec<crate::findings::ExternalAnnotation> {
    findings
        .iter()
        .filter(|finding| {
            finding
                .severity
                .as_deref()
                .is_some_and(|severity| crate::findings::severity_rank(severity) >= 4)
        })
        .cloned()
        .collect()
}

/// One finding of the Findings tab, with its whole text.
#[derive(Clone, Debug, PartialEq)]
pub struct FindingCard {
    pub key: String,
    /// From 1, in the order of the tab. ⌥1 to ⌥9 open the first nine.
    pub number: usize,
    pub severity: Option<String>,
    /// Your title, or the first sentence of the agent's text.
    pub title: String,
    /// The rest of the text, as Markdown.
    pub body: String,
    /// "harness.mjs:161–164", or "Review body".
    pub place: String,
    pub ticked: bool,
    pub edited: bool,
}

/// A finding under its file in "Changed files".
#[derive(Clone, Debug, PartialEq)]
pub struct FileFinding {
    pub key: String,
    pub number: usize,
    /// "161–164", or "99".
    pub lines: String,
    pub title: String,
}

/// A file of the PR in "Changed files", with the findings on it.
#[derive(Clone, Debug, PartialEq)]
pub struct ChangedFile {
    pub path: String,
    pub name: String,
    /// The folder of the file with its trailing slash, or "" at the root.
    pub folder: String,
    pub added: u32,
    pub removed: u32,
    pub findings: Vec<FileFinding>,
}

/// The Findings tab under the summary and the facts: the findings above the
/// floor with their whole text, and the files of the PR with the findings
/// on them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FindingsPage {
    /// "Done: 3 High findings".
    pub status: String,
    /// "0 of 3 in draft".
    pub draft: String,
    pub cards: Vec<FindingCard>,
    pub files: Vec<ChangedFile>,
    /// "4 files · +697".
    pub files_line: String,
    /// The thread key of the agent review, for "Agent terminal".
    pub agent_terminal: Option<String>,
    pub done_control: Option<DoneControl>,
}

/// The first sentence of `text` and the text after it. A first line with
/// no sentence end is all title.
fn title_and_rest(text: &str) -> (String, String) {
    let title = first_sentence(text);
    let mut offset = 0;
    for line in text.split_inclusive('\n') {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            offset += line.len();
            continue;
        }
        let end = line.find(". ").map_or(line.len(), |end| end + 2);
        let rest = text.get(offset + end..).unwrap_or_default();
        return (title, rest.trim().to_string());
    }
    (title, String::new())
}

/// The Findings tab of `findings` (the findings above the floor), with your
/// text and ticks from the open round of the draft, and the changed files
/// from the git stats of the worktree.
pub fn findings_page(state: &PanelState, findings: &[crate::findings::ExternalAnnotation]) -> FindingsPage {
    use crate::review_round::RoundState;

    let open_round = posted_round(state).or_else(|| {
        state
            .rounds
            .last()
            .filter(|round| round.state != RoundState::Sent)
    });
    let mut cards = Vec::new();
    let mut card_paths: Vec<Option<String>> = Vec::new();
    for (ix, finding) in findings.iter().enumerate() {
        let key = format!("agent:{}", finding.id);
        let in_draft = open_round.and_then(|round| round.items.iter().find(|item| item.key == key));
        let source = crate::findings::draft_item(finding);
        let item = in_draft.unwrap_or(&source);
        let (title, body) = match &item.title {
            Some(title) => (title.clone(), item.body.trim().to_string()),
            None => title_and_rest(&item.body),
        };
        let lines = item_lines(item);
        card_paths.push(item.path.clone().filter(|_| lines.is_some()));
        cards.push(FindingCard {
            number: ix + 1,
            severity: item.severity.clone().or_else(|| finding.severity.clone()),
            title,
            body,
            place: finding_place(item.path.as_deref(), lines),
            ticked: in_draft.is_some_and(|item| item.include),
            edited: in_draft.is_some_and(|item| item.edited),
            key,
        });
    }

    let mut files: Vec<ChangedFile> = Vec::new();
    let file_of = |path: &str, files: &mut Vec<ChangedFile>| -> usize {
        if let Some(ix) = files.iter().position(|file| file.path == path) {
            return ix;
        }
        let stat = state.file_stats.get(path).copied().unwrap_or_default();
        let name = file_name(path);
        let folder = path.strip_suffix(name.as_str()).unwrap_or_default().to_string();
        files.push(ChangedFile {
            path: path.to_string(),
            name,
            folder,
            added: stat.added,
            removed: stat.removed,
            findings: Vec::new(),
        });
        files.len() - 1
    };
    for (card, path) in cards.iter().zip(&card_paths) {
        let Some(path) = path else {
            continue;
        };
        let ix = file_of(path, &mut files);
        let lines = card
            .place
            .rsplit_once(':')
            .map(|(_, lines)| lines.to_string())
            .unwrap_or_default();
        if let Some(file) = files.get_mut(ix) {
            file.findings.push(FileFinding {
                key: card.key.clone(),
                number: card.number,
                lines,
                title: card.title.clone(),
            });
        }
    }
    let mut other_paths: Vec<&String> = state.file_stats.keys().collect();
    other_paths.sort();
    for path in other_paths {
        file_of(path, &mut files);
    }
    let added: u32 = files.iter().map(|file| file.added).sum();
    let files_line = match files.len() {
        1 => format!("1 file · +{added}"),
        count => format!("{count} files · +{added}"),
    };
    let ticked = cards.iter().filter(|card| card.ticked).count();
    FindingsPage {
        status: crate::findings::result_line(
            findings.iter().filter_map(|finding| finding.severity.as_deref()),
        ),
        draft: format!("{ticked} of {} in draft", cards.len()),
        cards,
        files,
        files_line,
        agent_terminal: state
            .actions
            .thread(crate::actions::ReviewAction::AgentReview)
            .map(str::to_string),
        done_control: done_control(state, ReviewAction::AgentReview),
    }
}

fn blast_radius_rank(level: &str) -> u8 {
    match level {
        "critical" => 5,
        "high" => 4,
        "medium" => 3,
        _ => 2,
    }
}

/// The dock shows Start review when the worktree is open, it has a PR, and
/// no review of the PR started or left a result.
pub fn shows_start_review(state: &PanelState) -> bool {
    let started = ReviewAction::ALL
        .iter()
        .any(|action| state.actions.thread(*action).is_some());
    !state.roots.is_empty()
        && state.pr.is_some()
        && !started
        && state.review_rows.is_empty()
        && state.rounds.is_empty()
}

/// What the dock's button for one review does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReviewStart {
    /// The review has no thread and no result.
    Start,
    /// The review ran, or its thread started and wrote nothing. A new run
    /// replaces the last one.
    RunAgain,
    /// The review runs now, or its thread died before it wrote progress.
    /// The button stays on, so a dead run is never a dead end.
    Running,
}

/// A button for each review in the dock, once a review of the worktree
/// started. A worktree with no review keeps Start review instead.
pub fn review_starts(state: &PanelState) -> Vec<(ReviewAction, ReviewStart)> {
    if state.roots.is_empty() || state.pr.is_none() || shows_start_review(state) {
        return Vec::new();
    }
    ReviewAction::ALL
        .into_iter()
        .map(|action| {
            let start = match state.review_rows.get(&action) {
                Some(row) if row.state == ThreadState::Running => ReviewStart::Running,
                Some(_) => ReviewStart::RunAgain,
                None if state.actions.thread(action).is_some() => ReviewStart::Running,
                None => ReviewStart::Start,
            };
            (action, start)
        })
        .collect()
}

/// The PR of the worktree, for its heading in the sidebar.
pub fn worktree_pr(state: &PanelState) -> Option<WorktreePr> {
    let pr = state.pr.as_ref()?;
    Some(WorktreePr {
        number: pr.number,
        title: n8n_worktree_manager::reviews::display_title(&pr.title).into(),
    })
}

/// The header of the Review dock: the PR and its links.
#[derive(Clone, Debug, PartialEq)]
pub struct DockHeader {
    /// The PR number and title, such as "#47233 Add MCP exploratory QA skill".
    pub title: String,
    /// The author and the base branch.
    pub byline: String,
    pub pr_url: String,
    /// None when no ticket key is known: the Linear button is then disabled.
    pub linear_url: Option<String>,
}

/// The dock header of the worktree's PR. None without a PR.
pub fn dock_header(state: &PanelState) -> Option<DockHeader> {
    let pr = state.pr.as_ref()?;
    let base = (!pr.base_ref_name.is_empty()).then(|| format!("base origin/{}", pr.base_ref_name));
    let author = Some(pr.author_login().to_string()).filter(|author| !author.is_empty());
    Some(DockHeader {
        title: format!(
            "#{} {}",
            pr.number,
            n8n_worktree_manager::reviews::display_title(&pr.title)
        ),
        byline: author
            .into_iter()
            .chain(base)
            .collect::<Vec<_>>()
            .join(" · "),
        pr_url: pr.url.clone(),
        linear_url: state
            .linear_issue
            .as_deref()
            .map(crate::tools::linear_issue_url),
    })
}

/// The footer of the dock that sends the review draft.
#[derive(Clone, Debug, PartialEq)]
pub struct DraftFooter {
    /// "Send to": a GitHub review or a coding agent.
    pub destination: crate::review_round::Destination,
    /// The events that "As" offers: all three, only Comment on your own PR,
    /// none for the coding agent.
    pub events: Vec<crate::review_round::Decision>,
    pub event: crate::review_round::Decision,
    /// The main button. It names the action, not the event.
    pub primary: &'static str,
    /// Whether "Save as pending" shows.
    pub save_pending: bool,
    /// The reviews found nothing to post: the footer has only "Approve on
    /// GitHub".
    pub approve_only: bool,
}

/// The footer of the worktree's PR. None without a PR. `sending` is true
/// while a send runs.
pub fn draft_footer(state: &PanelState, sending: bool) -> Option<DraftFooter> {
    use crate::review_round::{Decision, Destination, RoundState};

    let pr = state.pr.as_ref()?;
    if posted_round(state).is_some() {
        return None;
    }
    let author = pr.author_login();
    let own_pr = !state.me.is_empty() && author.eq_ignore_ascii_case(&state.me);
    match dock_empty(state).map(|empty| empty.tone) {
        Some(EmptyTone::Running | EmptyTone::NotStarted) => return None,
        Some(EmptyTone::Done) if own_pr => return None,
        Some(EmptyTone::Done) => {
            return Some(DraftFooter {
                destination: Destination::GitHub,
                events: vec![Decision::Approve],
                event: Decision::Approve,
                primary: if sending { "Sending…" } else { "Approve on GitHub" },
                save_pending: false,
                approve_only: true,
            });
        }
        _ => {}
    }
    let round = state.rounds.last().filter(|round| round.state != RoundState::Sent);
    let destination = crate::review_round::destination(author, &state.me, round.and_then(|round| round.destination));
    let round_state = round.map_or(RoundState::Draft, |round| round.state);
    let sending = sending || round_state == RoundState::Sending;
    let (events, event) = match destination {
        Destination::Agent => (Vec::new(), Decision::Comment),
        Destination::GitHub if own_pr => (vec![Decision::Comment], Decision::Comment),
        Destination::GitHub => (
            vec![Decision::Comment, Decision::Approve, Decision::RequestChanges],
            round.map_or(Decision::RequestChanges, |round| round.decision),
        ),
    };
    let primary = match (destination, round_state) {
        _ if sending => "Sending…",
        (Destination::Agent, _) => "Send to agent",
        (Destination::GitHub, RoundState::Failed | RoundState::Partial | RoundState::Unknown) => "Retry",
        (Destination::GitHub, _) => "Submit review",
    };
    Some(DraftFooter {
        destination,
        events,
        event,
        primary,
        save_pending: destination == Destination::GitHub && round_state != RoundState::Pending,
        approve_only: false,
    })
}

/// The round that went out and that the dock still shows, read only: the
/// newest round, sent, while the PR head is where it was when it went out.
/// New commits open the next round.
pub fn posted_round(state: &PanelState) -> Option<&crate::review_round::Round> {
    let round = state
        .rounds
        .last()
        .filter(|round| round.state == crate::review_round::RoundState::Sent)?;
    let head = &state.pr.as_ref()?.head_ref_oid;
    // A round saved before the head was kept went out at its own commit.
    let sent_at = if round.sent.head.is_empty() { &round.sha } else { &round.sent.head };
    (sent_at == head).then_some(round)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BandTone {
    /// Gray: no review started, or nothing in the draft while they run.
    Idle,
    /// Yellow: the review did not go out yet.
    Attention,
    /// Green: the review went out.
    Done,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BandLink {
    /// The posted review on GitHub.
    GitHubReview(String),
    /// The thread key of the coding agent's fix thread.
    AgentThread(String),
}

impl BandLink {
    pub fn label(&self) -> &'static str {
        match self {
            BandLink::GitHubReview(_) => "Open on GitHub",
            BandLink::AgentThread(_) => "Open agent thread",
        }
    }
}

/// The status band above the dock footer: whether the review went out.
#[derive(Clone, Debug, PartialEq)]
pub struct DockBand {
    pub tone: BandTone,
    pub title: &'static str,
    pub line: String,
    pub link: Option<BandLink>,
}

/// The band of the worktree's PR. None without a PR. `offset` is the local
/// time zone, for the time the review went out.
pub fn dock_band(state: &PanelState, offset: &chrono::FixedOffset) -> Option<DockBand> {
    use crate::review_round::Destination;

    state.pr.as_ref()?;
    if shows_start_review(state) {
        return Some(DockBand {
            tone: BandTone::Idle,
            title: "Not started",
            line: "No review of this PR yet".to_string(),
            link: None,
        });
    }
    let Some(round) = posted_round(state) else {
        let draft = draft_sections(state);
        if draft_is_empty(&draft) && reviews_running(state) {
            return Some(DockBand {
                tone: BandTone::Idle,
                title: "Not posted",
                line: format!("Round {} · nothing in the draft yet", draft.number),
                link: None,
            });
        }
        return Some(DockBand {
            tone: BandTone::Attention,
            title: "Needs your attention",
            line: format!("Not posted · round {} · {}", draft.number, draft.count),
            link: None,
        });
    };
    let items = match round.to_post().count() {
        1 => "1 item".to_string(),
        count => format!("{count} items"),
    };
    let time = chrono::DateTime::parse_from_rfc3339(&round.sent.at)
        .map(|time| time.with_timezone(offset).format("%-I:%M %p").to_string())
        .ok();
    let agent = round.destination == Some(Destination::Agent) && round.sent.decision.is_none();
    let (title, first, link) = if agent {
        (
            "Sent to coding agent",
            format!("Round {}", round.number),
            Some(round.sent.thread_id.clone())
                .filter(|key| !key.is_empty())
                .map(BandLink::AgentThread),
        )
    } else {
        (
            "Posted to GitHub",
            format!(
                "{} · round {}",
                round.sent.decision.unwrap_or(round.decision).label(),
                round.number
            ),
            Some(round.sent.review_url.clone())
                .filter(|url| !url.is_empty())
                .map(BandLink::GitHubReview),
        )
    };
    Some(DockBand {
        tone: BandTone::Done,
        title,
        line: [Some(first), Some(items), time]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" · "),
        link,
    })
}

/// What a button of an empty state does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EmptyAction {
    StartReview,
    /// Opens the terminal thread of the review.
    OpenThread(ReviewAction),
    /// Opens the Below the floor section of the dock.
    ShowBelowTheFloor,
    /// Opens the Acceptance test tab with its cases.
    ShowTheCases,
    /// Opens the diff of the worktree.
    OpenTheDiff,
}

impl EmptyAction {
    pub fn label(self) -> &'static str {
        match self {
            EmptyAction::StartReview => "Start review",
            EmptyAction::OpenThread(_) => "Open thread",
            EmptyAction::ShowBelowTheFloor => "Show below the floor",
            EmptyAction::ShowTheCases => "Show the cases",
            EmptyAction::OpenTheDiff => "Open the diff",
        }
    }
}

/// A view with nothing to show: the state color of its dot, what is
/// missing, when it comes, and its buttons (the main action first).
#[derive(Clone, Debug, PartialEq)]
pub struct EmptyView {
    pub tone: EmptyTone,
    pub title: String,
    pub text: String,
    pub actions: Vec<EmptyAction>,
}

/// The review draft has no item, also no comment of yours without a title.
/// Below the floor findings are not in the draft.
fn draft_is_empty(draft: &DraftSections) -> bool {
    draft
        .sections
        .iter()
        .filter(|section| section.kind != DraftSectionKind::BelowTheFloor)
        .all(|section| section.rows.is_empty())
}

/// The reviews that fill the draft, the agent review and the acceptance
/// test, that started.
fn draft_reviews(state: &PanelState) -> impl Iterator<Item = &ReviewRow> {
    [ReviewAction::AgentReview, ReviewAction::ManualTest]
        .into_iter()
        .filter_map(|action| state.review_rows.get(&action))
}

fn reviews_running(state: &PanelState) -> bool {
    draft_reviews(state).any(|row| row.state != ThreadState::Done)
}

fn own_pr(state: &PanelState) -> bool {
    state.pr.as_ref().is_some_and(|pr| {
        !state.me.is_empty() && pr.author_login().eq_ignore_ascii_case(&state.me)
    })
}

/// The body of the dock when it has nothing to list: no PR, a PR with no
/// review, reviews that run with an empty draft, or reviews that found
/// nothing. None when the draft has items or went out.
pub fn dock_empty(state: &PanelState) -> Option<EmptyView> {
    if state.pr.is_none() {
        return Some(EmptyView {
            tone: EmptyTone::NotStarted,
            title: "No PR to review".to_string(),
            text: "The dock holds your GitHub review of a PR. A spec review opens in its own tab, beside the agent."
                .to_string(),
            actions: Vec::new(),
        });
    }
    if shows_start_review(state) {
        return Some(EmptyView {
            tone: EmptyTone::NotStarted,
            title: "No review of this PR yet".to_string(),
            text: "Start review runs the agent review, the acceptance test and the guided review, each in its own thread."
                .to_string(),
            actions: vec![EmptyAction::StartReview],
        });
    }
    if posted_round(state).is_some() || !draft_is_empty(&draft_sections(state)) {
        return None;
    }
    if reviews_running(state) {
        return Some(EmptyView {
            tone: EmptyTone::Running,
            title: "The reviews are running".to_string(),
            text: "Findings and failed cases come in here as each review ends. The sidebar shows how far each one is. \
                   + Add works now: your own comments do not wait."
                .to_string(),
            actions: Vec::new(),
        });
    }
    if draft_reviews(state).next().is_none() {
        return None;
    }
    let mut found = Vec::new();
    if state.review_rows.contains_key(&ReviewAction::AgentReview) {
        found.push("no High or Critical finding".to_string());
    }
    if let Some((_, results)) = &state.manual_results {
        let (passed, _, blocked) = results.counts();
        found.push(if blocked == 0 {
            format!("all {passed} acceptance cases passed")
        } else {
            format!("no acceptance case failed ({blocked} blocked)")
        });
    }
    let mut text = found.join(", and ");
    if let Some(first) = text.get(..1) {
        text = format!("{}{}. ", first.to_uppercase(), &text[1..]);
    }
    text.push_str(if own_pr(state) {
        "Add a comment of your own if you want."
    } else {
        "Approve the PR, or add a comment of your own."
    });
    Some(EmptyView {
        tone: EmptyTone::Done,
        title: "Nothing to post".to_string(),
        text,
        actions: Vec::new(),
    })
}

/// A review tab that can open empty.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReviewTab {
    Findings,
    AcceptanceTest,
    Guide,
}

impl ReviewTab {
    pub fn action(self) -> ReviewAction {
        match self {
            ReviewTab::Findings => ReviewAction::AgentReview,
            ReviewTab::AcceptanceTest => ReviewAction::ManualTest,
            ReviewTab::Guide => ReviewAction::GuidedReview,
        }
    }
}

/// The status bar of a review tab: the state dot and its line.
#[derive(Clone, Debug, PartialEq)]
pub struct TabStatus {
    pub tone: EmptyTone,
    pub line: String,
}

/// A review tab with nothing to show yet, or with nothing to show at all.
#[derive(Clone, Debug, PartialEq)]
pub struct EmptyTab {
    pub title: String,
    pub status: TabStatus,
    pub empty: EmptyView,
}

/// The status line of a review that has not ended. It names the step that
/// its sidebar row shows running, or waiting on you.
fn running_status(state: &PanelState, action: ReviewAction) -> Option<TabStatus> {
    let row = state.review_rows.get(&action)?;
    if row.state == ThreadState::Done {
        return None;
    }
    let step = row
        .steps
        .iter()
        .find(|step| matches!(step.state, StepState::Running | StepState::Now))
        .or_else(|| row.steps.iter().find(|step| step.state != StepState::Done))?;
    let verb = match row.state {
        ThreadState::Waiting => "waits on you",
        ThreadState::Stuck => "is stuck",
        _ => "is running",
    };
    Some(TabStatus {
        tone: EmptyTone::Running,
        line: format!("{} {verb}: {}", action.title(), step.label),
    })
}

/// The tab of `tab` when it has nothing to show: while its review runs and
/// has no result yet, or when the review is done and found nothing. None
/// when the tab has content, or its review has not started.
pub fn empty_tab(state: &PanelState, tab: ReviewTab) -> Option<EmptyTab> {
    let pr = state.pr.as_ref()?;
    let open_thread = EmptyAction::OpenThread(tab.action());
    match tab {
        ReviewTab::Findings => {
            let title = format!("Findings · PR #{}", pr.number);
            let Some(saved) = state.agent_saved.as_ref() else {
                return Some(EmptyTab {
                    title,
                    status: running_status(state, tab.action())?,
                    empty: EmptyView {
                        tone: EmptyTone::Running,
                        title: "No findings yet".to_string(),
                        text: "Findings show here when the verify pass ends.".to_string(),
                        actions: vec![open_thread],
                    },
                });
            };
            if !above_the_floor(&saved.findings).is_empty() {
                return None;
            }
            let below = saved
                .findings
                .iter()
                .chain(saved.below_floor.iter().flatten())
                .filter(|finding| {
                    finding
                        .severity
                        .as_deref()
                        .is_some_and(|severity| crate::findings::severity_rank(severity) > 0)
                })
                .count();
            let (text, actions) = match below {
                0 => ("No finding is below the floor either.".to_string(), Vec::new()),
                count => (
                    format!(
                        "{} {} below the floor. They are not in the draft.",
                        plural(count, "Medium or Low finding", "Medium and Low findings"),
                        if count == 1 { "is" } else { "are" }
                    ),
                    vec![EmptyAction::ShowBelowTheFloor],
                ),
            };
            Some(EmptyTab {
                title,
                status: TabStatus {
                    tone: EmptyTone::Done,
                    line: "Done: no High or Critical findings".to_string(),
                },
                empty: EmptyView {
                    tone: EmptyTone::Done,
                    title: "No High or Critical findings".to_string(),
                    text,
                    actions,
                },
            })
        }
        ReviewTab::AcceptanceTest => {
            let target = state
                .review_dir
                .as_deref()
                .and_then(Path::file_name)
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| format!("pr-{}", pr.number));
            let results = state
                .manual_results
                .as_ref()
                .map(|(_, results)| results)
                .filter(|results| !results.cases.is_empty());
            let Some(results) = results else {
                return Some(EmptyTab {
                    title: format!("Acceptance test · {target}"),
                    status: running_status(state, tab.action())?,
                    empty: EmptyView {
                        tone: EmptyTone::Running,
                        title: "No cases yet".to_string(),
                        text: "The cases show here when the charter is written, and each one fills in as it runs."
                            .to_string(),
                        actions: vec![open_thread],
                    },
                });
            };
            let (passed, _, _) = results.counts();
            let running = running_status(state, tab.action()).is_some();
            if running || passed != results.cases.len() {
                return None;
            }
            Some(EmptyTab {
                title: format!("Acceptance test · {}", results.target),
                status: TabStatus {
                    tone: EmptyTone::Done,
                    line: format!("Done: {passed} passed"),
                },
                empty: EmptyView {
                    tone: EmptyTone::Done,
                    title: format!("All {passed} cases passed"),
                    text: "Nothing goes to the acceptance test post. The evidence of each case stays in the list."
                        .to_string(),
                    actions: vec![EmptyAction::ShowTheCases],
                },
            })
        }
        ReviewTab::Guide => {
            if state.guide.is_some() {
                return None;
            }
            Some(EmptyTab {
                title: format!("Guide · PR #{}", pr.number),
                status: running_status(state, tab.action())?,
                empty: EmptyView {
                    tone: EmptyTone::Running,
                    title: "The guide is being written".to_string(),
                    text: "The visual and the chapters show here when the guide is ready.".to_string(),
                    actions: vec![open_thread, EmptyAction::OpenTheDiff],
                },
            })
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DraftSectionKind {
    Findings,
    AcceptanceCases,
    YourComments,
    /// Medium and Low findings. They are not in the draft.
    BelowTheFloor,
}

impl DraftSectionKind {
    pub fn title(self) -> &'static str {
        match self {
            DraftSectionKind::Findings => "Findings",
            DraftSectionKind::AcceptanceCases => "Acceptance cases",
            DraftSectionKind::YourComments => "Your comments",
            DraftSectionKind::BelowTheFloor => "Below the floor",
        }
    }

    pub fn collapsed_by_default(self) -> bool {
        self == DraftSectionKind::BelowTheFloor
    }
}

/// One item of the review draft in the dock.
#[derive(Clone, Debug, PartialEq)]
pub struct DraftRow {
    /// The item key of the draft store: `agent:<id>`, `manual:<case>` or `you:…`.
    pub key: String,
    pub title: String,
    /// The place of a finding or comment, or why a case fails.
    pub detail: String,
    /// The severity of a finding, or the result of a case.
    pub tag: Option<String>,
    pub ticked: bool,
    /// The item has your text.
    pub edited: bool,
    /// Below the floor items have no tick.
    pub tickable: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DraftSection {
    pub kind: DraftSectionKind,
    /// How many items are ticked, such as "1 of 3".
    pub meta: String,
    pub rows: Vec<DraftRow>,
}

/// The review draft as the dock lists it.
#[derive(Clone, Debug, PartialEq)]
pub struct DraftSections {
    /// The round that the dock shows.
    pub number: u32,
    /// "Your review · round 1".
    pub line: String,
    /// "6 of 8 in draft", or "6 of 8 posted" after the round went out.
    pub count: String,
    /// The round went out: the dock shows it and takes no changes.
    pub read_only: bool,
    pub sections: Vec<DraftSection>,
}

/// One field of the case tab: your text when you wrote one, else the test's.
#[derive(Clone, Debug, PartialEq)]
pub struct CaseFieldText {
    pub field: CaseField,
    pub text: String,
    /// The text is yours: the field has the blue mark.
    pub yours: bool,
}

/// A screenshot of the case tab.
#[derive(Clone, Debug, PartialEq)]
pub struct CaseShot {
    /// The evidence path in `results.json`, or the path of your screenshot.
    pub file: String,
    pub name: String,
    pub path: PathBuf,
    pub caption: String,
    pub caption_yours: bool,
    /// The screenshot goes into the post.
    pub ticked: bool,
    /// You added it: taken, pasted or dropped.
    pub yours: bool,
}

/// An acceptance test case in its own tab.
#[derive(Clone, Debug, PartialEq)]
pub struct CaseTab {
    /// `manual:<case>`.
    pub key: String,
    pub id: String,
    /// "AT5 · Deleted collection is broken…".
    pub tab_title: String,
    pub tag: Option<String>,
    pub ticked: bool,
    /// Where the case goes: "Goes in the acceptance test post" or "Not in the draft".
    pub post_line: &'static str,
    /// The case has your text.
    pub edited: bool,
    /// The round is sending or pending, so it takes no edits.
    pub read_only: bool,
    pub fields: Vec<CaseFieldText>,
    pub shots: Vec<CaseShot>,
    /// "Screenshots · 2 of 3 go".
    pub shots_meta: String,
    /// A case of yours: from "+ Add" or the New case menu.
    pub own: bool,
    /// A case of yours with no title: it waits outside the draft.
    pub waits_for_title: bool,
    /// "2 of 2 runs failed · High priority".
    pub meta: String,
    pub evidence: Vec<CaseEvidence>,
    pub failing_lines: Option<FailingLines>,
    pub precondition: String,
    pub covers: String,
}

/// An evidence file in the case tab, with its path on disk.
#[derive(Clone, Debug, PartialEq)]
pub struct CaseEvidence {
    pub name: String,
    pub note: String,
    pub absolute: PathBuf,
}

const TAB_TITLE_CHARS: usize = 30;

fn short_title(title: &str) -> String {
    if title.chars().count() <= TAB_TITLE_CHARS {
        return title.to_string();
    }
    let cut: String = title.chars().take(TAB_TITLE_CHARS + 1).collect();
    let cut = match cut.rfind(' ') {
        Some(space) => &cut[..space],
        None => cut.as_str(),
    };
    format!("{}…", cut.trim_end())
}

/// The case tab of acceptance test case `case_id`: the test's text, your
/// text over it, and the screenshots with their ticks and captions.
pub fn case_tab(state: &PanelState, case_id: &str) -> Option<CaseTab> {
    use crate::review_round::RoundState;

    let (results_path, results) = state.manual_results.as_ref()?;
    let case = results.cases.iter().find(|case| case.id == case_id)?;
    let results_dir = results_path.parent().unwrap_or(Path::new(""));
    let key = format!("manual:{case_id}");
    let last = state.rounds.last();
    let open_round = last.filter(|round| round.state != RoundState::Sent);
    let item = open_round.and_then(|round| round.items.iter().find(|item| item.key == key));
    let source = crate::review_send::case_text(case);
    let fields: Vec<CaseFieldText> = CaseField::ALL
        .into_iter()
        .map(|field| match item.and_then(|item| item.yours.field(field)) {
            Some(text) => CaseFieldText { field, text: text.to_string(), yours: true },
            None => CaseFieldText { field, text: source.field(field).to_string(), yours: false },
        })
        .collect();
    let caption = |path: &Path| match item {
        Some(item) => {
            let name = path.file_name().and_then(|name| name.to_str()).unwrap_or_default();
            (item.caption(path), item.yours.captions.contains_key(name))
        }
        None => (crate::review_round::default_caption(case_id, path), false),
    };
    let attached = case.attached();
    let mut shots: Vec<CaseShot> = case
        .images()
        .into_iter()
        .map(|file| {
            let path = results_dir.join(file);
            let (caption, caption_yours) = caption(&path);
            CaseShot {
                file: file.to_string(),
                name: path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default(),
                ticked: attached.iter().any(|attached| attached == file),
                path,
                caption,
                caption_yours,
                yours: false,
            }
        })
        .collect();
    for shot in item.into_iter().flat_map(|item| item.yours.shots.iter()) {
        let (caption, caption_yours) = caption(&shot.path);
        shots.push(CaseShot {
            file: shot.path.to_string_lossy().into_owned(),
            name: shot.path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default(),
            path: shot.path.clone(),
            caption,
            caption_yours,
            ticked: shot.ticked,
            yours: true,
        });
    }
    let title = fields
        .first()
        .map(|field| field.text.trim().to_string())
        .unwrap_or_default();
    let own = case.is_yours();
    let waits_for_title = own && title.is_empty();
    let ticked = case.include && !waits_for_title;
    let going = shots.iter().filter(|shot| shot.ticked).count();
    let detail = case_detail(case);
    let failing_lines = read_failing_lines(results_dir, &detail.evidence);
    Some(CaseTab {
        meta: detail.meta,
        evidence: detail
            .evidence
            .into_iter()
            .map(|file| CaseEvidence { absolute: results_dir.join(&file.path), name: file.name, note: file.note })
            .collect(),
        failing_lines,
        precondition: case.precondition.clone(),
        covers: detail.covers_line,
        tab_title: match title.as_str() {
            "" if own => format!("{case_id} · New case"),
            title => format!("{case_id} · {}", short_title(title)),
        },
        tag: match case.status.as_str() {
            _ if own => None,
            "fail" => Some("Fail".to_string()),
            "blocked" => Some("Blocked".to_string()),
            "pass" => Some("Pass".to_string()),
            _ => None,
        },
        ticked,
        post_line: if ticked { "Goes in the acceptance test post" } else { "Not in the draft" },
        own,
        waits_for_title,
        edited: item.is_some_and(|item| item.yours.has_text() || item.edited),
        read_only: last.is_some_and(|round| !round.is_open() && round.state != RoundState::Sent),
        shots_meta: format!("Screenshots · {going} of {} go", shots.len()),
        fields,
        shots,
        id: case_id.to_string(),
        key,
    })
}

/// The first sentence of `text` on one line, without Markdown code marks.
pub(crate) fn first_sentence(text: &str) -> String {
    let line = text
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty() && !line.starts_with('#'))
        .unwrap_or_default()
        .replace('`', "");
    let end = line
        .match_indices(". ")
        .map(|(ix, _)| ix)
        .next()
        .unwrap_or(line.len());
    line[..end].trim_end_matches('.').trim().to_string()
}

pub(crate) fn file_name(path: &str) -> String {
    Path::new(path)
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string())
}

fn place(path: Option<&str>, line: Option<u32>) -> String {
    let Some(path) = path else {
        return String::new();
    };
    let name = file_name(path);
    match line {
        Some(line) => format!("{name}:{line}"),
        None => name,
    }
}

/// "harness.mjs:161–164", or "Review body" for a finding with no lines.
fn finding_place(path: Option<&str>, lines: Option<(u32, u32)>) -> String {
    match (path, lines) {
        (Some(path), Some((first, last))) if last > first => {
            format!("{}:{first}–{last}", file_name(path))
        }
        (Some(path), Some((first, _))) => format!("{}:{first}", file_name(path)),
        _ => "Review body".to_string(),
    }
}

fn item_lines(item: &crate::review_round::Item) -> Option<(u32, u32)> {
    item.line
        .map(|first| (first, item.line_end.unwrap_or(first)))
}

fn annotation_lines(finding: &crate::findings::ExternalAnnotation) -> Option<(u32, u32)> {
    let first = finding.file_path.as_ref().and(finding.line_start)?;
    Some((
        first,
        finding
            .line_end
            .filter(|last| *last > first)
            .unwrap_or(first),
    ))
}

/// A finding as its tab edits it.
#[derive(Clone, Debug, PartialEq)]
pub struct FindingEdit {
    pub key: String,
    /// Its place in the Findings section of the dock, from 1.
    pub number: usize,
    pub severity: Option<String>,
    pub path: Option<String>,
    /// The lines it comments on, first and last. None: the review body.
    pub lines: Option<(u32, u32)>,
    /// Your title, or the first sentence of the agent's text.
    pub title: String,
    /// Your text, or the agent's text.
    pub body: String,
    pub agent_text: String,
    pub edited: bool,
    pub ticked: bool,
    /// A comment of yours from "+ Add", not a finding of the agent review.
    pub own: bool,
}

impl FindingEdit {
    /// The yellow band of a comment from "+ Add" with no title.
    pub fn waits_for_title(&self) -> bool {
        self.own && self.title.trim().is_empty()
    }

    /// The tab title: the title, or what the tab is before it has one.
    pub fn tab_title(&self) -> String {
        match self.title.trim() {
            "" if self.own => "New comment".to_string(),
            title => title.to_string(),
        }
    }

    pub fn placement(&self) -> String {
        match (self.path.as_deref(), self.lines) {
            (Some(_), Some(_)) => format!(
                "Goes inline on {}",
                finding_place(self.path.as_deref(), self.lines)
            ),
            _ => "Goes in the review body".to_string(),
        }
    }

    /// "152 words, yours has 96", or "152 words" before you edit.
    pub fn words_line(&self) -> String {
        let words = |text: &str| text.split_whitespace().count();
        let agent = words(&self.agent_text);
        if self.edited {
            format!("{agent} words, yours has {}", words(&self.body))
        } else {
            format!("{agent} words")
        }
    }

    /// The title that the agent's text gives.
    pub fn agent_title(&self) -> String {
        first_sentence(&self.agent_text)
    }
}

/// The finding `key` (`agent:<id>`) of the agent review, with your text and
/// lines from the open round of the draft.
pub fn finding_edit(state: &PanelState, key: &str) -> Option<FindingEdit> {
    use crate::review_round::RoundState;

    if crate::review_round::is_added_comment(key) {
        return comment_edit(state, key);
    }
    let id = key.strip_prefix("agent:")?;
    let draft = draft_sections(state);
    let number = draft
        .sections
        .iter()
        .find(|section| section.kind == DraftSectionKind::Findings)
        .and_then(|section| section.rows.iter().position(|row| row.key == key))
        .or_else(|| {
            draft
                .sections
                .iter()
                .find(|section| section.kind == DraftSectionKind::BelowTheFloor)
                .and_then(|section| section.rows.iter().position(|row| row.key == key))
        })
        .map_or(1, |index| index + 1);
    let open_round = state
        .rounds
        .last()
        .filter(|round| round.state != RoundState::Sent);
    let in_draft = open_round.and_then(|round| round.items.iter().find(|item| item.key == key));
    let source = state.agent_saved.as_ref().and_then(|saved| {
        saved
            .findings
            .iter()
            .chain(saved.below_floor.iter().flatten())
            .find(|finding| finding.id == id)
    });
    let source_item = source.map(crate::findings::draft_item);
    let item = in_draft.or(source_item.as_ref())?;
    let agent_text = match &item.original {
        Some(original) if item.edited => original.body.clone(),
        _ => item.body.clone(),
    };
    Some(FindingEdit {
        key: key.to_string(),
        number,
        severity: item.severity.clone(),
        path: item.path.clone(),
        lines: item_lines(item),
        title: item
            .title
            .clone()
            .unwrap_or_else(|| first_sentence(&agent_text)),
        body: item.body.clone(),
        agent_text,
        edited: item.edited,
        ticked: in_draft.is_some_and(|item| item.include),
        own: false,
    })
}

/// A comment of yours from "+ Add" as its tab edits it.
fn comment_edit(state: &PanelState, key: &str) -> Option<FindingEdit> {
    use crate::review_round::RoundState;

    let item = state
        .rounds
        .last()
        .filter(|round| round.state != RoundState::Sent)?
        .items
        .iter()
        .find(|item| item.key == key)?;
    Some(FindingEdit {
        key: key.to_string(),
        number: 0,
        severity: None,
        path: item.path.clone(),
        lines: item_lines(item),
        title: item.title.clone().unwrap_or_default(),
        body: item.body.clone(),
        agent_text: String::new(),
        edited: false,
        ticked: item.include,
        own: true,
    })
}

fn ticked_meta(rows: &[DraftRow]) -> String {
    match rows.iter().filter(|row| row.tickable).count() {
        0 => "0".to_string(),
        total => format!(
            "{} of {total}",
            rows.iter().filter(|row| row.ticked).count()
        ),
    }
}

/// The dock's list of the review draft: the findings above the floor, the
/// failed acceptance cases, your comments, and the findings below the floor.
/// A tick is an item that goes into the post.
pub fn draft_sections(state: &PanelState) -> DraftSections {
    use crate::review_round::{RoundState, Source};

    let posted = posted_round(state);
    let open_round = posted.or_else(|| {
        state
            .rounds
            .last()
            .filter(|round| round.state != RoundState::Sent)
    });
    let number = match (open_round, state.rounds.last()) {
        (Some(round), _) => round.number,
        (None, Some(sent)) => sent.number + 1,
        (None, None) => 1,
    };
    let item = |key: &str| open_round.and_then(|round| round.items.iter().find(|item| item.key == key));

    let saved = state.agent_saved.as_ref();
    let all_findings = saved
        .into_iter()
        .flat_map(|saved| saved.findings.iter().chain(saved.below_floor.iter().flatten()));
    let mut findings = Vec::new();
    let mut below = Vec::new();
    for finding in all_findings {
        let rank = finding
            .severity
            .as_deref()
            .map_or(0, crate::findings::severity_rank);
        let key = format!("agent:{}", finding.id);
        let in_draft = item(&key);
        let above = rank >= 4 || in_draft.is_some();
        if rank == 0 && in_draft.is_none() {
            continue;
        }
        let row = DraftRow {
            title: in_draft
                .and_then(|item| item.title.clone())
                .unwrap_or_else(|| first_sentence(&finding.text)),
            detail: match in_draft {
                Some(item) => finding_place(item.path.as_deref(), item_lines(item)),
                None => finding_place(finding.file_path.as_deref(), annotation_lines(finding)),
            },
            tag: finding.severity.clone(),
            ticked: in_draft.is_some_and(|item| item.include),
            edited: in_draft.is_some_and(|item| item.edited),
            tickable: above,
            key,
        };
        if above {
            findings.push(row);
        } else {
            below.push(row);
        }
    }
    // A finding of an earlier run that the draft still holds.
    for draft_item in open_round
        .into_iter()
        .flat_map(|round| round.items.iter())
        .filter(|item| item.source == Source::Agent)
    {
        if findings.iter().any(|row| row.key == draft_item.key) {
            continue;
        }
        findings.push(DraftRow {
            key: draft_item.key.clone(),
            title: draft_item
                .title
                .clone()
                .unwrap_or_else(|| first_sentence(&draft_item.body)),
            detail: finding_place(draft_item.path.as_deref(), item_lines(draft_item)),
            tag: draft_item.severity.clone(),
            ticked: draft_item.include,
            edited: draft_item.edited,
            tickable: true,
        });
    }

    let sent_cases = state
        .manual_results
        .as_ref()
        .map(|(_, results)| crate::review_send::sent_manual_cases(results, &state.rounds))
        .unwrap_or_default();
    let cases: Vec<DraftRow> = state
        .manual_results
        .iter()
        .flat_map(|(_, results)| results.cases.iter())
        .filter(|case| case.status == "fail" || case.include || case.is_yours())
        .filter(|case| {
            let in_posted = posted.is_some_and(|round| round.items.iter().any(|item| item.key == format!("manual:{}", case.id)));
            in_posted || (case.posted_at.is_empty() && !sent_cases.contains(&case.id))
        })
        .map(|case| {
            let key = format!("manual:{}", case.id);
            let in_draft = item(&key);
            let your = |field| in_draft.and_then(|item| item.yours.field(field));
            let why = your(CaseField::WhyItFails).unwrap_or(&case.error);
            let observed = your(CaseField::Observed).unwrap_or(&case.observed);
            let reason = if why.trim().is_empty() { observed } else { why };
            let untitled = case.is_yours() && case.title.trim().is_empty();
            DraftRow {
                title: match in_draft.and_then(|item| item.title.clone()) {
                    Some(title) if !untitled => title,
                    _ if untitled => format!("{} · New case", case.id),
                    _ => format!("{} · {}", case.id, case.title),
                },
                detail: if untitled {
                    "Not in the draft until it has a title".to_string()
                } else {
                    first_sentence(reason)
                },
                tag: match case.status.as_str() {
                    "fail" => Some("Fail".to_string()),
                    "blocked" => Some("Blocked".to_string()),
                    "pass" => Some("Pass".to_string()),
                    _ => None,
                },
                ticked: match posted {
                    Some(_) => in_draft.is_some_and(|item| item.include),
                    None => case.include && !untitled,
                },
                edited: in_draft.is_some_and(|item| item.edited),
                tickable: !untitled,
                key,
            }
        })
        .collect();

    let yours: Vec<DraftRow> = open_round
        .into_iter()
        .flat_map(|round| round.items.iter())
        .filter(|item| item.source == Source::You)
        .map(|item| {
            let added = crate::review_round::is_added_comment(&item.key);
            let untitled = item.waits_for_title();
            DraftRow {
                key: item.key.clone(),
                title: match &item.title {
                    _ if untitled => "New comment".to_string(),
                    Some(title) => title.clone(),
                    None => first_sentence(&item.body),
                },
                detail: if untitled {
                    "Not in the draft until it has a title".to_string()
                } else if added {
                    finding_place(item.path.as_deref(), item_lines(item))
                } else {
                    place(item.path.as_deref(), item.line)
                },
                tag: None,
                ticked: item.include && !untitled,
                edited: item.edited,
                tickable: !untitled,
            }
        })
        .collect();

    let in_draft = [&findings, &cases, &yours];
    // An item with no title waits outside the draft.
    let total: usize = in_draft
        .iter()
        .map(|rows| rows.iter().filter(|row| row.tickable).count())
        .sum();
    let ticked: usize = in_draft
        .iter()
        .map(|rows| rows.iter().filter(|row| row.ticked).count())
        .sum();
    let below_meta = match below.len() {
        0 => "0".to_string(),
        count => format!("{count} Medium and Low"),
    };
    let went_out = match posted {
        Some(round) if round.destination == Some(crate::review_round::Destination::Agent) => "sent",
        Some(_) => "posted",
        None => "in draft",
    };
    DraftSections {
        number,
        line: format!("Your review · round {number}"),
        count: format!("{ticked} of {total} {went_out}"),
        read_only: posted.is_some(),
        sections: vec![
            DraftSection {
                kind: DraftSectionKind::Findings,
                meta: ticked_meta(&findings),
                rows: findings,
            },
            DraftSection {
                kind: DraftSectionKind::AcceptanceCases,
                meta: ticked_meta(&cases),
                rows: cases,
            },
            DraftSection {
                kind: DraftSectionKind::YourComments,
                meta: ticked_meta(&yours),
                rows: yours,
            },
            DraftSection {
                kind: DraftSectionKind::BelowTheFloor,
                meta: below_meta,
                rows: below,
            },
        ],
    }
}

fn step_labels(action: ReviewAction, progress: Option<&ActionProgress>) -> Vec<String> {
    match progress.filter(|progress| !progress.steps.is_empty()) {
        Some(progress) => progress.steps.clone(),
        None => action
            .default_steps()
            .iter()
            .map(|step| step.to_string())
            .collect(),
    }
}

fn steps_with(labels: &[String], state_of: impl Fn(usize) -> StepState) -> Vec<ReviewStep> {
    labels
        .iter()
        .enumerate()
        .map(|(ix, label)| ReviewStep {
            label: label.clone().into(),
            state: state_of(ix),
        })
        .collect()
}

fn current_step(labels: &[String], progress: &ActionProgress) -> usize {
    progress
        .step
        .unwrap_or(0)
        .min(labels.len().saturating_sub(1))
}

/// A review that runs: the steps before the current one are done, and the
/// current one runs, or waits on you when the skill asks in its thread.
fn running_row(
    kind: ThreadKind,
    labels: &[String],
    progress: &ActionProgress,
    waits: bool,
) -> ReviewRow {
    let current = current_step(labels, progress);
    let current_label = labels.get(current).cloned().unwrap_or_default();
    let what = progress.summary.clone().or_else(|| progress.detail.clone());
    let (state, current_state, line) = if waits {
        let what = what.unwrap_or(current_label);
        (
            ThreadState::Waiting,
            StepState::Now,
            format!("Waits on you · {what}"),
        )
    } else {
        let line = what.unwrap_or_else(|| format!("Running: {current_label}"));
        (ThreadState::Running, StepState::Running, line)
    };
    ReviewRow {
        kind,
        state,
        line: line.into(),
        steps: steps_with(labels, |ix| match ix.cmp(&current) {
            std::cmp::Ordering::Less => StepState::Done,
            std::cmp::Ordering::Equal => current_state,
            std::cmp::Ordering::Greater => StepState::ToDo,
        }),
        next_action: None,
    }
}

/// The row of a review that you marked done is done.
pub fn with_mark(store: &crate::actions::ActionStore, action: ReviewAction, row: ReviewRow) -> ReviewRow {
    if store.is_marked_done(action) {
        row.marked_done()
    } else {
        row
    }
}

/// The control in a review tab that ends the review by hand.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DoneControl {
    /// The review is not done: you can mark it done.
    MarkDone,
    /// You marked the review done: you can open it again.
    Reopen,
}

/// The done control of the review `action`. None when the review has no
/// thread, or when it ended by itself.
pub fn done_control(state: &PanelState, action: ReviewAction) -> Option<DoneControl> {
    state.actions.thread(action)?;
    if state.actions.is_marked_done(action) {
        return Some(DoneControl::Reopen);
    }
    let done = state
        .review_rows
        .get(&action)
        .is_some_and(|row| row.state == ThreadState::Done);
    (!done).then_some(DoneControl::MarkDone)
}

/// The row of a review whose thread started and wrote no progress yet: its
/// first step runs.
pub fn started_row(action: ReviewAction) -> Option<ReviewRow> {
    let kind = match action {
        ReviewAction::AgentReview => ThreadKind::AgentReview,
        ReviewAction::ManualTest => ThreadKind::AcceptanceTest,
        ReviewAction::GuidedReview => ThreadKind::GuidedReview,
        ReviewAction::Fix => return None,
    };
    let labels = step_labels(action, None);
    Some(running_row(
        kind,
        &labels,
        &ActionProgress::default(),
        false,
    ))
}

/// The row of the agent review: done when it wrote its findings, else the
/// step that runs now. None when the review has not started.
pub fn agent_review_row(
    review_dir: Option<&Path>,
    progress: Option<&ActionProgress>,
    waits: bool,
) -> Option<ReviewRow> {
    let labels = step_labels(ReviewAction::AgentReview, progress);
    let findings = review_dir.and_then(|dir| {
        let json = std::fs::read_to_string(dir.join("findings-merged.json")).ok()?;
        crate::findings::saved_findings(&json)
            .map_err(|error| log::warn!("plannotator: cannot read findings-merged.json: {error:#}"))
            .ok()
    });
    // A review that runs again keeps its old findings until it reports done.
    let done = match progress {
        Some(progress) => progress.done,
        None => findings.is_some(),
    };
    if !done {
        let progress = progress?;
        let mut row = running_row(ThreadKind::AgentReview, &labels, progress, waits);
        // The older skill waits at its findings gate with the findings written.
        let at_findings = labels
            .get(current_step(&labels, progress))
            .is_some_and(|label| label == "Findings");
        row.next_action = findings.as_ref().filter(|_| at_findings).map(|findings| {
            let count = findings
                .iter()
                .filter_map(|finding| finding.severity.as_deref())
                .filter(|severity| crate::findings::severity_rank(severity) >= 4)
                .count();
            match count {
                1 => "Review 1 finding".to_string(),
                count => format!("Review {count} findings"),
            }
            .into()
        });
        return Some(row);
    }
    let line = match (
        &findings,
        progress.and_then(|progress| progress.summary.as_deref()),
    ) {
        (Some(findings), _) => crate::findings::result_line(
            findings
                .iter()
                .filter_map(|finding| finding.severity.as_deref()),
        ),
        (None, Some(summary)) => format!("Done: {summary}"),
        (None, None) => "Done".to_string(),
    };
    Some(ReviewRow {
        kind: ThreadKind::AgentReview,
        state: ThreadState::Done,
        line: line.into(),
        steps: steps_with(&labels, |_| StepState::Done),
        next_action: None,
    })
}

/// The row of the acceptance test: done when it wrote its results, with a
/// red Results step when a case failed. None when the test has not started.
pub fn acceptance_test_row(
    results: Option<&ManualTestResults>,
    progress: Option<&ActionProgress>,
    waits: bool,
) -> Option<ReviewRow> {
    let labels = step_labels(ReviewAction::ManualTest, progress);
    // A test that runs again keeps its old results until it reports done.
    let done = match progress {
        Some(progress) => progress.done,
        None => results.is_some(),
    };
    if !done {
        return Some(running_row(
            ThreadKind::AcceptanceTest,
            &labels,
            progress?,
            waits,
        ));
    }
    let (line, failed) = match (
        results,
        progress.and_then(|progress| progress.summary.as_deref()),
    ) {
        (Some(results), _) => {
            let (passed, failed, blocked) = results.counts();
            let mut line = format!("Done: {passed} passed, {failed} failed");
            if blocked > 0 {
                line.push_str(&format!(", {blocked} blocked"));
            }
            (line, failed > 0)
        }
        (None, Some(summary)) => (format!("Done: {summary}"), false),
        (None, None) => ("Done".to_string(), false),
    };
    let last = labels.len().saturating_sub(1);
    Some(ReviewRow {
        kind: ThreadKind::AcceptanceTest,
        state: ThreadState::Done,
        line: line.into(),
        steps: steps_with(&labels, |ix| {
            if failed && ix == last {
                StepState::Failed
            } else {
                StepState::Done
            }
        }),
        next_action: None,
    })
}

/// The row of the guided review: once the guide is written, one step for
/// each chapter, done when you read it. None when the review has not started.
pub fn guided_review_row(
    guide: Option<&LoadedGuide>,
    progress: Option<&ActionProgress>,
    waits: bool,
) -> Option<ReviewRow> {
    let labels = step_labels(ReviewAction::GuidedReview, progress);
    // The skill stays on its last step (Feedback) while you read the guide
    // it wrote, so only an earlier step means a new guide is being written.
    // A skill that never reports Feedback has still written the guide once
    // the guide is newer than its last progress.
    let guide_after_progress = |progress: &ActionProgress| {
        guide
            .and_then(LoadedGuide::written_at)
            .zip(progress.written_at)
            .is_some_and(|(guide, progress)| guide >= progress)
    };
    let writing = progress.filter(|progress| {
        !progress.done
            && (guide.is_none()
                || (progress.step.unwrap_or(0) + 1 < labels.len() && !guide_after_progress(progress)))
    });
    if let Some(progress) = writing {
        return Some(running_row(
            ThreadKind::GuidedReview,
            &labels,
            progress,
            waits,
        ));
    }
    let Some(guide) = guide else {
        let progress = progress?;
        let line = match &progress.summary {
            Some(summary) => format!("Done: {summary}"),
            None => "Done".to_string(),
        };
        return Some(ReviewRow {
            kind: ThreadKind::GuidedReview,
            state: ThreadState::Done,
            line: line.into(),
            steps: steps_with(&labels, |_| StepState::Done),
            next_action: None,
        });
    };
    // The guide is written, so it waits on you until you read every
    // chapter or mark it done.
    let chapters = &guide.envelope.guide.sections;
    let read = (0..chapters.len())
        .filter(|chapter| guide.is_reviewed(*chapter))
        .count();
    let all_read = read == chapters.len();
    let first_unread = (0..chapters.len()).find(|chapter| !guide.is_reviewed(*chapter));
    let progress_line = format!("{read} of {} chapters read", chapters.len());
    let (state, line, next_action) = if all_read {
        (ThreadState::Done, format!("Done: {progress_line}"), None)
    } else {
        (
            ThreadState::Waiting,
            format!("Waits on you · {progress_line}"),
            Some("Read the guide".into()),
        )
    };
    Some(ReviewRow {
        kind: ThreadKind::GuidedReview,
        state,
        line: line.into(),
        steps: chapters
            .iter()
            .enumerate()
            .map(|(ix, chapter)| ReviewStep {
                label: chapter_label(ix + 1, &chapter.title).into(),
                state: if guide.is_reviewed(ix) {
                    StepState::Done
                } else if Some(ix) == first_unread {
                    StepState::Now
                } else {
                    StepState::ToDo
                },
            })
            .collect(),
        next_action,
    })
}

/// The chapter number and the first word of its title that is not an
/// article, such as "1 Skill" for "The skill and its plugin link": the step
/// labels share one sidebar row.
fn chapter_label(number: usize, title: &str) -> String {
    let word = title
        .split_whitespace()
        .map(|word| word.trim_matches(|character: char| !character.is_alphanumeric()))
        .find(|word| {
            !word.is_empty() && !matches!(word.to_lowercase().as_str(), "the" | "a" | "an")
        });
    let Some(word) = word else {
        return number.to_string();
    };
    let mut characters = word.chars();
    let first: String = characters
        .next()
        .into_iter()
        .flat_map(char::to_uppercase)
        .collect();
    format!("{number} {first}{}", characters.as_str())
}

/// A row of the fixed n8n layer map. Zed8 owns the rows, their order and
/// their path rules; the guide does not define rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Layer {
    RepoTooling,
    EditorUi,
    Api,
    Services,
    Engine,
    Database,
}

impl Layer {
    /// The rows from top to bottom.
    pub const ALL: [Layer; 6] = [
        Layer::RepoTooling,
        Layer::EditorUi,
        Layer::Api,
        Layer::Services,
        Layer::Engine,
        Layer::Database,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Layer::RepoTooling => "Repo tooling",
            Layer::EditorUi => "Editor UI",
            Layer::Api => "API and controllers",
            Layer::Services => "Services",
            Layer::Engine => "Workflow engine and nodes",
            Layer::Database => "Database",
        }
    }

    /// The paths that the row header shows.
    pub fn paths(self) -> &'static str {
        match self {
            Layer::RepoTooling => ".agents/ .claude/ scripts/ outside packages/",
            Layer::EditorUi => "packages/frontend/editor-ui · @n8n/design-system",
            Layer::Api => "packages/cli controllers · modules/*/*.controller.ts",
            Layer::Services => "packages/cli services · modules/*/*.service.ts",
            Layer::Engine => "packages/core · workflow · nodes-base · @n8n/task-runner",
            Layer::Database => "@n8n/db: entities, repositories, migrations",
        }
    }

    fn parse(layer: &str) -> Option<Self> {
        match layer {
            "repo-tooling" => Some(Layer::RepoTooling),
            "editor-ui" => Some(Layer::EditorUi),
            "api" => Some(Layer::Api),
            "services" => Some(Layer::Services),
            "engine" => Some(Layer::Engine),
            "database" => Some(Layer::Database),
            _ => None,
        }
    }

    /// The row of a file of the n8n repo. The rules apply in this order and
    /// the first match wins, as in `sdlc:guided-review`: repo tooling,
    /// database, API, editor UI, engine, then services.
    pub fn of_path(path: &str) -> Self {
        let path = path.trim_start_matches("./");
        let Some(in_packages) = path.strip_prefix("packages/") else {
            return Layer::RepoTooling;
        };
        let folders: Vec<&str> = path.split('/').collect();
        let file = folders.last().copied().unwrap_or_default();
        let has_folder = |name: &str| {
            folders
                .split_last()
                .is_some_and(|(_, folders)| folders.contains(&name))
        };
        if in_packages.starts_with("@n8n/db/")
            || in_packages.starts_with("cli/src/databases/")
            || has_folder("migrations")
        {
            return Layer::Database;
        }
        if file.ends_with(".controller.ts")
            || has_folder("controllers")
            || has_folder("public-api")
            || in_packages.starts_with("@n8n/api-types/")
            || file.ends_with(".dto.ts")
            || has_folder("dto")
            || path.contains("/modules/mcp/tools/")
        {
            return Layer::Api;
        }
        if in_packages.starts_with("frontend/") {
            return Layer::EditorUi;
        }
        if ["core/", "workflow/", "nodes-base/", "@n8n/nodes-langchain/", "@n8n/task-runner/"]
            .iter()
            .any(|prefix| in_packages.starts_with(prefix))
        {
            return Layer::Engine;
        }
        Layer::Services
    }
}

/// What the PR does to an area of the map.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum PartKind {
    /// The PR adds it.
    New,
    /// The PR changes it.
    Changed,
    /// The PR removes it: the box stays, struck through.
    Removed,
    /// Not changed, but its behavior can change.
    Affected,
    /// Called, not changed.
    Used,
}

impl PartKind {
    fn parse(kind: &str) -> Self {
        match kind {
            "new" | "later" => Self::New,
            "changed" => Self::Changed,
            "removed" => Self::Removed,
            "affected" => Self::Affected,
            _ => Self::Used,
        }
    }

    /// The tag on the box.
    pub fn tag(self) -> &'static str {
        match self {
            Self::New => "New",
            Self::Changed => "Changed",
            Self::Removed => "Removed",
            Self::Affected => "Affected",
            Self::Used => "Used",
        }
    }
}

/// One area of the map, with what the other reviews found on it.
#[derive(Clone, Debug, PartialEq)]
pub struct GuidePart {
    pub id: String,
    pub label: String,
    pub detail: Option<String>,
    pub kind: PartKind,
    pub layer: Layer,
    /// The short path that the box shows.
    pub path: String,
    /// The chapter that explains the part, from 1.
    pub chapter: Option<usize>,
    /// The lines that the PR adds to the files of the part.
    pub added: Option<u32>,
    /// "3 High findings" and "4 failed cases": the problems on the part's files.
    pub problems: Vec<String>,
}

/// How a link is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum LinkKind {
    /// Solid: the change flows into the other area.
    Flow,
    /// Dashed yellow: it can change the behavior of the other area.
    Affects,
    /// Dashed orange: a call to a route that is not a public contract.
    InternalRoute,
}

/// A link of the map, by the index of its parts.
#[derive(Clone, Debug, PartialEq)]
pub struct GuideLink {
    pub from: usize,
    pub to: usize,
    pub label: Option<String>,
    pub kind: LinkKind,
    /// Routes that are not a public contract.
    pub internal_routes: Vec<String>,
}

/// A row of the map. A row with no part folds to one line.
#[derive(Clone, Debug, PartialEq)]
pub struct LayerRow {
    pub layer: Layer,
    /// The parts in the order of the guide.
    pub parts: Vec<usize>,
}

/// A line of the legend under the map.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum LegendEntry {
    Mark(PartKind),
    Link(LinkKind),
}

impl LegendEntry {
    pub fn text(self) -> &'static str {
        match self {
            LegendEntry::Mark(PartKind::New) => "New in this PR",
            LegendEntry::Mark(PartKind::Changed) => "Changed",
            LegendEntry::Mark(PartKind::Removed) => "Removed",
            LegendEntry::Mark(PartKind::Affected) => "Affected: not changed, behavior can change",
            LegendEntry::Mark(PartKind::Used) => "Used: called, not changed",
            LegendEntry::Link(LinkKind::Flow) => "Change flows into",
            LegendEntry::Link(LinkKind::Affects) => "Can change the behavior of",
            LegendEntry::Link(LinkKind::InternalRoute) => "Calls a route that is not a public contract",
        }
    }
}

/// The change map of the whole PR: its areas on the fixed layer rows and
/// the links between them.
#[derive(Clone, Debug, PartialEq)]
pub struct GuideVisual {
    /// The one sentence above the map.
    pub summary: Option<String>,
    pub parts: Vec<GuidePart>,
    pub links: Vec<GuideLink>,
    /// The six rows from top to bottom.
    pub rows: Vec<LayerRow>,
    /// The marks and links that the map uses, in the legend's order.
    pub legend: Vec<LegendEntry>,
}

impl GuideVisual {
    /// The parts that chapter `chapter` (from 1) explains.
    pub fn parts_of_chapter(&self, chapter: usize) -> Vec<usize> {
        (0..self.parts.len())
            .filter(|ix| self.parts[*ix].chapter == Some(chapter))
            .collect()
    }

    /// Whether the link joins a part of `chapter`: it turns blue with it.
    pub fn link_is_pointed(&self, link: &GuideLink, chapter: Option<usize>) -> bool {
        let Some(chapter) = chapter else {
            return false;
        };
        [link.from, link.to]
            .iter()
            .any(|ix| self.parts.get(*ix).is_some_and(|part| part.chapter == Some(chapter)))
    }

    /// No area of the product rows is new, changed or removed.
    pub fn product_unchanged(&self) -> bool {
        !self.parts.iter().any(|part| {
            part.layer != Layer::RepoTooling
                && matches!(part.kind, PartKind::New | PartKind::Changed | PartKind::Removed)
        })
    }
}

/// One of the three short facts under the visual.
#[derive(Clone, Debug, PartialEq)]
pub struct GuideFact {
    pub label: &'static str,
    /// Markdown with inline code only.
    pub text: String,
    /// "Look closely" when it names a risk.
    pub warns: bool,
}

/// A chapter of the reading path.
#[derive(Clone, Debug, PartialEq)]
pub struct GuideChapterRow {
    /// From 1.
    pub number: usize,
    pub title: String,
    pub summary: String,
    /// "SKILL.md +93 · context-mcp-qa +1".
    pub files: String,
    pub problems: Vec<String>,
    pub read: bool,
    pub start_here: bool,
}

/// The Guide tab: the visual of the PR, three facts and the chapters.
#[derive(Clone, Debug, PartialEq)]
pub struct GuideOverview {
    pub title: String,
    /// "4 files · +697".
    pub meta: String,
    /// "Ready: 3 chapters".
    pub status: String,
    /// "0 of 3 read".
    pub read: String,
    /// "0 notes": your comments on the files of the guide.
    pub notes: String,
    /// None for a guide written before the skill wrote its diagram as data.
    pub visual: Option<GuideVisual>,
    pub facts: Vec<GuideFact>,
    pub chapters: Vec<GuideChapterRow>,
    /// The chapter (from 0) that the main button opens, and its label.
    pub next: (usize, String),
    pub done_control: Option<DoneControl>,
}

/// "A", "A and B", "A, B and C".
fn and_list(items: &[&str]) -> String {
    match items {
        [] => String::new(),
        [only] => only.to_string(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

pub(crate) fn plural(count: usize, one: &str, many: &str) -> String {
    format!("{count} {}", if count == 1 { one } else { many })
}

/// The PR title without the guide's "PR #1: " and a "chore(core): " prefix.
fn plain_title(title: &str) -> String {
    let title = match title.strip_prefix("PR #") {
        Some(rest) => rest.split_once(": ").map_or(title, |(_, rest)| rest),
        None => title,
    };
    match title.split_once(": ") {
        Some((prefix, rest))
            if !prefix.contains(' ')
                && prefix
                    .chars()
                    .all(|character| character.is_ascii_alphanumeric() || "()!-_".contains(character)) =>
        {
            rest.to_string()
        }
        _ => title.to_string(),
    }
}

/// Splits Markdown prose into sentences. A period inside inline code does
/// not end a sentence.
fn sentences(text: &str) -> Vec<String> {
    let mut sentences = Vec::new();
    let mut current = String::new();
    let mut in_code = false;
    let mut characters = text.chars().peekable();
    while let Some(character) = characters.next() {
        current.push(character);
        if character == '`' {
            in_code = !in_code;
        }
        let at_end = characters.peek().is_none_or(|next| next.is_whitespace());
        if !in_code && matches!(character, '.' | '!' | '?') && at_end {
            sentences.push(current.trim().to_string());
            current.clear();
        }
    }
    if !current.trim().is_empty() {
        sentences.push(current.trim().to_string());
    }
    sentences
}

/// The first paragraph of a chapter overview as one line of plain text.
fn overview_summary(overview: &str) -> String {
    let paragraph = overview
        .split("\n\n")
        .map(str::trim)
        .find(|paragraph| !paragraph.is_empty() && !paragraph.starts_with("```") && !paragraph.starts_with('#'))
        .unwrap_or_default();
    paragraph
        .replace("**", "")
        .replace('`', "")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// The findings above the floor and the failed acceptance cases on `files`.
fn problems_on(state: &PanelState, files: &[String]) -> Vec<String> {
    let mut problems = Vec::new();
    if let Some(saved) = &state.agent_saved {
        let on_files: Vec<_> = above_the_floor(&saved.findings)
            .into_iter()
            .filter(|finding| finding.file_path.as_ref().is_some_and(|path| files.contains(path)))
            .collect();
        for severity in ["Critical", "High"] {
            let count = on_files
                .iter()
                .filter(|finding| finding.severity.as_deref() == Some(severity))
                .count();
            if count > 0 {
                problems.push(plural(count, &format!("{severity} finding"), &format!("{severity} findings")));
            }
        }
    }
    let failed: std::collections::BTreeSet<&str> = state
        .manual_results
        .iter()
        .flat_map(|(_, results)| results.cases.iter())
        .filter(|case| case.status == "fail")
        .map(|case| case.id.as_str())
        .collect();
    let cases: std::collections::BTreeSet<&str> = files
        .iter()
        .filter_map(|file| state.acceptance_findings.get(file))
        .flatten()
        .map(String::as_str)
        .filter(|case| failed.contains(case))
        .collect();
    if !cases.is_empty() {
        problems.push(plural(cases.len(), "failed case", "failed cases"));
    }
    problems
}

/// The folder of a file, from the repo root without `packages/`, ending with "/".
fn short_folder(file: &str) -> String {
    let file = file.strip_prefix("packages/").unwrap_or(file);
    match file.rsplit_once('/') {
        Some((folder, _)) => format!("{folder}/"),
        None => String::new(),
    }
}

pub(crate) fn guide_visual(state: &PanelState, diagram: &crate::guide::Diagram) -> GuideVisual {
    let parts: Vec<GuidePart> = diagram
        .parts
        .iter()
        .map(|part| GuidePart {
            id: part.id.clone(),
            label: part.label.clone(),
            detail: part.detail.clone(),
            kind: PartKind::parse(&part.kind),
            layer: part
                .layer
                .as_deref()
                .and_then(Layer::parse)
                .or_else(|| part.files.first().map(|file| Layer::of_path(file)))
                .unwrap_or(Layer::Services),
            path: part
                .path
                .clone()
                .or_else(|| part.files.first().map(|file| short_folder(file)))
                .unwrap_or_default(),
            chapter: part.chapter,
            added: (!part.files.is_empty()).then(|| {
                part.files
                    .iter()
                    .filter_map(|file| state.file_stats.get(file))
                    .map(|stat| stat.added)
                    .sum()
            }),
            problems: problems_on(state, &part.files),
        })
        .collect();
    let index = |id: &str| parts.iter().position(|part| part.id == id);
    let links: Vec<GuideLink> = diagram
        .links
        .iter()
        .filter_map(|link| {
            Some(GuideLink {
                from: index(&link.from)?,
                to: index(&link.to)?,
                label: link.label.clone(),
                kind: if !link.internal_routes.is_empty() {
                    LinkKind::InternalRoute
                } else if link.kind.as_deref() == Some("affects") {
                    LinkKind::Affects
                } else {
                    LinkKind::Flow
                },
                internal_routes: link.internal_routes.clone(),
            })
        })
        .collect();
    let rows = Layer::ALL
        .iter()
        .map(|layer| LayerRow {
            layer: *layer,
            parts: (0..parts.len()).filter(|ix| parts[*ix].layer == *layer).collect(),
        })
        .collect();
    let mut legend: Vec<LegendEntry> = parts
        .iter()
        .map(|part| LegendEntry::Mark(part.kind))
        .chain(links.iter().map(|link| LegendEntry::Link(link.kind)))
        .collect();
    legend.sort();
    legend.dedup();
    GuideVisual {
        summary: diagram.summary.clone().filter(|summary| !summary.trim().is_empty()),
        parts,
        links,
        rows,
        legend,
    }
}

/// "What it adds", "Look closely" and "Not changed", from the intent of the
/// guide and its diagram.
fn guide_facts(intent: &str, visual: Option<&GuideVisual>) -> Vec<GuideFact> {
    let mut adds = Vec::new();
    let mut not_changed = Vec::new();
    let mut blast_radius = None;
    for sentence in sentences(intent) {
        let lower = sentence.to_lowercase();
        if lower.starts_with("blast radius:") {
            blast_radius = Some(sentence);
        } else if blast_radius.is_some() {
            // The reasons that follow the level.
            if let Some(text) = blast_radius.as_mut() {
                text.push(' ');
                text.push_str(&sentence);
            }
        } else if lower.starts_with("no ")
            || lower.starts_with("nothing ")
            || lower.contains(" not change")
            || lower.contains("unchanged")
        {
            not_changed.push(sentence);
        } else {
            adds.push(sentence);
        }
    }
    let mut look_closely: Vec<String> = Vec::new();
    if let Some(visual) = visual {
        // One sentence for each part that calls internal routes, over all its links.
        let mut callers: Vec<usize> = Vec::new();
        for link in visual.links.iter().filter(|link| !link.internal_routes.is_empty()) {
            if !callers.contains(&link.from) {
                callers.push(link.from);
            }
        }
        for caller in callers {
            let Some(from) = visual.parts.get(caller) else {
                continue;
            };
            let calls: Vec<&GuideLink> = visual
                .links
                .iter()
                .filter(|link| link.from == caller && !link.internal_routes.is_empty())
                .collect();
            let route_count: usize = calls.iter().map(|link| link.internal_routes.len()).sum();
            let targets: Vec<&str> = calls
                .iter()
                .filter_map(|link| visual.parts.get(link.to))
                .map(|part| part.label.as_str())
                .collect();
            look_closely.push(format!(
                "{} calls {} of {} that {} not a public contract.",
                from.label,
                plural(route_count, "internal route", "internal routes"),
                and_list(&targets),
                if route_count == 1 { "is" } else { "are" },
            ));
        }
        if not_changed.is_empty() {
            let existing: Vec<&str> = visual
                .parts
                .iter()
                .filter(|part| part.kind == PartKind::Used)
                .map(|part| part.label.as_str())
                .collect();
            if !existing.is_empty() {
                not_changed.push(format!("{}.", existing.join(", ")));
            }
        }
    }
    look_closely.extend(blast_radius);
    let warns = !look_closely.is_empty();
    let or_nothing = |texts: Vec<String>, nothing: &str| {
        if texts.is_empty() {
            nothing.to_string()
        } else {
            texts.join(" ")
        }
    };
    vec![
        GuideFact { label: "What it adds", text: or_nothing(adds, "The guide does not say."), warns: false },
        GuideFact { label: "Look closely", text: or_nothing(look_closely, "The guide names no risk."), warns },
        GuideFact { label: "Not changed", text: or_nothing(not_changed, "The guide does not say."), warns: false },
    ]
}

/// The Guide tab of the worktree's guide. None when there is no guide.
pub fn guide_overview(state: &PanelState) -> Option<GuideOverview> {
    let loaded = state.guide.as_ref()?;
    let guide = &loaded.envelope.guide;
    let visual = guide.diagram.as_ref().map(|diagram| guide_visual(state, diagram));
    let files: Vec<&String> = guide
        .sections
        .iter()
        .flat_map(|section| section.diffs.iter().map(|diff| &diff.file))
        .collect();
    let added: u32 = files
        .iter()
        .filter_map(|file| state.file_stats.get(*file))
        .map(|stat| stat.added)
        .sum();
    let count = guide.sections.len();
    let read = (0..count).filter(|chapter| loaded.is_reviewed(*chapter)).count();
    let notes = state
        .rounds
        .last()
        .map(|round| {
            round
                .items
                .iter()
                .filter(|item| item.source == crate::review_round::Source::You)
                .filter(|item| item.path.as_ref().is_some_and(|path| files.contains(&path)))
                .count()
        })
        .unwrap_or(0);
    let chapters = guide
        .sections
        .iter()
        .enumerate()
        .map(|(ix, section)| {
            let section_files: Vec<String> = section.diffs.iter().map(|diff| diff.file.clone()).collect();
            GuideChapterRow {
                number: ix + 1,
                title: section.title.clone(),
                summary: overview_summary(&section.overview),
                files: section_files
                    .iter()
                    .map(|file| match state.file_stats.get(file) {
                        Some(stat) => format!("{} +{}", file_name(file), stat.added),
                        None => file_name(file),
                    })
                    .collect::<Vec<_>>()
                    .join(" · "),
                problems: problems_on(state, &section_files),
                read: loaded.is_reviewed(ix),
                start_here: ix == 0,
            }
        })
        .collect();
    let next = match (0..count).find(|chapter| !loaded.is_reviewed(*chapter)) {
        Some(0) => (0, "Start with chapter 1".to_string()),
        Some(chapter) => (chapter, format!("Continue with chapter {}", chapter + 1)),
        None => (0, "Read chapter 1 again".to_string()),
    };
    let title = state
        .pr
        .as_ref()
        .map(|pr| pr.title.as_str())
        .unwrap_or(guide.title.as_str());
    Some(GuideOverview {
        title: plain_title(title),
        meta: format!("{} · +{added}", plural(files.len(), "file", "files")),
        status: format!(
            "{}: {}",
            if read == count { "Done" } else { "Ready" },
            plural(count, "chapter", "chapters")
        ),
        read: format!("{read} of {count} read"),
        notes: plural(notes, "note", "notes"),
        facts: guide_facts(&guide.intent, visual.as_ref()),
        visual,
        chapters,
        next,
        done_control: done_control(state, ReviewAction::GuidedReview),
    })
}

/// The color of a case result.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaseTone {
    Pass,
    Fail,
    Blocked,
    Note,
    Pending,
}

impl CaseTone {
    pub fn of(status: &str) -> Self {
        match status {
            "pass" => Self::Pass,
            "fail" => Self::Fail,
            "blocked" => Self::Blocked,
            "note" => Self::Note,
            _ => Self::Pending,
        }
    }
}

/// One case in the list of the Acceptance test tab.
#[derive(Clone, Debug, PartialEq)]
pub struct CaseRow {
    /// The index of the case in `results.json`.
    pub index: usize,
    pub id: String,
    pub title: String,
    pub ticked: bool,
    /// "2 of 2" (failed runs of all runs), "Fail", "Pass" or "Blocked".
    pub run: String,
    pub tone: CaseTone,
    /// The number of screenshots.
    pub shots: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CaseGroup {
    /// "Your cases", "Failed", "Blocked" or "Passed".
    pub title: &'static str,
    pub meta: String,
    pub cases: Vec<CaseRow>,
}

/// The status bar, the run line and the case list of the Acceptance test tab.
#[derive(Clone, Debug, PartialEq)]
pub struct AcceptanceOverview {
    /// "Done: 7 passed, 5 failed".
    pub result: String,
    pub done: bool,
    /// "1 blocked", only when a case is blocked.
    pub blocked: Option<String>,
    /// "5 of 12 in draft".
    pub draft: String,
    /// The instance, the commit and the times.
    pub run_line: String,
    pub groups: Vec<CaseGroup>,
    /// The text under the list when the run put failed cases in the draft.
    pub hint: Option<String>,
}

/// In the review draft: ticked and not posted yet.
fn case_in_draft(case: &crate::manual_test_view::TestCase) -> bool {
    case.include && case.posted_at.is_empty()
}

pub fn acceptance_overview(results: &ManualTestResults, offset: &chrono::FixedOffset) -> AcceptanceOverview {
    let (passed, failed, blocked) = results.counts();
    let done = !results.ended_at.is_empty();
    let mut counts = Vec::new();
    if passed > 0 || failed == 0 {
        counts.push(format!("{passed} passed"));
    }
    if failed > 0 {
        counts.push(format!("{failed} failed"));
    }
    let result = format!("{}: {}", if done { "Done" } else { "Running" }, counts.join(", "));
    let in_draft = results.cases.iter().filter(|case| case_in_draft(case)).count();

    let mut run_line = Vec::new();
    let instance = results.instance.trim();
    let is_url = instance.split_whitespace().next().is_some_and(|word| word.contains("://"));
    let mut characters = instance.chars();
    if let Some(first) = characters.next() {
        // A sentence starts with a capital letter, a URL stays as it is.
        let first: String = if is_url { first.to_string() } else { first.to_uppercase().collect() };
        run_line.push(first + characters.as_str());
    }
    if !results.sha.is_empty() {
        run_line.push(results.sha.chars().take(7).collect());
    }
    let time = |time: &str| {
        chrono::DateTime::parse_from_rfc3339(time)
            .ok()
            .map(|time| time.with_timezone(offset).format("%-I:%M %p").to_string())
    };
    match (time(&results.started_at), time(&results.ended_at)) {
        (Some(start), Some(end)) => run_line.push(format!("{start} to {end}")),
        (Some(start), None) => run_line.push(format!("since {start}")),
        (None, Some(end)) => run_line.push(format!("ended {end}")),
        (None, None) => {}
    }

    let row = |(index, case): (usize, &crate::manual_test_view::TestCase)| {
        let tone = CaseTone::of(&case.status);
        let failed_runs = case.runs.iter().filter(|run| *run == "fail").count();
        let run = match tone {
            CaseTone::Fail if !case.runs.is_empty() => format!("{failed_runs} of {}", case.runs.len()),
            CaseTone::Fail => "Fail".to_string(),
            CaseTone::Pass => "Pass".to_string(),
            CaseTone::Blocked => "Blocked".to_string(),
            CaseTone::Note => "Note".to_string(),
            CaseTone::Pending => "Pending".to_string(),
        };
        CaseRow {
            index,
            id: case.id.clone(),
            title: case.title.clone(),
            ticked: case_in_draft(case),
            run,
            tone,
            shots: case.images().len(),
        }
    };
    let group = |title: &'static str, keep: &dyn Fn(&crate::manual_test_view::TestCase) -> bool| {
        let cases: Vec<CaseRow> = results
            .cases
            .iter()
            .enumerate()
            .filter(|(_, case)| keep(case))
            .map(row)
            .collect();
        let ticked = cases.iter().filter(|case| case.ticked).count();
        let meta = match title {
            "Passed" | "Blocked" => cases.len().to_string(),
            _ => format!("{ticked} in draft"),
        };
        CaseGroup { title, meta, cases }
    };
    let groups: Vec<CaseGroup> = [
        group("Your cases", &|case| case.is_yours()),
        group("Failed", &|case| !case.is_yours() && !matches!(case.status.as_str(), "pass" | "blocked")),
        group("Blocked", &|case| !case.is_yours() && case.status == "blocked"),
        group("Passed", &|case| !case.is_yours() && case.status == "pass"),
    ]
    .into_iter()
    .filter(|group| !group.cases.is_empty())
    .collect();
    let hint = (failed > 0).then(|| {
        format!(
            "A tick puts the case in the review draft. The run asks for the {failed} failed case{}, and you can untick any of them.",
            if failed == 1 { "" } else { "s" }
        )
    });
    AcceptanceOverview {
        result,
        done,
        blocked: (blocked > 0).then(|| format!("{blocked} blocked")),
        draft: format!("{in_draft} of {} in draft", results.cases.len()),
        run_line: run_line.join(" · "),
        groups,
        hint,
    }
}

/// A text evidence file of a case, such as a transcript.
#[derive(Clone, Debug, PartialEq)]
pub struct EvidenceFile {
    /// Relative to the `acceptance-test` folder.
    pub path: String,
    pub name: String,
    /// "run 1 · FAIL", "run 2 · FAIL" or "isolation", from the file name.
    pub note: String,
}

fn evidence_note(case: &crate::manual_test_view::TestCase, path: &str) -> String {
    let stem = Path::new(path).file_stem().and_then(|stem| stem.to_str()).unwrap_or(path);
    let rest = stem
        .strip_prefix(case.id.as_str())
        .map(|rest| rest.trim_start_matches('-'))
        .unwrap_or(stem);
    let run = match rest {
        "" => Some(1),
        _ => rest.strip_prefix("run").and_then(|number| number.parse::<usize>().ok()),
    };
    match run {
        Some(run) => match case.runs.get(run.wrapping_sub(1)) {
            Some(result) => format!("run {run} · {}", result.to_uppercase()),
            None => format!("run {run}"),
        },
        None if rest.starts_with("isolate") => "isolation".to_string(),
        None => rest.replace('-', " "),
    }
}

/// The lines of a transcript that show why it failed: each FAIL line, the
/// first TOTAL line and the first exit code. Empty when nothing failed.
pub fn failing_lines(text: &str) -> Vec<String> {
    let fails: Vec<&str> = text.lines().filter(|line| line.starts_with("FAIL")).collect();
    if fails.is_empty() {
        return Vec::new();
    }
    let first = |prefix: &str| text.lines().find(|line| line.starts_with(prefix));
    fails
        .into_iter()
        .chain(first("TOTAL"))
        .chain(first("exit:"))
        .map(|line| line.trim_end().to_string())
        .collect()
}

/// The failing lines of the first evidence file of a case.
#[derive(Clone, Debug, PartialEq)]
pub struct FailingLines {
    pub file: String,
    pub lines: Vec<String>,
}

pub fn read_failing_lines(results_dir: &Path, evidence: &[EvidenceFile]) -> Option<FailingLines> {
    let first = evidence.first()?;
    let text = std::fs::read_to_string(results_dir.join(&first.path)).ok()?;
    let lines = failing_lines(&text);
    (!lines.is_empty()).then(|| FailingLines { file: first.name.clone(), lines })
}

#[derive(Clone, Debug, PartialEq)]
pub struct Screenshot {
    /// Relative to the `acceptance-test` folder.
    pub path: String,
    /// From the file name: `AT2-2-banner-stop-syncing.jpg` is "Banner stop syncing".
    pub caption: String,
    /// The 1-based step that links to it.
    pub step: Option<usize>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CaseStep {
    pub text: String,
    /// "Shot 1", "Shots 3, 4" or a file name.
    pub evidence: Option<String>,
}

/// The open case of the Acceptance test tab.
#[derive(Clone, Debug, PartialEq)]
pub struct CaseDetail {
    /// "2 of 2 runs failed · High priority".
    pub meta: String,
    /// Why the case fails, for the band above its details.
    pub reason: Option<String>,
    /// The text evidence files: the screenshots are apart.
    pub evidence: Vec<EvidenceFile>,
    /// "3 transcripts".
    pub evidence_summary: String,
    pub screenshots: Vec<Screenshot>,
    pub steps: Vec<CaseStep>,
    /// The steps after the first five, which show on request.
    pub more_steps: usize,
    pub covers_line: String,
}

pub const FIRST_STEPS: usize = 5;

impl CaseDetail {
    pub fn more_steps_label(&self) -> String {
        match self.more_steps {
            1 => "Show 1 more step".to_string(),
            count => format!("Show {count} more steps"),
        }
    }
}

pub fn evidence_files(case: &crate::manual_test_view::TestCase) -> Vec<EvidenceFile> {
    case.evidence
        .iter()
        .filter(|path| !crate::manual_test_view::is_image(Path::new(path)))
        .map(|path| EvidenceFile {
            path: path.clone(),
            name: file_name(path),
            note: evidence_note(case, path),
        })
        .collect()
}

fn evidence_summary(evidence: &[EvidenceFile]) -> String {
    let transcripts = evidence
        .iter()
        .all(|file| Path::new(&file.path).extension().is_some_and(|ext| ext == "txt"));
    let noun = if transcripts { "transcript" } else { "file" };
    match evidence.len() {
        1 => format!("1 {noun}"),
        count => format!("{count} {noun}s"),
    }
}

fn caption(id: &str, path: &str) -> String {
    let stem = Path::new(path)
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or(path);
    let rest = stem.strip_prefix(id).and_then(|rest| rest.strip_prefix('-')).unwrap_or(stem);
    let rest = rest.trim_start_matches(|character: char| character.is_ascii_digit());
    let rest = rest.trim_start_matches('-').replace('-', " ");
    let mut characters = rest.chars();
    match characters.next() {
        Some(first) => first.to_uppercase().chain(characters).collect(),
        None => file_name(path),
    }
}

pub fn case_detail(case: &crate::manual_test_view::TestCase) -> CaseDetail {
    let mut meta = Vec::new();
    let failed_runs = case.runs.iter().filter(|run| *run == "fail").count();
    if failed_runs > 0 {
        meta.push(format!("{failed_runs} of {} runs failed", case.runs.len()));
    }
    let mut priority = case.priority.chars();
    if let Some(first) = priority.next() {
        meta.push(format!("{}{} priority", first.to_uppercase(), priority.as_str()));
    }
    let images = case.images();
    let shot_number = |path: &str| images.iter().position(|image| *image == path).map(|ix| ix + 1);
    let steps = case
        .steps
        .iter()
        .enumerate()
        .map(|(ix, text)| {
            let files = case.step_evidence.get(ix).map(Vec::as_slice).unwrap_or_default();
            let shots: Vec<String> = files
                .iter()
                .filter_map(|file| shot_number(file))
                .map(|number| number.to_string())
                .collect();
            let evidence = match shots.len() {
                0 => files.first().map(|file| file_name(file)),
                1 => Some(format!("Shot {}", shots[0])),
                _ => Some(format!("Shots {}", shots.join(", "))),
            };
            CaseStep { text: text.clone(), evidence }
        })
        .collect();
    let screenshots: Vec<Screenshot> = images
        .iter()
        .map(|path| Screenshot {
            path: path.to_string(),
            caption: caption(&case.id, path),
            step: case
                .step_evidence
                .iter()
                .position(|files| files.iter().any(|file| file == path))
                .map(|ix| ix + 1),
        })
        .collect();
    let evidence = evidence_files(case);
    let failed = matches!(case.status.as_str(), "fail" | "blocked");
    CaseDetail {
        meta: meta.join(" · "),
        reason: (failed && !case.error.trim().is_empty()).then(|| case.error.trim().to_string()),
        evidence_summary: evidence_summary(&evidence),
        evidence,
        screenshots,
        more_steps: case.steps.len().saturating_sub(FIRST_STEPS),
        steps,
        covers_line: case.covers.join(", "),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::review_round::{Decision, Destination};
    use crate::test_support::FixtureReview;

    fn fixture(target: &str) -> Option<FixtureReview> {
        let review = FixtureReview::load(target).expect("load the fixture");
        if review.is_none() {
            eprintln!("skipped: zed8/review-cycle/fixtures is missing");
        }
        review
    }

    /// The fixture folder itself, for a review with no PR in `pr.json`. Read only.
    fn review_folder(target: &str) -> Option<std::path::PathBuf> {
        let dir = crate::test_support::fixtures_dir()?
            .join("n8n-reviews")
            .join(target);
        dir.is_dir().then_some(dir)
    }

    fn progress(json: &str) -> ActionProgress {
        serde_json::from_str(json).expect("progress json")
    }

    fn states(row: &ReviewRow) -> Vec<(&str, StepState)> {
        row.steps
            .iter()
            .map(|step| (step.label.as_ref(), step.state))
            .collect()
    }

    #[test]
    fn the_agent_review_of_pr_47233_is_done_with_3_high_findings() {
        let Some(review) = fixture("pr-47233") else {
            return;
        };
        let row = agent_review_row(Some(&review.review_dir()), None, false)
            .expect("the agent review of PR 47233");
        assert_eq!(row.kind, ThreadKind::AgentReview);
        assert_eq!(row.state, ThreadState::Done);
        assert_eq!(row.line.as_ref(), "Done: 3 High findings");
        assert_eq!(
            states(&row),
            vec![
                ("Plan", StepState::Done),
                ("Lenses", StepState::Done),
                ("Verify", StepState::Done),
                ("Findings", StepState::Done),
            ]
        );
    }

    #[test]
    fn a_review_that_reports_done_shows_the_result_of_its_findings() {
        let Some(review) = fixture("pr-47233") else {
            return;
        };
        let done = progress(
            r#"{"steps":["Plan","Lenses","Verify","Findings"],"step":3,"done":true,"summary":"3 High findings"}"#,
        );
        let row = agent_review_row(Some(&review.review_dir()), Some(&done), false)
            .expect("a finished review");
        assert_eq!(row.state, ThreadState::Done);
        assert_eq!(row.line.as_ref(), "Done: 3 High findings");
        assert!(row.steps.iter().all(|step| step.state == StepState::Done));
    }

    #[test]
    fn the_agent_review_thread_of_pr_47233_gets_its_row() {
        let Some(review) = fixture("pr-47233") else {
            return;
        };
        let thread = "6f1c1f0e-0000-4000-8000-000000000001";
        review
            .set_action_thread(ReviewAction::AgentReview, thread)
            .expect("save the action store");
        let github = review.github();
        let rows = review_rows(&review.panel_state(&github));
        let terminal_id = TerminalId::from_key_string(thread).expect("a terminal id");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].0, terminal_id);
        assert_eq!(rows[0].1.line.as_ref(), "Done: 3 High findings");
    }

    #[test]
    fn a_worktree_with_no_review_thread_has_no_rows() {
        let Some(review) = fixture("pr-47233") else {
            return;
        };
        let github = review.github();
        assert_eq!(review_rows(&review.panel_state(&github)), Vec::new());
    }

    #[test]
    fn the_agent_review_of_pr_47461_found_nothing_above_the_floor() {
        let Some(review) = fixture("pr-47461") else {
            return;
        };
        let row = agent_review_row(Some(&review.review_dir()), None, false)
            .expect("the agent review of PR 47461");
        assert_eq!(row.state, ThreadState::Done);
        assert_eq!(row.line.as_ref(), "Done: No findings");
    }

    #[test]
    fn pr_46664_has_no_agent_review_until_one_starts() {
        let Some(review_dir) = review_folder("pr-46664") else {
            return;
        };
        assert_eq!(
            agent_review_row(Some(review_dir.as_path()), None, false),
            None
        );
        assert_eq!(agent_review_row(None, None, false), None);
    }

    #[test]
    fn a_running_review_shows_the_step_that_runs_now() {
        let Some(review_dir) = review_folder("pr-46664") else {
            return;
        };
        let running = progress(
            r#"{"steps":["Plan","Lenses","Verify","Findings"],"step":1,"detail":"Lenses 2/4","summary":"Running 6 lenses"}"#,
        );
        let row = agent_review_row(Some(review_dir.as_path()), Some(&running), false)
            .expect("a running review");
        assert_eq!(row.state, ThreadState::Running);
        assert_eq!(row.line.as_ref(), "Running 6 lenses");
        assert_eq!(
            states(&row),
            vec![
                ("Plan", StepState::Done),
                ("Lenses", StepState::Running),
                ("Verify", StepState::ToDo),
                ("Findings", StepState::ToDo),
            ]
        );
    }

    #[test]
    fn a_new_run_on_old_findings_runs_until_it_reports_done() {
        let Some(review) = fixture("pr-47233") else {
            return;
        };
        let started = progress(r#"{"step":0}"#);
        let row = agent_review_row(Some(&review.review_dir()), Some(&started), false)
            .expect("a running review");
        assert_eq!(row.state, ThreadState::Running);
        assert_eq!(row.line.as_ref(), "Running: Plan");
        assert_eq!(row.steps[0].state, StepState::Running);
    }

    fn acceptance_results(target: &str) -> Option<ManualTestResults> {
        let path = review_folder(target)?
            .join("acceptance-test")
            .join("results.json");
        crate::manual_test_view::load_results(&path)
    }

    fn fixture_guide(branch: &str) -> Option<LoadedGuide> {
        let dir = crate::test_support::fixtures_dir()?.join("plannotator-guides");
        crate::guide::find_guide(&dir, Some(branch), None)
    }

    #[test]
    fn the_acceptance_test_of_pr_47233_is_done_with_5_failed_cases() {
        let Some(results) = acceptance_results("pr-47233") else {
            return;
        };
        let row = acceptance_test_row(Some(&results), None, false)
            .expect("the acceptance test of PR 47233");
        assert_eq!(row.kind, ThreadKind::AcceptanceTest);
        assert_eq!(row.state, ThreadState::Done);
        assert_eq!(row.line.as_ref(), "Done: 7 passed, 5 failed");
        assert_eq!(
            states(&row),
            vec![
                ("Charter", StepState::Done),
                ("Instance", StepState::Done),
                ("Run", StepState::Done),
                ("Results", StepState::Failed),
            ]
        );
    }

    #[test]
    fn an_acceptance_test_with_no_failed_case_has_a_green_results_step() {
        let Some(results) = acceptance_results("pr-47461") else {
            return;
        };
        let row = acceptance_test_row(Some(&results), None, false)
            .expect("the acceptance test of PR 47461");
        assert_eq!(row.line.as_ref(), "Done: 8 passed, 0 failed, 1 blocked");
        assert!(row.steps.iter().all(|step| step.state == StepState::Done));
    }

    #[test]
    fn the_acceptance_test_of_pr_46664_counts_its_blocked_cases() {
        let Some(results) = acceptance_results("pr-46664") else {
            return;
        };
        let row = acceptance_test_row(Some(&results), None, false)
            .expect("the acceptance test of PR 46664");
        assert_eq!(row.line.as_ref(), "Done: 25 passed, 3 failed, 3 blocked");
        assert_eq!(row.steps[3].state, StepState::Failed);
    }

    #[test]
    fn a_running_acceptance_test_shows_the_step_that_runs_now() {
        let running = progress(r#"{"step":2,"detail":"Run 3/8"}"#);
        let row = acceptance_test_row(None, Some(&running), false).expect("a running test");
        assert_eq!(row.kind, ThreadKind::AcceptanceTest);
        assert_eq!(row.state, ThreadState::Running);
        assert_eq!(row.line.as_ref(), "Run 3/8");
        assert_eq!(
            states(&row),
            vec![
                ("Charter", StepState::Done),
                ("Instance", StepState::Done),
                ("Run", StepState::Running),
                ("Results", StepState::ToDo),
            ]
        );
        assert_eq!(acceptance_test_row(None, None, false), None);
    }

    #[test]
    fn a_written_guide_waits_on_you_with_one_step_per_chapter() {
        let Some(guide) = fixture_guide("context-mcp-qa-skill") else {
            return;
        };
        let row = guided_review_row(Some(&guide), None, false).expect("the guide of PR 47233");
        assert_eq!(row.kind, ThreadKind::GuidedReview);
        assert_eq!(row.state, ThreadState::Waiting);
        assert_eq!(row.line.as_ref(), "Waits on you · 0 of 3 chapters read");
        assert_eq!(row.next_action.as_deref(), Some("Read the guide"));
        assert_eq!(
            states(&row),
            vec![
                ("1 Skill", StepState::Now),
                ("2 Harness", StepState::ToDo),
                ("3 Smoke", StepState::ToDo),
            ]
        );
    }

    #[test]
    fn a_read_chapter_is_a_done_step() {
        let Some(mut guide) = fixture_guide("context-mcp-qa-skill") else {
            return;
        };
        guide.envelope.reviewed = vec![true, false, false];
        let row = guided_review_row(Some(&guide), None, false).expect("a guide");
        assert_eq!(row.line.as_ref(), "Waits on you · 1 of 3 chapters read");
        assert_eq!(row.steps[0].state, StepState::Done);
        assert_eq!(row.steps[1].state, StepState::Now);
        assert_eq!(row.steps[2].state, StepState::ToDo);

        guide.envelope.reviewed = vec![true, true, true];
        let row = guided_review_row(Some(&guide), None, false).expect("a guide");
        assert_eq!(row.state, ThreadState::Done);
        assert_eq!(row.line.as_ref(), "Done: 3 of 3 chapters read");
        assert_eq!(row.next_action, None);
        assert!(row.steps.iter().all(|step| step.state == StepState::Done));
    }

    #[test]
    fn a_chapter_step_is_named_by_the_first_word_of_its_title() {
        assert_eq!(chapter_label(1, "The skill and its plugin link"), "1 Skill");
        assert_eq!(chapter_label(4, "Contract: text-files route"), "4 Contract");
        assert_eq!(chapter_label(7, "UI: the collection picker"), "7 UI");
        assert_eq!(chapter_label(2, ""), "2");
    }

    #[test]
    fn a_guide_that_is_being_written_runs_with_the_steps_of_the_skill() {
        let writing = progress(r#"{"step":0,"summary":"Reading the diff"}"#);
        let row = guided_review_row(None, Some(&writing), false).expect("a running guide");
        assert_eq!(row.kind, ThreadKind::GuidedReview);
        assert_eq!(row.state, ThreadState::Running);
        assert_eq!(row.line.as_ref(), "Reading the diff");
        assert_eq!(
            states(&row),
            vec![
                ("Guide", StepState::Running),
                ("Chapters", StepState::ToDo),
                ("Feedback", StepState::ToDo),
            ]
        );
        assert_eq!(guided_review_row(None, None, false), None);
    }

    #[test]
    fn a_new_guide_run_on_an_old_guide_runs_until_it_writes_the_guide() {
        let Some(guide) = fixture_guide("context-mcp-qa-skill") else {
            return;
        };
        let started = progress(r#"{"step":0}"#);
        let row = guided_review_row(Some(&guide), Some(&started), false).expect("a guide");
        assert_eq!(row.state, ThreadState::Running);
        // The skill waits for feedback on the guide it wrote: you read the chapters.
        let feedback = progress(r#"{"step":2}"#);
        let row = guided_review_row(Some(&guide), Some(&feedback), false).expect("a guide");
        assert_eq!(row.line.as_ref(), "Waits on you · 0 of 3 chapters read");
    }

    #[test]
    fn a_guide_written_after_the_last_progress_waits_on_you_at_any_step() {
        let Some(mut guide) = fixture_guide("context-mcp-qa-skill") else {
            return;
        };
        let at = |millis: u64| std::time::UNIX_EPOCH + std::time::Duration::from_millis(millis);
        guide.id = "1797338400868-pr-47630-feat-editor".to_string();
        assert_eq!(guide.written_at(), Some(at(1797338400868)));
        // The skill reported Chapters and then imported the guide.
        let mut chapters = progress(r#"{"steps":["Guide","Chapters","Feedback"],"step":1,"summary":"6 chapters"}"#);
        chapters.written_at = Some(at(1797338400000));
        let row = guided_review_row(Some(&guide), Some(&chapters), false).expect("a guide");
        assert_eq!(row.state, ThreadState::Waiting);
        assert_eq!(row.line.as_ref(), "Waits on you · 0 of 3 chapters read");
        // A new run that reports after the old guide still writes its guide.
        chapters.written_at = Some(at(1797338500000));
        let row = guided_review_row(Some(&guide), Some(&chapters), false).expect("a guide");
        assert_eq!(row.state, ThreadState::Running);
    }

    #[test]
    fn you_mark_a_waiting_review_done_and_reopen_it() {
        let Some(review) = fixture("pr-47233") else {
            return;
        };
        review
            .set_action_thread(ReviewAction::GuidedReview, "6f1c1f0e-0000-4000-8000-000000000002")
            .expect("save the action store");
        let github = review.github();
        let state = review.panel_state(&github);
        assert_eq!(state.review_rows[&ReviewAction::GuidedReview].state, ThreadState::Waiting);
        assert_eq!(done_control(&state, ReviewAction::GuidedReview), Some(DoneControl::MarkDone));
        assert_eq!(done_control(&state, ReviewAction::AgentReview), None);

        review.mark_done(ReviewAction::GuidedReview).expect("save the action store");
        let state = review.panel_state(&github);
        let row = &state.review_rows[&ReviewAction::GuidedReview];
        assert_eq!(row.state, ThreadState::Done);
        assert_eq!(row.line.as_ref(), "Done · marked by you");
        assert_eq!(done_control(&state, ReviewAction::GuidedReview), Some(DoneControl::Reopen));
        assert_eq!(
            guide_overview(&state).and_then(|overview| overview.done_control),
            Some(DoneControl::Reopen)
        );
    }

    #[test]
    fn each_review_thread_of_pr_47233_gets_its_row_and_a_plain_thread_gets_none() {
        let Some(review) = fixture("pr-47233") else {
            return;
        };
        let threads = [
            (
                ReviewAction::AgentReview,
                "6f1c1f0e-0000-4000-8000-000000000001",
            ),
            (
                ReviewAction::GuidedReview,
                "6f1c1f0e-0000-4000-8000-000000000002",
            ),
            (
                ReviewAction::ManualTest,
                "6f1c1f0e-0000-4000-8000-000000000003",
            ),
        ];
        for (action, thread) in threads {
            review
                .set_action_thread(action, thread)
                .expect("save the action store");
        }
        let github = review.github();
        let rows = review_rows(&review.panel_state(&github));
        let lines: Vec<(TerminalId, ThreadKind, &str)> = rows
            .iter()
            .map(|(id, row)| (*id, row.kind, row.line.as_ref()))
            .collect();
        let id = |key: &str| TerminalId::from_key_string(key).expect("a terminal id");
        assert_eq!(
            lines,
            vec![
                (
                    id(threads[0].1),
                    ThreadKind::AgentReview,
                    "Done: 3 High findings"
                ),
                (
                    id(threads[2].1),
                    ThreadKind::AcceptanceTest,
                    "Done: 7 passed, 5 failed"
                ),
                (
                    id(threads[1].1),
                    ThreadKind::GuidedReview,
                    "Waits on you · 0 of 3 chapters read"
                ),
            ]
        );
        let plain = id("6f1c1f0e-0000-4000-8000-000000000004");
        assert!(rows.iter().all(|(thread, _)| *thread != plain));
    }

    #[test]
    fn a_review_that_waits_at_its_findings_asks_you_to_review_them() {
        let Some(review) = fixture("pr-47233") else {
            return;
        };
        let at_findings =
            progress(r#"{"steps":["Plan","Lenses","Verify","Findings"],"step":3,"waiting":true}"#);
        let row = agent_review_row(Some(&review.review_dir()), Some(&at_findings), true)
            .expect("a waiting review");
        assert_eq!(row.state, ThreadState::Waiting);
        assert_eq!(
            row.next_action.as_ref().map(|action| action.as_ref()),
            Some("Review 3 findings")
        );
    }

    #[test]
    fn a_finished_review_has_no_next_action() {
        let Some(review) = fixture("pr-47233") else {
            return;
        };
        let row = agent_review_row(Some(&review.review_dir()), None, false)
            .expect("the agent review of PR 47233");
        assert_eq!(row.next_action, None);
    }

    #[test]
    fn a_review_that_asks_a_question_has_no_next_action_but_its_thread() {
        let asking = progress(r#"{"step":0,"waiting":true,"summary":"Which base branch?"}"#);
        let row = agent_review_row(None, Some(&asking), true).expect("a waiting review");
        assert_eq!(row.next_action, None);
    }

    #[test]
    fn the_worktree_of_pr_47233_is_headed_by_its_number_and_title() {
        let Some(review) = fixture("pr-47233") else {
            return;
        };
        let github = review.github();
        let state = review.panel_state(&github);
        assert_eq!(
            worktree_pr(&state),
            Some(WorktreePr {
                number: 47233,
                title: "Add MCP exploratory QA skill and harness".into(),
            })
        );
        assert_eq!(worktree_pr(&PanelState::default()), None);
    }

    fn fact_texts(overview: &FindingsOverview) -> Vec<(&str, String)> {
        overview
            .facts
            .iter()
            .map(|fact| (fact.label, fact.value.clone()))
            .collect()
    }

    #[test]
    fn the_findings_tab_of_pr_47233_shows_the_summary_and_four_facts() {
        let Some(review) = fixture("pr-47233") else {
            return;
        };
        let github = review.github();
        let overview = findings_overview(&review.panel_state(&github)).expect("the agent review of PR 47233");
        assert!(
            overview
                .summary
                .as_deref()
                .is_some_and(|summary| summary.starts_with("The harness saves real setup work")),
            "{:?}",
            overview.summary
        );
        assert_eq!(
            fact_texts(&overview),
            vec![
                ("Blast radius", "high · the High finding br-01 only".to_string()),
                ("Requirements", "10 met · 4 partial".to_string()),
                ("Below the floor", "4 Medium · 1 Low".to_string()),
                ("For you", "guided review needed".to_string()),
            ]
        );
        assert_eq!(overview.facts[0].tone, FactTone::Level(4));
        assert_eq!(overview.facts[3].tone, FactTone::Accent);
        assert!(
            overview.facts[3]
                .detail
                .as_deref()
                .is_some_and(|detail| detail.ends_with("A guided review adds little here.")),
        );
    }

    #[test]
    fn the_findings_above_the_floor_are_high_or_critical_only() {
        let Some(review) = fixture("pr-47233") else {
            return;
        };
        let github = review.github();
        let overview = findings_overview(&review.panel_state(&github)).expect("the agent review of PR 47233");
        let findings: Vec<(&str, Option<&str>)> = overview
            .findings
            .iter()
            .map(|finding| (finding.id.as_str(), finding.severity.as_deref()))
            .collect();
        assert_eq!(
            findings,
            vec![("br-01", Some("High")), ("gr-01", Some("High")), ("gr-02", Some("High"))]
        );
    }

    #[test]
    fn a_review_with_no_ticket_and_no_high_finding_says_so() {
        let Some(review) = fixture("pr-47461") else {
            return;
        };
        let github = review.github();
        let overview = findings_overview(&review.panel_state(&github)).expect("the agent review of PR 47461");
        assert!(overview.findings.is_empty());
        let facts = fact_texts(&overview);
        assert_eq!(facts[0].0, "Blast radius");
        assert!(facts[0].1.starts_with("high · Removes the exported SKILL_SYNC_FLAG"), "{}", facts[0].1);
        assert_eq!(&facts[1..], &[
            ("Requirements", "No ticket".to_string()),
            ("Below the floor", "1 Medium · 1 Low".to_string()),
            ("For you", "guided review needed".to_string()),
        ]);
    }

    fn page_of(state: &PanelState) -> FindingsPage {
        let overview = findings_overview(state).expect("an agent review");
        findings_page(state, &overview.findings)
    }

    #[test]
    fn each_finding_card_of_pr_47233_shows_its_whole_text() {
        let Some(review) = fixture("pr-47233") else {
            return;
        };
        let github = review.github();
        let page = page_of(&review.panel_state(&github));
        assert_eq!(page.status, "Done: 3 High findings");
        assert_eq!(page.draft, "0 of 3 in draft");
        let cards: Vec<(&str, usize, Option<&str>, &str)> = page
            .cards
            .iter()
            .map(|card| (card.key.as_str(), card.number, card.severity.as_deref(), card.place.as_str()))
            .collect();
        assert_eq!(
            cards,
            vec![
                ("agent:br-01", 1, Some("High"), "harness.mjs:161–164"),
                ("agent:gr-01", 2, Some("High"), "harness.mjs:99"),
                ("agent:gr-02", 3, Some("High"), "harness.mjs:97"),
            ]
        );
        let first = &page.cards[0];
        assert_eq!(first.title, "setMcpAccess(true) reads GET /rest/mcp/api-key on every call");
        assert!(first.body.starts_with("For a key that already exists, `getOrCreateApiKey`"), "{}", first.body);
        assert!(first.body.contains("```js"), "the whole text, with the fix: {}", first.body);
        assert!(first.body.ends_with("keeps this fixed."), "{}", first.body);
        assert!(!first.ticked && !first.edited);
    }

    #[test]
    fn a_card_shows_your_title_your_text_and_your_tick() {
        let Some(review) = fixture("pr-47233") else {
            return;
        };
        let github = review.github();
        let mut state = review.panel_state(&github);
        let mut round = crate::review_round::Round::new(47233, 1, "head");
        round.items.push(crate::review_round::Item {
            key: "agent:gr-01".into(),
            source: crate::review_round::Source::Agent,
            path: Some(".agents/skills/context-mcp-qa/scripts/harness.mjs".into()),
            line: Some(98),
            line_end: Some(100),
            severity: Some("High".into()),
            title: Some("Pick the broker port too".into()),
            body: "Your text.".into(),
            include: true,
            edited: true,
            ..Default::default()
        });
        state.rounds = vec![round];
        let page = page_of(&state);
        let card = &page.cards[1];
        assert_eq!(
            (card.title.as_str(), card.body.as_str(), card.place.as_str(), card.ticked, card.edited),
            ("Pick the broker port too", "Your text.", "harness.mjs:98–100", true, true)
        );
        assert_eq!(page.draft, "1 of 3 in draft");
        assert_eq!(page.files[0].findings[1].lines, "98–100");
    }

    #[test]
    fn changed_files_list_the_findings_under_their_file_and_the_other_files_after() {
        let Some(review) = fixture("pr-47233") else {
            return;
        };
        let github = review.github();
        let page = page_of(&review.panel_state(&github));
        let files: Vec<(&str, &str, u32, u32, usize)> = page
            .files
            .iter()
            .map(|file| (file.name.as_str(), file.folder.as_str(), file.added, file.removed, file.findings.len()))
            .collect();
        assert_eq!(
            files,
            vec![
                ("harness.mjs", ".agents/skills/context-mcp-qa/scripts/", 480, 0, 3),
                ("SKILL.md", ".agents/skills/context-mcp-qa/", 93, 0, 0),
                ("smoke.mjs", ".agents/skills/context-mcp-qa/scripts/", 123, 0, 0),
                ("context-mcp-qa", ".claude/plugins/n8n/skills/", 1, 0, 0),
            ]
        );
        assert_eq!(page.files_line, "4 files · +697");
        let lines: Vec<(usize, &str, &str)> = page.files[0]
            .findings
            .iter()
            .map(|finding| (finding.number, finding.key.as_str(), finding.lines.as_str()))
            .collect();
        assert_eq!(
            lines,
            vec![(1, "agent:br-01", "161–164"), (2, "agent:gr-01", "99"), (3, "agent:gr-02", "97")]
        );
    }

    #[test]
    fn the_agent_terminal_shows_only_with_an_agent_review_thread() {
        let Some(review) = fixture("pr-47233") else {
            return;
        };
        let github = review.github();
        assert_eq!(page_of(&review.panel_state(&github)).agent_terminal, None);
        review
            .set_action_thread(crate::actions::ReviewAction::AgentReview, "6f1c1f0e-0000-4000-8000-000000000001")
            .unwrap();
        assert_eq!(
            page_of(&review.panel_state(&github)).agent_terminal.as_deref(),
            Some("6f1c1f0e-0000-4000-8000-000000000001")
        );
    }

    #[test]
    fn a_title_is_the_first_sentence_and_the_rest_is_the_body() {
        assert_eq!(
            title_and_rest("# Heading\n\n`a()` fails. It loops.\n\nFix it."),
            ("a() fails".to_string(), "It loops.\n\nFix it.".to_string())
        );
        assert_eq!(title_and_rest("No end\n\nMore."), ("No end".to_string(), "More.".to_string()));
        assert_eq!(title_and_rest(""), (String::new(), String::new()));
    }

    #[test]
    fn a_worktree_with_no_agent_review_has_no_findings_overview() {
        assert_eq!(findings_overview(&PanelState::default()), None);
    }

    #[test]
    fn each_review_thread_opens_its_own_result() {
        let Some(review) = fixture("pr-47233") else {
            return;
        };
        let threads = [
            (ReviewAction::AgentReview, "6f1c1f0e-0000-4000-8000-000000000001"),
            (ReviewAction::ManualTest, "6f1c1f0e-0000-4000-8000-000000000002"),
            (ReviewAction::GuidedReview, "6f1c1f0e-0000-4000-8000-000000000003"),
        ];
        for (action, thread) in threads {
            review
                .set_action_thread(action, thread)
                .expect("save the action store");
        }
        let github = review.github();
        let state = review.panel_state(&github);
        assert_eq!(
            result_target(&state, threads[0].1),
            Some(crate::OpenReview::Findings)
        );
        assert_eq!(
            result_target(&state, threads[1].1),
            Some(crate::OpenReview::AcceptanceTest)
        );
        assert_eq!(
            result_target(&state, threads[2].1),
            Some(crate::OpenReview::Guide)
        );
        assert_eq!(
            result_target(&state, "6f1c1f0e-0000-4000-8000-000000000004"),
            None
        );
    }

    #[test]
    fn each_linked_thread_is_named_after_its_action_and_fix_too() {
        let mut state = PanelState::default();
        let threads = [
            (ReviewAction::AgentReview, "6f1c1f0e-0000-4000-8000-000000000001"),
            (ReviewAction::GuidedReview, "6f1c1f0e-0000-4000-8000-000000000003"),
            (ReviewAction::Fix, "6f1c1f0e-0000-4000-8000-000000000004"),
        ];
        for (action, thread) in threads {
            state.actions.threads.insert(action.key().to_string(), thread.to_string());
        }
        state
            .actions
            .threads
            .insert(crate::actions::CREATE_PR_KEY.to_string(), "6f1c1f0e-0000-4000-8000-000000000009".to_string());
        let titles: Vec<(String, String)> = review_thread_titles(&state)
            .into_iter()
            .map(|(thread, title)| (thread.to_key_string(), title.to_string()))
            .collect();
        assert_eq!(
            titles,
            vec![
                ("6f1c1f0e-0000-4000-8000-000000000001".to_string(), "Agent review".to_string()),
                ("6f1c1f0e-0000-4000-8000-000000000003".to_string(), "Guided review".to_string()),
                ("6f1c1f0e-0000-4000-8000-000000000004".to_string(), "Fix".to_string()),
            ]
        );
    }

    #[test]
    fn a_review_that_asks_in_its_thread_waits_on_you() {
        let asking = progress(r#"{"step":0,"waiting":true,"summary":"Which base branch?"}"#);
        let row = agent_review_row(None, Some(&asking), true).expect("a waiting review");
        assert_eq!(row.state, ThreadState::Waiting);
        assert_eq!(row.line.as_ref(), "Waits on you · Which base branch?");
        assert_eq!(row.steps[0].state, StepState::Now);
        assert_eq!(
            row.steps.len(),
            ReviewAction::AgentReview.default_steps().len()
        );
    }

    fn without_reviews(target: &str) -> Option<FixtureReview> {
        Some(fixture(target)?.without_reviews().expect("remove the reviews"))
    }

    #[test]
    fn the_dock_of_a_pr_with_no_review_shows_start_review() {
        let Some(review) = without_reviews("pr-47233") else {
            return;
        };
        let github = review.github();
        assert!(shows_start_review(&review.panel_state(&github)));
    }

    #[test]
    fn the_dock_of_a_reviewed_pr_or_of_no_pr_has_no_start_review() {
        let Some(review) = fixture("pr-47233") else {
            return;
        };
        let github = review.github();
        assert!(!shows_start_review(&review.panel_state(&github)));
        assert!(!shows_start_review(&PanelState::default()));
    }

    #[test]
    fn a_started_review_hides_start_review_and_shows_its_three_rows_running() {
        let Some(review) = without_reviews("pr-47233") else {
            return;
        };
        let threads = [
            (ReviewAction::AgentReview, "6f1c1f0e-0000-4000-8000-000000000001"),
            (ReviewAction::ManualTest, "6f1c1f0e-0000-4000-8000-000000000002"),
            (ReviewAction::GuidedReview, "6f1c1f0e-0000-4000-8000-000000000003"),
        ];
        for (action, thread) in threads {
            review
                .set_action_thread(action, thread)
                .expect("save the action store");
        }
        let github = review.github();
        let state = review.panel_state(&github);
        assert!(!shows_start_review(&state));
        let rows: Vec<_> = review_rows(&state)
            .into_iter()
            .map(|(_, row)| (row.kind, row.state, row.line.to_string()))
            .collect();
        assert_eq!(
            rows,
            vec![
                (ThreadKind::AgentReview, ThreadState::Running, "Running: Plan".to_string()),
                (ThreadKind::AcceptanceTest, ThreadState::Running, "Running: Charter".to_string()),
                (ThreadKind::GuidedReview, ThreadState::Running, "Running: Guide".to_string()),
            ]
        );
    }

    #[test]
    fn each_review_has_a_start_button_once_one_review_started() {
        let Some(review) = without_reviews("pr-47233") else {
            return;
        };
        let github = review.github();
        assert_eq!(review_starts(&review.panel_state(&github)), Vec::new(), "Start review covers a PR with no review");
        review
            .set_action_thread(ReviewAction::AgentReview, "6f1c1f0e-0000-4000-8000-000000000001")
            .expect("save the action store");
        assert_eq!(
            review_starts(&review.panel_state(&github)),
            vec![
                (ReviewAction::AgentReview, ReviewStart::Running),
                (ReviewAction::ManualTest, ReviewStart::Start),
                (ReviewAction::GuidedReview, ReviewStart::Start),
            ]
        );
    }

    #[test]
    fn a_review_with_a_result_can_run_again() {
        let Some(review) = fixture("pr-47233") else {
            return;
        };
        let github = review.github();
        let starts = review_starts(&review.panel_state(&github));
        assert_eq!(starts.len(), 3);
        assert!(starts.iter().all(|(_, start)| *start != ReviewStart::Start), "{starts:?}");
        assert!(starts.contains(&(ReviewAction::AgentReview, ReviewStart::RunAgain)), "{starts:?}");
    }

    #[test]
    fn the_dock_header_of_pr_47233_shows_the_pr_its_author_and_base() {
        let Some(review) = fixture("pr-47233") else {
            return;
        };
        let github = review.github();
        let state = review.panel_state(&github);
        assert_eq!(
            dock_header(&state),
            Some(DockHeader {
                title: "#47233 Add MCP exploratory QA skill and harness".into(),
                byline: "scdekov · base origin/master".into(),
                pr_url: "https://github.com/n8n-io/n8n/pull/47233".into(),
                linear_url: None,
            })
        );
        assert_eq!(dock_header(&PanelState::default()), None);
    }

    #[test]
    fn the_linear_button_of_the_dock_opens_a_ticket_named_in_the_pr_body() {
        let Some(review) = fixture("pr-47233") else {
            return;
        };
        let mut pull_request = review.pull_request.clone();
        pull_request.body = "## Summary\n\nAdds the harness.\n\nFixes CONTEXT-431\n".into();
        let github = crate::test_support::FakeGitHub::new(Some(pull_request), String::new());
        let state = review.panel_state(&github);
        assert_eq!(
            dock_header(&state)
                .and_then(|header| header.linear_url)
                .as_deref(),
            Some("https://linear.app/n8n/issue/CONTEXT-431")
        );
    }

    fn section(sections: &DraftSections, kind: DraftSectionKind) -> &DraftSection {
        sections
            .sections
            .iter()
            .find(|section| section.kind == kind)
            .expect("the section")
    }

    fn row_texts(section: &DraftSection) -> Vec<(&str, &str, Option<&str>, bool)> {
        section
            .rows
            .iter()
            .map(|row| (row.title.as_str(), row.detail.as_str(), row.tag.as_deref(), row.ticked))
            .collect()
    }

    #[test]
    fn the_draft_of_pr_47233_lists_its_findings_and_failed_cases_in_sections() {
        let Some(review) = fixture("pr-47233") else {
            return;
        };
        let github = review.github();
        let draft = draft_sections(&review.panel_state(&github));
        assert_eq!(draft.line, "Your review · round 1");
        assert_eq!(draft.count, "5 of 8 in draft");
        let heads: Vec<(DraftSectionKind, &str, &str, bool)> = draft
            .sections
            .iter()
            .map(|section| (section.kind, section.kind.title(), section.meta.as_str(), section.kind.collapsed_by_default()))
            .collect();
        assert_eq!(
            heads,
            vec![
                (DraftSectionKind::Findings, "Findings", "0 of 3", false),
                (DraftSectionKind::AcceptanceCases, "Acceptance cases", "5 of 5", false),
                (DraftSectionKind::YourComments, "Your comments", "0", false),
                (DraftSectionKind::BelowTheFloor, "Below the floor", "5 Medium and Low", true),
            ]
        );
        let findings = section(&draft, DraftSectionKind::Findings);
        assert_eq!(
            findings.rows[0].title,
            "setMcpAccess(true) reads GET /rest/mcp/api-key on every call"
        );
        assert_eq!(findings.rows[0].detail, "harness.mjs:161–164");
        assert_eq!(findings.rows[0].tag.as_deref(), Some("High"));
        assert!(findings.rows.iter().all(|row| !row.ticked && row.tickable));
        let cases = section(&draft, DraftSectionKind::AcceptanceCases);
        assert_eq!(
            row_texts(cases)[0],
            (
                "AT3 · Scenario script from a temp folder uses every helper",
                "search_workflows lists a workflow with availableInMCP false",
                Some("Fail"),
                true
            )
        );
        let ids: Vec<&str> = cases.rows.iter().map(|row| row.key.as_str()).collect();
        assert_eq!(ids, ["manual:AT3", "manual:AT5", "manual:AT9", "manual:AT8", "manual:X1"]);
        let below = section(&draft, DraftSectionKind::BelowTheFloor);
        assert_eq!(below.rows.len(), 5);
        assert!(below.rows.iter().all(|row| !row.tickable));
        assert_eq!(below.rows[4].tag.as_deref(), Some("Low"));
    }

    #[test]
    fn a_ticked_finding_and_your_comment_count_in_the_draft() {
        let Some(review) = fixture("pr-47233") else {
            return;
        };
        let github = review.github();
        let mut state = review.panel_state(&github);
        let round = state.rounds.last_mut().expect("the open round");
        round.add(crate::review_round::Item {
            key: "agent:gr-01".into(),
            source: crate::review_round::Source::Agent,
            body: "Pick the broker port too.".into(),
            include: true,
            ..Default::default()
        });
        round.add(crate::review_round::Item {
            key: crate::review_round::your_key("a.ts", 3, "Why?"),
            source: crate::review_round::Source::You,
            path: Some("src/a.ts".into()),
            line: Some(3),
            body: "Why?".into(),
            include: true,
            ..Default::default()
        });
        assert!(round.edit_item("agent:gr-01", Some("Broker port is not free".into()), "Pick it free.".into()));
        let draft = draft_sections(&state);
        assert_eq!(draft.count, "7 of 9 in draft");
        let findings = section(&draft, DraftSectionKind::Findings);
        assert_eq!(findings.meta, "1 of 3");
        let ticked: Vec<(&str, bool)> = findings
            .rows
            .iter()
            .filter(|row| row.ticked)
            .map(|row| (row.title.as_str(), row.edited))
            .collect();
        assert_eq!(ticked, [("Broker port is not free", true)]);
        let yours = section(&draft, DraftSectionKind::YourComments);
        assert_eq!(yours.meta, "1 of 1");
        assert_eq!(row_texts(yours), [("Why?", "a.ts:3", None, true)]);
    }

    #[test]
    fn an_unticked_case_stays_in_its_section_with_its_count() {
        let Some(review) = fixture("pr-47233") else {
            return;
        };
        let github = review.github();
        let mut state = review.panel_state(&github);
        if let Some((_, results)) = state.manual_results.as_mut() {
            for case in results.cases.iter_mut().filter(|case| case.id == "AT9") {
                case.include = false;
            }
        }
        let draft = draft_sections(&state);
        let cases = section(&draft, DraftSectionKind::AcceptanceCases);
        assert_eq!(cases.meta, "4 of 5");
        assert_eq!(draft.count, "4 of 8 in draft");
    }

    #[test]
    fn a_new_run_of_the_agent_review_updates_the_source_text_and_keeps_yours() {
        let Some(review) = fixture("pr-47233") else {
            return;
        };
        let round_file = review.review_dir().join("rounds").join("round-1.json");
        let mut round: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&round_file).unwrap()).unwrap();
        let items = round["items"].as_array_mut().unwrap();
        items.push(serde_json::json!({
            "key": "agent:br-01", "source": "agent", "body": "My words", "include": true,
            "edited": true, "title": "Redacted key after MCP off and on",
            "original": { "body": "The text of the first run" },
        }));
        items.push(serde_json::json!({
            "key": "agent:gr-01", "source": "agent", "body": "The text of the first run", "include": false,
        }));
        std::fs::write(&round_file, round.to_string()).unwrap();

        let github = review.github();
        let state = review.panel_state(&github);
        let round = state.rounds.last().unwrap();
        let item = |key: &str| round.items.iter().find(|item| item.key == key).unwrap();
        assert_eq!(item("agent:br-01").body, "My words");
        let source = item("agent:br-01").original.clone().unwrap();
        assert!(source.body.starts_with("`setMcpAccess(true)` reads"), "{}", source.body);
        assert!(item("agent:gr-01").body.starts_with("Only the main port is picked free here."));

        let draft = draft_sections(&state);
        let findings = section(&draft, DraftSectionKind::Findings);
        assert_eq!(
            row_texts(findings)[..2],
            [
                ("Redacted key after MCP off and on", "harness.mjs:161–164", Some("High"), true),
                ("Only the main port is picked free here", "harness.mjs:99", Some("High"), false),
            ]
        );
        assert!(findings.rows[0].edited && !findings.rows[1].edited);

        let saved = std::fs::read_to_string(&round_file).unwrap();
        assert!(saved.contains("Only the main port is picked free here."), "the new source text is saved");
    }

    #[test]
    fn a_review_with_nothing_found_has_empty_sections() {
        let Some(review) = fixture("pr-47461") else {
            return;
        };
        let github = review.github();
        let draft = draft_sections(&review.panel_state(&github));
        // Round 1 went out as an approval at the PR head: the dock shows it.
        assert_eq!(draft.line, "Your review · round 1");
        assert_eq!(draft.count, "0 of 0 posted");
        assert_eq!(section(&draft, DraftSectionKind::Findings).meta, "0");
        assert_eq!(section(&draft, DraftSectionKind::BelowTheFloor).meta, "2 Medium and Low");
    }

    #[test]
    fn the_linear_button_of_the_dock_opens_a_ticket_named_in_the_pr_title() {
        let Some(review) = fixture("pr-47233") else {
            return;
        };
        let mut pull_request = review.pull_request.clone();
        pull_request.title = "chore: Add MCP exploratory QA skill (CONTEXT-412)".into();
        let github = crate::test_support::FakeGitHub::new(Some(pull_request), String::new());
        let state = review.panel_state(&github);
        assert_eq!(
            dock_header(&state)
                .and_then(|header| header.linear_url)
                .as_deref(),
            Some("https://linear.app/n8n/issue/CONTEXT-412")
        );
    }

    fn plus_one_hour() -> chrono::FixedOffset {
        chrono::FixedOffset::east_opt(3600).expect("a valid offset")
    }

    #[test]
    fn the_acceptance_tab_of_pr_47233_shows_the_result_the_draft_count_and_the_run() {
        let Some(results) = acceptance_results("pr-47233") else {
            return;
        };
        let overview = acceptance_overview(&results, &plus_one_hour());
        assert_eq!(overview.result, "Done: 7 passed, 5 failed");
        assert!(overview.done);
        assert_eq!(overview.blocked, None);
        assert_eq!(overview.draft, "5 of 12 in draft");
        assert_eq!(
            overview.run_line,
            "Disposable instances booted by the harness from the local worktree build \
             (http://127.0.0.1:<free port>, SQLite) · 16eb110 · 2:59 PM to 3:11 PM"
        );
        let groups: Vec<(&str, &str, Vec<&str>)> = overview
            .groups
            .iter()
            .map(|group| {
                (
                    group.title,
                    group.meta.as_str(),
                    group.cases.iter().map(|case| case.id.as_str()).collect(),
                )
            })
            .collect();
        assert_eq!(
            groups,
            vec![
                ("Failed", "5 in draft", vec!["AT3", "AT5", "AT9", "AT8", "X1"]),
                ("Passed", "7", vec!["AT1", "AT4", "AT2", "AT6", "AT7", "AT11", "AT10"]),
            ]
        );
        let failed = &overview.groups[0].cases;
        assert!(failed.iter().all(|case| case.ticked));
        assert_eq!(failed[3].run, "3 of 3");
        assert_eq!(overview.groups[1].cases[0].run, "Pass");
        assert!(overview.hint.is_some(), "the hint under the list explains the ticks");
    }

    #[test]
    fn a_blocked_case_shows_its_count_and_its_own_group() {
        let Some(results) = acceptance_results("pr-47461") else {
            return;
        };
        let overview = acceptance_overview(&results, &plus_one_hour());
        assert_eq!(overview.result, "Done: 8 passed");
        assert_eq!(overview.blocked.as_deref(), Some("1 blocked"));
        assert_eq!(overview.draft, "0 of 9 in draft");
        assert_eq!(
            overview.run_line,
            "http://localhost:25692 (local worktree pr-47461) · 5df427b · 2:47 PM to 3:06 PM"
        );
        let titles: Vec<(&str, &str)> = overview
            .groups
            .iter()
            .map(|group| (group.title, group.meta.as_str()))
            .collect();
        assert_eq!(titles, vec![("Blocked", "1"), ("Passed", "8")]);
        let at2 = overview.groups[1]
            .cases
            .iter()
            .find(|case| case.id == "AT2")
            .expect("AT2");
        assert_eq!(at2.shots, 4);
        assert_eq!(overview.hint, None);
    }

    #[test]
    fn a_failed_case_shows_its_reason_and_its_evidence_files_in_one_row() {
        let Some(results) = acceptance_results("pr-47233") else {
            return;
        };
        let at5 = results.cases.iter().find(|case| case.id == "AT5").expect("AT5");
        let detail = case_detail(at5);
        assert_eq!(detail.meta, "2 of 2 runs failed · High priority");
        assert_eq!(
            detail.reason.as_deref(),
            Some(
                "Fails only when N8N_INSTANCE_OWNER_MANAGED_BY_ENV and the N8N_INSTANCE_OWNER_* \
                 values are in the parent environment: the harness spreads process.env into n8n."
            )
        );
        assert!(detail.screenshots.is_empty());

        let at3 = results.cases.iter().find(|case| case.id == "AT3").expect("AT3");
        let detail = case_detail(at3);
        let files: Vec<(&str, &str)> = detail
            .evidence
            .iter()
            .map(|file| (file.name.as_str(), file.note.as_str()))
            .collect();
        assert_eq!(
            files,
            [
                ("AT3.txt", "run 1 · FAIL"),
                ("AT3-run2.txt", "run 2 · FAIL"),
                ("AT3-isolate-1.txt", "isolation"),
            ]
        );
        assert_eq!(detail.evidence[0].path, "evidence/AT3.txt");
        assert_eq!(detail.evidence_summary, "3 transcripts");
    }

    #[test]
    fn a_long_case_shows_five_steps_and_the_rest_on_request() {
        let Some(results) = acceptance_results("pr-47233") else {
            return;
        };
        let at3 = results.cases.iter().find(|case| case.id == "AT3").expect("AT3");
        let detail = case_detail(at3);
        assert_eq!(detail.steps.len(), 9);
        assert_eq!(detail.more_steps, 4);
        assert_eq!(detail.more_steps_label(), "Show 4 more steps");
        assert_eq!(detail.covers_line, "J1, R4, B7, B8, B9, B11, B12, B13, B15, B16, E-invalid, E-empty");

        let mut short = at3.clone();
        short.steps.truncate(5);
        assert_eq!(case_detail(&short).more_steps, 0);
        short.steps.push("Six".into());
        assert_eq!(case_detail(&short).more_steps_label(), "Show 1 more step");
    }

    #[test]
    fn the_failing_lines_are_the_fail_lines_the_total_and_the_exit_code() {
        let Some(folder) = review_folder("pr-47233") else {
            return;
        };
        let text = std::fs::read_to_string(folder.join("acceptance-test/evidence/AT3.txt")).expect("AT3.txt");
        assert_eq!(
            failing_lines(&text),
            [
                "FAIL | createWorkflow with availableInMCP false stays hidden | HFd7wDyIyvRC3aBQ",
                "TOTAL: 12/13 passed",
                "exit: 1",
            ]
        );
        assert!(failing_lines("PASS | all good\nTOTAL: 3/3 passed\nexit: 0\n").is_empty());
    }

    #[test]
    fn a_screenshot_case_has_a_caption_for_each_screenshot() {
        let Some(results) = acceptance_results("pr-47461") else {
            return;
        };
        let at2 = results.cases.iter().find(|case| case.id == "AT2").expect("AT2");
        let detail = case_detail(at2);
        assert_eq!(detail.meta, "High priority");
        assert_eq!(detail.reason, None, "a passed case has no red band");
        let files: Vec<&str> = detail.evidence.iter().map(|file| file.name.as_str()).collect();
        assert_eq!(files, ["AT2.txt"]);
        assert_eq!(detail.evidence_summary, "1 transcript");
        let captions: Vec<&str> = detail
            .screenshots
            .iter()
            .map(|shot| shot.caption.as_str())
            .collect();
        assert_eq!(captions, ["Source rows", "Banner stop syncing", "Confirm", "Stopped"]);
        assert_eq!(detail.steps.len(), 4);
    }

    #[test]
    fn each_step_links_to_its_evidence_when_the_test_names_it() {
        let case: crate::manual_test_view::TestCase = serde_json::from_str(
            r#"{"id":"AT2","status":"pass","steps":["Connect.","Call the API.","Open the menu.","Stop syncing."],
                "evidence":["evidence/AT2-1-rows.jpg","evidence/AT2-2-menu.jpg","evidence/AT2-3-confirm.jpg",
                            "evidence/AT2-4-stopped.jpg","evidence/AT2.txt"],
                "stepEvidence":[["evidence/AT2-1-rows.jpg"],["evidence/AT2.txt"],["evidence/AT2-2-menu.jpg"],
                                ["evidence/AT2-3-confirm.jpg","evidence/AT2-4-stopped.jpg"]]}"#,
        )
        .expect("a case");
        let detail = case_detail(&case);
        let refs: Vec<Option<&str>> = detail
            .steps
            .iter()
            .map(|step| step.evidence.as_deref())
            .collect();
        assert_eq!(
            refs,
            [Some("Shot 1"), Some("AT2.txt"), Some("Shot 2"), Some("Shots 3, 4")]
        );
        let steps: Vec<Option<usize>> = detail.screenshots.iter().map(|shot| shot.step).collect();
        assert_eq!(steps, [Some(1), Some(3), Some(4), Some(4)]);
    }

    fn case_field(tab: &CaseTab, field: CaseField) -> &CaseFieldText {
        tab.fields
            .iter()
            .find(|text| text.field == field)
            .expect("every field of the case")
    }

    #[test]
    fn at5_of_pr_46664_opens_with_its_three_screenshots() {
        let Some(review) = fixture("pr-46664") else {
            return;
        };
        let github = review.github();
        let tab = case_tab(&review.panel_state(&github), "AT5").expect("the case tab of AT5");
        assert_eq!(tab.key, "manual:AT5");
        assert_eq!(tab.tab_title, "AT5 · Deleted collection is broken…");
        assert_eq!(tab.tag.as_deref(), Some("Fail"));
        assert_eq!(tab.post_line, "Goes in the acceptance test post");
        assert!(!tab.edited);
        assert_eq!(
            case_field(&tab, CaseField::Title).text,
            "Deleted collection is broken and not served"
        );
        assert!(case_field(&tab, CaseField::Steps)
            .text
            .starts_with("1. Rename the collection; reload the server page.\n2. Delete the collection."));
        assert!(case_field(&tab, CaseField::WhyItFails)
            .text
            .starts_with("Fails only when the deleted collection was the last resource source"));
        assert!(tab.fields.iter().all(|field| !field.yours));

        let shots: Vec<(&str, &str, bool)> = tab
            .shots
            .iter()
            .map(|shot| (shot.name.as_str(), shot.caption.as_str(), shot.ticked))
            .collect();
        assert_eq!(
            shots,
            vec![
                ("AT5-1-renamed.jpg", "Renamed", false),
                ("AT5-2-broken-chip.jpg", "Broken chip", false),
                ("AT5-3-broken-dialog.jpg", "Broken dialog", true),
            ]
        );
        assert!(tab.shots.iter().all(|shot| shot.path.is_file()), "real screenshots");
        assert_eq!(tab.shots_meta, "Screenshots · 1 of 3 go");
    }

    #[test]
    fn the_case_tab_keeps_the_proof_of_at3_in_view() {
        let Some(review) = fixture("pr-47233") else {
            return;
        };
        let github = review.github();
        let tab = case_tab(&review.panel_state(&github), "AT3").expect("the case tab of AT3");
        assert_eq!(tab.meta, "2 of 2 runs failed · High priority");
        let files: Vec<(&str, &str)> = tab
            .evidence
            .iter()
            .map(|file| (file.name.as_str(), file.note.as_str()))
            .collect();
        assert_eq!(
            files,
            [
                ("AT3.txt", "run 1 · FAIL"),
                ("AT3-run2.txt", "run 2 · FAIL"),
                ("AT3-isolate-1.txt", "isolation"),
            ]
        );
        assert!(tab.evidence.iter().all(|file| file.absolute.is_file()));
        let failing = tab.failing_lines.as_ref().expect("the failing lines of AT3.txt");
        assert_eq!(failing.file, "AT3.txt");
        assert_eq!(failing.lines.len(), 3);
        assert_eq!(
            tab.precondition,
            "Clean shell, Node 26. A script in the scratchpad imports the harness by absolute path."
        );
        assert!(tab.covers.starts_with("J1, R4, B7"));
    }

    #[test]
    fn your_text_wins_and_reset_brings_back_the_test_text() {
        let Some(review) = fixture("pr-46664") else {
            return;
        };
        let github = review.github();
        let mut state = review.panel_state(&github);
        let (_, results) = state.manual_results.clone().expect("results");
        let at5 = results.cases.iter().find(|case| case.id == "AT5").expect("AT5");
        let case = crate::review_send::manual_case_with_copies(at5, Path::new("/nowhere"), Path::new("/nowhere"));
        let round = state.rounds.last_mut().expect("round 1");
        crate::review_round::edit_case(round, &case, |item| {
            item.set_case_field(CaseField::Observed, "The UI part works.".into());
            item.set_case_field(CaseField::WhyItFails, "Only when it was the last collection.".into());
            item.set_caption(Path::new("evidence/AT5-2-broken-chip.jpg"), "The chip warns after the delete".into());
        });

        let tab = case_tab(&state, "AT5").expect("the case tab of AT5");
        assert!(tab.edited);
        let observed = case_field(&tab, CaseField::Observed);
        assert_eq!((observed.text.as_str(), observed.yours), ("The UI part works.", true));
        assert!(!case_field(&tab, CaseField::Expected).yours);
        let chip = &tab.shots[1];
        assert_eq!((chip.caption.as_str(), chip.caption_yours), ("The chip warns after the delete", true));
        let row = draft_sections(&state)
            .sections
            .into_iter()
            .flat_map(|section| section.rows)
            .find(|row| row.key == "manual:AT5")
            .expect("AT5 in the dock");
        assert!(row.edited);
        assert_eq!(row.detail, "Only when it was the last collection", "the dock shows your text");

        let round = state.rounds.last_mut().expect("round 1");
        crate::review_round::edit_case(round, &case, |item| item.reset_case_text());
        let tab = case_tab(&state, "AT5").expect("the case tab of AT5");
        assert!(!tab.edited);
        assert!(tab.fields.iter().all(|field| !field.yours));
        assert!(case_field(&tab, CaseField::Observed).text.starts_with("Rename shows the new name"));
        assert_eq!(tab.shots[1].caption, "Broken chip");
    }

    fn finding_row(state: &PanelState, key: &str) -> DraftRow {
        draft_sections(state)
            .sections
            .into_iter()
            .flat_map(|section| section.rows)
            .find(|row| row.key == key)
            .expect("the finding row")
    }

    #[test]
    fn finding_1_of_pr_47233_goes_inline_on_its_four_lines() {
        let Some(review) = fixture("pr-47233") else {
            return;
        };
        let github = review.github();
        let state = review.panel_state(&github);
        let edit = finding_edit(&state, "agent:br-01").expect("finding 1");
        assert_eq!(edit.number, 1);
        assert_eq!(edit.severity.as_deref(), Some("High"));
        assert_eq!(
            edit.path.as_deref(),
            Some(".agents/skills/context-mcp-qa/scripts/harness.mjs")
        );
        assert_eq!(edit.lines, Some((161, 164)));
        assert_eq!(edit.placement(), "Goes inline on harness.mjs:161–164");
        assert_eq!(
            edit.title,
            "setMcpAccess(true) reads GET /rest/mcp/api-key on every call"
        );
        assert!(edit.body.starts_with("`setMcpAccess(true)` reads"));
        assert_eq!(edit.body, edit.agent_text);
        assert!(!edit.edited);
        assert_eq!(edit.words_line(), "156 words");
        assert_eq!(
            finding_row(&state, "agent:br-01").detail,
            "harness.mjs:161–164"
        );
        assert_eq!(
            finding_edit(&state, "agent:gr-02").map(|edit| edit.number),
            Some(3)
        );
        assert!(finding_edit(&state, "manual:AT5").is_none());
    }

    #[test]
    fn your_text_and_lines_of_a_finding_show_in_its_tab_and_in_the_dock() {
        let Some(review) = fixture("pr-47233") else {
            return;
        };
        let github = review.github();
        let mut state = review.panel_state(&github);
        let finding = state
            .agent_saved
            .as_ref()
            .unwrap()
            .findings
            .iter()
            .find(|finding| finding.id == "br-01")
            .unwrap();
        let mut item = crate::findings::draft_item(finding);
        item.include = false;
        let round = state.rounds.last_mut().unwrap();
        round.add(item);
        round.edit_item(
            "agent:br-01",
            Some("MCP off and on stores the redacted API key".into()),
            "Fetch the key once.".into(),
        );
        round.set_lines("agent:br-01", Some((161, 166)));

        let edit = finding_edit(&state, "agent:br-01").unwrap();
        assert!(edit.edited);
        assert_eq!(edit.title, "MCP off and on stores the redacted API key");
        assert_eq!(edit.body, "Fetch the key once.");
        assert!(edit.agent_text.starts_with("`setMcpAccess(true)` reads"));
        assert_eq!(edit.words_line(), "156 words, yours has 4");
        assert_eq!(edit.placement(), "Goes inline on harness.mjs:161–166");
        let row = finding_row(&state, "agent:br-01");
        assert_eq!(
            (
                row.title.as_str(),
                row.detail.as_str(),
                row.edited,
                row.ticked
            ),
            (
                "MCP off and on stores the redacted API key",
                "harness.mjs:161–166",
                true,
                false
            )
        );

        state
            .rounds
            .last_mut()
            .unwrap()
            .set_lines("agent:br-01", None);
        let edit = finding_edit(&state, "agent:br-01").unwrap();
        assert_eq!(edit.lines, None);
        assert_eq!(edit.placement(), "Goes in the review body");
        assert_eq!(finding_row(&state, "agent:br-01").detail, "Review body");
    }

    fn open_round(state: &mut PanelState) -> &mut crate::review_round::Round {
        if state.rounds.last().is_none_or(|round| !round.is_open()) {
            state.rounds.push(crate::review_round::Round::new(47233, 1, "head"));
        }
        state.rounds.last_mut().expect("an open round")
    }

    #[test]
    fn an_added_comment_shows_in_your_comments_and_waits_for_its_title() {
        let Some(review) = fixture("pr-47233") else {
            return;
        };
        let github = review.github();
        let mut state = review.panel_state(&github);
        let round = open_round(&mut state);
        let comment = crate::review_round::new_comment(round, None);
        round.items.push(comment);

        let draft = draft_sections(&state);
        assert_eq!(draft.count, "5 of 8 in draft", "no title: not in the draft");
        let yours = section(&draft, DraftSectionKind::YourComments);
        assert_eq!(yours.meta, "0");
        assert_eq!(
            row_texts(yours),
            vec![("New comment", "Not in the draft until it has a title", None, false)]
        );
        assert!(!yours.rows[0].tickable);

        let edit = finding_edit(&state, "you:new-1").expect("the tab of the new comment");
        assert!(edit.own && edit.waits_for_title());
        assert_eq!(edit.tab_title(), "New comment");
        assert_eq!((edit.title.as_str(), edit.body.as_str()), ("", ""));
        assert_eq!(edit.placement(), "Goes in the review body");

        open_round(&mut state).set_comment_text(
            "you:new-1",
            "Why a second MCP client?".into(),
            "The harness has one already.".into(),
        );
        let draft = draft_sections(&state);
        assert_eq!(draft.count, "6 of 9 in draft");
        let yours = section(&draft, DraftSectionKind::YourComments);
        assert_eq!(yours.meta, "1 of 1");
        assert_eq!(
            row_texts(yours),
            vec![("Why a second MCP client?", "Review body", None, true)]
        );
        let edit = finding_edit(&state, "you:new-1").expect("the tab of the comment");
        assert!(!edit.waits_for_title());
        assert_eq!(edit.tab_title(), "Why a second MCP client?");
    }

    #[test]
    fn an_added_inline_comment_goes_inline_once_it_has_lines() {
        let Some(review) = fixture("pr-47233") else {
            return;
        };
        let github = review.github();
        let mut state = review.panel_state(&github);
        let round = open_round(&mut state);
        let comment = crate::review_round::new_comment(round, Some("packages/testing/harness.mjs".into()));
        round.items.push(comment);
        round.set_comment_text("you:new-1", "Close the client".into(), String::new());
        let edit = finding_edit(&state, "you:new-1").expect("the tab");
        assert_eq!(edit.placement(), "Goes in the review body");
        open_round(&mut state).set_lines("you:new-1", Some((12, 14)));
        let edit = finding_edit(&state, "you:new-1").expect("the tab");
        assert_eq!(edit.placement(), "Goes inline on harness.mjs:12–14");
        let draft = draft_sections(&state);
        let yours = section(&draft, DraftSectionKind::YourComments);
        assert_eq!(yours.rows[0].detail, "harness.mjs:12–14");
    }

    #[test]
    fn an_added_case_shows_in_acceptance_cases_and_waits_for_its_title() {
        let Some(review) = fixture("pr-47233") else {
            return;
        };
        let github = review.github();
        let mut state = review.panel_state(&github);
        let (_, results) = state.manual_results.as_mut().expect("results");
        let case = crate::manual_test_view::new_your_case(results, crate::manual_test_view::CaseKind::Screenshot);
        results.cases.push(case);

        let tab = case_tab(&state, "Y1").expect("the tab of the new case");
        assert!(tab.own && tab.waits_for_title);
        assert_eq!(tab.tab_title, "Y1 · New case");
        assert_eq!(tab.tag, None);
        assert!(tab.fields.iter().all(|field| field.text.is_empty() && !field.yours));
        assert!(tab.shots.is_empty());

        let draft = draft_sections(&state);
        assert_eq!(draft.count, "5 of 8 in draft");
        let cases = section(&draft, DraftSectionKind::AcceptanceCases);
        assert_eq!(cases.meta, "5 of 5");
        let row = cases.rows.last().expect("the new case");
        assert_eq!(
            (row.title.as_str(), row.detail.as_str(), row.ticked, row.tickable),
            ("Y1 · New case", "Not in the draft until it has a title", false, false)
        );

        let (_, results) = state.manual_results.as_mut().expect("results");
        let case = results.cases.iter_mut().find(|case| case.id == "Y1").expect("Y1");
        case.title = "The banner hides the Save button".into();
        case.include = true;
        let tab = case_tab(&state, "Y1").expect("the tab");
        assert!(!tab.waits_for_title);
        assert_eq!(tab.tab_title, "Y1 · The banner hides the Save…");
        let draft = draft_sections(&state);
        assert_eq!(draft.count, "6 of 9 in draft");
        let cases = section(&draft, DraftSectionKind::AcceptanceCases);
        assert_eq!(cases.rows.last().map(|row| row.title.as_str()), Some("Y1 · The banner hides the Save button"));
    }

    #[test]
    fn the_footer_of_pr_47233_sends_a_github_review_as_one_of_three_events() {
        let Some(review) = fixture("pr-47233") else {
            return;
        };
        let github = review.github();
        let state = review.panel_state(&github);
        assert_eq!(
            draft_footer(&state, false),
            Some(DraftFooter {
                destination: Destination::GitHub,
                events: vec![Decision::Comment, Decision::Approve, Decision::RequestChanges],
                event: Decision::RequestChanges,
                primary: "Submit review",
                save_pending: true,
                approve_only: false,
            })
        );
        assert_eq!(draft_footer(&state, true).map(|footer| footer.primary), Some("Sending…"));
        assert_eq!(draft_footer(&PanelState::default(), false), None);
    }

    #[test]
    fn the_footer_offers_only_comment_on_your_own_pr() {
        let Some(review) = fixture("pr-47233") else {
            return;
        };
        let github = review.github();
        github.set_login("scdekov");
        let mut state = review.panel_state(&github);
        if let Some(round) = state.rounds.last_mut() {
            round.destination = Some(Destination::GitHub);
        }
        let footer = draft_footer(&state, false).expect("the footer");
        assert_eq!(footer.events, vec![Decision::Comment]);
        assert_eq!(footer.event, Decision::Comment);
    }

    #[test]
    fn with_coding_agent_the_footer_sends_to_the_agent_with_no_event() {
        let Some(review) = fixture("pr-47233") else {
            return;
        };
        let github = review.github();
        let mut state = review.panel_state(&github);
        if let Some(round) = state.rounds.last_mut() {
            round.destination = Some(Destination::Agent);
        }
        let footer = draft_footer(&state, false).expect("the footer");
        assert_eq!(footer.destination, Destination::Agent);
        assert!(footer.events.is_empty());
        assert_eq!(footer.primary, "Send to agent");
        assert!(!footer.save_pending);
    }

    #[test]
    fn a_pending_review_submits_from_the_footer() {
        let Some(review) = fixture("pr-47233") else {
            return;
        };
        let github = review.github();
        let mut state = review.panel_state(&github);
        if let Some(round) = state.rounds.last_mut() {
            round.state = crate::review_round::RoundState::Pending;
        }
        let footer = draft_footer(&state, false).expect("the footer");
        assert_eq!(footer.primary, "Submit review");
        assert!(!footer.save_pending);
    }

    fn utc() -> chrono::FixedOffset {
        chrono::FixedOffset::east_opt(0).expect("UTC")
    }

    /// PR 47233 with br-01 ticked, so the draft holds 6 of 8 items.
    fn pr_47233_with_br_01() -> Option<PanelState> {
        let review = fixture("pr-47233")?;
        let github = review.github();
        let mut state = review.panel_state(&github);
        let finding = state
            .agent_saved
            .as_ref()
            .and_then(|saved| saved.findings.iter().find(|finding| finding.id == "br-01"))
            .map(crate::findings::draft_item)
            .expect("finding br-01");
        open_round(&mut state).add(finding);
        Some(state)
    }

    /// Marks the open round as gone out at 3:12 PM, at the PR head.
    fn send(state: &mut PanelState, destination: Destination) {
        let head = state.pr.as_ref().map(|pr| pr.head_ref_oid.clone()).unwrap_or_default();
        let round = state.rounds.last_mut().expect("the open round");
        round.state = crate::review_round::RoundState::Sent;
        round.destination = Some(destination);
        round.sent.at = "2026-12-15T15:12:40Z".to_string();
        round.sent.head = head;
        match destination {
            Destination::GitHub => {
                round.sent.decision = Some(Decision::RequestChanges);
                round.sent.review_url = "https://github.com/n8n-io/n8n/pull/47233#pullrequestreview-1".to_string();
            }
            Destination::Agent => {
                round.sent.thread = "Fix".to_string();
                round.sent.thread_id = "fa4e0000-0000-4000-8000-000000000001".to_string();
            }
        }
    }

    #[test]
    fn before_posting_the_band_is_yellow_with_not_posted_the_round_and_the_count() {
        let Some(state) = pr_47233_with_br_01() else {
            return;
        };
        assert_eq!(
            dock_band(&state, &utc()),
            Some(DockBand {
                tone: BandTone::Attention,
                title: "Needs your attention",
                line: "Not posted · round 1 · 6 of 8 in draft".to_string(),
                link: None,
            })
        );
        assert!(!draft_sections(&state).read_only);
        assert_eq!(dock_band(&PanelState::default(), &utc()), None);
    }

    #[test]
    fn after_posting_to_github_the_band_is_green_with_the_event_the_time_and_a_link() {
        let Some(mut state) = pr_47233_with_br_01() else {
            return;
        };
        send(&mut state, Destination::GitHub);
        assert_eq!(
            dock_band(&state, &utc()),
            Some(DockBand {
                tone: BandTone::Done,
                title: "Posted to GitHub",
                line: "Request changes · round 1 · 6 items · 3:12 PM".to_string(),
                link: Some(BandLink::GitHubReview(
                    "https://github.com/n8n-io/n8n/pull/47233#pullrequestreview-1".to_string()
                )),
            })
        );
        let draft = draft_sections(&state);
        assert!(draft.read_only);
        assert_eq!(draft.line, "Your review · round 1");
        assert_eq!(draft.count, "6 of 8 posted");
        assert_eq!(section(&draft, DraftSectionKind::Findings).meta, "1 of 3");
        assert_eq!(section(&draft, DraftSectionKind::AcceptanceCases).meta, "5 of 5", "the posted cases stay listed");
        assert_eq!(draft_footer(&state, false), None, "nothing more to send");
    }

    #[test]
    fn after_sending_to_the_agent_the_band_is_green_with_a_link_to_the_agent_thread() {
        let Some(mut state) = pr_47233_with_br_01() else {
            return;
        };
        send(&mut state, Destination::Agent);
        assert_eq!(
            dock_band(&state, &utc()),
            Some(DockBand {
                tone: BandTone::Done,
                title: "Sent to coding agent",
                line: "Round 1 · 6 items · 3:12 PM".to_string(),
                link: Some(BandLink::AgentThread("fa4e0000-0000-4000-8000-000000000001".to_string())),
            })
        );
        let draft = draft_sections(&state);
        assert!(draft.read_only);
        assert_eq!(draft.count, "6 of 8 sent");
        assert_eq!(draft_footer(&state, false), None);
    }

    #[test]
    fn new_commits_after_posting_open_the_next_round() {
        let Some(mut state) = pr_47233_with_br_01() else {
            return;
        };
        send(&mut state, Destination::GitHub);
        if let Some(pr) = state.pr.as_mut() {
            pr.head_ref_oid = "a-newer-commit".to_string();
        }
        let band = dock_band(&state, &utc()).expect("the band");
        assert_eq!(band.tone, BandTone::Attention);
        assert!(band.line.starts_with("Not posted · round 2 · "), "{}", band.line);
        assert!(!draft_sections(&state).read_only);
        assert!(draft_footer(&state, false).is_some());
    }

    fn guide_of(target: &str) -> Option<(FixtureReview, GuideOverview)> {
        let review = fixture(target)?;
        let github = review.github();
        let overview = guide_overview(&review.panel_state(&github)).expect("the guide overview");
        Some((review, overview))
    }

    fn part<'a>(visual: &'a GuideVisual, id: &str) -> &'a GuidePart {
        visual
            .parts
            .iter()
            .find(|part| part.id == id)
            .unwrap_or_else(|| panic!("no part {id}"))
    }

    fn row_ids(visual: &GuideVisual) -> Vec<(Layer, Vec<&str>)> {
        visual
            .rows
            .iter()
            .map(|row| (row.layer, row.parts.iter().map(|ix| visual.parts[*ix].id.as_str()).collect()))
            .collect()
    }

    #[test]
    fn the_map_of_pr_47233_puts_the_tooling_above_the_product_routes_it_uses() {
        let Some((_review, overview)) = guide_of("pr-47233") else {
            return;
        };
        let visual = overview.visual.expect("the guide has its diagram as data");
        assert_eq!(
            row_ids(&visual),
            vec![
                (Layer::RepoTooling, vec!["plugin-link", "skill", "harness", "smoke"]),
                (Layer::EditorUi, vec![]),
                (Layer::Api, vec!["owner-setup", "mcp-settings", "oauth-consent", "mcp-endpoint"]),
                (Layer::Services, vec!["mcp-api-key-service", "cli-deps"]),
                (Layer::Engine, vec![]),
                (Layer::Database, vec![]),
            ]
        );
        let parts: Vec<(&str, PartKind, Option<usize>, Option<u32>)> = visual
            .parts
            .iter()
            .map(|part| (part.id.as_str(), part.kind, part.chapter, part.added))
            .collect();
        assert_eq!(
            &parts[..5],
            &[
                ("plugin-link", PartKind::New, Some(1), Some(1)),
                ("skill", PartKind::New, Some(1), Some(93)),
                ("harness", PartKind::New, Some(2), Some(480)),
                ("smoke", PartKind::New, Some(3), Some(123)),
                ("owner-setup", PartKind::Used, None, None),
            ]
        );
        assert!(visual.summary.as_deref().is_some_and(|summary| summary.starts_with("All new code sits in Repo tooling")));
        assert!(visual.product_unchanged());
        assert_eq!(part(&visual, "harness").path, ".agents/skills/context-mcp-qa/scripts/");
        assert_eq!(
            visual.legend,
            vec![
                LegendEntry::Mark(PartKind::New),
                LegendEntry::Mark(PartKind::Used),
                LegendEntry::Link(LinkKind::Flow),
                LegendEntry::Link(LinkKind::InternalRoute),
            ]
        );
    }

    #[test]
    fn the_harness_calls_three_route_areas_over_internal_routes() {
        let Some((_review, overview)) = guide_of("pr-47233") else {
            return;
        };
        let visual = overview.visual.expect("the visual");
        let links: Vec<(&str, &str, LinkKind, usize)> = visual
            .links
            .iter()
            .map(|link| {
                (
                    visual.parts[link.from].id.as_str(),
                    visual.parts[link.to].id.as_str(),
                    link.kind,
                    link.internal_routes.len(),
                )
            })
            .collect();
        assert_eq!(
            links,
            vec![
                ("smoke", "harness", LinkKind::Flow, 0),
                ("harness", "owner-setup", LinkKind::InternalRoute, 1),
                ("harness", "mcp-settings", LinkKind::InternalRoute, 3),
                ("harness", "oauth-consent", LinkKind::InternalRoute, 1),
                ("harness", "mcp-endpoint", LinkKind::Flow, 0),
                ("mcp-settings", "mcp-api-key-service", LinkKind::Flow, 0),
            ]
        );
    }

    #[test]
    fn the_findings_and_failed_cases_show_on_the_part_they_hit() {
        let Some((_review, overview)) = guide_of("pr-47233") else {
            return;
        };
        let visual = overview.visual.expect("the visual");
        assert_eq!(part(&visual, "harness").problems, vec!["3 High findings", "4 failed cases"]);
        // AT3 failed on SKILL.md; its finding is Low, so no finding shows.
        assert_eq!(part(&visual, "skill").problems, vec!["1 failed case"]);
        assert!(part(&visual, "smoke").problems.is_empty());
        assert!(part(&visual, "owner-setup").problems.is_empty());
    }

    #[test]
    fn pointing_at_chapter_2_lights_the_harness_and_its_links() {
        let Some((_review, overview)) = guide_of("pr-47233") else {
            return;
        };
        let visual = overview.visual.expect("the visual");
        let pointed: Vec<&str> = visual
            .parts_of_chapter(2)
            .into_iter()
            .map(|ix| visual.parts[ix].id.as_str())
            .collect();
        assert_eq!(pointed, vec!["harness"]);
        let lit = visual.links.iter().filter(|link| visual.link_is_pointed(link, Some(2))).count();
        assert_eq!(lit, 5, "every link but the one from the settings to the key service");
        assert!(!visual.links.iter().any(|link| visual.link_is_pointed(link, None)));
    }

    #[test]
    fn each_path_rule_puts_a_file_on_its_row() {
        let cases = [
            (".agents/skills/context-mcp-qa/SKILL.md", Layer::RepoTooling),
            (".claude/plugins/n8n/skills/context-mcp-qa", Layer::RepoTooling),
            (".github/workflows/ci.yml", Layer::RepoTooling),
            ("scripts/build.mjs", Layer::RepoTooling),
            ("package.json", Layer::RepoTooling),
            ("packages/frontend/editor-ui/src/components/WorkflowCard.vue", Layer::EditorUi),
            ("packages/frontend/@n8n/design-system/src/components/N8nButton.vue", Layer::EditorUi),
            ("packages/frontend/editor-ui/src/stores/workflows.store.ts", Layer::EditorUi),
            ("packages/cli/src/controllers/owner.controller.ts", Layer::Api),
            ("packages/cli/src/modules/mcp/mcp.controller.ts", Layer::Api),
            ("packages/cli/src/public-api/v1/handlers/workflows/workflows.handler.ts", Layer::Api),
            ("packages/@n8n/api-types/src/dto/workflows/update-workflow.dto.ts", Layer::Api),
            ("packages/cli/src/workflows/dto/create-workflow.dto.ts", Layer::Api),
            ("packages/cli/src/modules/mcp/tools/search-workflows.tool.ts", Layer::Api),
            ("packages/cli/src/workflows/workflow.service.ts", Layer::Services),
            ("packages/cli/src/modules/mcp/mcp-api-key.service.ts", Layer::Services),
            ("packages/@n8n/config/src/index.ts", Layer::Services),
            ("packages/core/src/execution-engine/workflow-execute.ts", Layer::Engine),
            ("packages/workflow/src/workflow.ts", Layer::Engine),
            ("packages/nodes-base/nodes/Slack/Slack.node.ts", Layer::Engine),
            ("packages/@n8n/nodes-langchain/nodes/agents/Agent.node.ts", Layer::Engine),
            ("packages/@n8n/task-runner/src/runner.ts", Layer::Engine),
            ("packages/@n8n/db/src/entities/workflow-entity.ts", Layer::Database),
            ("packages/cli/src/databases/repositories/workflow.repository.ts", Layer::Database),
            ("packages/@n8n/db/src/migrations/common/1700000000000-AddColumn.ts", Layer::Database),
        ];
        for (path, layer) in cases {
            assert_eq!(Layer::of_path(path), layer, "{path}");
        }
    }

    #[test]
    fn where_two_rules_overlap_the_first_in_the_skills_order_wins() {
        // Database before API: a migrations folder inside a controllers folder.
        assert_eq!(Layer::of_path("packages/cli/src/databases/migrations/1700-Mcp.ts"), Layer::Database);
        assert_eq!(Layer::of_path("packages/cli/src/controllers/migrations/run.ts"), Layer::Database);
        // API before editor UI: a DTO folder in the frontend.
        assert_eq!(Layer::of_path("packages/frontend/editor-ui/src/dto/workflow.dto.ts"), Layer::Api);
        // API before services: api-types is under @n8n and is not a service.
        assert_eq!(Layer::of_path("packages/@n8n/api-types/src/index.ts"), Layer::Api);
        // API before engine: a controller in packages/core.
        assert_eq!(Layer::of_path("packages/core/src/binary-data/binary-data.controller.ts"), Layer::Api);
        // Repo tooling first: a migrations folder outside packages/.
        assert_eq!(Layer::of_path("scripts/migrations/run.mjs"), Layer::RepoTooling);
    }

    /// A made-up product PR, as board B4c: "Let MCP search respect availableInMCP".
    fn example_product_guide() -> crate::guide::Diagram {
        serde_json::from_value(serde_json::json!({
            "summary": "The change runs from the workflow settings modal to the database.",
            "parts": [
                { "id": "modal", "label": "Workflow settings modal", "kind": "changed",
                  "files": ["packages/frontend/editor-ui/src/components/WorkflowSettings.vue"] },
                { "id": "badge", "label": "MCP badge on workflow card", "kind": "new",
                  "files": ["packages/frontend/editor-ui/src/components/WorkflowCard.vue"], "chapter": 1 },
                { "id": "tool", "label": "search_workflows tool", "kind": "changed",
                  "path": "modules/mcp/tools/",
                  "files": ["packages/cli/src/modules/mcp/tools/search-workflows.tool.ts"], "chapter": 2 },
                { "id": "dto", "label": "Workflow settings DTO", "kind": "changed",
                  "files": ["packages/@n8n/api-types/src/dto/workflow-settings.dto.ts"] },
                { "id": "public-api", "label": "Public API workflows", "kind": "affected", "layer": "api" },
                { "id": "check", "label": "isWorkflowAvailableInMCP", "kind": "removed",
                  "files": ["packages/cli/src/modules/mcp/mcp.utils.ts"], "chapter": 2 },
                { "id": "service", "label": "Workflow service", "kind": "affected",
                  "files": ["packages/cli/src/workflows/workflow.service.ts"] },
                { "id": "migration", "label": "Backfill migration", "kind": "new",
                  "files": ["packages/@n8n/db/src/migrations/common/1797-Backfill.ts"], "chapter": 3 },
                { "id": "entity", "label": "WorkflowEntity.settings", "kind": "existing", "layer": "database" },
                { "id": "runner", "label": "Some helper", "kind": "later" },
                { "id": "loose", "label": "No file, no layer", "kind": "used" }
            ],
            "links": [
                { "from": "modal", "to": "tool" },
                { "from": "modal", "to": "dto", "kind": "flow" },
                { "from": "dto", "to": "service", "kind": "affects" },
                { "from": "public-api", "to": "service", "kind": "affects" },
                { "from": "service", "to": "entity", "kind": "affects" },
                { "from": "tool", "to": "public-api", "kind": "affects", "internalRoutes": ["/rest/workflows"] },
                { "from": "tool", "to": "nowhere" }
            ]
        }))
        .expect("the example guide")
    }

    #[test]
    fn a_product_pr_shows_every_mark_on_its_rows_and_only_the_legend_it_uses() {
        let visual = guide_visual(&PanelState::default(), &example_product_guide());
        assert_eq!(
            row_ids(&visual),
            vec![
                (Layer::RepoTooling, vec![]),
                (Layer::EditorUi, vec!["modal", "badge"]),
                (Layer::Api, vec!["tool", "dto", "public-api"]),
                (Layer::Services, vec!["check", "service", "runner", "loose"]),
                (Layer::Engine, vec![]),
                (Layer::Database, vec!["migration", "entity"]),
            ],
            "a part with no file and no layer goes to Services"
        );
        let kinds: Vec<PartKind> = visual.parts.iter().map(|part| part.kind).collect();
        assert_eq!(
            kinds,
            vec![
                PartKind::Changed,
                PartKind::New,
                PartKind::Changed,
                PartKind::Changed,
                PartKind::Affected,
                PartKind::Removed,
                PartKind::Affected,
                PartKind::New,
                PartKind::Used,
                PartKind::New,
                PartKind::Used,
            ],
            "existing reads as used and later as new"
        );
        assert_eq!(part(&visual, "modal").path, "frontend/editor-ui/src/components/");
        assert_eq!(part(&visual, "tool").path, "modules/mcp/tools/");
        assert_eq!(part(&visual, "public-api").path, "");
        let folded: Vec<Layer> =
            visual.rows.iter().filter(|row| row.parts.is_empty()).map(|row| row.layer).collect();
        assert_eq!(folded, vec![Layer::RepoTooling, Layer::Engine]);
        assert!(!visual.product_unchanged());

        let links: Vec<(&str, &str, LinkKind)> = visual
            .links
            .iter()
            .map(|link| (visual.parts[link.from].id.as_str(), visual.parts[link.to].id.as_str(), link.kind))
            .collect();
        assert_eq!(
            links,
            vec![
                ("modal", "tool", LinkKind::Flow),
                ("modal", "dto", LinkKind::Flow),
                ("dto", "service", LinkKind::Affects),
                ("public-api", "service", LinkKind::Affects),
                ("service", "entity", LinkKind::Affects),
                ("tool", "public-api", LinkKind::InternalRoute),
            ],
            "a link to a part that does not exist is left out"
        );
        assert_eq!(
            visual.legend,
            vec![
                LegendEntry::Mark(PartKind::New),
                LegendEntry::Mark(PartKind::Changed),
                LegendEntry::Mark(PartKind::Removed),
                LegendEntry::Mark(PartKind::Affected),
                LegendEntry::Mark(PartKind::Used),
                LegendEntry::Link(LinkKind::Flow),
                LegendEntry::Link(LinkKind::Affects),
                LegendEntry::Link(LinkKind::InternalRoute),
            ]
        );
        let lit: Vec<&str> =
            visual.parts_of_chapter(2).into_iter().map(|ix| visual.parts[ix].id.as_str()).collect();
        assert_eq!(lit, vec!["tool", "check"]);
    }

    #[test]
    fn a_tooling_only_map_folds_the_untouched_product_rows() {
        let diagram: crate::guide::Diagram = serde_json::from_value(serde_json::json!({
            "parts": [{ "id": "ci", "label": "CI job", "kind": "changed", "files": [".github/workflows/ci.yml"] }]
        }))
        .expect("the diagram");
        let visual = guide_visual(&PanelState::default(), &diagram);
        assert_eq!(visual.summary, None);
        assert!(visual.product_unchanged());
        assert_eq!(visual.rows.iter().filter(|row| row.parts.is_empty()).count(), 5);
        assert_eq!(part(&visual, "ci").path, ".github/workflows/");
        assert_eq!(visual.legend, vec![LegendEntry::Mark(PartKind::Changed)]);
    }

    #[test]
    fn the_guide_tab_of_pr_47233_shows_its_facts_and_its_chapters_as_a_reading_path() {
        let Some((_review, overview)) = guide_of("pr-47233") else {
            return;
        };
        assert_eq!(overview.title, "Add MCP exploratory QA skill and harness");
        assert_eq!(overview.meta, "4 files · +697");
        assert_eq!(overview.status, "Ready: 3 chapters");
        assert_eq!(overview.read, "0 of 3 read");
        assert_eq!(overview.notes, "0 notes");
        let facts: Vec<(&str, bool)> = overview.facts.iter().map(|fact| (fact.label, fact.warns)).collect();
        assert_eq!(facts, vec![("What it adds", false), ("Look closely", true), ("Not changed", false)]);
        assert!(overview.facts[0].text.starts_with("The PR adds the `n8n:context-mcp-qa` skill"));
        assert!(!overview.facts[0].text.contains("No product code"));
        assert_eq!(
            overview.facts[1].text,
            "harness.mjs calls 5 internal routes of Owner setup, MCP settings and key and OAuth consent that are not a public contract."
        );
        assert_eq!(
            overview.facts[2].text,
            "No product code changes: the four files are agent tooling outside any package."
        );

        let chapters: Vec<(usize, &str, &str, Vec<String>, bool)> = overview
            .chapters
            .iter()
            .map(|chapter| {
                (chapter.number, chapter.title.as_str(), chapter.files.as_str(), chapter.problems.clone(), chapter.start_here)
            })
            .collect();
        assert_eq!(
            chapters,
            vec![
                (1, "The skill and its plugin link", "SKILL.md +93 · context-mcp-qa +1", vec!["1 failed case".to_string()], true),
                (2, "The harness", "harness.mjs +480", vec!["3 High findings".to_string(), "4 failed cases".to_string()], false),
                (3, "The smoke check", "smoke.mjs +123", vec![], false),
            ]
        );
        assert!(overview.chapters[0].summary.starts_with("The skill tells the agent how to scope"));
        assert!(!overview.chapters[1].summary.contains('`'));
        assert_eq!(overview.next, (0, "Start with chapter 1".to_string()));
    }

    #[test]
    fn a_read_chapter_moves_the_main_button_to_the_next_one() {
        let Some(review) = fixture("pr-47233") else {
            return;
        };
        let github = review.github();
        let mut state = review.panel_state(&github);
        let guide = state.guide.as_mut().expect("the guide");
        guide.envelope.reviewed = vec![true, false, false];
        let overview = guide_overview(&state).expect("the overview");
        assert_eq!(overview.read, "1 of 3 read");
        assert!(overview.chapters[0].read);
        assert_eq!(overview.next, (1, "Continue with chapter 2".to_string()));

        state.guide.as_mut().expect("the guide").envelope.reviewed = vec![true, true, true];
        let overview = guide_overview(&state).expect("the overview");
        assert_eq!(overview.status, "Done: 3 chapters");
        assert_eq!(overview.next, (0, "Read chapter 1 again".to_string()));
    }

    #[test]
    fn a_guide_without_a_diagram_has_no_visual_and_a_worktree_without_a_guide_has_no_tab() {
        let Some(review) = fixture("pr-47233") else {
            return;
        };
        let github = review.github();
        let mut state = review.panel_state(&github);
        // A guide written before the skill wrote its diagram as data.
        state.guide.as_mut().expect("the guide").envelope.guide.diagram = None;
        let overview = guide_overview(&state).expect("the guide of PR 47233");
        assert_eq!(overview.visual, None);
        assert_eq!(overview.facts.len(), 3);
        assert_eq!(guide_overview(&PanelState::default()), None);
    }

    #[test]
    fn the_pr_title_loses_its_conventional_prefix() {
        assert_eq!(plain_title("PR #47233: chore: Add MCP harness"), "Add MCP harness");
        assert_eq!(plain_title("feat(core): Serve files"), "Serve files");
        assert_eq!(plain_title("Fix the crash: in the panel"), "Fix the crash: in the panel");
    }

    /// PR 47233 as if its reviews found nothing (see `with_nothing_found`).
    fn pr_47233_with_nothing_found() -> Option<PanelState> {
        let review = fixture("pr-47233")?
            .with_nothing_found()
            .expect("change the fixture");
        let github = review.github();
        Some(review.panel_state(&github))
    }

    /// PR 47233 right after Start review: its three threads run, nothing
    /// is written yet.
    fn pr_47233_with_reviews_running() -> Option<PanelState> {
        let review = fixture("pr-47233")?
            .with_reviews_running()
            .expect("start the reviews");
        let github = review.github();
        Some(review.panel_state(&github))
    }

    fn running_step(state: &PanelState, action: ReviewAction) -> String {
        state.review_rows[&action]
            .steps
            .iter()
            .find(|step| step.state == StepState::Running)
            .map(|step| step.label.to_string())
            .expect("a running step")
    }

    #[test]
    fn the_dock_of_a_branch_with_no_pr_says_there_is_no_pr_to_review() {
        let state = PanelState {
            roots: vec![std::path::PathBuf::from("/worktrees/n8n")],
            branch: Some("master".to_string()),
            ..PanelState::default()
        };
        assert_eq!(
            dock_empty(&state),
            Some(EmptyView {
                tone: EmptyTone::NotStarted,
                title: "No PR to review".to_string(),
                text: "The dock holds your GitHub review of a PR. A spec review opens in its own tab, beside the agent."
                    .to_string(),
                actions: Vec::new(),
            })
        );
    }

    #[test]
    fn the_dock_of_a_pr_with_no_review_shows_start_review_and_a_gray_band() {
        let Some(review) = without_reviews("pr-47233") else {
            return;
        };
        let github = review.github();
        let state = review.panel_state(&github);
        assert_eq!(
            dock_empty(&state),
            Some(EmptyView {
                tone: EmptyTone::NotStarted,
                title: "No review of this PR yet".to_string(),
                text: "Start review runs the agent review, the acceptance test and the guided review, each in its own thread."
                    .to_string(),
                actions: vec![EmptyAction::StartReview],
            })
        );
        assert_eq!(
            dock_band(&state, &utc()),
            Some(DockBand {
                tone: BandTone::Idle,
                title: "Not started",
                line: "No review of this PR yet".to_string(),
                link: None,
            })
        );
    }

    #[test]
    fn while_the_reviews_run_with_an_empty_draft_the_dock_says_so_and_has_no_send_controls() {
        let Some(state) = pr_47233_with_reviews_running() else {
            return;
        };
        assert_eq!(
            dock_empty(&state),
            Some(EmptyView {
                tone: EmptyTone::Running,
                title: "The reviews are running".to_string(),
                text: "Findings and failed cases come in here as each review ends. The sidebar shows how far each one is. + Add works now: your own comments do not wait."
                    .to_string(),
                actions: Vec::new(),
            })
        );
        assert_eq!(
            dock_band(&state, &utc()),
            Some(DockBand {
                tone: BandTone::Idle,
                title: "Not posted",
                line: "Round 1 · nothing in the draft yet".to_string(),
                link: None,
            })
        );
        assert_eq!(draft_footer(&state, false), None);
        assert_eq!(draft_sections(&state).count, "0 of 0 in draft");
    }

    #[test]
    fn after_reviews_that_found_nothing_the_dock_offers_approve_on_github() {
        let Some(state) = pr_47233_with_nothing_found() else {
            return;
        };
        assert_eq!(
            dock_empty(&state),
            Some(EmptyView {
                tone: EmptyTone::Done,
                title: "Nothing to post".to_string(),
                text: "No High or Critical finding, and all 12 acceptance cases passed. Approve the PR, or add a comment of your own."
                    .to_string(),
                actions: Vec::new(),
            })
        );
        assert_eq!(
            dock_band(&state, &utc()),
            Some(DockBand {
                tone: BandTone::Attention,
                title: "Needs your attention",
                line: "Not posted · round 1 · 0 of 0 in draft".to_string(),
                link: None,
            })
        );
        let footer = draft_footer(&state, false).expect("a footer");
        assert!(footer.approve_only);
        assert_eq!(footer.primary, "Approve on GitHub");
        assert_eq!(footer.event, Decision::Approve);
    }

    #[test]
    fn a_draft_with_items_has_no_dock_empty_state() {
        let Some(review) = fixture("pr-47233") else {
            return;
        };
        let github = review.github();
        assert_eq!(dock_empty(&review.panel_state(&github)), None);
    }

    #[test]
    fn a_comment_of_your_own_ends_the_running_empty_state() {
        let Some(mut state) = pr_47233_with_reviews_running() else {
            return;
        };
        let round = open_round(&mut state);
        let comment = crate::review_round::new_comment(round, None);
        round.add(comment);
        assert_eq!(dock_empty(&state), None);
    }

    #[test]
    fn while_the_agent_review_runs_the_findings_tab_names_the_step_of_its_row() {
        let Some(state) = pr_47233_with_reviews_running() else {
            return;
        };
        let step = running_step(&state, ReviewAction::AgentReview);
        assert_eq!(
            empty_tab(&state, ReviewTab::Findings),
            Some(EmptyTab {
                title: "Findings · PR #47233".to_string(),
                status: TabStatus {
                    tone: EmptyTone::Running,
                    line: format!("Agent review is running: {step}"),
                },
                empty: EmptyView {
                    tone: EmptyTone::Running,
                    title: "No findings yet".to_string(),
                    text: "Findings show here when the verify pass ends.".to_string(),
                    actions: vec![EmptyAction::OpenThread(ReviewAction::AgentReview)],
                },
            })
        );
        assert_eq!(step, "Plan");
    }

    #[test]
    fn a_findings_tab_with_nothing_above_the_floor_is_green() {
        let Some(state) = pr_47233_with_nothing_found() else {
            return;
        };
        assert_eq!(
            empty_tab(&state, ReviewTab::Findings),
            Some(EmptyTab {
                title: "Findings · PR #47233".to_string(),
                status: TabStatus {
                    tone: EmptyTone::Done,
                    line: "Done: no High or Critical findings".to_string(),
                },
                empty: EmptyView {
                    tone: EmptyTone::Done,
                    title: "No High or Critical findings".to_string(),
                    text: "5 Medium and Low findings are below the floor. They are not in the draft."
                        .to_string(),
                    actions: vec![EmptyAction::ShowBelowTheFloor],
                },
            })
        );
    }

    #[test]
    fn while_the_acceptance_test_writes_its_charter_its_tab_has_no_cases_yet() {
        let Some(state) = pr_47233_with_reviews_running() else {
            return;
        };
        let step = running_step(&state, ReviewAction::ManualTest);
        assert_eq!(step, "Charter");
        assert_eq!(
            empty_tab(&state, ReviewTab::AcceptanceTest),
            Some(EmptyTab {
                title: "Acceptance test · pr-47233".to_string(),
                status: TabStatus {
                    tone: EmptyTone::Running,
                    line: "Acceptance test is running: Charter".to_string(),
                },
                empty: EmptyView {
                    tone: EmptyTone::Running,
                    title: "No cases yet".to_string(),
                    text: "The cases show here when the charter is written, and each one fills in as it runs."
                        .to_string(),
                    actions: vec![EmptyAction::OpenThread(ReviewAction::ManualTest)],
                },
            })
        );
    }

    #[test]
    fn an_acceptance_test_where_every_case_passed_says_so_in_green() {
        let Some(state) = pr_47233_with_nothing_found() else {
            return;
        };
        assert_eq!(
            empty_tab(&state, ReviewTab::AcceptanceTest),
            Some(EmptyTab {
                title: "Acceptance test · pr-47233".to_string(),
                status: TabStatus {
                    tone: EmptyTone::Done,
                    line: "Done: 12 passed".to_string(),
                },
                empty: EmptyView {
                    tone: EmptyTone::Done,
                    title: "All 12 cases passed".to_string(),
                    text: "Nothing goes to the acceptance test post. The evidence of each case stays in the list."
                        .to_string(),
                    actions: vec![EmptyAction::ShowTheCases],
                },
            })
        );
    }

    #[test]
    fn while_the_guide_is_written_its_tab_says_so_with_the_thread_and_the_diff() {
        let Some(state) = pr_47233_with_reviews_running() else {
            return;
        };
        let step = running_step(&state, ReviewAction::GuidedReview);
        assert_eq!(
            empty_tab(&state, ReviewTab::Guide),
            Some(EmptyTab {
                title: "Guide · PR #47233".to_string(),
                status: TabStatus {
                    tone: EmptyTone::Running,
                    line: format!("Guided review is running: {step}"),
                },
                empty: EmptyView {
                    tone: EmptyTone::Running,
                    title: "The guide is being written".to_string(),
                    text: "The visual and the chapters show here when the guide is ready.".to_string(),
                    actions: vec![
                        EmptyAction::OpenThread(ReviewAction::GuidedReview),
                        EmptyAction::OpenTheDiff,
                    ],
                },
            })
        );
    }

    #[test]
    fn a_review_with_its_result_has_no_empty_tab() {
        let Some(review) = fixture("pr-47233") else {
            return;
        };
        let github = review.github();
        let state = review.panel_state(&github);
        for tab in [ReviewTab::Findings, ReviewTab::AcceptanceTest, ReviewTab::Guide] {
            assert_eq!(empty_tab(&state, tab), None, "{tab:?}");
        }
    }
}

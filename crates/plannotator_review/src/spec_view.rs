//! The spec review tab: a markdown spec from a Plannotator annotate session,
//! with comments on blocks, answers to `:::question` blocks, the changes
//! since the last round, and Approve or Send feedback.
//!
//! The question cards follow Plannotator's own (`QuestionBlock.tsx`): an
//! eyebrow with a status pill, radio or check rows, an "Other" row, a note
//! on request, and a footer with Add note, Skip and Accept recommended.

use crate::{
    rich_text::render_mermaid,
    session::Session,
    spec_doc::{self, Answer, Question, QuestionKind, SpecBlock, SpecComment},
    spec_store::{self, PreviousComment, SpecRecord},
};
use editor::{Editor, EditorEvent};
use gpui::{
    AnyElement, App, Context, Entity, EventEmitter, FocusHandle, Focusable, FontWeight, Hsla, IntoElement,
    Render, SharedString, Subscription, Task, Window, px,
};
use http_client::{HttpClient, Method};
use markdown::{Markdown, MarkdownElement, MarkdownFont, MarkdownStyle};
use serde::Deserialize;
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::Arc,
};
use theme::ThemeColors;
use ui::{Indicator, SpinnerLabel, TintColor, Tooltip, prelude::*};
use workspace::{Item, item::ItemEvent};

pub enum SpecViewEvent {
    /// The result went to Claude. `approved` is false for feedback.
    Finished { approved: bool },
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PlanResponse {
    plan: String,
    #[serde(default)]
    file_path: Option<String>,
    #[serde(default)]
    previous_plan: Option<String>,
    #[serde(default)]
    version_info: Option<VersionInfo>,
    #[serde(default)]
    gate: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct VersionInfo {
    version: u32,
    total_versions: u32,
}

/// Which part of an answer an input edits.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Field {
    Text,
    Other,
    Note,
}

struct Loaded {
    file_path: String,
    gate: bool,
    /// The Linear document the spec copies, if the spec links one.
    linear: Option<String>,
    version: Option<(u32, u32)>,
    blocks: Vec<SpecBlock>,
    /// Rendered markdown for each block. For a question, its context lines.
    rendered: Vec<Entity<Markdown>>,
    changed: HashSet<usize>,
    previous: Vec<PreviousComment>,
    /// For each question block: its number and the question count.
    numbers: HashMap<usize, (usize, usize)>,
    inputs: HashMap<(String, Field), Entity<Editor>>,
}

enum Status {
    Loading,
    Failed(String),
    Ready,
    /// The session ended: the result went to Claude at `at`.
    Done { approved: bool, at: String },
}

pub struct SpecReviewView {
    session: Session,
    http: Arc<dyn HttpClient>,
    focus_handle: FocusHandle,
    status: Status,
    doc: Option<Loaded>,
    record_path: PathBuf,
    record: SpecRecord,
    /// The block that has the comment input open.
    comment_input: Option<(usize, Entity<Editor>)>,
    /// Questions whose note field is open.
    notes_open: HashSet<String>,
    /// What went to Claude, shown while Claude works on the next round.
    sent: Option<(Vec<SpecComment>, HashMap<String, Answer>)>,
    _subscriptions: Vec<Subscription>,
    _load: Task<()>,
}

impl SpecReviewView {
    pub fn new(
        session: Session,
        http: Arc<dyn HttpClient>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let target = session.target.clone().unwrap_or_default();
        let record_path = spec_store::record_path(&crate::paths::drafts_dir(), &target);
        let load = cx.spawn_in(window, {
            let http = http.clone();
            let url = format!("{}/api/plan", session.url);
            async move |this, cx| {
                let result = crate::client::get_json::<PlanResponse>(&http, &url).await;
                this.update_in(cx, |this, window, cx| match result {
                    Ok(plan) => this.loaded(plan, window, cx),
                    Err(error) => {
                        this.status = Status::Failed(format!("{error:#}"));
                        cx.notify();
                    }
                })
                .ok();
            }
        });
        Self {
            session,
            http,
            focus_handle: cx.focus_handle(),
            status: Status::Loading,
            doc: None,
            record: spec_store::load(&record_path),
            record_path,
            comment_input: None,
            notes_open: HashSet::default(),
            sent: None,
            _subscriptions: Vec::new(),
            _load: load,
        }
    }

    pub fn session_pid(&self) -> i32 {
        self.session.pid
    }

    pub fn session_url(&self) -> &str {
        &self.session.url
    }

    pub fn target(&self) -> Option<&str> {
        self.session.target.as_deref()
    }

    fn is_finished(&self) -> bool {
        matches!(self.status, Status::Done { .. })
    }

    fn file_name(&self) -> String {
        let path = self
            .doc
            .as_ref()
            .map(|doc| doc.file_path.clone())
            .or_else(|| self.session.target.clone())
            .unwrap_or_default();
        Path::new(&path)
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("spec")
            .to_string()
    }

    fn loaded(&mut self, plan: PlanResponse, window: &mut Window, cx: &mut Context<Self>) {
        let blocks = spec_doc::parse(&plan.plan);
        let changed = spec_doc::changed_blocks(&blocks, plan.previous_plan.as_deref());
        let rendered = blocks
            .iter()
            .map(|block| {
                let source = match &block.question {
                    Some(question) => question.context.join("\n\n"),
                    None => render_mermaid(&block.text),
                };
                cx.new(|cx| Markdown::new(source.into(), None, None, cx))
            })
            .collect();
        self.record.reattach(&blocks);
        let previous = self.record.previous_comments(&blocks);

        let question_blocks: Vec<usize> = blocks
            .iter()
            .enumerate()
            .filter(|(_, block)| block.question.is_some())
            .map(|(ix, _)| ix)
            .collect();
        let numbers = question_blocks
            .iter()
            .enumerate()
            .map(|(number, ix)| (*ix, (number + 1, question_blocks.len())))
            .collect();

        let mut inputs = HashMap::default();
        for question in blocks.iter().filter_map(|block| block.question.as_ref()) {
            let saved = self.record.answers.get(&question.key).cloned().unwrap_or_default();
            let mut fields = vec![(Field::Note, saved.note, "Context for the agent…", 2)];
            if question.kind == QuestionKind::Text {
                fields.push((Field::Text, saved.text, "Your answer…", 2));
            } else {
                fields.push((Field::Other, saved.other, "Other…", 1));
            }
            for (field, initial, placeholder, min_lines) in fields {
                if field == Field::Note && !initial.trim().is_empty() {
                    self.notes_open.insert(question.key.clone());
                }
                let input = cx.new(|cx| {
                    let mut editor = Editor::auto_height(min_lines, 8, window, cx);
                    editor.set_placeholder_text(placeholder, window, cx);
                    editor.set_text(initial, window, cx);
                    editor
                });
                let key = question.key.clone();
                self._subscriptions
                    .push(cx.subscribe(&input, move |this, input, event: &EditorEvent, cx| {
                        if matches!(event, EditorEvent::BufferEdited) {
                            let value = input.read(cx).text(cx);
                            this.set_field(&key, field, value, cx);
                        }
                    }));
                inputs.insert((question.key.clone(), field), input);
            }
        }

        self.doc = Some(Loaded {
            file_path: plan
                .file_path
                .unwrap_or_else(|| self.session.target.clone().unwrap_or_default()),
            gate: plan.gate,
            linear: spec_doc::linear_link(&plan.plan),
            version: plan.version_info.map(|info| (info.version, info.total_versions)),
            blocks,
            rendered,
            changed,
            previous,
            numbers,
            inputs,
        });
        self.status = Status::Ready;
        cx.notify();
    }

    fn set_field(&mut self, key: &str, field: Field, value: String, cx: &mut Context<Self>) {
        let answer = self.record.answers.entry(key.to_string()).or_default();
        match field {
            Field::Text => answer.text = value,
            Field::Other => answer.other = value,
            Field::Note => answer.note = value,
        }
        if field != Field::Note && answer.is_answered() {
            answer.skipped = false;
        }
        self.save(cx);
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        if let Err(error) = spec_store::save(&self.record_path, &self.record) {
            log::error!("plannotator: cannot save spec drafts: {error:#}");
        }
        cx.notify();
    }

    fn open_comment_input(&mut self, block: usize, window: &mut Window, cx: &mut Context<Self>) {
        let (input, subscriptions) =
            crate::input::single_line("Comment on this part…", window, cx, Self::submit_comment);
        self._subscriptions.extend(subscriptions);
        window.focus(&input.focus_handle(cx), cx);
        self.comment_input = Some((block, input));
        cx.notify();
    }

    fn submit_comment(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let Some((block, input)) = self.comment_input.take() else {
            return;
        };
        let text = input.read(cx).text(cx).trim().to_string();
        let Some(doc) = &self.doc else {
            return;
        };
        if !text.is_empty() {
            self.record.comments.push(SpecComment {
                block,
                original_text: doc.blocks[block].text.clone(),
                text,
                created_at: crate::now_ms(),
            });
        }
        self.save(cx);
    }

    fn delete_comment(&mut self, created_at: u64, cx: &mut Context<Self>) {
        self.record.comments.retain(|comment| comment.created_at != created_at);
        self.save(cx);
    }

    fn toggle_choice(&mut self, question: &Question, label: &str, cx: &mut Context<Self>) {
        let answer = self.record.answers.entry(question.key.clone()).or_default();
        answer.skipped = false;
        let is_selected = answer.selected.iter().any(|selected| selected == label);
        match question.kind {
            QuestionKind::Multi if is_selected => answer.selected.retain(|selected| selected != label),
            QuestionKind::Multi => answer.selected.push(label.to_string()),
            _ if is_selected => answer.selected.clear(),
            _ => answer.selected = vec![label.to_string()],
        }
        self.save(cx);
    }

    fn accept_recommended(&mut self, question: &Question, window: &mut Window, cx: &mut Context<Self>) {
        if question.recommended.is_empty() {
            // A suggestion that names no choice goes into the answer field.
            let Some(suggested) = question.suggested.clone() else {
                return;
            };
            let field = if question.kind == QuestionKind::Text { Field::Text } else { Field::Other };
            if let Some(input) = self.input(&question.key, field) {
                input.update(cx, |input, cx| input.set_text(suggested, window, cx));
            }
            return;
        }
        let answer = self.record.answers.entry(question.key.clone()).or_default();
        answer.skipped = false;
        answer.selected = question.recommended.clone();
        self.save(cx);
    }

    fn toggle_skip(&mut self, key: &str, cx: &mut Context<Self>) {
        let answer = self.record.answers.entry(key.to_string()).or_default();
        answer.skipped = !answer.skipped;
        if answer.skipped {
            answer.selected.clear();
        }
        self.save(cx);
    }

    fn toggle_note(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        if !self.notes_open.remove(key) {
            self.notes_open.insert(key.to_string());
            if let Some(input) = self.input(key, Field::Note) {
                window.focus(&input.focus_handle(cx), cx);
            }
        }
        cx.notify();
    }

    fn input(&self, key: &str, field: Field) -> Option<Entity<Editor>> {
        self.doc
            .as_ref()?
            .inputs
            .get(&(key.to_string(), field))
            .cloned()
    }

    fn answer(&self, key: &str) -> Answer {
        let answers = match &self.sent {
            Some((_, answers)) => answers,
            None => &self.record.answers,
        };
        answers.get(key).cloned().unwrap_or_default()
    }

    fn comments(&self) -> &[SpecComment] {
        match &self.sent {
            Some((comments, _)) => comments,
            None => &self.record.comments,
        }
    }

    fn answered_count(&self) -> (usize, usize) {
        let Some(doc) = &self.doc else {
            return (0, 0);
        };
        let questions: Vec<&Question> = doc
            .blocks
            .iter()
            .filter_map(|block| block.question.as_ref())
            .collect();
        let answered = questions
            .iter()
            .filter(|question| {
                let answer = self.answer(&question.key);
                answer.is_answered() || answer.skipped
            })
            .count();
        (answered, questions.len())
    }

    fn send_feedback(&mut self, cx: &mut Context<Self>) {
        let Some(doc) = &self.doc else {
            return;
        };
        let feedback = spec_doc::export_feedback(&doc.blocks, &self.record.comments, &self.record.answers);
        let body = serde_json::json!({
            "feedback": feedback,
            "annotations": annotations(&doc.blocks, &self.record.comments, &self.record.answers),
            "codeAnnotations": [],
        });
        let url = format!("{}/api/feedback", self.session.url);
        self.submit(url, body, false, cx);
    }

    fn approve(&mut self, cx: &mut Context<Self>) {
        let Some(doc) = &self.doc else {
            return;
        };
        // Answers and comments go with the approval, as in the browser UI.
        // Without them, Claude sees an approval with every question open.
        let has_feedback = !self.record.comments.is_empty()
            || self.record.answers.values().any(|answer| !answer.is_empty());
        let feedback = if has_feedback {
            spec_doc::export_feedback(&doc.blocks, &self.record.comments, &self.record.answers)
        } else {
            String::new()
        };
        let annotations = annotations(&doc.blocks, &self.record.comments, &self.record.answers);
        // Without --gate the session has no approve route. Plain feedback then
        // tells Claude the same thing.
        let (url, feedback) = if doc.gate {
            (format!("{}/api/approve", self.session.url), feedback)
        } else {
            let message = if has_feedback {
                format!("Approved, with the answers and notes below.\n\n{feedback}")
            } else {
                "Approved. I reviewed the document and have no changes.".to_string()
            };
            (format!("{}/api/feedback", self.session.url), message)
        };
        let body = serde_json::json!({
            "feedback": feedback,
            "annotations": annotations,
            "codeAnnotations": [],
        });
        self.submit(url, body, true, cx);
    }

    fn submit(&mut self, url: String, body: serde_json::Value, approved: bool, cx: &mut Context<Self>) {
        let http = self.http.clone();
        cx.spawn(async move |this, cx| {
            let result = crate::client::send_json(&http, Method::POST, &url, &body).await;
            this.update(cx, |this, cx| match result {
                Ok(()) => {
                    let now = chrono::Local::now();
                    this.record.approved_at = approved.then(|| now.format("%Y-%m-%d %H:%M").to_string());
                    this.sent = Some((this.record.comments.clone(), this.record.answers.clone()));
                    this.record.last_round = std::mem::take(&mut this.record.comments);
                    this.record.answers.clear();
                    this.save(cx);
                    this.status = Status::Done {
                        approved,
                        at: now.format("%H:%M").to_string(),
                    };
                    cx.emit(SpecViewEvent::Finished { approved });
                    cx.notify();
                }
                Err(error) => {
                    log::error!("plannotator: spec submit failed: {error:#}");
                    this.status = Status::Failed(format!("Send failed: {error:#}. Your drafts are kept."));
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// What waits, the comment count, the Linear link, and the two actions.
    fn render_status_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.theme().colors();
        let (state, state_color) = match &self.status {
            Status::Loading => ("Loading", Color::Muted),
            Status::Failed(_) if self.doc.is_none() => ("Not loaded", Color::Error),
            Status::Ready | Status::Failed(_) => ("Waits on you", Color::Warning),
            Status::Done { approved: true, .. } => ("Approved", Color::Success),
            Status::Done { approved: false, .. } => ("Sent", Color::Accent),
        };
        let ready = matches!(self.status, Status::Ready);
        let (answered, _) = self.answered_count();
        let has_feedback = !self.comments().is_empty() || answered > 0;
        let version = self.doc.as_ref().and_then(|doc| doc.version).filter(|(_, total)| *total > 1);
        let changed = self.doc.as_ref().map_or(0, |doc| doc.changed.len());
        let linear = self.doc.as_ref().and_then(|doc| doc.linear.clone());
        let separator = || Label::new("·").color(Color::Placeholder);
        h_flex()
            .h(px(32.))
            .flex_none()
            .w_full()
            .px(px(10.5))
            .gap(px(7.))
            .border_b_1()
            .border_color(colors.border_variant)
            .child(Indicator::dot().color(state_color))
            .child(Label::new(state).color(state_color))
            .child(separator())
            .child(Label::new(self.summary()).color(Color::Muted).truncate())
            .when_some(version, |bar, (version, total)| {
                bar.child(separator())
                    .child(Label::new(format!("Round {version} of {total}")).color(Color::Muted))
            })
            .when(changed > 0, |bar| {
                bar.child(separator())
                    .child(Label::new(format!("{changed} changed")).color(Color::Warning))
            })
            .when_some(linear, |bar, url| {
                bar.child(separator()).child(
                    Button::new("spec-linear-document", "Linear document")
                        .style(ButtonStyle::Transparent)
                        .color(Color::Accent)
                        .tooltip(Tooltip::text(url.clone()))
                        .on_click(move |_, _, cx| cx.open_url(&url)),
                )
            })
            .child(div().flex_1())
            .child(
                Button::new("spec-send-feedback", "Send feedback")
                    .style(ButtonStyle::Outlined)
                    .start_icon(Icon::new(IconName::Chat).size(IconSize::XSmall))
                    .disabled(!ready || !has_feedback)
                    .tooltip(Tooltip::text("Sends your comments and answers to the agent thread"))
                    .on_click(cx.listener(|this, _, _, cx| this.send_feedback(cx))),
            )
            .child(
                Button::new("spec-approve", "Approve")
                    .style(ButtonStyle::Tinted(TintColor::Accent))
                    .start_icon(Icon::new(IconName::Check).size(IconSize::XSmall))
                    .disabled(!ready)
                    .tooltip(Tooltip::text(APPROVE_TOOLTIP))
                    .on_click(cx.listener(|this, _, _, cx| this.approve(cx))),
            )
    }

    fn render_footer(&self, cx: &Context<Self>) -> impl IntoElement {
        h_flex()
            .h(px(28.))
            .flex_none()
            .w_full()
            .px(px(10.5))
            .gap(px(7.))
            .border_t_1()
            .border_color(cx.theme().colors().border_variant)
            .child(Label::new("Hover a line and click + to comment.").size(LabelSize::XSmall).color(Color::Muted))
            .child(div().flex_1())
            .child(
                Label::new("Send feedback sends your comments to the agent thread. Approve tells it to go on.")
                    .size(LabelSize::XSmall)
                    .color(Color::Muted)
                    .truncate(),
            )
    }

    /// After a send: what happens now.
    fn render_banner(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let colors = cx.theme().colors().clone();
        let status = cx.theme().status().clone();
        let (content, background): (AnyElement, Hsla) = match &self.status {
            Status::Done { approved: false, at } => (
                h_flex()
                    .gap_2()
                    .child(SpinnerLabel::new().color(Color::Accent))
                    .child(Label::new(format!(
                        "Sent at {at}. Claude is working on your feedback. The next round opens here and replaces this tab."
                    )).size(LabelSize::Small))
                    .into_any_element(),
                colors.text_accent.opacity(0.1),
            ),
            Status::Done { approved: true, at } => (
                h_flex()
                    .gap_2()
                    .child(Icon::new(IconName::Check).size(IconSize::Small).color(Color::Success))
                    .child(Label::new(format!("Approved at {at}. Claude has the approval.")).size(LabelSize::Small))
                    .into_any_element(),
                status.success_background.opacity(0.4),
            ),
            Status::Failed(error) if self.doc.is_some() => (
                h_flex()
                    .gap_2()
                    .child(Icon::new(IconName::Warning).size(IconSize::Small).color(Color::Error))
                    .child(Label::new(error.clone()).size(LabelSize::Small).color(Color::Error))
                    .into_any_element(),
                status.error_background.opacity(0.4),
            ),
            _ => return None,
        };
        Some(
            div()
                .w_full()
                .px_4()
                .py_2()
                .border_b_1()
                .border_color(colors.border_variant)
                .bg(background)
                .child(content)
                .into_any_element(),
        )
    }

    fn render_previous_round(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let doc = self.doc.as_ref()?;
        if doc.previous.is_empty() {
            return None;
        }
        let colors = cx.theme().colors().clone();
        let open = doc.previous.iter().filter(|previous| previous.open).count();
        let resolved = doc.previous.len() - open;
        Some(
            v_flex()
                .w_full()
                .mb_3()
                .px_3()
                .py_2p5()
                .gap_1p5()
                .rounded(px(10.))
                .border_1()
                .border_color(colors.border_variant)
                .bg(colors.surface_background)
                .child(
                    h_flex()
                        .gap_2()
                        .child(eyebrow("Last round"))
                        .child(div().flex_1())
                        .child(pill(format!("{resolved} resolved"), Tone::Success, &colors))
                        .when(open > 0, |row| row.child(pill(format!("{open} still open"), Tone::Warning, &colors))),
                )
                .children(doc.previous.iter().map(|previous| {
                    h_flex()
                        .gap_2()
                        .items_start()
                        .child(
                            div().pt(px(3.)).child(
                                Icon::new(if previous.open { IconName::Circle } else { IconName::Check })
                                    .size(IconSize::XSmall)
                                    .color(if previous.open { Color::Warning } else { Color::Success }),
                            ),
                        )
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .child(div().text_sm().text_color(colors.text).child(previous.comment.text.clone()))
                                .child(
                                    Label::new(spec_doc::excerpt(&previous.comment.original_text))
                                        .size(LabelSize::Small)
                                        .color(Color::Muted)
                                        .truncate(),
                                ),
                        )
                }))
                .into_any_element(),
        )
    }

    fn render_block(&self, ix: usize, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(doc) = &self.doc else {
            return div().into_any_element();
        };
        let block = &doc.blocks[ix];
        let colors = cx.theme().colors().clone();
        let changed = doc.changed.contains(&ix);
        let finished = self.is_finished();
        let comments: Vec<SpecComment> = self
            .comments()
            .iter()
            .filter(|comment| comment.block == ix)
            .cloned()
            .collect();
        let input = self
            .comment_input
            .as_ref()
            .filter(|(block, _)| *block == ix)
            .map(|(_, input)| input.clone());
        // A comment marks its line with a blue bar. A change since the last
        // round marks it in the color of a modified line.
        let bar = if !comments.is_empty() || input.is_some() {
            Some(colors.text_accent)
        } else if changed {
            Some(colors.version_control_modified)
        } else {
            None
        };
        let commentable = !finished && block.question.is_none();
        let line = block.start_line;

        let content = match &block.question {
            Some(question) => self.render_question(ix, question, window, cx),
            None => MarkdownElement::new(
                doc.rendered[ix].clone(),
                MarkdownStyle::themed(MarkdownFont::Preview, window, cx),
            )
            .into_any_element(),
        };

        // Each block is its own Markdown element, so the space between
        // blocks comes from here: more above a heading than above text.
        let space_above = match block.heading_level() {
            _ if ix == 0 => px(0.),
            Some(1 | 2) => px(26.),
            Some(_) => px(18.),
            None => px(8.),
        };

        h_flex()
            .id(("spec-block", ix))
            .group("spec-block")
            .w_full()
            .mt(space_above)
            .items_start()
            .child(
                h_flex()
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .items_start()
                    .rounded(px(3.5))
                    .when(commentable, |row| {
                        row.group_hover("spec-block", |style| style.bg(colors.surface_background))
                    })
                    .when_some(bar, |row, color| {
                        row.child(div().absolute().left_0().top_0().bottom_0().w(px(3.)).bg(color))
                    })
                    .child(
                        h_flex()
                            .w(px(44.))
                            .flex_none()
                            .pt(px(6.))
                            .pr(px(18.))
                            .justify_end()
                            .child(
                                Label::new(line.to_string())
                                    .size(LabelSize::XSmall)
                                    .buffer_font(cx)
                                    .color(Color::Custom(colors.editor_line_number)),
                            ),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .pr(px(14.))
                            .child(content)
                            .children(comments.into_iter().map(|comment| self.render_comment(comment, line, cx)))
                            .when_some(input, |content, input| {
                                content.child(self.render_comment_input(input, line, cx))
                            }),
                    ),
            )
            .child(
                div()
                    .w(px(28.))
                    .flex_none()
                    .pl(px(7.))
                    .pt(px(3.5))
                    .when(commentable, |slot| {
                        slot.child(
                            div().invisible().group_hover("spec-block", |style| style.visible()).child(
                                IconButton::new(("comment-block", ix), IconName::Plus)
                                    .icon_size(IconSize::XSmall)
                                    .style(ButtonStyle::Tinted(TintColor::Accent))
                                    .tooltip(Tooltip::text("Comment on this line"))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.open_comment_input(ix, window, cx)
                                    })),
                            ),
                        )
                    }),
            )
            .into_any_element()
    }

    /// The card of a comment under its line: "Your comment", the line, the
    /// text or its input, and the actions.
    fn comment_card(line: usize, body: AnyElement, actions: Vec<AnyElement>, cx: &Context<Self>) -> AnyElement {
        let colors = cx.theme().colors();
        v_flex()
            .mt(px(7.))
            .mb(px(3.5))
            .px(px(10.5))
            .py(px(7.))
            .gap(px(5.25))
            .rounded(px(5.25))
            .border_1()
            .border_color(colors.border_selected)
            .bg(colors.editor_background)
            .child(
                h_flex()
                    .gap(px(7.))
                    .child(
                        div()
                            .px_1()
                            .rounded_sm()
                            .border_1()
                            .border_color(colors.text_accent.opacity(0.35))
                            .child(Label::new("Your comment").size(LabelSize::XSmall).color(Color::Accent)),
                    )
                    .child(div().flex_1())
                    .child(Label::new(format!("line {line}")).size(LabelSize::XSmall).color(Color::Muted)),
            )
            .child(body)
            .when(!actions.is_empty(), |card| card.child(h_flex().gap(px(3.5)).justify_end().children(actions)))
            .into_any_element()
    }

    fn render_comment_input(&self, input: Entity<Editor>, line: usize, cx: &mut Context<Self>) -> AnyElement {
        let actions = vec![
            Button::new("spec-comment-close", "Delete")
                .label_size(LabelSize::XSmall)
                .color(Color::Muted)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.comment_input = None;
                    cx.notify();
                }))
                .into_any_element(),
            Button::new("spec-comment-add", "Save ↵")
                .style(ButtonStyle::Filled)
                .label_size(LabelSize::XSmall)
                .on_click(cx.listener(|this, _, window, cx| this.submit_comment(window, cx)))
                .into_any_element(),
        ];
        Self::comment_card(line, div().w_full().child(input).into_any_element(), actions, cx)
    }

    fn render_comment(&self, comment: SpecComment, line: usize, cx: &mut Context<Self>) -> AnyElement {
        let created_at = comment.created_at;
        let actions = if self.is_finished() {
            Vec::new()
        } else {
            vec![
                Button::new(("delete-spec-comment", created_at as usize), "Delete")
                    .label_size(LabelSize::XSmall)
                    .color(Color::Muted)
                    .on_click(cx.listener(move |this, _, _, cx| this.delete_comment(created_at, cx)))
                    .into_any_element(),
            ]
        };
        let text = div().text_sm().text_color(cx.theme().colors().text).child(comment.text).into_any_element();
        Self::comment_card(line, text, actions, cx)
    }

    fn render_question(
        &self,
        ix: usize,
        question: &Question,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(doc) = &self.doc else {
            return div().into_any_element();
        };
        let colors = cx.theme().colors().clone();
        let accent = colors.text_accent;
        let answer = self.answer(&question.key);
        let finished = self.is_finished();
        let answered = answer.is_answered();
        let (number, count) = doc.numbers.get(&ix).copied().unwrap_or((1, 1));
        let status = if answer.skipped {
            pill("Skipped", Tone::Muted, &colors)
        } else if answered || (question.is_settled() && answer.selected.is_empty()) {
            pill("Answered", Tone::Success, &colors)
        } else {
            pill("Open", Tone::Dashed, &colors)
        };
        let mut context_style = MarkdownStyle::themed(MarkdownFont::Agent, window, cx).with_muted_text(cx);
        context_style.container_style.text.color = Some(colors.text_muted);

        let choices: Vec<AnyElement> = question
            .choices
            .iter()
            .enumerate()
            .map(|(choice_ix, choice)| {
                let selected = answer.selected.iter().any(|label| label == &choice.label)
                    || (answer.selected.is_empty() && !answer.skipped && choice.settled);
                let recommended = question.recommended.contains(&choice.label);
                let label = choice.label.clone();
                let kind = question.kind;
                let question = question.clone();
                h_flex()
                    .id(("choice", ix * 1000 + choice_ix))
                    .w_full()
                    .px(px(9.))
                    .py_1p5()
                    .gap_2p5()
                    .items_start()
                    .rounded(px(7.))
                    .when(selected, |row| row.bg(accent.opacity(0.12)))
                    .when(!finished, |row| {
                        row.cursor_pointer()
                            .when(!selected, |row| row.hover(|style| style.bg(colors.ghost_element_hover)))
                            .on_click(cx.listener(move |this, _, _, cx| this.toggle_choice(&question, &label, cx)))
                    })
                    .child(div().pt(px(3.)).child(control(kind, selected, false, &colors)))
                    .child(
                        h_flex()
                            .flex_1()
                            .min_w_0()
                            .flex_wrap()
                            .gap_x_1()
                            .child(Label::new(choice.label.clone()).weight(FontWeight::SEMIBOLD))
                            .when(!choice.description.is_empty(), |text| {
                                text.child(Label::new(format!("— {}", choice.description)).color(Color::Muted))
                            })
                            .when(recommended, |text| text.child(pill("Recommended", Tone::Accent, &colors)))
                            .when(choice.settled, |text| text.child(pill("Settled", Tone::Muted, &colors))),
                    )
                    .into_any_element()
            })
            .collect();

        let other_row = (question.kind != QuestionKind::Text)
            .then(|| self.input(&question.key, Field::Other))
            .flatten()
            .map(|input| {
                let filled = !answer.other.trim().is_empty();
                h_flex()
                    .w_full()
                    .px(px(9.))
                    .py(px(5.))
                    .gap_2p5()
                    .rounded(px(7.))
                    .when(filled, |row| row.bg(accent.opacity(0.12)))
                    .child(control(question.kind, filled, true, &colors))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .border_b_1()
                            .border_color(if input.focus_handle(cx).is_focused(window) {
                                accent
                            } else {
                                gpui::transparent_black()
                            })
                            .child(input),
                    )
            });

        let text_answer = (question.kind == QuestionKind::Text)
            .then(|| self.input(&question.key, Field::Text))
            .flatten()
            .map(|input| {
                let focused = input.focus_handle(cx).is_focused(window);
                div().mt_2().child(field_box(input, focused, &colors))
            });

        let note = (self.notes_open.contains(&question.key))
            .then(|| self.input(&question.key, Field::Note))
            .flatten()
            .map(|input| {
                let focused = input.focus_handle(cx).is_focused(window);
                v_flex()
                    .mt_2()
                    .gap_1()
                    .child(eyebrow("Note"))
                    .child(field_box(input, focused, &colors))
            });

        let can_accept = !finished
            && (question.recommended.is_empty() && question.suggested.is_some()
                || !question.recommended.is_empty() && {
                    let mut selected = answer.selected.clone();
                    let mut recommended = question.recommended.clone();
                    selected.sort();
                    recommended.sort();
                    selected != recommended
                });
        let key = question.key.clone();
        let note_key = question.key.clone();
        let accept_question = question.clone();
        let note_open = self.notes_open.contains(&question.key);

        v_flex()
            .w_full()
            .my_2()
            .px(px(14.))
            .pt_3()
            .pb_2p5()
            .rounded(px(10.))
            .border_1()
            .border_color(if answered { accent.opacity(0.45) } else { colors.border })
            .bg(colors.surface_background)
            .child(
                h_flex()
                    .mb_1p5()
                    .gap_2()
                    .child(eyebrow(&match question.kind {
                        QuestionKind::Single => format!("Question {number} of {count} · pick one"),
                        QuestionKind::Multi => format!("Question {number} of {count} · pick any"),
                        QuestionKind::Text => format!("Question {number} of {count}"),
                    }))
                    .child(div().flex_1())
                    .child(status),
            )
            .child(
                div()
                    .text_size(rems_from_px(15_f32))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(colors.text)
                    .child(question.prompt.clone()),
            )
            .when(!question.context.is_empty(), |card| {
                card.child(div().mt_1().child(MarkdownElement::new(doc.rendered[ix].clone(), context_style)))
            })
            .when(!choices.is_empty() || other_row.is_some(), |card| {
                card.child(
                    v_flex()
                        .mt_2p5()
                        .gap_0p5()
                        .when(answer.skipped, |list| list.opacity(0.55))
                        .children(choices)
                        .children(other_row),
                )
            })
            .when_some(question.suggested.clone(), |card, suggested| {
                card.child(
                    h_flex()
                        .mt_2()
                        .gap_1()
                        .child(Label::new("Suggested:").size(LabelSize::Small).color(Color::Muted))
                        .child(Label::new(suggested).size(LabelSize::Small).color(Color::Accent)),
                )
            })
            .children(text_answer)
            .children(note)
            .when(!finished, |card| {
                card.child(
                    h_flex()
                        .mt_2()
                        .pt_1p5()
                        .gap_1()
                        .border_t_1()
                        .border_color(colors.border_variant)
                        .child(
                            Button::new(("note", ix), if note_open { "Hide note" } else { "Add note" })
                                .label_size(LabelSize::Small)
                                .color(Color::Muted)
                                .on_click(cx.listener(move |this, _, window, cx| this.toggle_note(&note_key, window, cx))),
                        )
                        .child(
                            Button::new(("skip", ix), if answer.skipped { "Unskip" } else { "Skip" })
                                .label_size(LabelSize::Small)
                                .color(Color::Muted)
                                .on_click(cx.listener(move |this, _, _, cx| this.toggle_skip(&key, cx))),
                        )
                        .child(div().flex_1())
                        .when(can_accept, |footer| {
                            footer.child(
                                Button::new(("accept", ix), "Accept recommended")
                                    .style(ButtonStyle::Tinted(TintColor::Accent))
                                    .label_size(LabelSize::Small)
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.accept_recommended(&accept_question, window, cx)
                                    })),
                            )
                        }),
                )
            })
            .into_any_element()
    }

    /// "Spec review · 1 comment", and the answered questions if the spec asks any.
    fn summary(&self) -> String {
        let (answered, questions) = self.answered_count();
        status_summary(self.comments().len(), answered, questions)
    }

    /// Adds a comment on the block that starts at `line`, in memory only, so
    /// a visual test shows a comment without a draft file.
    #[cfg(any(test, feature = "test-support"))]
    pub fn add_comment_on_line(&mut self, line: usize, text: &str, cx: &mut Context<Self>) {
        let Some(doc) = &self.doc else {
            return;
        };
        let Some(block) = doc.blocks.iter().position(|block| block.start_line == line) else {
            return;
        };
        self.record.comments.push(SpecComment {
            block,
            original_text: doc.blocks[block].text.clone(),
            text: text.to_string(),
            created_at: 1,
        });
        cx.notify();
    }

    /// The first line of `block`, which its comments name.
    #[cfg(test)]
    fn comment_line(&self, block: usize) -> Option<usize> {
        self.doc.as_ref()?.blocks.get(block).map(|block| block.start_line)
    }

    /// The blocks with a comment: each shows a blue bar on its line.
    #[cfg(test)]
    fn commented_blocks(&self) -> HashSet<usize> {
        self.comments().iter().map(|comment| comment.block).collect()
    }
}

fn status_summary(comments: usize, answered: usize, questions: usize) -> String {
    let mut summary = format!("Spec review · {comments} comment{}", if comments == 1 { "" } else { "s" });
    if questions > 0 {
        summary.push_str(&format!(" · {answered} of {questions} questions answered"));
    }
    summary
}

const APPROVE_TOOLTIP: &str = "Tell Claude the spec is approved";

#[derive(Clone, Copy)]
enum Tone {
    Accent,
    Success,
    Warning,
    Muted,
    /// An open item: a dashed outline, no fill.
    Dashed,
}

/// A small rounded tag, like Plannotator's `Tag`.
fn pill(text: impl Into<SharedString>, tone: Tone, colors: &ThemeColors) -> AnyElement {
    let (foreground, background) = match tone {
        Tone::Accent => (colors.text_accent, colors.text_accent.opacity(0.15)),
        Tone::Success => (colors.version_control_added, colors.version_control_added.opacity(0.15)),
        Tone::Warning => (colors.version_control_modified, colors.version_control_modified.opacity(0.15)),
        Tone::Muted | Tone::Dashed => (colors.text_muted, colors.element_background),
    };
    div()
        .flex_none()
        .h(px(18.))
        .px_1p5()
        .flex()
        .items_center()
        .rounded_sm()
        .border_1()
        .when(matches!(tone, Tone::Dashed), |tag| tag.border_dashed().border_color(colors.border))
        .when(!matches!(tone, Tone::Dashed), |tag| {
            tag.border_color(gpui::transparent_black()).bg(background)
        })
        .text_size(rems_from_px(10.5_f32))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(foreground)
        .child(text.into())
        .into_any_element()
}

/// The small upper-case label over a card or a field.
fn eyebrow(text: &str) -> impl IntoElement {
    Label::new(text.to_uppercase())
        .size(LabelSize::Small)
        .weight(FontWeight::SEMIBOLD)
        .color(Color::Muted)
}

/// A radio mark for pick one, a check box for pick any. `other` draws the
/// dashed "+" mark of an empty Other row.
pub(crate) fn control(kind: QuestionKind, selected: bool, other: bool, colors: &ThemeColors) -> AnyElement {
    let accent = colors.text_accent;
    let round = kind != QuestionKind::Multi;
    let mark = div()
        .size(px(15.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .border_1()
        .when(round, |mark| mark.rounded_full())
        .when(!round, |mark| mark.rounded(px(3.)));
    if selected && round && !other {
        mark.border_color(accent)
            .child(div().size(px(7.)).rounded_full().bg(accent))
            .into_any_element()
    } else if selected {
        mark.border_color(accent)
            .bg(accent)
            .child(Icon::new(IconName::Check).size(IconSize::XSmall).color(Color::Custom(colors.editor_background)))
            .into_any_element()
    } else if other {
        mark.border_dashed()
            .border_color(colors.border)
            .text_size(rems_from_px(11_f32))
            .text_color(colors.text_muted)
            .child("+")
            .into_any_element()
    } else {
        mark.border_color(colors.text_muted.opacity(0.6)).into_any_element()
    }
}

/// A bordered input box. The border takes the accent color while it has focus.
fn field_box(input: Entity<Editor>, focused: bool, colors: &ThemeColors) -> AnyElement {
    div()
        .w_full()
        .px_2p5()
        .py_2()
        .rounded(px(7.))
        .border_1()
        .border_color(if focused { colors.text_accent } else { colors.border })
        .bg(colors.editor_background)
        .child(input)
        .into_any_element()
}

/// The annotation records the browser UI would send. The server stores them
/// and Claude reads only `feedback`, so they matter for Plannotator's history.
fn annotations(
    blocks: &[SpecBlock],
    comments: &[SpecComment],
    answers: &HashMap<String, Answer>,
) -> Vec<serde_json::Value> {
    let mut out: Vec<serde_json::Value> = comments
        .iter()
        .enumerate()
        .map(|(ix, comment)| {
            serde_json::json!({
                "id": format!("zed-{}-{ix}", comment.created_at),
                "blockId": format!("block-{}", comment.block),
                "startOffset": 0,
                "endOffset": comment.original_text.len(),
                "type": "COMMENT",
                "text": comment.text,
                "originalText": comment.original_text,
                "createdA": comment.created_at,
                "source": "zed",
            })
        })
        .collect();
    for (ix, block) in blocks.iter().enumerate() {
        let Some(question) = &block.question else {
            continue;
        };
        let Some(answer) = answers.get(&question.key).filter(|answer| !answer.is_empty()) else {
            continue;
        };
        let kind = match question.kind {
            QuestionKind::Single => "single",
            QuestionKind::Multi => "multi",
            QuestionKind::Text => "text",
        };
        let mut picks = answer.selected.clone();
        if !answer.other.trim().is_empty() {
            picks.push(format!("Other: {}", answer.other.trim()));
        }
        out.push(serde_json::json!({
            "id": format!("ann-question-{}", question.key),
            "blockId": format!("block-{ix}"),
            "startOffset": 0,
            "endOffset": 0,
            "type": "COMMENT",
            "text": format!("Answer: {}", if answer.text.is_empty() { picks.join(", ") } else { answer.text.clone() }),
            "originalText": question.prompt,
            "createdA": crate::now_ms(),
            "questionAnswer": {
                "v": 1,
                "key": question.key,
                "kind": kind,
                "prompt": question.prompt,
                "selected": answer.selected,
                "other": answer.other,
                "text": answer.text,
                "note": answer.note,
                "skipped": answer.skipped,
                "sourceLine": block.start_line,
            },
        }));
    }
    out
}

impl EventEmitter<SpecViewEvent> for SpecReviewView {}

impl Focusable for SpecReviewView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Item for SpecReviewView {
    type Event = SpecViewEvent;

    fn tab_icon(&self, _window: &Window, _cx: &App) -> Option<Icon> {
        Some(Icon::new(IconName::FileMarkdown).color(Color::Muted))
    }

    fn tab_content_text(&self, _detail: usize, _cx: &App) -> SharedString {
        format!("Spec · {}", self.file_name()).into()
    }

    fn tab_tooltip_text(&self, _cx: &App) -> Option<SharedString> {
        self.session.target.clone().map(Into::into)
    }

    fn to_item_events(_event: &SpecViewEvent, _f: &mut dyn FnMut(ItemEvent)) {}
}

impl Render for SpecReviewView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.theme().colors().clone();
        let body: AnyElement = match &self.status {
            Status::Loading => Label::new("Loading the spec…").color(Color::Muted).into_any_element(),
            Status::Failed(error) if self.doc.is_none() => {
                Label::new(error.clone()).color(Color::Error).into_any_element()
            }
            _ => {
                let count = self.doc.as_ref().map_or(0, |doc| doc.blocks.len());
                let blocks: Vec<AnyElement> =
                    (0..count).map(|ix| self.render_block(ix, window, cx)).collect();
                v_flex()
                    .w_full()
                    .gap_0p5()
                    .when(self.is_finished(), |body| body.opacity(0.6))
                    .children(self.render_previous_round(cx))
                    .children(blocks)
                    .into_any_element()
            }
        };
        v_flex()
            .key_context("PlannotatorSpecReview")
            .track_focus(&self.focus_handle)
            .size_full()
            .bg(colors.editor_background)
            .child(self.render_status_bar(cx))
            .children(self.render_banner(cx))
            .child(
                div()
                    .id("spec-review-body")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    // 780 px of spec and line numbers, and the slot of the "+".
                    .child(div().w_full().max_w(px(808.)).mx_auto().pt(px(21.)).pb_4().child(body)),
            )
            .when(!self.is_finished(), |view| view.child(self.render_footer(cx)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{TestAppContext, VisualTestContext};
    use settings::SettingsStore;
    use std::sync::Mutex;

    const SPEC: &str = "# Custom MCP servers\n\nSource: [Linear document](https://linear.app/n8n/document/mcp-servers-1a2b3c).\n\n## Problem\n\nThe builder cannot test a change before people get it.\n";

    type Requests = Arc<Mutex<Vec<(String, serde_json::Value)>>>;

    fn init_test(cx: &mut TestAppContext) {
        cx.update(|cx| {
            let store = SettingsStore::test(cx);
            cx.set_global(store);
            theme_settings::init(theme::LoadThemes::JustBase, cx);
            editor::init(cx);
        });
    }

    /// A spec tab served by a fake Plannotator session that records every POST.
    fn open_spec(
        gate: bool,
        cx: &mut TestAppContext,
    ) -> (Entity<SpecReviewView>, Requests, VisualTestContext, tempfile::TempDir) {
        init_test(cx);
        let data = tempfile::tempdir().unwrap();
        let requests: Requests = Arc::default();
        let plan = serde_json::json!({ "plan": SPEC, "filePath": "/specs/context-624-spec.md", "gate": gate })
            .to_string();
        let http = http_client::FakeHttpClient::create({
            let requests = requests.clone();
            move |request| {
                let plan = plan.clone();
                let requests = requests.clone();
                async move {
                    let path = request.uri().path().to_string();
                    if path == "/api/plan" {
                        return Ok(http_client::Response::builder().status(200).body(plan.into())?);
                    }
                    let mut body = String::new();
                    futures::AsyncReadExt::read_to_string(&mut request.into_body(), &mut body).await?;
                    let body = serde_json::from_str(&body).unwrap_or(serde_json::Value::Null);
                    requests.lock().unwrap().push((path, body));
                    Ok(http_client::Response::builder().status(200).body("{}".into())?)
                }
            }
        });
        let session = Session {
            pid: 7,
            url: "http://plannotator.test".to_string(),
            mode: "annotate".to_string(),
            target: Some("/specs/context-624-spec.md".to_string()),
            started_at: String::new(),
            ancestors: Vec::new(),
            ancestor_cwds: Vec::new(),
        };
        let _guard = crate::paths::override_data_root(data.path().to_path_buf());
        let window = cx.add_window(|window, cx| SpecReviewView::new(session, http, window, cx));
        let view = window.root(cx).unwrap();
        let cx = VisualTestContext::from_window(window.into(), cx);
        cx.run_until_parked();
        (view, requests, cx, data)
    }

    fn comment_on(view: &Entity<SpecReviewView>, block: usize, text: &str, cx: &mut VisualTestContext) {
        view.update_in(cx, |view, window, cx| view.open_comment_input(block, window, cx));
        let input = view.read_with(cx, |view, _| view.comment_input.as_ref().map(|(_, input)| input.clone()).unwrap());
        input.update_in(cx, |input, window, cx| input.set_text(text, window, cx));
        view.update_in(cx, |view, window, cx| view.submit_comment(window, cx));
        cx.run_until_parked();
    }

    #[test]
    fn the_linear_link_comes_from_the_spec() {
        assert_eq!(
            spec_doc::linear_link(SPEC).as_deref(),
            Some("https://linear.app/n8n/document/mcp-servers-1a2b3c")
        );
        assert_eq!(spec_doc::linear_link("# Spec\n\nSee https://github.com/n8n-io/n8n/pull/1."), None);
    }

    #[test]
    fn the_status_line_counts_comments_and_questions() {
        assert_eq!(status_summary(0, 0, 0), "Spec review · 0 comments");
        assert_eq!(status_summary(1, 0, 0), "Spec review · 1 comment");
        assert_eq!(status_summary(2, 1, 3), "Spec review · 2 comments · 1 of 3 questions answered");
    }

    #[gpui::test]
    async fn a_comment_shows_under_its_line_and_goes_out_with_send_feedback(cx: &mut TestAppContext) {
        let (view, requests, mut cx, _data) = open_spec(true, cx);
        let block = view.read_with(&cx, |view, _| {
            let doc = view.doc.as_ref().unwrap();
            doc.blocks.iter().position(|block| block.text.starts_with("The builder")).unwrap()
        });
        comment_on(&view, block, "Say who it hurts.", &mut cx);

        view.read_with(&cx, |view, _| {
            assert_eq!(view.comment_line(block), Some(7));
            assert_eq!(view.commented_blocks(), HashSet::from_iter([block]));
            assert_eq!(view.summary(), "Spec review · 1 comment");
        });

        view.update(&mut cx, |view, cx| view.send_feedback(cx));
        cx.run_until_parked();
        let requests = requests.lock().unwrap().clone();
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].0, "/api/feedback");
        let feedback = requests[0].1["feedback"].as_str().unwrap();
        assert!(feedback.contains("Say who it hurts."), "{feedback}");
        view.read_with(&cx, |view, _| {
            assert!(matches!(view.status, Status::Done { approved: false, .. }));
        });
    }

    #[gpui::test]
    async fn approve_goes_to_the_approve_route_of_a_gate(cx: &mut TestAppContext) {
        let (view, requests, mut cx, _data) = open_spec(true, cx);
        view.update(&mut cx, |view, cx| view.approve(cx));
        cx.run_until_parked();
        let requests = requests.lock().unwrap().clone();
        assert_eq!(requests.iter().map(|(path, _)| path.as_str()).collect::<Vec<_>>(), ["/api/approve"]);
        view.read_with(&cx, |view, _| {
            assert!(matches!(view.status, Status::Done { approved: true, .. }));
        });
    }

    #[gpui::test]
    async fn approve_without_a_gate_tells_claude_in_feedback(cx: &mut TestAppContext) {
        let (view, requests, mut cx, _data) = open_spec(false, cx);
        view.update(&mut cx, |view, cx| view.approve(cx));
        cx.run_until_parked();
        let requests = requests.lock().unwrap().clone();
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].0, "/api/feedback");
        assert!(requests[0].1["feedback"].as_str().unwrap().starts_with("Approved."));
    }

    #[gpui::test]
    async fn a_deleted_comment_does_not_go_out(cx: &mut TestAppContext) {
        let (view, requests, mut cx, _data) = open_spec(true, cx);
        comment_on(&view, 0, "Wrong title.", &mut cx);
        let created_at = view.read_with(&cx, |view, _| view.record.comments[0].created_at);
        view.update(&mut cx, |view, cx| view.delete_comment(created_at, cx));
        view.read_with(&cx, |view, _| {
            assert!(view.commented_blocks().is_empty());
            assert_eq!(view.summary(), "Spec review · 0 comments");
        });
        view.update(&mut cx, |view, cx| view.approve(cx));
        cx.run_until_parked();
        let requests = requests.lock().unwrap().clone();
        assert_eq!(requests[0].1["feedback"].as_str(), Some(""));
    }
}

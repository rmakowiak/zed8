//! The Findings tab of the agent review. It reads from top to bottom: the
//! review summary, the facts in one row, each finding above the floor with
//! its whole text, and the changed files with the findings on them. It shows
//! no diff of its own: Edit opens a finding in its own tab.

use crate::{
    controls,
    findings::ExternalAnnotation,
    review_round::Item as DraftItem,
    review_state::{ChangedFile, DoneControl, FactTone, FindingCard, FindingsFact, FindingsPage},
};
use gpui::{
    Action, App, Context, Entity, EventEmitter, FocusHandle, Focusable, FontWeight, KeyBinding,
    ScrollHandle, SharedString, Window, actions, px,
};
use markdown::{Markdown, MarkdownElement, MarkdownFont, MarkdownStyle};
use schemars::JsonSchema;
use serde::Deserialize;
use std::collections::{BTreeSet, HashMap};
use ui::{Checkbox, Disclosure, Indicator, ToggleState, Tooltip, prelude::*};
use workspace::item::{Item, ItemEvent};

/// Opens agent review finding `n` (from 1) in its own tab.
#[derive(Clone, PartialEq, Debug, Deserialize, JsonSchema, Action)]
#[action(namespace = plannotator_review)]
pub struct GoToFinding(pub usize);

actions!(
    plannotator_review,
    [
        /// Moves to the next agent review finding.
        NextFinding,
        /// Moves to the previous agent review finding.
        PreviousFinding
    ]
);

const FINDINGS_CONTEXT: &str = "PlannotatorFindings";

/// Alt-1 to Alt-9 open findings 1 to 9. Alt-] and Alt-[ step through them.
pub fn bind_finding_keys(cx: &mut App) {
    let context = Some(FINDINGS_CONTEXT);
    const KEYS: [&str; 9] = ["alt-1", "alt-2", "alt-3", "alt-4", "alt-5", "alt-6", "alt-7", "alt-8", "alt-9"];
    let mut bindings: Vec<KeyBinding> = KEYS
        .iter()
        .enumerate()
        .map(|(ix, key)| KeyBinding::new(key, GoToFinding(ix + 1), context))
        .collect();
    bindings.push(KeyBinding::new("alt-]", NextFinding, context));
    bindings.push(KeyBinding::new("alt-[", PreviousFinding, context));
    cx.bind_keys(bindings);
}

/// A change to the review draft from a tab.
#[derive(Clone, Debug)]
pub enum DraftChange {
    Add(Vec<DraftItem>),
    Remove(String),
}

/// What the Findings tab asks the Review panel to do.
pub enum FindingsEvent {
    Draft(DraftChange),
    /// Open the finding with this draft key in its own tab.
    Edit(String),
    OpenAgentTerminal,
    /// Mark the agent review done (true) or open it again (false).
    MarkDone(bool),
}

pub struct FindingsView {
    key: String,
    /// The gate 2 session of an older `agent-review`, None for saved findings.
    session_pid: Option<i32>,
    title: SharedString,
    /// The findings above the floor.
    findings: Vec<ExternalAnnotation>,
    summary: Option<Entity<Markdown>>,
    facts: Vec<FindingsFact>,
    page: FindingsPage,
    /// The body of each card, by its key, with the text it shows.
    bodies: HashMap<String, (String, Entity<Markdown>)>,
    open_files: BTreeSet<String>,
    /// The finding you moved to with Alt-] and Alt-[, by its number.
    current: Option<usize>,
    scroll_handle: ScrollHandle,
    focus_handle: FocusHandle,
}

impl FindingsView {
    pub fn new(
        key: String,
        session_pid: Option<i32>,
        title: String,
        summary: Option<String>,
        facts: Vec<FindingsFact>,
        findings: Vec<ExternalAnnotation>,
        page: FindingsPage,
        cx: &mut Context<Self>,
    ) -> Self {
        let summary = summary.map(|summary| cx.new(|cx| Markdown::new(summary.into(), None, None, cx)));
        let mut view = Self {
            key,
            session_pid,
            title: title.into(),
            findings,
            summary,
            facts,
            page: FindingsPage::default(),
            bodies: HashMap::default(),
            open_files: BTreeSet::new(),
            current: None,
            scroll_handle: ScrollHandle::new(),
            focus_handle: cx.focus_handle(),
        };
        view.set_page(page, cx);
        view
    }

    pub fn key(&self) -> &str {
        &self.key
    }

    pub fn session_pid(&self) -> Option<i32> {
        self.session_pid
    }

    /// The findings above the floor that the tab shows.
    pub fn findings(&self) -> &[ExternalAnnotation] {
        &self.findings
    }

    #[cfg(test)]
    pub(crate) fn page(&self) -> &FindingsPage {
        &self.page
    }

    #[cfg(test)]
    pub(crate) fn facts(&self) -> &[FindingsFact] {
        &self.facts
    }

    #[cfg(test)]
    pub(crate) fn has_summary(&self) -> bool {
        self.summary.is_some()
    }

    /// The tab as the draft and the git stats show it now.
    pub fn set_page(&mut self, page: FindingsPage, cx: &mut Context<Self>) {
        if self.page == page {
            return;
        }
        self.bodies.retain(|key, _| page.cards.iter().any(|card| &card.key == key));
        for card in &page.cards {
            let same = self.bodies.get(&card.key).is_some_and(|(text, _)| *text == card.body);
            if !same {
                let markdown = cx.new(|cx| Markdown::new(card.body.clone().into(), None, None, cx));
                self.bodies.insert(card.key.clone(), (card.body.clone(), markdown));
            }
        }
        self.page = page;
        cx.notify();
    }

    /// Ticks or unticks finding `number` (from 1) for the review draft.
    pub(crate) fn toggle_finding(&mut self, number: usize, cx: &mut Context<Self>) {
        let Some(card) = self.page.cards.iter().find(|card| card.number == number) else {
            return;
        };
        let change = if card.ticked {
            DraftChange::Remove(card.key.clone())
        } else {
            let Some(finding) = self.findings.iter().find(|finding| format!("agent:{}", finding.id) == card.key) else {
                return;
            };
            DraftChange::Add(vec![crate::findings::draft_item(finding)])
        };
        cx.emit(FindingsEvent::Draft(change));
    }

    pub(crate) fn edit_finding(&mut self, number: usize, cx: &mut Context<Self>) {
        if let Some(card) = self.page.cards.iter().find(|card| card.number == number) {
            cx.emit(FindingsEvent::Edit(card.key.clone()));
        }
    }

    pub(crate) fn toggle_file(&mut self, path: &str, cx: &mut Context<Self>) {
        if !self.open_files.remove(path) {
            self.open_files.insert(path.to_string());
        }
        cx.notify();
    }

    fn step_finding(&mut self, forward: bool, cx: &mut Context<Self>) {
        let count = self.page.cards.len();
        if count == 0 {
            return;
        }
        let next = match (self.current, forward) {
            (None, true) => 1,
            (None, false) => count,
            (Some(current), true) => current % count + 1,
            (Some(current), false) => (current + count - 2) % count + 1,
        };
        self.current = Some(next);
        self.scroll_handle.scroll_to_item(self.first_card_child() + next - 1);
        cx.notify();
    }

    /// The place of the first card among the children of the page.
    fn first_card_child(&self) -> usize {
        usize::from(self.summary.is_some()) + usize::from(!self.facts.is_empty()) + 1
    }

    fn render_status_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.theme().colors();
        h_flex()
            .debug_selector(|| "findings-status".into())
            .h(px(32.))
            .flex_none()
            .w_full()
            .px(px(10.5))
            .gap(px(7.))
            .border_b_1()
            .border_color(colors.border_variant)
            .child(Indicator::dot().color(Color::Success))
            .child(Label::new(self.page.status.clone()).color(Color::Success))
            .child(Label::new(self.page.draft.clone()).color(Color::Accent))
            .child(div().flex_1())
            .when_some(self.page.done_control, |bar, control| {
                bar.child(
                    div()
                        .debug_selector(|| "findings-done-control".into())
                        .child(crate::controls::done_button("findings-done-control", control).on_click(
                            cx.listener(move |_, _, _, cx| {
                                cx.emit(FindingsEvent::MarkDone(control == DoneControl::MarkDone))
                            }),
                        )),
                )
            })
            .when(self.page.agent_terminal.is_some(), |bar| {
                bar.child(
                    div().debug_selector(|| "findings-agent-terminal".into()).child(
                        Button::new("findings-agent-terminal", "Agent terminal")
                            .style(ButtonStyle::Outlined)
                            .size(ButtonSize::Compact)
                            .start_icon(Icon::new(IconName::Terminal).size(IconSize::XSmall).color(Color::Muted))
                            .tooltip(Tooltip::text("Opens the terminal of the agent review in the Agent panel"))
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(FindingsEvent::OpenAgentTerminal))),
                    ),
                )
            })
    }

    fn render_facts(&self, cx: &App) -> Option<AnyElement> {
        if self.facts.is_empty() {
            return None;
        }
        let colors = cx.theme().colors();
        let facts = self.facts.iter().enumerate().map(|(ix, fact)| {
            let value_color = match fact.tone {
                FactTone::Plain => Color::Default,
                FactTone::Level(rank) => controls::severity_color(rank),
                FactTone::Accent => Color::Accent,
            };
            let (head, tail) = match fact.tone {
                FactTone::Level(_) => match fact.value.split_once(" · ") {
                    Some((level, reason)) => (level.to_string(), Some(reason.to_string())),
                    None => (fact.value.clone(), None),
                },
                FactTone::Accent => (sentence_case(&fact.value), None),
                FactTone::Plain => (fact.value.clone(), None),
            };
            v_flex()
                .id(("findings-fact", ix))
                .flex_1()
                .min_w(px(140.))
                .gap_0p5()
                .when_some(fact.detail.clone(), |column, detail| column.tooltip(Tooltip::text(detail)))
                .child(Label::new(fact.label).size(LabelSize::Small).color(Color::Muted).single_line())
                .child(
                    h_flex()
                        .min_w_0()
                        .gap_1()
                        .child(Label::new(head).color(value_color).truncate())
                        .when_some(tail, |row, tail| {
                            row.child(Label::new("·").color(Color::Muted))
                                .child(div().min_w_0().child(Label::new(tail).truncate()))
                        }),
                )
        });
        Some(
            h_flex()
                .debug_selector(|| "findings-facts".into())
                .w_full()
                .flex_wrap()
                .px(px(10.5))
                .py(px(7.))
                .gap(px(14.))
                .rounded_md()
                .border_1()
                .border_color(colors.border_variant)
                .bg(colors.surface_background)
                .children(facts)
                .into_any_element(),
        )
    }

    fn render_heading(id: &'static str, title: &'static str, note: String) -> impl IntoElement {
        h_flex()
            .debug_selector(move || id.into())
            .w_full()
            .flex_wrap()
            .pt(px(7.))
            .gap_x(px(7.))
            .items_baseline()
            .child(Label::new(title).weight(FontWeight::SEMIBOLD))
            .child(Label::new(note).size(LabelSize::Small).color(Color::Muted))
    }

    fn render_card(&self, card: &FindingCard, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let colors = cx.theme().colors();
        let number = card.number;
        // The card text is in the UI size, smaller than the summary above it.
        let mut style = MarkdownStyle::themed(MarkdownFont::Editor, window, cx);
        style.container_style.text.color = Some(colors.text);
        let font_size = TextSize::Default.rems(cx);
        style.base_text_style.font_size = font_size.into();
        style.container_style.text.font_size = Some(font_size.into());
        style.base_text_style.line_height = gpui::relative(1.5);
        let body = self.bodies.get(&card.key).map(|(_, markdown)| markdown.clone());
        let tick = if card.ticked { ToggleState::Selected } else { ToggleState::Unselected };
        let selected = self.current == Some(number);
        v_flex()
            .id(("finding-card", number))
            .w_full()
            .flex_none()
            .px(px(10.5))
            .py(px(8.75))
            .gap(px(5.25))
            .rounded_md()
            .border_1()
            .border_color(if selected { colors.border_focused } else { colors.border_variant })
            // In a narrow pane the place and Edit wrap under the title.
            .child(
                h_flex()
                    .w_full()
                    .flex_wrap()
                    .gap(px(7.))
                    .child(
                        h_flex()
                            .flex_1()
                            .min_w(px(280.))
                            .gap(px(7.))
                            .child(
                                Checkbox::new(("finding-tick", number), tick)
                                    .on_click(cx.listener(move |this, _, _, cx| this.toggle_finding(number, cx))),
                            )
                            .child(Label::new(number.to_string()).size(LabelSize::Small).color(Color::Muted))
                            .children(card.severity.as_deref().map(|severity| controls::severity_chip(severity, cx)))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(Label::new(card.title.clone()).weight(FontWeight::SEMIBOLD)),
                            )
                            .when(card.edited, |row| {
                                row.child(Label::new("Edited").size(LabelSize::Small).color(Color::Accent))
                            }),
                    )
                    .child(
                        h_flex()
                            .flex_none()
                            .ml_auto()
                            .gap(px(7.))
                            .child(
                                Label::new(card.place.clone())
                                    .size(LabelSize::Small)
                                    .buffer_font(cx)
                                    .color(Color::Muted)
                                    .single_line(),
                            )
                            .child(
                                div().debug_selector(move || format!("finding-edit-{number}")).child(
                                    Button::new(("finding-edit", number), "Edit")
                                        .style(ButtonStyle::Subtle)
                                        .size(ButtonSize::Compact)
                                        .label_size(LabelSize::Small)
                                        .start_icon(Icon::new(IconName::Pencil).size(IconSize::XSmall).color(Color::Muted))
                                        .tooltip(Tooltip::text("Opens the finding in its own tab"))
                                        .on_click(cx.listener(move |this, _, _, cx| this.edit_finding(number, cx))),
                                ),
                            )
                            .when(number <= 9, |row| {
                                row.child(
                                    div().w(px(21.)).flex_none().flex().justify_end().child(
                                        Label::new(format!("⌥{number}")).size(LabelSize::Small).color(Color::Muted),
                                    ),
                                )
                            }),
                    ),
            )
            .children(body.filter(|_| !card.body.is_empty()).map(|body| {
                div()
                    .pl(px(42.))
                    .child(MarkdownElement::new(body, style))
            }))
            .into_any_element()
    }

    fn render_file(&self, ix: usize, file: &ChangedFile, cx: &mut Context<Self>) -> AnyElement {
        let colors = cx.theme().colors();
        let hover = colors.ghost_element_hover;
        let open = self.open_files.contains(&file.path);
        let has_findings = !file.findings.is_empty();
        let toggle = {
            let path = file.path.clone();
            cx.listener(move |this, _, _, cx| this.toggle_file(&path, cx))
        };
        let row = h_flex()
            .id(("changed-file", ix))
            .w_full()
            .h(px(26.25))
            .px(px(7.))
            .gap(px(7.))
            .when(ix > 0, |row| row.border_t_1().border_color(colors.border_variant))
            .when(has_findings, |row| row.cursor_pointer().hover(move |style| style.bg(hover)).on_click(toggle))
            .child(
                Disclosure::new(("changed-file-disclosure", ix), open)
                    .disabled(!has_findings)
                    .on_click({
                        let path = file.path.clone();
                        cx.listener(move |this, _, _, cx| this.toggle_file(&path, cx))
                    }),
            )
            .child(Label::new(file.name.clone()).buffer_font(cx).single_line())
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(Label::new(file.folder.clone()).size(LabelSize::Small).buffer_font(cx).color(Color::Muted).truncate()),
            )
            .when(has_findings, |row| {
                let count = match file.findings.len() {
                    1 => "1 finding".to_string(),
                    count => format!("{count} findings"),
                };
                row.child(controls::chip(count, Color::Error, false, cx))
            })
            .child(Label::new(format!("+{}", file.added)).size(LabelSize::Small).buffer_font(cx).color(Color::Created))
            .child(Label::new(format!("-{}", file.removed)).size(LabelSize::Small).buffer_font(cx).color(Color::Deleted));
        let findings = file.findings.iter().map(|finding| {
            let number = finding.number;
            h_flex()
                .id(("changed-file-finding", number))
                .debug_selector(move || format!("changed-file-finding-{number}"))
                .w_full()
                .h(px(24.5))
                .pl(px(35.))
                .pr(px(7.))
                .gap(px(7.))
                .cursor_pointer()
                .hover(move |style| style.bg(hover))
                .tooltip(Tooltip::text("Opens the finding in its own tab"))
                .on_click(cx.listener(move |this, _, _, cx| this.edit_finding(number, cx)))
                .child(Label::new(number.to_string()).size(LabelSize::Small).color(Color::Muted))
                .child(
                    div()
                        .w(px(56.))
                        .flex_none()
                        .child(Label::new(finding.lines.clone()).size(LabelSize::Small).buffer_font(cx).color(Color::Muted)),
                )
                .child(div().flex_1().min_w_0().child(Label::new(finding.title.clone()).size(LabelSize::Small).truncate()))
        });
        v_flex()
            .w_full()
            .child(row)
            .when(open, |column| column.children(findings))
            .into_any_element()
    }

    fn render_files(&self, cx: &mut Context<Self>) -> AnyElement {
        let colors = cx.theme().colors();
        let border = colors.border_variant;
        let files: Vec<AnyElement> = self
            .page
            .files
            .iter()
            .enumerate()
            .map(|(ix, file)| self.render_file(ix, file, cx))
            .collect();
        v_flex()
            .debug_selector(|| "findings-changed-files".into())
            .w_full()
            .flex_none()
            .rounded_md()
            .border_1()
            .border_color(border)
            .overflow_hidden()
            .children(files)
            .into_any_element()
    }
}

/// "guided review needed" as "Guided review needed".
fn sentence_case(text: &str) -> String {
    let mut text = text.to_string();
    if let Some(first) = text.get_mut(0..1) {
        first.make_ascii_uppercase();
    }
    text
}

impl EventEmitter<FindingsEvent> for FindingsView {}
impl EventEmitter<ItemEvent> for FindingsView {}

impl Focusable for FindingsView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Item for FindingsView {
    type Event = ItemEvent;

    fn tab_icon(&self, _window: &Window, _cx: &App) -> Option<Icon> {
        Some(Icon::new(IconName::MagnifyingGlass).color(Color::Muted))
    }

    fn tab_tooltip_text(&self, _cx: &App) -> Option<SharedString> {
        Some(self.title.clone())
    }

    fn tab_content_text(&self, _detail: usize, _cx: &App) -> SharedString {
        self.title.clone()
    }

    fn to_item_events(event: &ItemEvent, f: &mut dyn FnMut(ItemEvent)) {
        f(*event)
    }
}

impl Render for FindingsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.theme().colors().clone();
        // The summary reads a step larger than the card text under it.
        let mut summary_style = MarkdownStyle::themed(MarkdownFont::Agent, window, cx);
        summary_style.container_style.text.color = Some(colors.text);
        let summary_size = TextSize::Large.rems(cx);
        summary_style.base_text_style.font_size = summary_size.into();
        summary_style.container_style.text.font_size = Some(summary_size.into());
        summary_style.base_text_style.line_height = gpui::relative(1.5);
        let cards: Vec<AnyElement> = self
            .page
            .cards
            .iter()
            .map(|card| self.render_card(card, window, cx))
            .collect();
        let no_findings = cards.is_empty().then(|| {
            Label::new("No findings above the floor.")
                .color(Color::Muted)
                .into_any_element()
        });
        let files_note = format!("{}. Findings open under their lines.", self.page.files_line);
        let has_files = !self.page.files.is_empty();
        v_flex()
            .key_context(FINDINGS_CONTEXT)
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|this, action: &GoToFinding, _, cx| this.edit_finding(action.0, cx)))
            .on_action(cx.listener(|this, _: &NextFinding, _, cx| this.step_finding(true, cx)))
            .on_action(cx.listener(|this, _: &PreviousFinding, _, cx| this.step_finding(false, cx)))
            .size_full()
            .bg(colors.editor_background)
            .child(self.render_status_bar(cx))
            .child(
                v_flex()
                    .id("findings-page")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll_handle)
                    .px(px(14.))
                    .pt(px(10.5))
                    .pb(px(21.))
                    .gap(px(10.5))
                    .children(self.summary.clone().map(|summary| {
                        div()
                            .debug_selector(|| "findings-summary".into())
                            .w_full()
                            .child(MarkdownElement::new(summary, summary_style))
                    }))
                    .children(self.render_facts(cx))
                    .child(Self::render_heading(
                        "findings-above-the-floor",
                        "Findings above the floor",
                        "High and Critical only. A tick puts the finding in the review draft.".to_string(),
                    ))
                    .children(cards)
                    .children(no_findings)
                    .when(has_files, |page| {
                        page.child(Self::render_heading("findings-changed-files-heading", "Changed files", files_note))
                            .child(self.render_files(cx))
                    }),
            )
    }
}

//! The Draft tab: every item of a round in one place. The open round can be
//! ticked and unticked here. A sent round stays readable, with its link.

use crate::{
    panel::ReviewPanel,
    review_round::{ItemResult, Round, RoundState, Source},
};
use editor::Editor;
use gpui::{
    App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable, FontWeight, IntoElement, KeyDownEvent,
    ObjectFit, Render, SharedString, WeakEntity, Window, img, px,
};
use ui::{Checkbox, ToggleState, Tooltip, prelude::*};
use workspace::{Item, item::ItemEvent};

pub struct DraftView {
    pr: u64,
    rounds: Vec<Round>,
    /// The round on screen, by number. `None` shows the newest.
    shown: Option<u32>,
    panel: WeakEntity<ReviewPanel>,
    /// The item whose text you are changing.
    editing: Option<ItemEdit>,
    focus_handle: FocusHandle,
}

struct ItemEdit {
    key: String,
    /// Only an acceptance test case has a title that you can change.
    title: Option<Entity<Editor>>,
    body: Entity<Editor>,
}

impl DraftView {
    pub fn new(pr: u64, rounds: Vec<Round>, panel: WeakEntity<ReviewPanel>, cx: &mut Context<Self>) -> Self {
        Self { pr, rounds, shown: None, panel, editing: None, focus_handle: cx.focus_handle() }
    }

    fn start_edit(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = self.shown_round().and_then(|round| round.items.iter().find(|item| item.key == key)).cloned()
        else {
            return;
        };
        let title = (item.source == Source::Manual).then(|| {
            let text = item.title.clone().unwrap_or_default();
            cx.new(|cx| {
                let mut editor = Editor::single_line(window, cx);
                editor.set_text(text, window, cx);
                editor
            })
        });
        let body = cx.new(|cx| {
            let mut editor = Editor::auto_height(2, 24, window, cx);
            editor.set_text(item.body.clone(), window, cx);
            editor
        });
        window.focus(&body.focus_handle(cx), cx);
        self.editing = Some(ItemEdit { key: item.key, title, body });
        cx.notify();
    }

    fn save_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(edit) = self.editing.take() else {
            return;
        };
        let title = edit.title.map(|title| title.read(cx).text(cx).trim().to_string());
        let body = edit.body.read(cx).text(cx);
        // Deferred, because the panel pushes the new rounds back into this view.
        // An update of this view from inside its own update panics.
        let panel = self.panel.clone();
        let key = edit.key;
        cx.defer(move |cx| {
            panel.update(cx, |panel, cx| panel.set_item_text(&key, title, body, cx)).ok();
        });
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    fn cancel_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.editing = None;
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    fn render_editor(&self, edit: &ItemEdit, cx: &mut Context<Self>) -> AnyElement {
        let colors = cx.theme().colors().clone();
        let field = |editor: Entity<Editor>| {
            div()
                .w_full()
                .px_2()
                .py_1p5()
                .rounded_md()
                .border_1()
                .border_color(colors.border_focused)
                .bg(colors.editor_background)
                .child(editor)
        };
        v_flex()
            .pl_6()
            .gap_1p5()
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                let keystroke = &event.keystroke;
                if keystroke.key == "escape" {
                    this.cancel_edit(window, cx);
                    cx.stop_propagation();
                } else if keystroke.key == "enter" && keystroke.modifiers.platform {
                    this.save_edit(window, cx);
                    cx.stop_propagation();
                }
            }))
            .children(edit.title.clone().map(field))
            .child(field(edit.body.clone()))
            .child(
                h_flex()
                    .gap_1()
                    .child(
                        Button::new("save-item-edit", "Save")
                            .style(ButtonStyle::Filled)
                            .label_size(LabelSize::Small)
                            .tooltip(Tooltip::text("⌘Enter"))
                            .on_click(cx.listener(|this, _, window, cx| this.save_edit(window, cx))),
                    )
                    .child(
                        Button::new("cancel-item-edit", "Cancel")
                            .style(ButtonStyle::Subtle)
                            .label_size(LabelSize::Small)
                            .tooltip(Tooltip::text("Esc"))
                            .on_click(cx.listener(|this, _, window, cx| this.cancel_edit(window, cx))),
                    ),
            )
            .into_any_element()
    }

    pub fn set_rounds(&mut self, rounds: Vec<Round>, cx: &mut Context<Self>) {
        if self.rounds != rounds {
            self.rounds = rounds;
            if !self.shown_round().is_some_and(Round::is_open) {
                self.editing = None;
            }
            cx.notify();
        }
    }

    fn shown_round(&self) -> Option<&Round> {
        match self.shown {
            Some(number) => self.rounds.iter().find(|round| round.number == number),
            None => self.rounds.last(),
        }
    }

    fn render_item(&self, round: &Round, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let item = &round.items[ix];
        let colors = cx.theme().colors().clone();
        let editable = round.is_open();
        let is_editing = self.editing.as_ref().is_some_and(|edit| edit.key == item.key);
        let key = item.key.clone();
        let source = match item.source {
            Source::Agent => "agent",
            Source::Manual => "acceptance test",
            Source::You => "you",
        };
        let place = match (&item.path, item.line) {
            (Some(path), Some(line)) => format!("{path}:{line}"),
            (Some(path), None) => path.clone(),
            _ => "review body".to_string(),
        };
        let result = item.carried.as_ref().and_then(|carried| carried.result.map(|result| (result, carried.evidence.clone())));
        let result_chip = result.as_ref().map(|(result, _)| {
            let (text, color) = match result {
                ItemResult::Fixed => ("Fixed", Color::Success),
                ItemResult::Partly => ("Partly", Color::Warning),
                ItemResult::NotAddressed => ("Not addressed", Color::Error),
                ItemResult::WillNotFix => ("Will not fix", Color::Muted),
                ItemResult::ResolvedWithoutChange => ("Resolved without change", Color::Muted),
                ItemResult::NoAnswer => ("No answer", Color::Error),
            };
            div()
                .px_1p5()
                .rounded_full()
                .border_1()
                .border_color(colors.border_variant)
                .child(Label::new(text).size(LabelSize::XSmall).color(color))
        });
        let panel = self.panel.clone();
        let include = item.include;
        let checkbox = Checkbox::new(("draft-item", ix), if include { ToggleState::Selected } else { ToggleState::Unselected })
            .disabled(!editable)
            .on_click(move |_, _, cx| {
                let key = key.clone();
                panel.update(cx, |panel, cx| panel.set_item_included(&key, !include, cx)).ok();
            });
        let must_fix = {
            let panel = self.panel.clone();
            let key = item.key.clone();
            let must = item.must_fix;
            Button::new(("must-fix", ix), if must { "Must fix" } else { "Agent decides" })
                .style(if must { ButtonStyle::Tinted(ui::TintColor::Error) } else { ButtonStyle::Subtle })
                .label_size(LabelSize::Small)
                .disabled(!editable)
                .tooltip(Tooltip::text("For a coding agent: must fix, or the agent decides and gives a reason"))
                .on_click(move |_, _, cx| {
                    panel.update(cx, |panel, cx| panel.set_item_must_fix(&key, !must, cx)).ok();
                })
        };
        let comment_url = round
            .sent
            .comment_ids
            .get(&item.key)
            .map(|_| round.sent.review_url.clone())
            .filter(|url| !url.is_empty());
        v_flex()
            .w_full()
            .p_3()
            .gap_1p5()
            .rounded_md()
            .border_1()
            .border_color(if include { colors.border } else { colors.border_variant })
            .bg(colors.editor_background)
            .when(!include, |card| card.opacity(0.6))
            .child(
                h_flex()
                    .w_full()
                    .gap_2()
                    .child(checkbox)
                    .children(item.severity.as_deref().map(|severity| crate::controls::severity_chip(severity, cx)))
                    .child(Label::new(source).size(LabelSize::Small).color(Color::Muted))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Label::new(item.title.clone().unwrap_or(place)).buffer_font(cx).truncate()),
                    )
                    .children(result_chip)
                    .when(round.destination == Some(crate::review_round::Destination::Agent), |row| row.child(must_fix))
                    .when(item.edited, |row| {
                        row.child(Label::new("Edited").size(LabelSize::Small).color(Color::Accent))
                    })
                    .when(editable && item.edited && !is_editing, |row| {
                        let panel = self.panel.clone();
                        let key = item.key.clone();
                        row.child(
                            Button::new(("undo-edit", ix), "Undo edit")
                                .style(ButtonStyle::Subtle)
                                .label_size(LabelSize::Small)
                                .tooltip(Tooltip::text("Puts back the text from the source"))
                                .on_click(move |_, _, cx| {
                                    panel.update(cx, |panel, cx| panel.undo_item_edit(&key, cx)).ok();
                                }),
                        )
                    })
                    .when(editable && !is_editing, |row| {
                        let key = item.key.clone();
                        row.child(
                            IconButton::new(("edit-item", ix), IconName::Pencil)
                                .icon_size(IconSize::Small)
                                .icon_color(Color::Muted)
                                .tooltip(Tooltip::text("Change the text"))
                                .on_click(cx.listener(move |this, _, window, cx| this.start_edit(&key, window, cx))),
                        )
                    })
                    .when(item.orphaned, |row| {
                        row.child(Label::new("source no longer has it").size(LabelSize::Small).color(Color::Warning))
                    })
                    .when_some(comment_url, |row, url| {
                        row.child(
                            Button::new(("view-comment", ix), "On GitHub")
                                .style(ButtonStyle::Subtle)
                                .label_size(LabelSize::Small)
                                .on_click(move |_, _, cx| cx.open_url(&url)),
                        )
                    }),
            )
            .child(match self.editing.as_ref().filter(|edit| edit.key == item.key) {
                Some(edit) => self.render_editor(edit, cx),
                None => div()
                    .pl_6()
                    .text_sm()
                    .text_color(colors.text)
                    .child(SharedString::from(item.body.trim().to_string()))
                    .into_any_element(),
            })
            .when_some(result.map(|(_, evidence)| evidence).filter(|evidence| !evidence.is_empty()), |card, evidence| {
                card.child(
                    div()
                        .ml_6()
                        .pl_2()
                        .border_l_2()
                        .border_color(colors.border)
                        .child(Label::new(format!("Verify: {evidence}")).size(LabelSize::Small).color(Color::Muted)),
                )
            })
            .when(!item.attachments.is_empty(), |card| {
                card.child(h_flex().pl_6().gap_2().flex_wrap().children(item.attachments.iter().map(|path| {
                    div()
                        .w(px(160.))
                        .h(px(100.))
                        .rounded_sm()
                        .overflow_hidden()
                        .border_1()
                        .border_color(colors.border_variant)
                        .child(img(path.clone()).size_full().object_fit(ObjectFit::Cover))
                })))
            })
            .into_any_element()
    }
}

impl EventEmitter<ItemEvent> for DraftView {}

impl Focusable for DraftView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Item for DraftView {
    type Event = ItemEvent;

    fn tab_icon(&self, _window: &Window, _cx: &App) -> Option<Icon> {
        Some(Icon::new(IconName::Send).color(Color::Accent))
    }

    fn tab_content_text(&self, _detail: usize, _cx: &App) -> SharedString {
        format!("Review draft · #{}", self.pr).into()
    }

    fn to_item_events(event: &ItemEvent, f: &mut dyn FnMut(ItemEvent)) {
        f(*event)
    }
}

impl Render for DraftView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.theme().colors().clone();
        let shown = self.shown_round().map(|round| round.number);
        let round_tabs = self.rounds.iter().map(|round| {
            let number = round.number;
            let state = match round.state {
                RoundState::Draft => "draft",
                RoundState::Pending => "pending",
                RoundState::Sending => "sending",
                RoundState::Sent => "sent",
                RoundState::Failed => "failed",
                RoundState::Partial => "partly sent",
                RoundState::Unknown => "checking",
            };
            Button::new(("round-tab", number as usize), format!("Round {number} · {state}"))
                .style(if Some(number) == shown { ButtonStyle::Filled } else { ButtonStyle::Subtle })
                .label_size(LabelSize::Small)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.shown = Some(number);
                    cx.notify();
                }))
        }).collect::<Vec<_>>();
        let round = self.shown_round().cloned();
        let body = match &round {
            None => v_flex()
                .p_6()
                .child(Label::new("No round yet. Tick findings, flag acceptance test cases, or add your comments.").color(Color::Muted))
                .into_any_element(),
            Some(round) => {
                let items: Vec<AnyElement> = (0..round.items.len()).map(|ix| self.render_item(round, ix, cx)).collect();
                let summary = round.summary.trim().to_string();
                v_flex()
                    .id("draft-items")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p_4()
                    .gap_3()
                    .w_full()
                    .max_w(px(980.))
                    .mx_auto()
                    .when(!round.is_open(), |list| {
                        list.child(
                            Label::new(match round.state {
                                RoundState::Sent => "This round is sent. It stays here as it went out.",
                                RoundState::Pending => "Pending on GitHub. Submit it from the Review panel.",
                                _ => "This round is on its way. Its items cannot change now.",
                            })
                            .size(LabelSize::Small)
                            .color(Color::Muted),
                        )
                    })
                    .child(
                        v_flex()
                            .gap_1()
                            .child(Label::new("SUMMARY").size(LabelSize::Small).color(Color::Muted))
                            .child(
                                div()
                                    .p_2()
                                    .rounded_sm()
                                    .border_1()
                                    .border_color(colors.border_variant)
                                    .text_sm()
                                    .text_color(if summary.is_empty() { colors.text_muted } else { colors.text })
                                    .child(SharedString::from(if summary.is_empty() {
                                        "No summary. Write it in the Review panel.".to_string()
                                    } else {
                                        summary
                                    })),
                            ),
                    )
                    .child(Label::new(format!("ITEMS · {}", round.items.len())).size(LabelSize::Small).color(Color::Muted))
                    .children(items)
                    .into_any_element()
            }
        };
        let link = round.as_ref().map(|round| round.sent.review_url.clone()).filter(|url| !url.is_empty());
        v_flex()
            .track_focus(&self.focus_handle)
            .size_full()
            .bg(colors.editor_background)
            .child(
                h_flex()
                    .w_full()
                    .px_4()
                    .py_2()
                    .gap_2()
                    .flex_wrap()
                    .border_b_1()
                    .border_color(colors.border_variant)
                    .bg(colors.title_bar_background)
                    .child(Label::new(format!("Review draft · PR #{}", self.pr)).weight(FontWeight::SEMIBOLD))
                    .child(div().flex_1())
                    .children(round_tabs)
                    .when_some(link, |row, url| {
                        row.child(
                            Button::new("draft-view-on-github", "View on GitHub")
                                .style(ButtonStyle::Outlined)
                                .label_size(LabelSize::Small)
                                .on_click(move |_, _, cx| cx.open_url(&url)),
                        )
                    }),
            )
            .child(body)
    }
}

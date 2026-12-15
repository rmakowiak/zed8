//! A review tab with nothing to show: while its review runs, before its
//! result, and when the review is done and found nothing. It opens at once
//! from the sidebar row, and the Review panel swaps it for the result tab
//! when the result comes.

use crate::{
    panel::ReviewPanel,
    review_state::{EmptyAction, EmptyTab, ReviewTab},
};
use gpui::{App, EventEmitter, FocusHandle, Focusable, SharedString, WeakEntity, Window, px};
use ui::{Indicator, prelude::*};
use util::ResultExt as _;
use workspace::item::{Item, ItemEvent};

pub struct ReviewTabEmpty {
    tab: ReviewTab,
    content: EmptyTab,
    panel: WeakEntity<ReviewPanel>,
    focus_handle: FocusHandle,
}

impl ReviewTabEmpty {
    pub fn new(
        tab: ReviewTab,
        content: EmptyTab,
        panel: WeakEntity<ReviewPanel>,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            tab,
            content,
            panel,
            focus_handle: cx.focus_handle(),
        }
    }

    pub fn tab(&self) -> ReviewTab {
        self.tab
    }

    #[cfg(test)]
    pub fn content(&self) -> &EmptyTab {
        &self.content
    }

    pub fn set_content(&mut self, content: EmptyTab, cx: &mut Context<Self>) {
        if self.content != content {
            self.content = content;
            cx.emit(ItemEvent::UpdateTab);
            cx.notify();
        }
    }

    fn action_button(&self, index: usize, action: EmptyAction) -> AnyElement {
        let id = format!("review-tab-empty-{index}");
        let button = match action {
            EmptyAction::OpenTheDiff => Button::new(id.clone(), action.label())
                .style(ButtonStyle::Subtle)
                .size(ButtonSize::Medium),
            _ => thread_board::empty_state_secondary(id.clone(), action.label()),
        };
        let panel = self.panel.clone();
        div()
            .debug_selector(move || id)
            .child(button.on_click(move |_, window, cx| {
                let panel = panel.clone();
                // The action may close this tab, so it runs after the click.
                window.defer(cx, move |window, cx| {
                    panel
                        .update(cx, |panel, cx| panel.run_empty_action(action, window, cx))
                        .log_err();
                });
            }))
            .into_any_element()
    }
}

impl EventEmitter<ItemEvent> for ReviewTabEmpty {}

impl Focusable for ReviewTabEmpty {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Item for ReviewTabEmpty {
    type Event = ItemEvent;

    fn tab_icon(&self, _window: &Window, _cx: &App) -> Option<Icon> {
        Some(Icon::new(IconName::File))
    }

    fn tab_content_text(&self, _detail: usize, _cx: &App) -> SharedString {
        self.content.title.clone().into()
    }

    fn to_item_events(event: &ItemEvent, f: &mut dyn FnMut(ItemEvent)) {
        f(*event)
    }
}

impl Render for ReviewTabEmpty {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.theme().colors();
        let status_color = self.content.status.tone.color();
        let empty = self.content.empty.clone();
        let mut state =
            thread_board::EmptyState::new("review-tab-empty", empty.tone, empty.title, empty.text);
        for (index, action) in empty.actions.into_iter().enumerate() {
            state = state.button(self.action_button(index, action));
        }
        v_flex()
            .key_context("ReviewTabEmpty")
            .track_focus(&self.focus_handle)
            .size_full()
            .bg(colors.editor_background)
            .child(
                h_flex()
                    .debug_selector(|| "review-tab-status".into())
                    .h(px(32.))
                    .flex_none()
                    .w_full()
                    .px(px(10.5))
                    .gap(px(7.))
                    .border_b_1()
                    .border_color(colors.border_variant)
                    .child(Indicator::dot().color(status_color))
                    .child(Label::new(self.content.status.line.clone()).color(status_color)),
            )
            .child(div().flex_1().min_h_0().child(state))
    }
}

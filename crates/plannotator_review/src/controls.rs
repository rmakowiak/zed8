//! The severity chip of a finding, drawn the same in every review view.

use gpui::{App, IntoElement, SharedString};
use ui::prelude::*;

/// A small chip with a finding's severity, colored from Critical (red) to Nit (muted).
/// The color of a severity, by its rank: red for Critical and High.
pub fn severity_color(rank: u8) -> Color {
    match rank {
        5 | 4 => Color::Error,
        3 => Color::Warning,
        2 => Color::Accent,
        _ => Color::Muted,
    }
}

pub fn severity_chip(severity: &str, cx: &App) -> impl IntoElement {
    let rank = crate::findings::severity_rank(severity);
    let mut label = severity.to_string();
    if let Some(first) = label.get_mut(0..1) {
        first.make_ascii_uppercase();
    }
    chip(label, severity_color(rank), rank == 5, cx)
}

/// A small chip with a colored border, filled for the strongest marks.
pub fn chip(label: impl Into<SharedString>, color: Color, filled: bool, cx: &App) -> impl IntoElement {
    div()
        .flex_none()
        .px_1()
        .rounded_sm()
        .border_1()
        .border_color(color.color(cx).opacity(0.5))
        .when(filled, |chip| chip.bg(color.color(cx).opacity(0.15)))
        .child(
            Label::new(label)
                .size(LabelSize::XSmall)
                .weight(gpui::FontWeight::SEMIBOLD)
                .color(color),
        )
}

/// "Mark done" or "Reopen" in the status bar of a review tab.
pub fn done_button(id: &'static str, control: crate::review_state::DoneControl) -> Button {
    use crate::review_state::DoneControl;
    let (label, icon, tooltip) = match control {
        DoneControl::MarkDone => ("Mark done", IconName::Check, "Ends this review: its thread shows Done"),
        DoneControl::Reopen => ("Reopen", IconName::RotateCcw, "Shows this review as its skill reports it again"),
    };
    Button::new(id, label)
        .style(ButtonStyle::Outlined)
        .size(ButtonSize::Compact)
        .start_icon(Icon::new(icon).size(IconSize::XSmall).color(Color::Muted))
        .tooltip(ui::Tooltip::text(tooltip))
}

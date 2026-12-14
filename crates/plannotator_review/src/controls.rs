//! The severity chip of a finding, drawn the same in every review view.

use gpui::{App, IntoElement};
use ui::prelude::*;

/// A small chip with a finding's severity, colored from Critical (red) to Nit (muted).
pub fn severity_chip(severity: &str, cx: &App) -> impl IntoElement {
    let color = match crate::findings::severity_rank(severity) {
        5 | 4 => Color::Error,
        3 => Color::Warning,
        2 => Color::Accent,
        _ => Color::Muted,
    };
    let mut label = severity.to_string();
    if let Some(first) = label.get_mut(0..1) {
        first.make_ascii_uppercase();
    }
    let rank = crate::findings::severity_rank(severity);
    div()
        .flex_none()
        .px_1()
        .rounded_sm()
        .border_1()
        .border_color(color.color(cx).opacity(0.5))
        .when(rank == 5, |chip| chip.bg(color.color(cx).opacity(0.15)))
        .child(
            Label::new(label)
                .size(LabelSize::XSmall)
                .weight(gpui::FontWeight::SEMIBOLD)
                .color(color),
        )
}

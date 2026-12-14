//! The header of the Review dock: the PR title, its author and base branch,
//! and the GitHub and Linear buttons.

use crate::review_state::DockHeader;
use gpui::FontWeight;
use ui::{Tooltip, prelude::*};

#[derive(IntoElement)]
pub(crate) struct DockHeaderBar {
    header: DockHeader,
    /// The PR head commit when the local HEAD is another commit.
    head_mismatch: Option<String>,
}

impl DockHeaderBar {
    pub(crate) fn new(header: DockHeader) -> Self {
        Self {
            header,
            head_mismatch: None,
        }
    }

    pub(crate) fn head_mismatch(mut self, pr_head: Option<String>) -> Self {
        self.head_mismatch = pr_head;
        self
    }
}

fn link_button(id: &'static str, label: &'static str) -> Button {
    Button::new(id, label)
        .style(ButtonStyle::Outlined)
        .end_icon(
            Icon::new(IconName::ArrowUpRight)
                .size(IconSize::XSmall)
                .color(Color::Muted),
        )
}

impl RenderOnce for DockHeaderBar {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let DockHeader {
            title,
            byline,
            pr_url,
            linear_url,
        } = self.header;
        let github = link_button("dock-github", "GitHub")
            .tooltip(Tooltip::text("Opens the PR on GitHub"))
            .on_click(move |_, _, cx| cx.open_url(&pr_url));
        let linear = match linear_url {
            Some(url) => link_button("dock-linear", "Linear")
                .tooltip(Tooltip::text("Opens the ticket in Linear"))
                .on_click(move |_, _, cx| cx.open_url(&url)),
            None => link_button("dock-linear", "Linear")
                .disabled(true)
                .tooltip(Tooltip::text(
                    "No ticket key in the branch name, the PR title or the PR body",
                )),
        };
        v_flex()
            .w_full()
            .flex_none()
            .p_2()
            .gap_1()
            .border_b_1()
            .border_color(cx.theme().colors().border_variant)
            .child(Label::new(title).weight(FontWeight::SEMIBOLD))
            .when(!byline.is_empty(), |header| {
                header.child(
                    Label::new(byline)
                        .size(LabelSize::Small)
                        .color(Color::Muted)
                        .truncate(),
                )
            })
            .when_some(self.head_mismatch, |header, pr_head| {
                header.child(
                    h_flex()
                        .gap_1()
                        .child(
                            Icon::new(IconName::Warning)
                                .size(IconSize::XSmall)
                                .color(Color::Warning),
                        )
                        .child(
                            Label::new(format!(
                                "Local HEAD is not the PR head ({}). Pull or push first.",
                                &pr_head[..pr_head.len().min(7)]
                            ))
                            .size(LabelSize::Small)
                            .color(Color::Warning),
                        ),
                )
            })
            .child(
                h_flex()
                    .pt_1()
                    .gap_1()
                    .child(div().debug_selector(|| "dock-github".into()).child(github))
                    .child(div().debug_selector(|| "dock-linear".into()).child(linear)),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{Modifiers, TestAppContext, VisualTestContext};
    use settings::SettingsStore;

    struct HeaderHost(DockHeader);

    impl Render for HeaderHost {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            v_flex()
                .size_full()
                .child(DockHeaderBar::new(self.0.clone()))
        }
    }

    fn header(linear_url: Option<&str>) -> DockHeader {
        DockHeader {
            title: "#47233 Add MCP exploratory QA skill and harness".into(),
            byline: "scdekov · base origin/master".into(),
            pr_url: "https://github.com/n8n-io/n8n/pull/47233".into(),
            linear_url: linear_url.map(str::to_string),
        }
    }

    fn open(header: DockHeader, cx: &mut TestAppContext) -> VisualTestContext {
        cx.update(|cx| {
            let store = SettingsStore::test(cx);
            cx.set_global(store);
            theme_settings::init(theme::LoadThemes::JustBase, cx);
        });
        let window = cx.add_window(|_, _| HeaderHost(header));
        let cx = VisualTestContext::from_window(window.into(), cx);
        cx.run_until_parked();
        cx
    }

    fn click(selector: &'static str, cx: &mut VisualTestContext) {
        let bounds = cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("no {selector} in the header"));
        cx.simulate_click(bounds.center(), Modifiers::none());
        cx.run_until_parked();
    }

    #[gpui::test]
    async fn the_github_button_opens_the_pr(cx: &mut TestAppContext) {
        let mut cx = open(header(None), cx);
        click("dock-github", &mut cx);
        assert_eq!(
            cx.opened_url().as_deref(),
            Some("https://github.com/n8n-io/n8n/pull/47233")
        );
    }

    #[gpui::test]
    async fn the_linear_button_opens_the_ticket(cx: &mut TestAppContext) {
        let mut cx = open(header(Some("https://linear.app/n8n/issue/CONTEXT-431")), cx);
        click("dock-linear", &mut cx);
        assert_eq!(
            cx.opened_url().as_deref(),
            Some("https://linear.app/n8n/issue/CONTEXT-431")
        );
    }

    #[gpui::test]
    async fn without_a_ticket_key_the_linear_button_opens_nothing(cx: &mut TestAppContext) {
        let mut cx = open(header(None), cx);
        click("dock-linear", &mut cx);
        assert_eq!(cx.opened_url(), None);
    }
}

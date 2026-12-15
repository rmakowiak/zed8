//! Review requests in Up next (`zed8/UP_NEXT_REVIEWS.md`).

use super::{OpenPreview, StartWork, WorkPanel};
use crate::{SwapFlags, chip, preview::{age, purple}, section, swap_rows, worktree_chip};
use gpui::{AnyElement, App, Context, MouseButton, Window};
use n8n_worktree_manager::{
    Manager,
    github::Checks,
    linear::{IssueRow, IssueSummary, row_with_worktree},
    reviews::{ReviewCache, ReviewPr, ReviewRow, build_review_view},
};
use plannotator_review::OpenReview;
use std::collections::HashSet;
use ui::{Chip, prelude::*};

/// A review row of Up next, with what the panel needs to draw it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ReviewEntry {
    /// The row as the issue rows see it: the issue (or the PR as one) and
    /// the worktree with its setup state.
    pub row: IssueRow,
    pub review: ReviewRow,
    /// Where the review is in Zed8, from `plannotator_review::up_next_chip`.
    pub chip: Option<String>,
}

impl ReviewEntry {
    /// The PR that the row is about: the first that asks for my review.
    pub fn pr(&self) -> Option<&ReviewPr> {
        self.review.prs.iter().find(|pr| pr.requested).or_else(|| self.review.prs.first())
    }

    /// What Enter opens in the Review panel. A review with no worktree yet
    /// starts the agent review, the acceptance test and the guided review.
    pub fn target(&self) -> OpenReview {
        if self.row.worktree.is_none() {
            return OpenReview::RunAll;
        }
        OpenReview::for_chip(self.chip.as_deref())
    }

    pub fn start_label(&self) -> &'static str {
        if self.row.worktree.is_some() { "Open review" } else { "Start review" }
    }

    pub fn matches(&self, filter: &str) -> bool {
        let number = filter.trim_start_matches('#');
        self.review.id.to_lowercase().contains(filter)
            || self.review.title().to_lowercase().contains(filter)
            || self.review.prs.iter().any(|pr| {
                pr.author.to_lowercase().contains(filter) || (!number.is_empty() && pr.number.to_string().contains(number))
            })
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct ReviewEntries {
    pub requested: Vec<ReviewEntry>,
    pub waiting: Vec<ReviewEntry>,
}

impl ReviewEntries {
    pub fn find(&self, id: &str) -> Option<&ReviewEntry> {
        self.requested.iter().chain(&self.waiting).find(|entry| entry.review.id == id)
    }

    /// My own issues that sit in Review requested.
    pub fn own_keys(&self) -> HashSet<String> {
        self.requested
            .iter()
            .filter(|entry| entry.review.own_issue)
            .map(|entry| entry.review.id.clone())
            .collect()
    }
}

/// Joins the cached review PRs with my issues and the worktrees, and reads
/// the review state of each row. Reads files, so it runs in the background.
pub(crate) fn compute_entries(manager: &Manager, cache: &ReviewCache, mine: &[IssueRow]) -> ReviewEntries {
    let worktrees = manager.list().unwrap_or_default();
    let hidden = manager.hidden_reviews();
    let view = build_review_view(&cache.prs, &cache.issues, mine, &worktrees, &hidden, &|name, number| {
        plannotator_review::review_folder_of(name, u64::from(number))
    });
    let entry = |review: ReviewRow| {
        let pr = review.prs.iter().find(|pr| pr.requested).or_else(|| review.prs.first());
        let issue = review.issue.clone().unwrap_or_else(|| IssueSummary {
            identifier: review.id.clone(),
            title: review.title(),
            status: String::new(),
            status_type: String::new(),
            project: None,
            url: pr.map(|pr| pr.url.clone()).unwrap_or_default(),
            branch_name: pr.map(|pr| pr.head_ref.clone()),
            assignee: None,
            priority: 0,
            team: None,
        });
        let meta = review.worktree.as_ref().and_then(|name| worktrees.iter().find(|meta| &meta.name == name));
        let row = row_with_worktree(issue, meta);
        let root = row.worktree.as_ref().map(|name| manager.checkout_dir(name));
        let chip = pr.and_then(|pr| {
            plannotator_review::up_next_chip(u64::from(pr.number), root.as_deref())
        });
        ReviewEntry { row, review, chip }
    };
    ReviewEntries {
        requested: view.requested.into_iter().map(entry).collect(),
        waiting: view.waiting.into_iter().map(entry).collect(),
    }
}

/// `swap_rows` for the two review sections: an entry that moved from
/// Review requested to waiting on author leaves its section in the swap.
pub(crate) fn swap_entries(old: &ReviewEntries, new: ReviewEntries) -> (ReviewEntries, SwapFlags) {
    const REQUESTED: &str = "requested";
    const WAITING: &str = "waiting";
    let old: Vec<(&str, ReviewEntry)> = old
        .requested
        .iter()
        .map(|entry| (REQUESTED, entry.clone()))
        .chain(old.waiting.iter().map(|entry| (WAITING, entry.clone())))
        .collect();
    let new: Vec<(&str, ReviewEntry)> = new
        .requested
        .into_iter()
        .map(|entry| (REQUESTED, entry))
        .chain(new.waiting.into_iter().map(|entry| (WAITING, entry)))
        .collect();
    let (entries, flags) = swap_rows(&old, new, |(_, entry)| &entry.review.id, |(section, _)| section);
    let (requested, waiting): (Vec<_>, Vec<_>) =
        entries.into_iter().partition(|(section, _)| *section == REQUESTED);
    let entries = ReviewEntries {
        requested: requested.into_iter().map(|(_, entry)| entry).collect(),
        waiting: waiting.into_iter().map(|(_, entry)| entry).collect(),
    };
    (entries, flags)
}

fn pr_chip(pr: &ReviewPr, cx: &App) -> Chip {
    let (text, color) = match pr.checks {
        Checks::Passing => ("CI passing", Color::Success),
        Checks::Failing => ("CI failing", Color::Error),
        Checks::Pending => ("CI running", Color::Warning),
        Checks::None => ("no CI", Color::Muted),
    };
    chip(format!("#{} · {text}", pr.number), Some(color), cx)
}

impl WorkPanel {
    /// The teams of my own issues. A review row of another team names its team.
    fn my_teams(&self) -> HashSet<String> {
        self.rows.iter().filter_map(|row| row.issue.team.clone()).collect()
    }

    pub(super) fn filtered_reviews(&self, waiting: bool, filter: &str) -> Vec<ReviewEntry> {
        let entries = if waiting { &self.review_entries.waiting } else { &self.review_entries.requested };
        entries.iter().filter(|entry| filter.is_empty() || entry.matches(filter)).cloned().collect()
    }

    pub(super) fn selected_review(&self) -> Option<&ReviewEntry> {
        self.review_entries.find(self.selected.as_deref()?)
    }

    /// "Review requested · N" with its rows, or the empty text, and the
    /// GitHub error with the age of the cache.
    pub(super) fn render_requested(&self, filter: &str, ix: &mut usize, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let entries = self.filtered_reviews(false, filter);
        let title = if self.reviews_loaded {
            format!("REVIEW REQUESTED · {}", entries.len())
        } else {
            "REVIEW REQUESTED".to_string()
        };
        let mut elements = vec![
            h_flex()
                .px_3()
                .pt_3()
                .pb_1()
                .gap_1p5()
                .child(Icon::new(IconName::PullRequest).size(IconSize::XSmall).color(Color::Custom(purple())))
                .child(
                    Label::new(title)
                        .size(LabelSize::Small)
                        .weight(gpui::FontWeight::SEMIBOLD)
                        .color(Color::Custom(purple())),
                )
                .into_any_element(),
        ];
        if !self.reviews_loaded {
            elements.extend((0..2).map(|_| super::placeholder_row(true, cx)));
            return elements;
        }
        if let Some(error) = &self.review_error {
            let from = self
                .reviews
                .as_ref()
                .map(|cache| age(&cache.fetched_at))
                .filter(|age| !age.is_empty())
                .map(|age| format!(" The list is from {age} ago."))
                .unwrap_or_default();
            elements.push(
                div()
                    .mx_2p5()
                    .mb_1()
                    .px_2()
                    .py_1p5()
                    .rounded_sm()
                    .bg(Color::Error.color(cx).opacity(0.12))
                    .child(
                        Label::new(format!("{error}.{from} Fix it, then refresh."))
                            .size(LabelSize::Small)
                            .color(Color::Error),
                    )
                    .into_any_element(),
            );
        }
        if entries.is_empty() {
            elements.push(
                div()
                    .px_3()
                    .pb_1p5()
                    .child(Label::new("No review waits on you.").size(LabelSize::Small).color(Color::Muted))
                    .into_any_element(),
            );
        }
        for entry in &entries {
            elements.push(self.render_review_row(*ix, entry, false, cx));
            *ix += 1;
        }
        elements
    }

    /// "Reviewed, waiting on author · N", folded at start.
    pub(super) fn render_waiting(&self, filter: &str, ix: &mut usize, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let entries = self.filtered_reviews(true, filter);
        if entries.is_empty() {
            return Vec::new();
        }
        let open = self.waiting_open;
        let mut elements = vec![
            h_flex()
                .id("work-panel-waiting-toggle")
                .mt_3()
                .mx_1p5()
                .px_1p5()
                .pt_2()
                .gap_1p5()
                .border_t_1()
                .border_color(cx.theme().colors().border_variant)
                .cursor_pointer()
                .on_click(cx.listener(|panel, _, _, cx| {
                    panel.waiting_open = !panel.waiting_open;
                    cx.notify();
                }))
                .child(
                    Icon::new(if open { IconName::ChevronDown } else { IconName::ChevronRight })
                        .size(IconSize::XSmall)
                        .color(Color::Muted),
                )
                .child(section(format!("Reviewed, waiting on author · {}", entries.len())).p_0())
                .into_any_element(),
        ];
        if open {
            for entry in &entries {
                elements.push(self.render_review_row(*ix, entry, true, cx));
                *ix += 1;
            }
        }
        elements
    }

    fn render_review_row(&self, ix: usize, entry: &ReviewEntry, waiting: bool, cx: &mut Context<Self>) -> AnyElement {
        let review = &entry.review;
        let id = review.id.clone();
        let selected = self.selected.as_deref() == Some(id.as_str());
        let tag = if waiting {
            chip(review.waiting_tag(), Some(Color::Muted), cx)
        } else if review.re_requested() {
            chip("Re-review", Some(Color::Custom(purple())), cx)
        } else {
            chip("Review", Some(Color::Custom(purple())), cx)
        };
        let team = review
            .issue
            .as_ref()
            .and_then(|issue| issue.team.clone())
            .filter(|team| !self.my_teams().contains(team));
        let mut chips: Vec<AnyElement> = review.prs.iter().map(|pr| pr_chip(pr, cx).into_any_element()).collect();
        match worktree_chip(&entry.row, cx) {
            Some(worktree) => chips.push(worktree.into_any_element()),
            None => chips.push(chip("No worktree", Some(Color::Muted), cx).into_any_element()),
        }
        if let Some(state) = &entry.chip {
            chips.push(chip(state.clone(), Some(Color::Success), cx).into_any_element());
        }
        let meta = entry.pr().map(|pr| {
            let author = if review.own_issue { format!("{} on your issue", pr.author) } else { pr.author.clone() };
            if waiting {
                let mut line = match &pr.my_last_review_at {
                    Some(at) => format!("{author} · reviewed {} ago", age(at)),
                    None => author,
                };
                if pr.commits_since_review > 0 {
                    line.push_str(&format!(" · {} since", commits(pr.commits_since_review)));
                }
                line
            } else if pr.re_requested() {
                let asked = pr.requested_at.as_deref().map(|at| format!(" · asked again {} ago", age(at))).unwrap_or_default();
                format!("{author} · {} since your review{asked}", commits(pr.commits_since_review))
            } else {
                let asked = pr.requested_at.as_deref().map(|at| format!(" · requested {} ago", age(at))).unwrap_or_default();
                format!("{author}{asked} · +{} −{}", pr.additions, pr.deletions)
            }
        });
        let is_new = self.new_keys.contains(&id);
        let flashing = self.flashing.contains(&id);
        let click_id = id.clone();
        let menu_id = id.clone();
        let button_id = id.clone();
        let bounds = self.selected_bounds.clone();
        v_flex()
            .id(("work-panel-review", ix))
            .group("work-panel-row")
            .relative()
            .mx_1p5()
            .px_3()
            .py_2()
            .gap_1()
            .rounded_md()
            .cursor_pointer()
            .when(selected, |this| this.bg(cx.theme().colors().element_selected))
            .when(!selected, |this| {
                this.bg(cx.theme().colors().element_hover.opacity(0.5))
                    .hover(|style| style.bg(cx.theme().colors().element_hover))
            })
            .when(flashing, |this| this.bg(super::flash_color(cx)))
            .on_click(cx.listener(move |panel, _, window, cx| {
                panel.selected = Some(click_id.clone());
                window.focus(&panel.focus_handle, cx);
                panel.open_preview(&OpenPreview, window, cx);
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |panel, event: &gpui::MouseDownEvent, window, cx| {
                    panel.selected = Some(menu_id.clone());
                    window.focus(&panel.focus_handle, cx);
                    panel.deploy_actions(event.position, window, cx);
                }),
            )
            .when(selected, |this| {
                this.child(
                    gpui::canvas(move |row_bounds, _, _| bounds.set(Some(row_bounds)), |_, _, _, _| {})
                        .absolute()
                        .size_full(),
                )
            })
            .child(
                h_flex()
                    .gap_2()
                    .child(Label::new(id).size(LabelSize::Small).color(Color::Muted).buffer_font(cx))
                    .when(is_new, |this| this.child(super::new_chip(cx)))
                    .when_some(team, |this, team| {
                        this.child(Label::new(format!("· {team}")).size(LabelSize::Small).color(Color::Muted))
                    })
                    .child(div().ml_auto().child(tag)),
            )
            .child(Label::new(review.title()))
            // The button stays in the layout while hidden, so the row does not
            // change height when the pointer enters it.
            .child(
                h_flex()
                    .gap_1p5()
                    .items_end()
                    .child(h_flex().gap_1p5().flex_wrap().children(chips))
                    .child(
                        div()
                            .ml_auto()
                            .flex_none()
                            .invisible()
                            .group_hover("work-panel-row", |style| style.visible())
                            .child(
                                Button::new(("work-panel-review-start", ix), entry.start_label())
                                    .label_size(LabelSize::Small)
                                    .style(ButtonStyle::Filled)
                                    .on_click(cx.listener(move |panel, _, window, cx| {
                                        panel.selected = Some(button_id.clone());
                                        panel.start_work(&StartWork, window, cx);
                                        cx.stop_propagation();
                                    })),
                            ),
                    ),
            )
            .when_some(meta, |this, meta| {
                this.child(Label::new(meta).size(LabelSize::Small).color(Color::Muted))
            })
            .into_any_element()
    }

    /// Hides the selected review until GitHub asks again.
    pub(super) fn hide_selected_review(&mut self, cx: &mut Context<Self>) {
        let (Some(manager), Some(pr)) = (self.manager.clone(), self.selected_review().and_then(|entry| entry.pr().cloned()))
        else {
            return;
        };
        if let Err(error) = manager.hide_review(pr.number, pr.requested_at.clone()) {
            self.error = Some(format!("{error:#}"));
        }
        self.review_entries.requested.retain(|entry| !entry.review.prs.iter().any(|known| known.number == pr.number));
        self.review_entries.waiting.retain(|entry| !entry.review.prs.iter().any(|known| known.number == pr.number));
        self.selected = self.visible_rows(cx).first().map(|row| row.issue.identifier.clone());
        cx.notify();
    }

    pub(super) fn start_selected_review(&mut self, target: Option<OpenReview>, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let (Some(manager), Some(entry)) = (self.manager.clone(), self.selected_review().cloned()) else {
            return false;
        };
        let target = target.unwrap_or_else(|| entry.target());
        crate::start::start_review(self.workspace.clone(), manager, &entry, target, window, cx);
        true
    }
}

fn commits(count: u32) -> String {
    match count {
        1 => "1 commit".to_string(),
        count => format!("{count} commits"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use n8n_worktree_manager::reviews::ReviewPr;

    fn entry(chip: Option<&str>) -> ReviewEntry {
        let pr = ReviewPr {
            number: 44017,
            title: "feat: Import skills".to_string(),
            url: String::new(),
            author: "n8n-cat-bot".to_string(),
            head_ref: "cat-bot/run-1".to_string(),
            head_oid: String::new(),
            additions: 0,
            deletions: 0,
            checks: Checks::None,
            keys: Vec::new(),
            requested: true,
            requested_at: None,
            my_last_review_at: None,
            commits_since_review: 0,
            in_merge_queue: false,
            updated_at: String::new(),
            reviewers: Vec::new(),
        };
        let review = ReviewRow { id: "CONTEXT-430".to_string(), issue: None, own_issue: false, prs: vec![pr], worktree: None };
        let issue = IssueSummary {
            identifier: review.id.clone(),
            title: review.title(),
            status: String::new(),
            status_type: String::new(),
            project: None,
            url: String::new(),
            branch_name: None,
            assignee: None,
            priority: 0,
            team: None,
        };
        ReviewEntry { row: row_with_worktree(issue, None), review, chip: chip.map(str::to_string) }
    }

    #[test]
    fn the_filter_matches_key_title_author_and_pr_number() {
        let entry = entry(None);
        for filter in ["context-430", "import", "cat-bot", "#44017", "4401"] {
            assert!(entry.matches(filter), "{filter}");
        }
        assert!(!entry.matches("vite"));
    }

    fn with_worktree(chip: Option<&str>) -> ReviewEntry {
        let mut entry = entry(chip);
        entry.row.worktree = Some("context-430".to_string());
        entry
    }

    #[test]
    fn enter_opens_the_view_that_the_chip_names() {
        assert_eq!(with_worktree(Some("Agent review · 14 findings")).target(), OpenReview::Findings);
        assert_eq!(with_worktree(Some("Agent review · running")).target(), OpenReview::Panel);
        assert_eq!(with_worktree(Some("Draft · 5 items")).target(), OpenReview::Draft);
        assert_eq!(with_worktree(Some("Pending on GitHub")).target(), OpenReview::Draft);
        assert_eq!(with_worktree(None).target(), OpenReview::Panel);
        assert_eq!(with_worktree(None).start_label(), "Open review");
    }

    fn entry_with_id(id: &str) -> ReviewEntry {
        let mut entry = entry(None);
        entry.review.id = id.to_string();
        entry
    }

    fn ids(entries: &[ReviewEntry]) -> Vec<&str> {
        entries.iter().map(|entry| entry.review.id.as_str()).collect()
    }

    #[test]
    fn a_review_swap_keeps_the_order_and_moves_a_reviewed_pr_to_waiting() {
        let old = ReviewEntries {
            requested: vec![entry_with_id("A-1"), entry_with_id("A-2"), entry_with_id("A-3")],
            waiting: vec![entry_with_id("A-4")],
        };
        let new = ReviewEntries {
            requested: vec![entry_with_id("A-5"), entry_with_id("A-3"), entry_with_id("A-1")],
            waiting: vec![entry_with_id("A-2"), entry_with_id("A-4")],
        };

        let (entries, flags) = swap_entries(&old, new);

        assert_eq!(ids(&entries.requested), ["A-1", "A-3", "A-5"]);
        assert_eq!(ids(&entries.waiting), ["A-4", "A-2"]);
        assert_eq!(flags.new, HashSet::from_iter(["A-5".to_string()]));
        assert_eq!(flags.changed, HashSet::from_iter(["A-2".to_string()]));
    }

    #[test]
    fn a_new_review_starts_all_three_reviews() {
        assert_eq!(entry(None).target(), OpenReview::RunAll);
        assert_eq!(entry(None).start_label(), "Start review");
    }
}

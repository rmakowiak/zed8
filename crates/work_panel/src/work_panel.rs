//! The Work panel (Zed8): your Linear issues, with the worktree that works on
//! each one. The data comes from the `n8n_worktree_manager` crate, the same
//! source as the CLI and Raycast Workbench.

mod auto_stop;
mod cleanup;
mod panel;
mod preview;
mod services_panel;
mod start;

use gpui::{App, AppContext as _, KeyBinding, transparent_black};
use n8n_worktree_manager::{
    github::{Checks, PrStatus},
    linear::IssueRow,
};
use ui::{Chip, prelude::*};
use std::collections::HashSet;
use workspace::Workspace;

pub use services_panel::ServicesPanel;
pub use panel::{
    AskClaude, CopyBranch, CopyKeyAndTitle, CopyUrl, LinearStatus, OpenInLinear, OpenPreview,
    StartWork, ToggleActions, ToggleFocus, WorkPanel,
};

/// The key context of the issue list. The filter box is outside it, so
/// Space and Enter type there as usual.
const LIST_CONTEXT: &str = "WorkPanelList";

pub fn init(cx: &mut App) {
    auto_stop::init(cx);
    start::init_setup_rows(cx);
    cx.bind_keys([
        KeyBinding::new("up", menu::SelectPrevious, Some(LIST_CONTEXT)),
        KeyBinding::new("down", menu::SelectNext, Some(LIST_CONTEXT)),
        KeyBinding::new("enter", StartWork, Some(LIST_CONTEXT)),
        KeyBinding::new("space", OpenPreview, Some(LIST_CONTEXT)),
        KeyBinding::new("cmd-.", ToggleActions, Some(LIST_CONTEXT)),
        KeyBinding::new("cmd-o", OpenInLinear, Some(LIST_CONTEXT)),
        KeyBinding::new("cmd-j", AskClaude, Some(LIST_CONTEXT)),
        KeyBinding::new("cmd-shift-c", CopyBranch, Some(LIST_CONTEXT)),
        KeyBinding::new("cmd-shift-.", CopyKeyAndTitle, Some(LIST_CONTEXT)),
        KeyBinding::new("cmd-shift-,", CopyUrl, Some(LIST_CONTEXT)),
        KeyBinding::new("enter", StartWork, Some("IssuePreview")),
        KeyBinding::new("up", menu::SelectPrevious, Some(services_panel::TREE_CONTEXT)),
        KeyBinding::new("down", menu::SelectNext, Some(services_panel::TREE_CONTEXT)),
        KeyBinding::new("enter", menu::Confirm, Some(services_panel::TREE_CONTEXT)),
    ]);
    cx.observe_new(|workspace: &mut Workspace, window, cx| {
        workspace.register_action(|workspace, _: &ToggleFocus, window, cx| {
            workspace.toggle_panel_focus::<WorkPanel>(window, cx);
        });
        workspace.register_action(|workspace, _: &services_panel::ToggleFocus, window, cx| {
            workspace.toggle_panel_focus::<ServicesPanel>(window, cx);
        });
        let Some(window) = window else {
            return;
        };
        let handle = cx.entity().downgrade();
        let services = cx.new(|cx| ServicesPanel::new(handle.clone(), window, cx));
        workspace.add_panel(services, window, cx);
        let panel = cx.new(|cx| WorkPanel::new(handle, window, cx));
        let status = cx.new(|cx| LinearStatus::new(panel.clone(), cx));
        workspace.add_panel(panel, window, cx);
        workspace
            .status_bar()
            .update(cx, |bar, cx| bar.add_right_item(status, window, cx));
    })
    .detach();
}

/// The order of the status groups. Statuses that are not here come after,
/// in the order Linear returned them.
const STATUS_ORDER: &[&str] = &[
    "Ready for pick up",
    "In Progress",
    "Testing & Review",
    "To be released",
    "Draft",
    "Backlog",
    "Triage",
];

/// These groups show even when they are empty.
const ALWAYS_SHOWN: &[&str] = &["Ready for pick up", "In Progress"];

/// The issues grouped by status, in `STATUS_ORDER`. The groups in
/// `ALWAYS_SHOWN` are there even with no issue.
pub(crate) fn group_by_status(rows: &[IssueRow]) -> Vec<(String, Vec<IssueRow>)> {
    let mut groups: Vec<(String, Vec<IssueRow>)> = ALWAYS_SHOWN
        .iter()
        .map(|status| (status.to_string(), Vec::new()))
        .collect();
    for row in rows {
        match groups
            .iter_mut()
            .find(|(status, _)| status.eq_ignore_ascii_case(&row.issue.status))
        {
            Some((_, group)) => group.push(row.clone()),
            None => groups.push((row.issue.status.clone(), vec![row.clone()])),
        }
    }
    let rank = |status: &str| {
        STATUS_ORDER
            .iter()
            .position(|known| known.eq_ignore_ascii_case(status))
            .unwrap_or(STATUS_ORDER.len())
    };
    // A stable sort keeps the Linear order among unknown statuses.
    groups.sort_by_key(|(status, _)| rank(status));
    groups
}

/// What a swap of new data changed, by row key.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct SwapFlags {
    /// Rows that were not there before. They show a "New" tag.
    pub new: HashSet<String>,
    /// Rows whose data or section changed. They flash once.
    pub changed: HashSet<String>,
}

impl SwapFlags {
    pub fn extend(&mut self, other: SwapFlags) {
        self.new.extend(other.new);
        self.changed.extend(other.changed);
    }
}

/// Swaps `new` in for `old` in one step, so that rows do not jump: a row
/// that stays in its section keeps its place among the old rows, and a row
/// that is new, or that moved to another section, goes after them, so to
/// the end of its section. A row that is not in `new` goes.
pub(crate) fn swap_rows<T: PartialEq>(
    old: &[T],
    new: Vec<T>,
    key: impl Fn(&T) -> &str,
    section: impl Fn(&T) -> &str,
) -> (Vec<T>, SwapFlags) {
    let mut flags = SwapFlags::default();
    let mut remaining: Vec<Option<T>> = new.into_iter().map(Some).collect();
    let mut rows = Vec::with_capacity(remaining.len());
    for old_row in old {
        let same_place = remaining.iter_mut().find(|slot| {
            slot.as_ref().is_some_and(|row| {
                key(row) == key(old_row) && section(row).eq_ignore_ascii_case(section(old_row))
            })
        });
        if let Some(row) = same_place.and_then(Option::take) {
            if &row != old_row {
                flags.changed.insert(key(&row).to_string());
            }
            rows.push(row);
        }
    }
    for row in remaining.into_iter().flatten() {
        let row_key = key(&row).to_string();
        if old.iter().any(|old_row| key(old_row) == row_key) {
            flags.changed.insert(row_key);
        } else {
            flags.new.insert(row_key);
        }
        rows.push(row);
    }
    (rows, flags)
}

pub(crate) fn is_ready(status: &str) -> bool {
    status.eq_ignore_ascii_case("Ready for pick up")
}

pub(crate) fn priority_label(priority: u8) -> &'static str {
    match priority {
        1 => "Urgent",
        2 => "High",
        3 => "Medium",
        4 => "Low",
        _ => "No priority",
    }
}

/// An uppercase section title, like the mockups' `.sec`.
pub(crate) fn section(text: impl Into<String>) -> Div {
    h_flex().px_3().pt_3().pb_1().child(
        Label::new(text.into().to_uppercase())
            .size(LabelSize::Small)
            .weight(gpui::FontWeight::SEMIBOLD)
            .color(Color::Muted),
    )
}

/// A small outlined chip. A color tints the text and the border.
pub(crate) fn chip(text: impl Into<SharedString>, color: Option<Color>, cx: &App) -> Chip {
    let chip = Chip::new(text).bg_color(transparent_black());
    match color {
        Some(color) => chip
            .label_color(color)
            .border_color(color.color(cx).opacity(0.45)),
        None => chip,
    }
}

/// The status chip: ○ for not started, ◐ for started, with the colors of the
/// mockups.
pub(crate) fn status_chip(status: &str, cx: &App) -> Chip {
    let lower = status.to_lowercase();
    let (glyph, color) = if is_ready(status) || lower == "todo" || lower == "backlog" {
        ("○", Some(Color::Warning))
    } else if lower.contains("progress") {
        ("◐", Some(Color::Warning))
    } else if lower.contains("done") || lower.contains("released") {
        ("●", Some(Color::Success))
    } else {
        ("◐", None)
    };
    chip(format!("{glyph} {status}"), color, cx)
}

/// "PR ✓ CI", "PR ✕ CI" and so on.
pub(crate) fn pr_chip(pr: &PrStatus, cx: &App) -> Chip {
    if pr.state == "MERGED" {
        return chip("PR merged", Some(Color::Accent), cx);
    }
    if pr.state == "CLOSED" {
        return chip("PR closed", Some(Color::Muted), cx);
    }
    match pr.checks {
        Checks::Passing => chip("PR ✓ CI", Some(Color::Success), cx),
        Checks::Failing => chip("PR ✕ CI", Some(Color::Error), cx),
        Checks::Pending => chip("PR ● CI", Some(Color::Warning), cx),
        Checks::None => chip("PR", None, cx),
    }
}

/// "⎇ worktree", with the setup step while it runs or where it failed.
pub(crate) fn worktree_chip(row: &IssueRow, cx: &App) -> Option<Chip> {
    row.worktree.as_ref()?;
    let setup = row.setup.as_deref().unwrap_or("done");
    Some(if setup.starts_with("failed") {
        chip(format!("⎇ worktree · setup {setup}"), Some(Color::Error), cx)
    } else if setup == "done" {
        chip("⎇ worktree", None, cx)
    } else {
        let (done, total) = row.setup_progress.unwrap_or_default();
        chip(
            format!("⎇ worktree · setting up {done}/{total}"),
            Some(Color::Accent),
            cx,
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use n8n_worktree_manager::linear::IssueSummary;

    fn row(key: &str, status: &str) -> IssueRow {
        IssueRow {
            issue: IssueSummary {
                identifier: key.to_string(),
                title: String::new(),
                status: status.to_string(),
                status_type: String::new(),
                project: None,
                url: String::new(),
                branch_name: None,
                assignee: None,
                priority: 0,
                team: None,
            },
            worktree: None,
            setup: None,
            setup_progress: None,
        }
    }

    fn keys(rows: &[IssueRow]) -> Vec<(String, Vec<String>)> {
        group_by_status(rows)
            .into_iter()
            .map(|(status, rows)| {
                let keys = rows.into_iter().map(|row| row.issue.identifier).collect();
                (status, keys)
            })
            .collect()
    }

    #[test]
    fn groups_follow_the_status_order_and_unknown_statuses_come_last() {
        let rows = [
            row("A-1", "Testing & Review"),
            row("A-2", "Blocked"),
            row("A-3", "Ready for pick up"),
            row("A-4", "Testing & Review"),
            row("A-5", "In Progress"),
        ];

        assert_eq!(
            keys(&rows),
            [
                ("Ready for pick up".to_string(), vec!["A-3".to_string()]),
                ("In Progress".to_string(), vec!["A-5".to_string()]),
                (
                    "Testing & Review".to_string(),
                    vec!["A-1".to_string(), "A-4".to_string()]
                ),
                ("Blocked".to_string(), vec!["A-2".to_string()]),
            ]
        );
    }

    fn titled(key: &str, status: &str, title: &str) -> IssueRow {
        let mut row = row(key, status);
        row.issue.title = title.to_string();
        row
    }

    fn swap(old: &[IssueRow], new: Vec<IssueRow>) -> (Vec<(String, Vec<String>)>, SwapFlags) {
        let (rows, flags) = swap_rows(old, new, |row| &row.issue.identifier, |row| &row.issue.status);
        (keys(&rows), flags)
    }

    fn set(keys: &[&str]) -> HashSet<String> {
        keys.iter().map(|key| key.to_string()).collect()
    }

    #[test]
    fn a_swap_keeps_the_order_of_the_rows_it_had() {
        let old = [row("A-1", "In Progress"), row("A-2", "In Progress"), row("A-3", "In Progress")];
        let new = vec![row("A-3", "In Progress"), row("A-1", "In Progress"), row("A-2", "In Progress")];

        let (groups, flags) = swap(&old, new);

        assert_eq!(groups[1], ("In Progress".to_string(), vec!["A-1".into(), "A-2".into(), "A-3".into()]));
        assert_eq!(flags, SwapFlags::default());
    }

    #[test]
    fn a_new_row_goes_to_the_end_of_its_section() {
        let old = [row("A-1", "Ready for pick up"), row("A-2", "Ready for pick up"), row("A-3", "In Progress")];
        let new = vec![
            row("A-9", "Ready for pick up"),
            row("A-1", "Ready for pick up"),
            row("A-2", "Ready for pick up"),
            row("A-3", "In Progress"),
        ];

        let (groups, flags) = swap(&old, new);

        assert_eq!(
            groups[0],
            ("Ready for pick up".to_string(), vec!["A-1".into(), "A-2".into(), "A-9".into()])
        );
        assert_eq!(flags.new, set(&["A-9"]));
        assert!(flags.changed.is_empty());
    }

    #[test]
    fn a_row_that_changed_status_leaves_its_section_in_the_same_swap() {
        let old = [
            row("A-1", "In Progress"),
            row("A-2", "In Progress"),
            row("A-3", "Testing & Review"),
        ];
        let new = vec![
            row("A-1", "Testing & Review"),
            row("A-2", "In Progress"),
            row("A-3", "Testing & Review"),
        ];

        let (groups, flags) = swap(&old, new);

        assert_eq!(
            groups,
            [
                ("Ready for pick up".to_string(), vec![]),
                ("In Progress".to_string(), vec!["A-2".into()]),
                ("Testing & Review".to_string(), vec!["A-3".into(), "A-1".into()]),
            ]
        );
        assert_eq!(flags.changed, set(&["A-1"]));
        assert!(flags.new.is_empty());
    }

    #[test]
    fn a_changed_row_keeps_its_place_and_a_removed_row_goes() {
        let old = [
            titled("A-1", "In Progress", "Old title"),
            row("A-2", "In Progress"),
            row("A-3", "In Progress"),
        ];
        let new = vec![row("A-3", "In Progress"), titled("A-1", "In Progress", "New title")];

        let (rows, flags) = swap_rows(&old, new, |row| &row.issue.identifier, |row| &row.issue.status);

        let titles: Vec<(&str, &str)> = rows
            .iter()
            .map(|row| (row.issue.identifier.as_str(), row.issue.title.as_str()))
            .collect();
        assert_eq!(titles, [("A-1", "New title"), ("A-3", "")]);
        assert_eq!(flags.changed, set(&["A-1"]));
        assert!(flags.new.is_empty());
    }

    #[test]
    fn ready_and_in_progress_show_even_when_empty() {
        let rows = [row("A-1", "Testing & Review")];

        assert_eq!(
            keys(&rows),
            [
                ("Ready for pick up".to_string(), vec![]),
                ("In Progress".to_string(), vec![]),
                ("Testing & Review".to_string(), vec!["A-1".to_string()]),
            ]
        );
    }
}

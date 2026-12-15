//! The status filters under the search box of the threads sidebar: All,
//! Done, Waits, Running and Stuck, each with the count of its rows.

use crate::ThreadState;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum StatusFilter {
    #[default]
    All,
    Done,
    Waits,
    Running,
    Stuck,
}

impl StatusFilter {
    pub const ALL_FILTERS: [StatusFilter; 5] = [
        StatusFilter::All,
        StatusFilter::Done,
        StatusFilter::Waits,
        StatusFilter::Running,
        StatusFilter::Stuck,
    ];

    pub fn label(self) -> &'static str {
        match self {
            StatusFilter::All => "All",
            StatusFilter::Done => "Done",
            StatusFilter::Waits => "Waits",
            StatusFilter::Running => "Running",
            StatusFilter::Stuck => "Stuck",
        }
    }

    /// The state of the rows the filter keeps. None for All.
    pub fn state(self) -> Option<ThreadState> {
        match self {
            StatusFilter::All => None,
            StatusFilter::Done => Some(ThreadState::Done),
            StatusFilter::Waits => Some(ThreadState::Waiting),
            StatusFilter::Running => Some(ThreadState::Running),
            StatusFilter::Stuck => Some(ThreadState::Stuck),
        }
    }

    /// Whether a row in `state` shows under this filter. A row with no
    /// state shows only under All.
    pub fn keeps(self, state: Option<ThreadState>) -> bool {
        match self.state() {
            None => true,
            Some(wanted) => state == Some(wanted),
        }
    }

    /// What the sidebar says when this filter keeps no row.
    pub fn no_match(self, counts: &FilterCounts) -> EmptyFilter {
        let title = match self {
            StatusFilter::All => "No threads yet",
            StatusFilter::Done => "No thread is done",
            StatusFilter::Waits => "No thread waits on you",
            StatusFilter::Running => "No thread is running",
            StatusFilter::Stuck => "No thread is stuck",
        };
        let tail = match self {
            StatusFilter::All => {
                "Threads show here, grouped by worktree. Start work on an issue in the Work tab, or start a thread here."
            }
            StatusFilter::Done => "Nothing has finished yet.",
            StatusFilter::Waits => "Nothing needs you now.",
            StatusFilter::Running => "Nothing runs now.",
            StatusFilter::Stuck => "Nothing is stuck.",
        };
        let mut parts = Vec::new();
        for filter in StatusFilter::ALL_FILTERS {
            let count = counts.get(filter);
            if filter == StatusFilter::All || filter == self || count == 0 {
                continue;
            }
            let one = count == 1;
            let verb = match filter {
                StatusFilter::Done | StatusFilter::All => {
                    if one {
                        "is done"
                    } else {
                        "are done"
                    }
                }
                StatusFilter::Waits => {
                    if one {
                        "waits on you"
                    } else {
                        "wait on you"
                    }
                }
                StatusFilter::Running => {
                    if one {
                        "is running"
                    } else {
                        "are running"
                    }
                }
                StatusFilter::Stuck => {
                    if one {
                        "is stuck"
                    } else {
                        "are stuck"
                    }
                }
            };
            if parts.is_empty() {
                let noun = if one { "thread" } else { "threads" };
                parts.push(format!("{count} {noun} {verb}"));
            } else {
                parts.push(format!("{count} {verb}"));
            }
        }
        let text = if parts.is_empty() {
            tail.to_string()
        } else {
            format!("{}. {tail}", parts.join(", "))
        };
        EmptyFilter {
            title: title.to_string(),
            text,
        }
    }
}

/// The rows of the sidebar by state, before the status filter.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FilterCounts {
    all: usize,
    done: usize,
    waiting: usize,
    running: usize,
    stuck: usize,
}

impl FilterCounts {
    pub fn of(states: impl IntoIterator<Item = Option<ThreadState>>) -> Self {
        let mut counts = Self::default();
        for state in states {
            counts.all += 1;
            match state {
                Some(ThreadState::Done) => counts.done += 1,
                Some(ThreadState::Waiting) => counts.waiting += 1,
                Some(ThreadState::Running) => counts.running += 1,
                Some(ThreadState::Stuck) => counts.stuck += 1,
                None => {}
            }
        }
        counts
    }

    pub fn get(&self, filter: StatusFilter) -> usize {
        match filter {
            StatusFilter::All => self.all,
            StatusFilter::Done => self.done,
            StatusFilter::Waits => self.waiting,
            StatusFilter::Running => self.running,
            StatusFilter::Stuck => self.stuck,
        }
    }

    pub fn is_enabled(&self, filter: StatusFilter) -> bool {
        self.get(filter) > 0
    }

    /// The filters the bar shows: All, the selected one, and each one with a
    /// row. With all five the bar wraps in a narrow sidebar, and a filter
    /// with no row cannot be picked anyway.
    pub fn shown(&self, selected: StatusFilter) -> Vec<StatusFilter> {
        StatusFilter::ALL_FILTERS
            .into_iter()
            .filter(|filter| {
                *filter == StatusFilter::All || *filter == selected || self.is_enabled(*filter)
            })
            .collect()
    }
}

/// The empty state of a filter with no match.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EmptyFilter {
    pub title: String,
    pub text: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use ThreadState::*;

    fn counts(states: &[Option<ThreadState>]) -> FilterCounts {
        FilterCounts::of(states.iter().copied())
    }

    #[test]
    fn the_filters_come_in_the_order_of_the_board() {
        let labels: Vec<_> = StatusFilter::ALL_FILTERS
            .iter()
            .map(|filter| filter.label())
            .collect();
        assert_eq!(labels, ["All", "Done", "Waits", "Running", "Stuck"]);
    }

    #[test]
    fn the_bar_shows_all_the_selected_filter_and_each_filter_with_a_row() {
        let counts = counts(&[Some(Done), Some(Done), Some(Done), None, None]);
        assert_eq!(
            counts.shown(StatusFilter::All),
            [StatusFilter::All, StatusFilter::Done]
        );
        assert_eq!(
            counts.shown(StatusFilter::Stuck),
            [StatusFilter::All, StatusFilter::Done, StatusFilter::Stuck]
        );
    }

    #[test]
    fn each_filter_counts_the_rows_in_its_state() {
        let counts = counts(&[Some(Done), Some(Done), Some(Waiting), Some(Running), None]);
        assert_eq!(counts.get(StatusFilter::All), 5);
        assert_eq!(counts.get(StatusFilter::Done), 2);
        assert_eq!(counts.get(StatusFilter::Waits), 1);
        assert_eq!(counts.get(StatusFilter::Running), 1);
        assert_eq!(counts.get(StatusFilter::Stuck), 0);
    }

    #[test]
    fn a_filter_with_no_thread_is_disabled() {
        let counts = counts(&[Some(Done), Some(Done), Some(Done), Some(Done)]);
        assert!(counts.is_enabled(StatusFilter::All));
        assert!(counts.is_enabled(StatusFilter::Done));
        assert!(!counts.is_enabled(StatusFilter::Waits));
        assert!(!counts.is_enabled(StatusFilter::Running));
        assert!(!counts.is_enabled(StatusFilter::Stuck));
    }

    #[test]
    fn all_keeps_every_row_and_a_state_filter_keeps_its_state() {
        assert!(StatusFilter::All.keeps(None));
        assert!(StatusFilter::All.keeps(Some(Stuck)));
        assert!(StatusFilter::Waits.keeps(Some(Waiting)));
        assert!(!StatusFilter::Waits.keeps(Some(Done)));
        assert!(!StatusFilter::Waits.keeps(None));
        assert!(StatusFilter::Stuck.keeps(Some(Stuck)));
    }

    #[test]
    fn a_sidebar_with_no_threads_says_where_threads_come_from() {
        let empty = StatusFilter::All.no_match(&counts(&[]));
        assert_eq!(empty.title, "No threads yet");
        assert_eq!(
            empty.text,
            "Threads show here, grouped by worktree. Start work on an issue in the Work tab, or start a thread here."
        );
    }

    #[test]
    fn a_waits_filter_with_no_match_says_what_the_threads_do() {
        let counts = counts(&[Some(Done), Some(Done), Some(Done), Some(Done)]);
        let empty = StatusFilter::Waits.no_match(&counts);
        assert_eq!(empty.title, "No thread waits on you");
        assert_eq!(empty.text, "4 threads are done. Nothing needs you now.");
    }

    #[test]
    fn a_filter_with_no_match_names_each_other_state_with_threads() {
        let counts = counts(&[Some(Done), Some(Waiting), Some(Running), Some(Running)]);
        let empty = StatusFilter::Stuck.no_match(&counts);
        assert_eq!(empty.title, "No thread is stuck");
        assert_eq!(
            empty.text,
            "1 thread is done, 1 waits on you, 2 are running. Nothing is stuck."
        );
    }
}

//! The pieces the threads sidebar draws: the state line of a row, the
//! counts and tokens of a worktree heading and the counts in the footer.

use crate::{
    ThreadBoard, ThreadSnapshot, ThreadState, ThreadView, format_tokens,
    review_row::{ReviewRow, ReviewStep, RunNextAction, StepState, ThreadKind, review_row},
    status_filter::{EmptyFilter, FilterCounts, StatusFilter},
    worktree_setup::{SetupEnd, SetupHeadingStatus, SetupRow},
};
use agent_ui::TerminalId;
use chrono::Utc;
use gpui::{App, FocusHandle, Hsla, SharedString, Window, prelude::*, px};
use std::rc::Rc;
use ui::{
    Button, ButtonLike, ButtonStyle, Color, Label, LabelCommon as _, LabelSize, ThreadItem,
    TintColor, Tooltip, h_flex, prelude::*, v_flex,
};

/// The terminal threads under one worktree heading of the sidebar.
#[derive(Clone)]
pub struct BoardGroup {
    pub name: SharedString,
    pub threads: Vec<BoardThread>,
}

/// What a row needs from the sidebar to show the next action of a selected
/// row that waits on you.
#[derive(Clone)]
pub struct RowContext {
    pub selected: bool,
    /// The workspace of the thread, which runs the next action.
    pub workspace_focus: FocusHandle,
    pub open_thread: Rc<dyn Fn(&mut Window, &mut App)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BoardThread {
    pub terminal_id: TerminalId,
    pub title: SharedString,
    pub notified: bool,
}

fn state_color(state: ThreadState, cx: &App) -> Hsla {
    let status = cx.theme().status();
    match state {
        ThreadState::Waiting => status.warning,
        ThreadState::Running => status.info,
        ThreadState::Stuck => status.error,
        ThreadState::Done => status.success,
    }
}

fn dot(color: Hsla) -> impl IntoElement {
    div().flex_none().size(px(6.)).rounded_full().bg(color)
}

fn view_of(
    terminal_id: TerminalId,
    notified: bool,
    cx: &App,
) -> Option<(ThreadView, ThreadSnapshot)> {
    let board = ThreadBoard::global(cx)?;
    let board = board.read(cx);
    let view = board.view(terminal_id, notified, Utc::now())?;
    let snapshot = board.snapshot(terminal_id)?.clone();
    Some((view, snapshot))
}

/// The state that the row of a terminal thread shows: the state of its
/// review row when it has one, or the state the board reads.
pub fn thread_state(terminal_id: TerminalId, notified: bool, cx: &App) -> Option<ThreadState> {
    if let Some(row) = review_row(terminal_id, cx) {
        return Some(shown_row(terminal_id, notified, row, cx).state);
    }
    let board = ThreadBoard::global(cx)?;
    let state = board
        .read(cx)
        .view(terminal_id, notified, Utc::now())
        .map(|view| view.state);
    state
}

/// A review row as the sidebar shows it: a gate makes it wait on you, and a
/// stuck thread or an exited Claude makes it stuck.
fn shown_row(terminal_id: TerminalId, notified: bool, row: ReviewRow, cx: &App) -> ReviewRow {
    let Some(board) = ThreadBoard::global(cx) else {
        return row;
    };
    let board = board.read(cx);
    let row = match board.gate(terminal_id) {
        Some(label) => return row.waiting_on(label),
        None => row,
    };
    let (state, line) = board
        .view(terminal_id, notified, Utc::now())
        .map(|view| (Some(view.state), view.line))
        .unwrap_or_default();
    row.with_thread(state, line, board.exited(terminal_id))
}

/// Adds the state line, the elapsed time and the tokens to a terminal row.
/// A review thread also gets its kind and its steps. `age` shows when the
/// thread has no elapsed time.
pub fn decorate_row(
    item: ThreadItem,
    terminal_id: TerminalId,
    notified: bool,
    age: SharedString,
    context: RowContext,
    cx: &App,
) -> ThreadItem {
    if let Some(row) = review_row(terminal_id, cx) {
        return decorate_review_row(item, terminal_id, notified, row, age, context, cx);
    }
    let Some((view, snapshot)) = view_of(terminal_id, notified, cx) else {
        return item;
    };
    let color = state_color(view.state, cx);
    let line = state_line(
        color,
        view.state,
        view.line.clone(),
        snapshot.spend.tokens.total(),
        cx,
    );
    item.icon(IconName::Terminal)
        .icon_tile()
        .metadata_slot(line)
        .when_some(view.elapsed, |item, elapsed| {
            item.end_slot(
                Label::new(elapsed)
                    .size(LabelSize::XSmall)
                    .color(Color::Muted),
            )
        })
        .when(view.state == ThreadState::Done, |item| {
            item.title_label_color(Color::Muted)
        })
}

/// A dot in the state color, the line, and the tokens of the thread.
fn state_line(
    color: Hsla,
    state: ThreadState,
    line: SharedString,
    tokens: u64,
    cx: &App,
) -> impl IntoElement {
    let text_color = match state {
        ThreadState::Done => Color::Muted,
        _ => Color::Custom(color),
    };
    h_flex()
        .w_full()
        .min_w_0()
        .gap_1()
        .child(dot(color))
        .child(
            div().flex_1().min_w_0().child(
                Label::new(line)
                    .size(LabelSize::Small)
                    .color(text_color)
                    .truncate(),
            ),
        )
        .when(tokens > 0, |this| {
            this.child(
                Label::new(format_tokens(tokens))
                    .size(LabelSize::XSmall)
                    .color(Color::Muted)
                    .buffer_font(cx),
            )
        })
}

fn kind_style(kind: ThreadKind, cx: &App) -> (IconName, Hsla) {
    match kind {
        ThreadKind::AgentReview => (IconName::MagnifyingGlass, cx.theme().colors().text_accent),
        ThreadKind::AcceptanceTest => (
            IconName::Flask,
            cx.theme().players().color_for_participant(5).cursor,
        ),
        ThreadKind::GuidedReview => (
            IconName::Book,
            cx.theme().players().color_for_participant(3).cursor,
        ),
    }
}

fn step_color(state: StepState, cx: &App) -> Hsla {
    let status = cx.theme().status();
    match state {
        StepState::Done => status.success,
        StepState::Now => status.warning,
        StepState::Running => status.info,
        StepState::Failed => status.error,
        StepState::ToDo => cx.theme().colors().element_background,
    }
}

/// One bar and one label for each step, the bar in the color of its state.
fn steps(steps: &[ReviewStep], cx: &App) -> impl IntoElement {
    h_flex()
        .w_full()
        .min_w_0()
        .gap(px(2.))
        .pt(px(3.5))
        .children(steps.iter().map(|step| {
            let label_color = match step.state {
                StepState::ToDo => Color::Placeholder,
                StepState::Now => Color::Warning,
                _ => Color::Muted,
            };
            v_flex()
                .flex_1()
                .min_w_0()
                .gap(px(2.))
                .child(
                    div()
                        .h(px(3.))
                        .w_full()
                        .rounded_sm()
                        .bg(step_color(step.state, cx)),
                )
                .child(
                    Label::new(step.label.clone())
                        .size(LabelSize::XSmall)
                        .color(label_color)
                        .truncate(),
                )
        }))
}

/// The next action of a selected row that waits on you, such as "Review 3
/// findings", and a button that opens its thread.
fn next_action(
    terminal_id: TerminalId,
    label: SharedString,
    context: RowContext,
) -> impl IntoElement {
    let RowContext {
        workspace_focus,
        open_thread,
        ..
    } = context;
    h_flex()
        .gap(px(3.5))
        .pt(px(3.5))
        .pb(px(1.75))
        .child(
            Button::new("review-row-next-action", label)
                .style(ButtonStyle::Tinted(TintColor::Warning))
                .on_click(move |_, window, cx| {
                    workspace_focus.dispatch_action(
                        &RunNextAction {
                            terminal_id: terminal_id.to_key_string(),
                        },
                        window,
                        cx,
                    );
                }),
        )
        .child(
            Button::new("review-row-open-thread", "Open thread")
                .color(Color::Muted)
                .on_click(move |_, window, cx| open_thread(window, cx)),
        )
}

fn decorate_review_row(
    item: ThreadItem,
    terminal_id: TerminalId,
    notified: bool,
    row: ReviewRow,
    age: SharedString,
    context: RowContext,
    cx: &App,
) -> ThreadItem {
    let row = shown_row(terminal_id, notified, row, cx);
    let view = view_of(terminal_id, notified, cx);
    let tokens = view
        .as_ref()
        .map_or(0, |(_, snapshot)| snapshot.spend.tokens.total());
    let time = view.and_then(|(view, _)| view.elapsed).unwrap_or(age);
    let (icon, kind_color) = kind_style(row.kind, cx);
    let metadata = v_flex()
        .w_full()
        .min_w_0()
        .gap(px(1.75))
        .child(state_line(
            state_color(row.state, cx),
            row.state,
            row.line.clone(),
            tokens,
            cx,
        ))
        .when(!row.steps.is_empty(), |this| {
            this.child(steps(&row.steps, cx))
        })
        .when_some(
            row.next_action
                .clone()
                .filter(|_| context.selected && row.state == ThreadState::Waiting),
            |this, label| this.child(next_action(terminal_id, label, context.clone())),
        );
    item.icon(icon)
        .icon_color(Color::Custom(kind_color))
        .icon_tile()
        .tile_background(kind_color.opacity(0.15))
        .metadata_slot(metadata)
        .when(!time.is_empty(), |item| {
            item.end_slot(Label::new(time).size(LabelSize::XSmall).color(Color::Muted))
        })
        .when(row.state == ThreadState::Done, |item| {
            item.title_label_color(Color::Muted)
        })
}

/// The Setup row of a worktree that Zed builds: the state line, the six
/// steps, and the age or "Retry setup" at the right end. Every state has the
/// same three lines, so the row keeps its height.
pub fn decorate_setup_row(
    item: ThreadItem,
    row: &SetupRow,
    on_retry: impl Fn(&mut Window, &mut App) + 'static,
    cx: &App,
) -> ThreadItem {
    let metadata = v_flex()
        .w_full()
        .min_w_0()
        .gap(px(1.75))
        .child(state_line(
            state_color(row.state, cx),
            row.state,
            row.line.clone(),
            0,
            cx,
        ))
        .child(steps(&row.steps, cx));
    let item = item
        .icon(IconName::Terminal)
        .icon_tile()
        .metadata_slot(metadata);
    match &row.end {
        SetupEnd::Nothing => item,
        SetupEnd::Age(age) => item.end_slot(
            Label::new(age.clone())
                .size(LabelSize::XSmall)
                .color(Color::Muted),
        ),
        SetupEnd::Retry => item.end_slot(
            Button::new("setup-retry", "Retry setup")
                .style(ButtonStyle::Outlined)
                .size(ButtonSize::Compact)
                .label_size(LabelSize::Small)
                .start_icon(Icon::new(IconName::RotateCcw).size(IconSize::XSmall))
                .tooltip(Tooltip::text("Run the setup again from the failed step"))
                .on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    on_retry(window, cx);
                }),
        ),
    }
}

/// The setup status next to the name in a worktree heading.
pub fn setup_heading_label(status: SetupHeadingStatus) -> impl IntoElement {
    let color = match status {
        SetupHeadingStatus::CreatingCheckout | SetupHeadingStatus::Building => Color::Info,
        SetupHeadingStatus::Failed => Color::Error,
    };
    Label::new(status.label())
        .size(LabelSize::XSmall)
        .color(color)
}

fn count_pill(count: usize, color: Hsla, label: String, cx: &App) -> impl IntoElement {
    div()
        .id(SharedString::from(label.clone()))
        .flex_none()
        .min_w(px(16.))
        .h(px(16.))
        .px_1()
        .rounded_full()
        .bg(color)
        .flex()
        .items_center()
        .justify_center()
        .child(
            Label::new(count.to_string())
                .size(LabelSize::XSmall)
                .color(Color::Custom(cx.theme().colors().panel_background)),
        )
        .tooltip(Tooltip::text(label))
}

/// The counts on a worktree heading: threads that wait on you, stuck
/// threads, and the tokens of the group. None when no thread has a state.
pub fn heading_badges(threads: &[BoardThread], cx: &App) -> Option<AnyElement> {
    let board = ThreadBoard::global(cx)?;
    let board = board.read(cx);
    let now = Utc::now();
    let (mut waiting, mut stuck) = (0, 0);
    for thread in threads {
        match board
            .view(thread.terminal_id, thread.notified, now)
            .map(|view| view.state)
        {
            Some(ThreadState::Waiting) => waiting += 1,
            Some(ThreadState::Stuck) => stuck += 1,
            _ => {}
        }
    }
    if waiting == 0 && stuck == 0 {
        return None;
    }
    let status = cx.theme().status();
    Some(
        h_flex()
            .flex_none()
            .gap_1()
            .when(waiting > 0, |this| {
                this.child(count_pill(
                    waiting,
                    status.warning,
                    format!("{waiting} waiting on you"),
                    cx,
                ))
            })
            .when(stuck > 0, |this| {
                this.child(count_pill(
                    stuck,
                    status.error,
                    format!("{stuck} stuck"),
                    cx,
                ))
            })
            .into_any_element(),
    )
}

/// The tokens of the threads under a worktree heading.
pub fn group_tokens(threads: &[BoardThread], cx: &App) -> u64 {
    let Some(board) = ThreadBoard::global(cx) else {
        return 0;
    };
    board
        .read(cx)
        .tokens_of(threads.iter().map(|thread| thread.terminal_id))
}

/// The footer: how many threads run, wait and are stuck.
pub fn footer(groups: Vec<BoardGroup>, cx: &App) -> Option<AnyElement> {
    let board = ThreadBoard::global(cx)?;
    let read = board.read(cx);
    let now = Utc::now();
    let (mut running, mut waiting, mut stuck) = (0, 0, 0);
    for thread in groups.iter().flat_map(|group| &group.threads) {
        match read
            .view(thread.terminal_id, thread.notified, now)
            .map(|view| view.state)
        {
            Some(ThreadState::Running) => running += 1,
            Some(ThreadState::Waiting) => waiting += 1,
            Some(ThreadState::Stuck) => stuck += 1,
            _ => {}
        }
    }
    if running == 0 && waiting == 0 && stuck == 0 {
        return None;
    }
    let status = cx.theme().status();
    let count = |count: usize, color: Hsla, label: &'static str| {
        h_flex()
            .id(label)
            .gap_1()
            .child(dot(color))
            .child(
                Label::new(count.to_string())
                    .size(LabelSize::XSmall)
                    .color(Color::Muted),
            )
            .tooltip(Tooltip::text(label))
    };
    Some(
        h_flex()
            .gap_2()
            .when(running > 0, |this| {
                this.child(count(running, status.info, "Running"))
            })
            .when(waiting > 0, |this| {
                this.child(count(waiting, status.warning, "Waiting on you"))
            })
            .when(stuck > 0, |this| {
                this.child(count(stuck, status.error, "Stuck"))
            })
            .into_any_element(),
    )
}

fn filter_color(filter: StatusFilter, cx: &App) -> Option<Hsla> {
    filter.state().map(|state| state_color(state, cx))
}

/// The status filters under the search box: All, Done, Waits, Running and
/// Stuck, each with its count. A filter with no thread is disabled, unless
/// it is the selected one.
pub fn status_filter_bar(
    selected: StatusFilter,
    counts: FilterCounts,
    on_select: impl Fn(StatusFilter, &mut Window, &mut App) + Clone + 'static,
    cx: &App,
) -> impl IntoElement {
    let placeholder = cx.theme().colors().text_placeholder;
    h_flex()
        .w_full()
        .flex_wrap()
        .gap_1()
        .px_2()
        .pt_2()
        .pb_1()
        .children(counts.shown(selected).into_iter().map(|filter| {
            let count = counts.get(filter);
            let is_selected = filter == selected;
            let is_enabled = counts.is_enabled(filter) || is_selected;
            let color = match filter_color(filter, cx) {
                Some(color) if is_enabled => Color::Custom(color),
                Some(_) => Color::Custom(placeholder),
                None if is_selected => Color::Default,
                None => Color::Placeholder,
            };
            let on_select = on_select.clone();
            let chip = div()
                .rounded_sm()
                .when(is_selected, |this| {
                    this.bg(cx.theme().colors().ghost_element_selected)
                })
                .child(
                    ButtonLike::new(SharedString::from(format!(
                        "status-filter-{}",
                        filter.label()
                    )))
                    .style(ButtonStyle::Subtle)
                    .size(ButtonSize::Default)
                    .toggle_state(is_selected)
                    .disabled(!counts.is_enabled(filter))
                    .child(
                        h_flex()
                            .gap_1()
                            .px_1()
                            .when_some(filter_color(filter, cx), |this, state_color| {
                                let dot_color = if is_enabled { state_color } else { placeholder };
                                this.child(
                                    div()
                                        .flex_none()
                                        .size(px(5.25))
                                        .rounded_full()
                                        .bg(dot_color),
                                )
                            })
                            .child(
                                Label::new(format!("{} {count}", filter.label()))
                                    .size(LabelSize::Small)
                                    .color(color),
                            ),
                    )
                    .on_click(move |_, window, cx| on_select(filter, window, cx)),
                );
            chip
        }))
}

/// The state an empty view stands for: its dot color.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EmptyTone {
    /// Gray: nothing started.
    NotStarted,
    /// Blue: it runs, and the content comes when it ends.
    Running,
    /// Green: done, with nothing to show.
    Done,
}

impl EmptyTone {
    pub fn color(self) -> Color {
        match self {
            EmptyTone::NotStarted => Color::Placeholder,
            EmptyTone::Running => Color::Info,
            EmptyTone::Done => Color::Success,
        }
    }
}

/// Zed8: the one pattern of every empty view: a dot in the state color, a
/// title that says what is missing, a line that says when it comes, and at
/// most two buttons (the main action first).
#[derive(IntoElement)]
pub struct EmptyState {
    id: SharedString,
    tone: EmptyTone,
    title: SharedString,
    text: SharedString,
    buttons: Vec<AnyElement>,
}

impl EmptyState {
    pub fn new(
        id: impl Into<SharedString>,
        tone: EmptyTone,
        title: impl Into<SharedString>,
        text: impl Into<SharedString>,
    ) -> Self {
        Self {
            id: id.into(),
            tone,
            title: title.into(),
            text: text.into(),
            buttons: Vec::new(),
        }
    }

    pub fn button(mut self, button: impl IntoElement) -> Self {
        if self.buttons.len() < 2 {
            self.buttons.push(button.into_any_element());
        }
        self
    }
}

impl RenderOnce for EmptyState {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let has_buttons = !self.buttons.is_empty();
        v_flex()
            .id(ElementId::Name(self.id))
            .size_full()
            .min_h_0()
            .items_center()
            .justify_center()
            .gap_2()
            .px(px(28.))
            .child(
                div()
                    .flex_none()
                    .size(px(7.))
                    .rounded_full()
                    .bg(self.tone.color().color(cx)),
            )
            .child(Label::new(self.title).weight(gpui::FontWeight::MEDIUM))
            .child(
                div().max_w(px(320.)).text_center().child(
                    Label::new(self.text)
                        .size(LabelSize::Small)
                        .color(Color::Muted),
                ),
            )
            .when(has_buttons, |state| {
                state.child(h_flex().mt_1().gap(px(5.25)).children(self.buttons))
            })
    }
}

/// The main action of an empty state.
pub fn empty_state_primary(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Button {
    Button::new(id, label)
        .style(ButtonStyle::Tinted(TintColor::Accent))
        .size(ButtonSize::Medium)
}

/// A second action, or the only one when it is not the main way on.
pub fn empty_state_secondary(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Button {
    Button::new(id, label)
        .style(ButtonStyle::Outlined)
        .size(ButtonSize::Medium)
}

/// The sidebar when the selected status filter keeps no row: what is
/// missing, what the other threads do, and Show all.
pub fn filter_empty_state(
    empty: EmptyFilter,
    on_show_all: impl Fn(&mut Window, &mut App) + 'static,
) -> impl IntoElement {
    EmptyState::new(
        "status-filter-no-match",
        EmptyTone::NotStarted,
        empty.title,
        empty.text,
    )
    .button(
        empty_state_secondary("status-filter-show-all", "Show all")
            .on_click(move |_, window, cx| on_show_all(window, cx)),
    )
}

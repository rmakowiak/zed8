//! The diff view of the review tabs: the new side of one file, with the
//! lines that matter shown and the rest folded into one row per gap. A
//! gutter bar marks the lines of a finding (red) or a call to a route that is
//! not a public contract (orange). The finding tab uses it, and the chapter
//! tab of the guided review shows the guide's picks with it: each pick under
//! its heading, and each finding as a card under its lines.

use gpui::{
    AnyElement, App, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, SharedString,
    Window, px,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    ops::RangeInclusive,
    path::Path,
    rc::Rc,
};
use ui::{Checkbox, ToggleState, prelude::*};

/// The new side of one changed file.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DiffFile {
    pub path: String,
    /// The lines of the file, line 1 first.
    pub lines: Vec<String>,
    /// The lines that the PR adds or changes.
    pub added: BTreeSet<u32>,
    pub new_file: bool,
}

impl DiffFile {
    /// "new file" or "changed".
    pub fn kind(&self) -> &'static str {
        if self.new_file { "new file" } else { "changed" }
    }

    pub fn line_count(&self) -> u32 {
        self.lines.len() as u32
    }
}

/// The new side of `path` in a unified diff. The lines that no hunk covers
/// are empty: pass the file text to `with_text` to fill them.
pub fn file_from_patch(patch: &str, path: &str) -> Option<DiffFile> {
    let mut file: Option<DiffFile> = None;
    let mut new_line = 0u32;
    let mut in_hunk = false;
    let mut lines: BTreeMap<u32, String> = BTreeMap::new();
    for text in patch.lines() {
        if text.starts_with("diff --git ") {
            if file.is_some() {
                break;
            }
            in_hunk = false;
            continue;
        }
        if !in_hunk && let Some(target) = text.strip_prefix("+++ ") {
            if target.trim_start_matches("b/") == path {
                file = Some(DiffFile {
                    path: path.to_string(),
                    ..Default::default()
                });
            }
            continue;
        }
        let Some(current) = file.as_mut() else {
            continue;
        };
        if text.starts_with("--- /dev/null") {
            current.new_file = true;
        } else if let Some(header) = text.strip_prefix("@@ ") {
            let start = header
                .split_whitespace()
                .find_map(|part| part.strip_prefix('+'))
                .and_then(|range| range.split(',').next())
                .and_then(|start| start.parse::<u32>().ok())
                .unwrap_or(1);
            new_line = start;
            in_hunk = true;
            if header.starts_with("-0,0 ") {
                current.new_file = true;
            }
        } else if in_hunk {
            if let Some(added) = text.strip_prefix('+') {
                current.added.insert(new_line);
                lines.insert(new_line, added.to_string());
                new_line += 1;
            } else if let Some(context) = text.strip_prefix(' ') {
                lines.insert(new_line, context.to_string());
                new_line += 1;
            } else if text.is_empty() {
                lines.insert(new_line, String::new());
                new_line += 1;
            }
        }
    }
    let mut file = file?;
    let last = lines.keys().next_back().copied().unwrap_or(0);
    file.lines = (1..=last)
        .map(|line| lines.remove(&line).unwrap_or_default())
        .collect();
    Some(file)
}

/// The files that a unified diff changes, on the new side, in patch order.
/// A deleted file has no new side and is left out.
pub fn changed_files(patch: &str) -> Vec<String> {
    patch
        .lines()
        .filter_map(|text| text.strip_prefix("+++ b/"))
        .map(|path| path.trim_end().to_string())
        .collect()
}

impl DiffFile {
    /// The whole file from its text on disk, with the added lines of the patch.
    pub fn with_text(mut self, text: &str) -> Self {
        self.lines = text.lines().map(str::to_string).collect();
        self
    }
}

/// The file of a finding: its patch in the review folder, and its text in
/// the worktree when the worktree has it.
pub fn load_diff_file(review_dir: &Path, root: Option<&Path>, path: &str) -> Option<DiffFile> {
    let patch = std::fs::read_to_string(review_dir.join("diff.patch")).ok()?;
    let file = file_from_patch(&patch, path)?;
    match root.and_then(|root| std::fs::read_to_string(root.join(path)).ok()) {
        Some(text) if !file.new_file => Some(file.with_text(&text)),
        _ => Some(file),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineMark {
    /// The lines a finding comments on.
    Finding,
    /// A call to a route that is not a public contract.
    InternalRoute,
}

/// A mark on some lines, with a tag on its last line.
#[derive(Clone, Debug, PartialEq)]
pub struct Mark {
    pub lines: RangeInclusive<u32>,
    pub kind: LineMark,
    pub tag: Option<SharedString>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum DiffRow {
    /// Lines that are not shown, `start` to `end`, with what they hold when known.
    Fold {
        start: u32,
        end: u32,
        what: Option<SharedString>,
    },
    Code {
        number: u32,
        text: SharedString,
        added: bool,
        mark: Option<LineMark>,
        tag: Option<SharedString>,
    },
    /// A pick of the guide: "1 · How n8n starts" and why to look there.
    Heading {
        title: SharedString,
        why: SharedString,
    },
    /// A finding under its lines, with a tick that puts it in the draft.
    Card(FindingCard),
}

/// A finding of the agent review as a card in the diff.
#[derive(Clone, Debug, PartialEq)]
pub struct FindingCard {
    /// The key of the finding in the review draft, such as `agent:br-01`.
    pub key: SharedString,
    pub severity: Option<SharedString>,
    /// "AT5 failed": the failed acceptance case that the finding explains.
    pub case: Option<SharedString>,
    /// "line 97" or "lines 161 to 164".
    pub lines: SharedString,
    pub text: SharedString,
    pub ticked: bool,
}

impl FindingCard {
    pub fn lines_label(first: u32, last: u32) -> String {
        if first == last {
            format!("line {first}")
        } else {
            format!("lines {first} to {last}")
        }
    }
}

/// Puts each heading above its first line and each card under its last
/// line, when that line shows.
pub fn with_headings_and_cards(
    rows: Vec<DiffRow>,
    headings: Vec<(u32, DiffRow)>,
    cards: Vec<(u32, DiffRow)>,
) -> Vec<DiffRow> {
    let mut headings: BTreeMap<u32, Vec<DiffRow>> = headings.into_iter().fold(
        BTreeMap::new(),
        |mut by_line, (line, row)| {
            by_line.entry(line).or_insert_with(Vec::new).push(row);
            by_line
        },
    );
    let mut cards: BTreeMap<u32, Vec<DiffRow>> =
        cards
            .into_iter()
            .fold(BTreeMap::new(), |mut by_line, (line, row)| {
                by_line.entry(line).or_insert_with(Vec::new).push(row);
                by_line
            });
    let mut result = Vec::with_capacity(rows.len());
    for row in rows {
        let number = match &row {
            DiffRow::Code { number, .. } => Some(*number),
            _ => None,
        };
        if let Some(number) = number
            && let Some(above) = headings.remove(&number)
        {
            result.extend(above);
        }
        result.push(row);
        if let Some(number) = number
            && let Some(below) = cards.remove(&number)
        {
            result.extend(below);
        }
    }
    result
}

impl DiffRow {
    pub fn fold_label(start: u32, end: u32, what: Option<&str>) -> String {
        let lines = if start == end {
            format!("Line {start}")
        } else {
            format!("Lines {start} to {end}")
        };
        match what {
            Some(what) => format!("{lines}: {what}"),
            None => lines,
        }
    }
}

/// The rows of `file` that show `shown` and fold every gap between them.
pub fn diff_rows(file: &DiffFile, shown: &[RangeInclusive<u32>], marks: &[Mark]) -> Vec<DiffRow> {
    let count = file.line_count();
    let visible: BTreeSet<u32> = shown
        .iter()
        .flat_map(|range| (*range.start()).max(1)..=(*range.end()).min(count))
        .collect();
    let mut rows = Vec::new();
    let mut gap_start: Option<u32> = None;
    for number in 1..=count {
        if !visible.contains(&number) {
            gap_start.get_or_insert(number);
            continue;
        }
        if let Some(start) = gap_start.take() {
            rows.push(DiffRow::Fold {
                start,
                end: number - 1,
                what: None,
            });
        }
        let mark = marks.iter().find(|mark| mark.lines.contains(&number));
        // A mark that ends on this line gives its tag, also under the bar of
        // another mark, such as an internal route inside a finding.
        let tag = marks
            .iter()
            .filter(|mark| *mark.lines.end() == number)
            .find_map(|mark| mark.tag.clone());
        let text = file
            .lines
            .get(number as usize - 1)
            .map(String::as_str)
            .unwrap_or_default();
        rows.push(DiffRow::Code {
            number,
            text: text.replace('\t', "    ").into(),
            added: file.added.contains(&number),
            mark: mark.map(|mark| mark.kind),
            tag,
        });
    }
    if let Some(start) = gap_start {
        rows.push(DiffRow::Fold {
            start,
            end: count,
            what: None,
        });
    }
    rows
}

type LineHandler = Rc<dyn Fn(u32, &mut Window, &mut App)>;

/// Draws diff rows. The handlers make the gutter of a line a drag handle
/// and a fold row a button that opens its lines.
#[derive(IntoElement)]
pub struct GuideDiff {
    id: SharedString,
    rows: Vec<DiffRow>,
    on_gutter_down: Option<LineHandler>,
    on_line_hover: Option<LineHandler>,
    on_fold_click: Option<Rc<dyn Fn(u32, u32, &mut Window, &mut App)>>,
    on_card_toggle: Option<Rc<dyn Fn(&SharedString, bool, &mut Window, &mut App)>>,
}

impl GuideDiff {
    pub fn new(id: impl Into<SharedString>, rows: Vec<DiffRow>) -> Self {
        Self {
            id: id.into(),
            rows,
            on_gutter_down: None,
            on_line_hover: None,
            on_fold_click: None,
            on_card_toggle: None,
        }
    }

    /// A left mouse down on the gutter of a line.
    pub fn on_gutter_down(
        mut self,
        handler: impl Fn(u32, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_gutter_down = Some(Rc::new(handler));
        self
    }

    /// The mouse moves over a line with the left button down.
    pub fn on_line_drag(mut self, handler: impl Fn(u32, &mut Window, &mut App) + 'static) -> Self {
        self.on_line_hover = Some(Rc::new(handler));
        self
    }

    pub fn on_fold_click(
        mut self,
        handler: impl Fn(u32, u32, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_fold_click = Some(Rc::new(handler));
        self
    }

    /// The tick of a finding card: its key and the new state.
    pub fn on_card_toggle(
        mut self,
        handler: impl Fn(&SharedString, bool, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_card_toggle = Some(Rc::new(handler));
        self
    }
}

fn chip(text: SharedString, color: Color, cx: &App) -> impl IntoElement {
    div()
        .flex_none()
        .px_1()
        .rounded_sm()
        .border_1()
        .border_color(color.color(cx).opacity(0.33))
        .child(Label::new(text).size(LabelSize::Small).color(color))
}

pub const DIFF_LINE_HEIGHT: f32 = 18.;

impl RenderOnce for GuideDiff {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let colors = cx.theme().colors().clone();
        let status = cx.theme().status().clone();
        let id = self.id.clone();
        let rows = self
            .rows
            .into_iter()
            .enumerate()
            .map(|(ix, row)| -> AnyElement {
                match row {
                    DiffRow::Heading { title, why } => h_flex()
                        .id(SharedString::from(format!("{id}-heading-{ix}")))
                        .w_full()
                        .h(px(26.))
                        .mt_1p5()
                        .px(px(10.5))
                        .gap_1p5()
                        .bg(colors.status_bar_background)
                        .border_y_1()
                        .border_color(colors.border_variant)
                        .child(Label::new(title).weight(gpui::FontWeight::SEMIBOLD))
                        .child(Label::new(why).color(Color::Muted).truncate())
                        .into_any_element(),
                    DiffRow::Card(card) => {
                        let on_toggle = self.on_card_toggle.clone();
                        let key = card.key.clone();
                        let ticked = card.ticked;
                        let selector = format!("{id}-card-{key}");
                        v_flex()
                            .id(SharedString::from(format!("{id}-card-{ix}")))
                            .debug_selector(move || selector.clone())
                            .mt_1()
                            .mb_1p5()
                            .ml(px(55.))
                            .mr_3p5()
                            .px(px(10.5))
                            .py(px(7.))
                            .gap_1()
                            .rounded(px(5.25))
                            .border_1()
                            .border_color(colors.border_variant)
                            .bg(colors.surface_background)
                            .child(
                                h_flex()
                                    .gap_1p5()
                                    .child(div().debug_selector({
                                        let selector = format!("{id}-tick-{key}");
                                        move || selector.clone()
                                    }).child(
                                        Checkbox::new(
                                            SharedString::from(format!("{id}-tick-{key}")),
                                            if ticked { ToggleState::Selected } else { ToggleState::Unselected },
                                        )
                                        .when_some(on_toggle, |checkbox, on_toggle| {
                                            checkbox.on_click(move |state, window, cx| {
                                                on_toggle(&key, *state == ToggleState::Selected, window, cx)
                                            })
                                        }),
                                    ))
                                    .child(Label::new("Agent review").color(Color::Accent))
                                    .when_some(card.severity, |row, severity| {
                                        row.child(chip(severity, Color::Error, cx))
                                    })
                                    .when_some(card.case, |row, case| row.child(chip(case, Color::Error, cx)))
                                    .child(div().flex_1())
                                    .child(Label::new(card.lines).size(LabelSize::Small).color(Color::Muted)),
                            )
                            .child(Label::new(card.text))
                            .into_any_element()
                    }
                    DiffRow::Fold { start, end, what } => {
                        let label = DiffRow::fold_label(start, end, what.as_deref());
                        let on_click = self.on_fold_click.clone();
                        let selector = format!("{id}-fold-{start}");
                        h_flex()
                            .id(SharedString::from(format!("{id}-fold-{ix}")))
                            .debug_selector(move || selector.clone())
                            .w_full()
                            .h(px(22.))
                            .pl(px(55.))
                            .gap_1p5()
                            .border_y_1()
                            .border_dashed()
                            .border_color(colors.border_variant)
                            .when(on_click.is_some(), |row| {
                                row.cursor_pointer()
                                    .hover(|row| row.bg(colors.ghost_element_hover))
                            })
                            .when_some(on_click, |row, on_click| {
                                row.on_click(move |_, window, cx| on_click(start, end, window, cx))
                            })
                            .child(
                                Icon::new(IconName::ChevronUpDown)
                                    .size(IconSize::XSmall)
                                    .color(Color::Muted),
                            )
                            .child(Label::new(label).size(LabelSize::Small).color(Color::Muted))
                            .into_any_element()
                    }
                    DiffRow::Code {
                        number,
                        text,
                        added,
                        mark,
                        tag,
                    } => {
                        let bar = match mark {
                            Some(LineMark::Finding) => Some(status.error),
                            Some(LineMark::InternalRoute) => Some(status.warning),
                            None => None,
                        };
                        let background = match (bar, added) {
                            (Some(bar), _) => bar.opacity(0.08),
                            (None, true) => colors.version_control_added.opacity(0.1),
                            (None, false) => gpui::transparent_black(),
                        };
                        let gutter_down = self.on_gutter_down.clone();
                        let line_drag = self.on_line_hover.clone();
                        let gutter_selector = format!("{id}-gutter-{number}");
                        let line_selector = format!("{id}-line-{number}");
                        h_flex()
                            .id(SharedString::from(format!("{id}-line-{number}")))
                            .debug_selector(move || line_selector.clone())
                            .w_full()
                            .h(px(DIFF_LINE_HEIGHT))
                            .bg(background)
                            .when_some(line_drag, |row, line_drag| {
                                row.on_mouse_move(move |event: &MouseMoveEvent, window, cx| {
                                    if event.pressed_button == Some(MouseButton::Left) {
                                        line_drag(number, window, cx);
                                    }
                                })
                            })
                            .child(
                                h_flex()
                                    .id(SharedString::from(format!("{id}-gutter-{number}")))
                                    .debug_selector(move || gutter_selector.clone())
                                    .h_full()
                                    .flex_none()
                                    .child(
                                        div()
                                            .w(px(3.))
                                            .h_full()
                                            .when_some(bar, |div, bar| div.bg(bar)),
                                    )
                                    .child(
                                        div().w(px(40.)).pr(px(12.)).flex().justify_end().child(
                                            Label::new(number.to_string())
                                                .buffer_font(cx)
                                                .size(LabelSize::Small)
                                                .color(Color::Placeholder),
                                        ),
                                    )
                                    .when_some(gutter_down, |gutter, gutter_down| {
                                        gutter
                                            .cursor(gpui::CursorStyle::ResizeUpDown)
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                move |_: &MouseDownEvent, window, cx| {
                                                    cx.stop_propagation();
                                                    gutter_down(number, window, cx)
                                                },
                                            )
                                    }),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .child(Label::new(text).buffer_font(cx).single_line()),
                            )
                            .when_some(tag, |row, tag| {
                                let color = if mark == Some(LineMark::InternalRoute) {
                                    Color::Warning
                                } else {
                                    Color::Error
                                };
                                row.child(div().mr_3p5().child(chip(tag, color, cx)))
                            })
                            .into_any_element()
                    }
                }
            });
        v_flex()
            .id(self.id)
            .w_full()
            .pb_1()
            .rounded_sm()
            .border_1()
            .border_color(colors.border_variant)
            .overflow_hidden()
            .children(rows)
    }
}

/// Each row in a few words, for tests: "97 red [AT5 failed]", "# 1 · How n8n starts".
#[cfg(test)]
pub(crate) fn row_summary(rows: &[DiffRow]) -> Vec<String> {
    rows.iter()
        .map(|row| match row {
            DiffRow::Fold { start, end, what } => {
                DiffRow::fold_label(*start, *end, what.as_deref())
            }
            DiffRow::Code {
                number, mark, tag, ..
            } => {
                let bar = match mark {
                    Some(LineMark::Finding) => " red",
                    Some(LineMark::InternalRoute) => " orange",
                    None => "",
                };
                let tag = tag
                    .as_ref()
                    .map(|tag| format!(" [{tag}]"))
                    .unwrap_or_default();
                format!("{number}{bar}{tag}")
            }
            DiffRow::Heading { title, .. } => format!("# {title}"),
            DiffRow::Card(card) => format!("card {}", card.key),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture_patch() -> Option<String> {
        let dir = crate::test_support::fixtures_dir()?;
        std::fs::read_to_string(dir.join("n8n-reviews/pr-47233/diff.patch")).ok()
    }

    const HARNESS: &str = ".agents/skills/context-mcp-qa/scripts/harness.mjs";

    use super::row_summary as summary;

    #[test]
    fn the_new_file_of_a_patch_is_its_added_lines() {
        let Some(patch) = fixture_patch() else {
            return;
        };
        let file = file_from_patch(&patch, HARNESS).expect("harness.mjs is in the patch");
        assert!(file.new_file);
        assert_eq!(file.kind(), "new file");
        assert_eq!(file.line_count(), 480);
        assert_eq!(file.added.len(), 480);
        assert_eq!(file.lines[160].trim(), "if (enabled) {");
        assert!(file_from_patch(&patch, "no/such/file.mjs").is_none());
    }

    #[test]
    fn the_changed_files_of_a_patch_come_in_patch_order() {
        let Some(patch) = fixture_patch() else {
            return;
        };
        let files = changed_files(&patch);
        assert!(files.contains(&HARNESS.to_string()));
        assert!(files.iter().all(|file| !file.starts_with("b/") && !file.contains("/dev/null")));
        let mut unique = files.clone();
        unique.dedup();
        assert_eq!(unique, files);
    }

    #[test]
    fn a_changed_file_keeps_its_context_lines_apart_from_its_added_lines() {
        let patch = "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -3,3 +3,4 @@ fn x\n three\n-four\n+four!\n+five\n six\n";
        let file = file_from_patch(patch, "a.rs").unwrap();
        assert!(!file.new_file);
        assert_eq!(file.added, BTreeSet::from([4, 5]));
        assert_eq!(file.lines[2], "three");
        assert_eq!(file.lines[5], "six");
        assert_eq!(file.lines[0], "", "no hunk covers line 1");
    }

    #[test]
    fn the_lines_of_a_finding_show_inside_fold_rows() {
        let Some(patch) = fixture_patch() else {
            return;
        };
        let file = file_from_patch(&patch, HARNESS).unwrap();
        let marks = [Mark {
            lines: 161..=164,
            kind: LineMark::Finding,
            tag: Some("This finding".into()),
        }];
        let rows = diff_rows(&file, &[156..=165], &marks);
        assert_eq!(
            summary(&rows),
            [
                "Lines 1 to 155",
                "156",
                "157",
                "158",
                "159",
                "160",
                "161 red",
                "162 red",
                "163 red",
                "164 red [This finding]",
                "165",
                "Lines 166 to 480",
            ]
        );
    }

    #[test]
    fn shown_ranges_merge_and_stop_at_the_ends_of_the_file() {
        let file = DiffFile {
            lines: vec!["x".into(); 6],
            ..Default::default()
        };
        let rows = diff_rows(&file, &[0..=1, 2..=2, 5..=9], &[]);
        assert_eq!(summary(&rows), ["1", "2", "Lines 3 to 4", "5", "6"]);
        let rows = diff_rows(&file, &[3..=3], &[]);
        assert_eq!(summary(&rows), ["Lines 1 to 2", "3", "Lines 4 to 6"]);
        assert_eq!(DiffRow::fold_label(4, 4, None), "Line 4");
    }
}

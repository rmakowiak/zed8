//! The Guide tab of the guided review: one visual of the whole PR, three
//! short facts, and the chapters as a reading path. Each part of the visual
//! carries the chapter that explains it, and the part of the chapter you
//! point at turns blue.

use crate::{
    panel::ReviewPanel,
    review_state::{GuideChapterRow, GuideFact, GuideOverview, GuidePart, GuideVisual, PartKind},
};
use gpui::{
    App, Bounds, EventEmitter, FocusHandle, Focusable, FontWeight, HighlightStyle, Hsla, IntoElement, PathBuilder,
    Pixels, Point, Render, SharedString, StyledText, TextAlign, TextRun, WeakEntity, Window, canvas, point, px,
};
use std::ops::Range;
use ui::{Indicator, TintColor, Tooltip, prelude::*};
use util::ResultExt as _;
use workspace::{Item, item::ItemEvent};

const VISUAL_PADDING_X: f32 = 16.;
/// Room above the first part for its chapter badge.
const VISUAL_PADDING_TOP: f32 = 20.;
const VISUAL_PADDING_BOTTOM: f32 = 14.;
/// Room between columns for the arrows and their labels.
const COLUMN_GAP: f32 = 56.;
const ROW_GAP: f32 = 18.;
const MIN_COLUMN_WIDTH: f32 = 120.;
/// A part with its label and two lines of detail.
const PART_HEIGHT: f32 = 62.;
const PROBLEM_HEIGHT: f32 = 18.;

fn part_height(part: &GuidePart) -> f32 {
    if part.problems.is_empty() {
        PART_HEIGHT
    } else {
        PART_HEIGHT + 3. + part.problems.len() as f32 * PROBLEM_HEIGHT
    }
}

fn column_height(visual: &GuideVisual, column: &[usize]) -> f32 {
    let parts: f32 = column.iter().filter_map(|ix| visual.parts.get(*ix)).map(part_height).sum();
    parts + ROW_GAP * column.len().saturating_sub(1) as f32
}

fn graph_height(visual: &GuideVisual) -> f32 {
    let tallest = visual
        .columns
        .iter()
        .map(|column| column_height(visual, column))
        .fold(0., f32::max);
    VISUAL_PADDING_TOP + tallest + VISUAL_PADDING_BOTTOM
}

/// Where each part sits in the graph area at `bounds`, as the flex layout
/// of the columns places it: equal columns, each centered on the tallest.
fn part_bounds(visual: &GuideVisual, bounds: Bounds<Pixels>) -> Vec<Option<Bounds<Pixels>>> {
    let count = visual.columns.len().max(1) as f32;
    let width = f32::from(bounds.size.width);
    let column_width = ((width - 2. * VISUAL_PADDING_X - COLUMN_GAP * (count - 1.)) / count).max(1.);
    let inner_height = graph_height(visual) - VISUAL_PADDING_TOP - VISUAL_PADDING_BOTTOM;
    let mut placed = vec![None; visual.parts.len()];
    for (column_ix, column) in visual.columns.iter().enumerate() {
        let left = VISUAL_PADDING_X + column_ix as f32 * (column_width + COLUMN_GAP);
        let mut top = VISUAL_PADDING_TOP + (inner_height - column_height(visual, column)) / 2.;
        for part_ix in column {
            let Some(part) = visual.parts.get(*part_ix) else {
                continue;
            };
            let height = part_height(part);
            if let Some(slot) = placed.get_mut(*part_ix) {
                *slot = Some(Bounds {
                    origin: bounds.origin + point(px(left), px(top)),
                    size: gpui::size(px(column_width), px(height)),
                });
            }
            top += height + ROW_GAP;
        }
    }
    placed
}

fn column_of(visual: &GuideVisual, part: usize) -> Option<usize> {
    visual.columns.iter().position(|column| column.contains(&part))
}

/// The ends of a link: from the right side of its source to the left side
/// of its target, or down from the source when the target is not to its right.
fn link_ends(visual: &GuideVisual, placed: &[Option<Bounds<Pixels>>], from: usize, to: usize) -> Option<(Point<Pixels>, Point<Pixels>, bool)> {
    let (source, target) = ((*placed.get(from)?)?, (*placed.get(to)?)?);
    let forward = column_of(visual, to)? > column_of(visual, from)?;
    Some(if forward {
        (
            point(source.right(), source.center().y),
            point(target.left() - px(1.), target.center().y),
            true,
        )
    } else {
        (
            point(source.center().x, source.bottom()),
            point(target.center().x, target.top() - px(1.)),
            false,
        )
    })
}

/// Inline code of Markdown as a highlight: the text without its backticks.
pub(crate) fn code_spans(text: &str, code_background: Hsla) -> (String, Vec<(Range<usize>, HighlightStyle)>) {
    let mut plain = String::with_capacity(text.len());
    let mut highlights = Vec::new();
    let mut code_start = None;
    for character in text.chars() {
        if character == '`' {
            match code_start.take() {
                Some(start) => highlights.push((
                    start..plain.len(),
                    HighlightStyle { background_color: Some(code_background), ..Default::default() },
                )),
                None => code_start = Some(plain.len()),
            }
        } else {
            plain.push(character);
        }
    }
    (plain, highlights)
}

/// The width that the small copy of the visual lays its parts out at,
/// before it scales them down to its own size.
const MINI_LAYOUT_WIDTH: f32 = 970.;

/// A small copy of the visual: the parts and links of the whole PR, with
/// the parts in `lit` blue, scaled down to fit the element.
pub(crate) fn mini_visual(visual: &GuideVisual, lit: Vec<usize>, cx: &App) -> AnyElement {
    let colors = cx.theme().colors();
    let status = cx.theme().status();
    let line_color = colors.text_placeholder;
    let route_color = status.warning;
    let accent = colors.border_selected;
    let lit_background = colors.element_selection_background;
    let part_background = colors.surface_background;
    let new_background = colors.editor_background;
    let text_color = colors.text_muted;
    let label_font = theme::theme_settings(cx).ui_font(cx).clone();
    let visual = visual.clone();
    canvas(
        |_, _, _| {},
        move |bounds, _, window, cx| {
            let layout_height = graph_height(&visual);
            let scale = (f32::from(bounds.size.width) / MINI_LAYOUT_WIDTH)
                .min(f32::from(bounds.size.height) / layout_height);
            let layout = Bounds {
                origin: point(px(0.), px(0.)),
                size: gpui::size(px(MINI_LAYOUT_WIDTH), px(layout_height)),
            };
            let offset = point(
                (bounds.size.width - px(MINI_LAYOUT_WIDTH * scale)) / 2.,
                (bounds.size.height - px(layout_height * scale)) / 2.,
            );
            let to_mini = |point_in: Point<Pixels>| {
                bounds.origin + offset + point(point_in.x * scale, point_in.y * scale)
            };
            let placed: Vec<Option<Bounds<Pixels>>> = part_bounds(&visual, layout)
                .into_iter()
                .map(|placed| {
                    placed.map(|placed| Bounds {
                        origin: to_mini(placed.origin),
                        size: gpui::size(placed.size.width * scale, placed.size.height * scale),
                    })
                })
                .collect();
            for link in &visual.links {
                let Some((start, end, _)) = link_ends(&visual, &placed, link.from, link.to) else {
                    continue;
                };
                let color = if !link.internal_routes.is_empty() {
                    route_color
                } else if lit.contains(&link.from) || lit.contains(&link.to) {
                    accent
                } else {
                    line_color
                };
                let mut stroke = PathBuilder::stroke(px(1.));
                stroke.move_to(start);
                stroke.line_to(end);
                if let Ok(path) = stroke.build() {
                    window.paint_path(path, color);
                }
            }
            for (ix, part) in visual.parts.iter().enumerate() {
                let Some(Some(part_bounds)) = placed.get(ix) else {
                    continue;
                };
                let is_lit = lit.contains(&ix);
                let background = if is_lit {
                    lit_background
                } else if part.kind == PartKind::New {
                    new_background
                } else {
                    part_background
                };
                let border = if is_lit { accent } else { line_color };
                window.paint_quad(
                    gpui::fill(*part_bounds, background)
                        .corner_radii(px(2.))
                        .border_widths(px(if is_lit { 1.5 } else { 1. }))
                        .border_color(border),
                );
                let room = part_bounds.size.width - px(4.);
                let color = if is_lit { accent } else { text_color };
                // The label loses characters from its end until it fits the part.
                let mut label: Vec<char> = part.label.chars().collect();
                while !label.is_empty() {
                    let mut text: String = label.iter().collect();
                    if label.len() < part.label.chars().count() {
                        text.push('…');
                    }
                    let run = TextRun {
                        len: text.len(),
                        font: label_font.clone(),
                        color,
                        background_color: None,
                        underline: None,
                        strikethrough: None,
                    };
                    let shaped = window.text_system().shape_line(text.into(), px(7.), &[run], None);
                    if shaped.width <= room {
                        let origin = point(part_bounds.left() + px(2.), part_bounds.top() + px(2.));
                        shaped.paint(origin, px(9.), TextAlign::Left, None, window, cx).log_err();
                        break;
                    }
                    label.pop();
                }
            }
        },
    )
    .size_full()
    .into_any_element()
}

pub struct GuideView {
    overview: GuideOverview,
    panel: WeakEntity<ReviewPanel>,
    pr: Option<u64>,
    /// The live Plannotator session of the guide, for "Open in Plannotator".
    session_url: Option<String>,
    /// The chapter you point at, from 1.
    pointed: Option<usize>,
    focus_handle: FocusHandle,
}

impl GuideView {
    pub fn new(
        overview: GuideOverview,
        pr: Option<u64>,
        session_url: Option<String>,
        panel: WeakEntity<ReviewPanel>,
        cx: &mut Context<Self>,
    ) -> Self {
        Self { overview, panel, pr, session_url, pointed: None, focus_handle: cx.focus_handle() }
    }

    pub fn set_overview(&mut self, overview: GuideOverview, session_url: Option<String>, cx: &mut Context<Self>) {
        if self.overview != overview || self.session_url != session_url {
            self.overview = overview;
            self.session_url = session_url;
            cx.notify();
        }
    }

    /// Points at chapter `chapter` (from 1), as the mouse over its row does.
    pub fn point_at(&mut self, chapter: Option<usize>, cx: &mut Context<Self>) {
        if self.pointed != chapter {
            self.pointed = chapter;
            cx.notify();
        }
    }

    /// The ids of the parts that are blue now.
    #[cfg(test)]
    pub(crate) fn lit_parts(&self) -> Vec<String> {
        let (Some(visual), Some(chapter)) = (&self.overview.visual, self.pointed) else {
            return Vec::new();
        };
        visual
            .parts_of_chapter(chapter)
            .into_iter()
            .filter_map(|ix| visual.parts.get(ix))
            .map(|part| part.id.clone())
            .collect()
    }

    fn open_chapter(panel: &WeakEntity<ReviewPanel>, chapter: usize, window: &mut Window, cx: &mut App) {
        panel
            .update(cx, |panel, cx| panel.request_open(crate::OpenReview::GuideChapter(chapter), window, cx))
            .log_err();
    }

    fn render_status_bar(&self, cx: &Context<Self>) -> impl IntoElement {
        let colors = cx.theme().colors();
        let url = self.session_url.clone();
        h_flex()
            .h(px(32.))
            .flex_none()
            .w_full()
            .pl(px(10.5))
            .pr(px(5.25))
            .gap(px(7.))
            .border_b_1()
            .border_color(colors.border_variant)
            .child(Indicator::dot().color(Color::Success))
            .child(Label::new(self.overview.status.clone()).color(Color::Success))
            .child(Label::new(self.overview.read.clone()).color(Color::Muted))
            .child(Label::new(self.overview.notes.clone()).color(Color::Muted))
            .child(div().flex_1())
            .when_some(url, |bar, url| {
                bar.child(
                    Button::new("guide-open-plannotator", "Open in Plannotator")
                        .end_icon(Icon::new(IconName::ArrowUpRight).size(IconSize::XSmall).color(Color::Muted))
                        .tooltip(Tooltip::text(url.clone()))
                        .on_click(move |_, _, cx| cx.open_url(&url)),
                )
            })
    }

    fn render_part(&self, ix: usize, part: &GuidePart, lit: bool, cx: &Context<Self>) -> AnyElement {
        let colors = cx.theme().colors();
        let status = cx.theme().status();
        let accent = colors.border_selected;
        let edge = colors.text_placeholder;
        let chapter = part.chapter;
        let mut detail = part.detail.clone().unwrap_or_default();
        if let Some(added) = part.added {
            if !detail.is_empty() {
                detail.push_str(" · ");
            }
            detail.push_str(&format!("+{added}"));
        }
        let added_range = part
            .added
            .map(|added| detail.len() - format!("+{added}").len()..detail.len());
        let detail_text = match added_range {
            Some(range) => StyledText::new(detail.clone()).with_highlights(vec![(
                range,
                HighlightStyle { color: Some(status.created), ..Default::default() },
            )]),
            None => StyledText::new(detail.clone()),
        };
        let file_like = part.label.contains('.') && !part.label.contains(' ');
        div()
            .id(("guide-part", ix))
            .relative()
            .flex_none()
            .w_full()
            .h(px(part_height(part)))
            .px(px(9.))
            .py(px(7.))
            .rounded(px(5.25))
            .map(|this| match part.kind {
                PartKind::New => this.border_1().border_color(edge).bg(colors.editor_background),
                PartKind::Changed => this.border_1().border_color(edge).bg(colors.surface_background),
                PartKind::Existing => this.bg(colors.surface_background),
                PartKind::Later => this.border_1().border_dashed().border_color(edge),
            })
            .when(lit, |this| {
                this.border(px(1.5)).border_color(accent).bg(colors.element_selection_background)
            })
            .when_some(chapter, |this, chapter| {
                this.cursor_pointer()
                    .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                        this.point_at(hovered.then_some(chapter), cx)
                    }))
                    .on_click({
                        let panel = self.panel.clone();
                        move |_, window, cx| Self::open_chapter(&panel, chapter - 1, window, cx)
                    })
            })
            .child(
                v_flex()
                    .gap(px(2.))
                    .child(
                        div()
                            .truncate()
                            .text_size(rems(0.875))
                            .when(file_like, |this| this.font_buffer(cx))
                            .when(!file_like, |this| this.font_weight(FontWeight::MEDIUM))
                            .text_color(colors.text)
                            .child(part.label.clone()),
                    )
                    .child(
                        div()
                            .text_size(rems(0.75))
                            .line_height(px(13.))
                            .line_clamp(2)
                            .text_color(colors.text_muted)
                            .child(detail_text),
                    )
                    .when(!part.problems.is_empty(), |this| {
                        this.child(v_flex().pt(px(3.)).gap(px(3.)).items_start().children(
                            part.problems.iter().map(|problem| {
                                div()
                                    .h(px(15.))
                                    .px(px(5.))
                                    .rounded(px(3.5))
                                    .border_1()
                                    .border_color(status.error.opacity(0.33))
                                    .text_size(rems(0.75))
                                    .line_height(px(13.))
                                    .text_color(status.error)
                                    .whitespace_nowrap()
                                    .child(problem.clone())
                            }),
                        ))
                    }),
            )
            .when_some(chapter, |this, chapter| {
                this.child(
                    div()
                        .absolute()
                        .left(px(-8.))
                        .top(px(-8.))
                        .size(px(16.))
                        .rounded_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .border_1()
                        .border_color(if lit { accent } else { edge })
                        .bg(if lit { accent } else { colors.element_background })
                        .text_size(rems(0.75))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(if lit { gpui::white() } else { colors.text })
                        .child(chapter.to_string()),
                )
            })
            .into_any_element()
    }

    fn render_visual(&self, visual: &GuideVisual, cx: &Context<Self>) -> AnyElement {
        let colors = cx.theme().colors();
        let status = cx.theme().status();
        let lit_parts: Vec<usize> = self.pointed.map(|chapter| visual.parts_of_chapter(chapter)).unwrap_or_default();
        let line_color = colors.text_placeholder;
        let route_color = status.warning;
        let accent = colors.border_selected;
        let background = colors.editor_background;
        let label_font = theme::theme_settings(cx).ui_font(cx).clone();
        let height = graph_height(visual);
        let column_count = visual.columns.len() as f32;
        let min_width = 2. * VISUAL_PADDING_X
            + column_count * MIN_COLUMN_WIDTH
            + (column_count - 1.).max(0.) * COLUMN_GAP;

        let links_visual = visual.clone();
        let pointed = self.pointed;
        let links = canvas(
            |_, _, _| {},
            move |bounds, _, window, _| {
                let placed = part_bounds(&links_visual, bounds);
                for link in &links_visual.links {
                    let Some((start, end, forward)) = link_ends(&links_visual, &placed, link.from, link.to) else {
                        continue;
                    };
                    let color = if !link.internal_routes.is_empty() {
                        route_color
                    } else if links_visual.link_is_pointed(link, pointed) {
                        accent
                    } else {
                        line_color
                    };
                    let width = if color == line_color { px(1.3) } else { px(1.6) };
                    let mut stroke = PathBuilder::stroke(width);
                    stroke.move_to(start);
                    let (control_a, control_b) = if forward {
                        let middle = (start.x + end.x) / 2.;
                        (point(middle, start.y), point(middle, end.y))
                    } else {
                        let middle = (start.y + end.y) / 2.;
                        (point(start.x, middle), point(end.x, middle))
                    };
                    stroke.cubic_bezier_to(end, control_a, control_b);
                    if let Ok(path) = stroke.build() {
                        window.paint_path(path, color);
                    }
                    let mut head = PathBuilder::fill();
                    let tip = if forward {
                        [end, point(end.x - px(7.), end.y - px(3.5)), point(end.x - px(7.), end.y + px(3.5))]
                    } else {
                        [end, point(end.x - px(3.5), end.y - px(7.)), point(end.x + px(3.5), end.y - px(7.))]
                    };
                    head.add_polygon(&tip, true);
                    if let Ok(path) = head.build() {
                        window.paint_path(path, color);
                    }
                }
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full();

        let labels_visual = visual.clone();
        let labels = canvas(
            |_, _, _| {},
            move |bounds, _, window, cx| {
                let placed = part_bounds(&labels_visual, bounds);
                let font_size = px(10.5);
                let line_height = px(13.);
                for link in &labels_visual.links {
                    let Some(label) = link.label.as_ref().filter(|label| !label.is_empty()) else {
                        continue;
                    };
                    let Some((start, end, _)) = link_ends(&labels_visual, &placed, link.from, link.to) else {
                        continue;
                    };
                    let color = if !link.internal_routes.is_empty() {
                        route_color
                    } else if labels_visual.link_is_pointed(link, pointed) {
                        accent
                    } else {
                        line_color
                    };
                    let shape = |text: &str, window: &mut Window| {
                        let run = TextRun {
                            len: text.len(),
                            font: label_font.clone(),
                            color,
                            background_color: None,
                            underline: None,
                            strikethrough: None,
                        };
                        window.text_system().shape_line(text.to_string().into(), font_size, &[run], None)
                    };
                    // A label wraps at its words to stay in the gap between two columns.
                    let room = px(COLUMN_GAP - 4.);
                    let mut lines: Vec<String> = Vec::new();
                    for word in label.split_whitespace() {
                        let joined = match lines.last() {
                            Some(line) => format!("{line} {word}"),
                            None => word.to_string(),
                        };
                        match lines.last_mut() {
                            Some(line) if shape(&joined, window).width <= room => *line = joined,
                            _ => lines.push(word.to_string()),
                        }
                    }
                    let middle = point((start.x + end.x) / 2., (start.y + end.y) / 2.);
                    let mut top = middle.y - line_height * lines.len() as f32 - px(2.);
                    for line in lines {
                        let shaped = shape(&line, window);
                        let origin = point(middle.x - shaped.width / 2., top);
                        window.paint_quad(gpui::fill(
                            Bounds {
                                origin: point(origin.x - px(2.), origin.y),
                                size: gpui::size(shaped.width + px(4.), line_height),
                            },
                            background,
                        ));
                        shaped.paint(origin, line_height, TextAlign::Left, None, window, cx).log_err();
                        top += line_height;
                    }
                }
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full();

        let columns = visual.columns.iter().map(|column| {
            v_flex()
                .flex_1()
                .min_w_0()
                .h_full()
                .justify_center()
                .gap(px(ROW_GAP))
                .children(column.iter().filter_map(|ix| {
                    let part = visual.parts.get(*ix)?;
                    Some(self.render_part(*ix, part, lit_parts.contains(ix), cx))
                }))
        });

        let routes: Vec<(String, Vec<String>)> = visual
            .links
            .iter()
            .filter(|link| !link.internal_routes.is_empty())
            .filter_map(|link| {
                let from = visual.parts.get(link.from)?;
                let to = visual.parts.get(link.to)?;
                Some((format!("{} → {}", from.label, to.label), link.internal_routes.clone()))
            })
            .collect();
        let has_changed = visual.parts.iter().any(|part| part.kind == PartKind::Changed);
        let has_later = visual.parts.iter().any(|part| part.kind == PartKind::Later);
        let swatch = || div().flex_none().w(px(26.)).h(px(14.)).rounded(px(2.));
        let legend_row = |swatch: Div, text: &'static str| {
            h_flex()
                .gap(px(7.))
                .child(swatch)
                .child(Label::new(text).size(LabelSize::Small).color(Color::Muted))
        };

        v_flex()
            .w_full()
            .flex_none()
            .rounded(px(5.25))
            .border_1()
            .border_color(colors.border_variant)
            .bg(background)
            .child(
                // A narrow pane scrolls the graph sideways instead of squeezing its parts.
                div().id("guide-visual-graph").w_full().overflow_x_scroll().child(
                div()
                    .relative()
                    .w_full()
                    .min_w(px(min_width))
                    .h(px(height))
                    .child(links)
                    .child(
                        h_flex()
                            .size_full()
                            .px(px(VISUAL_PADDING_X))
                            .pt(px(VISUAL_PADDING_TOP))
                            .pb(px(VISUAL_PADDING_BOTTOM))
                            .gap(px(COLUMN_GAP))
                            .children(columns),
                    )
                    .child(labels),
                ),
            )
            .child(
                h_flex()
                    .flex_wrap()
                    .items_start()
                    .gap(px(28.))
                    .px(px(VISUAL_PADDING_X))
                    .pb(px(14.))
                    .child(
                        v_flex()
                            .flex_none()
                            .gap(px(5.))
                            .child(Label::new("How to read this").weight(FontWeight::SEMIBOLD))
                            .child(legend_row(swatch().border_1().border_color(colors.text_placeholder), "New in this PR"))
                            .when(has_changed, |this| {
                                this.child(legend_row(
                                    swatch().border_1().border_color(colors.text_placeholder).bg(colors.surface_background),
                                    "Changed in this PR",
                                ))
                            })
                            .child(legend_row(swatch().bg(colors.surface_background), "Exists, not changed"))
                            .when(has_later, |this| {
                                this.child(legend_row(
                                    swatch().border_1().border_dashed().border_color(colors.text_placeholder),
                                    "Written later",
                                ))
                            })
                            .when(!routes.is_empty(), |this| {
                                this.child(legend_row(
                                    div().flex_none().w(px(26.)).h(px(1.6)).bg(route_color),
                                    "Depends on routes that can change without notice",
                                ))
                            })
                            .child(
                                h_flex()
                                    .gap(px(7.))
                                    .child(
                                        h_flex().flex_none().w(px(26.)).justify_center().child(
                                            div()
                                                .size(px(16.))
                                                .rounded_full()
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .bg(colors.element_background)
                                                .text_size(rems(0.75))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .child("2"),
                                        ),
                                    )
                                    .child(
                                        Label::new("Chapter that explains it. Blue: the chapter you point at.")
                                            .size(LabelSize::Small)
                                            .color(Color::Muted),
                                    ),
                            ),
                    )
                    .when(!routes.is_empty(), |this| {
                        this.child(v_flex().flex_1().min_w(px(240.)).gap(px(5.)).children(routes.into_iter().map(
                            |(link, routes)| {
                                v_flex()
                                    .gap(px(2.))
                                    .child(
                                        Label::new(format!("Internal routes, not a public contract · {link}"))
                                            .size(LabelSize::Small)
                                            .color(Color::Warning),
                                    )
                                    .child(
                                        div()
                                            .font_buffer(cx)
                                            .text_size(rems(0.8))
                                            .text_color(colors.text)
                                            .child(routes.join(" · ")),
                                    )
                            },
                        )))
                    }),
            )
            .into_any_element()
    }

    fn render_fact(fact: &GuideFact, cx: &Context<Self>) -> impl IntoElement {
        let colors = cx.theme().colors();
        let (text, highlights) = code_spans(&fact.text, colors.element_background);
        v_flex()
            .flex_1()
            .min_w_0()
            .gap(px(3.5))
            .child(
                Label::new(fact.label.to_uppercase())
                    .size(LabelSize::XSmall)
                    .color(if fact.warns { Color::Warning } else { Color::Placeholder }),
            )
            .child(
                div()
                    .text_size(rems(0.875))
                    .line_height(px(19.6))
                    .text_color(colors.text)
                    .child(StyledText::new(text).with_highlights(highlights)),
            )
    }

    fn render_chapter(&self, chapter: &GuideChapterRow, cx: &Context<Self>) -> impl IntoElement {
        let colors = cx.theme().colors();
        let status = cx.theme().status();
        let number = chapter.number;
        let pointed = self.pointed == Some(number);
        let panel = self.panel.clone();
        let selector: SharedString = format!("guide-chapter-{number}").into();
        h_flex()
            .id(("guide-chapter", number))
            .debug_selector(move || selector.to_string())
            .w_full()
            .gap(px(10.5))
            .px(px(7.))
            .py(px(8.))
            .border_b_1()
            .border_color(colors.border_variant)
            .cursor_pointer()
            .hover(|this| this.bg(colors.ghost_element_hover))
            .when(pointed, |this| {
                this.bg(colors.element_selection_background)
                    .border_l_2()
                    .border_color(colors.border_selected)
            })
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                if *hovered {
                    this.point_at(Some(number), cx);
                } else if this.pointed == Some(number) {
                    this.point_at(None, cx);
                }
            }))
            .on_click(move |_, window, cx| Self::open_chapter(&panel, number - 1, window, cx))
            .child(
                div()
                    .flex_none()
                    .size(px(22.))
                    .rounded_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .font_weight(FontWeight::SEMIBOLD)
                    .bg(if pointed { colors.border_selected } else { colors.element_background })
                    .text_color(if pointed { gpui::white() } else { colors.text })
                    .child(number.to_string()),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap(px(3.))
                    .child(
                        h_flex()
                            .gap(px(7.))
                            .child(Label::new(chapter.title.clone()).weight(FontWeight::MEDIUM))
                            .when(chapter.start_here, |this| {
                                this.child(
                                    div()
                                        .px(px(3.5))
                                        .rounded(px(3.5))
                                        .border_1()
                                        .border_color(colors.border_selected.opacity(0.33))
                                        .child(Label::new("Start here").size(LabelSize::Small).color(Color::Accent)),
                                )
                            }),
                    )
                    .child(Label::new(chapter.summary.clone()).color(Color::Muted).truncate())
                    .child(
                        h_flex()
                            .gap(px(7.))
                            .child(
                                div()
                                    .font_buffer(cx)
                                    .text_size(rems(0.785))
                                    .text_color(colors.text_muted)
                                    .child(chapter.files.clone()),
                            )
                            .children(chapter.problems.iter().map(|problem| {
                                div()
                                    .px(px(3.5))
                                    .rounded(px(3.5))
                                    .border_1()
                                    .border_color(status.error.opacity(0.33))
                                    .child(Label::new(problem.clone()).size(LabelSize::Small).color(Color::Error))
                            })),
                    ),
            )
            .child(
                Label::new(if chapter.read { "Read" } else { "Not read" })
                    .size(LabelSize::Small)
                    .color(if chapter.read { Color::Success } else { Color::Placeholder }),
            )
            .child(Icon::new(IconName::ChevronRight).size(IconSize::Small).color(Color::Muted))
    }
}

impl EventEmitter<ItemEvent> for GuideView {}

impl Focusable for GuideView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Item for GuideView {
    type Event = ItemEvent;

    fn tab_icon(&self, _window: &Window, _cx: &App) -> Option<Icon> {
        Some(Icon::new(IconName::File))
    }

    fn tab_content_text(&self, _detail: usize, _cx: &App) -> SharedString {
        match self.pr {
            Some(pr) => format!("Guide · PR #{pr}").into(),
            None => "Guide".into(),
        }
    }

    fn tab_tooltip_text(&self, _cx: &App) -> Option<SharedString> {
        Some(format!("Guided review · {}", self.overview.title).into())
    }

    fn to_item_events(event: &ItemEvent, f: &mut dyn FnMut(ItemEvent)) {
        f(*event)
    }
}

impl Render for GuideView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.theme().colors().clone();
        let overview = self.overview.clone();
        let (next_chapter, next_label) = overview.next.clone();
        let panel = self.panel.clone();
        v_flex()
            .key_context("GuideView")
            .track_focus(&self.focus_handle)
            .size_full()
            .bg(colors.editor_background)
            .child(self.render_status_bar(cx))
            .child(
                v_flex()
                    .id("guide-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p(px(14.))
                    .gap(px(14.))
                    .child(
                        h_flex()
                            .items_baseline()
                            .gap(px(10.5))
                            .child(Headline::new(overview.title.clone()).size(HeadlineSize::Small))
                            .child(Label::new(overview.meta.clone()).size(LabelSize::Small).color(Color::Muted)),
                    )
                    .when_some(overview.visual.as_ref(), |this, visual| this.child(self.render_visual(visual, cx)))
                    .child(
                        h_flex()
                            .items_start()
                            .gap(px(21.))
                            .children(overview.facts.iter().map(|fact| Self::render_fact(fact, cx))),
                    )
                    .child(
                        v_flex()
                            .child(
                                h_flex()
                                    .h(px(28.))
                                    .gap(px(7.))
                                    .border_b_1()
                                    .border_color(colors.border_variant)
                                    .child(Label::new("Chapters").weight(FontWeight::SEMIBOLD))
                                    .child(
                                        Label::new("Read them in order. Each one opens as its own tab.")
                                            .size(LabelSize::Small)
                                            .color(Color::Muted),
                                    ),
                            )
                            .children(overview.chapters.iter().map(|chapter| self.render_chapter(chapter, cx))),
                    ),
            )
            .child(
                h_flex()
                    .flex_none()
                    .h(px(44.))
                    .px(px(14.))
                    .gap(px(7.))
                    .border_t_1()
                    .border_color(colors.border_variant)
                    .bg(colors.status_bar_background)
                    .child(
                        div().flex_1().min_w_0().child(
                            Label::new(
                                "Point at a chapter to light up its part of the visual. Notes you leave in a chapter go to the review draft.",
                            )
                            .size(LabelSize::Small)
                            .color(Color::Muted)
                            .truncate(),
                        ),
                    )
                    .child(
                        Button::new("guide-next-chapter", next_label)
                            .style(ButtonStyle::Tinted(TintColor::Accent))
                            .end_icon(Icon::new(IconName::ChevronRight).size(IconSize::XSmall))
                            .on_click(move |_, window, cx| Self::open_chapter(&panel, next_chapter, window, cx)),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inline_code_loses_its_backticks_and_keeps_a_highlight() {
        let (text, highlights) = code_spans("The `n8n:qa` skill and `x`.", gpui::black());
        assert_eq!(text, "The n8n:qa skill and x.");
        let ranges: Vec<Range<usize>> = highlights.into_iter().map(|(range, _)| range).collect();
        assert_eq!(ranges, vec![4..10, 21..22]);
    }
}

//! The Guide tab of the guided review: "Where the change lives", a map of
//! the areas around the change on the fixed n8n layer rows, three short
//! facts, and the chapters as a reading path. Each area carries the chapter
//! that explains it, and the areas of the chapter you point at turn blue.

use crate::{
    actions::ReviewAction,
    panel::ReviewPanel,
    review_state::{
        DoneControl, GuideChapterRow, GuideFact, GuideLink, GuideOverview, GuidePart, GuideVisual, Layer, LayerRow, LegendEntry,
        LinkKind, PartKind,
    },
};
use gpui::{
    App, Bounds, EventEmitter, FocusHandle, Focusable, FontWeight, HighlightStyle, Hsla, IntoElement, PathBuilder,
    Pixels, Point, Render, SharedString, StyledText, TextAlign, TextRun, WeakEntity, Window, canvas, point, px,
};
use std::{cell::RefCell, ops::Range, rc::Rc};
use ui::{Indicator, TintColor, Tooltip, prelude::*};
use util::ResultExt as _;
use workspace::{Item, item::ItemEvent};

/// The width of the header of a layer row.
const ROW_HEADER_WIDTH: f32 = 170.;
const BOXES_PER_LINE: usize = 4;
/// The row header, four boxes of 150 px, their gaps and the row padding.
const MAP_MIN_WIDTH: f32 = ROW_HEADER_WIDTH + 4. * 150. + 3. * 21. + 10. + 22.;

/// The path of a box, with its leading folders cut to "…/" when it is long.
fn short_path(path: &str) -> String {
    let segments: Vec<&str> = path.split('/').collect();
    let trailing_slash = path.ends_with('/');
    let kept = if trailing_slash { 3 } else { 2 };
    if path.chars().count() <= 34 || segments.len() <= kept {
        return path.to_string();
    }
    format!("…/{}", segments[segments.len() - kept..].join("/"))
}

/// The ends of a link between two boxes: from the bottom of the source to
/// the top of a target below it, the other way for a target above, and side
/// to side in the same line. `spread` moves the start along its edge, so
/// that several links of one box do not start at one point.
fn link_ends(source: Bounds<Pixels>, target: Bounds<Pixels>, spread: f32) -> (Point<Pixels>, Point<Pixels>, bool) {
    let along = |bounds: Bounds<Pixels>| bounds.left() + bounds.size.width * spread;
    if target.top() >= source.bottom() {
        (point(along(source), source.bottom()), point(target.center().x, target.top() - px(1.)), true)
    } else if target.bottom() <= source.top() {
        (point(along(source), source.top()), point(target.center().x, target.bottom() + px(1.)), true)
    } else if target.left() >= source.right() {
        (point(source.right(), source.center().y), point(target.left() - px(1.), target.center().y), false)
    } else {
        (point(source.left(), source.center().y), point(target.right() + px(1.), target.center().y), false)
    }
}

/// The color of internal route links: orange, which the dashed yellow
/// "affects" links must not be mistaken for. The theme has no orange status
/// color, so it is the warning color half way to the error color.
fn route_color(cx: &App) -> Hsla {
    let status = cx.theme().status();
    status.warning.blend(status.error.opacity(0.5))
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
            .when_some(self.overview.done_control, |bar, control| {
                let panel = self.panel.clone();
                bar.child(crate::controls::done_button("guide-done-control", control).on_click(move |_, _, cx| {
                    panel
                        .update(cx, |panel, cx| {
                            panel.set_marked_done(ReviewAction::GuidedReview, control == DoneControl::MarkDone, cx)
                        })
                        .log_err();
                }))
            })
            .when_some(url, |bar, url| {
                bar.child(
                    Button::new("guide-open-plannotator", "Open in Plannotator")
                        .end_icon(Icon::new(IconName::ArrowUpRight).size(IconSize::XSmall).color(Color::Muted))
                        .tooltip(Tooltip::text(url.clone()))
                        .on_click(move |_, _, cx| cx.open_url(&url)),
                )
            })
    }

    fn render_part(
        &self,
        ix: usize,
        part: &GuidePart,
        lit: bool,
        placed: Rc<RefCell<Vec<Option<Bounds<Pixels>>>>>,
        cx: &Context<Self>,
    ) -> AnyElement {
        let colors = cx.theme().colors();
        let status = cx.theme().status();
        let chapter = part.chapter;
        let (border, background, mark_color) = match part.kind {
            PartKind::New => (status.created, status.created.opacity(0.08), Color::Created),
            PartKind::Changed => (colors.border_selected, colors.border_selected.opacity(0.08), Color::Accent),
            PartKind::Removed => (status.error, colors.editor_background, Color::Error),
            PartKind::Affected => (status.warning, status.warning.opacity(0.08), Color::Warning),
            PartKind::Used => (colors.text_placeholder.opacity(0.5), colors.editor_background, Color::Muted),
        };
        let file_like = part.label.contains('.') && !part.label.contains(' ');
        let mut detail = part.detail.clone().unwrap_or_default();
        if let Some(chapter) = chapter {
            if !detail.is_empty() {
                detail.push(' ');
            }
            detail.push_str(&format!("Ch {chapter}"));
        }
        let selector: SharedString = format!("guide-part-{}", part.id).into();
        v_flex()
            .id(("guide-part", ix))
            .debug_selector(move || selector.to_string())
            .relative()
            .flex_1()
            .min_w_0()
            .gap(px(2.))
            .px(px(8.))
            .py(px(7.))
            .rounded(px(4.))
            .border_1()
            .border_color(border)
            .bg(background)
            .when(part.kind == PartKind::Removed, |this| this.border_dashed())
            .when(lit, |this| this.border(px(1.5)).border_color(colors.border_selected).bg(colors.element_selection_background))
            .when_some(chapter, |this, chapter| {
                this.cursor_pointer()
                    .on_hover(cx.listener(move |this, hovered: &bool, _, cx| this.point_at(hovered.then_some(chapter), cx)))
                    .on_click({
                        let panel = self.panel.clone();
                        move |_, window, cx| Self::open_chapter(&panel, chapter - 1, window, cx)
                    })
            })
            .child(
                canvas(
                    move |bounds, _, _| {
                        if let Some(slot) = placed.borrow_mut().get_mut(ix) {
                            *slot = Some(bounds);
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            )
            .child(
                h_flex()
                    .gap(px(5.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(12.25))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(if part.kind == PartKind::Removed { colors.text_muted } else { colors.text })
                            .when(file_like, |this| this.font_buffer(cx))
                            .when(part.kind == PartKind::Removed, |this| this.line_through())
                            .child(part.label.clone()),
                    )
                    .child(
                        div()
                            .flex_none()
                            .px(px(3.5))
                            .rounded(px(3.5))
                            .border_1()
                            .border_color(border.opacity(0.6))
                            .child(Label::new(part.kind.tag()).size(LabelSize::XSmall).color(mark_color)),
                    ),
            )
            .when(!part.path.is_empty(), |this| {
                this.child(
                    div()
                        .truncate()
                        .font_buffer(cx)
                        .text_size(px(10.5))
                        .text_color(colors.text_muted)
                        .child(short_path(&part.path)),
                )
            })
            .when(!detail.is_empty(), |this| {
                this.child(
                    div()
                        .text_size(px(11.5))
                        .line_height(px(15.))
                        .line_clamp(2)
                        .text_color(colors.text)
                        .child(detail),
                )
            })
            .when(!part.problems.is_empty(), |this| {
                this.child(h_flex().pt(px(3.)).gap(px(3.)).flex_wrap().children(part.problems.iter().map(|problem| {
                    div()
                        .px(px(3.5))
                        .rounded(px(3.5))
                        .border_1()
                        .border_color(status.error.opacity(0.33))
                        .child(Label::new(problem.clone()).size(LabelSize::XSmall).color(Color::Error))
                })))
            })
            .into_any_element()
    }

    fn render_row_header(layer: Layer, cx: &Context<Self>) -> impl IntoElement {
        v_flex()
            .flex_none()
            .w(px(ROW_HEADER_WIDTH))
            .gap(px(3.))
            .child(Label::new(layer.name()).weight(FontWeight::SEMIBOLD))
            .child(
                div()
                    .font_buffer(cx)
                    .text_size(px(10.5))
                    .line_height(px(14.))
                    .text_color(cx.theme().colors().text_muted)
                    .child(layer.paths()),
            )
    }

    fn render_row(
        &self,
        row: &LayerRow,
        visual: &GuideVisual,
        lit_parts: &[usize],
        placed: &Rc<RefCell<Vec<Option<Bounds<Pixels>>>>>,
        cx: &Context<Self>,
    ) -> AnyElement {
        let colors = cx.theme().colors();
        if row.parts.is_empty() {
            return h_flex()
                .w_full()
                .min_h(px(26.))
                .px(px(10.))
                .gap(px(10.))
                .rounded(px(4.))
                .bg(colors.surface_background.opacity(0.5))
                .child(
                    div()
                        .flex_none()
                        .w(px(ROW_HEADER_WIDTH))
                        .child(Label::new(row.layer.name()).weight(FontWeight::MEDIUM)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .font_buffer(cx)
                        .text_size(px(10.5))
                        .text_color(colors.text_muted)
                        .child(row.layer.paths()),
                )
                .child(Label::new("not touched").size(LabelSize::XSmall).color(Color::Muted))
                .into_any_element();
        }
        let lines = row.parts.chunks(BOXES_PER_LINE).map(|line| {
            h_flex()
                .w_full()
                .items_start()
                .gap(px(21.))
                .children(line.iter().filter_map(|ix| {
                    let part = visual.parts.get(*ix)?;
                    Some(self.render_part(*ix, part, lit_parts.contains(ix), placed.clone(), cx))
                }))
                // Empty slots keep the boxes of a short line as wide as in a full one.
                .children((line.len()..BOXES_PER_LINE).map(|_| div().flex_1()))
        });
        h_flex()
            .w_full()
            .items_start()
            .gap(px(10.))
            .p(px(10.))
            .rounded(px(4.))
            .border_1()
            .border_color(colors.border_variant)
            .bg(colors.surface_background.opacity(0.5))
            .child(Self::render_row_header(row.layer, cx))
            .child(v_flex().flex_1().min_w_0().gap(px(28.)).children(lines))
            .into_any_element()
    }

    fn render_product_line(visual: &GuideVisual, cx: &Context<Self>) -> impl IntoElement {
        let colors = cx.theme().colors();
        let dashes = || div().flex_1().h(px(1.)).border_t_1().border_dashed().border_color(colors.text_placeholder.opacity(0.5));
        let text = if visual.product_unchanged() {
            "packages/ · the product · no file in it changes in this PR"
        } else {
            "packages/ · the product"
        };
        h_flex()
            .w_full()
            .gap(px(7.))
            .child(dashes())
            .child(Label::new(text).size(LabelSize::XSmall).color(Color::Muted))
            .child(dashes())
    }

    fn render_legend(visual: &GuideVisual, cx: &Context<Self>) -> impl IntoElement {
        let colors = cx.theme().colors();
        let status = cx.theme().status();
        let route = route_color(cx);
        h_flex().flex_wrap().gap_x(px(21.)).gap_y(px(5.)).children(visual.legend.iter().map(|entry| {
            let swatch = match entry {
                LegendEntry::Mark(kind) => {
                    let swatch = div().flex_none().w(px(16.)).h(px(10.)).rounded(px(2.)).border_1();
                    match kind {
                        PartKind::New => swatch.border_color(status.created).bg(status.created.opacity(0.08)),
                        PartKind::Changed => swatch.border_color(colors.border_selected),
                        PartKind::Removed => swatch.border_dashed().border_color(status.error),
                        PartKind::Affected => swatch.border_color(status.warning).bg(status.warning.opacity(0.08)),
                        PartKind::Used => swatch.border_color(colors.text_placeholder.opacity(0.5)),
                    }
                }
                LegendEntry::Link(kind) => {
                    let line = div().flex_none().w(px(22.)).h(px(1.)).border_t(px(1.5));
                    match kind {
                        LinkKind::Flow => line.border_color(colors.text_muted),
                        LinkKind::Affects => line.border_dashed().border_color(status.warning),
                        LinkKind::InternalRoute => line.border_dashed().border_color(route),
                    }
                }
            };
            h_flex()
                .gap(px(7.))
                .child(swatch)
                .child(Label::new(entry.text()).size(LabelSize::XSmall).color(Color::Muted))
        }))
    }

    fn render_visual(&self, visual: &GuideVisual, cx: &Context<Self>) -> AnyElement {
        let colors = cx.theme().colors();
        let status = cx.theme().status();
        let lit_parts: Vec<usize> = self.pointed.map(|chapter| visual.parts_of_chapter(chapter)).unwrap_or_default();
        let placed: Rc<RefCell<Vec<Option<Bounds<Pixels>>>>> = Rc::new(RefCell::new(vec![None; visual.parts.len()]));
        let flow_color = colors.text_muted;
        let affects_color = status.warning;
        let route = route_color(cx);
        let accent = colors.border_selected;
        let label_background = colors.editor_background;
        let label_font = theme::theme_settings(cx).ui_font(cx).clone();

        let links_visual = visual.clone();
        let links_placed = placed.clone();
        let pointed = self.pointed;
        let links = canvas(
            |_, _, _| {},
            move |_, _, window, cx| {
                let placed = links_placed.borrow();
                let mut labels = Vec::new();
                for link in &links_visual.links {
                    let (Some(Some(source)), Some(Some(target))) = (placed.get(link.from), placed.get(link.to)) else {
                        continue;
                    };
                    // Links that leave the same box spread along its edge.
                    let siblings: Vec<&GuideLink> =
                        links_visual.links.iter().filter(|other| other.from == link.from).collect();
                    let position = siblings.iter().position(|other| std::ptr::eq(*other, link)).unwrap_or(0);
                    let spread = (position as f32 + 1.) / (siblings.len() as f32 + 1.);
                    let (start, end, vertical) = link_ends(*source, *target, spread);
                    let pointed_link = links_visual.link_is_pointed(link, pointed);
                    let color = match link.kind {
                        LinkKind::InternalRoute => route,
                        LinkKind::Affects => affects_color,
                        LinkKind::Flow if pointed_link => accent,
                        LinkKind::Flow => flow_color,
                    };
                    let mut stroke = PathBuilder::stroke(px(if pointed_link { 1.6 } else { 1.3 }));
                    if link.kind != LinkKind::Flow {
                        stroke = stroke.dash_array(&[px(4.), px(3.)]);
                    }
                    stroke.move_to(start);
                    let (control_a, control_b) = if vertical {
                        let middle = (start.y + end.y) / 2.;
                        (point(start.x, middle), point(end.x, middle))
                    } else {
                        let middle = (start.x + end.x) / 2.;
                        (point(middle, start.y), point(middle, end.y))
                    };
                    stroke.cubic_bezier_to(end, control_a, control_b);
                    if let Ok(path) = stroke.build() {
                        window.paint_path(path, color);
                    }
                    let tip = if !vertical {
                        let back = if end.x >= start.x { px(-7.) } else { px(7.) };
                        [end, point(end.x + back, end.y - px(3.5)), point(end.x + back, end.y + px(3.5))]
                    } else {
                        let back = if end.y >= start.y { px(-7.) } else { px(7.) };
                        [end, point(end.x - px(3.5), end.y + back), point(end.x + px(3.5), end.y + back)]
                    };
                    let mut head = PathBuilder::fill();
                    head.add_polygon(&tip, true);
                    if let Ok(path) = head.build() {
                        window.paint_path(path, color);
                    }
                    if let Some(label) = link.label.as_ref().filter(|label| !label.is_empty()) {
                        labels.push((point((start.x + end.x) / 2., (start.y + end.y) / 2.), label.clone(), color));
                    }
                }
                for (middle, label, color) in labels {
                    let run = TextRun {
                        len: label.len(),
                        font: label_font.clone(),
                        color,
                        background_color: None,
                        underline: None,
                        strikethrough: None,
                    };
                    let shaped = window.text_system().shape_line(label.into(), px(10.5), &[run], None);
                    let origin = point(middle.x - shaped.width / 2., middle.y - px(7.));
                    window.paint_quad(
                        gpui::fill(
                            Bounds { origin: origin - point(px(3.), px(0.)), size: gpui::size(shaped.width + px(6.), px(14.)) },
                            label_background,
                        )
                        .corner_radii(px(3.)),
                    );
                    shaped.paint(origin, px(14.), TextAlign::Left, None, window, cx).log_err();
                }
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full();

        let mut rows: Vec<AnyElement> = Vec::new();
        for row in &visual.rows {
            rows.push(self.render_row(row, visual, &lit_parts, &placed, cx));
            if row.layer == Layer::RepoTooling {
                rows.push(Self::render_product_line(visual, cx).into_any_element());
            }
        }

        v_flex()
            .w_full()
            .flex_none()
            .gap(px(10.))
            .when_some(visual.summary.as_ref(), |this, summary| {
                let (text, highlights) = code_spans(summary, colors.element_background);
                this.child(
                    div()
                        .text_size(px(13.))
                        .line_height(px(20.))
                        .text_color(colors.text)
                        .child(StyledText::new(text).with_highlights(highlights)),
                )
            })
            .child(
                // A narrow pane scrolls the map sideways instead of squeezing its boxes.
                div().id("guide-map").w_full().overflow_x_scroll().child(
                    div()
                        .relative()
                        .w_full()
                        .min_w(px(MAP_MIN_WIDTH))
                        .child(v_flex().w_full().gap(px(8.)).children(rows))
                        .child(links),
                ),
            )
            .child(Self::render_legend(visual, cx))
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
            .when(pointed, |this| this.bg(colors.element_selection_background))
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
                            .map(|this| match overview.visual {
                                Some(_) => this
                                    .child(Headline::new("Where the change lives").size(HeadlineSize::Small))
                                    .child(
                                        Label::new(format!(
                                            "fixed n8n layer map · only the layers around the change · {}",
                                            overview.meta
                                        ))
                                        .size(LabelSize::Small)
                                        .color(Color::Muted),
                                    ),
                                None => this
                                    .child(Headline::new(overview.title.clone()).size(HeadlineSize::Small))
                                    .child(Label::new(overview.meta.clone()).size(LabelSize::Small).color(Color::Muted)),
                            }),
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
                                "Point at a chapter to light up its areas on the map. Notes you leave in a chapter go to the review draft.",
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

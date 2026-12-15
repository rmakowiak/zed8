//! A chapter of the guided review in its own tab: where it sits on a small
//! copy of the visual, its text, its diagram drawn natively, its concepts
//! and files, and a note field that writes to the review draft. "Open the
//! diff" shows a file of the chapter with the guide's picks, the folds, the
//! internal route bars and the finding cards.

use crate::{
    chapter_state::{ChapterDiagram, ChapterFile, ChapterNext, ChapterTab, DiffShow},
    guide_diff::{DiffFile, GuideDiff},
    guide_view::{code_spans, mini_visual},
    panel::ReviewPanel,
};
use editor::Editor;
use gpui::{
    AnyElement, App, AppContext as _, Bounds, Context, Entity, EventEmitter, FocusHandle,
    Focusable, FontWeight, IntoElement, PathBuilder, Pixels, Render, SharedString, StyledText,
    TextAlign, TextRun, WeakEntity, Window, canvas, point, px,
};
use std::ops::RangeInclusive;
use ui::{TintColor, prelude::*};
use util::ResultExt as _;
use workspace::{
    Item,
    item::{ItemEvent, TabContentParams},
};

const DIAGRAM_HEADER: f32 = 26.;
const DIAGRAM_STEP: f32 = 26.;
const DIAGRAM_PADDING_X: f32 = 14.;

/// The file of the chapter that the diff shows, and how.
struct DiffMode {
    path: String,
    file: Option<DiffFile>,
    show: DiffShow,
    /// Folds that you opened.
    opened: Vec<RangeInclusive<u32>>,
}

pub struct GuideChapterView {
    tab: ChapterTab,
    pr: Option<u64>,
    panel: WeakEntity<ReviewPanel>,
    diff: Option<DiffMode>,
    note: Entity<Editor>,
    focus_handle: FocusHandle,
}

impl GuideChapterView {
    pub fn new(
        tab: ChapterTab,
        pr: Option<u64>,
        panel: WeakEntity<ReviewPanel>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let note = cx.new(|cx| {
            let mut editor = Editor::auto_height(3, 12, window, cx);
            editor.set_placeholder_text(
                "A question or a note on this chapter. It goes to the review draft.",
                window,
                cx,
            );
            editor
        });
        Self {
            tab,
            pr,
            panel,
            diff: None,
            note,
            focus_handle: cx.focus_handle(),
        }
    }

    pub fn chapter(&self) -> usize {
        self.tab.chapter
    }

    #[cfg(test)]
    pub(crate) fn tab(&self) -> &ChapterTab {
        &self.tab
    }

    #[cfg(test)]
    pub(crate) fn note_editor(&self) -> Entity<Editor> {
        self.note.clone()
    }

    #[cfg(test)]
    pub(crate) fn shows_diff(&self) -> Option<(&str, DiffShow)> {
        self.diff
            .as_ref()
            .map(|diff| (diff.path.as_str(), diff.show))
    }

    /// The chapter as the review state holds it now. Another chapter starts
    /// on its text.
    pub fn set_tab(&mut self, tab: ChapterTab, cx: &mut Context<Self>) {
        if tab.chapter != self.tab.chapter {
            self.diff = None;
            cx.emit(ItemEvent::UpdateTab);
        }
        if tab != self.tab {
            self.tab = tab;
            cx.notify();
        }
    }

    pub fn open_diff(&mut self, path: String, file: Option<DiffFile>, cx: &mut Context<Self>) {
        self.diff = Some(DiffMode {
            path,
            file,
            show: DiffShow::Picks,
            opened: Vec::new(),
        });
        cx.notify();
    }

    pub fn set_show(&mut self, show: DiffShow, cx: &mut Context<Self>) {
        if let Some(diff) = self.diff.as_mut() {
            diff.show = show;
            diff.opened.clear();
            cx.notify();
        }
    }

    fn close_diff(&mut self, cx: &mut Context<Self>) {
        self.diff = None;
        cx.notify();
    }

    fn show_chapter(&self, chapter: usize, window: &mut Window, cx: &mut App) {
        let panel = self.panel.clone();
        // The panel updates this tab: from inside an update of it that would panic.
        window.defer(cx, move |window, cx| {
            panel
                .update(cx, |panel, cx| {
                    panel.request_open(crate::OpenReview::GuideChapter(chapter), window, cx)
                })
                .log_err();
        });
    }

    fn finish(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let chapter = self.tab.chapter;
        let next = self.tab.main_next;
        let panel = self.panel.clone();
        window.defer(cx, move |window, cx| {
            panel
                .update(cx, |panel, cx| {
                    panel.finish_chapter(chapter, next, window, cx)
                })
                .log_err();
        });
    }

    fn request_diff(&mut self, path: String, cx: &mut Context<Self>) {
        let file = self
            .panel
            .upgrade()
            .and_then(|panel| panel.read(cx).chapter_diff_file(&path));
        self.open_diff(path, file, cx);
    }

    fn add_note(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.note.read(cx).text(cx).trim().to_string();
        if text.is_empty() {
            return;
        }
        self.note
            .update(cx, |editor, cx| editor.set_text("", window, cx));
        let chapter = self.tab.chapter;
        let panel = self.panel.clone();
        cx.defer(move |cx| {
            panel
                .update(cx, |panel, cx| panel.add_chapter_note(chapter, text, cx))
                .log_err();
        });
    }

    fn render_nav(&self, cx: &Context<Self>) -> impl IntoElement {
        let colors = cx.theme().colors();
        h_flex()
            .h(px(32.))
            .flex_none()
            .px(px(10.5))
            .gap(px(7.))
            .border_b_1()
            .border_color(colors.border_variant)
            .child(div().flex_1().min_w_0().when_some(
                self.tab.previous.clone(),
                |this, (chapter, label)| {
                    this.child(
                        Button::new("chapter-previous", label)
                            .color(Color::Muted)
                            .start_icon(
                                Icon::new(IconName::ChevronLeft)
                                    .size(IconSize::XSmall)
                                    .color(Color::Muted),
                            )
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.show_chapter(chapter, window, cx)
                            })),
                    )
                },
            ))
            .child(Label::new(self.tab.position.clone()).color(Color::Muted))
            .child(h_flex().flex_1().min_w_0().justify_end().when_some(
                self.tab.next.clone(),
                |this, (chapter, label)| {
                    this.child(
                        Button::new("chapter-next", label)
                            .color(Color::Muted)
                            .end_icon(
                                Icon::new(IconName::ChevronRight)
                                    .size(IconSize::XSmall)
                                    .color(Color::Muted),
                            )
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.show_chapter(chapter, window, cx)
                            })),
                    )
                },
            ))
    }

    fn section_label(text: &'static str) -> impl IntoElement {
        Label::new(text.to_uppercase())
            .size(LabelSize::XSmall)
            .color(Color::Placeholder)
    }

    fn render_text(text: &str, cx: &App) -> impl IntoElement {
        let (plain, highlights) = code_spans(text, cx.theme().colors().element_background);
        div()
            .text_size(rems(0.875))
            .line_height(px(20.))
            .text_color(cx.theme().colors().text)
            .child(StyledText::new(plain).with_highlights(highlights))
    }

    fn render_diagram(diagram: &ChapterDiagram, cx: &App) -> AnyElement {
        let colors = cx.theme().colors();
        let status = cx.theme().status();
        let line_color = colors.text_placeholder;
        let lane_color = colors.border;
        let label_color = colors.text_muted;
        let name_color = colors.text;
        let warn_color = status.warning;
        let font = theme::theme_settings(cx).ui_font(cx).clone();
        let height = DIAGRAM_HEADER + diagram.steps.len() as f32 * DIAGRAM_STEP + 8.;
        let diagram = diagram.clone();
        let painted = canvas(
            |_, _, _| {},
            move |bounds: Bounds<Pixels>, _, window, cx| {
                let lanes = diagram.lanes.len().max(1);
                let inner = f32::from(bounds.size.width) - 2. * DIAGRAM_PADDING_X;
                // Each lane sits in the middle of its share of the width.
                let lane_x = |lane: usize| {
                    bounds.left()
                        + px(DIAGRAM_PADDING_X + inner * (lane as f32 + 0.5) / lanes as f32)
                };
                let shape = |text: &str, size: Pixels, color, window: &mut Window| {
                    let run = TextRun {
                        len: text.len(),
                        font: font.clone(),
                        color,
                        background_color: None,
                        underline: None,
                        strikethrough: None,
                    };
                    window
                        .text_system()
                        .shape_line(text.to_string().into(), size, &[run], None)
                };
                for (ix, name) in diagram.lanes.iter().enumerate() {
                    let x = lane_x(ix);
                    let shaped = shape(name, px(12.), name_color, window);
                    shaped
                        .paint(
                            point(x - shaped.width / 2., bounds.top() + px(4.)),
                            px(16.),
                            TextAlign::Left,
                            None,
                            window,
                            cx,
                        )
                        .log_err();
                    let mut y = bounds.top() + px(DIAGRAM_HEADER);
                    while y < bounds.bottom() - px(4.) {
                        window.paint_quad(gpui::fill(
                            Bounds {
                                origin: point(x, y),
                                size: gpui::size(px(1.), px(3.)),
                            },
                            lane_color,
                        ));
                        y += px(6.);
                    }
                }
                for (ix, step) in diagram.steps.iter().enumerate() {
                    let top = bounds.top() + px(DIAGRAM_HEADER + ix as f32 * DIAGRAM_STEP);
                    let line_y = top + px(DIAGRAM_STEP - 5.);
                    let (start, end) = (lane_x(step.from), lane_x(step.to));
                    let color = if step.warns { warn_color } else { line_color };
                    let forward = end >= start;
                    let mut stroke = PathBuilder::stroke(px(1.3));
                    stroke.move_to(point(start, line_y));
                    stroke.line_to(point(end, line_y));
                    if let Ok(path) = stroke.build() {
                        window.paint_path(path, color);
                    }
                    let back = if forward { px(-7.) } else { px(7.) };
                    let mut head = PathBuilder::fill();
                    head.add_polygon(
                        &[
                            point(end, line_y),
                            point(end + back, line_y - px(4.)),
                            point(end + back, line_y + px(4.)),
                        ],
                        true,
                    );
                    if let Ok(path) = head.build() {
                        window.paint_path(path, color);
                    }
                    if !step.text.is_empty() {
                        let shaped = shape(
                            &step.text,
                            px(10.5),
                            if step.warns { warn_color } else { label_color },
                            window,
                        );
                        let middle = (start + end) / 2.;
                        shaped
                            .paint(
                                point(middle - shaped.width / 2., top + px(2.)),
                                px(13.),
                                TextAlign::Left,
                                None,
                                window,
                                cx,
                            )
                            .log_err();
                    }
                }
            },
        )
        .w_full()
        .h(px(height));
        div()
            .w_full()
            .py(px(10.5))
            .rounded(px(5.25))
            .border_1()
            .border_color(colors.border_variant)
            .bg(colors.surface_background)
            .child(painted)
            .into_any_element()
    }

    fn render_file(&self, ix: usize, file: &ChapterFile, cx: &Context<Self>) -> impl IntoElement {
        let colors = cx.theme().colors();
        let status = cx.theme().status();
        let path = file.path.clone();
        h_flex()
            .w_full()
            .gap(px(10.5))
            .px(px(10.5))
            .py(px(9.))
            .rounded(px(5.25))
            .border_1()
            .border_color(colors.border_variant)
            .bg(colors.surface_background)
            .child(
                Icon::new(IconName::File)
                    .size(IconSize::Small)
                    .color(Color::Warning),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap(px(2.))
                    .child(
                        h_flex()
                            .gap(px(5.25))
                            .child(
                                div()
                                    .font_buffer(cx)
                                    .text_size(rems(0.857))
                                    .child(file.name.clone()),
                            )
                            .child(
                                Label::new(file.dir.clone())
                                    .size(LabelSize::Small)
                                    .color(Color::Muted)
                                    .truncate(),
                            )
                            .when_some(file.added, |this, added| {
                                this.child(
                                    div()
                                        .font_buffer(cx)
                                        .text_size(rems(0.785))
                                        .text_color(status.created)
                                        .child(format!("+{added}")),
                                )
                            }),
                    )
                    .when(!file.summary.is_empty(), |this| {
                        this.child(Label::new(file.summary.clone()).color(Color::Muted))
                    })
                    .when(!file.problems.is_empty(), |this| {
                        this.child(h_flex().pt(px(2.)).gap(px(3.5)).children(
                            file.problems.iter().map(|problem| {
                                div()
                                    .px(px(3.5))
                                    .rounded(px(3.5))
                                    .border_1()
                                    .border_color(status.error.opacity(0.33))
                                    .child(
                                        Label::new(problem.clone())
                                            .size(LabelSize::Small)
                                            .color(Color::Error),
                                    )
                            }),
                        ))
                    }),
            )
            .child(
                div()
                    .debug_selector(move || format!("chapter-open-diff-{ix}"))
                    .child(
                        Button::new(("chapter-open-diff", ix), "Open the diff")
                            .style(ButtonStyle::Filled)
                            .size(ButtonSize::Large)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.request_diff(path.clone(), cx)
                            })),
                    ),
            )
    }

    fn render_text_mode(&self, cx: &mut Context<Self>) -> AnyElement {
        let colors = cx.theme().colors().clone();
        let status = cx.theme().status().clone();
        let tab = &self.tab;
        let has_note = !self.note.read(cx).text(cx).trim().is_empty();
        v_flex()
            .id("chapter-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .p(px(14.))
            .gap(px(14.))
            .child(
                h_flex()
                    .items_start()
                    .gap(px(21.))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap(px(7.))
                            .child(Headline::new(tab.title.clone()).size(HeadlineSize::Small))
                            .children(tab.paragraphs.iter().map(|paragraph| {
                                div()
                                    .when(paragraph.warns, |this| {
                                        this.px(px(9.))
                                            .py(px(5.25))
                                            .rounded(px(3.5))
                                            .bg(status.warning.opacity(0.1))
                                            .border_1()
                                            .border_color(status.warning.opacity(0.25))
                                    })
                                    .child(Self::render_text(&paragraph.text, cx))
                            })),
                    )
                    .when_some(tab.visual.as_ref(), |this, visual| {
                        this.child(
                            v_flex()
                                .flex_none()
                                .w(px(350.))
                                .gap(px(3.5))
                                .child(Self::section_label("Where you are"))
                                .child(
                                    div()
                                        .id("chapter-mini-visual")
                                        .w(px(350.))
                                        .h(px(145.))
                                        .rounded(px(5.25))
                                        .border_1()
                                        .border_color(colors.border_variant)
                                        .bg(colors.editor_background)
                                        .overflow_hidden()
                                        .child(mini_visual(visual, tab.lit_parts(), cx)),
                                ),
                        )
                    }),
            )
            .when(tab.diagram.is_some() || !tab.concepts.is_empty(), |this| {
                this.child(
                    h_flex()
                        .items_start()
                        .gap(px(21.))
                        .child(v_flex().flex_1().min_w_0().gap(px(5.25)).when_some(
                            tab.diagram.as_ref(),
                            |this, diagram| {
                                this.child(
                                    Label::new(diagram.title.to_uppercase())
                                        .size(LabelSize::XSmall)
                                        .color(Color::Placeholder),
                                )
                                .child(Self::render_diagram(diagram, cx))
                            },
                        ))
                        .when(!tab.concepts.is_empty(), |this| {
                            this.child(
                                v_flex()
                                    .flex_none()
                                    .w(px(350.))
                                    .gap(px(7.))
                                    .child(Self::section_label("Concepts"))
                                    .children(
                                        tab.concepts
                                            .iter()
                                            .map(|concept| Self::render_text(concept, cx)),
                                    ),
                            )
                        }),
                )
            })
            .child(
                v_flex()
                    .gap(px(5.25))
                    .child(Self::section_label("Files in this chapter"))
                    .children(
                        tab.files
                            .iter()
                            .enumerate()
                            .map(|(ix, file)| self.render_file(ix, file, cx)),
                    ),
            )
            .child(
                v_flex()
                    .gap(px(5.25))
                    .child(Self::section_label("Your notes"))
                    .children(tab.notes.iter().map(|note| {
                        h_flex()
                            .gap(px(7.))
                            .px(px(9.))
                            .py(px(5.25))
                            .border_l_2()
                            .border_color(colors.border_selected)
                            .child(Label::new(note.clone()))
                    }))
                    .child(
                        div()
                            .id("chapter-note")
                            .min_h(px(56.))
                            .px(px(9.))
                            .py(px(7.))
                            .rounded(px(5.25))
                            .border_1()
                            .border_color(colors.border)
                            .child(self.note.clone()),
                    )
                    .child(
                        h_flex().justify_end().child(
                            div().debug_selector(|| "chapter-add-note".into()).child(
                                Button::new("chapter-add-note", "Add to the review draft")
                                    .disabled(!has_note)
                                    .on_click(
                                        cx.listener(|this, _, window, cx| {
                                            this.add_note(window, cx)
                                        }),
                                    ),
                            ),
                        ),
                    ),
            )
            .into_any_element()
    }

    fn render_diff_bar(
        &self,
        diff: &crate::chapter_state::ChapterDiff,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let colors = cx.theme().colors();
        let status = cx.theme().status();
        let show = self.diff.as_ref().map(|diff| diff.show).unwrap_or_default();
        h_flex()
            .h(px(32.))
            .flex_none()
            .px(px(10.5))
            .gap(px(7.))
            .border_b_1()
            .border_color(colors.border_variant)
            .child(
                Button::new("chapter-text", "Chapter text")
                    .color(Color::Muted)
                    .start_icon(
                        Icon::new(IconName::ChevronLeft)
                            .size(IconSize::XSmall)
                            .color(Color::Muted),
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.close_diff(cx))),
            )
            .child(div().w(px(1.)).h(px(14.)).bg(colors.border))
            .child(
                div()
                    .font_buffer(cx)
                    .text_size(rems(0.857))
                    .child(diff.name.clone()),
            )
            .child(
                Label::new(diff.kind)
                    .size(LabelSize::Small)
                    .color(Color::Muted),
            )
            .child(
                div()
                    .font_buffer(cx)
                    .text_size(rems(0.785))
                    .text_color(status.created)
                    .child(format!("+{}", diff.added)),
            )
            .child(div().flex_1())
            .child(
                h_flex()
                    .p(px(1.75))
                    .gap(px(1.75))
                    .rounded(px(5.25))
                    .border_1()
                    .border_color(colors.border_variant)
                    .child(
                        Button::new("chapter-show-picks", diff.picks_label.clone())
                            .toggle_state(show == DiffShow::Picks)
                            .selected_style(ButtonStyle::Filled)
                            .on_click(
                                cx.listener(|this, _, _, cx| this.set_show(DiffShow::Picks, cx)),
                            ),
                    )
                    .child(
                        div()
                            .debug_selector(|| "chapter-show-whole-file".into())
                            .child(
                                Button::new("chapter-show-whole-file", "Whole file")
                                    .toggle_state(show == DiffShow::WholeFile)
                                    .selected_style(ButtonStyle::Filled)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.set_show(DiffShow::WholeFile, cx)
                                    })),
                            ),
                    ),
            )
    }

    fn render_legend(cx: &Context<Self>) -> impl IntoElement {
        let colors = cx.theme().colors();
        let status = cx.theme().status();
        let bar = |color| div().flex_none().w(px(3.)).h(px(12.)).bg(color);
        h_flex()
            .flex_none()
            .px(px(10.5))
            .py(px(5.25))
            .gap(px(14.))
            .border_b_1()
            .border_color(colors.border_variant)
            .child(
                h_flex().gap(px(5.25)).child(bar(status.warning)).child(
                    Label::new("Calls a route that is not a public contract")
                        .size(LabelSize::Small)
                        .color(Color::Muted),
                ),
            )
            .child(
                h_flex().gap(px(5.25)).child(bar(status.error)).child(
                    Label::new("Finding of the agent review")
                        .size(LabelSize::Small)
                        .color(Color::Muted),
                ),
            )
            .child(
                h_flex()
                    .gap(px(5.25))
                    .child(
                        div()
                            .size(px(10.))
                            .rounded(px(2.))
                            .border_1()
                            .border_color(colors.text_placeholder),
                    )
                    .child(
                        Label::new("Folded: the guide skips it, click to open")
                            .size(LabelSize::Small)
                            .color(Color::Muted),
                    ),
            )
    }

    fn render_diff_mode(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(mode) = self.diff.as_ref() else {
            return div().into_any_element();
        };
        let diff = match (&mode.file, self.panel.upgrade()) {
            (Some(file), Some(panel)) => panel.read(cx).chapter_diff(
                self.tab.chapter,
                &mode.path,
                file,
                mode.show,
                &mode.opened,
            ),
            _ => None,
        };
        let Some(diff) = diff else {
            return v_flex()
                .flex_1()
                .p(px(14.))
                .gap(px(7.))
                .child(
                    Button::new("chapter-text", "Chapter text")
                        .color(Color::Muted)
                        .start_icon(
                            Icon::new(IconName::ChevronLeft)
                                .size(IconSize::XSmall)
                                .color(Color::Muted),
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.close_diff(cx))),
                )
                .child(
                    Label::new("The diff of this file is not in the review folder.")
                        .color(Color::Muted),
                )
                .into_any_element();
        };
        let panel = self.panel.clone();
        let view = cx.weak_entity();
        let rows = GuideDiff::new("chapter-diff", diff.rows.clone())
            .on_fold_click(move |start, end, _, cx| {
                view.update(cx, |this, cx| {
                    if let Some(diff) = this.diff.as_mut() {
                        diff.opened.push(start..=end);
                        cx.notify();
                    }
                })
                .log_err();
            })
            .on_card_toggle(move |key, ticked, _, cx| {
                let key = key.to_string();
                let panel = panel.clone();
                cx.defer(move |cx| {
                    panel
                        .update(cx, |panel, cx| panel.tick_draft_item(&key, ticked, cx))
                        .log_err();
                });
            });
        v_flex()
            .flex_1()
            .min_h_0()
            .child(self.render_diff_bar(&diff, cx))
            .child(Self::render_legend(cx))
            .child(
                div()
                    .id("chapter-diff-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(rows),
            )
            .into_any_element()
    }
}

impl EventEmitter<ItemEvent> for GuideChapterView {}

impl Focusable for GuideChapterView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Item for GuideChapterView {
    type Event = ItemEvent;

    fn tab_content(&self, params: TabContentParams, _window: &Window, cx: &App) -> AnyElement {
        let colors = cx.theme().colors();
        h_flex()
            .gap(px(5.25))
            .child(
                div()
                    .flex_none()
                    .size(px(14.))
                    .rounded_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(colors.border_selected)
                    .text_size(px(9.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(gpui::white())
                    .child((self.tab.chapter + 1).to_string()),
            )
            .child(
                Label::new(self.tab.title.clone())
                    .single_line()
                    .color(params.text_color()),
            )
            .into_any_element()
    }

    fn tab_content_text(&self, _detail: usize, _cx: &App) -> SharedString {
        format!("{} · {}", self.tab.chapter + 1, self.tab.title).into()
    }

    fn tab_tooltip_text(&self, _cx: &App) -> Option<SharedString> {
        Some(match self.pr {
            Some(pr) => format!("Guide · PR #{pr} · {}", self.tab.position).into(),
            None => self.tab.position.clone().into(),
        })
    }

    fn to_item_events(event: &ItemEvent, f: &mut dyn FnMut(ItemEvent)) {
        f(*event)
    }
}

impl Render for GuideChapterView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.theme().colors().clone();
        let in_diff = self.diff.is_some();
        let hint = if in_diff {
            "Tick a finding to put it in the review draft.".to_string()
        } else {
            self.tab.read_line.clone()
        };
        v_flex()
            .key_context("GuideChapterView")
            .track_focus(&self.focus_handle)
            .size_full()
            .bg(colors.editor_background)
            .when(!in_diff, |this| this.child(self.render_nav(cx)))
            .map(|this| {
                if in_diff {
                    this.child(self.render_diff_mode(cx))
                } else {
                    this.child(self.render_text_mode(cx))
                }
            })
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
                            Label::new(hint)
                                .size(LabelSize::Small)
                                .color(Color::Muted)
                                .truncate(),
                        ),
                    )
                    .child(
                        div().debug_selector(|| "chapter-finish".into()).child(
                            Button::new("chapter-finish", self.tab.main_button.clone())
                                .style(ButtonStyle::Tinted(TintColor::Accent))
                                .when(
                                    self.tab.main_next != ChapterNext::Guide || !self.tab.read,
                                    |button| {
                                        button.end_icon(
                                            Icon::new(IconName::ChevronRight)
                                                .size(IconSize::XSmall),
                                        )
                                    },
                                )
                                .on_click(
                                    cx.listener(|this, _, window, cx| this.finish(window, cx)),
                                ),
                        ),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        actions::ReviewAction,
        github::GlobalGitHub,
        review_state::DraftSectionKind,
        test_support::{FixtureReview, add_review_panel},
    };
    use agent_ui::TerminalId;
    use fs::FakeFs;
    use gpui::{Modifiers, TestAppContext, VisualTestContext};
    use project::Project;
    use settings::SettingsStore;
    use thread_board::StepState;
    use workspace::Workspace;

    const GUIDED_REVIEW: &str = "6f1c1f0e-0000-4000-8000-000000000003";
    const HARNESS: &str = ".agents/skills/context-mcp-qa/scripts/harness.mjs";

    struct Setup {
        _review: FixtureReview,
        _data: crate::paths::DataRootGuard,
        workspace: Entity<Workspace>,
        panel: Entity<ReviewPanel>,
    }

    async fn open_chapter_2(cx: &mut TestAppContext) -> Option<(Setup, &mut VisualTestContext)> {
        let Some(review) = FixtureReview::load("pr-47233").unwrap() else {
            eprintln!("skipped: zed8/review-cycle/fixtures is missing");
            return None;
        };
        review
            .set_action_thread(ReviewAction::GuidedReview, GUIDED_REVIEW)
            .unwrap();
        let data = review.use_data();
        cx.update(|cx| {
            let settings = SettingsStore::test(cx);
            cx.set_global(settings);
            theme_settings::init(theme::LoadThemes::JustBase, cx);
            editor::init(cx);
            cx.set_global(GlobalGitHub(std::sync::Arc::new(review.github())));
        });
        let fs = FakeFs::new(cx.executor());
        fs.insert_tree(&review.worktree, serde_json::json!({}))
            .await;
        let project = Project::test(fs, [review.worktree.as_path()], cx).await;
        let (workspace, cx) =
            cx.add_window_view(|window, cx| Workspace::test_new(project, window, cx));
        let panel = workspace.update_in(cx, |workspace, window, cx| {
            add_review_panel(workspace, window, cx)
        });
        cx.run_until_parked();
        panel.update_in(cx, |panel, window, cx| {
            panel.request_open(crate::OpenReview::GuideChapter(1), window, cx)
        });
        cx.run_until_parked();
        Some((
            Setup {
                _review: review,
                _data: data,
                workspace,
                panel,
            },
            cx,
        ))
    }

    fn chapter_view(setup: &Setup, cx: &mut VisualTestContext) -> Entity<GuideChapterView> {
        setup
            .workspace
            .read_with(cx, |workspace, cx| {
                workspace.active_item(cx)?.downcast::<GuideChapterView>()
            })
            .expect("the chapter tab is active")
    }

    fn click(selector: &str, cx: &mut VisualTestContext) {
        let selector: &'static str = Box::leak(selector.to_string().into_boxed_str());
        let bounds = cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("the chapter tab shows no {selector}"));
        cx.simulate_click(bounds.center(), Modifiers::none());
        cx.run_until_parked();
    }

    fn draft_row(
        setup: &Setup,
        kind: DraftSectionKind,
        key_or_title: &str,
        cx: &mut VisualTestContext,
    ) -> Option<crate::review_state::DraftRow> {
        setup.panel.read_with(cx, |panel, _| {
            crate::review_state::draft_sections(panel.state())
                .sections
                .into_iter()
                .find(|section| section.kind == kind)?
                .rows
                .into_iter()
                .find(|row| row.key == key_or_title || row.title == key_or_title)
        })
    }

    #[gpui::test]
    async fn the_note_field_adds_your_comment_to_the_draft(cx: &mut TestAppContext) {
        let Some((setup, cx)) = open_chapter_2(cx).await else {
            return;
        };
        let view = chapter_view(&setup, cx);
        assert_eq!(
            view.read_with(cx, |view, _| view.tab().title.clone()),
            "The harness"
        );
        let editor = view.read_with(cx, |view, _| view.note_editor());
        editor.update_in(cx, |editor, window, cx| {
            editor.insert(
                "Why does the harness pass the whole shell environment?",
                window,
                cx,
            )
        });
        cx.run_until_parked();
        click("chapter-add-note", cx);

        let row = draft_row(
            &setup,
            DraftSectionKind::YourComments,
            "Chapter 2 · The harness",
            cx,
        )
        .expect("the note is in Your comments");
        assert!(row.ticked, "a note goes into the draft ticked");
        assert_eq!(
            editor.read_with(cx, |editor, cx| editor.text(cx)),
            "",
            "the field is empty again"
        );
        assert_eq!(
            view.read_with(cx, |view, _| view.tab().notes.clone()),
            vec!["Why does the harness pass the whole shell environment?".to_string()]
        );
    }

    #[gpui::test]
    async fn mark_as_read_ticks_the_chapter_step_and_opens_the_next_chapter(
        cx: &mut TestAppContext,
    ) {
        let Some((setup, cx)) = open_chapter_2(cx).await else {
            return;
        };
        let tab_count = |cx: &mut VisualTestContext| {
            setup
                .workspace
                .read_with(cx, |workspace, cx| workspace.items(cx).count())
        };
        let before = tab_count(cx);
        click("chapter-finish", cx);

        let terminal = TerminalId::from_key_string(GUIDED_REVIEW).unwrap();
        let steps: Vec<StepState> = cx.update(|_, cx| {
            thread_board::review_row(terminal, cx)
                .expect("the sidebar row of the guided review")
                .steps
                .into_iter()
                .map(|step| step.state)
                .collect()
        });
        assert_eq!(
            steps,
            vec![StepState::ToDo, StepState::Done, StepState::ToDo]
        );

        let view = chapter_view(&setup, cx);
        assert_eq!(
            view.read_with(cx, |view, _| view.chapter()),
            2,
            "chapter 3 opens"
        );
        assert_eq!(
            tab_count(cx),
            before,
            "the chapter tab shows the next chapter"
        );
        assert_eq!(
            view.read_with(cx, |view, _| view.tab().read_line.clone()),
            "1 of 3 read"
        );
    }

    #[gpui::test]
    async fn the_diff_shows_the_picks_the_whole_file_and_ticks_a_finding_into_the_dock(
        cx: &mut TestAppContext,
    ) {
        let Some((setup, cx)) = open_chapter_2(cx).await else {
            return;
        };
        click("chapter-open-diff-0", cx);
        let view = chapter_view(&setup, cx);
        assert_eq!(
            view.read_with(cx, |view, _| view
                .shows_diff()
                .map(|(path, show)| (path.to_string(), show))),
            Some((HARNESS.to_string(), DiffShow::Picks))
        );
        assert!(
            cx.debug_bounds("chapter-diff-fold-1").is_some(),
            "lines 1 to 93 are folded"
        );
        assert!(cx.debug_bounds("chapter-diff-line-94").is_some());

        let ticked = |cx: &mut VisualTestContext| {
            draft_row(&setup, DraftSectionKind::Findings, "agent:gr-02", cx).map(|row| row.ticked)
        };
        let before = ticked(cx);
        click("chapter-diff-tick-agent:gr-02", cx);
        assert_eq!(
            ticked(cx),
            Some(!before.unwrap_or(false)),
            "the tick shows in the dock"
        );

        click("chapter-show-whole-file", cx);
        assert_eq!(
            view.read_with(cx, |view, _| view.shows_diff().map(|(_, show)| show)),
            Some(DiffShow::WholeFile)
        );
        assert!(
            cx.debug_bounds("chapter-diff-fold-1").is_none(),
            "the whole file has no fold"
        );
    }
}

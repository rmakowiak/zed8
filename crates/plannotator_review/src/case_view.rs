//! The tab of one acceptance test case of the review draft. It edits the
//! title, the screenshots, Expected, Observed, Steps and Why it fails. Your
//! text goes into the draft store as you type, through the Review panel, so
//! the dock shows it at once.

use crate::{
    panel::ReviewPanel,
    review_round::CaseField,
    review_state::{CaseShot, CaseTab},
};
use editor::{Editor, EditorEvent};
use gpui::{
    App, AppContext as _, ClipboardEntry, Context, Entity, EventEmitter, ExternalPaths,
    FocusHandle, Focusable, FontWeight, KeyDownEvent, ObjectFit, Render, SharedString,
    Subscription, TextStyleRefinement, WeakEntity, Window, img, px,
};
use std::{collections::HashMap, path::PathBuf};
use ui::{Checkbox, Indicator, ToggleState, Tooltip, prelude::*};
use util::ResultExt as _;
use workspace::{Item, item::ItemEvent};

const PAGE_WIDTH: f32 = 1040.;
const PROOF_WIDTH: f32 = 230.;
const SHOT_HEIGHT: f32 = 96.;

pub struct CaseView {
    tab: CaseTab,
    panel: WeakEntity<ReviewPanel>,
    fields: Vec<(CaseField, Entity<Editor>)>,
    /// The caption editor of each screenshot, by its file.
    captions: HashMap<String, Entity<Editor>>,
    /// A newer state from the store, for the editors at the next render.
    pending: Option<CaseTab>,
    /// Reset was clicked: the next state puts the test's text into every editor.
    reload: bool,
    error: Option<String>,
    focus_handle: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

impl CaseView {
    pub fn new(
        tab: CaseTab,
        panel: WeakEntity<ReviewPanel>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut subscriptions = Vec::new();
        let mut fields = Vec::new();
        for field in CaseField::ALL {
            let editor = cx.new(|cx| {
                let mut editor = match field {
                    CaseField::Title => Editor::single_line(window, cx),
                    CaseField::Expected | CaseField::Observed => {
                        Editor::auto_height(4, 16, window, cx)
                    }
                    CaseField::Steps => Editor::auto_height(2, 20, window, cx),
                    CaseField::WhyItFails => Editor::auto_height(1, 10, window, cx),
                };
                if field == CaseField::Title {
                    editor.set_text_style_refinement(TextStyleRefinement {
                        font_size: Some(rems(1.).into()),
                        font_weight: Some(FontWeight::SEMIBOLD),
                        ..Default::default()
                    });
                }
                editor.set_placeholder_text(placeholder(field), window, cx);
                editor
            });
            subscriptions.push(cx.subscribe(
                &editor,
                move |this, editor, event: &EditorEvent, cx| {
                    if matches!(event, EditorEvent::BufferEdited) {
                        let text = editor.read(cx).text(cx);
                        // Text from the store is no edit of yours.
                        if this
                            .tab
                            .fields
                            .iter()
                            .any(|stored| stored.field == field && stored.text == text)
                        {
                            return;
                        }
                        this.save(
                            move |panel, case_id, cx| {
                                panel.set_case_field(case_id, field, text, cx)
                            },
                            cx,
                        );
                    }
                },
            ));
            fields.push((field, editor));
        }
        let mut view = Self {
            tab: tab.clone(),
            panel,
            fields,
            captions: HashMap::new(),
            pending: None,
            reload: true,
            error: None,
            focus_handle: cx.focus_handle(),
            _subscriptions: subscriptions,
        };
        view.load(tab, window, cx);
        view
    }

    pub fn case_id(&self) -> &str {
        &self.tab.id
    }

    pub fn field_editor(&self, field: CaseField) -> Option<Entity<Editor>> {
        self.fields
            .iter()
            .find(|(each, _)| *each == field)
            .map(|(_, editor)| editor.clone())
    }

    /// The newest state of the case from the store. An editor that you
    /// type in keeps its text: it is newer than the store.
    pub fn set_tab(&mut self, tab: CaseTab, cx: &mut Context<Self>) {
        let newest = self.pending.as_ref().unwrap_or(&self.tab);
        if tab == *newest && !self.reload {
            return;
        }
        if tab.tab_title != newest.tab_title {
            cx.emit(ItemEvent::UpdateTab);
        }
        // The editors get the text at the next render, where a window is.
        self.pending = Some(tab);
        cx.notify();
    }

    fn load(&mut self, tab: CaseTab, window: &mut Window, cx: &mut Context<Self>) {
        let reload = std::mem::take(&mut self.reload);
        // The tab first: an editor event of the new text compares with it.
        self.tab = tab.clone();
        for (field, editor) in &self.fields {
            let Some(text) = tab
                .fields
                .iter()
                .find(|text| text.field == *field)
                .map(|text| text.text.clone())
            else {
                continue;
            };
            let focused = editor.focus_handle(cx).is_focused(window);
            editor.update(cx, |editor, cx| {
                editor.set_read_only(tab.read_only);
                if editor.text(cx) != text && (reload || !focused) {
                    editor.set_text(text, window, cx);
                }
            });
        }
        self.captions
            .retain(|file, _| tab.shots.iter().any(|shot| shot.file == *file));
        for shot in &tab.shots {
            let editor = match self.captions.get(&shot.file) {
                Some(editor) => editor.clone(),
                None => {
                    let editor = cx.new(|cx| {
                        let mut editor = Editor::single_line(window, cx);
                        editor.set_text_style_refinement(TextStyleRefinement {
                            font_size: Some(rems(0.75).into()),
                            ..Default::default()
                        });
                        editor.set_placeholder_text("Caption", window, cx);
                        editor
                    });
                    let path = shot.path.clone();
                    self._subscriptions.push(cx.subscribe(
                        &editor,
                        move |this, editor, event: &EditorEvent, cx| {
                            if matches!(event, EditorEvent::BufferEdited) {
                                let caption = editor.read(cx).text(cx);
                                if this
                                    .tab
                                    .shots
                                    .iter()
                                    .any(|shot| shot.path == path && shot.caption == caption)
                                {
                                    return;
                                }
                                let path = path.clone();
                                this.save(
                                    move |panel, case_id, cx| {
                                        panel.set_case_caption(case_id, path, caption, cx)
                                    },
                                    cx,
                                );
                            }
                        },
                    ));
                    self.captions.insert(shot.file.clone(), editor.clone());
                    editor
                }
            };
            let focused = editor.focus_handle(cx).is_focused(window);
            let caption = shot.caption.clone();
            editor.update(cx, |editor, cx| {
                editor.set_read_only(tab.read_only);
                if editor.text(cx) != caption && (reload || !focused) {
                    editor.set_text(caption, window, cx);
                }
            });
        }
    }

    /// Writes into the store through the panel. Deferred, because the panel
    /// gives the new state back to this view, and an update of this view
    /// from inside its own update panics.
    fn save(
        &mut self,
        write: impl FnOnce(&mut ReviewPanel, &str, &mut Context<ReviewPanel>) + 'static,
        cx: &mut Context<Self>,
    ) {
        let panel = self.panel.clone();
        let case_id = self.tab.id.clone();
        cx.defer(move |cx| {
            panel
                .update(cx, |panel, cx| write(panel, &case_id, cx))
                .log_err();
        });
    }

    fn delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let panel = self.panel.clone();
        let key = self.tab.key.clone();
        // The panel closes this tab.
        window.defer(cx, move |window, cx| {
            panel
                .update(cx, |panel, cx| panel.delete_your_item(&key, window, cx))
                .log_err();
        });
    }

    fn reset(&mut self, cx: &mut Context<Self>) {
        self.reload = true;
        self.save(|panel, case_id, cx| panel.reset_case_text(case_id, cx), cx);
    }

    fn tick_draft(&mut self, cx: &mut Context<Self>) {
        let ticked = !self.tab.ticked;
        self.save(move |panel, case_id, cx| panel.tick_case(case_id, ticked, cx), cx);
    }

    fn open_file(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let panel = self.panel.clone();
        window.defer(cx, move |window, cx| {
            panel
                .update(cx, |panel, cx| panel.open_evidence_file(path, window, cx))
                .log_err();
        });
    }

    fn tick_shot(&mut self, shot: CaseShot, cx: &mut Context<Self>) {
        let ticked = !shot.ticked;
        self.save(
            move |panel, case_id, cx| panel.tick_case_shot(case_id, &shot, ticked, cx),
            cx,
        );
    }

    fn add_images(&mut self, files: Vec<(Vec<u8>, String)>, cx: &mut Context<Self>) {
        self.save(
            move |panel, case_id, cx| panel.add_case_shots(case_id, files, cx),
            cx,
        );
    }

    fn add_image_files(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        let mut files = Vec::new();
        for path in paths.into_iter().filter(|path| is_image(path)) {
            let extension = path
                .extension()
                .and_then(|ext| ext.to_str())
                .unwrap_or("png")
                .to_ascii_lowercase();
            match std::fs::read(&path) {
                Ok(bytes) => files.push((bytes, extension)),
                Err(error) => self.error = Some(format!("Cannot read {}: {error}", path.display())),
            }
        }
        cx.notify();
        self.add_images(files, cx);
    }

    /// `screencapture -i`: you select the area or the window yourself.
    fn take_screenshot(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let target =
            std::env::temp_dir().join(format!("zed8-case-screenshot-{}.png", std::process::id()));
        std::fs::remove_file(&target).ok();
        cx.spawn_in(window, async move |this, cx| {
            let status = util::command::new_command("screencapture")
                .arg("-i")
                .arg(&target)
                .status()
                .await;
            this.update(cx, |this, cx| match status {
                Ok(_) if target.exists() => {
                    this.add_image_files(vec![target.clone()], cx);
                    std::fs::remove_file(&target).log_err();
                }
                // Esc in screencapture: no file, and nothing to add.
                Ok(_) => {}
                Err(error) => {
                    this.error = Some(format!("Cannot run screencapture: {error}"));
                    cx.notify();
                }
            })
            .log_err();
        })
        .detach();
    }

    fn paste_image(&mut self, cx: &mut Context<Self>) {
        let images: Vec<(Vec<u8>, String)> = cx
            .read_from_clipboard()
            .map(|item| {
                item.entries()
                    .iter()
                    .filter_map(|entry| match entry {
                        ClipboardEntry::Image(image) => {
                            Some((image.bytes.clone(), image.format.extension().to_string()))
                        }
                        _ => None,
                    })
                    .collect()
            })
            .unwrap_or_default();
        if images.is_empty() {
            self.error = Some("The clipboard has no image.".to_string());
            cx.notify();
            return;
        }
        self.error = None;
        self.add_images(images, cx);
    }

    fn render_tag(text: impl Into<SharedString>, color: Color, cx: &App) -> impl IntoElement {
        div()
            .flex_none()
            .px_1()
            .rounded_sm()
            .border_1()
            .border_color(color.color(cx).opacity(0.33))
            .child(Label::new(text).size(LabelSize::Small).color(color))
    }

    fn render_heading(text: String, yours: bool, cx: &App) -> impl IntoElement {
        h_flex()
            .gap_1()
            .child(Label::new(text).size(LabelSize::Small).color(Color::Muted))
            .when(yours, |heading| heading.child(Self::render_tag("Edited", Color::Info, cx)))
    }

    /// An editor in a field box. Your text gets the blue mark: an accent
    /// border and a bar on the left.
    fn render_field(&self, field: CaseField, cx: &App) -> impl IntoElement {
        let colors = cx.theme().colors();
        let yours = self
            .tab
            .fields
            .iter()
            .any(|text| text.field == field && text.yours);
        let editor = self.field_editor(field);
        let label = field.label();
        div()
            .relative()
            .flex_none()
            .w_full()
            .rounded_sm()
            .border_1()
            .border_color(if yours {
                colors.border_selected
            } else {
                colors.element_background
            })
            .bg(colors.editor_background)
            .overflow_hidden()
            .when(yours, |field_box| {
                field_box.child(
                    div()
                        .debug_selector(move || format!("case-your-text-{label}"))
                        .absolute()
                        .left_0()
                        .top_0()
                        .bottom_0()
                        .w(px(2.))
                        .bg(cx.theme().status().info),
                )
            })
            .child(div().w_full().px_2().py_1p5().children(editor))
    }

    fn render_labeled(&self, field: CaseField, cx: &App) -> impl IntoElement {
        let yours = self
            .tab
            .fields
            .iter()
            .any(|text| text.field == field && text.yours);
        v_flex()
            .w_full()
            .gap_1()
            .child(Self::render_heading(field.label().to_string(), yours, cx))
            .child(self.render_field(field, cx))
    }

    fn render_shots(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.theme().colors().clone();
        let shots = self.tab.shots.iter().enumerate().map(|(ix, shot)| {
            let tick = {
                let shot = shot.clone();
                div()
                    .debug_selector(move || format!("case-shot-tick-{ix}"))
                    .child(
                        Checkbox::new(
                            ("case-shot-tick", ix),
                            if shot.ticked {
                                ToggleState::Selected
                            } else {
                                ToggleState::Unselected
                            },
                        )
                        .disabled(self.tab.read_only)
                        .tooltip(Tooltip::text(if shot.ticked {
                            "Goes in the post"
                        } else {
                            "Stays out of the post"
                        }))
                        .on_click(
                            cx.listener(move |this, _, _, cx| this.tick_shot(shot.clone(), cx)),
                        ),
                    )
            };
            let caption = self.captions.get(&shot.file).cloned();
            v_flex()
                .w_full()
                .flex_none()
                .gap_1()
                .child(
                    div()
                        .id(("case-shot", ix))
                        .debug_selector(move || format!("case-shot-{ix}"))
                        .relative()
                        .w_full()
                        .h(px(SHOT_HEIGHT))
                        .rounded_sm()
                        .overflow_hidden()
                        .border_1()
                        .border_color(if shot.ticked {
                            colors.border_selected
                        } else {
                            colors.element_background
                        })
                        .child(
                            div()
                                .size_full()
                                .when(!shot.ticked, |frame| frame.opacity(0.5))
                                .child(
                                    img(shot.path.clone())
                                        .size_full()
                                        .object_fit(ObjectFit::Cover),
                                ),
                        )
                        .child(div().absolute().top_1().right_1().child(tick)),
                )
                .children(caption.map(|caption| {
                    div()
                        .w_full()
                        .px_1p5()
                        .py_0p5()
                        .rounded_sm()
                        .border_1()
                        .border_color(if shot.caption_yours {
                            colors.border_selected
                        } else {
                            colors.element_background
                        })
                        .bg(colors.editor_background)
                        .child(caption)
                }))
        });
        let add = v_flex()
            .id("case-add-shot")
            .w_full()
            .h(px(72.))
            .flex_none()
            .items_center()
            .justify_center()
            .gap_1()
            .rounded_sm()
            .border_1()
            .border_dashed()
            .border_color(colors.border)
            .cursor_pointer()
            .hover(|style| style.bg(colors.ghost_element_hover))
            .tooltip(Tooltip::text("Select an area or a window. Esc cancels."))
            .on_click(cx.listener(|this, _, window, cx| this.take_screenshot(window, cx)))
            .child(
                Icon::new(IconName::Plus)
                    .size(IconSize::Small)
                    .color(Color::Muted),
            )
            .child(
                Label::new("Take a screenshot, paste, or drop a file")
                    .size(LabelSize::Small)
                    .color(Color::Muted),
            );
        v_flex()
            .gap_1()
            .child(Self::render_side_heading(if self.tab.shots.is_empty() {
                "Screenshots".to_string()
            } else {
                self.tab.shots_meta.clone()
            }))
            .child(
                v_flex()
                    .gap(DynamicSpacing::Base08.rems(cx))
                    .children(shots)
                    .when(!self.tab.read_only, |column| column.child(add)),
            )
    }

    fn render_side_heading(text: impl Into<SharedString>) -> impl IntoElement {
        Label::new(text).size(LabelSize::Small).color(Color::Muted)
    }

    /// The proof beside the words: screenshots, evidence files, failing
    /// lines, Precondition and Covers.
    fn render_proof(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.theme().colors().clone();
        let evidence: Vec<_> = self.tab.evidence.iter().map(|file| {
            let path = file.absolute.clone();
            let selector = format!("case-evidence-{}", file.name);
            h_flex()
                .id(SharedString::from(selector.clone()))
                .debug_selector(move || selector)
                .w_full()
                .gap_1()
                .py_0p5()
                .cursor_pointer()
                .tooltip(Tooltip::text(format!("Open {} in a tab", file.name)))
                .on_click(cx.listener(move |this, _, window, cx| this.open_file(path.clone(), window, cx)))
                .child(Icon::new(IconName::File).size(IconSize::XSmall).color(Color::Muted))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(Label::new(file.name.clone()).size(LabelSize::Small).buffer_font(cx).truncate()),
                )
                .child(Label::new(file.note.clone()).size(LabelSize::XSmall).color(Color::Muted))
                .child(Icon::new(IconName::ArrowUpRight).size(IconSize::XSmall).color(Color::Muted))
        }).collect();
        let small = |heading: &'static str, text: String| {
            v_flex()
                .gap_0p5()
                .child(Self::render_side_heading(heading))
                .child(Label::new(text).size(LabelSize::Small))
        };
        v_flex()
            .debug_selector(|| "case-proof".into())
            .w(px(PROOF_WIDTH))
            .flex_none()
            .gap(DynamicSpacing::Base12.rems(cx))
            .child(self.render_shots(cx))
            .when(!self.tab.evidence.is_empty(), |proof| {
                proof.child(
                    v_flex()
                        .child(Self::render_side_heading("Evidence"))
                        .children(evidence),
                )
            })
            .children(self.tab.failing_lines.clone().map(|failing| {
                v_flex()
                    .gap_1()
                    .child(Self::render_side_heading("Failing lines"))
                    .child(
                        v_flex()
                            .debug_selector(|| "case-failing-lines".into())
                            .px_1p5()
                            .py_1()
                            .rounded_sm()
                            .bg(colors.editor_subheader_background)
                            .children(failing.lines.into_iter().map(|line| {
                                let color = if line.starts_with("FAIL") { Color::Error } else { Color::Default };
                                Label::new(line).size(LabelSize::Small).buffer_font(cx).color(color)
                            })),
                    )
                    .child(
                        Label::new(format!("From {}. The full transcript opens in a tab.", failing.file))
                            .size(LabelSize::XSmall)
                            .color(Color::Muted),
                    )
            }))
            .when(!self.tab.precondition.is_empty(), |proof| {
                proof.child(small("Precondition", self.tab.precondition.clone()))
            })
            .when(!self.tab.covers.is_empty(), |proof| proof.child(small("Covers", self.tab.covers.clone())))
    }
}

fn placeholder(field: CaseField) -> &'static str {
    match field {
        CaseField::Title => "What is wrong, in a few words",
        CaseField::Expected => "What should happen",
        CaseField::Observed => "What happens",
        CaseField::Steps => "One step per line",
        CaseField::WhyItFails => "When and why the case fails",
    }
}

fn is_image(path: &std::path::Path) -> bool {
    matches!(
        path.extension()
            .and_then(|ext| ext.to_str())
            .map(|ext| ext.to_ascii_lowercase())
            .as_deref(),
        Some("png" | "jpg" | "jpeg" | "gif" | "webp")
    )
}

impl EventEmitter<ItemEvent> for CaseView {}

impl Focusable for CaseView {
    /// A new case of yours opens with the cursor in its title.
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        match self.field_editor(CaseField::Title) {
            Some(title) if self.tab.waits_for_title => title.focus_handle(cx),
            _ => self.focus_handle.clone(),
        }
    }
}

impl Item for CaseView {
    type Event = ItemEvent;

    fn tab_icon(&self, _window: &Window, _cx: &App) -> Option<Icon> {
        Some(Icon::new(IconName::Pencil))
    }

    fn tab_content_text(&self, _detail: usize, _cx: &App) -> SharedString {
        self.tab.tab_title.clone().into()
    }

    fn tab_tooltip_text(&self, _cx: &App) -> Option<SharedString> {
        let title = self
            .tab
            .fields
            .first()
            .map(|field| field.text.clone())
            .unwrap_or_default();
        Some(format!("{} · {title}", self.tab.id).into())
    }

    fn to_item_events(event: &ItemEvent, f: &mut dyn FnMut(ItemEvent)) {
        f(*event)
    }
}

impl Render for CaseView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(tab) = self.pending.take() {
            self.load(tab, window, cx);
        }
        let colors = cx.theme().colors().clone();
        let spacing = DynamicSpacing::Base12.rems(cx);
        let header = h_flex()
            .flex_none()
            .gap(DynamicSpacing::Base08.rems(cx))
            .px(DynamicSpacing::Base16.rems(cx))
            .pt(spacing)
            .child(Label::new(self.tab.id.clone()).color(Color::Placeholder))
            .children(self.tab.tag.clone().map(|tag| {
                let color = match tag.as_str() {
                    "Fail" => Color::Error,
                    "Blocked" => Color::Warning,
                    "Pass" => Color::Success,
                    _ => Color::Muted,
                };
                Self::render_tag(tag, color, cx)
            }))
            .when(self.tab.own, |header| {
                header.child(Self::render_tag("Your case", Color::Info, cx))
            })
            .when(!self.tab.meta.is_empty(), |header| {
                header.child(Label::new(self.tab.meta.clone()).size(LabelSize::Small).color(Color::Muted))
            })
            .when(self.tab.edited, |header| {
                header.child(Self::render_tag("Edited", Color::Info, cx))
            })
            .child(div().flex_1())
            .when(self.tab.own && !self.tab.read_only, |header| {
                header.child(
                    div().debug_selector(|| "case-delete".into()).child(
                        Button::new("case-delete", "Delete")
                            .style(ButtonStyle::Subtle)
                            .label_size(LabelSize::Small)
                            .color(Color::Muted)
                            .on_click(cx.listener(|this, _, window, cx| this.delete(window, cx))),
                    ),
                )
            })
            .when(!self.tab.own, |header| header.child(
                div().debug_selector(|| "case-reset".into()).child(
                    Button::new("case-reset", "Reset to the test's text")
                        .style(ButtonStyle::Subtle)
                        .label_size(LabelSize::Small)
                        .disabled(!self.tab.edited || self.tab.read_only)
                        .on_click(cx.listener(|this, _, _, cx| this.reset(cx))),
                ),
            ));
        let band = self.tab.waits_for_title.then(|| {
            h_flex()
                .debug_selector(|| "case-waits-for-title".into())
                .flex_none()
                .w_full()
                .h(px(32.))
                .px(DynamicSpacing::Base12.rems(cx))
                .gap_2()
                .border_b_1()
                .border_color(colors.border_variant)
                .child(Indicator::dot().color(Color::Warning))
                .child(Label::new("Not in the draft until it has a title").color(Color::Warning))
        });
        let words = v_flex()
            .flex_1()
            .min_w_0()
            .gap(spacing)
            .child(self.render_labeled(CaseField::WhyItFails, cx))
            .child(self.render_labeled(CaseField::Expected, cx))
            .child(self.render_labeled(CaseField::Observed, cx))
            .child(self.render_labeled(CaseField::Steps, cx))
            .children(
                self.error
                    .clone()
                    .map(|error| Label::new(error).size(LabelSize::Small).color(Color::Error)),
            );
        let body = v_flex()
            .id("case-body")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px(DynamicSpacing::Base16.rems(cx))
            .pt(DynamicSpacing::Base08.rems(cx))
            .pb(DynamicSpacing::Base16.rems(cx))
            .gap(spacing)
            .child(self.render_field(CaseField::Title, cx))
            .child(
                h_flex()
                    .w_full()
                    .items_start()
                    .gap(DynamicSpacing::Base16.rems(cx))
                    .child(words)
                    .child(self.render_proof(cx)),
            );
        let ticked = self.tab.ticked;
        let footer = h_flex()
            .flex_none()
            .h(px(40.))
            .px(DynamicSpacing::Base16.rems(cx))
            .gap_2()
            .border_t_1()
            .border_color(colors.border)
            .bg(colors.editor_active_line_background)
            .child(
                div().debug_selector(|| "case-tab-draft-tick".into()).child(
                    Checkbox::new(
                        "case-tab-draft-tick",
                        if ticked { ToggleState::Selected } else { ToggleState::Unselected },
                    )
                    .disabled(self.tab.read_only || self.tab.waits_for_title)
                    .label(if ticked { "In the review draft" } else { "Not in the draft" })
                    .label_color(Color::Default)
                    .on_click(cx.listener(|this, _, _, cx| this.tick_draft(cx))),
                ),
            )
            .child(div().flex_1())
            .child(
                Label::new(if self.tab.read_only {
                    "This round is sending or pending on GitHub. Finish it in the Review dock first."
                } else if self.tab.own {
                    "Saves as you type."
                } else {
                    "Saves as you type. A new run of the test keeps your text."
                })
                .size(LabelSize::Small)
                .color(Color::Muted),
            );
        v_flex()
            .size_full()
            .bg(colors.editor_background)
            .children(band)
            .child(h_flex()
            .key_context("CaseView")
            .track_focus(&self.focus_handle)
            .w_full().flex_1().min_h_0()
            .justify_center()
            .bg(colors.editor_background)
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    if !this
                        .fields
                        .iter()
                        .any(|(_, editor)| editor.focus_handle(cx).contains_focused(window, cx))
                        && !this
                            .captions
                            .values()
                            .any(|editor| editor.focus_handle(cx).contains_focused(window, cx))
                    {
                        window.focus(&this.focus_handle, cx);
                    }
                }),
            )
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                let keystroke = &event.keystroke;
                if keystroke.key == "v"
                    && keystroke.modifiers.platform
                    && this.focus_handle.is_focused(window)
                {
                    this.paste_image(cx);
                    cx.stop_propagation();
                }
            }))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                this.add_image_files(paths.paths().to_vec(), cx);
            }))
            .child(
                v_flex()
                    .h_full()
                    .w_full()
                    .max_w(px(PAGE_WIDTH))
                    .child(header)
                    .child(body)
                    .child(footer),
            ))
    }
}

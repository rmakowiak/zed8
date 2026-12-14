//! A finding of the agent review in its own editor tab: its title, the diff
//! lines it comments on, your comment as Markdown, and the agent's text
//! folded below. Your text and lines save as you change them, into the
//! review draft that the dock shows.

use crate::{
    guide_diff::{DiffFile, DiffRow, GuideDiff, LineMark, Mark, diff_rows},
    panel::ReviewPanel,
    review_state::FindingEdit,
};
use editor::{Editor, EditorEvent};
use gpui::{
    App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable, FontWeight,
    IntoElement, MouseButton, Render, SharedString, Subscription, WeakEntity, Window, px,
};
use language::LanguageRegistry;
use std::{ops::RangeInclusive, path::PathBuf, sync::Arc};
use ui::{ContextMenu, Indicator, PopoverMenu, Tooltip, prelude::*};
use util::ResultExt as _;
use workspace::{Item, Workspace, item::ItemEvent};

/// Lines of code above and below the lines of a finding.
const CONTEXT_ABOVE: u32 = 5;
const CONTEXT_BELOW: u32 = 1;

/// A drag of the red bar: one end stays, the other follows the mouse.
#[derive(Clone, Copy, Debug, PartialEq)]
struct LineDrag {
    anchor: u32,
    current: u32,
}

impl LineDrag {
    fn lines(self) -> (u32, u32) {
        (self.anchor.min(self.current), self.anchor.max(self.current))
    }

    /// Starts at `line`: the end of the range nearer to it moves.
    fn start(lines: Option<(u32, u32)>, line: u32) -> Self {
        let anchor = match lines {
            None => line,
            Some((first, last)) if line <= first => last,
            Some((first, last)) if line >= last => first,
            Some((first, last)) if line - first < last - line => last,
            Some((first, _)) => first,
        };
        Self {
            anchor,
            current: line,
        }
    }
}

pub struct FindingTab {
    edit: FindingEdit,
    panel: WeakEntity<ReviewPanel>,
    workspace: WeakEntity<Workspace>,
    /// The worktree of the PR, where "Open diff" opens the file.
    root: Option<PathBuf>,
    /// The review folder with the PR diff, for a comment of yours that
    /// moves to another file.
    review_dir: Option<PathBuf>,
    /// The files of the PR that a comment of yours can go on.
    files: Vec<String>,
    file: Option<DiffFile>,
    title: Entity<Editor>,
    body: Entity<Editor>,
    drag: Option<LineDrag>,
    /// Folds that you opened.
    opened: Vec<RangeInclusive<u32>>,
    /// The lines the view centers on after you remove the lines.
    last_lines: Option<(u32, u32)>,
    agent_text_open: bool,
    focus_handle: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

impl FindingTab {
    pub fn new(
        edit: FindingEdit,
        file: Option<DiffFile>,
        panel: WeakEntity<ReviewPanel>,
        workspace: WeakEntity<Workspace>,
        root: Option<PathBuf>,
        review_dir: Option<PathBuf>,
        files: Vec<String>,
        languages: Option<Arc<LanguageRegistry>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let title = cx.new(|cx| {
            let mut editor = Editor::single_line(window, cx);
            editor.set_placeholder_text("Title", window, cx);
            editor.set_text(edit.title.clone(), window, cx);
            editor
        });
        let body = cx.new(|cx| {
            let mut editor = Editor::auto_height(10, 40, window, cx);
            editor.set_placeholder_text("Write in Markdown", window, cx);
            editor.set_text(edit.body.clone(), window, cx);
            editor
        });
        if let Some(languages) = languages {
            let body = body.clone();
            cx.spawn(async move |_, cx| {
                let Ok(markdown) = languages.language_for_name("Markdown").await else {
                    return;
                };
                body.update(cx, |editor, cx| {
                    if let Some(buffer) = editor.buffer().read(cx).as_singleton() {
                        buffer.update(cx, |buffer, cx| buffer.set_language(Some(markdown), cx));
                    }
                });
            })
            .detach();
        }
        let subscriptions = [&title, &body]
            .into_iter()
            .map(|editor| {
                cx.subscribe(editor, |this: &mut Self, _, event: &EditorEvent, cx| {
                    if matches!(event, EditorEvent::BufferEdited) {
                        this.save_text(cx);
                    }
                })
            })
            .collect();
        Self {
            last_lines: edit.lines,
            edit,
            panel,
            workspace,
            root,
            review_dir,
            files,
            file,
            title,
            body,
            drag: None,
            opened: Vec::new(),
            agent_text_open: false,
            focus_handle: cx.focus_handle(),
            _subscriptions: subscriptions,
        }
    }

    pub fn key(&self) -> &str {
        &self.edit.key
    }

    #[cfg(test)]
    pub(crate) fn comment_editor(&self) -> Entity<Editor> {
        self.body.clone()
    }

    #[cfg(test)]
    pub(crate) fn title_editor(&self) -> Entity<Editor> {
        self.title.clone()
    }

    #[cfg(test)]
    pub(crate) fn edit(&self) -> &FindingEdit {
        &self.edit
    }

    /// The finding as the draft holds it now. Puts the store's text into the
    /// editors when it is not your text, such as after a reset or a new run.
    pub fn set_edit(&mut self, edit: FindingEdit, cx: &mut Context<Self>) {
        if edit == self.edit {
            return;
        }
        if edit.tab_title() != self.edit.tab_title() {
            cx.emit(ItemEvent::UpdateTab);
        }
        // Only this tab writes a comment of yours: its editors are newer
        // than the store, which trims the title.
        if !edit.edited && !edit.own {
            for (editor, text) in [(&self.title, &edit.title), (&self.body, &edit.body)] {
                if editor.read(cx).text(cx) == *text {
                    continue;
                }
                if let Some(buffer) = editor.read(cx).buffer().read(cx).as_singleton() {
                    buffer.update(cx, |buffer, cx| buffer.set_text(text.as_str(), cx));
                }
            }
        }
        if edit.lines.is_some() {
            self.last_lines = edit.lines;
        }
        self.edit = edit;
        cx.notify();
    }

    fn save_text(&mut self, cx: &mut Context<Self>) {
        let title = self.title.read(cx).text(cx).trim().to_string();
        let title = (!title.is_empty() && title != self.edit.agent_title()).then_some(title);
        let body = self.body.read(cx).text(cx);
        // The text that the draft gave this tab comes back as an edit of the
        // editors: it is no change.
        if body == self.edit.body
            && title.as_deref().unwrap_or(self.edit.agent_title().as_str()) == self.edit.title
        {
            return;
        }
        let key = self.edit.key.clone();
        let panel = self.panel.clone();
        // The panel pushes the new draft back into this tab: from inside an
        // update of this tab that would panic.
        cx.defer(move |cx| {
            panel
                .update(cx, |panel, cx| {
                    panel.set_finding_text(&key, title, body, cx)
                })
                .log_err();
        });
    }

    fn save_lines(&mut self, lines: Option<(u32, u32)>, cx: &mut Context<Self>) {
        if lines.is_some() {
            self.last_lines = lines;
        }
        self.edit.lines = lines;
        let key = self.edit.key.clone();
        let panel = self.panel.clone();
        cx.defer(move |cx| {
            panel
                .update(cx, |panel, cx| panel.set_finding_lines(&key, lines, cx))
                .log_err();
        });
        cx.notify();
    }

    /// Puts a comment of yours on another file of the PR, with no lines yet.
    fn set_file(&mut self, path: String, cx: &mut Context<Self>) {
        if self.edit.path.as_deref() == Some(path.as_str()) {
            return;
        }
        self.file = self
            .review_dir
            .as_deref()
            .and_then(|dir| crate::guide_diff::load_diff_file(dir, self.root.as_deref(), &path));
        self.opened.clear();
        self.last_lines = None;
        self.edit.path = Some(path.clone());
        self.edit.lines = None;
        let key = self.edit.key.clone();
        let panel = self.panel.clone();
        cx.defer(move |cx| {
            panel
                .update(cx, |panel, cx| panel.set_comment_path(&key, Some(path), cx))
                .log_err();
        });
        cx.notify();
    }

    fn delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let key = self.edit.key.clone();
        let panel = self.panel.clone();
        // The panel closes this tab.
        window.defer(cx, move |window, cx| {
            panel
                .update(cx, |panel, cx| panel.delete_your_item(&key, window, cx))
                .log_err();
        });
    }

    fn reset_text(&mut self, cx: &mut Context<Self>) {
        let key = self.edit.key.clone();
        let panel = self.panel.clone();
        cx.defer(move |cx| {
            panel
                .update(cx, |panel, cx| panel.undo_item_edit(&key, cx))
                .log_err();
        });
    }

    fn start_drag(&mut self, line: u32, cx: &mut Context<Self>) {
        self.drag = Some(LineDrag::start(self.edit.lines, line));
        cx.notify();
    }

    fn drag_to(&mut self, line: u32, cx: &mut Context<Self>) {
        if let Some(drag) = self.drag.as_mut()
            && drag.current != line
        {
            drag.current = line;
            cx.notify();
        }
    }

    fn end_drag(&mut self, cx: &mut Context<Self>) {
        if let Some(drag) = self.drag.take() {
            let lines = Some(drag.lines());
            if lines != self.edit.lines {
                self.save_lines(lines, cx);
            }
            cx.notify();
        }
    }

    fn open_fold(&mut self, start: u32, end: u32, cx: &mut Context<Self>) {
        self.opened.push(start..=end);
        cx.notify();
    }

    /// The lines the red bar is on now: while you drag, the drag's lines.
    fn shown_lines(&self) -> Option<(u32, u32)> {
        self.drag.map(LineDrag::lines).or(self.edit.lines)
    }

    fn rows(&self) -> Vec<DiffRow> {
        let Some(file) = self.file.as_ref() else {
            return Vec::new();
        };
        let lines = self.shown_lines();
        let mut shown = self.opened.clone();
        match lines.or(self.last_lines) {
            Some((first, last)) => {
                shown.push(first.saturating_sub(CONTEXT_ABOVE)..=last + CONTEXT_BELOW)
            }
            None => shown.push(1..=12),
        }
        let marks: Vec<Mark> = lines
            .map(|(first, last)| Mark {
                lines: first..=last,
                kind: LineMark::Finding,
                tag: Some(if self.edit.own { "Your comment" } else { "This finding" }.into()),
            })
            .into_iter()
            .collect();
        diff_rows(file, &shown, &marks)
    }

    fn open_file(&self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(path), Some(root)) = (self.edit.path.clone(), self.root.clone()) else {
            return;
        };
        let line = self
            .edit
            .lines
            .or(self.last_lines)
            .map_or(0, |(first, _)| first.saturating_sub(1));
        self.workspace
            .update(cx, |workspace, cx| {
                let open = workspace.open_abs_path(
                    root.join(&path),
                    workspace::OpenOptions::default(),
                    window,
                    cx,
                );
                cx.spawn_in(window, async move |_, cx| {
                    let item = open.await?;
                    if let Some(editor) = item.downcast::<Editor>() {
                        editor.update_in(cx, |editor, window, cx| {
                            editor.go_to_singleton_buffer_point(
                                language::Point::new(line, 0),
                                window,
                                cx,
                            )
                        })?;
                    }
                    anyhow::Ok(())
                })
                .detach_and_log_err(cx);
            })
            .log_err();
    }

    fn render_chip(text: impl Into<SharedString>, color: Color, cx: &App) -> impl IntoElement {
        div()
            .flex_none()
            .px_1()
            .rounded_sm()
            .border_1()
            .border_color(match color {
                Color::Muted => cx.theme().colors().border,
                color => color.color(cx).opacity(0.33),
            })
            .child(Label::new(text.into()).size(LabelSize::Small).color(color))
    }

    fn render_heading(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let severity_color = match self.edit.severity.as_deref() {
            Some("Critical" | "High") => Color::Error,
            Some("Medium") => Color::Warning,
            _ => Color::Muted,
        };
        if self.edit.own {
            return h_flex()
                .flex_none()
                .gap_1p5()
                .px_3p5()
                .pt_2p5()
                .child(Self::render_chip("Your comment", Color::Info, cx))
                .child(
                    div()
                        .debug_selector(|| "finding-placement".into())
                        .child(Self::render_chip(self.edit.placement(), Color::Muted, cx)),
                )
                .child(div().flex_1())
                .child(
                    div().debug_selector(|| "comment-delete".into()).child(
                        Button::new("comment-delete", "Delete")
                            .label_size(LabelSize::Small)
                            .color(Color::Muted)
                            .on_click(cx.listener(|this, _, window, cx| this.delete(window, cx))),
                    ),
                );
        }
        h_flex()
            .flex_none()
            .gap_1p5()
            .px_3p5()
            .pt_2p5()
            .child(Label::new(format!("Finding {}", self.edit.number)).color(Color::Muted))
            .children(
                self.edit
                    .severity
                    .clone()
                    .map(|severity| Self::render_chip(severity, severity_color, cx)),
            )
            .child(
                div()
                    .debug_selector(|| "finding-placement".into())
                    .child(Self::render_chip(self.edit.placement(), Color::Muted, cx)),
            )
            .when(self.edit.edited, |row| {
                row.child(Self::render_chip("Edited", Color::Info, cx))
            })
            .child(div().flex_1())
            .when(self.edit.edited, |row| {
                row.child(
                    div().debug_selector(|| "finding-reset".into()).child(
                        Button::new("finding-reset", "Reset to the agent's text")
                            .label_size(LabelSize::Small)
                            .color(Color::Muted)
                            .on_click(cx.listener(|this, _, _, cx| this.reset_text(cx))),
                    ),
                )
            })
    }

    fn render_field_label(text: &'static str, note: Option<&'static str>) -> impl IntoElement {
        h_flex()
            .gap_1()
            .child(
                Label::new(text.to_uppercase())
                    .size(LabelSize::Small)
                    .color(Color::Muted),
            )
            .children(note.map(|note| Label::new(note).size(LabelSize::Small).color(Color::Info)))
    }

    /// The PR files that a comment of yours can go on.
    fn render_file_menu(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tab = cx.entity().downgrade();
        let files = self.files.clone();
        let current = self.edit.path.clone();
        PopoverMenu::new("comment-file-menu")
            .menu(move |window, cx| {
                let (tab, files, current) = (tab.clone(), files.clone(), current.clone());
                Some(ContextMenu::build(window, cx, move |mut menu, _, _| {
                    if files.is_empty() {
                        return menu.header("The review folder has no diff of the PR");
                    }
                    for file in files {
                        let tab = tab.clone();
                        let checked = current.as_deref() == Some(file.as_str());
                        menu = menu.toggleable_entry(
                            file.clone(),
                            checked,
                            IconPosition::Start,
                            None,
                            move |_, cx| {
                                let file = file.clone();
                                tab.update(cx, |tab, cx| tab.set_file(file, cx)).log_err();
                            },
                        );
                    }
                    menu
                }))
            })
            .anchor(gpui::Anchor::TopRight)
            .trigger(
                Button::new(
                    "comment-file",
                    if self.edit.path.is_some() { "Other file" } else { "Pick a file" },
                )
                .label_size(LabelSize::Small)
                .color(Color::Muted)
                .end_icon(Icon::new(IconName::ChevronDown).size(IconSize::XSmall).color(Color::Muted)),
            )
    }

    /// A comment of yours with no file: a dashed box says where it goes.
    fn render_no_lines(&self, cx: &mut Context<Self>) -> AnyElement {
        let colors = cx.theme().colors().clone();
        v_flex()
            .gap_1()
            .child(
                h_flex()
                    .gap_1p5()
                    .child(div().flex_1().child(Self::render_field_label("Lines", None)))
                    .child(self.render_file_menu(cx)),
            )
            .child(
                div()
                    .debug_selector(|| "comment-no-lines".into())
                    .w_full()
                    .px_2()
                    .py_1p5()
                    .rounded_sm()
                    .border_1()
                    .border_dashed()
                    .border_color(colors.border)
                    .bg(colors.editor_background)
                    .flex()
                    .justify_center()
                    .child(
                        Label::new(
                            "No lines: it goes in the review body. Pick a file and drag on its line numbers to comment inline.",
                        )
                        .size(LabelSize::Small)
                        .color(Color::Muted),
                    ),
            )
            .into_any_element()
    }

    fn render_lines(&self, cx: &mut Context<Self>) -> AnyElement {
        if self.edit.own && self.edit.path.is_none() {
            return self.render_no_lines(cx);
        }
        let own = self.edit.own;
        let file = self.file.as_ref();
        let tab = cx.entity().downgrade();
        let diff = GuideDiff::new("finding-diff", self.rows())
            .on_gutter_down({
                let tab = tab.clone();
                move |line, _, cx| {
                    tab.update(cx, |tab, cx| tab.start_drag(line, cx)).log_err();
                }
            })
            .on_line_drag({
                let tab = tab.clone();
                move |line, _, cx| {
                    tab.update(cx, |tab, cx| tab.drag_to(line, cx)).log_err();
                }
            })
            .on_fold_click(move |start, end, _, cx| {
                tab.update(cx, |tab, cx| tab.open_fold(start, end, cx))
                    .log_err();
            });
        let hint = if self.edit.lines.is_some() {
            "Drag the red bar to change the lines. With no lines, the comment goes in the review body."
        } else {
            "The comment goes in the review body. Drag on the line numbers to put it on lines."
        };
        v_flex()
            .gap_1()
            .child(
                h_flex()
                    .gap_1p5()
                    .child(div().flex_1().child(Self::render_field_label(
                        if own { "Lines" } else { "The diff lines it comments on" },
                        None,
                    )))
                    .children(self.edit.path.as_deref().map(|path| {
                        let name = std::path::Path::new(path).file_name().map_or_else(
                            || path.to_string(),
                            |name| name.to_string_lossy().into_owned(),
                        );
                        Label::new(name).buffer_font(cx).size(LabelSize::Small)
                    }))
                    .children(file.map(|file| {
                        Label::new(file.kind())
                            .size(LabelSize::Small)
                            .color(Color::Muted)
                    }))
                    .children(file.filter(|file| !file.added.is_empty()).map(|file| {
                        Label::new(format!("+{}", file.added.len()))
                            .buffer_font(cx)
                            .size(LabelSize::Small)
                            .color(Color::Created)
                    }))
                    .when(self.edit.lines.is_some(), |row| {
                        row.child(
                            div()
                                .debug_selector(|| "finding-remove-lines".into())
                                .child(
                                    Button::new("finding-remove-lines", "Remove the lines")
                                        .label_size(LabelSize::Small)
                                        .color(Color::Muted)
                                        .tooltip(Tooltip::text(
                                            "Post the comment in the review body",
                                        ))
                                        .on_click(
                                            cx.listener(|this, _, _, cx| this.save_lines(None, cx)),
                                        ),
                                ),
                        )
                    })
                    .when(own, |row| row.child(self.render_file_menu(cx)))
                    .when(self.edit.path.is_some(), |row| {
                        row.child(
                            Button::new("finding-open-diff", "Open diff")
                                .label_size(LabelSize::Small)
                                .color(Color::Muted)
                                .on_click(
                                    cx.listener(|this, _, window, cx| this.open_file(window, cx)),
                                ),
                        )
                    }),
            )
            .child(match file {
                Some(_) => diff.into_any_element(),
                None => Label::new(match self.edit.path {
                    Some(_) => "The diff of this file is not in the review folder.",
                    None => "This finding is about the whole PR: it goes in the review body.",
                })
                .size(LabelSize::Small)
                .color(Color::Muted)
                .into_any_element(),
            })
            .child(Label::new(hint).size(LabelSize::Small).color(Color::Muted))
            .into_any_element()
    }

    fn render_field(&self, editor: Entity<Editor>, edited: bool, cx: &App) -> Div {
        let colors = cx.theme().colors();
        div()
            .w_full()
            .px_2()
            .py_1p5()
            .rounded_sm()
            .border_1()
            .border_color(if edited {
                colors.border_focused
            } else {
                colors.border
            })
            .bg(colors.editor_background)
            .when(edited, |field| {
                field.border_l_2().border_color(cx.theme().status().info)
            })
            .child(editor)
    }

    fn render_agent_text(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let open = self.agent_text_open;
        v_flex()
            .gap_1()
            .child(
                h_flex()
                    .id("finding-agent-text")
                    .gap_1()
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.agent_text_open = !this.agent_text_open;
                        cx.notify();
                    }))
                    .child(
                        Icon::new(if open {
                            IconName::ChevronDown
                        } else {
                            IconName::ChevronRight
                        })
                        .size(IconSize::XSmall)
                        .color(Color::Muted),
                    )
                    .child(
                        Label::new("THE AGENT'S TEXT")
                            .size(LabelSize::Small)
                            .color(Color::Muted),
                    )
                    .child(
                        Label::new(format!("· {}", self.edit.words_line()))
                            .size(LabelSize::Small)
                            .color(Color::Muted),
                    ),
            )
            .child(
                div()
                    .pl_4()
                    .when(!open, |text| text.max_h(px(34.)).overflow_hidden())
                    .child(
                        Label::new(self.edit.agent_text.clone())
                            .size(LabelSize::Small)
                            .color(Color::Muted),
                    ),
            )
    }
}

impl EventEmitter<ItemEvent> for FindingTab {}

impl Focusable for FindingTab {
    /// A new comment of yours opens with the cursor in its title.
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        if self.edit.waits_for_title() {
            self.title.focus_handle(cx)
        } else {
            self.focus_handle.clone()
        }
    }
}

impl Item for FindingTab {
    type Event = ItemEvent;

    fn tab_icon(&self, _window: &Window, _cx: &App) -> Option<Icon> {
        Some(Icon::new(IconName::Pencil))
    }

    fn tab_content_text(&self, _detail: usize, _cx: &App) -> SharedString {
        let title = &self.edit.tab_title();
        if title.chars().count() > 36 {
            format!("{}…", title.chars().take(35).collect::<String>()).into()
        } else {
            title.clone().into()
        }
    }

    fn tab_tooltip_text(&self, _cx: &App) -> Option<SharedString> {
        Some(if self.edit.own {
            format!("Your comment · {}", self.edit.tab_title()).into()
        } else {
            format!("Finding {} · {}", self.edit.number, self.edit.title).into()
        })
    }

    fn to_item_events(event: &ItemEvent, f: &mut dyn FnMut(ItemEvent)) {
        f(*event)
    }
}

impl Render for FindingTab {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.theme().colors().clone();
        let edited = self.edit.edited;
        v_flex()
            .key_context("FindingTab")
            .track_focus(&self.focus_handle)
            .size_full()
            .bg(colors.editor_background)
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, cx| this.end_drag(cx)))
            .on_mouse_up_out(MouseButton::Left, cx.listener(|this, _, _, cx| this.end_drag(cx)))
            .when(self.edit.waits_for_title(), |tab| {
                tab.child(
                    h_flex()
                        .debug_selector(|| "comment-waits-for-title".into())
                        .flex_none()
                        .h(px(32.))
                        .px_2p5()
                        .gap_2()
                        .border_b_1()
                        .border_color(colors.border_variant)
                        .child(Indicator::dot().color(Color::Warning))
                        .child(
                            Label::new("Not in the draft until it has a title")
                                .color(Color::Warning),
                        ),
                )
            })
            .child(
                h_flex().flex_1().min_h_0().justify_center().child(
                    v_flex()
                        .w(px(760.))
                        .max_w_full()
                        .h_full()
                        .child(self.render_heading(cx))
                        .child(
                            v_flex()
                                .id("finding-tab-scroll")
                                .flex_1()
                                .min_h_0()
                                .overflow_y_scroll()
                                .px_3p5()
                                .pt_1p5()
                                .pb_3p5()
                                .gap_2p5()
                                .child(
                                    self.render_field(self.title.clone(), false, cx)
                                        .text_size(rems(1.))
                                        .font_weight(FontWeight::SEMIBOLD),
                                )
                                .child(self.render_lines(cx))
                                .child(
                                    v_flex()
                                        .gap_1()
                                        .child(Self::render_field_label("Comment", edited.then_some("· your text")))
                                        .child(self.render_field(self.body.clone(), edited, cx)),
                                )
                                .when(!self.edit.own, |column| {
                                    column.child(self.render_agent_text(cx))
                                }),
                        ),
                ),
            )
            .child(
                h_flex()
                    .flex_none()
                    .h(px(40.))
                    .px_3p5()
                    .border_t_1()
                    .border_color(colors.border_variant)
                    .bg(colors.status_bar_background)
                    .child(
                        Label::new(if self.edit.own {
                            "Your text saves as you type, and the dock shows it at once."
                        } else {
                            "Your text saves as you type, and the dock shows it at once. A new run of the agent review keeps it."
                        })
                        .size(LabelSize::Small)
                        .color(Color::Muted),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::LineDrag;

    #[test]
    fn a_drag_moves_the_end_of_the_lines_nearer_to_the_mouse() {
        assert_eq!(LineDrag::start(Some((161, 164)), 164).anchor, 161);
        assert_eq!(LineDrag::start(Some((161, 164)), 161).anchor, 164);
        assert_eq!(LineDrag::start(Some((161, 164)), 170).anchor, 161);
        assert_eq!(LineDrag::start(Some((161, 164)), 150).anchor, 164);
        assert_eq!(LineDrag::start(None, 20).lines(), (20, 20));
        let drag = LineDrag {
            anchor: 161,
            current: 158,
        };
        assert_eq!(drag.lines(), (158, 161));
    }
}

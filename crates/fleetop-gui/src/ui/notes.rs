use super::{dot, dp, palette, row};
use crate::{app::Fleetop, settings::Draft};
use fleetop_core::settings::Note;
use gpui_kit::{
    component::{
        Icon, Sizable, ThemeStyled,
        button::{Button, ButtonCustomVariant, ButtonVariants},
        hover_card::HoverCard,
        input::{InputEvent, Textarea, TextareaState},
        popover::Popover,
    },
    prelude::*,
    *,
};
use std::time::{Duration, Instant};
use time::{OffsetDateTime, UtcOffset};

pub(super) struct Editor {
    pub(super) alias: String,
    input: Entity<TextareaState>,
    original: Option<Note>,
}

impl Editor {
    pub(super) fn draft(&self, cx: &App) -> Draft {
        Draft {
            alias: self.alias.clone(),
            text: self.input.read(cx).value().to_string(),
            original: self.original.clone(),
        }
    }
}

impl Fleetop {
    pub(super) fn edit_note(&mut self, alias: &str, window: &mut Window, cx: &mut Context<Self>) {
        if !self.finish_note(cx) {
            return;
        }
        let original = self.layout.note(alias).cloned();
        let input = cx.new(|cx| {
            let mut state = TextareaState::new(window, cx)
                .auto_grow(3, 9)
                .submit_on_enter(true)
                .placeholder("What's running here?");
            if let Some(note) = &original {
                let text = note.text.clone();
                let end = text.len();
                state = state.default_value(text);
                state.set_selected_range(end..end, cx);
            }
            state
        });
        cx.subscribe(&input, |app, _, event: &InputEvent, cx| {
            if matches!(
                event,
                InputEvent::PressEnter {
                    shift: false,
                    secondary: false
                }
            ) {
                app.finish_note(cx);
            }
        })
        .detach();
        self.overlays.edit(Editor {
            alias: alias.into(),
            input,
            original,
        });
        cx.notify();
    }

    pub(crate) fn finish_note(&mut self, cx: &mut Context<Self>) -> bool {
        if let Some(editor) = self.overlays.take_editor() {
            self.save_draft(editor, cx);
            cx.notify();
        }
        self.layout.pending_note.is_none()
    }

    pub(super) fn save_draft(&mut self, editor: Editor, cx: &mut Context<Self>) {
        self.save_note(editor.draft(cx), cx);
    }

    pub(super) fn clear_note(&mut self, alias: &str, cx: &mut Context<Self>) {
        if self.layout.pending_note.is_some() {
            return;
        }
        let original = match self.overlays.take_editor() {
            Some(editor) if editor.alias == alias => editor.original,
            Some(editor) => {
                self.save_draft(editor, cx);
                return;
            }
            None => self.layout.note(alias).cloned(),
        };
        self.save_note(
            Draft {
                alias: alias.into(),
                text: String::new(),
                original,
            },
            cx,
        );
    }

    fn save_note(&mut self, draft: Draft, cx: &mut Context<Self>) {
        let alias = draft.alias.clone();
        let changed = self.layout.note_changed(&alias, &draft.text);
        self.layout
            .commit_note(draft, OffsetDateTime::now_utc().unix_timestamp());
        if changed && self.layout.pending_note.is_none() {
            self.motion.note_saved = Some((alias, Instant::now()));
        }
        cx.notify();
    }

    pub(super) fn pending_note(&self, cx: &Context<Self>) -> Option<Div> {
        let draft = self.layout.pending_note.as_ref()?;
        let latest = self.layout.note(&draft.alias).cloned();
        let conflict = latest != draft.original;
        let p = palette(cx);
        let preview = |id, text: &str| {
            div()
                .id(id)
                .max_h(dp(110.))
                .overflow_y_scroll()
                .p(dp(8.))
                .rounded(dp(6.))
                .bg(rgb(p.bg))
                .child(if text.trim().is_empty() {
                    "(No note)".to_owned()
                } else {
                    text.to_owned()
                })
        };
        let title = if conflict {
            "Note changed elsewhere"
        } else {
            "Unsaved note"
        };
        let panel = div()
            .popover_style(cx)
            .w(dp(360.))
            .p(dp(16.))
            .flex()
            .flex_col()
            .gap(dp(10.))
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(format!("{title} · {}", draft.alias)),
            )
            .child("Your draft")
            .child(preview("draft", &draft.text))
            .child("Latest note")
            .child(preview("latest", latest.as_ref().map_or("", |n| &n.text)))
            .child(
                row()
                    .justify_end()
                    .gap(dp(8.))
                    .child(
                        Button::new("accept-note")
                            .small()
                            .label("Use latest")
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.layout.discard_draft();
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("retry-note")
                            .small()
                            .primary()
                            .label(if conflict { "Keep draft" } else { "Save draft" })
                            .on_click(cx.listener(move |app, _, _, cx| {
                                if let Some(mut draft) = app.layout.pending_note.take() {
                                    draft.original = latest.clone();
                                    app.save_note(draft, cx);
                                    if app.layout.pending_note.is_none() {
                                        app.layout.discard_draft();
                                    }
                                }
                            })),
                    ),
            );
        Some(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .flex()
                .items_center()
                .justify_center()
                .bg(rgb(p.bg).opacity(0.6))
                .child(panel),
        )
    }

    pub(super) fn note_glow(&self) -> Option<(&str, f32)> {
        let (alias, start) = self.motion.note_saved.as_ref()?;
        let t = start.elapsed().as_secs_f32() / 0.55;
        (t < 1.).then_some((alias, t))
    }
}

fn timestamp(updated: i64) -> String {
    let Ok(at) = OffsetDateTime::from_unix_timestamp(updated) else {
        return String::new();
    };
    let age = (OffsetDateTime::now_utc() - at).whole_minutes().max(0);
    let relative = match age {
        0 => "Just now".into(),
        1..60 => format!("{age}m ago"),
        60..1440 => format!("{}h {}m ago", age / 60, age % 60),
        _ => format!("{}d ago", age / 1440),
    };
    let at = at.to_offset(UtcOffset::local_offset_at(at).unwrap_or(UtcOffset::UTC));
    format!(
        "{relative} · {:.3} {}, {:02}:{:02}",
        at.month().to_string(),
        at.day(),
        at.hour(),
        at.minute()
    )
}

#[derive(gpui_kit::IntoElement)]
struct Preview(HoverCard);

impl RenderOnce for Preview {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        // Choose once on entry so moving into a scrollable preview never flips it back.
        let side = window.use_keyed_state("note-side", cx, |_, _| Anchor::TopRight);
        self.0
            .anchor(*side.read(cx))
            .on_open_change(move |open, window, cx| {
                if *open {
                    let y = window.mouse_position().y;
                    let below = window.viewport_size().height - y;
                    let above = below < dp(320.).to_pixels(window.rem_size()) && below < y;
                    side.update(cx, |side, cx| {
                        *side = if above {
                            Anchor::BottomRight
                        } else {
                            Anchor::TopRight
                        };
                        cx.notify();
                    });
                }
            })
    }
}

fn preview(trigger: impl IntoElement + 'static, alias: &str, cx: &Context<Fleetop>) -> Preview {
    let view = cx.weak_entity();
    let alias = alias.to_owned();
    Preview(
        HoverCard::new("note-preview")
            .open_delay(Duration::from_millis(150))
            .appearance(false)
            .p(dp(5.))
            .trigger(trigger)
            .content(move |_, _, cx| {
                let p = palette(cx);
                let mut panel = div()
                    .popover_style(cx)
                    .border_1()
                    .border_color(rgb(p.line))
                    .font_weight(FontWeight::NORMAL)
                    .max_w(dp(320.))
                    .p(dp(12.))
                    .flex()
                    .flex_col()
                    .gap(dp(9.));
                if let Some(view) = view.upgrade()
                    && let Some(note) = view.read(cx).layout.note(&alias)
                {
                    panel = panel
                        .child(
                            div()
                                .id("note-text")
                                .max_h(dp(228.))
                                .overflow_y_scroll()
                                .text_color(rgb(p.text))
                                .text_size(dp(13.))
                                .line_height(dp(19.))
                                .child(note.text.clone()),
                        )
                        .child(
                            row()
                                .gap(dp(6.))
                                .text_size(dp(11.))
                                .text_color(rgb(p.muted))
                                .child(dot(p.note))
                                .child(timestamp(note.updated)),
                        );
                }
                panel.with_animation(
                    "reveal",
                    Animation::new(Duration::from_millis(140)),
                    |panel, t| panel.opacity(t).top(dp(-4. * (1. - t))),
                )
            }),
    )
}

// The bundled outline doesn't expose a separate fill for the paper.
fn icon(color: u32) -> Icon {
    Icon::default().data(br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" stroke="black" stroke-width="2" stroke-linejoin="round" fill-opacity=".22"><path d="M21 9Q21 8 20 7L17 4Q16 3 15 3H5Q3 3 3 5V19Q3 21 5 21H19Q21 21 21 19Z"/><path fill="none" d="M15 3V8Q15 9 16 9H21"/></svg>"#).size(dp(14.)).text_color(rgb(color))
}

pub(super) fn button(
    app: &Fleetop,
    alias: &str,
    in_detail: bool,
    cx: &Context<Fleetop>,
) -> AnyElement {
    let p = palette(cx);
    let tint = rgb(p.note);
    let exists = app.layout.note(alias).is_some();
    let mut button = Button::new("note").map(|b| {
        if in_detail {
            b.small().label("Note")
        } else {
            b.xsmall().ghost()
        }
    });
    button = if exists {
        button.icon(icon(p.note)).custom(
            ButtonCustomVariant::new(cx)
                .color(tint.opacity(0.13).into())
                .foreground(tint.into())
                .hover(tint.opacity(0.22).into())
                .active(tint.opacity(0.3).into()),
        )
    } else {
        button
            .icon(
                Icon::new(assets::IconName::StickyNotePlus)
                    .size(dp(14.))
                    .text_color(rgb(p.muted)),
            )
            .tooltip("Add note")
    };
    if let Some(editor) = app.overlays.editor_at(alias, in_detail) {
        let view = cx.weak_entity();
        let host = alias.to_owned();
        return Popover::new("note-editor")
            .open(true)
            .anchor(Anchor::TopRight)
            .trigger(button)
            .track_focus(&editor.input.focus_handle(cx))
            .on_open_change(move |open, _, cx| {
                if !open {
                    let _ = view.update(cx, |app, cx| app.finish_note(cx));
                }
            })
            .w(dp(340.))
            .font_weight(FontWeight::NORMAL)
            .gap(dp(10.))
            .child(
                row()
                    .gap(dp(7.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(icon(p.note))
                    .child(if exists { "Edit note" } else { "New note" })
                    .child(
                        div()
                            .ml_auto()
                            .font_weight(FontWeight::NORMAL)
                            .truncate()
                            .text_size(dp(12.))
                            .text_color(rgb(p.muted))
                            .child(alias.to_owned()),
                    ),
            )
            .child(
                div()
                    .rounded(dp(7.))
                    .border_1()
                    .border_color(tint.opacity(0.7))
                    .bg(rgb(p.raised))
                    .shadow(vec![BoxShadow {
                        color: tint.opacity(0.15).into(),
                        spread_radius: px(3.),
                        blur_radius: px(0.),
                        offset: point(px(0.), px(0.)),
                        inset: false,
                    }])
                    .child(Textarea::new(&editor.input).appearance(false).small()),
            )
            .child(
                row()
                    .justify_between()
                    .text_color(rgb(p.muted))
                    .text_size(dp(11.))
                    .child("Enter save · Shift+Enter newline · Esc cancel")
                    .when(exists, |row| {
                        row.child(
                            Button::new("clear-note")
                                .label("Clear")
                                .ghost()
                                .xsmall()
                                .on_click(cx.listener(move |app, _, _, cx| {
                                    cx.stop_propagation();
                                    app.clear_note(&host, cx);
                                })),
                        )
                    }),
            )
            .into_any_element();
    }
    let host = alias.to_owned();
    let button = button.on_click(cx.listener(move |app, _, window, cx| {
        cx.stop_propagation();
        app.edit_note(&host, window, cx);
    }));
    if exists {
        preview(button, alias, cx).into_any_element()
    } else {
        button.into_any_element()
    }
}

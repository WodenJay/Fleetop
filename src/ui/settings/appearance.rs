use super::{choice, dp, palette, row};
use crate::{
    app::Fleetop,
    settings::{Appearance, Scale},
    ui::theme,
};
use gpui_kit::{
    Anchor, Context, ScrollHandle, SharedString, WeakEntity, Window,
    assets::IconName,
    component::{
        button::Button,
        popover::Popover,
        setting::{SettingField, SettingGroup, SettingItem, SettingPage},
    },
    div,
    prelude::*,
    px, rgb,
};

#[derive(Default)]
pub(super) struct Picker {
    highlighted: Option<usize>,
    scroll: ScrollHandle,
}

impl Picker {
    fn open(&mut self, saved: Appearance) {
        self.highlighted = Appearance::ALL.iter().position(|&theme| theme == saved);
        if let Some(i) = self.highlighted {
            self.scroll.scroll_to_item(i);
        }
    }

    fn highlight(&mut self, i: usize) -> bool {
        let Some(current) = &mut self.highlighted else {
            return false;
        };
        let changed = *current != i;
        *current = i;
        changed
    }

    fn step(&mut self, delta: isize) {
        if let Some(i) = &mut self.highlighted {
            *i = i
                .saturating_add_signed(delta)
                .min(Appearance::ALL.len() - 1);
            self.scroll.scroll_to_item(*i);
        }
    }

    fn visible(&self, saved: Appearance) -> Appearance {
        self.highlighted.map_or(saved, |i| Appearance::ALL[i])
    }

    fn close(&mut self, confirm: bool) -> Option<Appearance> {
        let i = self.highlighted.take()?;
        confirm.then_some(Appearance::ALL[i])
    }
}

#[test]
fn only_confirming_a_preview_changes_the_saved_theme() {
    let saved = Appearance::FleetopDark;
    let mut picker = Picker::default();
    picker.open(saved);
    picker.step(1);
    assert_eq!(picker.visible(saved), Appearance::FleetopLight);
    assert_eq!(picker.close(false), None);
    assert_eq!(picker.visible(saved), saved);
    picker.open(saved);
    picker.step(1);
    assert_eq!(picker.close(true), Some(Appearance::FleetopLight));
}

impl Fleetop {
    pub(in crate::ui) fn picker_key(
        &mut self,
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(panel) = &mut self.settings else {
            return false;
        };
        if panel.picker.highlighted.is_none() {
            return false;
        }
        match key {
            "up" => panel.picker.step(-1),
            "down" => panel.picker.step(1),
            "enter" | "escape" => {
                self.close_picker(key == "enter", window, cx);
                return true;
            }
            _ => return false,
        }
        self.preview(window, cx);
        true
    }

    fn preview(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(panel) = &self.settings {
            theme::apply(
                panel.picker.visible(self.layout.theme),
                self.layout.scale,
                window,
                cx,
            );
            cx.notify();
        }
    }

    pub(super) fn close_picker(
        &mut self,
        confirm: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(panel) = &mut self.settings else {
            return;
        };
        if panel.picker.highlighted.is_none() {
            return;
        }
        window.focus(&panel.focus, cx);
        if let Some(theme) = panel.picker.close(confirm) {
            self.edit_preferences(|layout| layout.theme = theme, cx);
        }
        self.preview(window, cx);
    }
}

fn dropdown(view: WeakEntity<Fleetop>) -> SettingField<SharedString> {
    SettingField::render(move |_, _, cx| {
        let Some(entity) = view.upgrade() else {
            return div();
        };
        let app = entity.read(cx);
        let Some(panel) = &app.settings else {
            return div();
        };
        let saved = app.layout.theme;
        let highlighted = panel.picker.highlighted;
        let scroll = panel.picker.scroll.clone();
        let toggle = view.clone();
        let view = view.clone();
        div().child(
            Popover::new("themes")
                .anchor(Anchor::TopRight)
                .open(highlighted.is_some())
                .trigger(
                    Button::new("theme")
                        .label(saved.name())
                        .dropdown_caret(true),
                )
                .on_open_change(move |open, window, cx| {
                    let _ = toggle.update(cx, |app, cx| {
                        if *open {
                            if let Some(panel) = &mut app.settings {
                                panel.picker.open(app.layout.theme);
                                cx.notify();
                            }
                        } else {
                            app.close_picker(false, window, cx);
                        }
                    });
                })
                .content(move |_, window, cx| {
                    let p = palette(cx);
                    div()
                        .id("theme-list")
                        .w(dp(258.))
                        .max_h((window.viewport_size().height * 0.58).min(px(540.)))
                        .overflow_y_scroll()
                        .track_scroll(&scroll)
                        .children(Appearance::ALL.into_iter().enumerate().map(|(i, theme)| {
                            let swatch = theme.palette();
                            let hover = view.clone();
                            let click = view.clone();
                            row()
                                .id(("theme-option", i))
                                .justify_between()
                                .px(dp(8.))
                                .h(dp(30.))
                                .rounded(dp(4.))
                                .cursor_pointer()
                                .when(highlighted == Some(i), |row| {
                                    row.bg(rgb(p.highlight)).text_color(rgb(p.mine))
                                })
                                .child(theme.name())
                                .child(row().gap(dp(3.)).children(
                                    [swatch.bg, swatch.panel, swatch.mine, swatch.users[0]].map(
                                        |color| {
                                            div()
                                                .size(dp(12.))
                                                .rounded(dp(3.))
                                                .bg(rgb(color))
                                                .border_1()
                                                .border_color(rgb(p.line))
                                        },
                                    ),
                                ))
                                .on_hover(move |inside, window, cx| {
                                    if !inside {
                                        return;
                                    }
                                    let _ = hover.update(cx, |app, cx| {
                                        if let Some(panel) = &mut app.settings
                                            && panel.picker.highlight(i)
                                        {
                                            app.preview(window, cx);
                                        }
                                    });
                                })
                                .on_click(move |_, window, cx| {
                                    let _ = click.update(cx, |app, cx| {
                                        if let Some(panel) = &mut app.settings {
                                            panel.picker.highlight(i);
                                            app.close_picker(true, window, cx);
                                        }
                                    });
                                })
                        }))
                }),
        )
    })
}

pub(super) fn page(view: WeakEntity<Fleetop>) -> SettingPage {
    let theme = dropdown(view.clone());
    let size = choice(
        view,
        "scale",
        &[
            (Scale::Normal, None, "Normal"),
            (Scale::Large, None, "Large"),
        ],
        |app| app.layout.scale,
        |app, scale, window, cx| {
            app.edit_preferences(|layout| layout.scale = scale, cx);
            theme::restyle(&app.layout, window, cx);
        },
    );
    SettingPage::new("Appearance")
        .icon(IconName::Palette)
        .resettable(false)
        .group(
            SettingGroup::new()
                .item(SettingItem::new("Theme", theme))
                .item(
                    SettingItem::new("Size", size)
                        .description("Large enlarges text, spacing and controls."),
                ),
        )
}

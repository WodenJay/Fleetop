use std::sync::Arc;

use gpui_kit::{
    assets::IconName,
    component::{
        Icon, Sizable,
        button::{Button, ButtonVariants},
        setting::{SettingField, SettingGroup, SettingItem, SettingPage, Settings},
    },
    prelude::*,
    *,
};

use super::{Colors, dp, palette, row, theme::restyle, titlebar::LOGO};
use crate::{
    app::Fleetop,
    settings::{Appearance, Layout, Scale},
};

impl Fleetop {
    pub(crate) fn toggle_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings.take().is_some() {
            // Esc only reaches the app through a focused element.
            if let Some(detail) = &self.detail {
                window.focus(&detail.focus, cx);
            }
        } else {
            let focus = cx.focus_handle();
            window.focus(&focus, cx);
            self.settings = Some(focus);
        }
        cx.notify();
    }

    pub(super) fn settings_layer(&self, cx: &Context<Self>) -> Option<Div> {
        let focus = self.settings.as_ref()?;
        let p = palette(cx);
        let view = cx.weak_entity();
        let back = row()
            .id("close-settings")
            .gap(dp(7.))
            .h(dp(28.))
            .cursor_pointer()
            .text_color(rgb(p.secondary))
            .hover(move |d| d.text_color(rgb(p.text)))
            .child(Icon::new(IconName::ArrowLeft).size(dp(15.)))
            .child("All servers")
            .child(
                div()
                    .rounded(dp(4.))
                    .border_1()
                    .border_color(rgb(p.line))
                    .px(dp(4.))
                    .text_size(dp(11.))
                    .child("Esc"),
            )
            .on_click(cx.listener(|app, _, window, cx| app.toggle_settings(window, cx)));
        Some(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .track_focus(focus)
                .flex()
                .flex_col()
                .bg(rgb(p.bg))
                .child(row().flex_shrink_0().px(dp(16.)).py(dp(8.)).child(back))
                .child(
                    div().flex_1().min_h_0().child(
                        Settings::new("settings")
                            .searchable(false)
                            .page(appearance(view))
                            .page(about(self.updates.clone())),
                    ),
                ),
        )
    }
}

fn segmented<T: Copy + PartialEq + 'static>(
    id: &'static str,
    options: &[(T, Option<IconName>, &'static str)],
    current: T,
    p: Colors,
    select: impl Fn(T, &mut Window, &mut App) + Clone + 'static,
) -> Div {
    row()
        .rounded(dp(8.))
        .bg(rgb(p.panel))
        .border_1()
        .border_color(rgb(p.line))
        .children(
            options
                .iter()
                .enumerate()
                .map(|(i, &(value, icon, label))| {
                    let select = select.clone();
                    Button::new((id, i))
                        .ghost()
                        .small()
                        .when_some(icon, |button, icon| button.icon(Icon::new(icon)))
                        .label(label)
                        .when(value == current, |button| button.bg(rgb(p.line)))
                        .on_click(move |_, window, cx| select(value, window, cx))
                }),
        )
}

/// A segmented field that reads and edits one layout setting, then restyles the window.
fn choice<T: Copy + PartialEq + 'static>(
    view: WeakEntity<Fleetop>,
    id: &'static str,
    options: &'static [(T, Option<IconName>, &'static str)],
    get: fn(&Layout) -> T,
    set: fn(&mut Layout, T),
) -> SettingField<SharedString> {
    SettingField::render(move |_, _, cx| {
        let Some(app) = view.upgrade() else {
            return div();
        };
        let view = view.clone();
        segmented(
            id,
            options,
            get(&app.read(cx).layout),
            palette(cx),
            move |value, window, cx| {
                let _ = view.update(cx, |app, cx| {
                    app.edit_layout(|layout| set(layout, value), cx);
                    restyle(&app.layout, window, cx);
                });
            },
        )
    })
}

fn appearance(view: WeakEntity<Fleetop>) -> SettingPage {
    let theme = choice(
        view.clone(),
        "theme",
        &[
            (Appearance::Light, Some(IconName::Sun), "Light"),
            (Appearance::Dark, Some(IconName::Moon), "Dark"),
            (Appearance::System, Some(IconName::Monitor), "System"),
        ],
        |layout| layout.theme,
        |layout, theme| layout.theme = theme,
    );
    let size = choice(
        view,
        "scale",
        &[
            (Scale::Normal, None, "Normal"),
            (Scale::Large, None, "Large"),
        ],
        |layout| layout.scale,
        |layout, scale| layout.scale = scale,
    );
    SettingPage::new("Appearance")
        .icon(IconName::Palette)
        .resettable(false)
        .group(
            SettingGroup::new()
                .item(
                    SettingItem::new("Theme", theme)
                        .description("System follows the desktop light or dark mode."),
                )
                .item(
                    SettingItem::new("Size", size)
                        .description("Large enlarges text, spacing and controls."),
                ),
        )
}

fn about(updates: Entity<super::updates::Updates>) -> SettingPage {
    let header = SettingItem::render(|_, _, cx| {
        let p = palette(cx);
        row()
            .gap(dp(14.))
            .child(img(Arc::clone(&LOGO)).size(dp(44.)))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(dp(2.))
                    .child(
                        div()
                            .text_size(dp(16.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Fleetop"),
                    )
                    .child(
                        div()
                            .text_color(rgb(p.secondary))
                            .child(concat!("Version ", env!("CARGO_PKG_VERSION"))),
                    ),
            )
    });
    let link = |label: &'static str, url: &'static str| {
        SettingField::render(move |_, _, _| {
            Button::new(label)
                .small()
                .outline()
                .icon(Icon::new(IconName::ExternalLink))
                .label(label)
                .on_click(move |_, _, cx| cx.open_url(url))
        })
    };
    SettingPage::new("About")
        .icon(IconName::Info)
        .resettable(false)
        .group(SettingGroup::new().item(header))
        .group(
            SettingGroup::new()
                .title("Updates")
                .item(SettingItem::render(move |_, _, _| updates.clone())),
        )
        .group(
            SettingGroup::new()
                .title("Links")
                .item(SettingItem::new(
                    "Source code",
                    link("GitHub", env!("CARGO_PKG_REPOSITORY")),
                ))
                .item(SettingItem::new(
                    "All releases",
                    link("Releases", crate::update::RELEASES),
                )),
        )
}

use std::sync::Arc;

use gpui_kit::{
    assets::IconName,
    component::{
        Icon, Sizable,
        button::Button,
        setting::{SettingField, SettingGroup, SettingItem, SettingPage},
    },
    prelude::*,
    *,
};

use crate::{
    app::Fleetop,
    settings::UpdateMode,
    ui::{dp, palette, row, titlebar::LOGO, updates::Updates},
    update::history,
};

// SettingGroup::title also creates a sidebar entry. Keep headings in the page only.
fn section(title: &'static str) -> SettingGroup {
    SettingGroup::new().item(SettingItem::render(move |_, _, cx| {
        div()
            .text_color(rgb(palette(cx).muted))
            .line_height(relative(1.25))
            .child(title)
    }))
}

pub(super) fn page(view: WeakEntity<Fleetop>, updates: Entity<Updates>) -> SettingPage {
    let shown = view.clone();
    let automatic = SettingField::switch(
        move |cx| {
            shown
                .upgrade()
                .is_some_and(|app| app.read(cx).layout.updates == UpdateMode::Automatic)
        },
        move |on, cx| {
            let mode = if on {
                UpdateMode::Automatic
            } else {
                UpdateMode::Manual
            };
            let _ = view.update(cx, |app, cx| {
                app.edit_preferences(|layout| layout.updates = mode, cx);
            });
        },
    );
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
                .on_click(move |_, _, cx| crate::ui::open_url(cx, url))
        })
    };
    let mut group =
        section("Desktop updates").item(SettingItem::render(move |_, _, _| updates.clone()));
    // Cargo installations cannot update themselves.
    if crate::update::DISTRIBUTION {
        group = group.item(
            SettingItem::new("Update automatically", automatic)
                .description("Update the desktop app and daemon after the desktop and terminal commands have been closed for 5 minutes."),
        );
    }
    SettingPage::new("About")
        .icon(IconName::Info)
        .resettable(false)
        .group(SettingGroup::new().item(header))
        .group(group)
        .group(
            section("Update History").item(SettingItem::render(|options, window, cx| {
                render_update_history(options.layout() == Axis::Vertical, window, cx)
            })),
        )
        .group(
            section("Links")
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

fn updated_at(timestamp: i64) -> String {
    use time::{OffsetDateTime, UtcOffset};
    let Ok(at) = OffsetDateTime::from_unix_timestamp(timestamp) else {
        return String::new();
    };
    let (at, zone) = match UtcOffset::local_offset_at(at) {
        Ok(offset) => (at.to_offset(offset), ""),
        Err(_) => (at, " UTC"),
    };
    format!("{} {:02}:{:02}{zone}", at.date(), at.hour(), at.minute())
}

fn render_update_history(stacked: bool, window: &mut Window, cx: &mut App) -> Div {
    const RECENT: usize = 5;
    let entries =
        window.use_keyed_state("update-history", cx, |_, _| history::read(&history::path()));
    let expanded = window.use_keyed_state("all-updates", cx, |_, _| false);
    let show_all = *expanded.read(cx);
    let p = palette(cx);
    let message = |text: &'static str| div().text_color(rgb(p.secondary)).child(text);
    let Ok(entries) = entries.read(cx) else {
        return message("Could not load update history.");
    };
    if entries.is_empty() {
        return message("No updates recorded yet.");
    }
    let columns = |updated: SharedString, version: SharedString, method: &'static str| {
        row()
            .gap(dp(12.))
            .child(div().flex_1().child(updated))
            .child(div().flex_1().child(version))
            .child(div().w(dp(90.)).child(method))
    };
    let limit = if show_all { entries.len() } else { RECENT };
    div()
        .flex()
        .flex_col()
        .gap(dp(8.))
        .when(!stacked, |list| {
            list.child(
                columns("Updated at".into(), "Version".into(), "Method")
                    .text_color(rgb(p.secondary)),
            )
        })
        .children(entries.iter().take(limit).map(|entry| {
            let version = match &entry.previous {
                Some(from) => format!("v{from} → v{}", entry.version),
                None => format!("v{}", entry.version),
            };
            let method = if entry.automatic {
                "Automatic"
            } else {
                "Manual"
            };
            let updated = updated_at(entry.updated);
            if stacked {
                div()
                    .child(div().child(format!("Version: {version}")))
                    .child(
                        div()
                            .text_color(rgb(p.secondary))
                            .child(format!("Updated at: {updated}")),
                    )
                    .child(
                        div()
                            .text_color(rgb(p.secondary))
                            .child(format!("Method: {method}")),
                    )
            } else {
                columns(updated.into(), version.into(), method)
            }
        }))
        .when(entries.len() > RECENT, |list| {
            list.child(
                row().child(
                    Button::new("toggle-history")
                        .small()
                        .outline()
                        .label(if show_all { "Show less" } else { "Show all" })
                        .on_click(move |_, _, cx| {
                            expanded.update(cx, |all, cx| {
                                *all = !*all;
                                cx.notify();
                            })
                        }),
                ),
            )
        })
}

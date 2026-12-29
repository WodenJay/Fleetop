use crate::{app::Fleetop, settings::Layout};
use gpui_kit::{
    component::{
        Icon, IconName, Sizable, WindowExt,
        button::{Button, ButtonVariants},
        notification::Notification,
    },
    prelude::*,
    *,
};
use std::{
    collections::HashSet,
    time::{Duration, Instant},
};

use super::{dp, palette, row};

const FLASH: Duration = Duration::from_millis(1400);

/// Host cards picked for a batch action.
#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
pub(crate) struct Selection {
    aliases: HashSet<String>,
    /// The last card toggled, where a Shift range starts.
    anchor: Option<String>,
    /// Whether the last copy found free devices, shown briefly in the bar.
    #[serde(skip)]
    copied: Option<(bool, Instant)>,
    /// The picks of the main window while a peek has its own.
    #[serde(skip)]
    stashed: Option<Box<Selection>>,
    /// Whether these are picks of the main window, whose bar fades with its pages.
    #[serde(skip)]
    fades: bool,
}

impl Selection {
    pub(super) fn contains(&self, alias: &str) -> bool {
        self.aliases.contains(alias)
    }

    pub(super) fn targets(&self) -> Vec<String> {
        self.aliases.iter().cloned().collect()
    }

    pub(super) fn len(&self) -> usize {
        self.aliases.len()
    }

    pub(super) fn is_empty(&self) -> bool {
        self.aliases.is_empty()
    }

    pub(super) fn clear(&mut self) {
        self.aliases.clear();
        self.anchor = None;
    }

    pub(crate) fn retain_visible(&mut self, layout: &Layout) {
        self.aliases.retain(|alias| !layout.hidden.contains(alias));
        if let Some(stashed) = &mut self.stashed {
            stashed.retain_visible(layout);
        }
    }

    /// A peek starts without picks.
    pub(crate) fn stash(&mut self) {
        let mut main = std::mem::take(self);
        main.fades = true;
        self.stashed = Some(Box::new(main));
    }

    /// Gives the main window its picks back, or those of the peek if they are to `carry`
    /// over.
    pub(crate) fn unstash(&mut self, carry: bool) {
        let stashed = self.stashed.take();
        if !carry || self.is_empty() {
            *self = stashed.map_or_else(Self::default, |main| *main);
        }
    }

    /// The picks to show in the bar, which may be fading out as a peek opens.
    fn shown(&self) -> &Self {
        self.stashed
            .as_deref()
            .filter(|_| self.is_empty())
            .unwrap_or(self)
    }

    fn toggle(&mut self, alias: &str) {
        if !self.aliases.remove(alias) {
            self.aliases.insert(alias.to_owned());
        }
        self.anchor = Some(alias.to_owned());
    }

    /// Add the cards between the anchor and `target` in `visible` order.
    fn extend(&mut self, visible: &[&str], target: &str) {
        let position = |alias: &str| visible.iter().position(|a| *a == alias);
        let Some(end) = position(target) else { return };
        let Some(start) = self.anchor.as_deref().and_then(position) else {
            self.toggle(target);
            return;
        };
        let range = &visible[start.min(end)..=start.max(end)];
        self.aliases.extend(range.iter().map(|a| (*a).to_owned()));
    }
}

impl Fleetop {
    pub(super) fn toggle_selected(&mut self, alias: &str, cx: &mut Context<Self>) {
        self.selection.toggle(alias);
        cx.notify();
    }

    pub(super) fn extend_selection(&mut self, alias: &str, cx: &mut Context<Self>) {
        let visible = self
            .filter(cx)
            .visible(self.sessions.sections(), &self.layout);
        self.selection.extend(&visible, alias);
        cx.notify();
    }

    pub(super) fn select_all(&mut self, cx: &mut Context<Self>) {
        let visible = self
            .filter(cx)
            .visible(self.sessions.sections(), &self.layout);
        self.selection
            .aliases
            .extend(visible.into_iter().map(str::to_owned));
        cx.notify();
    }

    fn copy_available_gpus(&mut self, cx: &mut Context<Self>) {
        let selected = self
            .sessions
            .hosts()
            .filter(|host| self.selection.contains(&host.alias));
        let text = self.filter(cx).copy(selected, &self.layout);
        self.selection.copied = Some((text.is_some(), Instant::now()));
        if let Some(text) = text {
            super::copy(cx, text);
        }
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(FLASH).await;
            let _ = this.update(cx, |_, cx| cx.notify());
        })
        .detach();
        cx.notify();
    }

    /// `pages` is how solid the pages of the main window are.
    pub(super) fn selection_bar(
        &self,
        pages: f32,
        cx: &Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let selection = self.selection.shown();
        let opacity = if selection.fades { pages } else { 1. };
        if selection.is_empty() || opacity == 0. {
            return None;
        }
        let p = palette(cx);
        let copied = self
            .selection
            .copied
            .filter(|(_, at)| at.elapsed() < FLASH)
            .map(|(found, _)| found);
        let qualified = self
            .sessions
            .hosts()
            .any(|h| selection.contains(&h.alias) && h.vendor_labels());
        let bar = row()
            .id("selection-bar")
            .opacity(opacity)
            .occlude()
            .gap(dp(10.))
            .py(dp(6.))
            .pl(dp(14.))
            .pr(dp(6.))
            .rounded(dp(12.))
            .bg(rgb(p.raised))
            .border_1()
            .border_color(rgb(p.line))
            .shadow_lg()
            .child(
                div()
                    .text_color(rgb(p.secondary))
                    .child(format!("{} selected", selection.len())),
            )
            .when(self.layout.shared.monitoring().gpu(), |bar| {
                bar.child(
                    Button::new("alert-selection")
                        .small()
                        .icon(Icon::new(IconName::Bell).size(dp(14.)))
                        .tooltip("Notify once when a device frees on any selected host")
                        .on_click(cx.listener(|app, _, window, cx| {
                            let targets = app.selection.targets();
                            let result =
                                fleetop_core::daemon::Client::connect().and_then(|client| {
                                    client
                                        .ok_or_else(|| {
                                            std::io::Error::other("Fleetop is disconnected.")
                                        })?
                                        .set_fixed_alert(targets, true)
                                });
                            let message = match result {
                                Ok(_) => Notification::success(
                                    "Availability alert set. Manage it in Settings → Alerts.",
                                ),
                                Err(error) => Notification::error(error.to_string()),
                            };
                            window.push_notification(message, cx);
                        })),
                )
                .child(
                    Button::new("copy-available-gpus")
                        .small()
                        .label(if qualified {
                            "Copy free devices"
                        } else {
                            "Copy available GPUs"
                        })
                        .on_click(cx.listener(|app, _, _, cx| app.copy_available_gpus(cx))),
                )
                .when_some(copied, |bar, found| {
                    let (color, message) = if found {
                        (p.online, "Copied")
                    } else {
                        (
                            p.muted,
                            if qualified {
                                "None free"
                            } else {
                                "No available GPUs"
                            },
                        )
                    };
                    bar.child(
                        div()
                            .text_size(dp(12.))
                            .text_color(rgb(color))
                            .child(message),
                    )
                })
            })
            .child(
                Button::new("clear-selection")
                    .small()
                    .ghost()
                    .icon(Icon::new(IconName::Close).size(dp(14.)))
                    .tooltip("Clear selection (Esc)")
                    .on_click(cx.listener(|app, _, _, cx| {
                        app.selection.clear();
                        cx.notify();
                    })),
            );
        Some(
            row()
                .absolute()
                .bottom(dp(22.))
                .left_0()
                .right_0()
                .justify_center()
                .child(bar),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::Selection;
    use crate::model::{Gpu, Snapshot};
    use fleetop_core::summary::available_gpus;

    fn host(alias: &str, idle: &[bool]) -> Snapshot {
        let gpus = idle
            .iter()
            .enumerate()
            .map(|(i, &idle)| Gpu {
                index: i.to_string(),
                utilization: Some(if idle { 0 } else { 60 }),
                processes_complete: true,
                ..Default::default()
            })
            .collect();
        Snapshot {
            alias: alias.into(),
            last_seen: Some(time::OffsetDateTime::now_utc()),
            gpus,
            ..Default::default()
        }
    }

    #[test]
    fn shift_range_follows_visible_order_and_keeps_filtered_picks() {
        let mut selection = Selection::default();
        selection.toggle("hidden-by-search");
        selection.toggle("d");
        selection.extend(&["a", "b", "c", "d", "e"], "b");
        let picked =
            |s: &Selection| ["a", "b", "c", "d", "e", "hidden-by-search"].map(|a| s.contains(a));
        assert_eq!(picked(&selection), [false, true, true, true, false, true]);
        selection.toggle("c");
        selection.extend(&["a", "b", "d", "e"], "e");
        assert_eq!(picked(&selection), [false, true, false, true, true, true]);
    }

    #[test]
    fn a_peek_hides_the_picks_of_the_main_window_until_it_returns() {
        let mut selection = Selection::default();
        selection.toggle("main");
        selection.stash();
        assert!(selection.is_empty());
        selection.unstash(true);
        assert_eq!(selection.targets(), ["main"]);

        selection.stash();
        selection.toggle("peek");
        selection.unstash(false);
        assert_eq!(selection.targets(), ["main"]);

        selection.stash();
        selection.toggle("peek");
        selection.unstash(true);
        assert_eq!(selection.targets(), ["peek"]);
    }

    #[test]
    fn qualifies_free_devices_even_when_a_second_vendor_has_no_free_devices() {
        let mixed = crate::monitor::sample_frame(
            b"@fleetop:gpu
0,H100,0,0,81920
@fleetop:gpu-status 0
@fleetop:process
gpu 0
@fleetop:source amd
0,MI300X,0,0,192000
@fleetop:gpu-status 0
@fleetop:process
gpu 0
@fleetop:source ascend
0:1,910B,0,-,-
@fleetop:gpu-status 0
@fleetop:source tpu
0,v4,-,-,-
@fleetop:gpu-status 0
@fleetop:process
gpu 0
@fleetop:end
",
        );
        assert_eq!(
            available_gpus([&mixed, &host("lab", &[true])]).as_deref(),
            Some("Available accelerators: train: NVIDIA 0, AMD 0, TPU 0; lab: NVIDIA 0")
        );
    }

    #[test]
    fn lists_idle_gpus_per_host_and_skips_hosts_without_any() {
        let mut offline = host("ucsc-02", &[true]);
        offline.fail("offline".into());
        let mut partial = host("ucsc-03", &[true, true, true]);
        partial.gpus[0].utilization = None;
        partial.gpus[1].processes_complete = false;
        let hosts = [
            host(
                "ucsc-01",
                &[
                    false, true, false, false, false, true, false, false, false, true,
                ],
            ),
            offline,
            host("ucsc-04", &[false, false]),
            partial,
        ];
        assert_eq!(
            available_gpus(&hosts).as_deref(),
            Some("Available GPU: ucsc-01: GPU1 5 9, ucsc-03: GPU0 2")
        );
        assert_eq!(available_gpus(&hosts[1..3]), None);
    }
}

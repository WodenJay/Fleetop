use crate::{app::Fleetop, model::Snapshot, settings::Layout};
use gpui_kit::{
    component::{
        Icon, IconName, Sizable,
        button::{Button, ButtonVariants},
    },
    prelude::*,
    *,
};
use std::{
    collections::HashSet,
    time::{Duration, Instant},
};

use super::{dashboard::visible_cards, dp, palette, row};

const FLASH: Duration = Duration::from_millis(1400);

/// Host cards picked for a batch action. Kept in memory only.
#[derive(Default)]
pub(crate) struct Selection {
    aliases: HashSet<String>,
    /// The last card toggled, where a Shift range starts.
    anchor: Option<String>,
    /// Whether the last copy found idle GPUs, shown briefly in the bar.
    copied: Option<(bool, Instant)>,
}

impl Selection {
    pub(super) fn contains(&self, alias: &str) -> bool {
        self.aliases.contains(alias)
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

    /// Ctrl/Cmd+click toggles a card and Shift+click selects a range.
    /// Returns false for a plain click.
    pub(super) fn select_click(
        &mut self,
        alias: &str,
        modifiers: Modifiers,
        cx: &mut Context<Self>,
    ) -> bool {
        if modifiers.secondary(cx) {
            self.selection.toggle(alias);
        } else if modifiers.shift {
            let query = self.query(cx);
            let visible = visible_cards(self.sessions.sections(), &self.layout, &query);
            self.selection.extend(&visible, alias);
        } else {
            return false;
        }
        cx.notify();
        true
    }

    /// Esc clears the selection once no drag, detail or settings layer claims it.
    pub(crate) fn escape_selection(&mut self, cx: &mut Context<Self>) -> bool {
        if self.selection.is_empty()
            || self.settings.is_some()
            || self.detail.is_some()
            || self.motion.reorder.dragging()
        {
            return false;
        }
        self.selection.clear();
        cx.notify();
        true
    }

    pub(crate) fn select_all(&mut self, cx: &mut Context<Self>) {
        let query = self.query(cx);
        let visible = visible_cards(self.sessions.sections(), &self.layout, &query);
        self.selection
            .aliases
            .extend(visible.into_iter().map(str::to_owned));
        cx.notify();
    }

    fn copy_available_gpus(&mut self, cx: &mut Context<Self>) {
        let selected = self
            .sessions
            .sections()
            .iter()
            .flat_map(|s| &s.hosts)
            .filter(|host| self.selection.contains(&host.alias));
        let text = available_gpus(selected);
        self.selection.copied = Some((text.is_some(), Instant::now()));
        if let Some(text) = text {
            // The UI harness checks a file instead of overwriting the user's clipboard.
            match crate::UI_SMOKE.get() {
                Some(root) => std::fs::write(root.join("clipboard.txt"), text).unwrap(),
                None => cx.write_to_clipboard(ClipboardItem::new_string(text)),
            }
        }
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(FLASH).await;
            let _ = this.update(cx, |_, cx| cx.notify());
        })
        .detach();
        cx.notify();
    }

    pub(super) fn selection_bar(&self, cx: &Context<Self>) -> Option<impl IntoElement + use<>> {
        if self.selection.is_empty() {
            return None;
        }
        let p = palette(cx);
        let copied = self
            .selection
            .copied
            .filter(|(_, at)| at.elapsed() < FLASH)
            .map(|(found, _)| found);
        let bar = row()
            .id("selection-bar")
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
                    .child(format!("{} selected", self.selection.len())),
            )
            .child(
                Button::new("copy-available-gpus")
                    .small()
                    .label("Copy available GPUs")
                    .on_click(cx.listener(|app, _, _, cx| app.copy_available_gpus(cx))),
            )
            .when_some(copied, |bar, found| {
                let (color, message) = if found {
                    (p.online, "Copied")
                } else {
                    (p.muted, "No available GPUs")
                };
                bar.child(
                    div()
                        .text_size(dp(12.))
                        .text_color(rgb(color))
                        .child(message),
                )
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

/// Clipboard text listing the idle GPUs of `hosts`, or `None` when none is idle.
fn available_gpus<'a>(hosts: impl IntoIterator<Item = &'a Snapshot>) -> Option<String> {
    let parts: Vec<_> = hosts
        .into_iter()
        .filter(|host| host.live())
        .filter_map(|host| {
            let idle: Vec<_> = host
                .gpus
                .iter()
                .filter(|gpu| gpu.idle())
                .map(|gpu| gpu.index.to_string())
                .collect();
            (!idle.is_empty()).then(|| format!("{}: GPU{}", host.alias, idle.join(" ")))
        })
        .collect();
    (!parts.is_empty()).then(|| format!("Available GPU: {}", parts.join(", ")))
}

#[cfg(test)]
mod tests {
    use super::{Selection, available_gpus};
    use crate::model::{Gpu, Snapshot};

    fn host(alias: &str, idle: &[bool]) -> Snapshot {
        let gpus = idle
            .iter()
            .enumerate()
            .map(|(i, &idle)| Gpu {
                index: i as u32,
                utilization: Some(if idle { 0 } else { 60 }),
                allocations: Some(vec![]),
                ..Default::default()
            })
            .collect();
        Snapshot {
            alias: alias.into(),
            last_seen: Some(time::OffsetDateTime::UNIX_EPOCH),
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
    fn lists_idle_gpus_per_host_and_skips_hosts_without_any() {
        let mut offline = host("ucsc-02", &[true]);
        offline.fail("offline".into());
        let hosts = [
            host(
                "ucsc-01",
                &[
                    false, true, false, false, false, true, false, false, false, true,
                ],
            ),
            offline,
            host("ucsc-04", &[false, false]),
            host("ucsc-03", &[true, false, true]),
        ];
        assert_eq!(
            available_gpus(&hosts).as_deref(),
            Some("Available GPU: ucsc-01: GPU1 5 9, ucsc-03: GPU0 2")
        );
        assert_eq!(available_gpus(&hosts[1..3]), None);
    }
}

mod chart;
mod cpu;
mod criteria;
pub(crate) use criteria::FilterPanel;
mod dashboard;
mod users;
pub(crate) use users::Users;
mod detail;
mod filter;
mod metrics;
pub(crate) mod motion;
mod notes;
mod organize;
pub(crate) use organize::DialogDraft;
pub(crate) mod overlays;
pub(crate) mod selection;
pub(crate) mod session;
pub(crate) mod settings;
mod shortcuts;
pub(crate) mod stage;
mod stats;
pub(crate) mod theme;
mod titlebar;
pub(crate) use stats::Statistics;
pub(crate) mod updates;

use crate::{app::Fleetop, model::Snapshot};
use gpui_kit::{assets::IconName, component::Icon, prelude::*, *};

use filter::Filter;
use theme::{Colors, dp, palette, scale};

const MONO: &str = if cfg!(target_os = "windows") {
    "Consolas"
} else if cfg!(target_os = "macos") {
    "Menlo"
} else {
    "monospace"
};

fn copy_text(root: Option<&std::path::Path>, text: String, clipboard: impl FnOnce(String)) {
    match root {
        Some(root) => std::fs::write(root.join("clipboard.txt"), text).unwrap(),
        None => clipboard(text),
    }
}

fn copy(cx: &mut App, text: String) {
    copy_text(
        crate::UI_SMOKE.get().map(|dir| dir.as_path()),
        text,
        |text| cx.write_to_clipboard(ClipboardItem::new_string(text)),
    );
}

fn open_url(cx: &mut App, url: &str) {
    if crate::UI_SMOKE.get().is_none() {
        cx.open_url(url);
    }
}

fn mixed_models(host: &Snapshot) -> bool {
    host.gpus
        .windows(2)
        .any(|pair| pair[0].model != pair[1].model)
}

fn row() -> Div {
    div().flex().items_center()
}
/// A text button that leaves the current layer, with its Esc hint.
fn back_link(id: &'static str, label: &'static str, p: Colors) -> Stateful<Div> {
    row()
        .id(id)
        .h(dp(28.))
        .gap(dp(7.))
        .cursor_pointer()
        .text_color(rgb(p.secondary))
        .hover(move |d| d.text_color(rgb(p.text)))
        .child(Icon::new(IconName::ArrowLeft).size(dp(15.)))
        .child(label)
        .child(
            div()
                .rounded(dp(4.))
                .border_1()
                .border_color(rgb(p.line))
                .px(dp(4.))
                .text_size(dp(11.))
                .child("Esc"),
        )
}
fn dot(color: u32) -> Div {
    div()
        .size(dp(6.))
        .flex_shrink_0()
        .rounded_full()
        .bg(rgb(color))
}

fn status_dot(host: &Snapshot, p: Colors) -> Div {
    dot(if host.live() { p.online } else { p.muted })
}

fn retry_label(seconds: Option<u64>) -> String {
    match seconds {
        None => "Retries exhausted".to_owned(),
        Some(0) => "Retrying…".to_owned(),
        Some(seconds) => format!("Retry in {seconds}s"),
    }
}

fn stale_label(host: &Snapshot) -> Option<String> {
    let seen = host.last_seen?;
    (!host.live()).then(|| {
        let (h, m, s) = seen.to_hms();
        format!("Stale · Last seen {} {h:02}:{m:02}:{s:02} UTC", seen.date())
    })
}

fn status(host: &Snapshot, p: Colors) -> Option<Div> {
    let message = div()
        .text_size(dp(11.5))
        .text_color(rgb(p.secondary))
        .line_height(dp(17.));
    if let Some(failure) = &host.failure {
        let label = format!("Unreachable · {}", retry_label(failure.retry_in_seconds()));
        return Some(
            message
                .child(div().text_color(rgb(p.error)).child(label))
                .child(
                    div()
                        .font_family(MONO)
                        .child(format!("SSH: {}", failure.error)),
                )
                .children(stale_label(host)),
        );
    }
    if !host.vendor_errors.is_empty() {
        return Some(
            message.children(stale_label(host)).children(
                host.diagnostics
                    .iter()
                    .filter(|d| d.code.is_failure())
                    .map(|d| div().child(d.message())),
            ),
        );
    }
    if let Some(stale) = stale_label(host) {
        return Some(message.child(stale));
    }
    if host.last_seen.is_none() {
        return Some(message.child("Connecting…"));
    }
    host.gpus
        .is_empty()
        .then(|| message.child("No accelerators detected"))
}

fn summary(counts: crate::app::Counts, vendor: crate::model::Vendor) -> String {
    format!(
        "{}  {}/{} free · {} yours",
        vendor.label(),
        counts.free,
        counts.devices,
        counts.mine
    )
}

fn activity(vendor: crate::model::Vendor) -> &'static str {
    use crate::model::Vendor;
    match vendor {
        Vendor::Ascend => "AI Core",
        Vendor::Tpu => "Duty cycle",
        _ => "Utilization",
    }
}

struct TileTransition {
    started: std::time::Instant,
    from: Pixels,
    to: Pixels,
    detail: Option<(String, detail::Origin)>,
    /// Started in a peek, which must open the pending detail where its card was.
    peek: bool,
}

impl TileTransition {
    fn eased(&self) -> f32 {
        let t = (self.started.elapsed().as_secs_f32() / 0.18).min(1.);
        t * t * (3. - 2. * t)
    }
}

impl Fleetop {
    fn filter(&self, cx: &App) -> Filter {
        let mut filter = Filter::new(&self.search.read(cx).value());
        if self.layout.cpu_view() {
            filter.cpu = true;
        } else if !self.layout.users_view || self.layout.tile {
            filter.criteria = self.filters.criteria.clone();
        }
        filter
    }

    /// The main window owns the size of a tile, even while it is closed. A peek
    /// changes that size and follows it.
    fn toggle_tile(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.motion.tile.is_some() {
            return;
        }
        let mut shown = None;
        if self.staged(window) {
            let _ = self.main.handle().update(cx, |_, main, _| {
                self.save_window_size(main);
                shown = Some(main.viewport_size());
            });
        } else {
            self.save_window_size(window);
            shown = Some(window.viewport_size());
        }
        let closed = match shown {
            Some(_) => None,
            None => Some(self.main.launch_bounds(&self.layout, cx).1),
        };
        let main = shown.or(closed.map(|state| state.get_bounds().size));
        let Some(main) = main else { return };
        // A peek may be capped smaller, but a tile is the same from either window.
        let width = f32::from(main.width) / scale(window);
        let removed =
            px((self.bar_height(width) + self.dashboard_chrome(main.height) - 26.) * scale(window));
        self.motion.restore_hover = false;
        let to = self
            .layout
            .toggle_tile(main.height, removed, px(26. * scale(window)));
        if let Some(state) = closed {
            self.save_closed_bounds(state, size(main.width, to));
        }
        self.motion.tile = Some(TileTransition {
            started: std::time::Instant::now(),
            from: main.height,
            to,
            detail: None,
            peek: self.staged(window),
        });
        window.blur(cx);
        cx.notify();
    }

    /// How far the title bar is folded away: 1 in a tile.
    fn tile_progress(&self) -> f32 {
        let t = self.motion.tile.as_ref().map_or(1., TileTransition::eased);
        if self.layout.tile { t } else { 1. - t }
    }

    fn tile_frame(&mut self, window: &mut Window, cx: &mut Context<Self>) -> f32 {
        let progress = self.tile_progress();
        let Some(animation) = self.motion.tile.as_ref() else {
            return progress;
        };
        let t = animation.eased();
        let height = animation.from + (animation.to - animation.from) * t;
        if self.staged(window) {
            self.peek.fit_height(height);
        } else {
            let mut target = window.viewport_size();
            target.height = height;
            if target != window.viewport_size() {
                window.resize(target);
            }
        }
        let peek_finishes = animation.peek && self.peek.showing();
        if t < 1. {
            window.request_animation_frame();
        } else if self.staged(window) || !peek_finishes {
            self.finish_tile(window, cx);
        }
        progress
    }

    /// Either window may get there first: a covered main window may not draw at all.
    fn finish_tile(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(animation) = self.motion.tile.take() else {
            return;
        };
        let save = |app: &mut Self, main: &mut Window| {
            let target = size(main.viewport_size().width, animation.to);
            if target != main.viewport_size() {
                main.resize(target);
            }
            app.save_window_bounds(main, Some(target));
        };
        if self.staged(window) {
            let _ = self.main.handle().update(cx, |_, main, _| save(self, main));
        } else {
            save(self, window);
        }
        if let Some((alias, origin)) = animation.detail {
            self.open_detail(alias, origin, window, cx);
        }
    }
}

impl Render for Fleetop {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        if self.layout.incompatible.is_some() {
            return self.disconnected(window, cx);
        }
        self.animate_search(window, cx);
        let tile = self.tile_frame(window, cx);
        let now = std::time::Instant::now();
        if self.note_glow().is_some() {
            window.request_animation_frame();
        } else {
            self.motion.note_saved = None;
        }
        if self.motion.switch_remaining().is_some() {
            window.request_animation_frame();
        } else {
            self.motion.switched = None;
        }
        if self
            .motion
            .fold
            .as_ref()
            .is_some_and(dashboard::Fold::active)
        {
            window.request_animation_frame();
        } else {
            self.motion.fold.take_if(|f| !f.held(&self.motion.reorder));
        }
        let hosts = || self.sessions.hosts();
        self.motion.users.observe(hosts());
        for host in hosts() {
            if self.motion.update(host, now) {
                window.request_animation_frame();
            }
        }
        // Breakpoints and content widths are in dp, so Large reflows like a narrower window.
        let width = f32::from(self.content_size(window).width) / scale(window);
        let filter = self.filter(cx);
        let shows = |alias: &str| filter.shows(self.sessions.sections(), &self.layout, alias);
        if let Some(editor) = self.overlays.retain(shows) {
            self.save_draft(editor, cx);
        }
        self.reorder_frame(width, window, cx);
        let layer = self.detail_layer(width, window, cx);
        let staged = self.staged(window);
        div()
            .capture_key_down(cx.listener(Self::capture_shortcut))
            .size_full()
            .flex()
            .flex_col()
            // The stage draws the background with its own rounded corners.
            .when(!staged, |root| root.bg(rgb(p.bg)))
            .when(self.layout.tile, |root| {
                root.rounded(dp(10.)).overflow_hidden()
            })
            .text_color(rgb(p.text))
            .text_size(dp(13.))
            .when(tile < 1., |root| {
                root.child(
                    div()
                        .flex_shrink_0()
                        .overflow_hidden()
                        .h(dp(self.bar_height(width) * (1. - tile)))
                        .opacity(1. - tile)
                        .child(self.titlebar(width, window, cx)),
                )
            })
            .when(tile > 0., |root| {
                root.child(self.tile_summary(tile, width, cx))
            })
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .when(self.stats.open, |root| {
                        root.child(self.statistics(width, cx))
                    })
                    .when(!self.stats.open, |root| {
                        root.child(self.dashboard(width, &filter, tile, window, cx))
                            .children(self.selection_bar(cx))
                            .children(layer)
                    })
                    .children(self.settings_layer(cx).map(|layer| {
                        layer.when(staged, |layer| layer.rounded_b(px(crate::peek::RADIUS)))
                    })),
            )
            .child(self.drag_layer(width, cx))
            .children(self.pending_note(cx))
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn aged_reading_keeps_last_success_without_an_ssh_failure() {
        let mut host = super::Snapshot::default();
        assert_eq!(super::stale_label(&host), None);
        host.last_seen = Some(time::OffsetDateTime::UNIX_EPOCH);
        assert_eq!(
            super::stale_label(&host).as_deref(),
            Some("Stale · Last seen 1970-01-01 00:00:00 UTC")
        );
        host.last_seen = Some(time::OffsetDateTime::now_utc());
        assert_eq!(super::stale_label(&host), None);
    }

    #[test]
    fn smoke_copies_ssh_commands_without_using_the_system_clipboard() {
        let root = crate::support::Home::new();
        let command = crate::ssh::terminal::clipboard("lab").unwrap();
        super::copy_text(Some(root.path()), command, |_| panic!("system clipboard"));
        assert_eq!(
            std::fs::read_to_string(root.path().join("clipboard.txt")).unwrap(),
            "ssh lab"
        );
    }
}

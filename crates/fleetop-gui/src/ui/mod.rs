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

use crate::{app::Fleetop, model::Snapshot, peek::Part};
use gpui_kit::{assets::IconName, component::Icon, prelude::*, *};

use filter::Filter;
use theme::{Colors, dp, palette, scale};

/// The one line above the cards of a peek.
const SUMMARY_HEIGHT: f32 = 26.;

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

/// Makes a peek as tall as `content` needs without the `folding` part, in dp.
fn fit_peek(part: Part, content: Div, folding: f32, cx: &Context<Fleetop>) -> Div {
    let view = cx.entity();
    let measure = canvas(
        move |bounds, window, cx| {
            let height = f32::from(bounds.size.height) / scale(window) - folding;
            view.update(cx, |app, _| app.fit_peek(part, height, window));
        },
        |_, _, _, _| {},
    );
    // The canvas would miss the padding of the content itself.
    div()
        .relative()
        .child(content)
        .child(measure.absolute().inset_0())
}

impl Fleetop {
    fn filter(&self, cx: &App) -> Filter {
        if self.peek.tiled() {
            let mut filter = Filter::default();
            filter.cpu = self.layout.cpu_view();
            return filter;
        }
        let mut filter = Filter::new(&self.search.read(cx).value());
        if self.layout.cpu_view() {
            filter.cpu = true;
        } else if !self.layout.users_view {
            filter.criteria = self.filters.criteria.clone();
        }
        filter
    }

    /// The filters in effect. A peek ignores those of the main window.
    fn criteria(&self) -> &filter::Criteria {
        static NONE: std::sync::LazyLock<filter::Criteria> =
            std::sync::LazyLock::new(Default::default);
        if self.peek.tiled() {
            &NONE
        } else {
            &self.filters.criteria
        }
    }

    /// The cards that a peek and the main window have in common glide, but a search, a
    /// filter or the users view swaps them for others.
    pub(crate) fn fade_changed_grid(&mut self, cx: &App) {
        let users = self.layout.users_view && !self.layout.cpu_view();
        if self.filter(cx).active() || users || self.filters.open {
            self.motion.switched = Some(std::time::Instant::now());
        }
    }

    pub(crate) fn close_pages(&mut self, cx: &mut Context<Self>) {
        self.settings = None;
        if self.stats.open {
            self.toggle_stats(cx);
        }
    }

    /// How far the title bar is folded away: 1 in a peek.
    fn tile_progress(&self, window: &Window) -> f32 {
        if self.staged(window) {
            1. - self.peek.pose().travel
        } else {
            0.
        }
    }

    /// How solid the pages of the main window are.
    fn pages(&self, window: &Window) -> f32 {
        if self.staged(window) {
            self.peek.pose().pages
        } else {
            1.
        }
    }

    /// Reports the height of `part` of a peek, in dp.
    fn fit_peek(&mut self, part: Part, height: f32, window: &Window) {
        let height = px((SUMMARY_HEIGHT + height) * self.layout.scale.factor());
        if self.peek.fit(part, height) {
            window.request_animation_frame();
        }
    }
}

impl Render for Fleetop {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        if self.layout.incompatible.is_some() {
            if self.staged(window) {
                self.fit_peek(Part::Grid, 400., window);
            }
            return self.disconnected(window, cx);
        }
        self.animate_search(window, cx);
        let tile = self.tile_progress(window);
        let pages = self.pages(window);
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
        let staged = self.staged(window);
        if staged {
            self.peek.hangs = self.overlays.hang(window) || self.dialog.upgrade().is_some();
            // The note that could not be saved needs room to be resolved in.
            let page = match self.layout.pending_note {
                Some(_) => Some(400.),
                None if self.overlays.detail().is_none_or(|detail| detail.closing) => Some(0.),
                None => None,
            };
            if let Some(height) = page {
                self.fit_peek(Part::Page, height, window);
            }
        }
        let layer = self.detail_layer(width, window, cx);
        let covered = self.stats.open && pages == 1. && !self.peek.tiled();
        let page = |page: Div| {
            page.opacity(pages)
                .when(staged, |page| page.rounded_b(px(crate::peek::RADIUS)))
        };
        div()
            .capture_key_down(cx.listener(Self::capture_shortcut))
            .size_full()
            .flex()
            .flex_col()
            // The stage draws the background with its own rounded corners.
            .when(!staged, |root| root.bg(rgb(p.bg)))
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
                    .when(!covered, |root| {
                        root.child(self.dashboard(width, &filter, tile, window, cx))
                            .children(self.selection_bar(pages, cx))
                            .children(layer)
                    })
                    .when(self.stats.open && pages > 0., |root| {
                        let layer = div().absolute().inset_0().flex().flex_col();
                        let layer = layer.occlude().bg(rgb(p.bg));
                        root.child(page(layer).child(self.statistics(width, cx)))
                    })
                    .when(pages > 0., |root| {
                        root.children(self.settings_layer(cx).map(page))
                    }),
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

mod grid;
mod interaction;
pub(super) use interaction::CardTarget;
mod session;

use gpui_kit::{prelude::*, *};

use self::{grid::Grid, session::Session};
use super::{
    cards, find_host,
    glide::{Glide, Pos, Positions},
};
use crate::{
    app::Fleetop,
    model::Snapshot,
    settings::{Mode, Section},
    ui::{dp, scale},
};
use std::{cell::RefCell, rc::Rc, time::Instant};

#[derive(Default)]
pub(in crate::ui) struct Reorder {
    pub(super) scroll: ScrollHandle,
    grid: Rc<RefCell<Grid>>,
    positions: Positions,
    last: Option<Instant>,
    dt: f32,
    view: Option<(f32, Mode, bool, bool, f32)>,
    /// Scroll offsets of the main window and of the peek.
    offsets: [Pos; 2],
    /// Where the last frame was between the peek at 0 and the main window at 1.
    travel: f32,
    anchor: Option<(String, Pixels)>,
    press: Option<Session>,
    suppress_click: bool,
    hidden: std::collections::HashSet<String>,
}

impl Reorder {
    fn drag(&self) -> Option<&Session> {
        self.press.as_ref().filter(|p| p.active())
    }
    pub(in crate::ui) fn dragging(&self) -> bool {
        self.drag().is_some()
    }
    pub(super) fn expanded(&self, group: &str) -> bool {
        self.drag().is_some_and(|p| p.expanded(group))
    }
    /// Moves between the scroll offsets of both windows, which scroll on their own.
    fn fly(&mut self, travel: f32) -> bool {
        let flying = travel != self.travel;
        self.travel = travel;
        let [main, peek] = &mut self.offsets;
        if flying {
            self.scroll.set_offset(*peek + (*main - *peek) * travel);
        } else if travel == 0. {
            *peek = self.scroll.offset();
        }
        flying
    }
    pub(super) fn measure(&self, group: String) -> impl IntoElement {
        let grid = self.grid.clone();
        canvas(
            move |bounds, _, _| grid.borrow_mut().groups.push((group, bounds)),
            |_, _, _, _| {},
        )
        .absolute()
        .inset_0()
    }
    pub(super) fn glide(
        &self,
        host: &Snapshot,
        focus: FocusHandle,
        child: impl FnOnce() -> AnyElement,
    ) -> Glide {
        let grid = self.grid.clone();
        let gap = self
            .drag()
            .filter(|p| host.failure.is_none() && p.alias == host.alias);
        let element = match gap {
            Some(p) => div()
                .flex_none()
                .w(p.bounds.size.width)
                .h(p.bounds.size.height)
                .into_any_element(),
            None => child(),
        };
        Glide {
            focus,
            alias: host.alias.clone(),
            child: Some(element),
            record: Box::new(move |alias, bounds| {
                grid.borrow_mut().cards.push((alias.to_owned(), bounds))
            }),
            positions: self.positions.clone(),
            dt: self.dt,
            gap: gap.is_some(),
        }
    }
    pub(super) fn preview<'a>(
        &self,
        section: &Section,
        hosts: &mut Vec<&'a Snapshot>,
        sections: &'a [Section],
    ) {
        if let Some(drag) = self.drag() {
            drag.preview(&section.name, hosts, sections);
        }
    }
    fn aim(&mut self, pointer: Pos, scroll_delta: Pos) {
        let Some(p) = &mut self.press else { return };
        let grid = self.grid.borrow();
        let inside = self.scroll.bounds().contains(&pointer);
        p.aim(
            pointer,
            inside.then_some(&*grid),
            scroll_delta,
            Instant::now(),
        );
    }
}

impl Fleetop {
    /// A peek starts at the first card, but `flying` there from the main window takes the
    /// scrolled cards along.
    pub(crate) fn start_peek(&mut self, flying: bool) {
        let state = &mut self.motion.reorder;
        state.offsets = [state.scroll.offset(), Pos::default()];
        state.travel = if flying { 1. } else { 0. };
        if !flying {
            state.scroll.set_offset(Pos::default());
        }
    }

    pub(crate) fn end_peek(&mut self) {
        let state = &mut self.motion.reorder;
        // At the main window it may have been scrolled since.
        if state.travel < 1. {
            state.travel = 1.;
            state.scroll.set_offset(state.offsets[0]);
        }
    }

    pub(in crate::ui) fn reorder_frame(
        &mut self,
        width: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let searching = self.filter(cx).active();
        // The stage is never active, but the main window may be dragging meanwhile.
        if searching || !(window.is_window_active() || self.staged(window)) {
            self.finish_drag(false, cx);
        }
        let staged = self.staged(window);
        let travel = 1. - self.tile_progress(window);
        let reflows = self.peek.reflows();
        let state = &mut self.motion.reorder;
        let flying = staged && state.fly(travel);
        let now = Instant::now();
        state.dt = state
            .last
            .replace(now)
            .map_or(0., |t| (now - t).as_secs_f32().min(0.032));
        if let Some(drag) = state.drag() {
            let pointer = drag.pointer();
            let viewport = state.scroll.bounds();
            let edge = 48. * scale(window);
            let speed = |distance: Pixels| (1. - f32::from(distance) / edge).clamp(0., 1.).powi(2);
            let velocity =
                speed(pointer.y - viewport.origin.y) - speed(viewport.bottom() - pointer.y);
            let old = state.scroll.offset();
            let y = (old.y + px(velocity * state.dt * 1100.))
                .clamp(-state.scroll.max_offset().y, px(0.));
            if y != old.y {
                state.scroll.set_offset(point(old.x, y));
                state.aim(pointer, point(px(0.), y - old.y));
            }
            window.request_animation_frame();
        }
        if let Some(p) = &mut state.press {
            p.dwell(self.sessions.sections(), &mut self.motion.fold, now);
        }
        // Resource cards reflow at different widths and heights. Anchor to the
        // first visible server across that layout pass, not the old pixel offset.
        if let Some((alias, y)) = state.anchor.take()
            && let Some((_, bounds)) = state.grid.borrow().cards.iter().find(|(a, _)| *a == alias)
        {
            let old = state.scroll.offset();
            state.scroll.set_offset(point(
                old.x,
                (old.y + y - bounds.origin.y).clamp(-state.scroll.max_offset().y, px(0.)),
            ));
        }
        if state.view.is_some_and(|(_, mode, _, cpu, _)| {
            cpu != self.layout.cpu_view() || mode != self.layout.mode
        }) && state.scroll.offset().y < px(0.)
        {
            let viewport = state.scroll.bounds();
            state.anchor = state
                .grid
                .borrow()
                .cards
                .iter()
                .find(|(_, b)| viewport.intersects(b))
                .map(|(alias, b)| (alias.clone(), b.origin.y.max(viewport.origin.y)));
            window.request_animation_frame();
        }
        let view = (
            width,
            self.layout.mode,
            searching,
            self.layout.cpu_view(),
            travel,
        );
        // In flight the cards stick to the folding rows around them, and only glide to
        // other columns.
        if state.view.replace(view) != Some(view) && !(flying && reflows) {
            state.positions.retain(|_| false);
        } else {
            let previous = state.grid.borrow();
            state.positions.retain(|key| {
                previous.cards.iter().any(|(alias, _)| alias == key)
                    || state.hidden.contains(key)
                    || state.drag().is_some_and(|d| d.alias == key)
            });
        }
        state.hidden.clone_from(&self.layout.hidden);
        state.grid = Rc::default();
    }

    pub(in crate::ui) fn finish_drag(&mut self, commit: bool, cx: &mut Context<Self>) -> bool {
        let state = &mut self.motion.reorder;
        let Some(p) = state.end_press(commit) else {
            return false;
        };
        state
            .positions
            .land(p.alias.clone(), p.origin() - state.scroll.offset());
        if let Some(change) = p.finish(commit, self.sessions.sections(), &mut self.motion.fold) {
            self.edit_layout(|layout| change.apply(layout), cx);
        }
        cx.notify();
        true
    }

    pub(in crate::ui) fn drag_layer(&self, width: f32, cx: &Context<Self>) -> impl IntoElement {
        let moved = cx.listener(|app, e: &MouseMoveEvent, _, cx| {
            let state = &mut app.motion.reorder;
            if state
                .press
                .as_ref()
                .is_some_and(|p| p.pointer() != e.position)
            {
                state.aim(e.position, Pos::default());
                if state.dragging() {
                    cx.notify();
                }
            }
        });
        let released = cx.listener(|app, e: &MouseUpEvent, _, cx| {
            if e.button != MouseButton::Left {
                return;
            }
            // Re-aiming against the reflowed preview could drop elsewhere than shown.
            let state = &mut app.motion.reorder;
            if state.drag().is_some_and(|p| p.pointer() != e.position) {
                state.aim(e.position, Pos::default());
            }
            if app.finish_drag(true, cx) {
                cx.stop_propagation();
            }
        });
        let listeners = canvas(
            |_, _, _| (),
            move |_, _, window, _| {
                window.on_mouse_event(move |e: &MouseMoveEvent, phase, w, cx| {
                    if phase == DispatchPhase::Capture {
                        moved(e, w, cx)
                    }
                });
                window.on_mouse_event(move |e: &MouseUpEvent, phase, w, cx| {
                    if phase == DispatchPhase::Capture {
                        released(e, w, cx)
                    }
                });
            },
        )
        .absolute();
        let floating = self.motion.reorder.drag().and_then(|drag| {
            let host = find_host(self.sessions.sections(), &drag.alias)?;
            let origin = drag.origin();
            let count = drag.moving_count();
            let p = crate::ui::palette(cx);
            Some(
                div()
                    .absolute()
                    .left(origin.x)
                    .top(origin.y)
                    .w(drag.bounds.size.width * 1.02)
                    .h(drag.bounds.size.height * 1.02)
                    .rounded(dp(14.))
                    .shadow_lg()
                    .opacity(0.95)
                    .id("floating-host")
                    .flex()
                    .flex_col()
                    .child(cards::floating(host, super::cards_width(width), self, cx))
                    .when(count > 1, |card| {
                        card.child(
                            div()
                                .absolute()
                                .top(dp(-9.))
                                .right(dp(-9.))
                                .min_w(dp(22.))
                                .h(dp(22.))
                                .px(dp(6.))
                                .rounded_full()
                                .flex()
                                .items_center()
                                .justify_center()
                                .bg(rgb(p.selected))
                                .text_color(rgb(p.ink))
                                .text_size(dp(12.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(count.to_string()),
                        )
                    }),
            )
        });
        div()
            .absolute()
            .inset_0()
            .child(listeners)
            .when_some(floating, |layer, card| {
                layer.child(card).child(
                    div()
                        .absolute()
                        .inset_0()
                        .occlude()
                        .cursor(CursorStyle::ClosedHand),
                )
            })
    }
}

use gpui_kit::{prelude::*, *};

use super::{
    Fold,
    glide::{Glide, Pos, Positions},
    host_card,
};
use crate::{
    app::Fleetop,
    model::Snapshot,
    settings::{Mode, Section, UNREACHABLE},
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
    view: Option<(f32, Mode, bool)>,
    press: Option<Press>,
    suppress_click: bool,
    hidden: std::collections::HashSet<String>,
}

struct Press {
    alias: String,
    start: Pos,
    pointer: Pos,
    bounds: Bounds<Pixels>,
    active: bool,
    destination: Option<Slot>,
    hover: Instant,
    expanded: Option<String>,
}

impl Press {
    fn target(&self, grid: &Grid, scroll_delta: Pos) -> Option<Slot> {
        // The 2% lift around the grab point is visual only.
        let origin = self.bounds.origin + (self.pointer - self.start) - scroll_delta;
        grid.slot(Bounds::new(origin, self.bounds.size), &self.alias)
    }

    fn origin(&self) -> Pos {
        self.bounds.origin + (self.pointer - self.start) - (self.start - self.bounds.origin) * 0.02
    }
}

impl Reorder {
    fn drag(&self) -> Option<&Press> {
        self.press.as_ref().filter(|p| p.active)
    }
    pub(super) fn dragging(&self) -> bool {
        self.drag().is_some()
    }
    pub(super) fn expanded(&self, group: &str) -> bool {
        self.drag().and_then(|p| p.expanded.as_deref()) == Some(group)
    }
    pub(super) fn accepts_click(&self) -> bool {
        !self.suppress_click
    }
    pub(super) fn press(
        &mut self,
        alias: &str,
        pointer: Pos,
        bounds: Bounds<Pixels>,
        draggable: bool,
    ) {
        self.suppress_click = false;
        if !draggable {
            return;
        }
        let alias = alias.to_owned();
        self.press = Some(Press {
            alias,
            start: pointer,
            pointer,
            bounds,
            active: false,
            destination: None,
            hover: Instant::now(),
            expanded: None,
        });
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
    pub(super) fn glide(&self, host: &Snapshot, child: impl FnOnce() -> AnyElement) -> Glide {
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
        let Some(drag) = self.drag() else { return };
        let Some(slot) = &drag.destination else {
            return;
        };
        // Don't move a collapsed header out from under the pointer during the dwell.
        if !self.expanded(&slot.group)
            && sections.iter().any(|s| s.name == slot.group && s.collapsed)
        {
            return;
        }
        let Some(host) = find_host(sections, &drag.alias).filter(|h| h.failure.is_none()) else {
            return;
        };
        hosts.retain(|h| h.alias != drag.alias);
        if section.name == slot.group {
            let index = hosts
                .iter()
                .position(|h| Some(h.alias.as_str()) == slot.before.as_deref())
                .unwrap_or(hosts.len());
            hosts.insert(index, host);
        }
    }
    fn aim(&mut self, pointer: Pos, scroll_delta: Pos) {
        let Some(p) = &mut self.press else { return };
        if !p.active && (pointer - p.start).magnitude() < 4. {
            return;
        }
        self.suppress_click = true;
        p.active = true;
        p.pointer = pointer;
        let slot = self
            .scroll
            .bounds()
            .contains(&pointer)
            .then(|| p.target(&self.grid.borrow(), scroll_delta))
            .flatten();
        if p.destination.as_ref().map(|s| &s.group) != slot.as_ref().map(|s| &s.group) {
            p.hover = Instant::now();
        }
        p.destination = slot;
    }
}

pub(super) fn find_host<'a>(sections: &'a [Section], alias: &str) -> Option<&'a Snapshot> {
    sections
        .iter()
        .flat_map(|s| &s.hosts)
        .find(|h| h.alias == alias)
}

impl Fold {
    fn close(fold: &mut Option<Self>, group: String) {
        let previous = fold.take().filter(|f| f.group == group);
        let from = previous.as_ref().map_or(1., |f| f.fraction(false));
        *fold = Some(Self {
            group,
            height: previous.map(|f| f.height).unwrap_or_default(),
            started: Instant::now(),
            from,
        });
    }
}

impl Fleetop {
    pub(in crate::ui) fn reorder_frame(
        &mut self,
        width: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let searching = !self.search.read(cx).value().is_empty();
        if searching || !window.is_window_active() {
            self.finish_drag(false, cx);
        }
        let state = &mut self.motion.reorder;
        let now = Instant::now();
        state.dt = state
            .last
            .replace(now)
            .map_or(0., |t| (now - t).as_secs_f32().min(0.032));
        if let Some(drag) = state.drag() {
            let pointer = drag.pointer;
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
        if let Some(p) = state.press.as_mut().filter(|p| p.active) {
            let hovered = p.destination.as_ref().map(|s| &s.group);
            if p.expanded.as_ref() != hovered {
                if let Some(group) = p.expanded.take() {
                    Fold::close(&mut self.motion.fold, group);
                }
                if let Some(group) = hovered
                    && p.hover.elapsed().as_secs_f32() >= 0.5
                    && self
                        .sessions
                        .sections()
                        .iter()
                        .any(|s| s.name == *group && s.collapsed)
                {
                    p.expanded = Some(group.clone());
                    self.motion.fold = Some(Fold {
                        group: group.clone(),
                        height: Default::default(),
                        started: now,
                        from: 0.,
                    });
                }
            }
        }
        let view = (width, self.layout.mode, searching);
        if state.view.replace(view) != Some(view) {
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
        let Some(p) = state.press.take().filter(|p| p.active) else {
            return false;
        };
        state
            .positions
            .land(p.alias.clone(), p.origin() - state.scroll.offset());
        let slot = p.destination.filter(|_| commit);
        let keep_open = p
            .expanded
            .as_ref()
            .is_some_and(|g| slot.as_ref().is_some_and(|s| &s.group == g));
        if !keep_open && let Some(group) = p.expanded {
            Fold::close(&mut self.motion.fold, group);
        }
        if let Some(slot) = slot {
            let target = self
                .sessions
                .sections()
                .iter()
                .find(|s| s.name == slot.group);
            let expand = target.is_some_and(|s| s.collapsed);
            let unchanged = target.is_some_and(|s| {
                s.hosts
                    .iter()
                    .position(|h| h.alias == p.alias)
                    .is_some_and(|i| s.hosts.get(i + 1).map(|h| &h.alias) == slot.before.as_ref())
            });
            if !unchanged || expand {
                self.edit_layout(
                    |layout| {
                        if expand {
                            layout.toggle(&slot.group);
                        }
                        layout.place_before(&p.alias, &slot.group, slot.before.as_deref());
                    },
                    cx,
                );
            }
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
                .is_some_and(|p| p.pointer != e.position)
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
            let state = &mut app.motion.reorder;
            if state.dragging() {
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
                    .child(host_card::card(
                        host,
                        super::cards_width(width),
                        host_card::Placement::Floating,
                        self,
                        cx,
                    )),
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

#[derive(Default)]
struct Grid {
    groups: Vec<(String, Bounds<Pixels>)>,
    cards: Vec<(String, Bounds<Pixels>)>,
}

#[derive(Clone, PartialEq)]
struct Slot {
    group: String,
    before: Option<String>,
}

impl Grid {
    fn slot(&self, floating: Bounds<Pixels>, dragged: &str) -> Option<Slot> {
        let center = floating.center();
        let (group, area) = self
            .groups
            .iter()
            .find(|(_, area)| area.contains(&center))?;
        if group == UNREACHABLE {
            return None;
        }
        let mut before = None;
        if center.y >= area.origin.y + px(30.) {
            let gap = self
                .cards
                .iter()
                .find(|(alias, rect)| alias == dragged && area.contains(&rect.center()))
                .map(|(_, rect)| rect);
            let mut over_gap = false;
            let rows = self
                .cards
                .chunk_by(|(_, a), (_, b)| a.origin.y == b.origin.y);
            'rows: for row in rows {
                for (alias, rect) in row {
                    if !area.contains(&rect.center()) {
                        continue;
                    }
                    if alias == dragged {
                        over_gap = rect.contains(&center);
                        continue;
                    }
                    // Single-card rows swap when the leading edge crosses halfway.
                    // After a swap the opposite edge must cross back.
                    let insert = if let Some(gap) = gap
                        && row.len() == 1
                    {
                        let edge = if rect.origin.y < gap.origin.y {
                            floating.origin.y
                        } else {
                            floating.bottom()
                        };
                        edge < rect.center().y
                    } else {
                        // In the gap's row, swap once half the neighbor is covered.
                        let x = match gap {
                            Some(g)
                                if g.origin.y == rect.origin.y && rect.origin.x < g.origin.x =>
                            {
                                floating.origin.x
                            }
                            Some(g) if g.origin.y == rect.origin.y => floating.right(),
                            _ => center.x,
                        };
                        over_gap
                            || center.y < rect.origin.y
                            || (center.y <= rect.bottom() && x < rect.center().x)
                    };
                    if insert {
                        before = Some(alias.clone());
                        break 'rows;
                    }
                }
            }
        }
        Some(Slot {
            group: group.clone(),
            before,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{Bounds, Grid, point, px, size};
    #[test]
    fn horizontal_swap_depends_on_overlap_not_grab_point() {
        let card = |x| Bounds::new(point(px(x), px(40.)), size(px(300.), px(100.)));
        let mut state = super::Reorder::default();
        let grid = Grid {
            groups: vec![(
                "Lab".into(),
                Bounds::new(point(px(0.), px(0.)), size(px(620.), px(160.))),
            )],
            cards: vec![("11".into(), card(0.)), ("12".into(), card(312.))],
        };
        for (x, y) in [(60., 25.), (270., 75.)] {
            let grab = point(px(x), px(y));
            state.press("12", card(312.).origin + grab, card(312.), true);
            let press = state.press.as_mut().unwrap();
            for (left, before) in [(210., None), (90., Some("11")), (2., Some("11"))] {
                press.pointer = card(left).origin + grab;
                let slot = press.target(&grid, Default::default()).unwrap();
                assert_eq!(slot.before.as_deref(), before, "grab={x}, left={left}");
            }
        }
    }

    #[test]
    fn dragging_up_from_the_right_moves_a_wide_card_down() {
        let row = |y| Bounds::new(point(px(0.), px(y)), size(px(1200.), px(200.)));
        let grid = Grid {
            groups: vec![(
                "Training".into(),
                Bounds::new(point(px(0.), px(0.)), size(px(1400.), px(480.))),
            )],
            cards: vec![("lab-02".into(), row(40.)), ("lab-09".into(), row(252.))],
        };
        for (x, y) in [(100., 145.), (1100., 145.), (1100., 320.)] {
            let mut state = super::Reorder::default();
            state.press("lab-09", point(px(x), px(y + 122.)), row(252.), true);
            let press = state.press.as_mut().unwrap();
            press.pointer = point(px(x), px(y));
            let slot = press.target(&grid, Default::default()).unwrap();
            assert_eq!(slot.before.as_deref(), Some("lab-02"));
        }
        let mut swapped = grid;
        swapped.cards[0].0 = "lab-09".into();
        swapped.cards[1].0 = "lab-02".into();
        let slot = |top| swapped.slot(row(top), "lab-09").unwrap().before;
        assert_eq!(slot(130.).as_deref(), Some("lab-02"));
        assert_eq!(slot(160.), None);
    }

    #[test]
    fn drop_uses_card_center_across_wrapped_rows_and_rejects_offline() {
        let mut grid = Grid::default();
        let rect = |x, y, w, h| Bounds::new(point(px(x), px(y)), size(px(w), px(h)));
        grid.groups.push(("Lab".into(), rect(0., 0., 300., 240.)));
        grid.groups
            .push(("Unreachable".into(), rect(0., 250., 300., 100.)));
        for (alias, x, y) in [("a", 0., 40.), ("b", 150., 40.), ("c", 0., 140.)] {
            grid.cards.push((alias.into(), rect(x, y, 140., 90.)));
        }
        let slot = |x: f32, y: f32| {
            grid.slot(rect(x - 70., y - 45., 140., 90.), "drag")
                .map(|s| s.before)
        };
        assert_eq!(slot(160., 80.), Some(Some("b".into())));
        assert_eq!(slot(240., 80.), Some(Some("c".into())));
        assert_eq!(slot(120., 180.), Some(None));
        assert_eq!(slot(5., 300.), None);
    }
}

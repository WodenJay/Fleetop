use gpui_kit::*;

pub(super) type Pos = Point<Pixels>;

struct Spring {
    position: Pos,
    velocity: Pos,
    landing: bool,
}

impl Spring {
    fn at(position: Pos) -> Self {
        Self {
            position,
            velocity: Pos::default(),
            landing: false,
        }
    }

    fn advance(&mut self, target: Pos, dt: f32) {
        // Exact critically damped solution, independent of frame rate.
        let decay = (-40. * dt).exp();
        let delta = self.position - target;
        let slope = self.velocity + delta * 40.;
        self.position = target + (delta + slope * dt) * decay;
        self.velocity = (self.velocity - slope * (40. * dt)) * decay;
        // A closer target can lie inside the stopping distance of the old velocity.
        if f32::from(delta.x) * f32::from(self.position.x - target.x) < 0. {
            self.position.x = target.x;
            self.velocity.x = px(0.);
        }
        if f32::from(delta.y) * f32::from(self.position.y - target.y) < 0. {
            self.position.y = target.y;
            self.velocity.y = px(0.);
        }
    }
}

use std::{cell::RefCell, collections::HashMap, rc::Rc};

#[derive(Default, Clone)]
pub(super) struct Positions(Rc<RefCell<HashMap<String, Spring>>>);

impl Positions {
    pub(super) fn land(&self, alias: String, position: Pos) {
        self.0.borrow_mut().insert(
            alias,
            Spring {
                landing: true,
                ..Spring::at(position)
            },
        );
    }

    pub(super) fn retain(&self, keep: impl Fn(&str) -> bool) {
        self.0.borrow_mut().retain(|key, _| keep(key));
    }
}

type RecordBounds = Box<dyn Fn(&str, Bounds<Pixels>)>;

// A focused action or its popup must remain mounted through scroll and reflow.
// Track their common ancestor without introducing another tab stop.
pub(super) fn card_focus(alias: &str, window: &mut Window, cx: &App) -> FocusHandle {
    window.with_global_id(alias.to_owned().into(), |id, window| {
        window.with_element_state(id, |focus: Option<FocusHandle>, _| {
            let focus = focus.unwrap_or_else(|| cx.focus_handle());
            (focus.clone(), focus)
        })
    })
}

// Keep the child's flex/grid layout; translate only its painting and hitboxes.
pub(super) struct Glide {
    pub focus: FocusHandle,
    pub alias: String,
    pub child: Option<AnyElement>,
    pub record: RecordBounds,
    pub positions: Positions,
    pub dt: f32,
    pub gap: bool,
}

impl Element for Glide {
    type RequestLayoutState = ();
    type PrepaintState = ();
    fn id(&self) -> Option<ElementId> {
        None
    }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }
    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.child.as_mut().unwrap().request_layout(window, cx), ())
    }
    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        window.set_focus_handle(&self.focus, cx);
        (self.record)(&self.alias, bounds);
        if self.gap {
            return;
        }
        let target = bounds.origin - window.element_offset();
        let mut positions = self.positions.0.borrow_mut();
        let spring = positions
            .entry(self.alias.clone())
            .or_insert_with(|| Spring::at(target));
        spring.advance(target, self.dt);
        let mut offset = spring.position - target;
        if offset.magnitude() < 0.25 && spring.velocity.magnitude() < 8. {
            *spring = Spring::at(target);
            offset = Pos::default();
        } else {
            window.request_animation_frame();
        }
        if spring.landing {
            // Stay above the dashboard clip while returning from the title bar.
            window.defer_draw(
                self.child.take().unwrap(),
                window.element_offset() + offset,
                1,
                None,
            );
        } else {
            window.with_element_offset(offset, |w| self.child.as_mut().unwrap().prepaint(w, cx));
        }
    }
    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        if self.gap {
            let p = crate::ui::palette(cx);
            window.paint_quad(quad(
                bounds,
                px(12.),
                rgb(p.highlight).opacity(0.45),
                px(1.),
                rgb(p.muted),
                BorderStyle::Dashed,
            ));
        } else if let Some(child) = &mut self.child {
            child.paint(window, cx);
        }
    }
}

#[cfg(test)]
#[core::prelude::v1::test]
fn spring_keeps_momentum_on_reversal_then_settles_without_bounce() {
    let mut spring = Spring::at(Pos::default());
    let far = point(px(200.), px(80.));
    spring.advance(far, 0.04);
    let midway = spring.position;
    assert!(midway.x > px(0.) && midway.x < far.x);
    spring.advance(Pos::default(), 0.005);
    assert!(spring.position.x > midway.x);
    for _ in 0..20 {
        spring.advance(Pos::default(), 0.01);
        assert!(spring.position.y >= px(0.));
    }
    assert!(spring.position.x < px(1.));
}

#[cfg(test)]
#[core::prelude::v1::test]
fn nearer_target_stops_a_fast_card_at_the_slot() {
    let mut spring = Spring::at(Pos::default());
    spring.advance(point(px(400.), px(0.)), 0.025);
    spring.advance(point(px(125.), px(0.)), 0.016);
    assert_eq!(spring.position.x, px(125.));
}

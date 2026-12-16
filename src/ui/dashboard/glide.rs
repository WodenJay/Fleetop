use gpui_kit::*;

pub(super) type Pos = Point<Pixels>;

struct Spring {
    position: Pos,
    velocity: Pos,
}

impl Spring {
    fn at(position: Pos) -> Self {
        Self {
            position,
            velocity: Pos::default(),
        }
    }

    fn advance(&mut self, target: Pos, dt: f32) {
        // Exact critically damped solution, independent of frame rate.
        let decay = (-40. * dt).exp();
        let delta = self.position - target;
        let slope = self.velocity + delta * 40.;
        self.position = target + (delta + slope * dt) * decay;
        self.velocity = (self.velocity - slope * (40. * dt)) * decay;
    }
}

use super::reorder::Grid;
use std::{cell::RefCell, collections::HashMap, rc::Rc};

#[derive(Default, Clone)]
pub(super) struct Positions(Rc<RefCell<HashMap<String, Spring>>>);

impl Positions {
    pub(super) fn land(&self, alias: String, position: Pos) {
        self.0.borrow_mut().insert(alias, Spring::at(position));
    }

    pub(super) fn retain(&self, keep: impl Fn(&str) -> bool) {
        self.0.borrow_mut().retain(|key, _| keep(key));
    }
}

// Delegate layout unchanged: even a dashed slot gets the live card's flex/grid size.
pub(super) struct Glide {
    pub alias: String,
    pub child: AnyElement,
    pub grid: Rc<RefCell<Grid>>,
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
        (self.child.request_layout(window, cx), ())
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
        self.grid
            .borrow_mut()
            .cards
            .push((self.alias.clone(), bounds));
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
        window.with_element_offset(offset, |w| self.child.prepaint(w, cx));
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
        } else {
            self.child.paint(window, cx);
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

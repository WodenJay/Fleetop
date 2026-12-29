use super::palette;
use crate::{
    app::Fleetop,
    peek::{RADIUS, SHADOW_BLUR, SHADOW_DROP},
};
use gpui_kit::{prelude::*, *};

/// The transparent window that animates the live app without resizing anything native.
pub struct Stage(pub Entity<Fleetop>);

impl Render for Stage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let stage = div().size_full();
        let Some((placement, pose)) = self.0.update(cx, |app, cx| app.peek.tick(window, cx)) else {
            return stage;
        };
        if self.0.read(cx).peek.moving() {
            window.request_animation_frame();
        }
        let bounds = placement.bounds;
        let size = bounds.size;
        // The spanning stage may have inherited either display's DPI.
        let zoom = placement.zoom;
        window.set_rem_size(component::Theme::global(cx).font_size * zoom);
        // Breakpoints are in dp, as in the app.
        let width = f32::from(size.width) / super::scale(window);
        let shape = pose.shape(size);
        let left = bounds.left() + (size.width - px(shape.width)) / 2.;
        let tile = pose.tile_opacity();
        let p = palette(cx);
        let shadow = BoxShadow::new(
            px(0.),
            px(SHADOW_DROP * zoom),
            black().opacity(0.55 * shape.shadow),
        )
        .blur_radius(px(SHADOW_BLUR * zoom));
        div()
            .absolute()
            .left_0()
            .right_0()
            .bottom_0()
            .top(placement.clip_top)
            .overflow_hidden()
            .child(
                div()
                    .absolute()
                    .left(left)
                    .top(bounds.top() - placement.clip_top + px(shape.top * zoom))
                    .w(px(shape.width))
                    .h(px(shape.height))
                    .opacity(shape.opacity * tile)
                    .rounded(px(RADIUS * zoom))
                    .bg(rgb(p.bg))
                    .shadow(vec![shadow])
                    .overflow_hidden()
                    .children(self.0.read(cx).titlebar_fill(width, window).map(
                        |(height, opacity)| {
                            div()
                                .absolute()
                                .left_0()
                                .right_0()
                                .top_0()
                                .h(height)
                                .opacity(opacity)
                                .rounded_t(px(RADIUS * zoom))
                                .bg(rgb(p.title))
                        },
                    ))
                    .child(Content {
                        app: self.0.clone().into_any_element(),
                        size,
                    }),
            )
            .when_some(placement.logo, |stage, logo| {
                stage.child(
                    img(super::titlebar::LOGO.clone())
                        .absolute()
                        .left(logo.left())
                        .top(logo.top() - placement.clip_top)
                        .size(logo.size.width)
                        .opacity(shape.opacity * (1. - tile)),
                )
            })
    }
}

struct Content {
    app: AnyElement,
    size: Size<Pixels>,
}

impl Element for Content {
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
        let style = Style {
            size: size(relative(1.).into(), relative(1.).into()),
            ..Style::default()
        };
        (window.request_layout(style, [], cx), ())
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
        // An element offset moves the app without moving its layout, which would
        // set off the glide of every card.
        let left = bounds.center().x - self.size.width / 2.;
        self.app.prepaint_as_root(
            point(left, bounds.top()),
            self.size.map(AvailableSpace::Definite),
            window,
            cx,
        );
    }
    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.app.paint(window, cx);
    }
}

impl Fleetop {
    /// Releasing the shortcut ends the peek for the mouse too: nothing in the stage may
    /// wait for a button that now goes up elsewhere.
    pub(crate) fn let_go(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_drag(false, cx);
        cx.stop_active_drag(window);
        // An open menu or select has the focus, and closes on this.
        window.dispatch_action(Box::new(base::actions::Cancel), cx);
    }
}

//! Hold to peek: holding the shortcut springs the app out of the top of the screen.
//!
//! It plays in a window of its own, the stage. That one is transparent, never takes
//! the focus and takes over the live app from the main window. Once
//! the box rests open, the mouse works inside it; the rest of the stage passes the
//! pointer on.
//!
//! A peek is always a tile. Between it and the main window the stage plays the flight,
//! looking exactly like the main window at that end of it.

mod gesture;
mod jelly;
pub mod native;
mod spring;

use crate::{
    app::{Fleetop, window::Placement},
    settings::ShortcutMode,
};
pub use gesture::Release;
use gesture::{FLIGHT, Gesture, Press, Settled};
use global_hotkey::hotkey::Modifiers;
use gpui_kit::{component::TitleBar, *};
use jelly::{Frame, Placement as Drawn};
pub use jelly::{Pose, RADIUS, SHADOW_BLUR, SHADOW_DROP};
use native::{Native, Screen};
use spring::Spring;
use std::time::{Duration, Instant};

pub enum Event {
    Connect,
    Press,
    Release(Release),
    /// The animation may have arrived at its end.
    Settle,
    /// The main window cannot close, because it holds a note that was not saved.
    Stay,
    /// The preferences may have turned peeking on or off.
    Configure,
}

/// The content of a peek is as tall as the taller one.
#[derive(Clone, Copy)]
pub enum Part {
    Grid,
    Page,
}

#[derive(Default)]
pub struct Peek {
    /// Queues an event for `handle`, which makes native changes one after another.
    send: Option<Box<dyn Fn(Event)>>,
    gesture: Gesture,
    stage: Option<(AnyWindowHandle, Native)>,
    frame: Option<Frame>,
    /// Share of the tallest height. Unknown until the content was laid out once.
    height: Option<Spring>,
    /// What each `Part` of the content needs.
    parts: [Pixels; 2],
    tiled: bool,
    /// Whether something hangs from the content that may reach below it.
    pub hangs: bool,
    handoff: Option<AnyWindowHandle>,
    last_tick: Option<Instant>,
    /// Tracks pointer input and whether the modifiers stayed down for Keep peek.
    watch: Option<Task<()>>,
}

impl Peek {
    fn send(&self, event: Event) {
        if let Some(send) = &self.send {
            send(event);
        }
    }

    pub fn configure(&self) {
        self.send(Event::Configure);
    }

    pub fn connect(&self) {
        self.send(Event::Connect);
    }

    fn reset(&mut self) {
        self.watch = None;
        self.handoff = None;
        self.gesture = Gesture::default();
    }

    pub fn moving(&self) -> bool {
        self.gesture.moving() || self.height.is_some_and(|height| height.moving())
    }

    pub fn pose(&self) -> Pose {
        self.gesture.pose()
    }

    /// Whether the app shows only what belongs in a peek, not what is open in the main
    /// window.
    pub fn tiled(&self) -> bool {
        self.tiled
    }

    /// Whether the cards wrap differently at the two ends of a flight.
    pub fn reflows(&self) -> bool {
        self.frame.is_some_and(|frame| frame.reflows())
    }

    pub fn showing(&self) -> bool {
        self.frame.is_some()
    }

    /// Follows the height of the content, in logical pixels of the peek's screen.
    /// Returns whether that takes another frame.
    pub fn fit(&mut self, part: Part, height: Pixels) -> bool {
        self.parts[part as usize] = height;
        let [grid, page] = self.parts;
        // The first height must be the final one, but the grid is laid out last.
        let Some(frame) = self.frame.filter(|_| self.tiled && grid > px(0.)) else {
            return false;
        };
        let tallest = grid.max(page);
        let share = frame.share(tallest);
        let first = self.height.is_none();
        let height = self.height.get_or_insert_with(|| Spring::resting(share));
        height.aim(share);
        first || height.moving()
    }

    /// Where the stage takes the pointer: nowhere while the box springs.
    fn input(&self) -> Option<(Native, Option<Bounds<DevicePixels>>)> {
        let (_, native) = self.stage.clone()?;
        let resting = self.gesture.held() && !self.gesture.moving();
        let area = |frame: Frame| {
            if self.hangs {
                frame.reach()
            } else {
                frame.hit()
            }
        };
        Some((native, self.frame.filter(|_| resting).map(area)))
    }

    /// Advances the animation by the time since the last drawn frame.
    pub fn tick(&mut self, window: &Window, cx: &mut Context<Fleetop>) -> Option<(Drawn, Pose)> {
        self.frame?;
        // Wait until this first frame is presented so the desktop never flashes through.
        if let Some(main) = self.handoff {
            let view = cx.entity();
            cx.defer(move |cx| {
                let _ = main.update(cx, |_, window, cx| {
                    view.update(cx, |app, cx| {
                        if app.peek.handoff != Some(main) {
                            return;
                        }
                        if app.handoff_to_peek(window, cx) {
                            app.peek.handoff = None;
                            app.sync_peek_content(cx);
                        } else {
                            app.peek.send(Event::Stay);
                        }
                    });
                });
            });
        }
        let now = Instant::now();
        // Without a height the box would set off toward the tallest one.
        let waits = self.gesture.held() && self.height.is_none();
        if self.moving() && !waits {
            let elapsed = self.last_tick.map_or(Duration::ZERO, |last| now - last);
            let elapsed = elapsed.min(Duration::from_millis(50));
            if self.gesture.moving() {
                self.gesture.advance(elapsed);
                if !self.gesture.moving() {
                    self.send(Event::Settle);
                }
            }
            if let Some(height) = &mut self.height {
                height.advance(elapsed.as_secs_f32(), FLIGHT);
            }
        }
        let frame = self.frame.as_mut()?;
        if let Some(height) = &self.height {
            frame.resize(height.at());
        }
        let frame = *frame;
        self.last_tick = (self.moving() && !waits).then_some(now);
        let pose = self.gesture.pose();
        Some((frame.layout(pose, desktop_scale(window)), pose))
    }
}

// AppKit already uses points for desktop coordinates.
fn desktop_scale(window: &Window) -> f32 {
    if cfg!(target_os = "macos") {
        1.
    } else {
        window.scale_factor()
    }
}

/// What a peek shows differs from the main window, which gets its own state back.
impl Fleetop {
    // A queued Keep peek can reverse direction before the first frame. Only
    // stash or restore when the content actually changes hands.
    fn sync_peek_content(&mut self, cx: &mut Context<Self>) {
        let tile = self.peek.gesture.needs_tile(self.peek.handoff.is_some());
        if tile == self.peek.tiled {
            return;
        }
        if tile {
            if self.peek.pose().travel > 0. {
                self.fade_changed_grid(cx);
            }
            self.peek.tiled = true;
            self.overlays.stash();
            self.selection.stash();
        } else {
            self.peek.tiled = false;
            self.selection.unstash(true);
            if self.overlays.unstash(true) {
                // The page open in the peek stays open in the main window.
                self.peek.gesture.carry_page();
                self.close_pages(cx);
            }
            self.fade_changed_grid(cx);
        }
        cx.notify();
    }

    fn leave_peek(&mut self) {
        if std::mem::take(&mut self.peek.tiled) {
            self.overlays.unstash(false);
            self.selection.unstash(false);
        }
        self.end_peek();
    }

    /// Whether the shortcut peeks instead of toggling the main window.
    pub fn peeks(&self) -> bool {
        self.layout.shortcut_mode == ShortcutMode::Hold
            && self.layout.window_hotkey.is_some()
            && self.hotkey.available()
            && self.peek.send.is_some()
    }

    /// Whether `window` is the stage rather than the main window.
    pub fn staged(&self, window: &Window) -> bool {
        !self.main.is(window)
    }

    /// The size the app fills in `window`.
    pub fn content_size(&self, window: &Window) -> Size<Pixels> {
        match self.peek.frame {
            Some(frame) if self.staged(window) => {
                frame
                    .layout(self.peek.gesture.pose(), desktop_scale(window))
                    .bounds
                    .size
            }
            _ => window.viewport_size(),
        }
    }
}

/// The modifiers of a click in a peek, without those held for the shortcut itself.
pub fn without_shortcut(clicked: gpui_kit::Modifiers, shortcut: Modifiers) -> gpui_kit::Modifiers {
    gpui_kit::Modifiers {
        control: clicked.control && !shortcut.contains(Modifiers::CONTROL),
        alt: clicked.alt && !shortcut.contains(Modifiers::ALT),
        shift: clicked.shift && !shortcut.contains(Modifiers::SHIFT),
        platform: clicked.platform && !shortcut.contains(Modifiers::META),
        ..clicked
    }
}

pub fn start(view: &Entity<Fleetop>, send: impl Fn(Event) + 'static, cx: &mut AsyncApp) {
    cx.update(|cx| {
        view.update(cx, |app, _| {
            app.peek.send = Some(Box::new(send));
            if app.sessions.connected() {
                app.peek.connect();
            }
        });
    });
}

pub async fn handle(event: Event, view: &Entity<Fleetop>, cx: &mut AsyncApp) {
    let result = match event {
        Event::Press => press(view, cx).await,
        Event::Release(reason) => {
            release(view, reason, cx);
            Ok(())
        }
        Event::Settle => {
            match cx.update(|cx| view.update(cx, |app, _| app.peek.gesture.settle())) {
                Some(Settled::Gone) => clear_stage(view, cx).await,
                Some(Settled::Kept) => hand_over(view, cx).await,
                None => {}
            }
            Ok(())
        }
        Event::Stay => {
            dismiss(view, cx).await;
            crate::app::window::show(view, cx).await;
            Ok(())
        }
        Event::Connect | Event::Configure => configure(view, cx).await,
    };
    if let Err(error) = result {
        eprintln!("Cannot peek at Fleetop: {error:#}");
        dismiss(view, cx).await;
    }
}

fn release(view: &Entity<Fleetop>, reason: Release, cx: &mut AsyncApp) {
    let stage = cx.update(|cx| {
        view.update(cx, |app, cx| {
            if !app.peek.gesture.release(reason) {
                return None;
            }
            cx.notify();
            app.peek.stage.clone()
        })
    });
    if let Some((handle, native)) = stage {
        native.accept(None);
        let _ = handle.update(cx, |_, window, cx| {
            view.update(cx, |app, cx| app.let_go(window, cx));
            // GPUI keeps the last pointer position even on MouseExited. Move it
            // outside the reused stage so the next peek can't hover old targets.
            window.dispatch_event(
                PlatformInput::MouseMove(MouseMoveEvent {
                    position: point(px(-1.), px(-1.)),
                    pressed_button: None,
                    modifiers: window.modifiers(),
                }),
                cx,
            );
        });
    }
}

/// Ends any peek at once.
pub async fn dismiss(view: &Entity<Fleetop>, cx: &mut AsyncApp) {
    release(view, Release::Interrupted, cx);
    cx.update(|cx| view.update(cx, |app, _| app.peek.reset()));
    clear_stage(view, cx).await;
}

async fn press(view: &Entity<Fleetop>, cx: &mut AsyncApp) -> anyhow::Result<()> {
    let action = cx.update(|cx| {
        view.update(cx, |app, cx| {
            let action = app.peek.gesture.press();
            if matches!(action, Press::Keep | Press::Return) {
                app.sync_peek_content(cx);
            }
            if action != Press::Keep {
                app.peek.watch = Some(watch(app.hotkey.modifiers(), cx));
            }
            cx.notify();
            action
        })
    });
    match action {
        Press::Keep =>
        {
            #[cfg(windows)]
            if let Some((_, native)) = cx.update(|cx| view.read(cx).peek.stage.clone()) {
                native.claim_foreground();
            }
        }
        Press::Reveal => reveal(view, cx).await?,
        Press::Return | Press::Continue => {}
    }
    Ok(())
}

/// The daemon reports main-key releases. Losing a modifier only rules out Keep peek;
/// pointer input must still work until the main key goes up.
fn watch(modifiers: Modifiers, cx: &Context<Fleetop>) -> Task<()> {
    cx.spawn(async move |view, cx| {
        let mut watching_modifiers = true;
        loop {
            #[cfg(windows)]
            native::run_due_timers();
            let Ok(input) = view.update(cx, |app, _| {
                if watching_modifiers && !native::holds(modifiers) {
                    app.peek.gesture.release(Release::Modifier);
                    watching_modifiers = false;
                }
                (!app.peek.gesture.gone()).then(|| app.peek.input())
            }) else {
                return;
            };
            match input {
                None => return,
                Some(Some((native, area))) => native.accept(area),
                Some(None) => {}
            }
            cx.background_executor()
                .timer(Duration::from_millis(10))
                .await;
        }
    })
}

/// Puts the real main window under the stage, which already looks like it, and takes the
/// stage away once nobody can see the difference.
async fn hand_over(view: &Entity<Fleetop>, cx: &mut AsyncApp) {
    crate::app::window::show(view, cx).await;
    let main = cx.update(|cx| view.read(cx).main.handle());
    painted(main, cx).await;
    // Desktops fade new windows in, and the stage hides that too.
    cx.background_executor()
        .timer(Duration::from_millis(250))
        .await;
    dismiss(view, cx).await;
}

async fn reveal(view: &Entity<Fleetop>, cx: &mut AsyncApp) -> anyhow::Result<()> {
    let (handle, stage) = stage(view, cx).await?;
    let scale = handle.update(cx, |_, window, _| window.scale_factor())?;
    let screen = Screen::at_pointer(scale)?;
    let main = cx.update(|cx| view.read(cx).main.handle());
    let native = main
        .update(cx, |_, window, _| Native::of(window))
        .ok()
        .and_then(Result::ok);
    let minimized = native.as_ref().filter(|window| window.minimized());
    let source = native
        .as_ref()
        .filter(|_| minimized.is_none())
        .and_then(Native::prepare_handoff);
    let icon = if let Some(window) = minimized {
        #[cfg(windows)]
        let bounds = window.icon_bounds(&screen, cx).await;
        #[cfg(not(windows))]
        let bounds = window.icon_bounds();
        bounds
    } else {
        None
    };
    #[cfg(windows)]
    let maximizes = native.as_ref().and_then(Native::restores_maximized);
    #[cfg(not(windows))]
    let maximizes = None;
    let shown = main.update(cx, |_, window, cx| {
        (Placement::capture(window, cx), desktop_scale(window))
    });
    // No desktop content needs covering. Finish before a queued Keep peek.
    if minimized.is_some()
        && !main.update(cx, |_, window, cx| {
            view.update(cx, |app, cx| app.handoff_to_peek(window, cx))
        })?
    {
        dismiss(view, cx).await;
        crate::app::window::show(view, cx).await;
        return Ok(());
    }
    let frame = cx.update(|cx| {
        view.update(cx, |app, cx| {
            if let Ok((placement, scale)) = shown {
                app.main
                    .left_at(placement, source.map(|at| (at, scale)).or(maximizes));
            }
            let (home, scale) = app.main.home(&app.layout, screen.scale, cx);
            let width = px(home.size.width.0 as f32 / scale);
            let mut frame = Frame::peek(screen.work, screen.scale, width);
            // Even without a flight now, keeping the peek flies there.
            frame.extend_from(home, scale);
            app.start_peek(source.is_some());
            if source.is_some() {
                app.peek.gesture.start_handoff();
                app.peek.handoff = Some(main);
            } else {
                if minimized.is_some() {
                    frame.launch_from(icon, screen.work);
                    app.peek.gesture.start_minimized();
                }
                app.sync_peek_content(cx);
            }
            app.peek.frame = Some(frame);
            app.peek.height = None;
            app.peek.parts = Default::default();
            app.peek.last_tick = None;
            cx.notify();
            frame
        })
    });
    if let Some(root) = crate::UI_SMOKE.get() {
        std::fs::write(root.join("peek.shown"), b"")?;
    }
    stage.show(frame.stage);
    Ok(())
}

/// Hides the stage once it is empty, so that it never shows an old frame again.
async fn clear_stage(view: &Entity<Fleetop>, cx: &mut AsyncApp) {
    let stage = cx.update(|cx| {
        view.update(cx, |app, cx| {
            app.peek.frame.take()?;
            app.leave_peek();
            cx.notify();
            app.peek.stage.clone()
        })
    });
    if let Some((handle, native)) = stage {
        painted(handle, cx).await;
        native.hide();
    }
}

async fn configure(view: &Entity<Fleetop>, cx: &mut AsyncApp) -> anyhow::Result<()> {
    if cx.update(|cx| view.read(cx).peeks()) {
        stage(view, cx).await?;
        return Ok(());
    }
    let stage = cx.update(|cx| {
        view.update(cx, |app, _| {
            app.peek.reset();
            if app.peek.frame.take().is_some() {
                app.leave_peek();
            }
            app.peek.stage.take()
        })
    });
    if let Some((handle, _)) = stage {
        handle.update(cx, |_, window, _| window.remove_window())?;
    }
    Ok(())
}

/// The hidden stage window. Opening one takes too long to do it on a key press.
async fn stage(
    view: &Entity<Fleetop>,
    cx: &mut AsyncApp,
) -> anyhow::Result<(AnyWindowHandle, Native)> {
    if let Some(stage) = cx.update(|cx| view.read(cx).peek.stage.clone()) {
        return Ok(stage);
    }
    let app = view.clone();
    let opening = cx.update(|cx| {
        let options = WindowOptions {
            kind: WindowKind::PopUp,
            window_background: WindowBackgroundAppearance::Transparent,
            titlebar: None,
            focus: false,
            show: false,
            is_movable: false,
            is_resizable: false,
            is_minimizable: false,
            // The stage is never active, which would halve its frame rate.
            inactive_frame_interval: None,
            low_power_frame_interval: None,
            ..TitleBar::window_options()
        };
        cx.open_window(options, move |window, cx| {
            let stage = cx.new(|_| crate::ui::stage::Stage(app));
            cx.new(|cx| base::Root::new(stage, window, cx).bg(transparent_black()))
        })
    });
    let handle: AnyWindowHandle = opening.await?.into();
    let native = handle.update(cx, |_, window, _| Native::of(window))??;
    native.make_stage()?;
    // X11 maps every new window.
    native.hide();
    let stage = (handle, native);
    cx.update(|cx| view.update(cx, |app, _| app.peek.stage = Some(stage.clone())));
    Ok(stage)
}

/// Waits until `window` has presented its current state. A window that is not on the
/// screen draws nothing, so this gives up soon.
async fn painted(window: AnyWindowHandle, cx: &mut AsyncApp) {
    let (done, drawn) = async_channel::bounded::<()>(1);
    let _ = window.update(cx, |_, window, _| {
        // Callbacks run before their frame is drawn.
        window.on_next_frame(move |window, _| {
            window.refresh();
            window.on_next_frame(move |_, _| drop(done));
        });
    });
    let timeout = cx.background_executor().timer(Duration::from_millis(200));
    futures_lite::future::or(async { drawn.recv().await.unwrap_or_default() }, timeout).await;
}

#[cfg(test)]
mod tests {
    use super::{Frame, Part, Peek, without_shortcut};
    use global_hotkey::hotkey::Modifiers;
    use gpui_kit::{Bounds, DevicePixels, point, px, size};

    #[test]
    fn a_peek_starts_at_the_height_of_its_cards_and_eases_to_later_ones() {
        let work = Bounds::new(
            point(DevicePixels(0), DevicePixels(0)),
            size(DevicePixels(1920), DevicePixels(1000)),
        );
        let mut peek = Peek {
            frame: Some(Frame::peek(work, 1., px(1000.))),
            tiled: true,
            ..Default::default()
        };
        // The page above the cards is laid out first.
        peek.fit(Part::Page, px(26.));
        peek.fit(Part::Grid, px(450.));
        let height = peek.height.unwrap();
        assert_eq!(height.at(), 0.5);
        assert!(!height.moving());

        assert!(peek.fit(Part::Page, px(900.)));
        assert_eq!(peek.height.unwrap().at(), 0.5);
        assert!(peek.height.unwrap().moving());
    }

    #[test]
    fn a_click_ignores_only_the_modifiers_of_the_shortcut() {
        let clicked = gpui_kit::Modifiers {
            control: true,
            alt: true,
            shift: true,
            platform: true,
            function: false,
        };
        let left = without_shortcut(clicked, Modifiers::ALT | Modifiers::SHIFT);
        assert_eq!(
            left,
            gpui_kit::Modifiers {
                control: true,
                platform: true,
                ..Default::default()
            }
        );
        let left = without_shortcut(clicked, Modifiers::CONTROL | Modifiers::META);
        assert_eq!(
            left,
            gpui_kit::Modifiers {
                alt: true,
                shift: true,
                ..Default::default()
            }
        );
    }
}

//! Hold to peek: holding the shortcut springs the app out of the top of the screen.
//!
//! It plays in a window of its own, the stage. That one is transparent, never takes
//! the focus and takes over the live app from the main window. Once
//! the box rests open, the mouse works inside it; the rest of the stage passes the
//! pointer on.

mod gesture;
mod jelly;
pub mod native;

use crate::{app::Fleetop, settings::ShortcutMode};
pub use gesture::Release;
use gesture::{Gesture, Press};
use global_hotkey::hotkey::Modifiers;
use gpui_kit::{component::TitleBar, *};
use jelly::{Frame, Placement};
pub use jelly::{Pose, RADIUS, SHADOW_BLUR, SHADOW_DROP};
use native::{Native, Screen};
use std::time::{Duration, Instant};

pub enum Event {
    Connect,
    Press,
    Release(Release),
    /// The animation may have arrived at its end.
    Settle,
    /// The preferences may have turned peeking on or off.
    Configure,
}

#[derive(Default)]
pub struct Peek {
    /// Queues an event for `handle`, which makes native changes one after another.
    send: Option<Box<dyn Fn(Event)>>,
    gesture: Gesture,
    stage: Option<(AnyWindowHandle, Native)>,
    frame: Option<Frame>,
    handoff: Option<AnyWindowHandle>,
    last_tick: Option<Instant>,
    /// Watches the modifier keys while the shortcut is held, and while the window goes
    /// back with them still down.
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
        self.gesture.moving()
    }

    pub fn showing(&self) -> bool {
        self.frame.is_some()
    }

    /// Follows the main window into or out of a tile while showing.
    pub fn fit_height(&mut self, height: Pixels) {
        if let Some(frame) = &mut self.frame {
            frame.fit_height(height);
        }
    }

    /// Where the stage takes the pointer: nowhere while the box springs.
    fn input(&self) -> Option<(Native, Option<Bounds<DevicePixels>>)> {
        let (_, native) = self.stage.clone()?;
        let resting = self.gesture.held() && !self.moving();
        Some((native, self.frame.filter(|_| resting).map(|f| f.hit())))
    }

    /// Advances the animation by the time since the last drawn frame.
    pub fn tick(
        &mut self,
        window: &Window,
        cx: &mut Context<Fleetop>,
    ) -> Option<(Placement, Pose)> {
        let frame = self.frame?;
        // Wait until this first frame is presented so the desktop never flashes through.
        if let Some(main) = self.handoff.take() {
            let view = cx.entity();
            cx.defer(move |cx| {
                let _ = main.update(cx, |_, window, cx| {
                    view.update(cx, |app, cx| app.handoff_to_peek(window, cx));
                });
            });
        }
        let now = Instant::now();
        if self.moving() {
            let elapsed = self.last_tick.map_or(Duration::ZERO, |last| now - last);
            self.gesture.advance(elapsed.min(Duration::from_millis(50)));
            if !self.moving() {
                self.send(Event::Settle);
            }
        }
        self.last_tick = self.moving().then_some(now);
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

impl Fleetop {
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
            if cx.update(|cx| view.update(cx, |app, _| app.peek.gesture.settle())) {
                clear_stage(view, cx).await;
            }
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
    // A modifier can go up before the cold GUI subscribes to main-key releases.
    let modifiers = cx.update(|cx| view.read(cx).hotkey.modifiers());
    if !native::holds(modifiers) {
        return Ok(());
    }
    let action = cx.update(|cx| {
        view.update(cx, |app, cx| {
            let action = app.peek.gesture.press();
            if action != Press::Keep {
                app.peek.watch = Some(watch(modifiers, cx));
                cx.notify();
            }
            action
        })
    });
    match action {
        Press::Keep => {
            dismiss(view, cx).await;
            crate::app::window::show(view, cx).await;
        }
        Press::Reveal => reveal(view, cx).await?,
        Press::Continue => {}
    }
    Ok(())
}

/// The system reports only when the main key of a shortcut goes up. The pointer, too,
/// must be followed while the shortcut is held.
fn watch(modifiers: Modifiers, cx: &Context<Fleetop>) -> Task<()> {
    cx.spawn(async move |view, cx| {
        while native::holds(modifiers) {
            #[cfg(windows)]
            native::run_due_timers();
            let Ok(input) = view.update(cx, |app, _| {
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
        let _ = view.update(cx, |app, _| {
            app.peek.send(Event::Release(Release::Interrupted));
        });
    })
}

async fn reveal(view: &Entity<Fleetop>, cx: &mut AsyncApp) -> anyhow::Result<()> {
    let (handle, stage) = stage(view, cx).await?;
    let scale = handle.update(cx, |_, window, _| window.scale_factor())?;
    let screen = Screen::at_pointer(scale)?;
    let main = cx.update(|cx| view.read(cx).main.handle());
    let source = main
        .update(cx, |_, window, _| Native::of(window))
        .ok()
        .and_then(Result::ok)
        .and_then(|native| native.prepare_handoff());
    let frame = cx.update(|cx| {
        let main_size = main.update(cx, |_, window, _| {
            let size = if source.is_some() {
                window.viewport_size()
            } else {
                window.window_bounds().get_bounds().size
            };
            (size, desktop_scale(window))
        });
        view.update(cx, |app, cx| {
            let (size, scale) = main_size.unwrap_or_else(|_| {
                (
                    app.main.launch_bounds(&app.layout, cx).1.get_bounds().size,
                    screen.scale,
                )
            });
            let mut frame = Frame::peek(screen.work, screen.scale, size);
            if let Some(source) = source {
                frame.extend_from(source, scale);
                app.peek.gesture.start_handoff();
                app.peek.handoff = Some(main);
            }
            app.peek.frame = Some(frame);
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
            app.peek.frame = None;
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
    use super::without_shortcut;
    use global_hotkey::hotkey::Modifiers;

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

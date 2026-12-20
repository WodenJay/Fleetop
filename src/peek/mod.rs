//! Hold to peek: the shortcut springs the app out of the top of the screen.
//!
//! The animation plays in a second window, the stage. It is transparent, ignores
//! the pointer and renders the same live app, so the main window stays an ordinary
//! one that only takes over once it is pinned.

mod gesture;
mod jelly;
mod native;

use crate::{app::Fleetop, settings::ShortcutMode, tray::Command};
use gesture::{Gesture, Main, Step};
use gpui_kit::{component::TitleBar, *};
use jelly::Frame;
pub use jelly::{RADIUS, SHADOW_BLUR, SHADOW_DROP, Shape};
use native::{Native, Screen};
use std::time::{Duration, Instant};

pub enum Event {
    Press(Instant),
    Release(Instant),
    /// The animation may have arrived at its end.
    Settle,
    /// The preferences may have turned peeking on or off.
    Configure,
}

#[derive(Default)]
pub struct Peek {
    /// The tray loop, which runs native changes one after another.
    events: Option<async_channel::Sender<Command>>,
    gesture: Gesture,
    stage: Option<(AnyWindowHandle, Native)>,
    frame: Option<Frame>,
    /// Holds the first frame until the stage covers the main window.
    paused: bool,
    last_tick: Option<Instant>,
    /// The main window exists but is natively hidden.
    main_hidden: bool,
    /// Pinning moves the main window to the stage. Closing leaves it where it was.
    place_main: bool,
    /// Bounds that came from pinning, and those the user last chose.
    placed: Option<(Bounds<Pixels>, Bounds<Pixels>)>,
}

impl Peek {
    fn send(&self, event: Event) {
        if let Some(events) = &self.events {
            let _ = events.try_send(Command::Peek(event));
        }
    }

    pub fn configure(&self) {
        self.send(Event::Configure);
    }

    pub fn cancel(&mut self) {
        self.gesture.cancel();
        self.send(Event::Settle);
    }

    /// Whether the main window's bounds say nothing about where the user wants it.
    pub fn borrows_bounds(&self, main: Bounds<Pixels>) -> bool {
        self.main_hidden || self.placed.is_some_and(|(placed, _)| placed == main)
    }

    /// `state` without what pinning chose: the user may have changed only the size.
    pub fn chosen(&self, mut state: WindowBounds) -> WindowBounds {
        if let Some((placed, chosen)) = self.placed {
            let (WindowBounds::Windowed(bounds)
            | WindowBounds::Maximized(bounds)
            | WindowBounds::Fullscreen(bounds)) = &mut state;
            if bounds.origin == placed.origin {
                bounds.origin = chosen.origin;
            }
            if bounds.size == placed.size {
                bounds.size = chosen.size;
            }
        }
        state
    }

    pub fn moving(&self) -> bool {
        self.gesture.moving() && !self.paused
    }

    /// Advances the animation by the time since the last drawn frame.
    pub fn tick(&mut self) -> Option<(Frame, f32)> {
        let frame = self.frame?;
        let now = Instant::now();
        if self.moving() {
            let elapsed = self.last_tick.map_or(Duration::ZERO, |last| now - last);
            self.gesture.advance(elapsed.min(Duration::from_millis(50)));
            if !self.moving() {
                self.send(Event::Settle);
            }
        }
        self.last_tick = self.moving().then_some(now);
        Some((frame, self.gesture.progress()))
    }
}

impl Fleetop {
    /// Whether the shortcut peeks and hiding keeps the native window for it.
    pub fn peeks(&self) -> bool {
        self.layout.shortcut_mode == ShortcutMode::Hold
            && self.layout.close == crate::settings::CloseAction::Hide
            && self.layout.window_hotkey.is_some()
            && self.hotkey.available()
            && self.peek.events.is_some()
    }

    /// Whether `window` is the stage rather than the main window.
    pub fn staged(&self, window: &Window) -> bool {
        window.window_handle() != self.window
    }

    /// The size the app fills in `window`.
    pub fn content_size(&self, window: &Window) -> Size<Pixels> {
        match &self.peek.frame {
            Some(frame) if self.staged(window) => frame.size(),
            _ => window.viewport_size(),
        }
    }

    /// Hides the main window but keeps it ready for the next peek. Returns false when
    /// the caller should remove it instead.
    pub fn keep_hidden(&mut self, window: &Window, cx: &Context<Self>) -> bool {
        // AppKit cannot hide a window that has a fullscreen space of its own.
        if !self.peeks() || window.is_fullscreen() {
            return false;
        }
        let Ok(native) = Native::of(window) else {
            return false;
        };
        self.peek.main_hidden = true;
        self.peek.gesture = Gesture::default();
        cx.spawn(async move |_, _| native.hide()).detach();
        true
    }
}

pub fn start(view: &Entity<Fleetop>, events: async_channel::Sender<Command>, cx: &mut AsyncApp) {
    cx.update(|cx| {
        view.update(cx, |app, _| {
            app.peek.events = Some(events);
            app.peek.configure();
        });
    });
}

pub async fn handle(event: Event, view: &Entity<Fleetop>, cx: &mut AsyncApp) {
    let result = match event {
        Event::Press(at) => {
            let step = cx.update(|cx| {
                let main = main_state(view, cx);
                view.update(cx, |app, cx| {
                    cx.notify();
                    // Let the main window finish resizing into or out of a tile. A
                    // hidden one is not drawn, so it would never finish.
                    if app.resizing() && !app.peek.main_hidden {
                        return None;
                    }
                    app.peek.gesture.press(main, at)
                })
            });
            perform(step, view, cx).await
        }
        Event::Release(at) => {
            let step = cx.update(|cx| {
                view.update(cx, |app, cx| {
                    cx.notify();
                    app.peek.gesture.release(at)
                })
            });
            perform(step, view, cx).await
        }
        Event::Settle => {
            let step = cx.update(|cx| {
                view.update(cx, |app, cx| {
                    cx.notify();
                    app.peek.gesture.settle()
                })
            });
            perform(step, view, cx).await
        }
        Event::Configure => configure(view, cx).await,
    };
    if let Err(error) = result {
        eprintln!("Cannot peek at Fleetop: {error:#}");
        dismiss(view, cx).await;
    }
}

/// Ends any peek and gives up a kept window, so that the caller can open a fresh one
/// at its remembered place.
pub async fn dismiss(view: &Entity<Fleetop>, cx: &mut AsyncApp) {
    let hidden = cx.update(|cx| {
        view.update(cx, |app, _| {
            app.peek.gesture = Gesture::default();
            let hidden = std::mem::take(&mut app.peek.main_hidden);
            if hidden {
                app.peek.placed = None;
            }
            hidden.then_some(app.window)
        })
    });
    clear_stage(view, cx).await;
    if let Some(main) = hidden {
        let _ = main.update(cx, |_, window, _| window.remove_window());
    }
}

fn main_state(view: &Entity<Fleetop>, cx: &mut App) -> Main {
    let app = view.read(cx);
    if app.peek.main_hidden {
        return Main::Hidden;
    }
    match app
        .window
        .update(cx, |_, window, _| window.is_window_active())
    {
        Ok(true) => Main::Front,
        Ok(false) => Main::Behind,
        Err(_) => Main::Hidden,
    }
}

async fn perform(
    step: Option<Step>,
    view: &Entity<Fleetop>,
    cx: &mut AsyncApp,
) -> anyhow::Result<()> {
    match step {
        None => Ok(()),
        Some(Step::Reveal) => reveal(view, cx).await,
        Some(Step::Cover) => cover(view, cx).await,
        Some(Step::Land) => land(view, cx).await,
        Some(Step::Raise) => {
            crate::tray::show_main(view, cx).await;
            Ok(())
        }
        Some(Step::Vanish) => {
            clear_stage(view, cx).await;
            Ok(())
        }
    }
}

async fn reveal(view: &Entity<Fleetop>, cx: &mut AsyncApp) -> anyhow::Result<()> {
    let (handle, stage) = stage(view, cx).await?;
    let scale = handle.update(cx, |_, window, _| window.scale_factor())?;
    let screen = Screen::at_pointer(scale)?;
    let frame = cx.update(|cx| {
        view.update(cx, |app, cx| {
            let (_, bounds) = crate::launch_bounds(&app.layout, app.last_bounds, cx);
            let frame = Frame::peek(screen.work, screen.scale, bounds.get_bounds().size);
            app.peek.frame = Some(frame);
            app.peek.place_main = true;
            app.peek.paused = false;
            app.peek.last_tick = None;
            cx.notify();
            frame
        })
    });
    stage.show(Some(frame.stage));
    Ok(())
}

async fn cover(view: &Entity<Fleetop>, cx: &mut AsyncApp) -> anyhow::Result<()> {
    let (handle, stage) = stage(view, cx).await?;
    let window = cx.update(|cx| view.read(cx).window);
    let (native, scale, fullscreen) = window.update(cx, |_, window, cx| {
        view.update(cx, |app, cx| app.closing(window, cx));
        Native::of(window).map(|native| (native, window.scale_factor(), window.is_fullscreen()))
    })??;
    if fullscreen {
        // See `keep_hidden`.
        window.update(cx, |_, window, _| window.remove_window())?;
        cx.update(|cx| view.update(cx, |app, _| app.peek.gesture = Gesture::default()));
        return Ok(());
    }
    let screen = native.screen(scale)?;
    let frame = Frame::around(native.bounds()?, screen.scale, screen.work);
    cx.update(|cx| {
        view.update(cx, |app, cx| {
            app.peek.frame = Some(frame);
            app.peek.place_main = false;
            app.peek.paused = true;
            cx.notify();
        })
    });
    stage.show(Some(frame.stage));
    painted(handle, cx).await;
    native.animate(false);
    native.hide();
    cx.update(|cx| {
        view.update(cx, |app, cx| {
            app.peek.main_hidden = true;
            app.peek.paused = false;
            app.peek.last_tick = None;
            cx.notify();
        })
    });
    Ok(())
}

async fn land(view: &Entity<Fleetop>, cx: &mut AsyncApp) -> anyhow::Result<()> {
    let (main, place) = cx.update(|cx| {
        let app = view.read(cx);
        let content = app.peek.frame.map(|frame| frame.content);
        (app.window, content.filter(|_| app.peek.place_main))
    });
    let Ok(native) = main.update(cx, |_, window, _| Native::of(window)) else {
        // A fullscreen window was removed instead of hidden.
        crate::tray::show_main(view, cx).await;
        clear_stage(view, cx).await;
        return Ok(());
    };
    let native = native?;
    native.animate(false);
    native.show(place);
    cx.update(|cx| {
        view.update(cx, |app, _| app.peek.main_hidden = false);
        cx.activate(true);
    });
    main.update(cx, |_, window, _| {
        window.refresh();
        window.activate_window();
    })?;
    painted(main, cx).await;
    if place.is_some() {
        main.update(cx, |_, window, cx| {
            let bounds = crate::app::window_state(window).get_bounds();
            view.update(cx, |app, cx| {
                let (_, chosen) = crate::launch_bounds(&app.layout, app.last_bounds, cx);
                app.peek.placed = Some((bounds, chosen.get_bounds()));
            });
        })?;
    }
    clear_stage(view, cx).await;
    native.animate(true);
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
            app.peek.gesture = Gesture::default();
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
    use super::Peek;
    use gpui_kit::{Bounds, WindowBounds, point, px, size};

    #[test]
    fn pinning_does_not_replace_the_bounds_the_user_chose() {
        let chosen = Bounds::new(point(px(40.), px(300.)), size(px(1200.), px(900.)));
        let placed = Bounds::new(point(px(360.), px(12.)), size(px(1200.), px(700.)));
        let peek = Peek {
            placed: Some((placed, chosen)),
            ..Peek::default()
        };
        assert!(peek.borrows_bounds(placed));

        let resized = Bounds::new(placed.origin, size(px(800.), px(600.)));
        assert!(!peek.borrows_bounds(resized));
        assert_eq!(
            peek.chosen(WindowBounds::Windowed(resized)),
            WindowBounds::Windowed(Bounds::new(chosen.origin, resized.size))
        );

        let dragged = Bounds::new(point(px(5.), px(6.)), placed.size);
        assert_eq!(
            peek.chosen(WindowBounds::Windowed(dragged)),
            WindowBounds::Windowed(Bounds::new(dragged.origin, chosen.size))
        );
    }
}

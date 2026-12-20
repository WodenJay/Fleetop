//! Hold to peek: the shortcut springs the app out of the top of the screen.
//!
//! The animation plays in a second window, the stage. It is transparent, ignores
//! the pointer and renders the same live app, so the main window stays an ordinary
//! one that only takes over once it is pinned.

mod gesture;
mod jelly;
pub mod native;

use crate::{
    app::{Fleetop, window},
    settings::ShortcutMode,
};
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
    /// Queues an event for `handle`, which makes native changes one after another.
    send: Option<Box<dyn Fn(Event)>>,
    gesture: Gesture,
    stage: Option<(AnyWindowHandle, Native)>,
    frame: Option<Frame>,
    /// Holds the first frame until the stage covers the main window.
    paused: bool,
    last_tick: Option<Instant>,
    /// Pinning moves the main window to the stage. Closing leaves it where it was.
    place_main: bool,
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

    /// The main window closed some other way, which ends the gesture.
    pub fn reset(&mut self) {
        self.gesture = Gesture::default();
    }

    pub fn cancel(&mut self) {
        self.gesture.cancel();
        self.send(Event::Settle);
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
            && self.peek.send.is_some()
    }

    /// Whether `window` is the stage rather than the main window.
    pub fn staged(&self, window: &Window) -> bool {
        !self.main.is(window)
    }

    /// The size the app fills in `window`.
    pub fn content_size(&self, window: &Window) -> Size<Pixels> {
        match &self.peek.frame {
            Some(frame) if self.staged(window) => frame.size(),
            _ => window.viewport_size(),
        }
    }
}

pub fn start(view: &Entity<Fleetop>, send: impl Fn(Event) + 'static, cx: &mut AsyncApp) {
    cx.update(|cx| {
        view.update(cx, |app, _| {
            app.peek.send = Some(Box::new(send));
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
                    if app.resizing() && !app.main.hidden() {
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
            app.peek.reset();
            app.main.abandon()
        })
    });
    clear_stage(view, cx).await;
    if let Some(main) = hidden {
        let _ = main.update(cx, |_, window, _| window.remove_window());
    }
}

fn main_state(view: &Entity<Fleetop>, cx: &mut App) -> Main {
    let app = view.read(cx);
    if app.main.hidden() {
        return Main::Hidden;
    }
    match app
        .main
        .handle()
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
            window::show(view, cx).await;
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
            let (_, bounds) = app.main.launch_bounds(&app.layout, cx);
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
    let main = cx.update(|cx| view.read(cx).main.handle());
    let closed = main.update(cx, |_, window, cx| {
        view.update(cx, |app, cx| {
            // It cannot be hidden, so there is nothing to animate.
            if window.is_fullscreen() {
                app.hide(window, cx);
                return Ok(None);
            }
            app.closing(window, cx);
            Native::of(window).map(|native| Some((native, window.scale_factor())))
        })
    })??;
    let Some((native, scale)) = closed else {
        return Ok(());
    };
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
            app.main.set_hidden(true);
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
        (app.main.handle(), content.filter(|_| app.peek.place_main))
    });
    let Ok(native) = main.update(cx, |_, window, _| Native::of(window)) else {
        // A fullscreen window was removed instead of hidden.
        window::show(view, cx).await;
        clear_stage(view, cx).await;
        return Ok(());
    };
    let native = native?;
    native.animate(false);
    native.show(place);
    cx.update(|cx| {
        view.update(cx, |app, _| app.main.set_hidden(false));
        cx.activate(true);
    });
    main.update(cx, |_, window, _| {
        window.refresh();
        window.activate_window();
    })?;
    painted(main, cx).await;
    if place.is_some() {
        main.update(cx, |_, window, cx| {
            view.update(cx, |app, cx| app.main.pin(window, &app.layout, cx));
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

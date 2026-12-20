//! Hold to peek: holding the shortcut springs the app out of the top of the screen.
//!
//! It plays in a window of its own, the stage. That one is transparent, ignores the
//! pointer and renders the same live app, so the main window is never touched.

mod gesture;
mod jelly;
pub mod native;

use crate::{app::Fleetop, settings::ShortcutMode};
use gesture::Gesture;
use global_hotkey::hotkey::Modifiers;
use gpui_kit::{component::TitleBar, *};
use jelly::Frame;
pub use jelly::{Pose, RADIUS, SHADOW_BLUR, SHADOW_DROP};
use native::{Native, Screen};
use std::time::{Duration, Instant};

pub enum Event {
    Press,
    /// Any key of the shortcut went up.
    Release,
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
    last_tick: Option<Instant>,
    /// Watches the modifier keys while the shortcut is held.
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

    /// The shortcut was unregistered, so its release will never arrive.
    pub fn cancel(&self) {
        self.send(Event::Release);
    }

    fn reset(&mut self) {
        self.watch = None;
        self.gesture = Gesture::default();
    }

    pub fn moving(&self) -> bool {
        self.gesture.moving()
    }

    /// Advances the animation by the time since the last drawn frame.
    pub fn tick(&mut self) -> Option<(Frame, Pose)> {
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
        Some((frame, self.gesture.pose()))
    }
}

impl Fleetop {
    /// Whether the shortcut peeks instead of toggling the main window.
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
        Event::Press => press(view, cx).await,
        Event::Release => {
            cx.update(|cx| {
                view.update(cx, |app, cx| {
                    app.peek.watch = None;
                    app.peek.gesture.release();
                    cx.notify();
                })
            });
            Ok(())
        }
        Event::Settle => {
            if cx.update(|cx| view.update(cx, |app, _| app.peek.gesture.settle())) {
                clear_stage(view, cx).await;
            }
            Ok(())
        }
        Event::Configure => configure(view, cx).await,
    };
    if let Err(error) = result {
        eprintln!("Cannot peek at Fleetop: {error:#}");
        dismiss(view, cx).await;
    }
}

/// Ends any peek at once.
pub async fn dismiss(view: &Entity<Fleetop>, cx: &mut AsyncApp) {
    cx.update(|cx| view.update(cx, |app, _| app.peek.reset()));
    clear_stage(view, cx).await;
}

async fn press(view: &Entity<Fleetop>, cx: &mut AsyncApp) -> anyhow::Result<()> {
    let reveals = cx.update(|cx| {
        let main = view.read(cx).main.handle();
        // The app is already in front of the user.
        if main
            .update(cx, |_, window, _| window.is_window_active())
            .unwrap_or(false)
        {
            return false;
        }
        view.update(cx, |app, cx| {
            app.peek.watch = Some(watch(app.hotkey.modifiers(), cx));
            cx.notify();
            app.peek.gesture.press()
        })
    });
    if reveals {
        reveal(view, cx).await?;
    }
    Ok(())
}

/// The system reports only when the main key of a shortcut goes up.
fn watch(modifiers: Modifiers, cx: &Context<Fleetop>) -> Task<()> {
    cx.spawn(async move |view, cx| {
        while native::holds(modifiers) {
            cx.background_executor()
                .timer(Duration::from_millis(10))
                .await;
        }
        let _ = view.update(cx, |app, _| app.peek.send(Event::Release));
    })
}

async fn reveal(view: &Entity<Fleetop>, cx: &mut AsyncApp) -> anyhow::Result<()> {
    let (handle, stage) = stage(view, cx).await?;
    let scale = handle.update(cx, |_, window, _| window.scale_factor())?;
    let screen = Screen::at_pointer(scale)?;
    let frame = cx.update(|cx| {
        let main = view.read(cx).main.handle();
        // Both windows share their scroll position. A larger peek could not scroll as
        // far, and would move the main window's content.
        let open = main.update(cx, |_, window, _| window.viewport_size()).ok();
        view.update(cx, |app, cx| {
            let size = open.unwrap_or_else(|| {
                let (_, bounds) = app.main.launch_bounds(&app.layout, cx);
                bounds.get_bounds().size
            });
            let frame = Frame::peek(screen.work, screen.scale, size);
            app.peek.frame = Some(frame);
            app.peek.last_tick = None;
            cx.notify();
            frame
        })
    });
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

use super::{Screen, area, raw};
use anyhow::{Context, bail};
use gpui_kit::{Bounds, DevicePixels, Window};
use raw_window_handle::RawWindowHandle;
use std::rc::Rc;
use x11rb::{
    connection::Connection,
    protocol::{
        randr::ConnectionExt as _,
        shape::{self, ConnectionExt as _},
        xproto::{
            AtomEnum, ClientMessageEvent, ClipOrdering, ConfigureWindowAux, ConnectionExt as _,
            EventMask, StackMode, UNMAP_NOTIFY_EVENT, UnmapNotifyEvent,
        },
    },
    rust_connection::RustConnection,
    wrapper::ConnectionExt as _,
};

/// A window reached over our own connection: GPUI does not share its own.
#[derive(Clone)]
pub struct Native {
    display: Rc<Display>,
    window: u32,
}

struct Display {
    connection: RustConnection,
    root: u32,
}

thread_local! {
    static DISPLAY: std::cell::OnceCell<Rc<Display>> = const { std::cell::OnceCell::new() };
}

impl Display {
    fn shared() -> anyhow::Result<Rc<Self>> {
        DISPLAY.with(|cell| {
            if let Some(display) = cell.get() {
                return Ok(display.clone());
            }
            let (connection, screen) = x11rb::connect(None)?;
            let root = connection.setup().roots[screen].root;
            Ok(cell
                .get_or_init(|| Rc::new(Self { connection, root }))
                .clone())
        })
    }

    fn atom(&self, name: &str) -> anyhow::Result<u32> {
        let atom = self.connection.intern_atom(false, name.as_bytes())?;
        Ok(atom.reply()?.atom)
    }

    fn numbers(&self, name: &str) -> anyhow::Result<Vec<u32>> {
        let reply = self
            .connection
            .get_property(
                false,
                self.root,
                self.atom(name)?,
                AtomEnum::CARDINAL,
                0,
                1024,
            )?
            .reply()?;
        Ok(reply.value32().context("wrong property format")?.collect())
    }

    /// The monitor at a desktop point, without the panels around all monitors.
    fn screen(&self, x: i32, y: i32, scale: f32) -> anyhow::Result<Screen> {
        let monitors = self.connection.randr_get_monitors(self.root, true)?;
        let monitors = monitors.reply()?.monitors;
        let mut areas = monitors
            .iter()
            .map(|m| area(m.x.into(), m.y.into(), m.width.into(), m.height.into()));
        let first = areas.clone().next().context("no monitor")?;
        let point = area(x, y, 0, 0).origin;
        let monitor = areas
            .find(|monitor| monitor.contains(&point))
            .unwrap_or(first);
        let desktop = self
            .numbers("_NET_CURRENT_DESKTOP")
            .ok()
            .and_then(|desktop| desktop.first().copied())
            .unwrap_or(0) as usize;
        let work = match self.numbers("_NET_WORKAREA").as_deref() {
            Ok(work) if work.len() >= 4 => {
                let at = if work.len() >= desktop * 4 + 4 {
                    desktop * 4
                } else {
                    0
                };
                let work = area(
                    work[at] as i32,
                    work[at + 1] as i32,
                    work[at + 2] as i32,
                    work[at + 3] as i32,
                )
                .intersect(&monitor);
                if work.is_empty() { monitor } else { work }
            }
            _ => monitor,
        };
        Ok(Screen { work, scale })
    }
}

impl Native {
    pub fn of(window: &Window) -> anyhow::Result<Self> {
        match raw(window)? {
            RawWindowHandle::Xcb(handle) => Ok(Self {
                display: Display::shared()?,
                window: handle.window.get(),
            }),
            _ => bail!("Not an X11 window"),
        }
    }

    /// Makes the window ignore the pointer. It never takes the focus, because the
    /// window manager does not manage popups.
    pub fn make_stage(&self) -> anyhow::Result<()> {
        self.display
            .connection
            .shape_rectangles(
                shape::SO::SET,
                shape::SK::INPUT,
                ClipOrdering::UNSORTED,
                self.window,
                0,
                0,
                &[],
            )?
            .check()?;
        Ok(())
    }

    /// X11 leaves such animations to the compositor.
    pub fn animate(&self, _: bool) {}

    /// The content area on the desktop.
    pub fn bounds(&self) -> anyhow::Result<Bounds<DevicePixels>> {
        let connection = &self.display.connection;
        let size = connection.get_geometry(self.window)?.reply()?;
        let origin = connection
            .translate_coordinates(self.window, self.display.root, 0, 0)?
            .reply()?;
        Ok(area(
            origin.dst_x.into(),
            origin.dst_y.into(),
            size.width.into(),
            size.height.into(),
        ))
    }

    pub fn screen(&self, scale: f32) -> anyhow::Result<Screen> {
        let center = self.bounds()?.center();
        self.display.screen(center.x.0, center.y.0, scale)
    }

    /// Shows the window without focusing it, optionally elsewhere.
    pub fn show(&self, at: Option<Bounds<DevicePixels>>) {
        if let Err(error) = self.try_show(at) {
            eprintln!("Cannot show X11 window: {error:#}");
        }
    }

    fn try_show(&self, at: Option<Bounds<DevicePixels>>) -> anyhow::Result<()> {
        let connection = &self.display.connection;
        if let Some(at) = at {
            let place = ConfigureWindowAux::new()
                .x(at.left().0)
                .y(at.top().0)
                .width(at.size.width.0 as u32)
                .height(at.size.height.0 as u32)
                .stack_mode(StackMode::ABOVE);
            connection.configure_window(self.window, &place)?;
        }
        connection.map_window(self.window)?;
        if let Some(at) = at {
            // A window manager may place a newly mapped window itself. Static gravity
            // (10) positions the content instead of the frame around it.
            let flags = 10 | 0b1111 << 8 | 1 << 12;
            let data = [
                flags,
                at.left().0 as u32,
                at.top().0 as u32,
                at.size.width.0 as u32,
                at.size.height.0 as u32,
            ];
            let kind = self.display.atom("_NET_MOVERESIZE_WINDOW")?;
            self.tell_manager(ClientMessageEvent::new(32, self.window, kind, data))?;
        }
        // GPUI activates over another connection, which must see the window mapped.
        connection.sync()?;
        Ok(())
    }

    pub fn hide(&self) {
        if let Err(error) = self.try_hide() {
            eprintln!("Cannot hide X11 window: {error:#}");
        }
    }

    fn try_hide(&self) -> anyhow::Result<()> {
        self.display.connection.unmap_window(self.window)?;
        // ICCCM 4.1.4: this is how a client withdraws a managed window.
        self.tell_manager(UnmapNotifyEvent {
            response_type: UNMAP_NOTIFY_EVENT,
            sequence: 0,
            event: self.display.root,
            window: self.window,
            from_configure: false,
        })?;
        self.display.connection.sync()?;
        Ok(())
    }

    fn tell_manager(&self, event: impl Into<[u8; 32]>) -> anyhow::Result<()> {
        self.display.connection.send_event(
            false,
            self.display.root,
            EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
            event,
        )?;
        Ok(())
    }
}

impl Screen {
    /// The screen under the pointer.
    pub fn at_pointer(scale: f32) -> anyhow::Result<Self> {
        let display = Display::shared()?;
        let pointer = display.connection.query_pointer(display.root)?.reply()?;
        display.screen(pointer.root_x.into(), pointer.root_y.into(), scale)
    }
}

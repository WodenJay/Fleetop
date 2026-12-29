use super::{Screen, area, raw};
use anyhow::{Context, bail};
use global_hotkey::hotkey::Modifiers;
use gpui_kit::{Bounds, DevicePixels, Window};
use raw_window_handle::RawWindowHandle;
use std::{cell::Cell, rc::Rc};
use x11rb::{
    connection::Connection,
    protocol::{
        randr::ConnectionExt as _,
        shape::{self, ConnectionExt as _},
        xproto::{
            AtomEnum, ClipOrdering, ConfigureWindowAux, ConnectionExt as _, MapState, PropMode,
            Rectangle, StackMode,
        },
    },
    rust_connection::RustConnection,
    wrapper::ConnectionExt as _,
};

/// Where a window takes the pointer: x, y, width and height, or nowhere.
type InputShape = Option<(i16, i16, u16, u16)>;

/// A window reached over our own connection: GPUI does not share its own.
#[derive(Clone)]
pub struct Native {
    display: Rc<Display>,
    window: u32,
    /// The input shape last set, which need not be sent again.
    input: Rc<Cell<Option<InputShape>>>,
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
        self.property(self.root, name, AtomEnum::CARDINAL)
    }

    fn property(&self, window: u32, name: &str, kind: AtomEnum) -> anyhow::Result<Vec<u32>> {
        let reply = self
            .connection
            .get_property(false, window, self.atom(name)?, kind, 0, 1024)?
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
                input: Rc::default(),
            }),
            _ => bail!("Not an X11 window"),
        }
    }

    /// Makes the window ignore the pointer until `accept`. It never takes the focus,
    /// because the window manager does not manage popups.
    pub fn make_stage(&self) -> anyhow::Result<()> {
        self.set_input(None)
    }

    /// Lets the pointer reach the window only inside `area`, in window pixels.
    pub fn accept(&self, area: Option<Bounds<DevicePixels>>) {
        let input = area.map(|area| {
            (
                area.left().0 as i16,
                area.top().0 as i16,
                area.size.width.0 as u16,
                area.size.height.0 as u16,
            )
        });
        if self.input.get() == Some(input) {
            return;
        }
        if let Err(error) = self.set_input(input) {
            eprintln!("Cannot shape X11 window input: {error:#}");
        }
    }

    fn set_input(&self, input: InputShape) -> anyhow::Result<()> {
        let rectangles = input.map(|(x, y, width, height)| Rectangle {
            x,
            y,
            width,
            height,
        });
        self.display
            .connection
            .shape_rectangles(
                shape::SO::SET,
                shape::SK::INPUT,
                ClipOrdering::UNSORTED,
                self.window,
                0,
                0,
                rectangles.as_slice(),
            )?
            .check()?;
        self.input.set(Some(input));
        Ok(())
    }

    pub fn minimized(&self) -> bool {
        // ICCCM-only window managers expose IconicState but no EWMH hidden flag.
        const ICONIC_STATE: u32 = 3;
        if self
            .display
            .property(self.window, "WM_STATE", AtomEnum::ANY)
            .is_ok_and(|state| state.first() == Some(&ICONIC_STATE))
        {
            return true;
        }
        // Unmapped windows can also be withdrawn or on another desktop.
        let Ok(hidden) = self.display.atom("_NET_WM_STATE_HIDDEN") else {
            return false;
        };
        self.display
            .property(self.window, "_NET_WM_STATE", AtomEnum::ATOM)
            .is_ok_and(|states| states.contains(&hidden))
    }

    pub fn icon_bounds(&self) -> Option<Bounds<DevicePixels>> {
        let geometry = self
            .display
            .property(self.window, "_NET_WM_ICON_GEOMETRY", AtomEnum::CARDINAL)
            .ok()?;
        icon_geometry(&geometry)
    }

    pub fn prepare_handoff(&self) -> Option<Bounds<DevicePixels>> {
        let connection = &self.display.connection;
        let attributes = connection.get_window_attributes(self.window).ok()?;
        let origin = connection
            .translate_coordinates(self.window, self.display.root, 0, 0)
            .ok()?;
        let size = connection.get_geometry(self.window).ok()?;
        if attributes.reply().ok()?.map_state != MapState::VIEWABLE {
            return None;
        }
        let origin = origin.reply().ok()?;
        let size = size.reply().ok()?;
        // KWin would otherwise animate a second copy of the retiring window.
        if let Ok(skip) = self.display.atom("_KDE_NET_WM_SKIP_CLOSE_ANIMATION") {
            let _ = connection.change_property32(
                PropMode::REPLACE,
                self.window,
                skip,
                AtomEnum::CARDINAL,
                &[1],
            );
        }
        Some(area(
            origin.dst_x.into(),
            origin.dst_y.into(),
            size.width.into(),
            size.height.into(),
        ))
    }

    /// Shows the window at `at` without focusing it.
    pub fn show(&self, at: Bounds<DevicePixels>) {
        if let Err(error) = self.try_show(at) {
            eprintln!("Cannot show X11 window: {error:#}");
        }
    }

    fn try_show(&self, at: Bounds<DevicePixels>) -> anyhow::Result<()> {
        let connection = &self.display.connection;
        let place = ConfigureWindowAux::new()
            .x(at.left().0)
            .y(at.top().0)
            .width(at.size.width.0 as u32)
            .height(at.size.height.0 as u32)
            .stack_mode(StackMode::ABOVE);
        connection.configure_window(self.window, &place)?;
        connection.map_window(self.window)?;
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
        self.display.connection.sync()?;
        Ok(())
    }
}

fn icon_geometry(values: &[u32]) -> Option<Bounds<DevicePixels>> {
    let &[x, y, width, height] = values else {
        return None;
    };
    let (x, y) = (x as i32, y as i32);
    let (width, height) = (i32::try_from(width).ok()?, i32::try_from(height).ok()?);
    x.checked_add(width)?;
    y.checked_add(height)?;
    (width > 0 && height > 0).then(|| area(x, y, width, height))
}

/// Whether all of `modifiers` are down. If the server does not answer, the release of
/// the main key still ends the peek.
pub fn holds(modifiers: Modifiers) -> bool {
    let down = || {
        let display = Display::shared()?;
        let pointer = display.connection.query_pointer(display.root)?.reply()?;
        anyhow::Ok(pointer.mask)
    };
    let Ok(down) = down() else { return true };
    fleetop_core::daemon::shortcut::holds(modifiers, down)
}

impl Screen {
    /// The screen under the pointer.
    pub fn at_pointer(scale: f32) -> anyhow::Result<Self> {
        let display = Display::shared()?;
        let pointer = display.connection.query_pointer(display.root)?.reply()?;
        display.screen(pointer.root_x.into(), pointer.root_y.into(), scale)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icon_geometry_requires_one_nonempty_desktop_rectangle() {
        assert_eq!(
            icon_geometry(&[(-48_i32) as u32, 8, 32, 24]),
            Some(area(-48, 8, 32, 24))
        );
        assert_eq!(icon_geometry(&[0, 8, 0, 24]), None);
        assert_eq!(icon_geometry(&[0, 8, 32, 24, 1]), None);
        assert_eq!(icon_geometry(&[i32::MAX as u32, 8, 32, 24]), None);
    }
}

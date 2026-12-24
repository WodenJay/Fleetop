use super::{Layout, Mode};
use gpui_kit::{Bounds, Pixels, Point, Size, WindowBounds, px, size};

const MIN_WINDOW_SIZE: Size<Pixels> = size(px(440.), px(320.));

pub(crate) fn fit_size(
    saved: Size<Pixels>,
    origin: Point<Pixels>,
    work: Bounds<Pixels>,
) -> Option<Size<Pixels>> {
    let available = size(work.right() - origin.x, work.bottom() - origin.y);
    if !work.contains(&origin)
        || available.width < MIN_WINDOW_SIZE.width
        || available.height < MIN_WINDOW_SIZE.height
    {
        return None;
    }
    Some(saved.max(&MIN_WINDOW_SIZE).min(&available))
}

impl Layout {
    pub fn toggle_tile(&mut self, height: Pixels, chrome: Pixels, minimum: Pixels) -> Pixels {
        self.tile = !self.tile;
        if self.tile {
            let target = (height - chrome).max(minimum);
            self.tile_shrink = Some(height - target);
            target
        } else {
            height + self.tile_shrink.take().unwrap_or(chrome)
        }
    }

    fn window_size(&self) -> Option<Size<Pixels>> {
        self.window_sizes.get(&self.mode).copied()
    }

    pub fn remember_windowed_size(&mut self, bounds: WindowBounds) -> bool {
        let WindowBounds::Windowed(bounds) = bounds else {
            return false;
        };
        if self.tile {
            self.tile_bounds = Some(bounds);
        } else {
            self.window_sizes.insert(self.mode, bounds.size);
            self.window_origin = Some(bounds.origin);
        }
        true
    }

    /// A tray reopen may have newer bounds than the saved layout. Windows interprets
    /// their logical pixels relative to the chosen display, so select both together.
    pub fn launch_bounds<D: PartialEq>(
        &self,
        last: Option<WindowBounds>,
        preferred: Option<D>,
        displays: impl IntoIterator<Item = (D, Bounds<Pixels>)>,
        center: impl FnOnce(Size<Pixels>) -> Bounds<Pixels>,
    ) -> (Option<D>, WindowBounds) {
        let state = last.or_else(|| {
            let saved = if self.tile {
                self.tile_bounds?
            } else {
                Bounds::new(self.window_origin?, self.window_size()?)
            };
            Some(WindowBounds::Windowed(saved))
        });
        if let Some(state) = state
            && let Some((id, _)) = displays
                .into_iter()
                .filter(|(_, area)| area.contains(&state.get_bounds().origin))
                .min_by_key(|(id, _)| Some(id) != preferred.as_ref())
        {
            return (Some(id), state);
        }

        // A display may have been unplugged. Tiles can be shorter than a normal window.
        let initial = state
            .map(|s| s.get_bounds().size)
            .or_else(|| self.window_size())
            .unwrap_or(size(px(1280.), px(800.)));
        let bounds = center(if self.tile {
            initial
        } else {
            initial.max(&MIN_WINDOW_SIZE)
        });
        let centered = match state {
            Some(WindowBounds::Maximized(_)) => WindowBounds::Maximized(bounds),
            Some(WindowBounds::Fullscreen(_)) => WindowBounds::Fullscreen(bounds),
            _ => WindowBounds::Windowed(bounds),
        };
        (None, centered)
    }

    pub fn switch_mode(&mut self, mode: Mode, bounds: WindowBounds) -> Option<Size<Pixels>> {
        let windowed = self.remember_windowed_size(bounds);
        self.mode = mode;
        if windowed { self.window_size() } else { None }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::{WindowBounds::*, point};

    #[test]
    fn restore_fits_the_remaining_work_area_on_a_secondary_display() {
        let work = Bounds::new(point(px(-1600.), px(40.)), size(px(1600.), px(960.)));
        assert_eq!(
            fit_size(size(px(1200.), px(800.)), point(px(-720.), px(400.)), work),
            Some(size(px(720.), px(600.)))
        );
        for origin in [point(px(-200.), px(400.)), point(px(-900.), px(0.))] {
            assert_eq!(fit_size(size(px(800.), px(600.)), origin, work), None);
        }
    }

    #[test]
    fn switching_modes_only_records_and_restores_normal_windows() {
        let mut layout = Layout::default();
        let cards = Bounds::new(point(px(50.), px(80.)), size(px(900.), px(700.)));
        let big = Bounds::new(point(px(0.), px(0.)), size(px(1920.), px(1080.)));
        assert_eq!(layout.switch_mode(Mode::Overview, Windowed(cards)), None);
        assert_eq!(layout.switch_mode(Mode::Cards, Maximized(big)), None);
        assert_eq!(layout.mode, Mode::Cards);
        assert_eq!(layout.switch_mode(Mode::Overview, Fullscreen(big)), None);
        assert_eq!(layout.window_size(), None);
        assert_eq!(
            layout.switch_mode(Mode::Cards, Windowed(big)),
            Some(cards.size)
        );
    }

    #[test]
    fn launch_and_tray_reopen_choose_the_display_for_the_actual_bounds() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("layout.json");
        let mut layout = Layout::open(Some(path.clone()));
        let left = Bounds::new(point(px(-1500.), px(200.)), size(px(900.), px(700.)));
        layout.remember_windowed_size(Windowed(left));
        layout.save();
        let layout = Layout::open(Some(path));
        let primary = Bounds::new(point(px(0.), px(0.)), size(px(1920.), px(1080.)));
        let second = Bounds::new(point(px(-1920.), px(0.)), primary.size);
        let both = [(1, primary), (2, second)];
        let center = |size| Bounds::centered_at(primary.center(), size);
        assert_eq!(
            layout.launch_bounds(None, None, both, center),
            (Some(2), Windowed(left))
        );
        let right = Bounds::new(point(px(100.), px(50.)), size(px(800.), px(600.)));
        for state in [Windowed(right), Maximized(right), Fullscreen(right)] {
            assert_eq!(
                layout.launch_bounds(Some(state), None, both, center),
                (Some(1), state)
            );
        }
        assert_eq!(
            layout.launch_bounds(None, None, [(1, primary)], center),
            (None, Windowed(center(left.size)))
        );
        assert_eq!(
            layout.launch_bounds(Some(Maximized(left)), Some(2), [(1, primary)], center),
            (None, Maximized(center(left.size)))
        );
    }

    #[test]
    fn reopening_prefers_the_source_display_when_logical_coordinates_overlap() {
        let primary = Bounds::new(point(px(0.), px(0.)), size(px(1920.), px(1080.)));
        let scaled = Bounds::new(point(px(1280.), px(0.)), primary.size);
        let last = Windowed(Bounds::new(
            point(px(1400.), px(80.)),
            size(px(720.), px(640.)),
        ));
        let restored = Layout::default().launch_bounds(
            Some(last),
            Some(2),
            [(1, primary), (2, scaled)],
            |_| unreachable!(),
        );
        assert_eq!(restored, (Some(2), last));
    }

    #[test]
    fn tile_reverses_only_the_height_it_could_remove() {
        let mut layout = Layout::default();
        assert_eq!(layout.toggle_tile(px(350.), px(120.), px(320.)), px(320.));
        assert_eq!(layout.toggle_tile(px(400.), px(120.), px(320.)), px(430.));
    }

    #[test]
    fn tile_restores_position_and_size_without_overwriting_normal_size() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("layout.json");
        let mut layout = Layout::open(Some(path.clone()));
        let normal = size(px(940.), px(730.));
        layout.remember_windowed_size(Windowed(Bounds::new(Default::default(), normal)));
        layout.tile = true;
        let tile = Bounds::new(point(px(-920.), px(60.)), size(px(800.), px(122.)));
        layout.remember_windowed_size(Windowed(tile));
        layout.save();
        let layout = Layout::open(Some(path));
        assert!(layout.tile);
        assert_eq!(layout.tile_bounds, Some(tile));
        assert_eq!(layout.window_size(), Some(normal));
        let primary = Bounds::new(Default::default(), size(px(1920.), px(1080.)));
        let (_, state) = layout.launch_bounds(None, None, [(1, primary)], |size| {
            Bounds::centered_at(primary.center(), size)
        });
        assert_eq!(state.get_bounds().size, tile.size);
    }

    #[test]
    fn older_layouts_remember_each_modes_window_size_independently() {
        let normal = |size| Windowed(Bounds::new(Default::default(), size));
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("layout.json");
        std::fs::write(&path, r#"{"mode":"overview"}"#).unwrap();
        let mut layout = Layout::open(Some(path.clone()));
        assert_eq!(layout.window_size(), None);
        layout.remember_windowed_size(normal(size(px(640.5), px(480.))));
        layout.mode = Mode::Cards;
        assert_eq!(layout.window_size(), None);
        layout.remember_windowed_size(normal(size(px(900.), px(700.))));
        layout.save();
        let mut layout = Layout::open(Some(path));
        assert_eq!(layout.window_size(), Some(size(px(900.), px(700.))));
        layout.mode = Mode::Overview;
        assert_eq!(layout.window_size(), Some(size(px(640.5), px(480.))));
    }
}

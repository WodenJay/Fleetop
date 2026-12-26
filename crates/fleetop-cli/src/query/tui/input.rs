use super::*;

impl App {
    pub(super) fn focus(&mut self, key: Option<Key>) {
        if self.selected != key {
            self.selected = key;
            self.tip_index = 0;
            self.detail_scroll = 0;
            self.hover.clear();
            self.reveal = true;
        }
    }

    fn step(&mut self, delta: isize) {
        let keys: Vec<_> = self.tiles.iter().filter_map(|t| t.key.as_ref()).collect();
        let Some(i) = keys.iter().position(|k| Some(*k) == self.selected.as_ref()) else {
            return;
        };
        self.focus(Some(
            keys[i.saturating_add_signed(delta).min(keys.len() - 1)].clone(),
        ));
    }

    pub(super) fn inspect(&mut self) {
        if self.origin.is_none()
            && let Some(key) = &self.selected
        {
            self.origin = Some((key.clone(), self.scroll));
            self.detail_scroll = 0;
            self.reveal = true;
        }
    }

    pub(super) fn point(&mut self, x: u16, y: u16, select: bool) {
        self.hover.clear();
        if !self.list.contains((x, y).into()) {
            return;
        }
        let y = y - self.list.y + self.scroll;
        if let Some(t) = self
            .tiles
            .iter()
            .find(|t| t.area.contains((x, y).into()) && t.key.is_some())
        {
            let key = t.key.clone();
            let local = (x.saturating_sub(t.area.x + 1), y - t.area.y);
            let tip = t
                .tips
                .iter()
                .find(|(r, _)| r.contains(local.into()))
                .map(|(_, s)| s.clone());
            if select {
                self.focus(key);
            }
            self.hover = tip.unwrap_or_default();
        }
    }

    pub(super) fn click(&mut self, x: u16, y: u16) {
        if let Some(p) = &mut self.panel {
            if let Some(k) = p.click(x, y) {
                self.press(k);
            }
            return;
        }
        if self.stats {
            self.stats = false;
            return;
        }
        if let Some((_, k)) = self.buttons.iter().find(|(r, _)| r.contains((x, y).into())) {
            self.press(*k);
            return;
        }
        if self.list.contains((x, y).into()) {
            let active = self.tiles.iter().any(|t| {
                t.area.contains((x, y - self.list.y + self.scroll).into())
                    && t.key.is_some()
                    && t.key == self.selected
            });
            self.point(x, y, true);
            if active {
                self.inspect();
            }
            return;
        }
        if y + 1 == self.list.y && self.view != View::Status && self.origin.is_none() {
            let mut end = 1;
            for (name, n) in self.columns(self.list.width) {
                end += n;
                if x.saturating_add(self.pan) < end {
                    self.sort_column(name);
                    break;
                }
            }
        }
    }

    pub(super) fn available(&self, view: View) -> bool {
        self.monitoring.gpu() || matches!(view, View::Status | View::Inspect)
    }

    pub(super) fn change(&mut self, view: View) {
        if !self.available(view) {
            return;
        }
        if view == View::Inspect {
            self.inspect();
            return;
        }
        self.origin = None;
        self.paused = false;
        self.view = view;
        self.pan = 0;
        self.local_sort = None;
        self.reverse = false;
        self.scroll = 0;
        self.reveal = true;
        self.hover.clear();
        self.status = None;
        self.tiles.clear();
        self.revision += 1;
    }

    fn reflow(&mut self) {
        self.tip_index = 0;
        self.hover.clear();
        if self.origin.is_some() || self.reveal {
            return;
        }
        let visible = self.scroll..self.scroll.saturating_add(self.list.height);
        let mut headers = self
            .tiles
            .iter()
            .filter(|t| t.key.is_some() && visible.contains(&t.area.y));
        self.reveal = headers.clone().any(|t| t.key == self.selected);
        if !self.reveal {
            let anchor = headers.next().or_else(|| {
                self.tiles
                    .iter()
                    .find(|t| t.key.is_some() && t.area.bottom() > self.scroll)
            });
            self.anchor =
                anchor.and_then(|t| Some((t.key.clone()?, t.area.y.saturating_sub(self.scroll))));
        }
    }

    pub(super) fn press(&mut self, key: KeyCode) {
        use KeyCode::*;
        if self.panel.is_some() {
            self.dialog(key);
            return;
        }
        if self.stats {
            match key {
                Up | PageUp => self.stats_scroll = self.stats_scroll.saturating_sub(1),
                Down | PageDown => self.stats_scroll = self.stats_scroll.saturating_add(1),
                _ => self.stats = false,
            }
            return;
        }
        self.message.clear();
        self.hover.clear();
        match key {
            Char('q') => self.quit = true,
            Char('[' | ']') => {
                if let Some(count) = self
                    .tiles
                    .iter()
                    .find(|t| t.key == self.selected)
                    .map(|t| t.tips.len())
                    .filter(|n| *n > 0)
                {
                    self.tip_index =
                        (self.tip_index + if key == Char(']') { 1 } else { count - 1 }) % count;
                }
            }
            Char('h') => {
                self.hidden = !self.hidden;
                self.change(self.view);
            }
            Char('x') => self.marked.clear(),
            Char('p') => self.paused = !self.paused,
            Char('c' | 'R') => {
                self.filters = if key == Char('R') {
                    self.initial.clone()
                } else {
                    Filters::default()
                };
                self.hidden = false;
                self.marked.clear();
                self.change(self.view);
            }
            Char('t') => {
                self.stats = !self.stats;
                if self.stats && self.view != View::Status {
                    self.change(View::Status);
                }
                self.scroll = 0;
            }
            Char('+' | '-' | '=') => {
                let delta = if key == Char('-') { -2 } else { 2 };
                if self.view == View::Status {
                    self.prefs.column_width = Some(
                        self.prefs
                            .width()
                            .saturating_add_signed(delta)
                            .clamp(32, 72),
                    );
                } else {
                    self.prefs.host_width = Some(
                        self.prefs
                            .host_width
                            .unwrap_or(17)
                            .saturating_add_signed(delta)
                            .clamp(9, 40),
                    );
                }
                self.reveal = true;
            }
            Char('s') if self.view != View::Status => {
                let columns = self.columns(self.list.width);
                let i = columns
                    .iter()
                    .position(|(k, _)| Some(*k) == self.sort_key())
                    .map_or(0, |n| (n + 1) % columns.len());
                self.sort_column(columns[i].0);
            }
            Char('S') => {
                self.reverse = !self.reverse;
                self.reveal = true;
            }
            Char(c @ (':' | '/' | 'f' | 'g' | '?')) => self.open(c),
            Enter => self.inspect(),
            Char(c @ '1'..='5') => self.change(View::ALL[c as usize - '1' as usize]),
            Esc => {
                if let Some((key, scroll)) = self.origin.take() {
                    self.focus(Some(key));
                    self.scroll = scroll;
                    self.reveal = self.view == View::Status;
                }
            }
            Char('v') if self.origin.is_some() => self.prefs.split = Some(!self.split),
            Char('r')
                if self.monitoring == Monitoring::Both
                    && (self.view == View::Status || self.origin.is_some()) =>
            {
                self.toggle_resource();
                self.reflow();
            }
            Tab if self.view == View::Status && self.origin.is_none() => {
                self.reflow();
                self.prefs.overview = !self.prefs.overview;
            }
            Left | Right if self.origin.is_none() && self.view != View::Status => {
                self.pan = self
                    .pan
                    .saturating_add_signed(if key == Right { 12 } else { -12 });
            }
            Down | Right | Char('j') => self.step(1),
            Up | Left | Char('k') => self.step(-1),
            Home => self.step(isize::MIN),
            End => self.step(isize::MAX),
            PageUp | PageDown => {
                let delta = if key == PageUp { -1 } else { 1 };
                if self.origin.is_some() {
                    self.detail_scroll = self.detail_scroll.saturating_add_signed(delta * 5);
                } else {
                    self.scroll = self
                        .scroll
                        .saturating_add_signed(delta * (self.list.height as i16 - 1));
                    self.reveal = false;
                }
            }
            Char(' ') => {
                if let Some(k) = &self.selected
                    && !self.marked.remove(&k.alias)
                {
                    self.marked.insert(k.alias.clone());
                }
            }
            _ => (),
        }
    }
}

use super::grid::{Grid, Slot};
use crate::{
    model::Snapshot,
    settings::{Layout, Section},
    ui::dashboard::{Fold, find_host, glide::Pos},
};
use gpui_kit::{Bounds, Pixels};
use std::time::Instant;

/// Hovering a collapsed group this long opens it until the drag ends.
const DWELL: f32 = 0.5;

/// One press on a card, from mouse down until release or Esc.
pub(super) struct Session {
    pub(super) alias: String,
    start: Pos,
    pointer: Pos,
    pub(super) bounds: Bounds<Pixels>,
    active: bool,
    destination: Option<Slot>,
    hover: Instant,
    expanded: Option<String>,
}

/// What a release would do. The preview shows exactly this move.
#[derive(Debug, PartialEq)]
pub(super) struct Move {
    alias: String,
    group: String,
    /// The next visible card. Hidden and offline hosts are not in the preview.
    before: Option<String>,
    /// Dropping into a collapsed group opens it.
    expand: bool,
}

impl Session {
    pub(super) fn new(alias: &str, pointer: Pos, bounds: Bounds<Pixels>, now: Instant) -> Self {
        Self {
            alias: alias.to_owned(),
            start: pointer,
            pointer,
            bounds,
            active: false,
            destination: None,
            hover: now,
            expanded: None,
        }
    }

    pub(super) fn active(&self) -> bool {
        self.active
    }

    pub(super) fn pointer(&self) -> Pos {
        self.pointer
    }

    pub(super) fn expanded(&self, group: &str) -> bool {
        self.expanded.as_deref() == Some(group)
    }

    /// Where the floating card is drawn. The 2% lift around the grab point is visual only.
    pub(super) fn origin(&self) -> Pos {
        self.bounds.origin + (self.pointer - self.start) - (self.start - self.bounds.origin) * 0.02
    }

    /// Follow the pointer. `grid` is `None` outside the dashboard viewport.
    /// `scroll_delta` is how far the content scrolled since `grid` was recorded.
    /// Returns false while the press is still a click.
    pub(super) fn aim(
        &mut self,
        pointer: Pos,
        grid: Option<&Grid>,
        scroll_delta: Pos,
        now: Instant,
    ) -> bool {
        if !self.active && (pointer - self.start).magnitude() < 4. {
            return false;
        }
        self.active = true;
        self.pointer = pointer;
        let origin = self.bounds.origin + (pointer - self.start) - scroll_delta;
        let slot =
            grid.and_then(|grid| grid.slot(Bounds::new(origin, self.bounds.size), &self.alias));
        if self.destination.as_ref().map(|s| &s.group) != slot.as_ref().map(|s| &s.group) {
            self.hover = now;
        }
        self.destination = slot;
        true
    }

    /// Open a hovered collapsed group after the dwell, and close it once the pointer leaves.
    pub(super) fn dwell(&mut self, sections: &[Section], fold: &mut Option<Fold>, now: Instant) {
        if !self.active {
            return;
        }
        let hovered = self.destination.as_ref().map(|s| &s.group);
        if self.expanded.as_ref() == hovered {
            return;
        }
        if let Some(group) = self.expanded.take() {
            Fold::close(fold, group);
        }
        if let Some(group) = hovered
            && (now - self.hover).as_secs_f32() >= DWELL
            && sections.iter().any(|s| s.name == *group && s.collapsed)
        {
            self.expanded = Some(group.clone());
            *fold = Some(Fold {
                group: group.clone(),
                height: Default::default(),
                started: now,
                from: 0.,
            });
        }
    }

    pub(super) fn proposal(&self, sections: &[Section]) -> Option<Move> {
        let slot = self.destination.as_ref().filter(|_| self.active)?;
        find_host(sections, &self.alias).filter(|h| h.failure.is_none())?;
        let target = sections.iter().find(|s| s.name == slot.group);
        let expand = target.is_some_and(|s| s.collapsed);
        let unchanged = target.is_some_and(|s| {
            s.hosts
                .iter()
                .position(|h| h.alias == self.alias)
                .is_some_and(|i| s.hosts.get(i + 1).map(|h| &h.alias) == slot.before.as_ref())
        });
        (!unchanged || expand).then(|| Move {
            alias: self.alias.clone(),
            group: slot.group.clone(),
            before: slot.before.clone(),
            expand,
        })
    }

    /// Show the proposed move in one section's visible host list.
    pub(super) fn preview<'a>(
        &self,
        section: &str,
        hosts: &mut Vec<&'a Snapshot>,
        sections: &'a [Section],
    ) {
        // Don't move a collapsed header out from under the pointer during the dwell.
        if let Some(m) = self.proposal(sections)
            && (!m.expand || self.expanded(&m.group))
        {
            m.preview(section, hosts, sections);
        }
    }

    /// End the drag. Returns the move to apply, if `commit` and there is one.
    pub(super) fn finish(
        self,
        commit: bool,
        sections: &[Section],
        fold: &mut Option<Fold>,
    ) -> Option<Move> {
        let apply = self.proposal(sections).filter(|_| commit);
        let keep_open = apply
            .as_ref()
            .is_some_and(|m| self.expanded.as_ref() == Some(&m.group));
        if !keep_open && let Some(group) = self.expanded {
            Fold::close(fold, group);
        }
        apply
    }
}

impl Move {
    fn preview<'a>(&self, section: &str, hosts: &mut Vec<&'a Snapshot>, sections: &'a [Section]) {
        let Some(host) = find_host(sections, &self.alias) else {
            return;
        };
        hosts.retain(|h| h.alias != self.alias);
        if section == self.group {
            let index = hosts
                .iter()
                .position(|h| Some(h.alias.as_str()) == self.before.as_deref())
                .unwrap_or(hosts.len());
            hosts.insert(index, host);
        }
    }

    pub(super) fn apply(&self, layout: &mut Layout) {
        if self.expand {
            layout.toggle(&self.group);
        }
        layout.place_before(&self.alias, &self.group, self.before.as_deref());
    }
}

impl Fold {
    fn close(fold: &mut Option<Self>, group: String) {
        let previous = fold.take().filter(|f| f.group == group);
        let from = previous.as_ref().map_or(1., |f| f.fraction(false));
        *fold = Some(Self {
            group,
            height: previous.map(|f| f.height).unwrap_or_default(),
            started: Instant::now(),
            from,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::{point, px, size};
    use std::time::Duration;

    fn rect(x: f32, y: f32, w: f32, h: f32) -> Bounds<Pixels> {
        Bounds::new(point(px(x), px(y)), size(px(w), px(h)))
    }

    fn hosts(aliases: &[&str]) -> Vec<Snapshot> {
        aliases
            .iter()
            .map(|alias| Snapshot {
                alias: (*alias).into(),
                ..Default::default()
            })
            .collect()
    }

    fn aliases<'a>(hosts: impl IntoIterator<Item = &'a Snapshot>) -> Vec<&'a str> {
        hosts.into_iter().map(|h| h.alias.as_str()).collect()
    }

    fn card(alias: &str, x: f32, y: f32) -> (String, Bounds<Pixels>) {
        (alias.into(), rect(x, y, 90., 90.))
    }

    /// Press `alias` at its card center and move the pointer by `by`.
    fn drag(alias: &str, grid: &Grid, by: (f32, f32), now: Instant) -> Session {
        let bounds = grid.cards.iter().find(|(a, _)| a == alias).unwrap().1;
        let mut session = Session::new(alias, bounds.center(), bounds, now);
        let pointer = bounds.center() + point(px(by.0), px(by.1));
        assert!(session.aim(pointer, Some(grid), Pos::default(), now));
        session
    }

    #[test]
    fn horizontal_swap_depends_on_overlap_not_grab_point() {
        let card = |x| rect(x, 40., 300., 100.);
        let grid = Grid {
            groups: vec![("Lab".into(), rect(0., 0., 620., 160.))],
            cards: vec![("11".into(), card(0.)), ("12".into(), card(312.))],
        };
        let now = Instant::now();
        for (x, y) in [(60., 25.), (270., 75.)] {
            let grab = point(px(x), px(y));
            let mut session = Session::new("12", card(312.).origin + grab, card(312.), now);
            for (left, before) in [(210., None), (90., Some("11")), (2., Some("11"))] {
                session.aim(card(left).origin + grab, Some(&grid), Pos::default(), now);
                let slot = session.destination.as_ref().unwrap();
                assert_eq!(slot.before.as_deref(), before, "grab={x}, left={left}");
            }
        }
    }

    #[test]
    fn dragging_up_from_the_right_moves_a_wide_card_down() {
        let row = |y| rect(0., y, 1200., 200.);
        let grid = Grid {
            groups: vec![("Training".into(), rect(0., 0., 1400., 480.))],
            cards: vec![("lab-02".into(), row(40.)), ("lab-09".into(), row(252.))],
        };
        let now = Instant::now();
        for (x, y) in [(100., 145.), (1100., 145.), (1100., 320.)] {
            let mut session = Session::new("lab-09", point(px(x), px(y + 122.)), row(252.), now);
            session.aim(point(px(x), px(y)), Some(&grid), Pos::default(), now);
            let slot = session.destination.as_ref().unwrap();
            assert_eq!(slot.before.as_deref(), Some("lab-02"));
        }
    }

    #[test]
    fn preview_and_commit_agree_around_hidden_and_offline_neighbours() {
        let mut layout = Layout::default();
        layout.regroup(hosts(&["a", "hidden", "b", "offline", "c"]));
        let online = || {
            let mut hosts = hosts(&["a", "b", "offline", "c"]);
            hosts[2].fail("offline".into());
            hosts
        };
        let sections = layout.regroup(online());
        let grid = Grid {
            groups: vec![("Hosts".into(), rect(0., 0., 400., 140.))],
            cards: vec![
                card("a", 0., 40.),
                card("b", 100., 40.),
                card("c", 200., 40.),
            ],
        };
        let now = Instant::now();

        // Over its own gap: the card stays, and so does the hidden host after it.
        let mut fold = None;
        let unchanged = drag("a", &grid, (10., 0.), now);
        assert_eq!(unchanged.finish(true, &sections, &mut fold), None);
        let all = layout.regroup(hosts(&["a", "hidden", "b", "c"]));
        assert_eq!(aliases(&all[1].hosts), ["a", "hidden", "b", "c"]);

        let session = drag("a", &grid, (100., 0.), now);
        let mut preview: Vec<_> = sections[1].hosts.iter().collect();
        session.preview("Hosts", &mut preview, &sections);
        assert_eq!(aliases(preview), ["b", "a", "c"]);
        let change = session.finish(true, &sections, &mut fold).unwrap();
        change.apply(&mut layout);
        assert_eq!(aliases(&layout.regroup(online())[1].hosts), ["b", "a", "c"]);
    }

    #[test]
    fn esc_after_hover_expand_closes_the_group_and_moves_nothing() {
        let layout = || {
            let mut layout = Layout::default();
            layout.regroup(hosts(&["a", "b", "c"]));
            layout.place("c", "Archive", None);
            layout.toggle("Archive");
            layout
        };
        let sections = layout().regroup(hosts(&["a", "b", "c"]));
        let grid = Grid {
            groups: vec![
                ("Hosts".into(), rect(0., 0., 400., 140.)),
                ("Archive".into(), rect(0., 150., 400., 30.)),
            ],
            cards: vec![card("a", 0., 40.), card("b", 100., 40.)],
        };
        let start = Instant::now();
        for commit in [false, true] {
            let mut fold = None;
            let mut session = drag("a", &grid, (0., 80.), start);
            session.dwell(&sections, &mut fold, start);
            assert!(!session.expanded("Archive"));
            session.dwell(&sections, &mut fold, start + Duration::from_secs(1));
            assert!(session.expanded("Archive"));
            let mut preview: Vec<_> = sections[2].hosts.iter().collect();
            session.preview("Archive", &mut preview, &sections);
            assert_eq!(aliases(preview), ["c", "a"]);

            let mut layout = layout();
            if let Some(change) = session.finish(commit, &sections, &mut fold) {
                change.apply(&mut layout);
            }
            let after = layout.regroup(hosts(&["a", "b", "c"]));
            assert_eq!(after[2].collapsed, !commit);
            let archive: &[&str] = if commit { &["c", "a"] } else { &["c"] };
            assert_eq!(aliases(&after[2].hosts), archive);
        }
    }

    #[test]
    fn release_after_autoscroll_commits_the_slot_scrolled_under_the_card() {
        let mut layout = Layout::default();
        layout.regroup(hosts(&["a", "b", "c"]));
        let sections = layout.regroup(hosts(&["a", "b", "c"]));
        let column = |shift: f32| Grid {
            groups: vec![("Hosts".into(), rect(0., 0., 400., 500.))],
            cards: vec![
                card("a", 0., 40. + shift),
                card("b", 0., 140. + shift),
                card("c", 0., 240. + shift),
            ],
        };
        let now = Instant::now();
        let mut session = drag("c", &column(0.), (0., -150.), now);
        let pointer = session.pointer();
        let mut preview: Vec<_> = sections[1].hosts.iter().collect();
        session.preview("Hosts", &mut preview, &sections);
        assert_eq!(aliases(preview), ["a", "c", "b"]);

        // The pointer rests near the top edge while the content scrolls down by 100.
        session.aim(pointer, Some(&column(0.)), point(px(0.), px(100.)), now);
        session.aim(pointer, Some(&column(100.)), Pos::default(), now);
        let mut fold = None;
        let change = session.finish(true, &sections, &mut fold).unwrap();
        change.apply(&mut layout);
        assert_eq!(
            aliases(&layout.regroup(hosts(&["a", "b", "c"]))[1].hosts),
            ["c", "a", "b"]
        );
    }
}

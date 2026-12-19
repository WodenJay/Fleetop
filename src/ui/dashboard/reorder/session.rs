use super::grid::{Grid, Slot};
use crate::{
    model::Snapshot,
    settings::{Layout, PINNED, Section, UNREACHABLE},
    ui::dashboard::{Fold, find_host, glide::Pos},
};
use gpui_kit::{Bounds, Pixels};
use std::time::Instant;

/// Hovering a collapsed group this long opens it, so a card can be placed among its hosts.
const DWELL: f32 = 0.5;

/// One press on a card, from mouse down until release or Esc.
pub(super) struct Session {
    pub(super) alias: String,
    /// Every card that moves, in display order. Includes `alias`.
    moving: Vec<String>,
    /// Set while carrying a selection: drops stay on this side of Pinned.
    pinned: Option<bool>,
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
    aliases: Vec<String>,
    /// `before` is the next visible card. Hidden and offline hosts are not in the preview.
    slot: Slot,
    /// The group is collapsed, so the drop opens it.
    expand: bool,
}

impl Session {
    pub(super) fn new(alias: &str, pointer: Pos, bounds: Bounds<Pixels>, now: Instant) -> Self {
        Self {
            alias: alias.to_owned(),
            moving: vec![alias.to_owned()],
            pinned: None,
            start: pointer,
            pointer,
            bounds,
            active: false,
            destination: None,
            hover: now,
            expanded: None,
        }
    }

    /// Move the other `selected` cards along. Pinned and unpinned cards
    /// stay apart, so a group drag never changes what is pinned.
    pub(super) fn carry(&mut self, selected: impl Fn(&str) -> bool, sections: &[Section]) {
        let pinned = |name: &str| name == PINNED;
        let Some(home) = sections
            .iter()
            .find(|s| s.hosts.iter().any(|h| h.alias == self.alias))
        else {
            return;
        };
        let side = pinned(&home.name);
        self.pinned = Some(side);
        self.moving = sections
            .iter()
            .filter(|s| s.name != UNREACHABLE && pinned(&s.name) == side)
            .flat_map(|s| &s.hosts)
            .filter(|h| h.alias == self.alias || selected(&h.alias))
            .map(|h| h.alias.clone())
            .collect();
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

    fn follow(&self, pointer: Pos) -> Pos {
        self.bounds.origin + (pointer - self.start)
    }

    /// Where the floating card is drawn. The 2% lift around the grab point is visual only.
    pub(super) fn origin(&self) -> Pos {
        self.follow(self.pointer) - (self.start - self.bounds.origin) * 0.02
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
        let origin = self.follow(pointer) - scroll_delta;
        let slot = grid
            .and_then(|grid| {
                grid.slot(
                    Bounds::new(origin, self.bounds.size),
                    &self.alias,
                    &self.moving,
                )
            })
            .filter(|slot| self.pinned.is_none_or(|p| p == (slot.group == PINNED)));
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
            *fold = Some(Fold::open(group.clone(), now));
        }
    }

    fn proposal(&self, sections: &[Section]) -> Option<Move> {
        let slot = self.destination.as_ref().filter(|_| self.active)?;
        find_host(sections, &self.alias).filter(|h| h.failure.is_none())?;
        let target = sections.iter().find(|s| s.name == slot.group);
        let m = Move {
            aliases: self
                .moving
                .iter()
                .filter(|a| find_host(sections, a).is_some_and(|h| h.failure.is_none()))
                .cloned()
                .collect(),
            slot: slot.clone(),
            expand: target.is_some_and(|s| s.collapsed),
        };
        let unchanged = target.is_some_and(|s| {
            let mut hosts: Vec<_> = s.hosts.iter().collect();
            m.preview(&s.name, &mut hosts, sections);
            hosts
                .iter()
                .map(|h| &h.alias)
                .eq(s.hosts.iter().map(|h| &h.alias))
        });
        (!unchanged || m.expand).then_some(m)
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
            && (!m.expand || self.expanded(&m.slot.group))
        {
            m.preview(section, hosts, sections);
        }
        // Carried cards ride under the floating card until the drop.
        hosts.retain(|h| h.alias == self.alias || !self.moving.contains(&h.alias));
    }

    pub(super) fn moving_count(&self) -> usize {
        self.moving.len()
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
            .is_some_and(|m| self.expanded.as_ref() == Some(&m.slot.group));
        if !keep_open && let Some(group) = self.expanded {
            Fold::close(fold, group);
        }
        apply
    }
}

impl Move {
    fn preview<'a>(&self, section: &str, hosts: &mut Vec<&'a Snapshot>, sections: &'a [Section]) {
        hosts.retain(|h| !self.aliases.contains(&h.alias));
        if section == self.slot.group {
            let index = hosts
                .iter()
                .position(|h| Some(h.alias.as_str()) == self.slot.before.as_deref())
                .unwrap_or(hosts.len());
            let moving = self.aliases.iter().filter_map(|a| find_host(sections, a));
            hosts.splice(index..index, moving);
        }
    }

    pub(super) fn apply(&self, layout: &mut Layout) {
        let Slot { group, before } = &self.slot;
        if self.expand {
            layout.toggle(group);
        }
        for alias in &self.aliases {
            layout.place_before(alias, group, before.as_deref());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::PINNED;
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

        // Over its own gap: saving would move the hidden host after it.
        let mut fold = None;
        let unchanged = drag("a", &grid, (10., 0.), now);
        assert_eq!(unchanged.finish(true, &sections, &mut fold), None);

        let session = drag("a", &grid, (100., 0.), now);
        let mut preview: Vec<_> = sections[1].hosts.iter().collect();
        session.preview("Hosts", &mut preview, &sections);
        assert_eq!(aliases(preview), ["b", "a", "c"]);
        let change = session.finish(true, &sections, &mut fold).unwrap();
        change.apply(&mut layout);
        assert_eq!(aliases(&layout.regroup(online())[1].hosts), ["b", "a", "c"]);
    }

    #[test]
    fn dragging_a_selected_card_moves_the_selection_together_in_order() {
        let all = || hosts(&["a", "b", "c", "d", "e"]);
        let mut layout = Layout::default();
        layout.regroup(all());
        let sections = layout.regroup(all());
        let row = Grid {
            groups: vec![("Hosts".into(), rect(0., 0., 600., 140.))],
            cards: ["a", "b", "c", "d", "e"]
                .iter()
                .enumerate()
                .map(|(i, a)| card(a, 100. * i as f32, 40.))
                .collect(),
        };
        let now = Instant::now();
        let bounds = row.cards[2].1;
        let mut session = Session::new("c", bounds.center(), bounds, now);
        session.carry(|a| a == "a" || a == "c", &sections);
        session.aim(
            bounds.center() + point(px(200.), px(0.)),
            Some(&row),
            Pos::default(),
            now,
        );
        let mut preview: Vec<_> = sections[1].hosts.iter().collect();
        session.preview("Hosts", &mut preview, &sections);
        assert_eq!(aliases(preview), ["b", "d", "e", "c"]);
        let mut fold = None;
        let change = session.finish(true, &sections, &mut fold).unwrap();
        change.apply(&mut layout);
        assert_eq!(
            aliases(&layout.regroup(all())[1].hosts),
            ["b", "d", "e", "a", "c"]
        );
    }

    #[test]
    fn carried_selection_keeps_pinned_and_unpinned_cards_apart() {
        let all = || hosts(&["p", "q", "a", "b"]);
        let mut layout = Layout::default();
        layout.regroup(all());
        layout.place("p", PINNED, None);
        layout.place("q", PINNED, None);
        let sections = layout.regroup(all());
        let grid = Grid {
            groups: vec![
                (PINNED.into(), rect(0., 0., 400., 140.)),
                ("Hosts".into(), rect(0., 150., 400., 140.)),
            ],
            cards: vec![
                card("p", 0., 40.),
                card("q", 100., 40.),
                card("a", 0., 190.),
                card("b", 100., 190.),
            ],
        };
        let now = Instant::now();
        let picked = |a: &str| a == "p" || a == "b";
        let press = |alias: &str| {
            let bounds = grid.cards.iter().find(|(a, _)| a == alias).unwrap().1;
            let mut session = Session::new(alias, bounds.center(), bounds, now);
            session.carry(picked, &sections);
            session
        };

        let mut fold = None;
        let mut b = press("b");
        b.aim(point(px(30.), px(235.)), Some(&grid), Pos::default(), now);
        let change = b.finish(true, &sections, &mut fold).unwrap();
        change.apply(&mut layout);
        let after = layout.regroup(all());
        assert_eq!(aliases(&after[0].hosts), ["p", "q"]);
        assert_eq!(aliases(&after[1].hosts), ["b", "a"]);

        let mut into_pins = press("b");
        into_pins.aim(point(px(30.), px(85.)), Some(&grid), Pos::default(), now);
        assert_eq!(into_pins.finish(true, &sections, &mut fold), None);

        let mut out_of_pins = press("p");
        out_of_pins.aim(point(px(330.), px(235.)), Some(&grid), Pos::default(), now);
        assert_eq!(out_of_pins.finish(true, &sections, &mut fold), None);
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
        let column = Grid {
            groups: vec![("Hosts".into(), rect(0., 0., 400., 500.))],
            cards: vec![card("a", 0., 40.), card("b", 0., 140.), card("c", 0., 240.)],
        };
        let now = Instant::now();
        let mut session = drag("c", &column, (0., -150.), now);
        let pointer = session.pointer();
        let mut preview: Vec<_> = sections[1].hosts.iter().collect();
        session.preview("Hosts", &mut preview, &sections);
        assert_eq!(aliases(preview), ["a", "c", "b"]);

        // The pointer rests near the top edge while the content scrolls down by 100.
        session.aim(pointer, Some(&column), point(px(0.), px(100.)), now);
        let mut preview: Vec<_> = sections[1].hosts.iter().collect();
        session.preview("Hosts", &mut preview, &sections);
        assert_eq!(aliases(preview), ["c", "a", "b"]);
        let mut fold = None;
        let change = session.finish(true, &sections, &mut fold).unwrap();
        change.apply(&mut layout);
        assert_eq!(
            aliases(&layout.regroup(hosts(&["a", "b", "c"]))[1].hosts),
            ["c", "a", "b"]
        );
    }
}

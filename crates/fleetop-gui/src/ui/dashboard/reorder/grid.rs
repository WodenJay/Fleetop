use crate::settings::UNREACHABLE;
use gpui_kit::*;

/// Card and group bounds recorded during the last dashboard frame.
#[derive(Default)]
pub(super) struct Grid {
    pub(super) groups: Vec<(String, Bounds<Pixels>)>,
    pub(super) cards: Vec<(String, Bounds<Pixels>)>,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Slot {
    pub(super) group: String,
    pub(super) before: Option<String>,
}

impl Grid {
    /// `carried` cards move with `dragged`, so they are no drop targets.
    pub(super) fn slot(
        &self,
        floating: Bounds<Pixels>,
        dragged: &str,
        carried: &[String],
    ) -> Option<Slot> {
        let center = floating.center();
        let (group, area) = self
            .groups
            .iter()
            .find(|(_, area)| area.contains(&center))?;
        if group == UNREACHABLE {
            return None;
        }
        let mut before = None;
        if center.y >= area.origin.y + px(30.) {
            let gap = self
                .cards
                .iter()
                .find(|(alias, rect)| alias == dragged && area.contains(&rect.center()))
                .map(|(_, rect)| rect);
            let mut over_gap = false;
            let rows = self
                .cards
                .chunk_by(|(_, a), (_, b)| a.origin.y == b.origin.y);
            'rows: for row in rows {
                for (alias, rect) in row {
                    if !area.contains(&rect.center()) {
                        continue;
                    }
                    if alias == dragged {
                        over_gap = rect.contains(&center);
                        continue;
                    }
                    if carried.contains(alias) {
                        continue;
                    }
                    // Single-card rows swap when the leading edge crosses halfway.
                    // After a swap the opposite edge must cross back.
                    let insert = if let Some(gap) = gap
                        && row.len() == 1
                    {
                        let edge = if rect.origin.y < gap.origin.y {
                            floating.origin.y
                        } else {
                            floating.bottom()
                        };
                        edge < rect.center().y
                    } else {
                        // In the gap's row, swap once half the neighbor is covered.
                        let x = match gap {
                            Some(g)
                                if g.origin.y == rect.origin.y && rect.origin.x < g.origin.x =>
                            {
                                floating.origin.x
                            }
                            Some(g) if g.origin.y == rect.origin.y => floating.right(),
                            _ => center.x,
                        };
                        over_gap
                            || center.y < rect.origin.y
                            || (center.y <= rect.bottom() && x < rect.center().x)
                    };
                    if insert {
                        before = Some(alias.clone());
                        break 'rows;
                    }
                }
            }
        }
        Some(Slot {
            group: group.clone(),
            before,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{Bounds, Grid, point, px, size};

    #[test]
    fn drop_uses_card_center_across_wrapped_rows_and_rejects_offline() {
        let mut grid = Grid::default();
        let rect = |x, y, w, h| Bounds::new(point(px(x), px(y)), size(px(w), px(h)));
        grid.groups.push(("Lab".into(), rect(0., 0., 300., 240.)));
        grid.groups
            .push(("Unreachable".into(), rect(0., 250., 300., 100.)));
        for (alias, x, y) in [("a", 0., 40.), ("b", 150., 40.), ("c", 0., 140.)] {
            grid.cards.push((alias.into(), rect(x, y, 140., 90.)));
        }
        let slot = |x: f32, y: f32| {
            grid.slot(rect(x - 70., y - 45., 140., 90.), "drag", &[])
                .map(|s| s.before)
        };
        assert_eq!(slot(160., 80.), Some(Some("b".into())));
        assert_eq!(slot(240., 80.), Some(Some("c".into())));
        assert_eq!(slot(120., 180.), Some(None));
        assert_eq!(slot(5., 300.), None);
    }
}

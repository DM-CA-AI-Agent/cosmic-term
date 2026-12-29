// SPDX-License-Identifier: GPL-3.0-only

//! How the window is split into panes.

/// A pane, or a split of an area in two halves.
#[derive(Clone, Debug, PartialEq)]
pub enum Tree {
    Pane(u64),
    Split {
        /// The halves are side by side, not one above the other.
        side_by_side: bool,
        /// The share of the room that goes to the first half.
        ratio: f32,
        first: Box<Tree>,
        second: Box<Tree>,
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Toward {
    Left,
    Right,
    Up,
    Down,
}

/// An area as fractions of the window.
#[derive(Clone, Copy)]
struct Area {
    x: f32,
    y: f32,
    width: f32,
    height: f32,
}

impl Tree {
    /// Halves the pane `id` and puts the pane `new` in the second half.
    pub fn split(&mut self, id: u64, new: u64, side_by_side: bool) {
        match self {
            Self::Pane(pane) if *pane == id => {
                *self = Self::Split {
                    side_by_side,
                    ratio: 0.5,
                    first: Box::new(Self::Pane(id)),
                    second: Box::new(Self::Pane(new)),
                };
            }
            Self::Pane(_) => {}
            Self::Split { first, second, .. } => {
                first.split(id, new, side_by_side);
                second.split(id, new, side_by_side);
            }
        }
    }

    /// Takes the pane `id` out, giving its room to its sibling. The last pane
    /// cannot be removed.
    pub fn remove(&mut self, id: u64) {
        let Self::Split { first, second, .. } = self else {
            return;
        };
        if **first == Self::Pane(id) {
            *self = (**second).clone();
        } else if **second == Self::Pane(id) {
            *self = (**first).clone();
        } else {
            first.remove(id);
            second.remove(id);
        }
    }

    /// Moves the divider of the split reached by `path`, which says at each
    /// split on the way whether to go into its second half. Neither half is
    /// squeezed out of sight.
    pub fn resize(&mut self, path: &[bool], share: f32) {
        let Self::Split {
            ratio,
            first,
            second,
            ..
        } = self
        else {
            return;
        };
        match path.split_first() {
            None if share.is_finite() => *ratio = share.clamp(0.1, 0.9),
            None => {}
            Some((false, rest)) => first.resize(rest, share),
            Some((true, rest)) => second.resize(rest, share),
        }
    }

    /// The panes, first to last.
    pub fn panes(&self) -> Vec<u64> {
        self.areas().into_iter().map(|(id, _)| id).collect()
    }

    fn areas(&self) -> Vec<(u64, Area)> {
        fn walk(tree: &Tree, area: Area, out: &mut Vec<(u64, Area)>) {
            match tree {
                Tree::Pane(id) => out.push((*id, area)),
                Tree::Split {
                    side_by_side,
                    ratio,
                    first,
                    second,
                } => {
                    let mut a = area;
                    let mut b = area;
                    if *side_by_side {
                        a.width *= ratio;
                        b.width -= a.width;
                        b.x += a.width;
                    } else {
                        a.height *= ratio;
                        b.height -= a.height;
                        b.y += a.height;
                    }
                    walk(first, a, out);
                    walk(second, b, out);
                }
            }
        }
        let whole = Area {
            x: 0.0,
            y: 0.0,
            width: 1.0,
            height: 1.0,
        };
        let mut out = Vec::new();
        walk(self, whole, &mut out);
        out
    }

    /// The pane next to `id` in the direction `toward`.
    pub fn neighbor(&self, id: u64, toward: Toward) -> Option<u64> {
        let areas = self.areas();
        let (_, from) = areas.iter().find(|(pane, _)| *pane == id)?;
        // A point just past the edge, level with the middle of the pane's start.
        let step = 1e-4;
        let (x, y) = match toward {
            Toward::Left => (from.x - step, from.y + step),
            Toward::Right => (from.x + from.width + step, from.y + step),
            Toward::Up => (from.x + step, from.y - step),
            Toward::Down => (from.x + step, from.y + from.height + step),
        };
        areas
            .iter()
            .find(|(_, a)| x > a.x && x < a.x + a.width && y > a.y && y < a.y + a.height)
            .map(|(pane, _)| *pane)
    }
}

/// Moves the item at `from` to `to`, shifting the ones between towards the gap.
pub fn move_item<T>(items: &mut Vec<T>, from: usize, to: usize) {
    if from < items.len() && to < items.len() {
        let item = items.remove(from);
        items.insert(to, item);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dragged_tab_takes_the_place_it_is_dropped_on() {
        let moved = |from, to| {
            let mut tabs = vec!['a', 'b', 'c', 'd'];
            move_item(&mut tabs, from, to);
            String::from_iter(tabs)
        };
        assert_eq!(moved(0, 2), "bcad");
        assert_eq!(moved(3, 1), "adbc");
        assert_eq!(moved(4, 0), "abcd");
    }

    #[test]
    fn a_divider_moves_but_never_closes_a_half() {
        let mut tree = Tree::Pane(1);
        tree.split(1, 2, true);
        tree.split(2, 3, false);
        // The right half's own divider, then the one between left and right.
        tree.resize(&[true], 0.75);
        tree.resize(&[], 0.0);
        assert_eq!(tree.neighbor(1, Toward::Right), Some(2));
        let areas = tree.areas();
        let size = |id: u64| {
            let (_, area) = areas.iter().find(|(pane, _)| *pane == id).unwrap();
            (area.width, area.height)
        };
        assert!((size(1).0 - 0.1).abs() < 1e-6);
        assert!((size(2).1 - 0.75).abs() < 1e-6);
        assert!((size(3).1 - 0.25).abs() < 1e-6);
        // Nothing to move, and nothing breaks.
        tree.resize(&[false, true], 0.3);
    }

    #[test]
    fn splitting_moving_and_removing() {
        // 1 on the left; 2 over 3 on the right.
        let mut tree = Tree::Pane(1);
        tree.split(1, 2, true);
        tree.split(2, 3, false);
        assert_eq!(tree.panes(), [1, 2, 3]);
        assert_eq!(tree.neighbor(1, Toward::Right), Some(2));
        assert_eq!(tree.neighbor(3, Toward::Up), Some(2));
        assert_eq!(tree.neighbor(3, Toward::Left), Some(1));
        assert_eq!(tree.neighbor(1, Toward::Left), None);
        assert_eq!(tree.neighbor(2, Toward::Up), None);
        tree.remove(2);
        assert_eq!(tree.panes(), [1, 3]);
        assert_eq!(tree.neighbor(3, Toward::Left), Some(1));
        tree.remove(1);
        tree.remove(3);
        assert_eq!(tree, Tree::Pane(3));
    }
}

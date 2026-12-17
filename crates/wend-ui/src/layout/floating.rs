//! The boxes that are out of the flow, which are solved after it, and the anchors they can
//! depend on.

use super::{Kind, Layout, Spec, Target, solve::Source};
use crate::{fixed::Fixed, float::Float, id::Id, rect::Rect};

impl Layout {
    /// A rect that is part of `of` and that only whoever draws `of` knows, such as where the
    /// cursor is in a text. `solve` asks for it once `of` has been solved. It is there to be
    /// depended on, so it is not listed with the boxes.
    pub fn anchor(&mut self, id: Id, of: Target) -> Target {
        let target = self.push(Some(id), Spec::row(), Kind::Anchor { of });
        self.check_invariants();
        target
    }

    /// A box with nothing in it that is out of the flow: it takes no room from any other box, and
    /// is placed against `on` as `float` says, once `on` has been solved. It is sized by `spec`
    /// and kept inside the area that is solved.
    ///
    /// It isn't placed when what it depends on isn't: an anchor that there is none of, a float
    /// that itself isn't placed, or a target from before the layout was cleared. A rect that is
    /// already known needs no layout, see `Float::place`.
    pub fn float(&mut self, id: Id, on: Target, float: Float, spec: Spec) -> Target {
        self.push_float(id, on, None, float, spec)
    }

    /// Like `float`, but kept inside `within` instead of the whole area, which it then depends
    /// on as well.
    pub fn float_within(
        &mut self,
        id: Id,
        on: Target,
        within: Target,
        float: Float,
        spec: Spec,
    ) -> Target {
        self.push_float(id, on, Some(within), float, spec)
    }

    fn push_float(
        &mut self,
        id: Id,
        on: Target,
        within: Option<Target>,
        float: Float,
        spec: Spec,
    ) -> Target {
        let target = self.push(Some(id), spec, Kind::Float { on, within, float });
        self.check_invariants();
        target
    }

    /// Places the anchors and the floats, in the order they were built, which has each after
    /// what it depends on.
    pub(super) fn place_dependents(&mut self, area: Rect, source: &mut impl Source) {
        for index in 0..self.nodes.len() {
            let node = self.nodes[index];
            let rect = match (node.kind, node.id) {
                (Kind::Anchor { of }, Some(id)) => self
                    .solved(of, index)
                    .and_then(|owner| source.anchor(id, owner)),
                (Kind::Float { on, within, float }, Some(id)) => {
                    self.float_rect(index, id, [Some(on), within], float, area, source)
                }
                (Kind::Open | Kind::Leaf | Kind::Anchor { .. } | Kind::Float { .. }, _) => continue,
            };
            self.nodes[index].place(rect);
        }
    }

    /// Where the float `id` at `index` goes, none when something it depends on isn't placed.
    fn float_rect(
        &self,
        index: usize,
        id: Id,
        [on, within]: [Option<Target>; 2],
        float: Float,
        area: Rect,
        source: &mut impl Source,
    ) -> Option<Rect> {
        let on = self.solved(on?, index)?;
        let within = match within {
            Some(bounds) => self.solved(bounds, index)?,
            None => area,
        };
        let spec = &self.nodes[index].spec;
        Some(float.place(id, on, within, spec, source))
    }

    /// Where `target` is, for the box at `index` that depends on it. None when it isn't placed,
    /// isn't of this tree as it is now or wasn't built before that box.
    fn solved(&self, target: Target, index: usize) -> Option<Rect> {
        let is_earlier = target.generation == self.generation && target.index < index;
        let node = self.nodes.get(target.index).filter(|_| is_earlier)?;
        let rect = node.is_placed.then(|| node.rect())?;
        // An anchor is the consumer's and a fixed size may be anything, so either can be backwards
        Some(Rect {
            width: rect.width.max(Fixed::ZERO),
            height: rect.height.max(Fixed::ZERO),
            ..rect
        })
    }
}

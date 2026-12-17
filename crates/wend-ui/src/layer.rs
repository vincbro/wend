//! The stack of layers an interface is made of, and the way a key goes down it.

/// What a layer did with a key it was given.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Handled {
    /// It was used, and goes no further.
    Consumed,
    /// It was no use to the layer, and goes to the one below.
    Ignored,
    /// It was used, goes no further, and the layer is done: it begins to close.
    Close,
}

/// What came of a key that went down the stack.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Press {
    /// A layer used it.
    Consumed,
    /// A layer began to close: it said it was done with the key, or the key was an escape it
    /// had no use for and it closes on those.
    Closed,
    /// No layer had a use for it, or a modal one stopped it.
    Ignored,
}

/// One layer: what the consumer keeps for it, and how it takes keys.
///
/// A layer that is `modal` is the last that gets a key, so what is under it never sees one. The
/// escape key is given to a layer like any other. A layer that `closes_on_escape` and has no use
/// for it closes, and no layer under it gets that one. A layer that is `on_top` stays over the
/// ones that aren't, whenever they are pushed.
#[derive(Debug, Clone)]
pub struct Layer<Content> {
    content: Content,
    level: Level,
    is_modal: bool,
    closes_on_escape: bool,
    phase: Phase,
}

/// How high in the stack a layer belongs. Every layer of a level is over every layer of the ones
/// before it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Level {
    Normal,
    Top,
}

/// Where a layer is in its life. It only goes forward.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Open,
    /// Told to close, and its exit has not been started.
    Closing,
    /// Its exit has been started, and it is taken away once that is over.
    Leaving,
}

impl<Content> Layer<Content> {
    /// A layer that lets what it ignores through, and that escape doesn't close.
    #[must_use]
    pub const fn new(content: Content) -> Self {
        Self {
            content,
            level: Level::Normal,
            is_modal: false,
            closes_on_escape: false,
            phase: Phase::Open,
        }
    }

    /// Stops the keys it ignores from going to the layers under it.
    #[must_use]
    pub const fn modal(mut self) -> Self {
        self.is_modal = true;
        self
    }

    /// Makes an escape it has no use for close it, and go no further.
    #[must_use]
    pub const fn closing_on_escape(mut self) -> Self {
        self.closes_on_escape = true;
        self
    }

    /// Keeps it over every layer that isn't, the ones pushed after it too, and out of what
    /// [`Stack::close_top`] and [`Stack::close_all`] close. For what is always shown over the
    /// rest, such as notifications.
    #[must_use]
    pub const fn on_top(mut self) -> Self {
        self.level = Level::Top;
        self
    }

    #[must_use]
    pub const fn is_on_top(&self) -> bool {
        matches!(self.level, Level::Top)
    }

    #[must_use]
    pub const fn is_modal(&self) -> bool {
        self.is_modal
    }

    #[must_use]
    pub const fn content(&self) -> &Content {
        &self.content
    }

    /// Whether escape is the end of it.
    #[must_use]
    pub const fn closes_on_escape(&self) -> bool {
        self.closes_on_escape
    }

    /// Whether it has been told to close, and is only shown until its exit has played.
    #[must_use]
    pub const fn is_closing(&self) -> bool {
        !matches!(self.phase, Phase::Open)
    }
}

/// Layers one over another, the first at the bottom. The order is both the one they are drawn in,
/// from the bottom up, and the one they are given keys in, from the top down.
///
/// A layer begins to close in one of three ways: it is told to (`close`, `close_top`,
/// `close_all`), it answers [`Handled::Close`], or it closes on an escape. While it is closing it
/// gets no keys, and it stays until the consumer takes it away: at once with `finish_closing`, or
/// with an animation by starting its exit with `begin_exits` and taking it away with `sweep` once
/// the exit is over.
///
/// What holds after every call: the layers that are on top are over all the others, a key is only
/// ever given to a layer that is open, from the top down, and only a layer that began to close
/// leaves the stack.
#[derive(Debug, Clone)]
pub struct Stack<Content> {
    layers: Vec<Layer<Content>>,
}

impl<Content> Default for Stack<Content> {
    fn default() -> Self {
        Self { layers: Vec::new() }
    }
}

impl<Content> Stack<Content> {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Puts `layer` over the others, except that one that isn't on top goes under those that are.
    pub fn push(&mut self, layer: Layer<Content>) {
        let at = self
            .layers
            .partition_point(|below| below.level <= layer.level);
        self.layers.insert(at, layer);
    }

    /// The layers from the bottom up, which is the order they are drawn in.
    #[must_use]
    pub fn layers(&self) -> &[Layer<Content>] {
        &self.layers
    }

    /// The topmost layer that is open and not on top, none when there is none.
    #[must_use]
    pub fn top(&self) -> Option<&Layer<Content>> {
        self.layers.get(self.top_index()?)
    }

    fn top_index(&self) -> Option<usize> {
        self.layers
            .iter()
            .rposition(|layer| !layer.is_on_top() && !layer.is_closing())
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.layers.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.layers.is_empty()
    }

    /// Tells the layer at `index` to close. It does nothing for one that isn't there or that is
    /// closing already.
    pub fn close(&mut self, index: usize) {
        if let Some(layer) = self.layers.get_mut(index)
            && layer.phase == Phase::Open
        {
            layer.phase = Phase::Closing;
        }
    }

    /// Calls `start` once for each layer that was told to close since the last call, so it can
    /// begin its exit, and it is then leaving.
    pub fn begin_exits(&mut self, mut start: impl FnMut(&mut Content)) {
        for layer in &mut self.layers {
            if layer.phase == Phase::Closing {
                layer.phase = Phase::Leaving;
                start(&mut layer.content);
            }
        }
    }

    /// Takes away the layers whose exit has begun and that `gone` says is over, and gives how
    /// many.
    pub fn sweep(&mut self, mut gone: impl FnMut(&Content) -> bool) -> usize {
        let before = self.layers.len();
        self.layers
            .retain(|layer| !(layer.phase == Phase::Leaving && gone(&layer.content)));
        before - self.layers.len()
    }

    /// Tells the topmost layer that is open and not on top to close, if there is one.
    pub fn close_top(&mut self) {
        if let Some(index) = self.top_index() {
            self.close(index);
        }
    }

    /// Tells every layer that is open and not on top to close.
    pub fn close_all(&mut self) {
        let below = self.layers.iter_mut().filter(|layer| !layer.is_on_top());
        for layer in below.filter(|layer| !layer.is_closing()) {
            layer.phase = Phase::Closing;
        }
    }

    /// Takes away every layer that began to close, however it did and wherever its exit has got
    /// to, and hands each to `closed`, from the top down. Every way of closing ends here, so what
    /// has to be done when a layer closes is written once, in `closed`.
    pub fn finish_closing(&mut self, mut closed: impl FnMut(Content)) {
        for index in (0..self.layers.len()).rev() {
            if self.layers[index].is_closing() {
                closed(self.layers.remove(index).content);
            }
        }
    }

    /// Takes a key down the stack from the top, to `handle` for each layer, until one consumes it.
    /// `is_escape` says whether the key is the one that closes layers.
    pub fn press<Key: Copy>(
        &mut self,
        key: Key,
        is_escape: bool,
        mut handle: impl FnMut(&mut Content, Key) -> Handled,
    ) -> Press {
        for index in (0..self.layers.len()).rev() {
            let layer = &mut self.layers[index];
            if layer.is_closing() {
                continue;
            }
            match handle(&mut layer.content, key) {
                Handled::Consumed => return Press::Consumed,
                Handled::Close => {
                    layer.phase = Phase::Closing;
                    return Press::Closed;
                }
                Handled::Ignored => {}
            }
            if is_escape && layer.closes_on_escape {
                layer.phase = Phase::Closing;
                return Press::Closed;
            }
            if layer.is_modal {
                return Press::Ignored;
            }
        }
        Press::Ignored
    }
}

#[cfg(test)]
mod fuzz;

#[cfg(test)]
mod tests {
    use super::*;

    /// A layer that takes the keys in `takes`, and ignores the rest.
    fn taking(takes: &'static str) -> Layer<&'static str> {
        Layer::new(takes)
    }

    fn press(stack: &mut Stack<&'static str>, key: char, is_escape: bool) -> Press {
        stack.press(key, is_escape, |takes, key| {
            if takes.contains(key) {
                Handled::Consumed
            } else {
                Handled::Ignored
            }
        })
    }

    fn open(stack: &Stack<&'static str>) -> Vec<&'static str> {
        stack
            .layers()
            .iter()
            .filter(|layer| !layer.is_closing())
            .map(|layer| *layer.content())
            .collect()
    }

    #[test]
    fn a_key_goes_down_until_a_layer_takes_it() {
        let mut stack = Stack::new();
        stack.push(taking("ab"));
        stack.push(taking("b"));

        assert_eq!(press(&mut stack, 'b', false), Press::Consumed);
        assert_eq!(press(&mut stack, 'a', false), Press::Consumed);
        assert_eq!(press(&mut stack, 'z', false), Press::Ignored);
    }

    #[test]
    fn the_top_layer_gets_a_key_first() {
        let mut stack = Stack::new();
        stack.push(taking("a"));
        stack.push(taking("a"));
        let mut seen = Vec::new();

        stack.press('a', false, |takes, _| {
            seen.push(takes.len());
            Handled::Consumed
        });

        assert_eq!(seen.len(), 1);
    }

    #[test]
    fn a_modal_layer_keeps_what_it_ignores_from_the_layers_under_it() {
        let mut stack = Stack::new();
        stack.push(taking("a"));
        stack.push(taking("b").modal());

        assert_eq!(press(&mut stack, 'a', false), Press::Ignored);
        assert_eq!(press(&mut stack, 'b', false), Press::Consumed);
    }

    #[test]
    fn escape_closes_a_layer_that_closes_on_it_and_goes_no_further() {
        let mut stack = Stack::new();
        stack.push(taking("").closing_on_escape());
        stack.push(taking("").closing_on_escape());

        assert_eq!(press(&mut stack, '\u{1b}', true), Press::Closed);

        assert_eq!(open(&stack).len(), 1, "one layer, not both");
    }

    #[test]
    fn escape_a_layer_uses_does_not_close_it() {
        let mut stack = Stack::new();
        stack.push(taking("\u{1b}").closing_on_escape());

        assert_eq!(press(&mut stack, '\u{1b}', true), Press::Consumed);

        assert_eq!(open(&stack).len(), 1);
    }

    #[test]
    fn escape_passes_down_through_a_layer_that_does_not_close_on_it() {
        let mut stack = Stack::new();
        stack.push(taking("").closing_on_escape());
        stack.push(taking("x"));

        assert_eq!(press(&mut stack, '\u{1b}', true), Press::Closed);

        assert_eq!(open(&stack), ["x"], "the one under it closed");
    }

    #[test]
    fn escape_a_layer_uses_is_not_passed_down() {
        let mut stack = Stack::new();
        stack.push(taking("").closing_on_escape());
        stack.push(taking("\u{1b}"));

        assert_eq!(press(&mut stack, '\u{1b}', true), Press::Consumed);

        assert_eq!(open(&stack).len(), 2);
    }

    #[test]
    fn escape_stops_at_a_modal_layer_that_does_not_close_on_it() {
        let mut stack = Stack::new();
        stack.push(taking("").closing_on_escape());
        stack.push(taking("").modal());

        assert_eq!(press(&mut stack, '\u{1b}', true), Press::Ignored);

        assert_eq!(open(&stack).len(), 2);
    }

    #[test]
    fn a_closing_layer_gets_no_keys_and_is_kept_until_it_is_swept() {
        let mut stack = Stack::new();
        stack.push(taking("a"));
        stack.push(taking("a").modal());
        stack.close(1);

        assert_eq!(press(&mut stack, 'a', false), Press::Consumed);
        assert_eq!(stack.len(), 2, "still there to be drawn going");
        assert_eq!(stack.sweep(|_| true), 0, "its exit has not begun");
        stack.begin_exits(|_| {});
        assert_eq!(stack.sweep(|_| false), 0, "its exit hasn't finished");
        assert_eq!(stack.sweep(|_| true), 1);
        assert_eq!(stack.len(), 1);
    }

    #[test]
    fn a_layer_that_says_it_is_done_closes_and_the_key_goes_no_further() {
        let mut stack = Stack::new();
        stack.push(taking("under"));
        stack.push(taking("over"));
        let mut given = Vec::new();

        let press = stack.press('\n', false, |name, _| {
            given.push(*name);
            Handled::Close
        });

        assert_eq!(press, Press::Closed);
        assert_eq!(given, ["over"]);
        assert_eq!(open(&stack), ["under"]);
    }

    #[test]
    fn every_closing_layer_is_handed_over_from_the_top_down() {
        let mut stack = Stack::new();
        stack.push(taking("a"));
        stack.push(taking("b"));
        stack.push(taking("c"));
        stack.close(0);
        stack.begin_exits(|_| {});
        stack.close(2);
        let mut closed = Vec::new();

        stack.finish_closing(|takes| closed.push(takes));

        assert_eq!(
            closed,
            ["c", "a"],
            "one that was leaving and one that only closed"
        );
        assert_eq!(open(&stack), ["b"]);
        assert_eq!(stack.len(), 1);
    }

    #[test]
    fn an_exit_is_begun_once_for_each_layer_that_closed() {
        let mut stack = Stack::new();
        stack.push(taking("a"));
        stack.push(taking("b"));
        stack.close(1);
        let mut begun = Vec::new();

        stack.begin_exits(|takes| begun.push(*takes));
        stack.begin_exits(|takes| begun.push(*takes));

        assert_eq!(begun, ["b"]);
    }

    #[test]
    fn a_layer_that_is_not_closing_is_never_swept() {
        let mut stack = Stack::new();
        stack.push(taking("a"));

        assert_eq!(stack.sweep(|_| true), 0);
    }

    #[test]
    fn a_layer_pushed_later_goes_under_the_ones_that_stay_on_top() {
        let mut stack = Stack::new();
        stack.push(taking("a"));
        stack.push(taking("top").on_top());
        stack.push(taking("b"));

        assert_eq!(open(&stack), ["a", "b", "top"]);
    }

    #[test]
    fn a_layer_on_top_that_has_no_use_for_a_key_passes_it_down() {
        let mut stack = Stack::new();
        stack.push(taking("").on_top());
        stack.push(taking("a").modal());

        assert_eq!(press(&mut stack, 'a', false), Press::Consumed);
    }

    #[test]
    fn closing_the_top_layer_passes_over_the_ones_that_stay_on_top() {
        let mut stack = Stack::new();
        stack.push(taking("a"));
        stack.push(taking("top").on_top());

        stack.close_top();

        assert_eq!(open(&stack), ["top"]);
    }

    #[test]
    fn the_top_of_a_stack_is_neither_on_top_nor_closing() {
        let mut stack = Stack::new();
        stack.push(taking("top").on_top());
        assert!(stack.top().is_none());

        stack.push(taking("a"));
        stack.push(taking("b"));
        stack.close(1);

        assert_eq!(stack.top().map(|layer| *layer.content()), Some("a"));
    }

    #[test]
    fn closing_all_leaves_the_layers_that_stay_on_top() {
        let mut stack = Stack::new();
        stack.push(taking("a"));
        stack.push(taking("top").on_top());
        stack.push(taking("b"));

        stack.close_all();

        assert_eq!(open(&stack), ["top"]);
    }

    #[test]
    fn closing_a_layer_on_top_by_its_index_closes_it() {
        let mut stack = Stack::new();
        stack.push(taking("top").on_top());

        stack.close(0);

        assert_eq!(open(&stack).len(), 0);
    }

    #[test]
    fn closing_a_layer_that_is_not_there_does_nothing() {
        let mut stack: Stack<&str> = Stack::new();

        stack.close(3);

        assert!(stack.is_empty());
    }
}

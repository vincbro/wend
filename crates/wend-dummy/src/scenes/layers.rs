//! A stack of layers made with `wend-ui`. The text is the bottom layer. `m` opens a menu anchored
//! under a box that `h j k l` move, and that goes above it or is kept in the window when there is
//! no room, and `d` opens a dialog that is modal. A key goes from the top layer down until one
//! uses it, so the box can be moved with the menu open and not with the dialog, `Enter` is the
//! menu's, and `Esc` closes the top layer that closes on it. A layer opens and closes by a
//! motion, and stays on screen until the one that closes has played.
//!
//! It draws only the boxes that changed, onto what it drew last. A box under a dialog draws itself
//! dimmed, so it is dirty when a dialog comes or goes.

use std::time::Duration;

use wend_term::{
    event::{Key, KeyCode},
    frame::{Area, Rect as Cells},
    style::Style,
    units,
};
use wend_ui::{
    Animator, Changes as Marks, Easing, Fixed, Float, Handled, Id, Layer, Rect, Size, Spec, Stack,
};

use crate::{
    paint::{Border, Painter, centered},
    palette,
    scene::Scene,
};

const MENU_REVEAL: Id = Id::new(1);
const DIALOG_REVEAL: Id = Id::new(2);
const TEXT: Id = Id::new(3);
const ANCHOR: Id = Id::new(4);
const COUNT: Id = Id::new(5);
const MENU: Id = Id::new(6);
/// The first id of a layer that is opened. Each gets one of its own.
const FIRST_OPENED: u32 = 10;
const OPEN: Duration = Duration::from_millis(160);
const CLOSE: Duration = Duration::from_millis(110);

const ITEMS: [&str; 4] = ["rename", "delete", "copy path", "reveal in tree"];
/// The cells of the box the menu hangs from.
const ANCHOR_WIDTH: u16 = 12;
const MENU_WIDTH: u16 = 20;
const DIALOG: (u16, u16) = (46, 9);
const MENU_ROWS: u16 = 6;
/// How far a key moves the box.
const JUMP: i32 = 3;

/// What a layer is, and what it keeps of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Panel {
    Text,
    Menu { id: Id, chosen: usize },
    Dialog { id: Id },
}

impl Panel {
    /// The motion that opens and closes the layer, none for the one that is always there.
    const fn reveal(self) -> Option<Id> {
        match self {
            Self::Text => None,
            Self::Menu { .. } => Some(MENU_REVEAL),
            Self::Dialog { .. } => Some(DIALOG_REVEAL),
        }
    }
}

/// What a key asks the scene to do, which a layer can't while the stack is lent to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Command {
    OpenMenu,
    OpenDialog,
}

pub(crate) struct Layers {
    animator: Animator,
    stack: Stack<Panel>,
    /// The box's corner in cells, from the corner of the area.
    anchor: (i32, i32),
    marks: Marks,
    /// The boxes whose data has changed since they were drawn.
    dirty: Vec<Id>,
    /// How many layers there were, and how many boxes were dimmed, at the last draw.
    count_at_draw: usize,
    dimmed_at_draw: usize,
    next_id: u32,
    /// How many boxes the last draw drew.
    drawn: usize,
}

/// What a box on screen is.
#[derive(Debug, Clone, Copy)]
enum Part {
    Text,
    Anchor,
    Count(usize),
    Menu { chosen: usize },
    Dialog,
}

/// A box to put on screen.
#[derive(Debug, Clone, Copy)]
struct Placed {
    id: Id,
    part: Part,
    cells: Cells,
}

impl Layers {
    pub(crate) fn new() -> Self {
        let mut stack = Stack::new();
        stack.push(Layer::new(Panel::Text));
        Self {
            animator: Animator::new(),
            stack,
            anchor: (8, 3),
            marks: Marks::new(units::CELL),
            dirty: Vec::new(),
            count_at_draw: 0,
            dimmed_at_draw: 0,
            next_id: FIRST_OPENED,
            drawn: 0,
        }
    }

    /// Opens the layer for `command`, and a menu that is open is closed by it.
    fn run(&mut self, command: Command, now: Duration) {
        match command {
            Command::OpenMenu => {
                let open = self.stack.layers().iter().position(|layer| {
                    matches!(layer.content(), Panel::Menu { .. }) && !layer.is_closing()
                });
                if let Some(index) = open {
                    self.stack.close(index);
                } else {
                    let menu = Panel::Menu {
                        id: self.new_id(),
                        chosen: 0,
                    };
                    let rows = Fixed::from_units(i32::from(MENU_ROWS));
                    let layer = Layer::new(menu).closing_on_escape();
                    self.open(layer, MENU_REVEAL, rows, now);
                }
            }
            Command::OpenDialog => {
                let rows = Fixed::from_units(i32::from(DIALOG.1));
                let dialog = Panel::Dialog { id: self.new_id() };
                let layer = Layer::new(dialog).modal().closing_on_escape();
                self.open(layer, DIALOG_REVEAL, rows, now);
            }
        }
    }

    fn new_id(&mut self) -> Id {
        let id = Id::new(self.next_id);
        self.next_id += 1;
        id
    }

    /// Pushes `layer`, which opens by `reveal` going from nothing to `rows`, the height it has
    /// when it is whole. It is in rows, so each step of the motion is a row more of it.
    fn open(&mut self, layer: Layer<Panel>, reveal: Id, rows: Fixed, now: Duration) {
        self.animator.set(reveal, Fixed::ZERO);
        self.animator
            .animate(now, reveal, rows, OPEN, Easing::EaseOut);
        self.stack.push(layer);
    }

    /// Sets the layers that have been told to close moving out, from how far they are open.
    fn begin_exits(&mut self, now: Duration) {
        let animator = &mut self.animator;
        self.stack.begin_exits(|panel| {
            if let Some(reveal) = panel.reveal() {
                animator.animate(now, reveal, Fixed::ZERO, CLOSE, Easing::EaseIn);
            }
        });
    }

    /// How many rows of a layer are shown, from none to the whole of it.
    fn shown(&self, panel: Panel) -> Fixed {
        panel
            .reveal()
            .map_or(Fixed::ZERO, |reveal| self.animator.value(reveal))
    }

    /// The cells of the box the menu hangs from, in the area.
    fn anchor_cells(&self, area: Cells) -> Cells {
        let (col, row) = self.anchor;
        let col = col.clamp(0, i32::from(area.area.cols.saturating_sub(ANCHOR_WIDTH)));
        let row = row.clamp(0, i32::from(area.area.rows.saturating_sub(1)));
        Cells::new(
            area.col.saturating_add(u16::try_from(col).unwrap_or(0)),
            area.row.saturating_add(u16::try_from(row).unwrap_or(0)),
            Area::new(ANCHOR_WIDTH.min(area.area.cols), 1),
        )
    }

    /// Where the menu is, with the part of it that has been shown.
    fn menu_cells(&self, area: Cells, shown: Fixed) -> Cells {
        let target = units::to_units(self.anchor_cells(area));
        let full = Spec::row().size(
            Size::units(i32::from(MENU_WIDTH)),
            Size::units(i32::try_from(ITEMS.len() + 2).unwrap_or(0)),
        );
        let whole = Float::below().place(MENU, target, units::to_units(area), &full, &mut ());
        // It opens out from the box it hangs from, whichever side it is on
        let height = shown.min(whole.height);
        let top = if whole.top < target.top {
            whole.bottom() - height
        } else {
            whole.top
        };
        units::to_cells(Rect::new(whole.left, top, whole.width, height))
    }

    /// Where the dialog is, which opens out from its middle.
    fn dialog_cells(area: Cells, shown: Fixed) -> Cells {
        let whole = centered(area, DIALOG.0, DIALOG.1);
        let rows = u16::try_from(shown.round())
            .unwrap_or(0)
            .min(whole.area.rows);
        centered(whole, whole.area.cols, rows)
    }
}

impl Scene for Layers {
    fn name(&self) -> &'static str {
        "layers"
    }

    fn enter(&mut self, _now: Duration) {
        *self = Self::new();
    }

    fn wants_escape(&self) -> bool {
        self.stack
            .layers()
            .iter()
            .any(|layer| !layer.is_closing() && layer.closes_on_escape())
    }

    fn key(&mut self, key: Key, now: Duration) {
        let mut command = None;
        let (anchor, dirty) = (&mut self.anchor, &mut self.dirty);
        self.stack
            .press(key, key.code == KeyCode::Esc, |panel, key| {
                panel.key(key, anchor, dirty, &mut command)
            });
        if let Some(command) = command {
            self.run(command, now);
        }
        self.begin_exits(now);
    }

    fn step(&mut self, now: Duration, _area: Cells) -> Option<Duration> {
        let wake = self.animator.step(now, units::CELL);
        let animator = &self.animator;
        self.stack.sweep(|panel| {
            panel
                .reveal()
                .is_none_or(|reveal| animator.value(reveal) == Fixed::ZERO)
        });
        wake
    }

    fn kept(&self, area: Cells) -> Option<Cells> {
        Some(area)
    }

    fn invalidate(&mut self) {
        self.marks.invalidate();
    }

    fn draw(&mut self, painter: &mut Painter<'_>, area: Cells) {
        let (boxes, dimmed) = self.boxes(area);
        if self.stack.len() != self.count_at_draw {
            self.dirty.push(COUNT);
        }
        self.marks.begin();
        for (at, placed) in boxes.iter().enumerate() {
            let was_dimmed = at < self.dimmed_at_draw;
            let is_dirty = self.dirty.contains(&placed.id) || was_dimmed != (at < dimmed);
            self.marks
                .mark(placed.id, units::to_units(placed.cells), is_dirty);
        }
        self.marks.finish();
        self.dirty.clear();
        self.count_at_draw = self.stack.len();
        self.dimmed_at_draw = dimmed;

        for left in self.marks.uncovered() {
            painter.fill(units::snapped_to_cells(*left), Style::NONE);
        }
        self.drawn = 0;
        for (at, placed) in boxes.iter().enumerate() {
            if !self.marks.needs_drawing(placed.id) {
                continue;
            }
            draw_part(painter, *placed);
            if at < dimmed {
                painter.restyle(placed.cells, palette::DIM);
            }
            self.drawn += 1;
        }
    }
}

impl Layers {
    /// The boxes on screen from the bottom up, and how many of them, from the bottom, are under a
    /// dialog and so are dimmed.
    fn boxes(&self, area: Cells) -> (Vec<Placed>, usize) {
        let count = self.stack.len();
        let label = Cells::new(
            area.col.saturating_add(2),
            area.row + area.area.rows.saturating_sub(1),
            Area::new(u16::try_from(layers_label(count).len()).unwrap_or(0), 1),
        );
        let mut boxes = vec![
            Placed::new(TEXT, Part::Text, area),
            Placed::new(ANCHOR, Part::Anchor, self.anchor_cells(area)),
            Placed::new(COUNT, Part::Count(count), label),
        ];
        let mut dimmed = 0;
        for layer in self.stack.layers() {
            let shown = self.shown(*layer.content());
            match *layer.content() {
                Panel::Text => {}
                Panel::Menu { id, chosen } => {
                    let cells = self.menu_cells(area, shown);
                    boxes.push(Placed::new(id, Part::Menu { chosen }, cells));
                }
                Panel::Dialog { id } => {
                    dimmed = dimmed_under(shown, boxes.len(), dimmed);
                    let cells = Self::dialog_cells(area, shown);
                    boxes.push(Placed::new(id, Part::Dialog, cells));
                }
            }
        }
        (boxes, dimmed)
    }
}

impl Placed {
    fn new(id: Id, part: Part, cells: Cells) -> Self {
        Self { id, part, cells }
    }
}

/// How many boxes are dimmed once a dialog that is `shown` this far is put over `under` of them,
/// where `dimmed` already were.
fn dimmed_under(shown: Fixed, under: usize, dimmed: usize) -> usize {
    if shown > Fixed::ZERO { under } else { dimmed }
}

fn layers_label(count: usize) -> String {
    format!(" {count} layers ")
}

/// Draws the box `placed`, all of its cells and none outside them.
fn draw_part(painter: &mut Painter<'_>, placed: Placed) {
    let cells = placed.cells;
    painter.fill(cells, Style::NONE);
    match placed.part {
        Part::Text => draw_text(painter, cells),
        Part::Anchor => {
            painter.fill(cells, palette::CHOSEN);
            painter.text(cells.col + 1, cells.row, "anchor", palette::TITLE);
        }
        Part::Count(count) => {
            painter.text(cells.col, cells.row, &layers_label(count), palette::DIM);
        }
        Part::Menu { chosen } => draw_menu(painter, cells, chosen),
        Part::Dialog => draw_dialog(painter, cells),
    }
}

fn draw_text(painter: &mut Painter<'_>, area: Cells) {
    painter.boxed(area, Border::Rounded, palette::BORDER, "text");
    painter.lines(
        area.inset(1),
        &[
            "",
            "",
            "",
            "",
            "",
            "",
            "  Every layer takes the keys the one over it ignored.",
            "",
            "  h j k l   move the box          m   open or close the menu",
            "  d         open the dialog       Esc close the top layer that closes on it",
        ],
    );
}

fn draw_menu(painter: &mut Painter<'_>, cells: Cells, chosen: usize) {
    painter.boxed(cells, Border::Rounded, palette::BORDER, "");
    let inside = cells.inset(1);
    for (row, item) in (0..).zip(ITEMS.iter().take(usize::from(inside.area.rows))) {
        let style = if usize::from(row) == chosen {
            palette::CHOSEN
        } else {
            palette::PLAIN
        };
        painter.fill(
            Cells::new(inside.col, inside.row + row, Area::new(inside.area.cols, 1)),
            style,
        );
        painter.text(inside.col + 1, inside.row + row, item, style);
    }
}

fn draw_dialog(painter: &mut Painter<'_>, cells: Cells) {
    painter.boxed(cells, Border::Double, palette::WARNING, "delete file");
    painter.lines(
        cells.inset(2),
        &[
            "This takes every other key while it is open,",
            "because it is modal: h, j, k and l do nothing,",
            "and the layer under it does not hear of them.",
            "",
            "Esc closes it.",
        ],
    );
}

impl Panel {
    /// What the layer does with `key`.
    fn key(
        &mut self,
        key: Key,
        anchor: &mut (i32, i32),
        dirty: &mut Vec<Id>,
        command: &mut Option<Command>,
    ) -> Handled {
        match (self, key.code) {
            (Self::Text, KeyCode::Char('h')) => anchor.0 -= JUMP,
            (Self::Text, KeyCode::Char('l')) => anchor.0 += JUMP,
            (Self::Text, KeyCode::Char('k')) => anchor.1 -= JUMP,
            (Self::Text, KeyCode::Char('j')) => anchor.1 += JUMP,
            (Self::Text, KeyCode::Char('m')) => *command = Some(Command::OpenMenu),
            (Self::Text, KeyCode::Char('d')) => *command = Some(Command::OpenDialog),
            (Self::Menu { id, chosen }, KeyCode::Enter) => {
                *chosen = (*chosen + 1) % ITEMS.len();
                dirty.push(*id);
            }
            _ => return Handled::Ignored,
        }
        Handled::Consumed
    }
}

#[cfg(test)]
mod tests {
    use wend_term::frame::Frame;

    use super::*;

    fn area() -> Cells {
        Cells::new(0, 0, Area::new(80, 24))
    }

    fn press(scene: &mut Layers, character: char, now: Duration) {
        scene.key(Key::new(KeyCode::Char(character)), now);
    }

    fn escape(scene: &mut Layers, now: Duration) {
        scene.key(Key::new(KeyCode::Esc), now);
    }

    /// Steps the scene until nothing moves, from `now`, and gives the time it stopped at.
    fn settle(scene: &mut Layers, mut now: Duration) -> Duration {
        while let Some(next) = scene.step(now, area()) {
            now = next;
        }
        now
    }

    #[test]
    fn escape_is_not_wanted_until_a_layer_that_closes_on_it_is_open() {
        let mut scene = Layers::new();
        assert!(!scene.wants_escape());

        press(&mut scene, 'm', Duration::ZERO);

        assert!(scene.wants_escape());
    }

    #[test]
    fn a_menu_opens_and_escape_closes_it_once_its_exit_has_played() {
        let mut scene = Layers::new();
        press(&mut scene, 'm', Duration::ZERO);
        let now = settle(&mut scene, Duration::ZERO);
        assert_eq!(scene.stack.len(), 2);

        escape(&mut scene, now);
        assert_eq!(scene.stack.len(), 2, "still shown while it leaves");
        settle(&mut scene, now);

        assert_eq!(scene.stack.len(), 1);
        assert!(!scene.wants_escape());
    }

    #[test]
    fn the_box_moves_with_the_menu_open_and_not_with_the_dialog_open() {
        let mut scene = Layers::new();
        press(&mut scene, 'm', Duration::ZERO);
        let before = scene.anchor;
        press(&mut scene, 'l', Duration::ZERO);
        assert_eq!(scene.anchor.0, before.0 + JUMP, "the menu ignored it");

        press(&mut scene, 'd', Duration::ZERO);
        press(&mut scene, 'l', Duration::ZERO);
        assert_eq!(scene.anchor.0, before.0 + JUMP, "the dialog kept it");
    }

    #[test]
    fn the_menu_goes_above_its_box_when_there_is_no_room_below() {
        let mut scene = Layers::new();
        scene.anchor = (8, 22);
        let whole = Fixed::from_units(i32::from(MENU_ROWS));

        let menu = scene.menu_cells(area(), whole);
        let anchor = scene.anchor_cells(area());

        assert!(menu.row + menu.area.rows <= anchor.row, "{menu:?}");
    }

    #[test]
    fn the_menu_is_kept_in_the_window() {
        let mut scene = Layers::new();
        scene.anchor = (79, 3);

        let menu = scene.menu_cells(area(), Fixed::from_units(i32::from(MENU_ROWS)));

        assert!(menu.col + menu.area.cols <= 80, "{menu:?}");
    }

    #[test]
    fn a_dialog_opens_from_its_middle() {
        let rows = i32::from(DIALOG.1);

        let cells = Layers::dialog_cells(area(), Fixed::from_units(rows / 2));
        let whole = Layers::dialog_cells(area(), Fixed::from_units(rows));

        assert!(cells.area.rows < whole.area.rows);
        assert_eq!(
            cells.row + cells.area.rows / 2,
            whole.row + whole.area.rows / 2
        );
    }

    fn cells(frame: &Frame) -> Vec<String> {
        frame
            .iter()
            .map(|(_, cell)| format!("{:?}", (cell.grapheme, cell.style, cell.covered)))
            .collect()
    }

    #[track_caller]
    fn draws_what_a_full_draw_would(scene: &mut Layers, kept: &mut Frame) {
        scene.draw(&mut Painter::new(kept), area());
        let mut whole = Frame::new(area().area, None);
        scene.invalidate();
        scene.draw(&mut Painter::new(&mut whole), area());
        assert_eq!(cells(kept), cells(&whole));
    }

    #[test]
    fn what_is_drawn_onto_the_frame_before_is_what_a_full_draw_would_be() {
        let mut scene = Layers::new();
        let mut kept = Frame::new(area().area, None);
        let mut now = Duration::ZERO;
        draws_what_a_full_draw_would(&mut scene, &mut kept);
        // The menu and the dialog, opened and closed, with the box moved under and over them
        let characters = "mjj\nlm!llmd!kd!hm\n!!";
        for character in characters.chars() {
            let code = match character {
                '!' => KeyCode::Esc,
                '\n' => KeyCode::Enter,
                other => KeyCode::Char(other),
            };
            scene.key(Key::new(code), now);
            draws_what_a_full_draw_would(&mut scene, &mut kept);
            while let Some(next) = scene.step(now, area()) {
                now = next;
                draws_what_a_full_draw_would(&mut scene, &mut kept);
            }
            draws_what_a_full_draw_would(&mut scene, &mut kept);
        }
    }

    /// How many boxes a draw draws after `key`, with the menu open and still.
    fn drawn_after(code: KeyCode) -> usize {
        let mut scene = Layers::new();
        let mut frame = Frame::new(area().area, None);
        press(&mut scene, 'm', Duration::ZERO);
        let now = settle(&mut scene, Duration::ZERO);
        scene.draw(&mut Painter::new(&mut frame), area());
        scene.key(Key::new(code), now);
        scene.draw(&mut Painter::new(&mut frame), area());
        scene.drawn
    }

    #[test]
    fn a_key_that_changes_nothing_draws_nothing() {
        assert_eq!(drawn_after(KeyCode::Char('x')), 0);
    }

    #[test]
    fn choosing_in_the_menu_draws_only_the_menu() {
        assert_eq!(drawn_after(KeyCode::Enter), 1);
    }

    #[test]
    fn a_menu_that_is_opened_again_is_closed() {
        let mut scene = Layers::new();
        press(&mut scene, 'm', Duration::ZERO);
        let now = settle(&mut scene, Duration::ZERO);

        press(&mut scene, 'm', now);
        settle(&mut scene, now);

        assert_eq!(scene.stack.len(), 1);
    }
}

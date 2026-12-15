//! A stack of layers made with `wend-ui`. The text is the bottom layer. `m` opens a menu anchored
//! under a box that `h j k l` move, and that goes above it or is kept in the window when there is
//! no room, and `d` opens a dialog that is modal. A key goes from the top layer down until one
//! uses it, so the box can be moved with the menu open and not with the dialog, `Enter` is the
//! menu's, and `Esc` closes the top layer that closes on it. A layer opens and closes by a
//! motion, and stays on screen until the one that closes has played.

use std::time::Duration;

use wend_term::{
    event::{Key, KeyCode},
    frame::{Area, Rect as Cells},
};
use wend_ui::{Align, Animator, Easing, Extent, Fixed, Handled, Id, Layer, Side, Stack, float};

use crate::{
    paint::{Border, Painter, centered},
    palette,
    scene::Scene,
    units::{CELL, to_cells, to_units},
};

const MENU_REVEAL: Id = Id::new(1);
const DIALOG_REVEAL: Id = Id::new(2);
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
    Menu { chosen: usize },
    Dialog,
}

impl Panel {
    /// The motion that opens and closes the layer, none for the one that is always there.
    const fn reveal(self) -> Option<Id> {
        match self {
            Self::Text => None,
            Self::Menu { .. } => Some(MENU_REVEAL),
            Self::Dialog => Some(DIALOG_REVEAL),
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
}

impl Layers {
    pub(crate) fn new() -> Self {
        let mut stack = Stack::new();
        stack.push(Layer::new(Panel::Text));
        Self {
            animator: Animator::new(),
            stack,
            anchor: (8, 3),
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
                    let menu = Panel::Menu { chosen: 0 };
                    let rows = Fixed::from_units(i32::from(MENU_ROWS));
                    let layer = Layer::new(menu).closing_on_escape();
                    self.open(layer, MENU_REVEAL, rows, now);
                }
            }
            Command::OpenDialog => {
                let rows = Fixed::from_units(i32::from(DIALOG.1));
                let layer = Layer::new(Panel::Dialog).modal().closing_on_escape();
                self.open(layer, DIALOG_REVEAL, rows, now);
            }
        }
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
        let target = to_units(self.anchor_cells(area));
        let full = Extent::new(
            Fixed::from_units(i32::from(MENU_WIDTH)),
            Fixed::from_units(i32::try_from(ITEMS.len() + 2).unwrap_or(0)),
        );
        let whole = float(target, full, to_units(area), Side::Below, Align::Start);
        // It opens out from the box it hangs from, whichever side it is on
        let height = shown.min(whole.height);
        let top = if whole.top < target.top {
            whole.bottom() - height
        } else {
            whole.top
        };
        to_cells(wend_ui::Rect::new(whole.left, top, whole.width, height))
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
        let anchor = &mut self.anchor;
        self.stack
            .press(key, key.code == KeyCode::Esc, |panel, key| {
                panel.key(key, anchor, &mut command)
            });
        if let Some(command) = command {
            self.run(command, now);
        }
        self.begin_exits(now);
    }

    fn step(&mut self, now: Duration, _area: Cells) -> Option<Duration> {
        let wake = self.animator.step(now, CELL);
        let animator = &self.animator;
        self.stack.sweep(|panel| {
            panel
                .reveal()
                .is_none_or(|reveal| animator.value(reveal) == Fixed::ZERO)
        });
        wake
    }

    fn draw(&mut self, painter: &mut Painter<'_>, area: Cells) {
        for layer in self.stack.layers() {
            self.draw_layer(painter, area, *layer.content());
        }
    }
}

impl Layers {
    fn draw_layer(&self, painter: &mut Painter<'_>, area: Cells, panel: Panel) {
        let shown = self.shown(panel);
        match panel {
            Panel::Text => self.draw_text(painter, area),
            Panel::Menu { chosen, .. } => {
                draw_menu(painter, self.menu_cells(area, shown), chosen);
            }
            Panel::Dialog => {
                // What is under a modal layer is dimmed, as far as it has opened
                if shown > Fixed::ZERO {
                    painter.restyle(area, palette::DIM);
                }
                draw_dialog(painter, Self::dialog_cells(area, shown));
            }
        }
    }

    fn draw_text(&self, painter: &mut Painter<'_>, area: Cells) {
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
        let anchor = self.anchor_cells(area);
        painter.fill(anchor, palette::CHOSEN);
        painter.text(anchor.col + 1, anchor.row, "anchor", palette::TITLE);
        let layers = format!(" {} layers ", self.stack.len());
        let row = area.row + area.area.rows.saturating_sub(1);
        painter.text(area.col + 2, row, &layers, palette::DIM);
    }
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
    fn key(&mut self, key: Key, anchor: &mut (i32, i32), command: &mut Option<Command>) -> Handled {
        match (self, key.code) {
            (Self::Text, KeyCode::Char('h')) => anchor.0 -= JUMP,
            (Self::Text, KeyCode::Char('l')) => anchor.0 += JUMP,
            (Self::Text, KeyCode::Char('k')) => anchor.1 -= JUMP,
            (Self::Text, KeyCode::Char('j')) => anchor.1 += JUMP,
            (Self::Text, KeyCode::Char('m')) => *command = Some(Command::OpenMenu),
            (Self::Text, KeyCode::Char('d')) => *command = Some(Command::OpenDialog),
            (Self::Menu { chosen, .. }, KeyCode::Enter) => *chosen = (*chosen + 1) % ITEMS.len(),
            _ => return Handled::Ignored,
        }
        Handled::Consumed
    }
}

#[cfg(test)]
mod tests {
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

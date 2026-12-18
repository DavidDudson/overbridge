//! What a terminal event does: bytes for the program, or a move of the selection or the history.

use ob_terminal::{
    CellPoint, CellSide, InputModes, Modifiers, MouseButton, MouseEvent, MouseKind, MouseTracking,
    ScrollBy, SelectionKind, Wheel, WheelDirection, encode_key, encode_mouse, encode_wheel_arrows,
};

use crate::view::{PointerPhase, TerminalEvent};

/// A change of the screen the reader thread makes, since it owns the screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Command {
    /// The pane holds this many cells now.
    Resize {
        /// Width in cells.
        columns: u16,
        /// Height in rows.
        rows: u16,
    },
    /// Start a selection.
    Begin {
        /// Simple, word or line.
        kind: SelectionKind,
        /// The cell.
        cell: CellPoint,
        /// The half of the cell.
        side: CellSide,
    },
    /// Extend the selection.
    Extend {
        /// The cell.
        cell: CellPoint,
        /// The half of the cell.
        side: CellSide,
    },
    /// Move the viewport in the history.
    Scroll(ScrollBy),
    /// Drop the selection.
    Deselect,
}

/// What to do for one event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Action {
    /// Write these bytes to the program.
    Write(Vec<u8>),
    /// Change the screen.
    Command(Command),
}

/// Wheel reports sent for one scroll, so a fast wheel cannot flood the program.
const MAX_WHEEL_REPORTS: usize = 20;

const fn selection_kind(clicks: usize) -> SelectionKind {
    match clicks {
        0 | 1 => SelectionKind::Simple,
        2 => SelectionKind::Word,
        _ => SelectionKind::Line,
    }
}

fn report(
    kind: MouseKind,
    cell: CellPoint,
    modifiers: Modifiers,
    modes: InputModes,
) -> Option<Action> {
    let event = MouseEvent {
        kind,
        column: cell.column,
        row: cell.row,
        modifiers,
    };
    encode_mouse(&event, modes).map(Action::Write)
}

fn pointer(
    (phase, button): (PointerPhase, MouseButton),
    (cell, side): (CellPoint, CellSide),
    modifiers: Modifiers,
    clicks: usize,
    modes: InputModes,
) -> Vec<Action> {
    let reported = modes.mouse != MouseTracking::Off && !modifiers.contains(Modifiers::SHIFT);
    if reported {
        let kind = match phase {
            PointerPhase::Down => MouseKind::Press(button),
            PointerPhase::Drag => MouseKind::Drag(button),
            PointerPhase::Up => MouseKind::Release(button),
        };
        return report(kind, cell, modifiers, modes).into_iter().collect();
    }
    if button != MouseButton::Left {
        return Vec::new();
    }
    match phase {
        PointerPhase::Down => vec![Action::Command(Command::Begin {
            kind: selection_kind(clicks),
            cell,
            side,
        })],
        PointerPhase::Drag => vec![Action::Command(Command::Extend { cell, side })],
        PointerPhase::Up => Vec::new(),
    }
}

fn scroll(lines: i32, cell: CellPoint, modifiers: Modifiers, modes: InputModes) -> Vec<Action> {
    let direction = if lines < 0 {
        WheelDirection::Up
    } else {
        WheelDirection::Down
    };
    let count = usize::try_from(lines.unsigned_abs()).unwrap_or(usize::MAX);
    match modes.wheel {
        Wheel::Report => (0..count.min(MAX_WHEEL_REPORTS))
            .filter_map(|_| report(MouseKind::Wheel(direction), cell, modifiers, modes))
            .collect(),
        Wheel::Arrows => vec![Action::Write(encode_wheel_arrows(direction, count, modes))],
        Wheel::Viewport => vec![Action::Command(Command::Scroll(ScrollBy::Lines(
            lines.saturating_neg(),
        )))],
    }
}

/// Typing writes to the program, shows the live screen again and drops a selection; nothing to write does none of it.
fn typed(bytes: Vec<u8>) -> Vec<Action> {
    if bytes.is_empty() {
        return Vec::new();
    }
    vec![
        Action::Write(bytes),
        Action::Command(Command::Scroll(ScrollBy::Bottom)),
        Action::Command(Command::Deselect),
    ]
}

/// The actions for one event of the view, given what the program asked for.
#[must_use]
pub(crate) fn route(event: &TerminalEvent, modes: InputModes) -> Vec<Action> {
    match event {
        TerminalEvent::Key(key) => typed(encode_key(key, modes)),
        TerminalEvent::Text(text) => typed(text.as_bytes().to_vec()),
        TerminalEvent::Resize { columns, rows } => vec![Action::Command(Command::Resize {
            columns: *columns,
            rows: *rows,
        })],
        TerminalEvent::Pointer {
            phase,
            button,
            cell,
            side,
            modifiers,
            clicks,
        } => pointer(
            (*phase, *button),
            (*cell, *side),
            *modifiers,
            *clicks,
            modes,
        ),
        TerminalEvent::Scroll {
            lines,
            cell,
            modifiers,
        } => scroll(*lines, *cell, *modifiers, modes),
    }
}

#[cfg(test)]
mod tests {
    use ob_terminal::{Key, KeyEvent, MouseEncoding};
    use pretty_assertions::assert_eq;

    use super::*;

    const ORIGIN: CellPoint = CellPoint { row: 1, column: 2 };

    fn press(phase: PointerPhase, clicks: usize, modifiers: Modifiers) -> TerminalEvent {
        TerminalEvent::Pointer {
            phase,
            button: MouseButton::Left,
            cell: ORIGIN,
            side: CellSide::Left,
            modifiers,
            clicks,
        }
    }

    fn wheel(lines: i32) -> TerminalEvent {
        TerminalEvent::Scroll {
            lines,
            cell: ORIGIN,
            modifiers: Modifiers::NONE,
        }
    }

    fn mouse_modes(tracking: MouseTracking) -> InputModes {
        InputModes {
            mouse: tracking,
            mouse_encoding: MouseEncoding::Sgr,
            ..InputModes::DEFAULT
        }
    }

    fn typed_out(bytes: &[u8]) -> Vec<Action> {
        vec![
            Action::Write(bytes.to_vec()),
            Action::Command(Command::Scroll(ScrollBy::Bottom)),
            Action::Command(Command::Deselect),
        ]
    }

    fn written(bytes: &[u8]) -> Vec<Action> {
        vec![Action::Write(bytes.to_vec())]
    }

    #[test]
    fn typing_becomes_bytes() {
        let modes = InputModes::DEFAULT;
        assert_eq!(
            route(&TerminalEvent::Key(KeyEvent::typed('a', "a")), modes),
            typed_out(b"a")
        );
        assert_eq!(
            route(&TerminalEvent::Key(KeyEvent::press(Key::Up)), modes),
            typed_out(b"\x1b[A")
        );
        assert_eq!(
            route(&TerminalEvent::Text("é".to_owned()), modes),
            typed_out("é".as_bytes())
        );
        assert_eq!(
            route(
                &TerminalEvent::Key(
                    KeyEvent::press(Key::Enter).of_kind(ob_terminal::KeyKind::Release)
                ),
                modes
            ),
            Vec::new()
        );
    }

    #[test]
    fn a_click_selects_or_reports_by_mode() {
        let down = |clicks, modifiers| press(PointerPhase::Down, clicks, modifiers);
        let begin = |kind| {
            vec![Action::Command(Command::Begin {
                kind,
                cell: ORIGIN,
                side: CellSide::Left,
            })]
        };
        let off = InputModes::DEFAULT;
        assert_eq!(
            route(&down(1, Modifiers::NONE), off),
            begin(SelectionKind::Simple)
        );
        assert_eq!(
            route(&down(2, Modifiers::NONE), off),
            begin(SelectionKind::Word)
        );
        assert_eq!(
            route(&down(3, Modifiers::NONE), off),
            begin(SelectionKind::Line)
        );
        let tracking = mouse_modes(MouseTracking::Click);
        assert_eq!(
            route(&down(1, Modifiers::NONE), tracking),
            written(b"\x1b[<0;3;2M")
        );
        assert_eq!(
            route(&press(PointerPhase::Up, 1, Modifiers::NONE), tracking),
            written(b"\x1b[<0;3;2m")
        );
        assert_eq!(
            route(&down(1, Modifiers::SHIFT), tracking),
            begin(SelectionKind::Simple)
        );
    }

    #[test]
    fn a_drag_extends_only_when_the_program_is_not_listening() {
        let drag = press(PointerPhase::Drag, 1, Modifiers::NONE);
        assert_eq!(
            route(&drag, InputModes::DEFAULT),
            vec![Action::Command(Command::Extend {
                cell: ORIGIN,
                side: CellSide::Left
            })]
        );
        assert_eq!(
            route(&drag, mouse_modes(MouseTracking::Drag)),
            written(b"\x1b[<32;3;2M")
        );
        assert_eq!(route(&drag, mouse_modes(MouseTracking::Click)), Vec::new());
    }

    #[test]
    fn the_wheel_follows_the_wheel_mode() {
        let viewport = InputModes::DEFAULT;
        let arrows = InputModes {
            wheel: Wheel::Arrows,
            ..InputModes::DEFAULT
        };
        let report = InputModes {
            wheel: Wheel::Report,
            ..mouse_modes(MouseTracking::Click)
        };
        assert_eq!(
            route(&wheel(-3), viewport),
            vec![Action::Command(Command::Scroll(ScrollBy::Lines(3)))]
        );
        assert_eq!(
            route(&wheel(2), viewport),
            vec![Action::Command(Command::Scroll(ScrollBy::Lines(-2)))]
        );
        assert_eq!(route(&wheel(-2), arrows), written(b"\x1b[A\x1b[A"));
        assert_eq!(
            route(&wheel(-2), report),
            vec![
                Action::Write(b"\x1b[<64;3;2M".to_vec()),
                Action::Write(b"\x1b[<64;3;2M".to_vec())
            ]
        );
    }

    #[test]
    fn a_resize_is_a_command() {
        assert_eq!(
            route(
                &TerminalEvent::Resize {
                    columns: 80,
                    rows: 24
                },
                InputModes::DEFAULT
            ),
            vec![Action::Command(Command::Resize {
                columns: 80,
                rows: 24
            })]
        );
    }
}

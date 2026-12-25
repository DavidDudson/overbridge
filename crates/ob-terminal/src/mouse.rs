use crate::key::Modifiers;
use crate::modes::{InputModes, MouseEncoding, MouseTracking};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseButton {
    Left,
    Middle,
    Right,
}

impl MouseButton {
    const fn code(self) -> u16 {
        match self {
            Self::Left => 0,
            Self::Middle => 1,
            Self::Right => 2,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WheelDirection {
    Up,
    Down,
    Left,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseKind {
    Press(MouseButton),
    Release(MouseButton),
    Drag(MouseButton),
    Move,
    Wheel(WheelDirection),
}

/// In cells. The caller drops a move that stays in the same cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MouseEvent {
    pub kind: MouseKind,
    /// From zero.
    pub column: usize,
    /// From zero.
    pub row: usize,
    pub modifiers: Modifiers,
}

/// Per wheel event, so a fast trackpad flick cannot flood the program.
const MAX_WHEEL_ARROWS: usize = 20;
const MOTION: u16 = 32;
const WHEEL: u16 = 64;
const NO_BUTTON: u16 = 3;
const SHIFT_BIT: u16 = 4;
const ALT_BIT: u16 = 8;
const CONTROL_BIT: u16 = 16;

fn wanted(kind: MouseKind, tracking: MouseTracking) -> bool {
    match kind {
        MouseKind::Press(_) | MouseKind::Release(_) | MouseKind::Wheel(_) => {
            tracking != MouseTracking::Off
        }
        MouseKind::Drag(_) => matches!(tracking, MouseTracking::Drag | MouseTracking::Motion),
        MouseKind::Move => tracking == MouseTracking::Motion,
    }
}

fn button_code(kind: MouseKind, encoding: MouseEncoding) -> u16 {
    match kind {
        MouseKind::Press(button) => button.code(),
        MouseKind::Release(button) if encoding == MouseEncoding::Sgr => button.code(),
        MouseKind::Release(_) => NO_BUTTON,
        MouseKind::Drag(button) => button.code().saturating_add(MOTION),
        MouseKind::Move => NO_BUTTON.saturating_add(MOTION),
        MouseKind::Wheel(direction) => WHEEL.saturating_add(match direction {
            WheelDirection::Up => 0,
            WheelDirection::Down => 1,
            WheelDirection::Left => 2,
            WheelDirection::Right => 3,
        }),
    }
}

fn modifier_bits(mods: Modifiers) -> u16 {
    [
        (Modifiers::SHIFT, SHIFT_BIT),
        (Modifiers::ALT, ALT_BIT),
        (Modifiers::CONTROL, CONTROL_BIT),
    ]
    .iter()
    .filter(|(modifier, _)| mods.contains(*modifier))
    .fold(0, |bits, (_, bit)| bits | bit)
}

/// None when the program did not ask for this kind of event (the host then handles it) or the coordinates do not
/// fit the encoding.
#[must_use]
pub fn encode_mouse(event: &MouseEvent, modes: InputModes) -> Option<Vec<u8>> {
    if !wanted(event.kind, modes.mouse) {
        return None;
    }
    let code = button_code(event.kind, modes.mouse_encoding) | modifier_bits(event.modifiers);
    match modes.mouse_encoding {
        MouseEncoding::Sgr => {
            let last = if matches!(event.kind, MouseKind::Release(_)) {
                'm'
            } else {
                'M'
            };
            Some(
                format!(
                    "\x1b[<{code};{};{}{last}",
                    event.column.saturating_add(1),
                    event.row.saturating_add(1)
                )
                .into_bytes(),
            )
        }
        MouseEncoding::Normal => {
            let mut out = b"\x1b[M".to_vec();
            out.push(u8::try_from(code.saturating_add(32)).ok()?);
            out.push(u8::try_from(event.column.saturating_add(33)).ok()?);
            out.push(u8::try_from(event.row.saturating_add(33)).ok()?);
            Some(out)
        }
        MouseEncoding::Utf8 => {
            let mut text = String::from("\x1b[M");
            for value in [
                usize::from(code).saturating_add(32),
                event.column.saturating_add(33),
                event.row.saturating_add(33),
            ] {
                text.push(char::from_u32(u32::try_from(value).ok()?)?);
            }
            Some(text.into_bytes())
        }
    }
}

/// `lines` presses of up or down on the alternate screen with alternate scroll; left and right send nothing.
#[must_use]
pub fn encode_wheel_arrows(direction: WheelDirection, lines: usize, modes: InputModes) -> Vec<u8> {
    let letter = match direction {
        WheelDirection::Up => 'A',
        WheelDirection::Down => 'B',
        WheelDirection::Left | WheelDirection::Right => return Vec::new(),
    };
    let introducer = if modes.application_cursor { 'O' } else { '[' };
    format!("\x1b{introducer}{letter}")
        .repeat(lines.min(MAX_WHEEL_ARROWS))
        .into_bytes()
}

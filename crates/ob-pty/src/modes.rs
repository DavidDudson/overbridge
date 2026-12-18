//! Terminal modes a replay must restore.
//!
//! The scrollback is a byte ring, so once it wraps, the sequences that switched on bracketed paste, mouse reporting or
//! the kitty keyboard protocol are gone and a reattaching client would start in the wrong mode. [`Modes`] watches the
//! output for those switches and writes the current state back as a short tail after the replay. It parses nothing
//! else: a parsed screen stays a per-client concern, held only for the terminal that is visible.

/// DEC private modes that change what a terminal sends or how a client must read input.
const TRACKED: [u16; 11] = [1, 25, 1000, 1002, 1003, 1004, 1005, 1006, 1015, 1016, 2004];
/// Cursor visibility is the one tracked mode that starts on.
const CURSOR_VISIBLE: u16 = 25;
/// Entries the kitty keyboard stack keeps; the protocol asks terminals to bound it.
const KITTY_DEPTH: usize = 32;
/// Longest parameter list read; anything longer is not one of ours.
const PARAM_CAP: usize = 96;
const ESC: u8 = 0x1b;
const CAN: u8 = 0x18;
const SUB: u8 = 0x1a;

#[derive(Debug, Clone, PartialEq, Eq)]
enum Stage {
    Ground,
    Escape,
    Csi {
        prefix: Option<u8>,
        params: Vec<u8>,
    },
    /// A sequence this tracker does not read: skipped up to its final byte.
    Skip,
}

/// What the output has switched on so far.
#[derive(Debug, Clone)]
pub struct Modes {
    stage: Stage,
    active: Vec<u16>,
    /// Kitty keyboard flags: the base entry, then one per push.
    kitty: Vec<u32>,
}

impl Default for Modes {
    fn default() -> Self {
        Self {
            stage: Stage::Ground,
            active: vec![CURSOR_VISIBLE],
            kitty: vec![0],
        }
    }
}

fn numbers(params: &[u8]) -> Vec<Option<u32>> {
    params
        .split(|byte| *byte == b';')
        .map(|part| {
            std::str::from_utf8(part)
                .ok()
                .and_then(|text| text.parse().ok())
        })
        .collect()
}

impl Modes {
    /// Read a chunk of output. A sequence split across chunks is finished by the next call.
    pub fn feed(&mut self, bytes: &[u8]) {
        let mut rest = bytes;
        while let Some((byte, tail)) = self.next_interesting(rest).and_then(<[u8]>::split_first) {
            self.step(*byte);
            rest = tail;
        }
    }

    /// In the ground state, skip to the next escape: plain output is most of the stream.
    fn next_interesting<'bytes>(&self, rest: &'bytes [u8]) -> Option<&'bytes [u8]> {
        if self.stage != Stage::Ground {
            return Some(rest);
        }
        let at = rest.iter().position(|byte| *byte == ESC)?;

        rest.get(at..)
    }

    fn step(&mut self, byte: u8) {
        let stage = std::mem::replace(&mut self.stage, Stage::Ground);
        self.stage = match (stage, byte) {
            (Stage::Ground | Stage::Escape | Stage::Csi { .. } | Stage::Skip, ESC) => Stage::Escape,
            (Stage::Csi { .. } | Stage::Skip, CAN | SUB) => Stage::Ground,
            (Stage::Escape, b'[') => Stage::Csi {
                prefix: None,
                params: Vec::new(),
            },
            (Stage::Escape, b'c') => {
                *self = Self::default();
                Stage::Ground
            }
            (
                Stage::Csi {
                    prefix: None,
                    params,
                },
                b'<'..=b'?',
            ) if params.is_empty() => Stage::Csi {
                prefix: Some(byte),
                params,
            },
            (Stage::Csi { prefix, mut params }, b'0'..=b';') if params.len() < PARAM_CAP => {
                params.push(byte);
                Stage::Csi { prefix, params }
            }
            (Stage::Csi { prefix, params }, b'@'..=b'~') => {
                self.dispatch(prefix, &params, byte);
                Stage::Ground
            }
            (stage @ (Stage::Csi { .. } | Stage::Skip), 0..=0x1f) => stage,
            (Stage::Csi { .. } | Stage::Skip, 0x20..=0x3f) => Stage::Skip,
            (Stage::Skip | Stage::Ground | Stage::Escape | Stage::Csi { .. }, _) => Stage::Ground,
        };
    }

    fn dispatch(&mut self, prefix: Option<u8>, params: &[u8], last: u8) {
        let values = numbers(params);
        let first = values.first().copied().flatten();
        match (prefix, last) {
            (Some(b'?'), b'h' | b'l') => {
                for mode in values.into_iter().flatten() {
                    self.private(u16::try_from(mode).unwrap_or(0), last == b'h');
                }
            }
            (Some(b'>'), b'u') => self.kitty_push(first.unwrap_or(0)),
            (Some(b'<'), b'u') => self.kitty_pop(first.unwrap_or(1)),
            (Some(b'='), b'u') => {
                let how = values.get(1).copied().flatten().unwrap_or(1);
                self.kitty_set(first.unwrap_or(0), how);
            }
            _ => {}
        }
    }

    fn kitty_push(&mut self, flags: u32) {
        if self.kitty.len() >= KITTY_DEPTH {
            self.kitty.remove(1);
        }
        self.kitty.push(flags);
    }

    fn kitty_pop(&mut self, count: u32) {
        let keep = usize::try_from(count)
            .map_or(1, |popped| self.kitty.len().saturating_sub(popped).max(1));
        self.kitty.truncate(keep);
    }

    fn kitty_set(&mut self, flags: u32, how: u32) {
        if let Some(top) = self.kitty.last_mut() {
            *top = match how {
                2 => *top | flags,
                3 => *top & !flags,
                _ => flags,
            };
        }
    }

    fn private(&mut self, mode: u16, on: bool) {
        if !TRACKED.contains(&mode) {
            return;
        }
        self.active.retain(|held| *held != mode);
        if on {
            self.active.push(mode);
        }
    }

    /// The bytes that put a terminal that replayed the (possibly wrapped) ring into the state the output left it in.
    #[must_use]
    pub fn restore(&self) -> Vec<u8> {
        let mut out = Vec::new();
        if self.stage != Stage::Ground {
            // the ring ends inside a sequence: cancel it, or the first escape below would garble it on the client
            out.push(CAN);
        }
        for mode in TRACKED {
            let verb = if self.active.contains(&mode) {
                'h'
            } else {
                'l'
            };
            out.extend(format!("\x1b[?{mode}{verb}").bytes());
        }
        out.extend(format!("\x1b[<{KITTY_DEPTH}u").bytes());
        let mut entries = self.kitty.iter();
        if let Some(base) = entries.next() {
            out.extend(format!("\x1b[={base};1u").bytes());
        }
        for flags in entries {
            out.extend(format!("\x1b[>{flags}u").bytes());
        }

        out
    }
}

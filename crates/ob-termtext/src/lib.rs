//! Terminal text primitives: how wide text draws, fitting it to a width, and the colour codes the panes use.

mod ansi;
mod boxes;
mod color;
mod input;
mod paste;
pub mod table;
mod width;
mod words;

pub use ansi::{strip_ansi, strip_ansi_for_redaction};
pub use boxes::{box_bottom, box_divider, box_row, box_top};
pub use color::{Color, bold, colorize, dim, inverse};
pub use input::Input;
pub use paste::{Chunk, PASTE_OFF, PASTE_ON, Paste, one_line};
pub use width::{
    cell, char_width, clip, fit, fit_tail, flat_line, is_unsafe_code, pad_start, plural,
    strip_control, text_width,
};
pub use words::{Seg, WordPair, paint_segs, word_segments};

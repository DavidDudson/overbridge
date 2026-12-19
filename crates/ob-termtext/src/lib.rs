//! Terminal text primitives of `src/term.ts`: how wide text draws, fitting it to a width, and the colour codes the panes use.

mod boxes;
mod color;
mod width;

pub use boxes::{box_bottom, box_divider, box_row, box_top};
pub use color::{Color, bold, colorize, dim, inverse};
pub use width::{
    cell, char_width, fit, fit_tail, flat_line, is_unsafe_code, plural, strip_control, text_width,
};

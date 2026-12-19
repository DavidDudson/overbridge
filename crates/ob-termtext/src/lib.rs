//! Terminal text primitives of `src/term.ts`: how wide text draws, fitting it to a width, and the colour codes the panes use.
//!
//! The other Rust panes keep private copies of the width and strip helpers; they move here as they are touched.

mod color;
mod width;

pub use color::{Color, bold, colorize, dim, inverse};
pub use width::{
    cell, char_width, fit, fit_tail, flat_line, is_unsafe_code, plural, strip_control, text_width,
};

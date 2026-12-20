//! overbridge prs: the Pull Requests tab's rows and the stacks folded in them. Pure: no clock, no terminal, no files.

mod row;
mod stacks;

pub use row::{PrRow, StackMark};
pub use stacks::{
    fold_stacks, own_row, own_rows, prs_in, stack_key_of, stack_prefix, summary_of, toggle_stack,
    with_layers, without_layers,
};

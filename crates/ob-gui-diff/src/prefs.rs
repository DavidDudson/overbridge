/// The view choices every diff pane shares and the host keeps across restarts.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each is an independent setting, on or off"
)]
pub struct DiffPrefs {
    pub everything: bool,
    pub relaxed: bool,
    pub threads_hidden: bool,
    pub follow: bool,
    /// List each file's changed items and name hunks by them.
    pub item_names: bool,
}

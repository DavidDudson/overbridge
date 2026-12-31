use ob_diffview::Highlight;

/// Which signature lines of items are drawn beyond what the diff itself holds.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Signatures {
    /// Every item's, changed or not.
    On,
    /// Only those of a changed item and of the containers around it.
    #[default]
    Changed,
    /// None.
    Off,
}

impl Signatures {
    pub const ALL: [Self; 3] = [Self::On, Self::Changed, Self::Off];
}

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
    pub signatures: Signatures,
    pub highlight: Highlight,
    /// Leave out the changes an agent judged routine, while not everything is drawn.
    pub matters: bool,
}

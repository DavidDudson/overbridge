/// What a terminal sent: a named or typed key, or a left click at a zero-based cell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Input {
    Key(String),
    Click { col: usize, row: usize },
}

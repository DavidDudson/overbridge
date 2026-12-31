//! The welcome's pages and the place in them. The window draws them and carries out what the last page ends.

/// A page of the welcome, in the order shown. A new step is a variant here and in `ALL`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WelcomePage {
    Features,
    Profile,
    Review,
    Automation,
}

impl WelcomePage {
    pub const ALL: &[Self] = &[
        Self::Features,
        Self::Profile,
        Self::Review,
        Self::Automation,
    ];

    #[must_use]
    pub const fn title(self) -> &'static str {
        match self {
            Self::Features => "One item, one workspace",
            Self::Profile => "Choose a risk profile",
            Self::Review => "Review and approval",
            Self::Automation => "Automation",
        }
    }

    /// Each feature explained, as its name and what it does.
    #[must_use]
    pub const fn features(self) -> &'static [(&'static str, &'static str)] {
        match self {
            Self::Profile | Self::Review | Self::Automation => &[],
            Self::Features => &[
                (
                    "Workspaces",
                    "Each issue or ticket gets its own worktree, branch and agent, so tasks never collide.",
                ),
                (
                    "The PR watch",
                    "After a PR opens, overbridge watches it. Failed CI, a conflict or a bot review brings the workspace back.",
                ),
                (
                    "Check queue",
                    "Builds and tests from every workspace wait in one queue, so your machine stays usable.",
                ),
                (
                    "Armadas",
                    "Run an epic as workspaces that start in dependency order.",
                ),
            ],
        }
    }
}

/// Where the reader is among `pages`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WelcomeFlow<Page: 'static = WelcomePage> {
    pages: &'static [Page],
    at: usize,
}

impl Default for WelcomeFlow {
    fn default() -> Self {
        Self::new(WelcomePage::ALL)
    }
}

impl<Page: Copy> WelcomeFlow<Page> {
    #[must_use]
    pub const fn new(pages: &'static [Page]) -> Self {
        Self { pages, at: 0 }
    }

    /// None only with no pages.
    #[must_use]
    pub fn page(self) -> Option<Page> {
        self.pages.get(self.at).copied()
    }

    /// The page's number from 1, and how many there are.
    #[must_use]
    pub const fn position(self) -> (usize, usize) {
        (self.at.saturating_add(1), self.pages.len())
    }

    #[must_use]
    pub const fn has_back(self) -> bool {
        self.at > 0
    }

    #[must_use]
    pub const fn is_last(self) -> bool {
        self.at.saturating_add(1) >= self.pages.len()
    }

    /// The next page; none from the last, which finishes the welcome.
    #[must_use]
    pub const fn next(self) -> Option<Self> {
        if self.is_last() {
            return None;
        }

        Some(Self {
            at: self.at.saturating_add(1),
            ..self
        })
    }

    #[must_use]
    pub const fn back(self) -> Self {
        Self {
            at: self.at.saturating_sub(1),
            ..self
        }
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn next_and_back_move_one_page_and_stop_at_the_ends() {
        let first = WelcomeFlow::new(&['a', 'b', 'c']);
        let second = first.next().expect("a second page");
        let last = second.next().expect("a third page");

        assert_eq!(
            [first, second, last, last.back(), first.back()].map(|flow| (
                flow.page(),
                flow.position(),
                flow.has_back(),
                flow.is_last()
            )),
            [
                (Some('a'), (1, 3), false, false),
                (Some('b'), (2, 3), true, false),
                (Some('c'), (3, 3), true, true),
                (Some('b'), (2, 3), true, false),
                (Some('a'), (1, 3), false, false),
            ]
        );
        assert_eq!(last.next(), None);
    }
}

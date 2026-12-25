//! The Lucide icons the app draws (ISC, `assets/lucide/LICENSE`). A new icon is its SVG in that folder and a row here.

use gpui::SharedString;
use gpui_component::IconNamed;

macro_rules! lucide {
    ($($variant:ident => $file:literal,)*) => {
        /// An icon by its Lucide name, for `gpui_component::Icon::new`.
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub(crate) enum Lucide {
            $($variant,)*
        }

        impl Lucide {
            pub(crate) const ALL: &[Self] = &[$(Self::$variant),*];

            /// The path the asset source serves it under, and its drawing.
            pub(crate) const fn asset(self) -> (&'static str, &'static [u8]) {
                match self {
                    $(Self::$variant => (
                        concat!("icons/", $file, ".svg"),
                        include_bytes!(concat!("../assets/lucide/", $file, ".svg")),
                    ),)*
                }
            }
        }
    };
}

lucide! {
    ArrowUp => "arrow-up",
    Asterisk => "asterisk",
    BellOff => "bell-off",
    Check => "check",
    ChevronDown => "chevron-down",
    ChevronRight => "chevron-right",
    ChevronUp => "chevron-up",
    ChevronsDown => "chevrons-down",
    ChevronsUp => "chevrons-up",
    CircleQuestionMark => "circle-question-mark",
    CircleX => "circle-x",
    Clock => "clock",
    Copy => "copy",
    Ellipsis => "ellipsis",
    Equal => "equal",
    FileDiff => "file-diff",
    FileText => "file-text",
    FolderGit2 => "folder-git-2",
    GitBranch => "git-branch",
    GitMerge => "git-merge",
    GitPullRequest => "git-pull-request",
    LayoutGrid => "layout-grid",
    ListChecks => "list-checks",
    Loader => "loader",
    MessageSquare => "message-square",
    Minus => "minus",
    OctagonAlert => "octagon-alert",
    PanelLeftClose => "panel-left-close",
    PanelLeftOpen => "panel-left-open",
    Paperclip => "paperclip",
    Pencil => "pencil",
    Plus => "plus",
    Search => "search",
    Settings => "settings",
    SlidersHorizontal => "sliders-horizontal",
    Snowflake => "snowflake",
    Square => "square",
    Terminal => "terminal",
    TriangleAlert => "triangle-alert",
    Type => "type",
    Undo2 => "undo-2",
    Close => "x",
}

impl IconNamed for Lucide {
    fn path(self) -> SharedString {
        self.asset().0.into()
    }
}

//! Lucide icons (ISC, `assets/lucide/LICENSE`). A new icon is its SVG in that folder and a row here.

use gpui::SharedString;
use gpui_component::IconNamed;

macro_rules! lucide {
    ($($variant:ident => $file:literal,)*) => {
        /// By Lucide name, for `gpui_component::Icon::new`.
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub(crate) enum Lucide {
            $($variant,)*
        }

        impl Lucide {
            pub(crate) const ALL: &[Self] = &[$(Self::$variant),*];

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
    Archive => "archive",
    ShieldQuestion => "shield-question",
    Cinema => "cinema",
    AppWindow => "app-window",
    ArrowLeft => "arrow-left",
    ArrowRight => "arrow-right",
    RotateCw => "rotate-cw",
    Globe => "globe",
    Artifacts => "artifacts",
    Columns2 => "columns-2",
    Rows2 => "rows-2",
    ArrowUp => "arrow-up",
    Asterisk => "asterisk",
    Bell => "bell",
    BellOff => "bell-off",
    Check => "check",
    ChevronDown => "chevron-down",
    ChevronRight => "chevron-right",
    ChevronUp => "chevron-up",
    ChevronsDown => "chevrons-down",
    ChevronsUp => "chevrons-up",
    CircleQuestionMark => "circle-question-mark",
    CircleX => "circle-x",
    Copy => "copy",
    Cpu => "cpu",
    Gpu => "gpu",
    Ellipsis => "ellipsis",
    Equal => "equal",
    FileDiff => "file-diff",
    FileText => "file-text",
    FolderGit2 => "folder-git-2",
    Flag => "flag",
    GitBranch => "git-branch",
    GitMerge => "git-merge",
    GitPullRequest => "git-pull-request",
    History => "history",
    Hourglass => "hourglass",
    Layers => "layers",
    Lock => "lock",
    Inbox => "inbox",
    LayoutGrid => "layout-grid",
    ClipboardList => "clipboard-list",
    ListChecks => "list-checks",
    Loader => "loader",
    Maximize => "maximize",
    Maximize2 => "maximize-2",
    MemoryStick => "memory-stick",
    MessageSquare => "message-square",
    Milestone => "milestone",
    Minimize2 => "minimize-2",
    Minus => "minus",
    OctagonAlert => "octagon-alert",
    PanelLeftClose => "panel-left-close",
    PanelLeftOpen => "panel-left-open",
    PanelRightClose => "panel-right-close",
    PanelRightOpen => "panel-right-open",
    Paperclip => "paperclip",
    Pause => "pause",
    Pencil => "pencil",
    ExternalLink => "external-link",
    Moon => "moon",
    Play => "play",
    Plus => "plus",
    Search => "search",
    Settings => "settings",
    SlidersHorizontal => "sliders-horizontal",
    Snowflake => "snowflake",
    Square => "square",
    Target => "target",
    Terminal => "terminal",
    TriangleAlert => "triangle-alert",
    Type => "type",
    WholeWord => "whole-word",
    Undo2 => "undo-2",
    Trash2 => "trash-2",
    Users => "users",
    Workflow => "workflow",
    Close => "x",
}

impl IconNamed for Lucide {
    fn path(self) -> SharedString {
        self.asset().0.into()
    }
}

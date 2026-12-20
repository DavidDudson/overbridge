//! The config sections this build links, in one list. A crate that gains a section adds one line here
//! and blesses the generated files (`docs/config-sections.md`).

use ob_checkq::config::CheckqSection;
use ob_cli::{Registry, SectionInfo};
use ob_gui_chat::ChatSection;
use ob_gui_views::GuiViewsSection;
use ob_life::config::LifeSection;
use ob_lsp::config::LspSection;
use ob_sandbox::SandboxSection;
use ob_mux::config::MuxSection;
use ob_sidebar_run::SidebarRunSection;
use ob_stack::StackSection;
use ob_state::StateSection;

/// Every section, in the order `config show` prints them.
#[must_use]
pub fn all() -> Vec<SectionInfo> {
    vec![
        SectionInfo::of::<CheckqSection>(),
        SectionInfo::of::<LifeSection>(),
        SectionInfo::of::<LspSection>(),
        SectionInfo::of::<StateSection>(),
        SectionInfo::of::<GuiViewsSection>(),
        SectionInfo::of::<ChatSection>(),
        SectionInfo::of::<StackSection>(),
        SectionInfo::of::<SandboxSection>(),
        SectionInfo::of::<MuxSection>(),
        SectionInfo::of::<SidebarRunSection>(),
    ]
}

/// The registry over [`all`].
#[must_use]
pub fn registry() -> Registry {
    Registry::new(&all())
}

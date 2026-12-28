//! Every config section this build links: a crate that gains one adds a line here and blesses the generated files
//! (`docs/config-sections.md`).

use ob_armada::ArmadaSection;
use ob_automation::AutomationSection;
use ob_checkq::config::CheckqSection;
use ob_cli::{Registry, SectionInfo};
use ob_gui_chat::ChatSection;
use ob_gui_views::GuiViewsSection;
use ob_life::config::LifeSection;
use ob_lsp::config::LspSection;
use ob_mux::config::MuxSection;
use ob_release::ReleaseSection;
use ob_sandbox::SandboxSection;
use ob_sidebar_run::SidebarRunSection;
use ob_stack::StackSection;
use ob_state::StateSection;

/// In `config show` order.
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
        SectionInfo::of::<ArmadaSection>(),
        SectionInfo::of::<AutomationSection>(),
        SectionInfo::of::<ReleaseSection>(),
    ]
}

#[must_use]
pub fn registry() -> Registry {
    Registry::new(&all())
}

//! Every config section this build links: a crate that gains one adds a line here and blesses the generated files
//! (`docs/config-sections.md`).

use ob_armada::ArmadaSection;
use ob_automation::AutomationSection;
use ob_checkq::config::{CheckqSection, WarmSection};
use ob_cli::{Registry, SectionInfo};
use ob_gui_chat::ChatSection;
use ob_gui_screensaver::ScreensaverSection;
use ob_gui_views::GuiViewsSection;
use ob_life::config::LifeSection;
use ob_lsp::config::LspSection;
use ob_private::PrivateSection;
use ob_release::ReleaseSection;
use ob_sandbox::SandboxSection;
use ob_schedules::SchedulesSection;
use ob_stack::StackSection;
use ob_state::StateSection;
use ob_work::config::WorkSection;
use serde_json::Value;

use crate::providers::PROVIDERS;

fn lsp_defaults() -> Value {
    let section = LspSection::default().with_provider_servers(PROVIDERS);

    serde_json::to_value(section).unwrap_or(Value::Null)
}

/// In `config show` order.
#[must_use]
pub fn all() -> Vec<SectionInfo> {
    let engine = [
        SectionInfo::of::<CheckqSection>(),
        SectionInfo::of::<WarmSection>(),
        SectionInfo::of::<LifeSection>(),
        SectionInfo::of::<LspSection>().with_defaults(lsp_defaults),
        SectionInfo::of::<StateSection>(),
        SectionInfo::of::<GuiViewsSection>(),
        SectionInfo::of::<ChatSection>(),
        SectionInfo::of::<ScreensaverSection>(),
        SectionInfo::of::<StackSection>(),
        SectionInfo::of::<SandboxSection>(),
        SectionInfo::of::<ArmadaSection>(),
        SectionInfo::of::<AutomationSection>(),
        SectionInfo::of::<ReleaseSection>(),
        SectionInfo::of::<WorkSection>(),
        SectionInfo::of::<PrivateSection>(),
        SectionInfo::of::<SchedulesSection>(),
    ];

    engine.into_iter().chain(PROVIDERS.sections()).collect()
}

#[must_use]
pub fn registry() -> Registry {
    Registry::new(&all())
}

//! The `state:` config section: what a card calls, draws and colours each of its rows.
//!
//! The defaults are the compiled-in registry, so an empty section changes nothing. Only the root `config.yml` sets it
//! (`Scope::Root`): it is a look, but a row's key names a state the agent never sees, so a repo file has no business with it.

use ob_section::{Reload, Scope, Section, SectionError};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::registry::{Override, Registry};
use crate::steps::KindWords;

/// Overrides of the card rows, by key.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case", deny_unknown_fields, default)]
pub struct StateSection {
    /// One entry per card row to change; a field left out keeps the compiled-in label, glyph or colour. A key that names no row is refused.
    pub rows: Vec<Override>,
    /// More labels and title types that make an item a spike, performance or bug item, which sets its step list.
    pub kinds: Vec<KindWords>,
}

impl Section for StateSection {
    const NAME: &'static str = "state";
    const RELOAD: Reload = Reload::Hot;
    const SCOPE: Scope = Scope::Root;
    const ENV: bool = false;
}

impl StateSection {
    /// The registry the root config describes: the compiled-in rows with these overrides applied.
    ///
    /// # Errors
    /// A `key` names no card row, or the section does not fit its struct.
    pub fn registry(root: &serde_json::Value) -> Result<Registry, SectionError> {
        let section = <Self as Section>::load(root)?;
        let mut registry = Registry::default();
        let unknown = registry.apply(&section.rows);

        if unknown.is_empty() {
            Ok(registry)
        } else {
            Err(SectionError::new(
                Self::NAME,
                format!("rows names no card row: {}", unknown.join(", ")),
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use serde_json::json;

    fn look(root: &serde_json::Value, key: &str) -> Option<(String, String, String)> {
        let registry = StateSection::registry(root).ok()?;

        registry
            .rows()
            .iter()
            .find(|row| row.key == key)
            .map(|row| (row.label.clone(), row.glyph.clone(), row.color.clone()))
    }

    #[test]
    fn no_section_is_the_compiled_in_registry() {
        assert_eq!(
            StateSection::registry(&json!({})).ok(),
            Some(Registry::default())
        );
    }

    #[test]
    fn an_override_changes_only_the_fields_it_sets() {
        let root = json!({ "state": { "rows": [{ "key": "pending.permission", "label": "needs a yes", "color": "red" }] } });

        assert_eq!(
            look(&root, "pending.permission"),
            Some((
                "needs a yes".to_owned(),
                "Hand".to_owned(),
                "red".to_owned()
            ))
        );
    }

    #[test]
    fn a_key_naming_no_row_and_an_unknown_field_are_refused() {
        let no_row = json!({ "state": { "rows": [{ "key": "pending.nope", "label": "x" }] } });
        let bad_field = json!({ "state": { "rowz": [] } });

        assert_eq!(
            [
                StateSection::registry(&no_row)
                    .err()
                    .map(|err| err.to_string().contains("pending.nope")),
                StateSection::registry(&bad_field).err().map(|_| true),
            ],
            [Some(true), Some(true)]
        );
    }
}

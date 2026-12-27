//! The editable part of the level mapping: one text field per tracker level and per priority.

use ob_proto::gui::LevelMapping;

use crate::matches::LEVELS;

#[derive(Debug, Clone, Copy)]
pub struct LevelField {
    pub label: &'static str,
    /// What applies while the field is empty.
    pub built_in: &'static str,
    pub names: fn(&LevelMapping) -> &Vec<String>,
    pub names_mut: fn(&mut LevelMapping) -> &mut Vec<String>,
}

macro_rules! field {
    ($label:expr, $built_in:expr, $($path:tt).+) => {
        LevelField {
            label: $label,
            built_in: $built_in,
            names: |mapping| &mapping.$($path).+,
            names_mut: |mapping| &mut mapping.$($path).+,
        }
    };
}

/// Jira then GitHub for each level, in the order of [`LEVELS`], then the priority labels.
pub const LEVEL_FIELDS: [LevelField; 12] = [
    field!("Initiative in Jira", LEVELS[0].jira, jira.initiative),
    field!("Initiative in GitHub", LEVELS[0].github, github.initiative),
    field!("Epic in Jira", LEVELS[1].jira, jira.epic),
    field!("Epic in GitHub", LEVELS[1].github, github.epic),
    field!("Task in Jira", LEVELS[2].jira, jira.task),
    field!("Task in GitHub", LEVELS[2].github, github.task),
    field!("Subtask in Jira", LEVELS[3].jira, jira.subtask),
    field!("Subtask in GitHub", LEVELS[3].github, github.subtask),
    field!("P0 labels", "P0 label", priority.p0),
    field!("P1 labels", "P1 label", priority.p1),
    field!("P2 labels", "P2 label", priority.p2),
    field!("P3 labels", "P3 label", priority.p3),
];

impl LevelField {
    /// The listed names as the field shows them.
    #[must_use]
    pub fn text(&self, mapping: &LevelMapping) -> String {
        (self.names)(mapping).join(", ")
    }
}

/// The mapping the fields' texts say, in the order of [`LEVEL_FIELDS`], names split at commas.
#[must_use]
pub fn mapping_of(texts: &[String]) -> LevelMapping {
    LEVEL_FIELDS
        .iter()
        .zip(texts)
        .fold(LevelMapping::default(), |mut mapping, (field, text)| {
            *(field.names_mut)(&mut mapping) = text
                .split(',')
                .map(str::trim)
                .filter(|name| !name.is_empty())
                .map(str::to_owned)
                .collect();

            mapping
        })
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use serde_json::json;

    use super::*;
    use crate::call::level_mapping_call;

    #[test]
    fn a_save_sends_the_mapping_as_json() {
        let mut texts = vec![String::new(); 12];
        texts[2] = "Feature".to_owned();

        let call = level_mapping_call(&mapping_of(&texts));

        assert_eq!(call.action, ob_action::Action::LevelMapping);
        assert_eq!(
            call.args["mapping"],
            json!(r#"{"jira":{"epic":["Feature"]}}"#)
        );
    }

    #[test]
    fn field_texts_become_a_mapping_and_show_it_again() {
        let texts: Vec<String> = [
            "",
            "",
            "Feature, Capability",
            "",
            "",
            " Chore ,",
            "",
            "",
            "urgent",
            "",
            "",
            "",
        ]
        .map(str::to_owned)
        .to_vec();
        let mapping = mapping_of(&texts);

        assert_eq!(mapping.jira.epic, ["Feature", "Capability"]);
        assert_eq!(mapping.github.task, ["Chore"]);
        assert_eq!(mapping.priority.p0, ["urgent"]);
        assert_eq!(
            LEVEL_FIELDS.map(|field| field.text(&mapping)),
            [
                "",
                "",
                "Feature, Capability",
                "",
                "",
                "Chore",
                "",
                "",
                "urgent",
                "",
                "",
                "",
            ]
        );
    }
}

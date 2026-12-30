//! The Settings screen: the settings read, the edits not saved yet and what a save sends. The renderer draws them.

use std::collections::BTreeMap;

use ob_gui_api::Query;
use ob_proto::gui::{ConfigSetting, ConfigSettings, ConfigSource, RegisteredRepo};
use serde_json::{Map, Value, json};

use crate::call::ActionCall;
use crate::fetch::Fetch;
use crate::key::{ViewKey, plain};
use crate::settings_pages::{
    Control, FIRST_PAGE, Page, REPOS_PAGE, SETTINGS_PAGES, STATE_ROWS, Setting,
};
use crate::settings_repos::{Duplicate, RepoEdits, RepoRow};
use crate::slot::Slot;

/// Where a shown value comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    Default,
    App,
    /// `config.yml` sets it on this line, so it cannot be edited here.
    Config(u32),
    Env,
}

impl Origin {
    const fn of(setting: &ConfigSetting) -> Self {
        match (setting.source, setting.line) {
            (_, Some(line)) => Self::Config(line),
            (ConfigSource::App, None) => Self::App,
            (ConfigSource::Env, None) => Self::Env,
            (ConfigSource::Config | ConfigSource::Default | ConfigSource::Unknown, None) => {
                Self::Default
            }
        }
    }

    #[must_use]
    pub const fn locked(self) -> bool {
        matches!(self, Self::Config(_) | Self::Env)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettingRow {
    pub setting: &'static Setting,
    /// Null when unset, or after a reset that is not saved yet.
    pub value: Value,
    pub origin: Origin,
    pub changed: bool,
    pub can_reset: bool,
    pub error: Option<String>,
    pub note: Option<String>,
    pub restart: bool,
    /// What a hook's switch turns off.
    pub hook: Option<HookCommand>,
}

/// A hook's commands as the files hold them. The app never changes them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HookCommand {
    /// What runs in every repo that does not set its own.
    pub lines: Vec<String>,
    /// The `config.yml` line that sets `lines`.
    pub line: Option<u32>,
    /// The repos and owners that set their own, each with what it runs.
    pub repos: Vec<(String, Vec<String>)>,
    /// The repos and owners whose switch is on, whatever the one shown says.
    pub on_in: Vec<String>,
    pub off_in: Vec<String>,
}

impl SettingRow {
    /// Whether a toggle or a hook's switch is on. A hook reset and not saved yet is on.
    #[must_use]
    pub fn on(&self) -> bool {
        self.value.as_bool().unwrap_or_else(|| self.hook.is_some())
    }

    /// The value as a field holds it.
    #[must_use]
    pub fn text(&self) -> String {
        text_of(&self.value)
    }
}

/// One line of the file view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocLine {
    pub depth: usize,
    pub text: String,
    /// The `config.yml` line that sets it.
    pub line: Option<u32>,
}

/// What `state.rows` changes of one row.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StateOverride {
    pub label: Option<String>,
    pub color: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatePart {
    Label,
    Color,
}

impl StatePart {
    const fn field(self) -> &'static str {
        match self {
            Self::Label => "label",
            Self::Color => "color",
        }
    }
}

fn names_row(entry: &Value, row: &str) -> bool {
    entry.get("key").and_then(Value::as_str) == Some(row)
}

/// `entries` with `change` made to the one naming `row`; an entry left naming only its row is dropped.
fn with_row(
    mut entries: Vec<Value>,
    row: &str,
    change: impl FnOnce(&mut Map<String, Value>),
) -> Vec<Value> {
    let at = entries
        .iter()
        .position(|entry| names_row(entry, row))
        .unwrap_or(entries.len());
    let mut fields = entries
        .get(at)
        .and_then(|entry| entry.as_object().cloned())
        .unwrap_or_default();
    fields.insert("key".to_owned(), Value::from(row));
    change(&mut fields);
    let kept = (fields.len() > 1).then(|| Value::Object(fields));
    let end = entries.len().min(at.saturating_add(1));
    entries.splice(at..end, kept);

    entries
}

/// Folds every entry naming `row` into the first, a later field winning, as the server applies them.
fn merged(entries: Vec<Value>, row: &str) -> Vec<Value> {
    let fields: Map<String, Value> = entries
        .iter()
        .filter(|entry| names_row(entry, row))
        .filter_map(Value::as_object)
        .flat_map(Map::clone)
        .collect();
    let Some(at) = entries.iter().position(|entry| names_row(entry, row)) else {
        return entries;
    };
    let mut kept: Vec<Value> = entries
        .into_iter()
        .filter(|entry| !names_row(entry, row))
        .collect();
    kept.insert(at, Value::Object(fields));

    kept
}

fn text_of(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::String(text) => plain(text),
        other @ (Value::Bool(_) | Value::Number(_) | Value::Array(_) | Value::Object(_)) => {
            plain(&other.to_string())
        }
    }
}

/// A hook's commands, one line each.
fn shell(value: &Value) -> Vec<String> {
    let lines = |text: &str| text.lines().map(plain).collect::<Vec<_>>();

    match value {
        Value::String(command) => lines(command),
        Value::Array(list) => list
            .iter()
            .filter_map(Value::as_str)
            .flat_map(lines)
            .collect(),
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::Object(_) => Vec::new(),
    }
}

fn parsed(setting: &ConfigSetting) -> Value {
    serde_json::from_str(&setting.value).unwrap_or(Value::Null)
}

/// None resets the key.
type Edit = Option<Value>;

#[derive(Debug)]
pub struct SettingsPane {
    read: Slot<ConfigSettings>,
    page: &'static str,
    typed: String,
    query: Query,
    edits: BTreeMap<String, Edit>,
    sending: Option<Sent>,
    call: Option<ActionCall>,
    refused: Option<String>,
    repos: RepoEdits,
    add: Option<AddRepo>,
}

/// What a save that is out holds.
#[derive(Debug)]
struct Sent {
    edits: BTreeMap<String, Edit>,
    drops: Vec<String>,
}

/// The add form, open until the repo is registered.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AddRepo {
    pub name: String,
    pub url: String,
    pub sending: bool,
}

impl AddRepo {
    #[must_use]
    pub fn ready(&self) -> bool {
        !self.sending && !self.name.trim().is_empty() && !self.url.trim().is_empty()
    }
}

impl Default for SettingsPane {
    fn default() -> Self {
        Self {
            read: Slot::default(),
            page: FIRST_PAGE,
            typed: String::new(),
            query: Query::default(),
            edits: BTreeMap::new(),
            sending: None,
            call: None,
            refused: None,
            repos: RepoEdits::default(),
            add: None,
        }
    }
}

impl SettingsPane {
    #[must_use]
    pub fn view_keys(&self) -> Vec<ViewKey> {
        vec![ViewKey::Settings]
    }

    /// Returns whether to redraw.
    pub fn refresh(&mut self, fetch: &dyn Fetch) -> bool {
        self.read.refresh(fetch, &ViewKey::Settings)
    }

    #[must_use]
    pub const fn loaded(&self) -> bool {
        self.read.model().is_some()
    }

    /// The `config.yml` the lines are in.
    #[must_use]
    pub fn file(&self) -> &str {
        self.read.model().map_or("", |model| model.file.as_str())
    }

    /// Why the last read or save failed.
    #[must_use]
    pub fn failure(&self) -> Option<&str> {
        self.refused.as_deref().or_else(|| self.read.error())
    }

    #[must_use]
    pub fn page(&self) -> &'static Page {
        SETTINGS_PAGES
            .iter()
            .find(|page| page.id == self.page)
            .unwrap_or(&SETTINGS_PAGES[0])
    }

    pub fn show(&mut self, id: &str) {
        if let Some(page) = SETTINGS_PAGES.iter().find(|page| page.id == id) {
            self.page = page.id;
            self.find("");
        }
    }

    pub fn find(&mut self, typed: &str) {
        typed.clone_into(&mut self.typed);
        self.query = Query::new(typed);
    }

    #[must_use]
    pub fn typed(&self) -> &str {
        &self.typed
    }

    #[must_use]
    pub const fn query(&self) -> &Query {
        &self.query
    }

    #[must_use]
    pub const fn searching(&self) -> bool {
        !self.query.is_empty()
    }

    /// `config.yml` may spell a `defaults.` key without that prefix.
    fn entry(&self, key: &str) -> Option<&ConfigSetting> {
        let settings = &self.read.model()?.settings;
        let find = |key: &str| settings.iter().find(|setting| setting.key == key);

        find(key).or_else(|| find(key.strip_prefix("defaults.")?))
    }

    /// Every owner and repo that sets `key`, which is spelled without `defaults.`.
    fn overrides(&self, key: &str) -> Vec<(String, Value)> {
        let Some(model) = self.read.model() else {
            return Vec::new();
        };
        let owners = model.settings.iter().filter_map(|setting| {
            let (owner, rest) = setting.key.strip_prefix("owners.")?.split_once('.')?;

            (rest == key).then(|| (format!("{} (owner)", plain(owner)), parsed(setting)))
        });
        let repos = model.repos.iter().filter_map(|repo| {
            let setting = repo.settings.iter().find(|setting| setting.key == key)?;

            Some((plain(&repo.name), parsed(setting)))
        });

        owners.chain(repos).collect()
    }

    fn hook_command(&self, key: &str, switch: &str) -> HookCommand {
        let entry = self.entry(key);
        let lines = entry
            .map(parsed)
            .map_or_else(Vec::new, |value| shell(&value));
        let spelled = |key: &str| key.strip_prefix("defaults.").unwrap_or(key).to_owned();
        let switched = self.overrides(&spelled(switch));
        let said = |on: bool| {
            switched
                .iter()
                .filter(|(_, value)| value.as_bool() == Some(on))
                .map(|(name, _)| name.clone())
                .collect()
        };

        HookCommand {
            lines,
            line: entry.and_then(|entry| entry.line),
            repos: self
                .overrides(&spelled(key))
                .into_iter()
                .map(|(name, value)| (name, shell(&value)))
                .collect(),
            on_in: said(true),
            off_in: said(false),
        }
    }

    fn value(&self, key: &str) -> Value {
        self.edits.get(key).map_or_else(
            || self.entry(key).map_or(Value::Null, parsed),
            |edit| edit.clone().unwrap_or(Value::Null),
        )
    }

    fn setting(key: &str) -> Option<&'static Setting> {
        SETTINGS_PAGES
            .iter()
            .flat_map(|page| page.settings)
            .find(|setting| setting.key == key)
    }

    fn error_of(&self, setting: &Setting) -> Option<String> {
        let Control::Number {
            min,
            at_most,
            optional,
            ..
        } = setting.control
        else {
            return None;
        };
        let edited = self.edits.get(setting.key);
        let value = self.value(setting.key);

        // A reset, and a key nothing sets, have nothing to check.
        if matches!(edited, Some(None)) || (value.is_null() && (optional || edited.is_none())) {
            return None;
        }
        let Some(number) = value.as_u64().filter(|number| *number >= min) else {
            return Some(format!("Use a whole number, {min} or more."));
        };
        let limit = self.value(at_most?).as_u64()?;

        (number > limit)
            .then(|| format!("This can't be more than {limit}, your limit for commands at once."))
    }

    /// Whether a save would write a value that is wrong, on its own or against its limit.
    fn blocked(&self) -> bool {
        SETTINGS_PAGES
            .iter()
            .flat_map(|page| page.settings)
            .filter(|setting| {
                let bound = match setting.control {
                    Control::Number { at_most, .. } => at_most,
                    Control::Toggle
                    | Control::Segmented(_)
                    | Control::Radio(_)
                    | Control::Text
                    | Control::List
                    | Control::States
                    | Control::Hook { .. } => None,
                };

                self.edits.contains_key(setting.key)
                    || bound.is_some_and(|key| self.edits.contains_key(key))
            })
            .any(|setting| self.error_of(setting).is_some())
    }

    fn note_of(&self, setting: &Setting) -> Option<String> {
        let Control::Number { unit, .. } = setting.control else {
            return None;
        };
        let number = self.value(setting.key).as_u64()?;

        match unit {
            "seconds" if number >= 60 => {
                Some(format!("That's {}.", ob_time::duration::clock_secs(number)))
            }
            "%" if number > 0 => Some(format!(
                "That's {}.{:02} busy processes for each core.",
                number / 100,
                number % 100
            )),
            _ => None,
        }
    }

    /// The open page's rows, or during a search the matches from every page. A key the report lacks has none.
    #[must_use]
    pub fn rows(&self) -> Vec<SettingRow> {
        let open = self.page().id;

        SETTINGS_PAGES
            .iter()
            .filter(|page| self.searching() || page.id == open)
            .flat_map(|page| page.settings)
            .filter(|setting| {
                self.query
                    .finds(&[setting.title, setting.key, setting.detail])
            })
            .filter_map(|setting| {
                let entry = self.entry(setting.key)?;
                let origin = Origin::of(entry);
                let edit = self.edits.get(setting.key);
                let can_reset =
                    !origin.locked() && edit.map_or(origin == Origin::App, Option::is_some);

                Some(SettingRow {
                    setting,
                    value: self.value(setting.key),
                    origin,
                    changed: edit.is_some(),
                    can_reset,
                    error: self.error_of(setting),
                    note: self.note_of(setting),
                    restart: entry.restart,
                    hook: match setting.control {
                        Control::Hook { command } => Some(self.hook_command(command, setting.key)),
                        Control::Number { .. }
                        | Control::Toggle
                        | Control::Segmented(_)
                        | Control::Radio(_)
                        | Control::Text
                        | Control::List
                        | Control::States => None,
                    },
                })
            })
            .collect()
    }

    fn put(&mut self, key: &str, edit: Edit) {
        let Some(entry) = self.entry(key) else {
            return;
        };
        let origin = Origin::of(entry);

        if origin.locked() {
            return;
        }
        // while a save is out, the entry is not what the file will hold
        let in_flight = self
            .sending
            .as_ref()
            .is_some_and(|sent| sent.edits.contains_key(key));
        let same = !in_flight
            && edit
                .as_ref()
                .map_or_else(|| origin != Origin::App, |value| *value == parsed(entry));

        self.refused = None;
        if same {
            self.edits.remove(key);
        } else {
            self.edits.insert(key.to_owned(), edit);
        }
    }

    pub fn set(&mut self, key: &str, value: Value) {
        self.put(key, Some(value));
    }

    /// What a number or text field now holds.
    pub fn type_text(&mut self, key: &str, text: &str) {
        let Some(setting) = Self::setting(key) else {
            return;
        };
        let Control::Number { optional, .. } = setting.control else {
            return self.put(key, Some(Value::from(text)));
        };
        let text = text.trim();

        match text.parse::<u64>() {
            Ok(number) => self.put(key, Some(Value::from(number))),
            Err(_) if text.is_empty() && optional => self.put(key, None),
            // kept as typed, so the field shows it and says why it cannot be saved
            Err(_) => self.put(key, Some(Value::from(text))),
        }
    }

    /// The stepper buttons of a number field.
    pub fn step(&mut self, key: &str, up: bool) {
        let Some(Control::Number { min, .. }) = Self::setting(key).map(|setting| setting.control)
        else {
            return;
        };
        // the default a reset brings back is not known here, so there is nothing to step from
        if matches!(self.edits.get(key), Some(None)) {
            return;
        }
        let next = match self.value(key).as_u64() {
            Some(number) if up => number.saturating_add(1),
            Some(number) => number.saturating_sub(1).max(min),
            None => min.max(1),
        };

        self.set(key, Value::from(next));
    }

    pub fn reset(&mut self, key: &str) {
        self.put(key, None);
    }

    fn state_rows(&self) -> Vec<Value> {
        self.value(STATE_ROWS)
            .as_array()
            .cloned()
            .unwrap_or_default()
    }

    #[must_use]
    pub fn state_override(&self, row: &str) -> StateOverride {
        let rows = merged(self.state_rows(), row);
        let entry = rows.iter().find(|entry| names_row(entry, row));
        let field = |part: StatePart| {
            entry
                .and_then(|entry| entry.get(part.field()))
                .and_then(Value::as_str)
                .map(ToOwned::to_owned)
        };

        StateOverride {
            label: field(StatePart::Label),
            color: field(StatePart::Color),
        }
    }

    /// Sets one part of a card state's row; None or empty goes back to the default.
    pub fn set_state(&mut self, row: &str, part: StatePart, value: Option<&str>) {
        let value = value.filter(|value| !value.is_empty());

        self.put_state(row, |fields| match value {
            Some(value) => {
                fields.insert(part.field().to_owned(), Value::from(value));
            }
            None => {
                fields.remove(part.field());
            }
        });
    }

    pub fn reset_state(&mut self, row: &str) {
        self.put_state(row, |fields| {
            fields.remove(StatePart::Label.field());
            fields.remove(StatePart::Color.field());
        });
    }

    fn put_state(&mut self, row: &str, change: impl FnOnce(&mut Map<String, Value>)) {
        let rows = with_row(merged(self.state_rows(), row), row, change);
        let app = self
            .entry(STATE_ROWS)
            .is_some_and(|entry| Origin::of(entry) == Origin::App);
        // an emptied list the app set is a reset
        let edit = (!rows.is_empty() || !app).then(|| Value::Array(rows));

        self.put(STATE_ROWS, edit);
    }

    pub fn reset_page(&mut self) {
        if self.page == REPOS_PAGE {
            self.repos.clear();
        }
        for setting in self.page().settings {
            self.put(setting.key, None);
        }
    }

    /// Every value the app set, on any page or none.
    pub fn reset_all(&mut self) {
        let keys: Vec<String> = self.read.model().map_or_else(Vec::new, |model| {
            model
                .settings
                .iter()
                .map(|setting| setting.key.clone())
                .collect()
        });

        for key in keys {
            self.put(&key, None);
        }
    }

    /// What is already sent cannot be taken back.
    pub fn discard(&mut self) {
        if self.sending.is_some() {
            return;
        }
        self.edits.clear();
        self.repos.clear();
        self.refused = None;
    }

    #[must_use]
    pub fn unsaved(&self) -> usize {
        self.edits.len().saturating_add(self.repos.drops.len())
    }

    #[must_use]
    pub fn unsaved_on(&self, page: &Page) -> usize {
        if page.id == REPOS_PAGE {
            return self.repos.drops.len();
        }
        page.settings
            .iter()
            .filter(|setting| self.edits.contains_key(setting.key))
            .count()
    }

    #[must_use]
    pub fn can_save(&self) -> bool {
        self.unsaved() > 0 && !self.sending_any() && !self.blocked()
    }

    /// Whether an edit's error holds the save back.
    #[must_use]
    pub fn has_errors(&self) -> bool {
        self.blocked()
    }

    pub fn save(&mut self) {
        if !self.can_save() {
            return;
        }
        let changes: Vec<Value> = self
            .edits
            .iter()
            .map(|(key, edit)| {
                edit.as_ref().map_or_else(
                    || json!({"key": key}),
                    |value| json!({"key": key, "value": value}),
                )
            })
            .chain(self.repos.changes())
            .collect();

        self.call = Some(ActionCall::settings_save(&Value::Array(changes)));
        self.sending = Some(Sent {
            edits: self.edits.clone(),
            drops: self.repos.drops.keys().cloned().collect(),
        });
        self.refused = None;
    }

    pub const fn take_call(&mut self) -> Option<ActionCall> {
        self.call.take()
    }

    /// What was sent is shown as saved until the next read says what it came to.
    pub fn posted(&mut self, result: Result<(), String>) {
        if self.add.as_ref().is_some_and(|add| add.sending) {
            return self.added(result);
        }
        let Some(sent) = self.sending.take() else {
            return;
        };

        if let Err(why) = result {
            self.refused = Some(plain(&why));
            return;
        }
        for repo in &sent.drops {
            self.repos.drops.remove(repo);
        }
        if let Some(model) = self.read.model_mut() {
            model
                .registered
                .retain(|repo| !sent.drops.contains(&repo.name));
        }
        for (key, edit) in sent.edits {
            if self.edits.get(&key) != Some(&edit) {
                continue;
            }
            self.edits.remove(&key);
            let entry = self
                .read
                .model_mut()
                .and_then(|model| model.settings.iter_mut().find(|entry| entry.key == key));
            if let Some(entry) = entry {
                entry.source = match edit {
                    Some(_) => ConfigSource::App,
                    None => ConfigSource::Default,
                };
                entry.value = edit.unwrap_or(Value::Null).to_string();
            }
        }
    }

    fn sending_any(&self) -> bool {
        self.sending.is_some() || self.add.as_ref().is_some_and(|add| add.sending)
    }

    fn registered(&self) -> &[RegisteredRepo] {
        self.read
            .model()
            .map_or(&[], |model| model.registered.as_slice())
    }

    #[must_use]
    pub fn repo_rows(&self) -> Vec<RepoRow> {
        self.repos.rows(self.registered())
    }

    #[must_use]
    pub fn duplicate_repo(&self) -> Option<Duplicate> {
        self.repos.duplicate(self.registered())
    }

    /// The row's Drop or Keep button.
    pub fn press_repo(&mut self, name: &str) {
        if self.sending.is_some() {
            return;
        }
        let repos = self
            .read
            .model()
            .map_or(&[][..], |model| model.registered.as_slice());

        self.refused = None;
        self.repos.press(repos, name);
    }

    #[must_use]
    pub const fn add_form(&self) -> Option<&AddRepo> {
        self.add.as_ref()
    }

    /// Opens or closes the add form.
    pub fn toggle_add(&mut self) {
        if self.add.as_ref().is_some_and(|add| add.sending) {
            return;
        }
        self.refused = None;
        self.add = match self.add {
            Some(_) => None,
            None => Some(AddRepo::default()),
        };
    }

    pub fn type_add(&mut self, name: Option<&str>, url: Option<&str>) {
        let Some(add) = self.add.as_mut().filter(|add| !add.sending) else {
            return;
        };

        if let Some(name) = name {
            name.clone_into(&mut add.name);
        }
        if let Some(url) = url {
            url.clone_into(&mut add.url);
        }
    }

    /// Registers the repo at once: cloning it can fail by itself, so it does not wait for Save.
    pub fn add_repo(&mut self) {
        if self.sending_any() {
            return;
        }
        let Some(add) = self.add.as_mut().filter(|add| add.ready()) else {
            return;
        };

        self.call = Some(ActionCall::repo_add(add.name.trim(), add.url.trim()));
        add.sending = true;
        self.refused = None;
    }

    fn added(&mut self, result: Result<(), String>) {
        match result {
            Ok(()) => self.add = None,
            Err(why) => {
                if let Some(add) = self.add.as_mut() {
                    add.sending = false;
                }
                self.refused = Some(plain(&why));
            }
        }
    }

    /// The values that are set, nested as the file writes them, with the edits not saved yet.
    #[must_use]
    pub fn document(&self) -> Vec<DocLine> {
        let Some(model) = self.read.model() else {
            return Vec::new();
        };
        let set: BTreeMap<&str, (Value, Option<u32>)> = model
            .settings
            .iter()
            .filter(|entry| {
                entry.source != ConfigSource::Default || self.edits.contains_key(&entry.key)
            })
            .map(|entry| (entry.key.as_str(), (self.value(&entry.key), entry.line)))
            .filter(|(_, (value, _))| !value.is_null())
            .collect();
        let mut above: Vec<&str> = Vec::new();
        let mut lines = Vec::new();

        for (key, (value, line)) in set {
            let mut parts: Vec<&str> = key.split('.').collect();
            let leaf = parts.pop().unwrap_or_default();
            let shared = above
                .iter()
                .zip(&parts)
                .take_while(|(held, part)| held == part)
                .count();

            lines.extend(
                parts
                    .iter()
                    .enumerate()
                    .skip(shared)
                    .map(|(depth, part)| DocLine {
                        depth,
                        text: format!("{}:", plain(part)),
                        line: None,
                    }),
            );
            lines.push(DocLine {
                depth: parts.len(),
                text: format!("{}: {}", plain(leaf), plain(&value.to_string())),
                line,
            });
            above = parts;
        }

        lines
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;
    use crate::fetch::FetchError;

    struct Body(Value);

    impl Fetch for Body {
        fn get(&self, _path: &str) -> Result<String, FetchError> {
            Ok(self.0.to_string())
        }
    }

    const HEAVY: &str = "defaults.check-queue.heavy-max-parallel";
    const MAX: &str = "defaults.check-queue.max-parallel";
    const STALL: &str = "defaults.check-queue.stall-seconds";

    fn row(key: &str, value: &str, source: &str, line: Option<u32>) -> Value {
        json!({"key": key, "value": value, "source": source, "line": line, "perRepo": true, "restart": false})
    }

    fn pane() -> SettingsPane {
        let mut pane = SettingsPane::default();
        let body = json!({"file": "/r/config.yml", "repos": [], "settings": [
            row(MAX, "12", "config", Some(3)),
            row(HEAVY, "1", "default", None),
            row(STALL, "90", "app", None),
        ]});
        pane.refresh(&Body(body));

        pane
    }

    fn row_of(pane: &SettingsPane, key: &str) -> Option<SettingRow> {
        pane.rows().into_iter().find(|row| row.setting.key == key)
    }

    #[test]
    fn a_hook_shows_its_commands_and_switches_off() {
        const SWITCH: &str = "defaults.hooks.enabled.pre-remove";
        let mut pane = SettingsPane::default();
        let body = json!({"file": "/r/config.yml", "settings": [
            row("hooks.pre-remove", r##"["just keep","# tidy\njust tidy"]"##, "config", Some(4)),
            row(SWITCH, "true", "default", None),
            row("owners.acme.hooks.pre-remove", r#""x""#, "config", Some(7)),
            row("owners.acme.hooks.enabled.pre-remove", "true", "config", Some(8)),
        ], "repos": [{"name": "web", "settings": [
            row("hooks.pre-remove", r#""x""#, "config", Some(9)),
            row("hooks.enabled.pre-remove", "false", "config", Some(10)),
        ]}]});
        pane.refresh(&Body(body));
        pane.show("hooks");

        pane.set(SWITCH, json!(false));

        let shown = row_of(&pane, SWITCH).map(|row| (row.on(), row.hook));
        assert_eq!(
            shown,
            Some((
                false,
                Some(HookCommand {
                    lines: vec![
                        "just keep".to_owned(),
                        "# tidy".to_owned(),
                        "just tidy".to_owned()
                    ],
                    line: Some(4),
                    repos: vec![
                        ("acme (owner)".to_owned(), vec!["x".to_owned()]),
                        ("web".to_owned(), vec!["x".to_owned()]),
                    ],
                    on_in: vec!["acme (owner)".to_owned()],
                    off_in: vec!["web".to_owned()],
                })
            ))
        );
    }

    #[rstest]
    #[case::within("12", None, true)]
    #[case::above_the_total(
        "13",
        Some("This can't be more than 12, your limit for commands at once."),
        false
    )]
    #[case::not_a_number("many", Some("Use a whole number, 0 or more."), false)]
    #[case::empty("", Some("Use a whole number, 0 or more."), false)]
    fn a_wrong_value_shows_why_and_blocks_save(
        #[case] typed: &str,
        #[case] error: Option<&str>,
        #[case] can_save: bool,
    ) {
        let mut pane = pane();

        pane.type_text(HEAVY, typed);

        let shown = row_of(&pane, HEAVY).and_then(|row| row.error);
        assert_eq!((shown.as_deref(), pane.can_save()), (error, can_save));
    }

    #[rstest]
    #[case::by_key("stall-seconds", &[STALL])]
    #[case::by_name("builds or test suites", &[HEAVY])]
    #[case::by_description("used no CPU", &[STALL])]
    #[case::nothing("zzzz", &[])]
    #[case::cleared("  ", &[])]
    fn a_search_finds_rows_from_any_page(#[case] typed: &str, #[case] found: &[&str]) {
        let mut pane = pane();
        pane.show("guard");

        pane.find(typed);

        let keys: Vec<_> = pane.rows().iter().map(|row| row.setting.key).collect();
        assert_eq!(keys, found);
    }

    #[test]
    fn opening_a_page_ends_the_search() {
        let mut pane = pane();
        pane.find("stall");

        pane.show("guard");

        assert_eq!((pane.typed(), pane.rows().len()), ("", 0));
    }

    #[test]
    fn a_state_row_keeps_its_other_fields_and_goes_when_nothing_is_left() {
        let mut pane = SettingsPane::default();
        let rows = r#"[{"key":"rest.idle","glyph":"z"}]"#;
        let body = json!({"file": "/r/config.yml", "repos": [], "settings": [
            row("state.rows", rows, "app", None),
        ]});
        pane.refresh(&Body(body));
        let sent = |pane: &SettingsPane| pane.value("state.rows");

        pane.set_state("rest.idle", StatePart::Label, Some("Parked"));
        pane.set_state("failure.ci", StatePart::Color, Some("blue"));
        let both = sent(&pane);
        pane.reset_state("rest.idle");
        pane.set_state("failure.ci", StatePart::Color, None);

        assert_eq!(
            (both, sent(&pane)),
            (
                json!([{"key": "rest.idle", "glyph": "z", "label": "Parked"}, {"key": "failure.ci", "color": "blue"}]),
                json!([{"key": "rest.idle", "glyph": "z"}])
            )
        );
    }

    #[test]
    fn a_state_named_twice_reads_and_edits_as_one() {
        let mut pane = SettingsPane::default();
        let rows =
            r#"[{"key":"rest.idle","label":"A","color":"red"},{"key":"rest.idle","label":"B"}]"#;
        let body = json!({"file": "/r/config.yml", "repos": [], "settings": [
            row("state.rows", rows, "app", None),
        ]});
        pane.refresh(&Body(body));

        let read = pane.state_override("rest.idle");
        pane.set_state("rest.idle", StatePart::Label, Some("C"));

        assert_eq!(
            (
                read.label.as_deref(),
                read.color.as_deref(),
                pane.value("state.rows")
            ),
            (
                Some("B"),
                Some("red"),
                json!([{"key": "rest.idle", "label": "C", "color": "red"}])
            )
        );
    }

    #[test]
    fn a_config_yml_value_cannot_be_edited() {
        let mut pane = pane();

        pane.type_text(MAX, "4");
        pane.step(MAX, true);
        pane.reset(MAX);

        let row = row_of(&pane, MAX).map(|row| (row.origin, row.value, row.can_reset));
        assert_eq!(
            (row, pane.unsaved()),
            (Some((Origin::Config(3), json!(12), false)), 0)
        );
    }

    fn repos_pane() -> SettingsPane {
        let mut pane = SettingsPane::default();
        let repo = |name: &str, moved: Option<&str>, workspaces: &[&str]| {
            json!({"name": name, "github": if moved.is_some() { "moved" } else { "found" },
                "slug": format!("o/{name}"), "movedTo": moved, "shell": "", "ownShell": false,
                "workspaces": workspaces})
        };
        let body = json!({"file": "/r/config.yml", "repos": [], "settings": [], "registered": [
            repo("app", None, &["w1"]),
            repo("old", Some("o/app"), &[]),
        ]});
        pane.refresh(&Body(body));
        pane.show("repos");

        pane
    }

    fn sent(pane: &mut SettingsPane) -> Option<Value> {
        pane.save();
        let call = pane.take_call()?;
        let changes = call.args.get("changes")?.as_str()?;

        serde_json::from_str(changes).ok()
    }

    #[rstest]
    #[case::unheld_drops_at_once(&["old"], Some(json!([{"key": "registered", "repo": "old", "value": []}])))]
    #[case::held_is_asked_about_first(&["app"], None)]
    #[case::held_drops_on_the_second_press(&["app", "app"], Some(json!([{"key": "registered", "repo": "app", "value": ["w1"]}])))]
    #[case::keep_takes_it_back(&["old", "old"], None)]
    fn a_drop_waits_for_save(#[case] presses: &[&str], #[case] want: Option<Value>) {
        let mut pane = repos_pane();

        for name in presses {
            pane.press_repo(name);
        }

        assert_eq!(sent(&mut pane), want);
    }

    #[test]
    fn the_redirected_entry_of_a_repo_registered_twice_is_the_one_to_drop() {
        let pane = repos_pane();

        assert_eq!(
            pane.duplicate_repo().map(|found| found.drop).as_deref(),
            Some("old")
        );
    }

    #[test]
    fn a_save_sends_each_edit_and_then_shows_it_as_saved() {
        let mut pane = pane();
        pane.type_text(HEAVY, "4");
        pane.reset_page();
        pane.step(HEAVY, true);

        pane.save();
        let sent = pane.take_call().and_then(|call| {
            call.args
                .get("changes")
                .and_then(Value::as_str)
                .map(str::to_owned)
        });
        pane.posted(Ok(()));

        assert_eq!(
            sent.as_deref(),
            Some(
                r#"[{"key":"defaults.check-queue.heavy-max-parallel","value":2},{"key":"defaults.check-queue.stall-seconds"}]"#
            )
        );
        assert_eq!(pane.unsaved(), 0);
    }

    #[test]
    fn a_refused_save_keeps_the_edits() {
        let mut pane = pane();
        pane.type_text(HEAVY, "4");
        pane.save();

        pane.posted(Err("locked".to_owned()));

        assert_eq!((pane.unsaved(), pane.failure()), (1, Some("locked")));
    }

    #[test]
    fn a_value_put_back_while_saving_is_still_unsaved() {
        let mut pane = pane();
        pane.type_text(HEAVY, "4");
        pane.save();

        pane.type_text(HEAVY, "1");
        pane.discard();
        pane.posted(Ok(()));

        let shown = row_of(&pane, HEAVY).map(|row| row.value);
        assert_eq!((shown, pane.unsaved()), (Some(json!(1)), 1));
    }

    #[test]
    fn a_reset_value_does_not_step() {
        let mut pane = pane();
        pane.reset(STALL);

        pane.step(STALL, true);

        let shown = row_of(&pane, STALL).map(|row| row.value);
        assert_eq!(shown, Some(Value::Null));
    }

    #[test]
    fn typing_the_value_already_held_is_no_change() {
        let mut pane = pane();

        pane.type_text(HEAVY, "3");
        pane.type_text(HEAVY, "1");

        assert_eq!(pane.unsaved(), 0);
    }

    #[test]
    fn the_file_view_nests_what_is_set_with_the_unsaved_edits() {
        let mut pane = pane();
        pane.type_text(HEAVY, "2");

        let lines: Vec<_> = pane
            .document()
            .into_iter()
            .map(|line| (line.depth, line.text, line.line))
            .collect();

        assert_eq!(
            lines,
            [
                (0, "defaults:".to_owned(), None),
                (1, "check-queue:".to_owned(), None),
                (2, "heavy-max-parallel: 2".to_owned(), None),
                (2, "max-parallel: 12".to_owned(), Some(3)),
                (2, "stall-seconds: 90".to_owned(), None),
            ]
        );
    }
}

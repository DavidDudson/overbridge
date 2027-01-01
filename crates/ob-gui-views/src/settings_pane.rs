//! The Settings screen: the settings read, the edits not saved yet and what a save sends. The renderer draws them.
//! It shows every repo's global values, or one repo's: its `repos.<name>` overrides over the global ones.

use std::collections::{BTreeMap, BTreeSet};

use ob_gui_api::Query;
use ob_proto::gui::{
    ConfigButton, ConfigSetting, ConfigSettings, ConfigSource, RegisteredRepo, RepoConfig, Repos,
};
use serde_json::{Map, Value, json};

use crate::call::ActionCall;
use crate::fetch::Fetch;
use crate::key::{ViewKey, plain};
use crate::settings_buttons::{self, BUTTON_LAYOUT, ButtonItem, Change};
use crate::settings_pages::{
    Control, FIRST_PAGE, MODS_OFF, Page, REPOS_PAGE, SETTINGS_PAGES, STATE_ROWS, Setting,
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
    /// The open repo does not override it.
    Global,
    /// The open repo does not override it, and its owner sets it in `config.yml`.
    Owner,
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
pub struct ModItem {
    pub name: String,
    /// Ships with overbridge, rather than installed in the mods folder.
    pub bundled: bool,
    pub on: bool,
    /// The workspaces whose running agent does not yet match the saved choice.
    pub pending: Vec<String>,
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
    /// When the open repo overrides it, the value for every repo that it replaces, as a field holds it.
    pub replaces: Option<String>,
    /// The repos that override it, listed while every repo is open.
    pub differs: Vec<RepoValue>,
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoValue {
    pub repo: String,
    pub value: String,
}

/// One entry of the "Settings for" switcher.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScopeChoice {
    /// None is every repo.
    pub repo: Option<String>,
    /// How many keys the repo overrides.
    pub changes: usize,
    pub open: bool,
}

const COMMENT_MODE: &str = "comments.mode";

/// What an edit writes. A repo's key is spelled without `defaults.`, as `repos.<name>` takes it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Target {
    repo: Option<String>,
    key: String,
}

fn entries(layout: &Value) -> Vec<Value> {
    layout.as_array().cloned().unwrap_or_default()
}

fn spelled(repo: Option<&str>, key: &str) -> Target {
    let key = repo.map_or(key, |_| key.strip_prefix("defaults.").unwrap_or(key));

    Target {
        repo: repo.map(str::to_owned),
        key: key.to_owned(),
    }
}

impl SettingRow {
    /// Whether a toggle or a hook's switch is on. A hook reset and not saved yet is on.
    #[must_use]
    pub fn on(&self) -> bool {
        self.value.as_bool().unwrap_or_else(|| self.hook.is_some())
    }

    /// The value as a field holds it. A mapping (`shell`) shows its `enter` command.
    #[must_use]
    pub fn text(&self) -> String {
        let held = if self.mapping() {
            self.value.get("enter").unwrap_or(&Value::Null)
        } else {
            &self.value
        };

        text_of(held)
    }

    /// Whether the value is a mapping a file sets, which a field must not write over.
    #[must_use]
    pub fn mapping(&self) -> bool {
        self.value.is_object()
    }

    /// Whether `choice` is the one held. A mapping (`ide`) is picked by its `name`.
    #[must_use]
    pub fn picks(&self, choice: &str) -> bool {
        self.value.get("name").unwrap_or(&self.value) == choice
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

/// The patterns of a `{pattern, reason}` list, as [`Control::Patterns`] shows them.
#[must_use]
pub fn patterns_of(list: &Value) -> Vec<String> {
    list.as_array()
        .into_iter()
        .flatten()
        .filter_map(|entry| entry.get("pattern")?.as_str())
        .map(ToOwned::to_owned)
        .collect()
}

/// The list holding `patterns`: one `list` already has keeps its entry, a new one takes `reason`.
#[must_use]
pub fn with_patterns(list: &Value, patterns: &[String], reason: &str) -> Value {
    patterns
        .iter()
        .map(|pattern| {
            list.as_array()
                .into_iter()
                .flatten()
                .find(|entry| entry.get("pattern").and_then(Value::as_str) == Some(pattern))
                .cloned()
                .unwrap_or_else(|| {
                    Value::Object(Map::from_iter([
                        ("pattern".to_owned(), Value::from(pattern.as_str())),
                        ("reason".to_owned(), Value::from(reason)),
                    ]))
                })
        })
        .collect()
}

const OWNER: &str = " (owner)";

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

/// A file view's values and their `config.yml` lines, by key path.
type Set<'a> = BTreeMap<Vec<&'a str>, (Value, Option<u32>)>;

#[derive(Debug)]
pub struct SettingsPane {
    read: Slot<ConfigSettings>,
    listed: Slot<Repos>,
    page: &'static str,
    /// The repo the screen is open for; none is every repo.
    scope: Option<String>,
    typed: String,
    query: Query,
    edits: BTreeMap<Target, Edit>,
    sending: Option<Sent>,
    call: Option<ActionCall>,
    refused: Option<String>,
    repos: RepoEdits,
    add: Option<AddRepo>,
}

/// What a save that is out holds.
#[derive(Debug)]
struct Sent {
    edits: BTreeMap<Target, Edit>,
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
            listed: Slot::default(),
            page: FIRST_PAGE,
            scope: None,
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
        vec![ViewKey::Settings, ViewKey::Repos]
    }

    /// Returns whether to redraw.
    pub fn refresh(&mut self, fetch: &dyn Fetch) -> bool {
        self.read.refresh(fetch, &ViewKey::Settings)
    }

    /// The registered repos, which the switcher lists. Returns whether to redraw.
    pub fn refresh_repos(&mut self, fetch: &dyn Fetch) -> bool {
        self.listed.refresh(fetch, &ViewKey::Repos)
    }

    #[must_use]
    pub const fn loaded(&self) -> bool {
        self.read.model().is_some()
    }

    /// The settings as last read, without the edits.
    #[must_use]
    pub const fn model(&self) -> Option<&ConfigSettings> {
        self.read.model()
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

    #[must_use]
    pub fn scope(&self) -> Option<&str> {
        self.scope.as_deref()
    }

    /// Opens every repo, or one. A page the repo cannot override gives way to the first it can.
    pub fn show_scope(&mut self, repo: Option<&str>) {
        self.scope = repo.map(str::to_owned);
        let pages = self.pages();

        if let Some(first) = pages.first()
            && pages.iter().all(|page| page.id != self.page)
        {
            self.page = first.id;
        }
    }

    /// The pages the nav lists: one repo has only those with a setting it may override.
    #[must_use]
    pub fn pages(&self) -> Vec<&'static Page> {
        SETTINGS_PAGES
            .iter()
            .filter(|page| {
                self.scope.is_none()
                    || page
                        .settings
                        .iter()
                        .any(|setting| self.entry(setting.key).is_some_and(|entry| entry.per_repo))
            })
            .collect()
    }

    fn repo_names(&self) -> BTreeSet<&str> {
        let registered = self
            .listed
            .model()
            .into_iter()
            .flat_map(|model| &model.repos);
        let overriding = self.read.model().into_iter().flat_map(|model| &model.repos);

        registered
            .map(|repo| repo.repo.as_str())
            .chain(overriding.map(|repo| repo.name.as_str()))
            // the open repo stays listed, so there is always a way back from it
            .chain(self.scope.as_deref())
            .collect()
    }

    /// The keys `repo` overrides, with the edits not saved yet.
    fn overrides(&self, repo: &str) -> BTreeSet<&str> {
        let held = self
            .repo_entries(repo)
            .iter()
            .map(|entry| entry.key.as_str());
        let edited = self
            .edits
            .keys()
            .filter(|target| target.repo.as_deref() == Some(repo))
            .map(|target| target.key.as_str());

        held.chain(edited)
            .filter(|key| {
                let target = spelled(Some(repo), key);
                !matches!(self.edits.get(&target), Some(None))
            })
            .collect()
    }

    /// Every repo, then each one by name.
    #[must_use]
    pub fn scopes(&self) -> Vec<ScopeChoice> {
        let every = ScopeChoice {
            repo: None,
            changes: 0,
            open: self.scope.is_none(),
        };
        let repos = self.repo_names().into_iter().map(|name| ScopeChoice {
            repo: Some(name.to_owned()),
            changes: self.overrides(name).len(),
            open: self.scope.as_deref() == Some(name),
        });

        std::iter::once(every).chain(repos).collect()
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
    fn set_by(&self, key: &str) -> Vec<(String, Value)> {
        let Some(model) = self.read.model() else {
            return Vec::new();
        };
        let owners = model.settings.iter().filter_map(|setting| {
            let (owner, rest) = setting.key.strip_prefix("owners.")?.split_once('.')?;

            (rest == key).then(|| (format!("{}{OWNER}", plain(owner)), parsed(setting)))
        });
        let repos = model.repos.iter().filter_map(|repo| {
            let setting = repo.settings.iter().find(|setting| setting.key == key)?;

            Some((plain(&repo.name), parsed(setting)))
        });

        owners.chain(repos).collect()
    }

    /// The open repo's own command where it sets one, else what it may take from the other layers.
    fn hook_command(&self, key: &str, switch: &str) -> HookCommand {
        let spelled = |key: &str| key.strip_prefix("defaults.").unwrap_or(key).to_owned();
        let own = self.scope().and_then(|repo| {
            self.repo_entries(repo)
                .iter()
                .find(|entry| entry.key == spelled(key))
        });
        let entry = own.or_else(|| self.entry(key));
        let lines = entry
            .map(parsed)
            .map_or_else(Vec::new, |value| shell(&value));
        let every = self.scope.is_none();
        // the repos that switch it differently are listed with the row, so only owners are named here
        let switched: Vec<_> = self
            .set_by(&spelled(switch))
            .into_iter()
            .filter(|(name, _)| every && name.ends_with(OWNER))
            .collect();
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
                .set_by(&spelled(key))
                .into_iter()
                .filter(|(name, _)| every || (own.is_none() && name.ends_with(OWNER)))
                .map(|(name, value)| (name, shell(&value)))
                .collect(),
            on_in: said(true),
            off_in: said(false),
        }
    }

    fn repo_entries(&self, repo: &str) -> &[ConfigSetting] {
        self.read
            .model()
            .and_then(|model| model.repos.iter().find(|held| held.name == repo))
            .map_or(&[], |held| held.settings.as_slice())
    }

    /// What the files hold for exactly this repo and key.
    fn held(&self, target: &Target) -> Option<&ConfigSetting> {
        target.repo.as_deref().map_or_else(
            || self.entry(&target.key),
            |repo| {
                self.repo_entries(repo)
                    .iter()
                    .find(|entry| entry.key == target.key)
            },
        )
    }

    /// What a repo that does not override `repo_key` takes, with the edit for every repo not saved yet.
    fn inherited(&self, repo_key: &str) -> Value {
        self.read
            .model()
            .and_then(|model| {
                model
                    .settings
                    .iter()
                    .find(|entry| spelled(Some(""), &entry.key).key == repo_key)
            })
            .map_or(Value::Null, |entry| self.value(None, &entry.key))
    }

    /// What the repo's owner sets for `key`: only `comments.mode` is layered here.
    fn owner_value(&self, repo: &str, key: &str) -> Option<Value> {
        let key = spelled(Some(repo), key).key;
        let model = self.read.model()?;
        let slug = model
            .registered
            .iter()
            .find(|listed| listed.name == repo)?
            .slug
            .as_deref()?;
        let (owner, _) = slug.split_once('/')?;

        (key == COMMENT_MODE).then_some(())?;
        model.settings.iter().find_map(|setting| {
            let (name, rest) = setting.key.strip_prefix("owners.")?.split_once('.')?;

            (rest == key && name.eq_ignore_ascii_case(owner)).then(|| parsed(setting))
        })
    }

    /// What a repo takes for a key it does not set: what its owner sets, else what every repo takes.
    fn beneath(&self, repo: &str, key: &str) -> Value {
        let owners = self
            .read
            .model()
            .filter(|_| spelled(Some(repo), key) == spelled(Some(repo), BUTTON_LAYOUT))
            .and_then(|model| {
                model
                    .buttons
                    .iter()
                    .find(|list| list.repo.as_deref() == Some(repo))
            })
            .and_then(|list| list.owner_layout.as_ref());

        owners.map_or_else(
            || {
                self.owner_value(repo, key)
                    .unwrap_or_else(|| self.inherited(key))
            },
            |places| json!(places),
        )
    }

    /// What a key comes to in a scope, without that scope's own edit.
    fn saved(&self, target: &Target) -> Value {
        match (self.held(target), &target.repo) {
            (Some(entry), _) => parsed(entry),
            (None, Some(repo)) => self.beneath(repo, &target.key),
            (None, None) => Value::Null,
        }
    }

    fn value(&self, repo: Option<&str>, key: &str) -> Value {
        let target = spelled(repo, key);

        match (self.edits.get(&target), repo) {
            (Some(Some(value)), _) => value.clone(),
            (Some(None), Some(repo)) => self.beneath(repo, &target.key),
            (Some(None), None) => Value::Null,
            (None, _) => self.saved(&target),
        }
    }

    fn origin(&self, target: &Target) -> Origin {
        match (self.held(target), target.repo.as_deref()) {
            (Some(entry), _) => Origin::of(entry),
            (None, Some(repo)) if self.owner_value(repo, &target.key).is_some() => Origin::Owner,
            (None, Some(_)) => Origin::Global,
            (None, None) => Origin::Default,
        }
    }

    fn setting(key: &str) -> Option<&'static Setting> {
        SETTINGS_PAGES
            .iter()
            .flat_map(|page| page.settings)
            .find(|setting| setting.key == key)
    }

    fn error_of(&self, repo: Option<&str>, setting: &Setting) -> Option<String> {
        let Control::Number {
            min,
            at_most,
            optional,
            ..
        } = setting.control
        else {
            return None;
        };
        let edited = self.edits.get(&spelled(repo, setting.key));
        let value = self.value(repo, setting.key);

        // A reset to a default not known here, and a key nothing sets, have nothing to check.
        if (matches!(edited, Some(None)) && (repo.is_none() || value.is_null()))
            || (value.is_null() && (optional || edited.is_none()))
        {
            return None;
        }
        let Some(number) = value.as_u64().filter(|number| *number >= min) else {
            return Some(format!("Use a whole number, {min} or more."));
        };
        let limit = self.value(repo, at_most?).as_u64()?;

        (number > limit)
            .then(|| format!("This can't be more than {limit}, your limit for commands at once."))
    }

    /// The first scope where a save would write a value that is wrong, on its own or against its limit.
    fn blocked(&self) -> Option<Target> {
        self.edits.keys().find_map(|target| {
            let repo = target.repo.as_deref();
            // a value for every repo is also checked against what each repo overrides
            let repos = repo.map_or_else(|| self.repo_names(), |_| BTreeSet::new());

            SETTINGS_PAGES
                .iter()
                .flat_map(|page| page.settings)
                .filter(|setting| {
                    let bound = match setting.control {
                        Control::Number { at_most, .. } => at_most,
                        Control::Toggle
                        | Control::ByRole
                        | Control::Segmented(_)
                        | Control::Choice(_)
                        | Control::Radio(_)
                        | Control::Text
                        | Control::List
                        | Control::Patterns { .. }
                        | Control::States
                        | Control::Buttons
                        | Control::Mods
                        | Control::Hook { .. } => None,
                    };
                    let edited = |key| self.edits.contains_key(&spelled(repo, key));

                    edited(setting.key) || bound.is_some_and(edited)
                })
                .find_map(|setting| {
                    std::iter::once(repo)
                        .chain(repos.iter().map(|name| Some(*name)))
                        .find(|scope| self.error_of(*scope, setting).is_some())
                        .map(|scope| Target {
                            repo: scope.map(str::to_owned),
                            key: setting.key.to_owned(),
                        })
                })
        })
    }

    /// The owners whose repos take their own comment mode over every repo's.
    fn owner_modes(&self) -> Option<String> {
        let said: Vec<_> = self
            .set_by(COMMENT_MODE)
            .into_iter()
            .filter(|(name, _)| name.ends_with(OWNER))
            .map(|(name, value)| format!("{name} sets {}", text_of(&value)))
            .collect();

        (!said.is_empty()).then(|| format!("In config.yml, {}.", said.join(", ")))
    }

    fn note_of(&self, setting: &Setting) -> Option<String> {
        if spelled(Some(""), setting.key).key == COMMENT_MODE && self.scope.is_none() {
            return self.owner_modes();
        }
        let Control::Number { unit, .. } = setting.control else {
            return None;
        };
        let number = self.value(self.scope(), setting.key).as_u64()?;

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

    fn differs(&self, key: &str) -> Vec<RepoValue> {
        if self.scope.is_some() {
            return Vec::new();
        }

        self.repo_names()
            .into_iter()
            .filter(|repo| {
                self.overrides(repo)
                    .contains(spelled(Some(repo), key).key.as_str())
            })
            .map(|repo| RepoValue {
                repo: repo.to_owned(),
                value: text_of(&self.value(Some(repo), key)),
            })
            .collect()
    }

    /// The open page's rows, or during a search the matches from every page. A key the report lacks has none, nor
    /// has one the open repo cannot override.
    #[must_use]
    pub fn rows(&self) -> Vec<SettingRow> {
        let repo = self.scope();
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
                let entry = self
                    .entry(setting.key)
                    .filter(|entry| repo.is_none() || entry.per_repo)?;
                let target = spelled(repo, setting.key);
                // the environment outranks what a repo would override
                let origin = match (self.origin(&target), Origin::of(entry)) {
                    (Origin::Global, Origin::Env) => Origin::Env,
                    (origin, _) => origin,
                };
                let edit = self.edits.get(&target);
                let can_reset =
                    !origin.locked() && edit.map_or(origin == Origin::App, Option::is_some);
                let overridden = repo.is_some()
                    && edit.map_or_else(|| self.held(&target).is_some(), Option::is_some);

                Some(SettingRow {
                    setting,
                    value: self.value(repo, setting.key),
                    origin,
                    changed: edit.is_some(),
                    can_reset,
                    error: self.error_of(repo, setting),
                    note: self.note_of(setting),
                    restart: entry.restart,
                    hook: match setting.control {
                        Control::Hook { command } => Some(self.hook_command(command, setting.key)),
                        Control::Number { .. }
                        | Control::Toggle
                        | Control::ByRole
                        | Control::Segmented(_)
                        | Control::Choice(_)
                        | Control::Radio(_)
                        | Control::Text
                        | Control::List
                        | Control::Patterns { .. }
                        | Control::States
                        | Control::Buttons
                        | Control::Mods => None,
                    },
                    replaces: overridden.then(|| text_of(&self.value(None, setting.key))),
                    differs: self.differs(setting.key),
                })
            })
            .collect()
    }

    fn put(&mut self, target: Target, edit: Edit) {
        if target.repo.is_none() && self.entry(&target.key).is_none() {
            return;
        }
        let origin = self.origin(&target);

        if origin.locked() {
            return;
        }
        // while a save is out, the entry is not what the file will hold
        let in_flight = self
            .sending
            .as_ref()
            .is_some_and(|sent| sent.edits.contains_key(&target));
        let same = !in_flight
            && edit.as_ref().map_or_else(
                || origin != Origin::App,
                |value| *value == self.saved(&target),
            );

        self.refused = None;
        if same {
            self.edits.remove(&target);
        } else {
            self.edits.insert(target, edit);
        }
    }

    fn put_open(&mut self, key: &str, edit: Edit) {
        let repo = self.scope();

        if repo.is_some() && !self.entry(key).is_some_and(|entry| entry.per_repo) {
            return;
        }
        self.put(spelled(repo, key), edit);
    }

    pub fn set(&mut self, key: &str, value: Value) {
        self.put_open(key, Some(value));
    }

    /// What a number or text field now holds.
    pub fn type_text(&mut self, key: &str, text: &str) {
        let Some(setting) = Self::setting(key) else {
            return;
        };
        let Control::Number { optional, .. } = setting.control else {
            // no text key takes "", so emptying resets; not in a repo, where the global value would refill the field
            let emptied = text.trim().is_empty() && self.scope.is_none();

            return self.put_open(key, (!emptied).then(|| Value::from(text)));
        };
        let text = text.trim();

        match text.parse::<u64>() {
            Ok(number) => self.put_open(key, Some(Value::from(number))),
            // in a repo a reset shows the global value, which would refill the field being retyped
            Err(_) if text.is_empty() && optional && self.scope.is_none() => {
                self.put_open(key, None);
            }
            // kept as typed, so the field shows it and says why it cannot be saved
            Err(_) => self.put_open(key, Some(Value::from(text))),
        }
    }

    /// The stepper buttons of a number field.
    pub fn step(&mut self, key: &str, up: bool) {
        let Some(Control::Number { min, .. }) = Self::setting(key).map(|setting| setting.control)
        else {
            return;
        };
        let repo = self.scope();
        // the default a reset brings back is not known here, so there is nothing to step from
        if repo.is_none() && matches!(self.edits.get(&spelled(None, key)), Some(None)) {
            return;
        }
        let next = match self.value(repo, key).as_u64() {
            Some(number) if up => number.saturating_add(1),
            Some(number) => number.saturating_sub(1).max(min),
            None => min.max(1),
        };

        self.set(key, Value::from(next));
    }

    /// Back to the default, or in a repo back to the global value.
    pub fn reset(&mut self, key: &str) {
        self.put_open(key, None);
    }

    fn state_rows(&self) -> Vec<Value> {
        self.value(None, STATE_ROWS)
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

        self.put(spelled(None, STATE_ROWS), edit);
    }

    fn configured_buttons(&self) -> &[ConfigButton] {
        let found = |repo: Option<&str>| {
            self.read
                .model()?
                .buttons
                .iter()
                .find(|list| list.repo.as_deref() == repo)
        };

        found(self.scope())
            .or_else(|| found(None))
            .map_or(&[], |list| list.buttons.as_slice())
    }

    /// What the open scope draws with no layout of its own.
    fn inherited_layout(&self) -> Vec<Value> {
        self.scope().map_or_else(Vec::new, |repo| {
            entries(&self.beneath(repo, &spelled(Some(repo), BUTTON_LAYOUT).key))
        })
    }

    fn button_layout(&self) -> Vec<Value> {
        entries(&self.value(self.scope(), BUTTON_LAYOUT))
    }

    /// The open scope's buttons, in the order they show.
    #[must_use]
    pub fn button_items(&self) -> Vec<ButtonItem> {
        settings_buttons::items(self.configured_buttons(), &self.button_layout())
    }

    /// Each mod a workspace can load, on unless the list holds its name.
    #[must_use]
    pub fn mod_items(&self) -> Vec<ModItem> {
        let off = entries(&self.value(None, MODS_OFF));

        self.read.model().map_or_else(Vec::new, |model| {
            model
                .mods
                .iter()
                .map(|found| ModItem {
                    name: found.name.clone(),
                    bundled: found.bundled,
                    on: !off.iter().any(|name| *name == found.name.as_str()),
                    pending: found.pending.clone(),
                })
                .collect()
        })
    }

    pub fn toggle_mod(&mut self, name: &str) {
        let mut off = entries(&self.value(None, MODS_OFF));
        let held = off.len();

        off.retain(|listed| *listed != name);
        if off.len() == held {
            off.push(Value::from(name));
        }

        self.put(spelled(None, MODS_OFF), Some(Value::Array(off)));
    }

    pub fn toggle_button(&mut self, id: &str) {
        self.put_button(id, Change::Toggle);
    }

    pub fn move_button(&mut self, id: &str, left: bool) {
        self.put_button(id, if left { Change::Left } else { Change::Right });
    }

    fn put_button(&mut self, id: &str, change: Change) {
        let next = settings_buttons::changed(
            self.configured_buttons(),
            &self.button_layout(),
            &self.inherited_layout(),
            id,
            change,
        );

        self.put_open(BUTTON_LAYOUT, next.map(Value::Array));
    }

    pub fn reset_page(&mut self) {
        if self.page == REPOS_PAGE {
            self.repos.clear();
        }
        for setting in self.page().settings {
            self.put_open(setting.key, None);
        }
    }

    /// Every value the app set in the open scope, on any page or none.
    pub fn reset_all(&mut self) {
        let targets: Vec<Target> = self.scope.as_deref().map_or_else(
            || {
                self.read.model().map_or_else(Vec::new, |model| {
                    model
                        .settings
                        .iter()
                        .map(|setting| spelled(None, &setting.key))
                        .collect()
                })
            },
            |repo| {
                self.overrides(repo)
                    .into_iter()
                    .map(|key| spelled(Some(repo), key))
                    .collect()
            },
        );

        for target in targets {
            self.put(target, None);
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

    /// Across every scope.
    #[must_use]
    pub fn unsaved(&self) -> usize {
        self.edits.len().saturating_add(self.repos.drops.len())
    }

    /// In the open scope.
    #[must_use]
    pub fn unsaved_on(&self, page: &Page) -> usize {
        if page.id == REPOS_PAGE {
            return self.repos.drops.len();
        }
        page.settings
            .iter()
            .filter(|setting| self.edits.contains_key(&spelled(self.scope(), setting.key)))
            .count()
    }

    #[must_use]
    pub fn can_save(&self) -> bool {
        self.unsaved() > 0 && !self.sending_any() && self.blocked().is_none()
    }

    /// Whether an edit's error holds the save back.
    #[must_use]
    pub fn has_errors(&self) -> bool {
        self.blocked().is_some()
    }

    /// The repo whose error holds the save back, when it is not on screen.
    #[must_use]
    pub fn error_elsewhere(&self) -> Option<String> {
        self.blocked()
            .map(|target| target.repo)
            .filter(|repo| repo.as_deref() != self.scope())
            .map(|repo| repo.unwrap_or_else(|| "all repos".to_owned()))
    }

    pub fn save(&mut self) {
        if !self.can_save() {
            return;
        }
        let changes: Vec<Value> = self
            .edits
            .iter()
            .map(|(target, edit)| {
                let repo = target.repo.as_ref().map(|repo| ("repo", json!(repo)));
                let value = edit.as_ref().map(|value| ("value", value.clone()));

                std::iter::once(("key", json!(target.key)))
                    .chain(repo)
                    .chain(value)
                    .map(|(name, held)| (name.to_owned(), held))
                    .collect::<Map<_, _>>()
                    .into()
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
        for (target, edit) in sent.edits {
            // a newer edit stays pending, over what this one wrote
            if self.edits.get(&target) == Some(&edit) {
                self.edits.remove(&target);
            }
            if let Some(model) = self.read.model_mut() {
                apply(model, &target, edit);
            }
        }
    }

    fn every_set<'a>(&self, model: &'a ConfigSettings) -> Set<'a> {
        model
            .settings
            .iter()
            .filter(|entry| {
                entry.source != ConfigSource::Default
                    || self.edits.contains_key(&spelled(None, &entry.key))
            })
            .map(|entry| {
                let path = entry.key.split('.').collect();
                (path, (self.value(None, &entry.key), entry.line))
            })
            .collect()
    }

    fn repo_set<'a>(&'a self, repo: &'a str) -> Set<'a> {
        self.overrides(repo)
            .into_iter()
            .map(|key| {
                let target = spelled(Some(repo), key);
                let held = self.held(&target);
                let value = self.edits.get(&target).cloned().map_or_else(
                    || held.map_or(Value::Null, parsed),
                    |edit| edit.unwrap_or(Value::Null),
                );
                let path = ["repos", repo].into_iter().chain(key.split('.')).collect();
                (path, (value, held.and_then(|entry| entry.line)))
            })
            .collect()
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

    /// The values that are set, nested as the file writes them, with the edits not saved yet. One repo lists only
    /// what it overrides.
    #[must_use]
    pub fn document(&self) -> Vec<DocLine> {
        let Some(model) = self.read.model() else {
            return Vec::new();
        };
        let set = self
            .scope()
            .map_or_else(|| self.every_set(model), |repo| self.repo_set(repo));
        let mut above: Vec<&str> = Vec::new();
        let mut lines = Vec::new();

        for (mut parts, (value, line)) in set.into_iter().filter(|(_, (value, _))| !value.is_null())
        {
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

/// Writes a saved edit into the read.
fn apply(model: &mut ConfigSettings, target: &Target, edit: Edit) {
    let Some(repo) = &target.repo else {
        if let Some(entry) = model
            .settings
            .iter_mut()
            .find(|entry| entry.key == target.key)
        {
            entry.source = match edit {
                Some(_) => ConfigSource::App,
                None => ConfigSource::Default,
            };
            entry.value = edit.unwrap_or(Value::Null).to_string();
        }
        return;
    };
    if !model.repos.iter().any(|held| held.name == *repo) {
        model.repos.push(RepoConfig {
            name: repo.clone(),
            settings: Vec::new(),
        });
    }
    let Some(settings) = model
        .repos
        .iter_mut()
        .find(|held| held.name == *repo)
        .map(|held| &mut held.settings)
    else {
        return;
    };

    settings.retain(|entry| entry.key != target.key);
    settings.extend(edit.map(|value| ConfigSetting {
        key: target.key.clone(),
        value: value.to_string(),
        source: ConfigSource::App,
        line: None,
        per_repo: true,
        restart: false,
    }));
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

    fn repo_pane() -> SettingsPane {
        let mut pane = SettingsPane::default();
        let body = json!({"file": "/r/config.yml", "settings": [
            row(MAX, "12", "config", Some(3)),
            row(HEAVY, "1", "default", None),
            row(STALL, "90", "app", None),
        ], "repos": [{"name": "web", "settings": [
            row("check-queue.stall-seconds", "30", "app", None),
        ]}]});
        pane.refresh(&Body(body));
        pane.show_scope(Some("web"));

        pane
    }

    fn sent(pane: &mut SettingsPane) -> Option<String> {
        pane.save();
        pane.take_call().and_then(|call| {
            call.args
                .get("changes")
                .and_then(Value::as_str)
                .map(str::to_owned)
        })
    }

    #[test]
    fn an_override_saves_under_that_repo_only() {
        let mut pane = repo_pane();

        pane.type_text(HEAVY, "4");
        let sent = sent(&mut pane);
        pane.posted(Ok(()));

        assert_eq!(
            sent.as_deref(),
            Some(r#"[{"key":"check-queue.heavy-max-parallel","repo":"web","value":4}]"#)
        );
        let here = row_of(&pane, HEAVY).map(|row| (row.value, row.replaces));
        assert_eq!(here, Some((json!(4), Some("1".to_owned()))));
        pane.show_scope(None);
        let every = row_of(&pane, HEAVY).map(|row| row.value);
        assert_eq!(every, Some(json!(1)));
    }

    #[test]
    fn a_value_cleared_in_a_repo_stays_empty_until_retyped() {
        let mut pane = repo_pane();

        pane.type_text(MAX, "");
        let cleared = row_of(&pane, MAX).map(|row| row.value);

        assert_eq!(cleared, Some(json!("")));
        assert!(!pane.can_save());
    }

    #[test]
    fn a_global_value_over_a_repos_limit_holds_the_save() {
        let mut pane = repo_pane();
        pane.type_text(MAX, "2");
        let _saved = sent(&mut pane);
        pane.posted(Ok(()));
        pane.show_scope(None);

        pane.type_text(HEAVY, "4");

        assert!(!pane.can_save());
        assert_eq!(pane.error_elsewhere(), Some("web".to_owned()));
    }

    #[test]
    fn a_repo_stays_listed_after_its_last_override_goes() {
        let mut pane = repo_pane();

        pane.reset(STALL);
        let _saved = sent(&mut pane);
        pane.posted(Ok(()));

        let listed: Vec<_> = pane.scopes().into_iter().map(|scope| scope.repo).collect();
        assert_eq!(listed, [None, Some("web".to_owned())]);
    }

    #[test]
    fn a_reset_for_every_repo_and_for_one_save_together() {
        let mut pane = repo_pane();
        pane.show_scope(None);
        pane.reset(STALL);
        pane.show_scope(Some("web"));

        pane.reset(STALL);

        assert!(pane.can_save());
    }

    #[test]
    fn a_saved_override_is_held_under_a_newer_edit() {
        let mut pane = repo_pane();
        pane.type_text(HEAVY, "4");
        let _sent = sent(&mut pane);
        pane.type_text(HEAVY, "5");
        pane.posted(Ok(()));

        pane.reset(HEAVY);

        assert_eq!(
            sent(&mut pane).as_deref(),
            Some(r#"[{"key":"check-queue.heavy-max-parallel","repo":"web"}]"#)
        );
    }

    #[test]
    fn reset_to_global_removes_the_override() {
        let mut pane = repo_pane();

        pane.reset(STALL);
        let sent = sent(&mut pane);
        pane.posted(Ok(()));

        assert_eq!(
            sent.as_deref(),
            Some(r#"[{"key":"check-queue.stall-seconds","repo":"web"}]"#)
        );
        let row = row_of(&pane, STALL).map(|row| (row.value, row.origin, row.replaces));
        assert_eq!(row, Some((json!(90), Origin::Global, None)));
    }

    #[test]
    fn a_repo_can_override_what_config_yml_sets_for_every_repo() {
        let mut pane = repo_pane();

        pane.step(MAX, false);

        let row = row_of(&pane, MAX).map(|row| (row.origin, row.value));
        assert_eq!(row, Some((Origin::Global, json!(11))));
    }

    #[test]
    fn each_repo_counts_its_changes_and_every_repo_links_to_them() {
        let mut pane = repo_pane();
        pane.refresh_repos(&Body(json!({"repos": [
            {"repo": "web", "state": "ready"},
            {"repo": "api", "state": "ready"},
        ]})));
        pane.type_text(HEAVY, "4");

        pane.show_scope(None);

        let scopes: Vec<_> = pane
            .scopes()
            .into_iter()
            .map(|scope| (scope.repo, scope.changes))
            .collect();
        assert_eq!(
            scopes,
            [
                (None, 0),
                (Some("api".to_owned()), 0),
                (Some("web".to_owned()), 2)
            ]
        );
        let differs = row_of(&pane, STALL).map(|row| row.differs);
        assert_eq!(
            differs,
            Some(vec![RepoValue {
                repo: "web".to_owned(),
                value: "30".to_owned()
            }])
        );
    }

    #[test]
    fn a_repo_lists_only_the_pages_and_values_it_overrides() {
        let pane = repo_pane();

        let pages: Vec<_> = pane.pages().into_iter().map(|page| page.id).collect();
        let lines: Vec<_> = pane.document().into_iter().map(|line| line.text).collect();

        assert_eq!(pages, ["check-queue"]);
        assert_eq!(
            lines,
            ["repos:", "web:", "check-queue:", "stall-seconds: 30"]
        );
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

    #[test]
    fn a_mod_switched_off_is_saved_by_name_and_switched_on_again() {
        let mut pane = SettingsPane::default();
        let body = json!({"file": "/r/config.yml", "repos": [], "settings": [
            row("mods-off", r#"["lint"]"#, "app", None),
        ], "mods": [{"name": "panel"}, {"name": "lint", "bundled": true}]});
        pane.refresh(&Body(body));
        let on = |pane: &SettingsPane| -> Vec<bool> {
            pane.mod_items().iter().map(|item| item.on).collect()
        };

        assert_eq!(on(&pane), [true, false]);
        pane.toggle_mod("panel");
        assert_eq!(on(&pane), [false, false]);
        pane.toggle_mod("lint");
        assert_eq!(on(&pane), [false, true]);
    }

    #[test]
    fn a_repo_with_no_layout_of_its_own_takes_its_owners() {
        let mut pane = SettingsPane::default();
        let button = json!({"id": "docs", "label": "Docs", "kind": "url", "status": true});
        let body = json!({"file": "/r/config.yml", "settings": [
            row("defaults.button-layout", "[]", "default", None),
        ], "repos": [], "buttons": [
            {"buttons": [button]},
            {"repo": "web", "buttons": [button], "ownerLayout": [{"id": "docs", "off": true}]},
        ]});
        pane.refresh(&Body(body));
        pane.show_scope(Some("web"));
        let on = |pane: &SettingsPane| pane.button_items().first().map(|item| item.on);

        assert_eq!(on(&pane), Some(false));
        pane.toggle_button("docs");
        assert_eq!((on(&pane), pane.unsaved()), (Some(true), 1));
        pane.toggle_button("docs");
        assert_eq!((on(&pane), pane.unsaved()), (Some(false), 0));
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
                    off_in: Vec::new(),
                })
            ))
        );
    }

    #[test]
    fn an_open_repo_shows_its_own_hook_command() {
        const SWITCH: &str = "defaults.hooks.enabled.pre-remove";
        let mut pane = SettingsPane::default();
        let mut body = json!({"file": "/r/config.yml", "settings": [
            row("hooks.pre-remove", r#""just keep""#, "config", Some(4)),
            row(SWITCH, "true", "default", None),
        ], "repos": [{"name": "web", "settings": [
            row("hooks.pre-remove", r#""x""#, "config", Some(9)),
        ]}]});
        body["settings"][1]["perRepo"] = json!(true);
        pane.refresh(&Body(body));
        pane.show("hooks");

        pane.show_scope(Some("web"));

        let command = row_of(&pane, SWITCH).and_then(|row| row.hook);
        let shown = command.map(|command| (command.lines, command.line, command.repos));
        assert_eq!(shown, Some((vec!["x".to_owned()], Some(9), Vec::new())));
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
        let sent = |pane: &SettingsPane| pane.value(None, "state.rows");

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
                pane.value(None, "state.rows")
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

    #[test]
    fn a_repo_takes_its_owners_comment_mode() {
        const MODE: &str = "defaults.comments.mode";
        let mut pane = SettingsPane::default();
        let body = json!({"file": "/r/config.yml", "repos": [], "settings": [
            row(MODE, "\"all\"", "default", None),
            row("owners.Acme.comments.mode", "\"none\"", "config", Some(2)),
        ], "registered": [{"name": "app", "github": "found", "slug": "acme/app", "movedTo": null,
            "shell": "", "ownShell": false, "workspaces": []}]});
        pane.refresh(&Body(body));
        pane.show("comments");
        pane.show_scope(Some("app"));

        let shown = row_of(&pane, MODE).map(|row| (row.value, row.origin));
        pane.set(MODE, json!("all"));

        assert_eq!(
            (shown, sent_changes(&mut pane)),
            (
                Some((json!("none"), Origin::Owner)),
                Some(json!([{"key": "comments.mode", "repo": "app", "value": "all"}]))
            )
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

    fn sent_changes(pane: &mut SettingsPane) -> Option<Value> {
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

        assert_eq!(sent_changes(&mut pane), want);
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

    #[rstest]
    #[case::kept(&["a"], json!([{"pattern": "a", "reason": "mine"}]))]
    #[case::added(&["a", "b"], json!([{"pattern": "a", "reason": "mine"}, {"pattern": "b", "reason": "new"}]))]
    #[case::removed(&[], json!([]))]
    fn editing_patterns_keeps_the_reasons_already_given(
        #[case] patterns: &[&str],
        #[case] want: Value,
    ) {
        let held = json!([{"pattern": "a", "reason": "mine"}]);
        let patterns: Vec<String> = patterns.iter().map(|&one| one.to_owned()).collect();

        assert_eq!(with_patterns(&held, &patterns, "new"), want);
    }

    #[rstest]
    #[case::a_name("defaults.ide", r#""zed""#, "zed", false)]
    #[case::a_mapping_editor(
        "defaults.ide",
        r#"{"name":"zed","link":"x"}"#,
        r#"{"link":"x","name":"zed"}"#,
        true
    )]
    #[case::a_mapping_shell(
        "defaults.shell",
        r#"{"enter":"nix develop","key":"a"}"#,
        "nix develop",
        true
    )]
    fn a_mapping_is_held_by_its_name_or_command(
        #[case] key: &str,
        #[case] value: &str,
        #[case] text: &str,
        #[case] mapping: bool,
    ) {
        let mut pane = SettingsPane::default();
        pane.refresh(&Body(json!({"file": "/r/config.yml", "settings": [
            row(key, value, "app", None),
        ], "repos": []})));
        pane.show("editor");

        let held = pane
            .rows()
            .into_iter()
            .find(|row| row.setting.key == key)
            .unwrap();

        assert_eq!(held.mapping(), mapping);
        assert_eq!(held.picks("zed"), key == "defaults.ide");
        if key == "defaults.shell" || !mapping {
            assert_eq!(held.text(), text);
        }
    }

    #[test]
    fn emptying_a_text_field_resets_it() {
        let mut pane = SettingsPane::default();
        pane.refresh(&Body(json!({"file": "/r/config.yml", "settings": [
            row("defaults.shell", "\"zsh\"", "app", None),
        ], "repos": []})));

        pane.type_text("defaults.shell", "");

        assert_eq!(
            sent(&mut pane).as_deref(),
            Some(r#"[{"key":"defaults.shell"}]"#)
        );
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

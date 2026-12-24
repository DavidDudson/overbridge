//! Pure: a key returns the [`Effect`] the pane carries out.

use crate::render::CHROME;
use ob_worklist::{
    Ranked, SORT_COLUMNS, SortKey, SortState, filter_ranked, resort_tickets, row_repos, sort_rows,
};

/// One digit each.
const PICKABLE: usize = 9;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    None,
    Quit,
    /// `v`
    ShowFrozen,
    /// `r`: reload the bindings and read every board again.
    Refresh,
    Open(String),
    Start {
        repo: String,
        id: String,
        key: String,
    },
    /// `x`, toggles.
    Silence {
        url: String,
        key: String,
    },
    /// A key the pane does not bind: the root config's bindings may.
    Bind {
        key: String,
        chosen: Option<String>,
    },
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Tickets {
    pub selected: usize,
    pub offset: usize,
    pub message: String,
    /// While `typing`, keys edit it instead of moving.
    pub filter: String,
    pub typing: bool,
    pub sort: Option<SortState>,
    pub detail: Option<String>,
    pub picking: Option<String>,
}

/// Digits pick, at most nine.
#[must_use]
pub fn repo_prompt(key: &str, repos: &[&str]) -> String {
    let offered: Vec<String> = repos
        .iter()
        .take(PICKABLE)
        .enumerate()
        .map(|(at, repo)| format!("{} {repo}", at.saturating_add(1)))
        .collect();

    format!("start {key} in: {}   esc cancel", offered.join("  "))
}

#[must_use]
pub fn pick_repo<'a>(key: &str, repos: &[&'a str]) -> Option<&'a str> {
    let digit = key
        .chars()
        .next()
        .filter(|_| key.chars().count() == 1)
        .and_then(|found| found.to_digit(10))
        .and_then(|found| usize::try_from(found).ok())
        .filter(|found| *found > 0)?;

    repos
        .iter()
        .take(PICKABLE)
        .nth(digit.saturating_sub(1))
        .copied()
}

/// Empty when there is a link to open.
fn no_link(item: &Ranked) -> String {
    format!(
        "{} has no link: set project-management.url in overbridge.yml",
        item.key
    )
}

fn sort_key_of(key: &str) -> Option<SortKey> {
    match key {
        "s" => Some(SortKey::Preset),
        ">" | "]" => Some(SortKey::Next),
        "<" | "[" => Some(SortKey::Prev),
        "S" => Some(SortKey::Flip),
        _ => None,
    }
}

impl Tickets {
    /// Filtered, then sorted.
    #[must_use]
    pub fn visible(&self, everything: &[Ranked]) -> Vec<Ranked> {
        sort_rows(
            &filter_ranked(everything, &self.filter),
            &SORT_COLUMNS,
            self.sort,
        )
    }

    /// Keeps the cursor on a row and in view.
    pub fn settle(&mut self, len: usize, height: usize) {
        let body = height.saturating_sub(CHROME).max(1);

        self.selected = self.selected.min(len.saturating_sub(1));

        if self.selected < self.offset {
            self.offset = self.selected;
        }

        if self.selected >= self.offset.saturating_add(body) {
            self.offset = self.selected.saturating_add(1).saturating_sub(body);
        }
    }

    /// `everything` is the ranked list before filter and sort.
    pub fn press(&mut self, key: &str, everything: &[Ranked]) -> Effect {
        if self.typing {
            self.type_key(key);

            return Effect::None;
        }

        if let Some(open) = self.detail.clone() {
            let Some(item) = everything.iter().find(|item| item.key == open) else {
                self.detail = None;

                return Effect::None;
            };

            return self.detail_key(item, key);
        }

        if let Some(waiting) = self.picking.clone() {
            let Some(item) = everything.iter().find(|item| item.key == waiting) else {
                self.picking = None;

                return Effect::None;
            };

            return self.pick_key(item, key);
        }

        self.list_key(key, everything)
    }

    fn type_key(&mut self, key: &str) {
        if key == "enter" {
            self.typing = false;
        } else if key == "escape" || key == "ctrl-c" {
            self.typing = false;
            self.filter.clear();
        } else if matches!(key, "backspace" | "\u{7f}" | "\u{8}") {
            self.filter.pop();
        } else if key.chars().count() == 1 {
            self.filter.push_str(key);
        }

        self.selected = 0;
        self.offset = 0;
    }

    fn detail_key(&mut self, item: &Ranked, key: &str) -> Effect {
        match key {
            "escape" | "h" | "left" | "enter" => {
                self.detail = None;

                Effect::None
            }
            "q" | "ctrl-c" => Effect::Quit,
            "o" => self.open(item),
            "n" => {
                self.detail = None;

                self.begin_start(item)
            }
            _ => Effect::None,
        }
    }

    fn pick_key(&mut self, item: &Ranked, key: &str) -> Effect {
        let repos = row_repos(&item.row);

        if let Some(repo) = pick_repo(key, &repos) {
            self.picking = None;

            return Effect::Start {
                repo: repo.to_owned(),
                id: item.row.id.clone(),
                key: item.key.clone(),
            };
        }

        if key == "escape" || key == "q" || key == "ctrl-c" {
            self.picking = None;
            self.message.clear();
        }

        Effect::None
    }

    fn open(&mut self, item: &Ranked) -> Effect {
        if item.row.url.is_empty() {
            self.message = no_link(item);

            return Effect::None;
        }

        self.message.clear();

        Effect::Open(item.row.url.clone())
    }

    /// Asks which repo when there are several.
    fn begin_start(&mut self, item: &Ranked) -> Effect {
        let repos = row_repos(&item.row);

        if let [only] = repos.as_slice() {
            return Effect::Start {
                repo: (*only).to_owned(),
                id: item.row.id.clone(),
                key: item.key.clone(),
            };
        }

        self.message = repo_prompt(&item.key, &repos);
        self.picking = Some(item.key.clone());

        Effect::None
    }

    fn list_key(&mut self, key: &str, everything: &[Ranked]) -> Effect {
        let list = self.visible(everything);
        let bottom = list.len().saturating_sub(1);

        match key {
            "q" | "ctrl-c" => return Effect::Quit,
            "j" | "down" => self.selected = bottom.min(self.selected.saturating_add(1)),
            "k" | "up" => self.selected = self.selected.saturating_sub(1),
            "g" => self.selected = 0,
            "G" => self.selected = bottom,
            "v" => {
                self.message.clear();

                return Effect::ShowFrozen;
            }
            "r" => return Effect::Refresh,
            "/" => self.typing = true,
            _ => {
                if let Some(sort_key) = sort_key_of(key) {
                    let rows = filter_ranked(everything, &self.filter);
                    let moved = resort_tickets(&rows, self.sort, sort_key, self.selected);

                    self.sort = moved.sort;
                    self.selected = moved.selected;
                } else {
                    return self.row_key(key, list.get(self.selected));
                }
            }
        }

        Effect::None
    }

    /// A key the pane lacks may be a binding.
    fn row_key(&mut self, key: &str, chosen: Option<&Ranked>) -> Effect {
        match (key, chosen) {
            ("x", Some(item)) => Effect::Silence {
                url: item.row.url.clone(),
                key: item.key.clone(),
            },
            ("o", Some(item)) => self.open(item),
            ("escape", _) if !self.filter.is_empty() => {
                self.filter.clear();

                Effect::None
            }
            ("enter" | "l" | "right", Some(item)) => {
                self.detail = Some(item.key.clone());
                self.message.clear();

                Effect::None
            }
            ("n", Some(item)) => self.begin_start(item),
            ("x" | "o" | "enter" | "l" | "right" | "n", _) => Effect::None,
            _ => Effect::Bind {
                key: key.to_owned(),
                chosen: chosen.map(|item| item.key.clone()),
            },
        }
    }
}

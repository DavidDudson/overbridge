//! The Tickets pane on a terminal: the list, detail and repo prompt of `src/worklist-run.ts` over [`Tickets`]. Everything it
//! reads or runs goes through [`Host`], so the tests need no files, children or clock.

use std::collections::HashSet;

use ob_pane::{Flow, Input, Pane, Size};
use ob_proto::gui::WorkRow;
use ob_worklist::{Class, FROZEN_CHROME, FrozenRow, FrozenView, Ranked, rank, render_frozen};

use crate::{Effect, ListView, Tickets, render_detail, render_list};

/// How long a list stays fresh before the pane asks for a refresh.
pub const REFRESH_MS: i64 = 60_000;

/// The cached list as the pane reads it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Cache {
    /// When the list was written, in ms; 0 for none.
    pub at: i64,
    pub rows: Vec<WorkRow>,
    /// One line per repo or project that could not be read.
    pub notes: Vec<String>,
    /// The links of the silenced tickets.
    pub silenced: HashSet<String>,
}

/// Why a refresh or a start failed, as the pane shows it after `error: `.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure(pub String);

impl std::fmt::Display for Failure {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.write_str(&self.0)
    }
}

/// What the pane reads of the world.
pub trait Source {
    /// Read the cache again.
    fn read(&mut self) -> Cache;
    /// The priority class of a row from its repos' config, or none.
    fn class_of(&self, row: &WorkRow) -> Option<Class>;
    /// The clock, in ms.
    fn now_ms(&mut self) -> i64;
    /// The iceboxed workspaces, oldest first.
    ///
    /// # Errors
    ///
    /// Why the state could not be read, shown over the last good rows.
    fn frozen(&mut self) -> Result<Vec<FrozenRow>, Failure>;
}

/// The refresh of the cache, which runs beside the pane.
pub trait Refresher {
    /// Start a refresh in the background; `force` skips the server's window.
    fn begin_refresh(&mut self, force: bool);
    /// The finished refresh's outcome, once it has one.
    fn poll_refresh(&mut self) -> Option<Result<(), Failure>>;
}

/// What a key can ask the machine to do.
pub trait Actions {
    /// Open a link in the browser.
    fn open(&mut self, url: &str);
    /// Start the item in the repo's workspace.
    ///
    /// # Errors
    ///
    /// The failure to show on the pane's message line.
    fn start(&mut self, repo: &str, id: &str) -> Result<(), Failure>;
    /// Silence or unsilence a ticket: the message to show.
    fn silence(&mut self, url: &str, key: &str) -> String;
    /// Thaw a workspace.
    ///
    /// # Errors
    ///
    /// The failure to show on the frozen view's message line.
    fn thaw(&mut self, ws: &str) -> Result<(), Failure>;
}

/// Everything the pane needs from the world.
pub trait Host: Source + Refresher + Actions {}

impl<All: Source + Refresher + Actions> Host for All {}

/// How often the frozen view reads the state again, so ages move and a missed change is caught.
const FROZEN_REFRESH_MS: i64 = 30_000;

/// What waits for [`Pane::work`], which runs after the screen says why it waits.
#[derive(Debug)]
enum Pending {
    Start {
        repo: String,
        id: String,
        key: String,
    },
    Thaw(String),
}

/// The frozen view: the workspaces iceboxed, the cursor on one, the last thaw's outcome.
#[derive(Debug, Default)]
struct Frozen {
    rows: Vec<FrozenRow>,
    selected: usize,
    offset: usize,
    notice: String,
    fault: String,
    read_ms: i64,
}

/// The Tickets pane.
#[derive(Debug)]
pub struct Worklist<H: Host> {
    host: H,
    cache: Cache,
    state: Tickets,
    ranked: Vec<Ranked>,
    busy: bool,
    started_ms: i64,
    pending: Option<Pending>,
    frozen: Option<Frozen>,
}

impl<H: Host> Worklist<H> {
    #[must_use]
    pub fn new(mut host: H) -> Self {
        let cache = host.read();
        let mut pane = Self {
            host,
            cache,
            state: Tickets::default(),
            ranked: Vec::new(),
            busy: false,
            started_ms: 0,
            pending: None,
            frozen: None,
        };

        pane.reload();

        pane
    }

    /// The host, for a caller that wants to read what it did.
    #[must_use]
    pub const fn host(&self) -> &H {
        &self.host
    }

    /// The host, mutably.
    pub const fn host_mut(&mut self) -> &mut H {
        &mut self.host
    }

    fn reload(&mut self) {
        self.ranked = rank(&self.cache.rows, &|row| self.host.class_of(row));
    }

    fn refresh(&mut self, force: bool) {
        if self.busy {
            return;
        }

        self.busy = true;
        self.started_ms = self.host.now_ms();
        "refreshing…".clone_into(&mut self.state.message);
        self.host.begin_refresh(force);
    }

    fn finish_refresh(&mut self) {
        if !self.busy {
            return;
        }

        let Some(done) = self.host.poll_refresh() else {
            return;
        };

        self.cache = self.host.read();
        self.reload();
        self.busy = false;
        self.state.message = match done {
            Ok(()) => String::new(),
            Err(error) => format!("error: {error}"),
        };
    }

    fn act(&mut self, effect: Effect) -> Flow {
        match effect {
            Effect::Quit => Flow::Quit,
            Effect::Refresh => {
                self.refresh(true);

                Flow::Stay
            }
            Effect::Open(url) => {
                self.host.open(&url);

                Flow::Stay
            }
            Effect::Start { repo, id, key } => {
                self.state.message = format!("starting {key} in {repo}…");
                self.pending = Some(Pending::Start { repo, id, key });

                Flow::Work
            }
            Effect::Silence { url, key } => {
                self.state.message = self.host.silence(&url, &key);
                self.cache = self.host.read();

                Flow::Stay
            }
            Effect::ShowFrozen => {
                self.state.message.clear();
                self.frozen = Some(Frozen::default());
                self.reload_frozen();

                Flow::Stay
            }
            Effect::None | Effect::Bind { .. } => Flow::Stay,
        }
    }

    /// Read the state again, keeping the last good rows when it fails and the cursor on the same workspace.
    fn reload_frozen(&mut self) {
        let read = self.host.frozen();
        let now = self.host.now_ms();
        let Some(view) = self.frozen.as_mut() else {
            return;
        };

        view.read_ms = now;

        match read {
            Err(fault) => view.fault = fault.0,
            Ok(rows) => {
                view.fault.clear();

                let was = view.rows.get(view.selected).map(|row| row.ws.clone());

                view.rows = rows;

                if let Some(at) = view
                    .rows
                    .iter()
                    .position(|row| Some(&row.ws) == was.as_ref())
                {
                    view.selected = at;
                }
            }
        }
    }

    fn frozen_key(&mut self, key: &str) -> Flow {
        let Some(view) = self.frozen.as_mut() else {
            return Flow::Stay;
        };

        if !matches!(self.pending, Some(Pending::Thaw(_))) {
            view.notice.clear();
        }

        let last = view.rows.len().saturating_sub(1);

        match key {
            "q" | "ctrl-c" => return Flow::Quit,
            "v" => self.frozen = None,
            "j" | "down" => view.selected = last.min(view.selected.saturating_add(1)),
            "k" | "up" => view.selected = view.selected.saturating_sub(1),
            "g" => view.selected = 0,
            "G" => view.selected = last,
            "r" => self.reload_frozen(),
            "z" => {
                if let Some(chosen) = view.rows.get(view.selected) {
                    view.notice = format!("thawing {}…", chosen.ws);
                    self.pending = Some(Pending::Thaw(chosen.ws.clone()));

                    return Flow::Work;
                }
            }
            _ => {}
        }

        Flow::Stay
    }

    fn render_frozen(&self, view: &Frozen, size: Size) -> Vec<String> {
        let body = size.height.saturating_sub(FROZEN_CHROME).max(1);
        let selected = view.selected.min(view.rows.len().saturating_sub(1));
        let offset = if selected < view.offset {
            selected
        } else if selected >= view.offset.saturating_add(body) {
            selected.saturating_add(1).saturating_sub(body)
        } else {
            view.offset
        };
        let fault = format!("error: {}", view.fault);
        let message = if view.fault.is_empty() {
            &view.notice
        } else {
            &fault
        };

        render_frozen(
            &view.rows,
            FrozenView {
                selected,
                offset,
                height: size.height,
                width: size.width,
                message,
                now_ms: self.cache.at.max(view.read_ms),
            },
        )
    }
}

impl<H: Host> Pane for Worklist<H> {
    fn render(&self, size: Size) -> Vec<String> {
        if let Some(view) = &self.frozen {
            return self.render_frozen(view, size);
        }

        let mut state = self.state.clone();
        let list = state.visible(&self.ranked);

        state.settle(list.len(), size.height);

        if let Some(item) = state
            .detail
            .as_ref()
            .and_then(|key| self.ranked.iter().find(|item| &item.key == key))
        {
            return render_detail(item, &self.ranked, size.height, size.width, &state.message);
        }

        let typed = format!("/{}▏", state.filter);
        let message = if state.typing { &typed } else { &state.message };

        render_list(
            &list,
            &ListView {
                selected: state.selected,
                offset: state.offset,
                height: size.height,
                width: size.width,
                message,
                notes: &self.cache.notes,
                filter: &state.filter,
                now_ms: self.cache.at,
                silenced: &self.cache.silenced,
                bound: "",
                sort: state.sort,
            },
        )
    }

    fn on_input(&mut self, input: &Input, size: Size) -> Flow {
        let Input::Key(key) = input else {
            return Flow::Stay;
        };
        if self.frozen.is_some() {
            return self.frozen_key(key);
        }

        let effect = self.state.press(key, &self.ranked);
        let flow = self.act(effect);
        let len = self.state.visible(&self.ranked).len();

        self.state.settle(len, size.height);

        flow
    }

    fn work(&mut self) {
        match self.pending.take() {
            Some(Pending::Start { repo, id, key }) => {
                self.state.message = match self.host.start(&repo, &id) {
                    Ok(()) => format!("started {key} in {repo}"),
                    Err(error) => format!("error: {error}"),
                };
            }
            Some(Pending::Thaw(ws)) => {
                let outcome = self.host.thaw(&ws);

                self.reload_frozen();

                if let Some(view) = self.frozen.as_mut() {
                    view.notice = match outcome {
                        Ok(()) => String::new(),
                        Err(error) => format!("error: {error}"),
                    };
                }
            }
            None => {}
        }
    }

    fn tick(&mut self) {
        self.finish_refresh();

        let now = self.host.now_ms();
        let fresh = self.cache.at.max(self.started_ms);

        if !self.busy && now.saturating_sub(fresh) >= REFRESH_MS {
            self.refresh(false);
        }

        if self
            .frozen
            .as_ref()
            .is_some_and(|view| now.saturating_sub(view.read_ms) >= FROZEN_REFRESH_MS)
        {
            self.reload_frozen();
        }

        let latest = self.host.read();

        if latest.at > self.cache.at || latest.silenced != self.cache.silenced {
            self.cache = latest;
            self.reload();
        }
    }
}

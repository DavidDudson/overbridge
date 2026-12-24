//! The Pull Requests pane on a terminal (`src/prlist-run.ts`): my PRs above the reviews asked of me, their cursor, the merge
//! confirmation, the review checklist and the bound keys. Everything it reads or runs goes through [`Host`].

use std::collections::{BTreeSet, HashMap, HashSet};

use ob_bindings::{BindingPane, Controller, KeyBinding, Step, binding_legend};
use ob_pane::{Flow, Input, Pane, Size};
use ob_termtext::fit_tail;

use crate::anim::spinner;
use crate::checklist::{Checklist, Effect, open_checklist, render_checklist, step_checklist};
use crate::host::{Cache, Decorated, Host, Job};
use crate::keys::{
    Pair, Pending, Table, WatchStep, key_step, move_across, split_height, watch_key_step,
};
use crate::parts::{Act, After, List, Send, act_of, chrome, name, other};
use crate::prs_view;
use crate::reviews;
use crate::row::PrRow;
use crate::sort::{SortMode, sort_pr_rows};
use crate::stacks::{fold_stacks, own_row, own_rows, stack_key_of, toggle_stack};
use crate::ui::{ViewState, Watch, WsCell};

/// How long a list stays fresh before the pane asks for a refresh.
pub const REFRESH_MS: i64 = 60_000;

/// The Pull Requests pane.
#[derive(Debug)]
pub struct PrPane<H: Host> {
    host: H,
    prs: List,
    reviews: List,
    focus: Table,
    sort: SortMode,
    /// Stacks shown layer by layer, by their bottom PR's URL; every other stack is one summary row.
    expanded: BTreeSet<String>,
    /// The post checklist that has the keys while it is open.
    overlay: Option<Checklist>,
    /// A pending dismissal, awaiting its confirmation.
    confirm_dismiss: Option<String>,
    sending: Option<Send>,
    /// An action waiting for y/enter: a merge cannot be undone, so it asks first.
    confirming: Option<Pending>,
    silenced: HashSet<String>,
    watch: Option<Watch>,
    workspaces: HashMap<String, WsCell>,
    child: Option<After>,
    bound: Table,
    keys: Controller,
    bindings: Vec<KeyBinding>,
    decorated: Option<Decorated>,
}

impl<H: Host> PrPane<H> {
    /// The pane with the cursor in `first`; a list with nothing cached starts a refresh.
    #[must_use]
    pub fn new(mut host: H, first: Table) -> Self {
        let prs = List::new(host.read(Table::Prs));
        let reviews = List::new(host.read(Table::Reviews));
        let mut pane = Self {
            host,
            prs,
            reviews,
            focus: first,
            sort: SortMode::default(),
            expanded: BTreeSet::new(),
            overlay: None,
            confirm_dismiss: None,
            sending: None,
            confirming: None,
            silenced: HashSet::new(),
            watch: None,
            workspaces: HashMap::new(),
            child: None,
            bound: first,
            keys: Controller::new(BindingPane::Prs, "PR"),
            bindings: Vec::new(),
            decorated: None,
        };

        pane.bindings = pane.host.bindings(false).0;
        pane.read_facts();
        pane.decorate();

        for table in [Table::Prs, Table::Reviews] {
            if pane.list(table).cache.at == 0 {
                pane.refresh(table, false);
            }
        }

        pane
    }

    /// The host, for a caller that wants to read what it did.
    #[must_use]
    pub const fn host(&self) -> &H {
        &self.host
    }

    const fn list(&self, table: Table) -> &List {
        match table {
            Table::Prs => &self.prs,
            Table::Reviews => &self.reviews,
        }
    }

    const fn list_mut(&mut self, table: Table) -> &mut List {
        match table {
            Table::Prs => &mut self.prs,
            Table::Reviews => &mut self.reviews,
        }
    }

    /// The rows of `table` as drawn and as the cursor walks them. Only the reviews table sorts.
    fn rows_of(&self, table: Table) -> Vec<PrRow> {
        match table {
            Table::Prs => prs_view::order(&fold_stacks(&self.prs.cache.rows, &self.expanded)),
            Table::Reviews => {
                let sorted = sort_pr_rows(&self.reviews.cache.rows, self.sort);

                reviews::order(&fold_stacks(&sorted, &self.expanded))
            }
        }
    }

    fn lengths(&self) -> Pair {
        Pair {
            prs: self.rows_of(Table::Prs).len(),
            reviews: self.rows_of(Table::Reviews).len(),
        }
    }

    fn read_facts(&mut self) {
        let rows: Vec<PrRow> = self
            .prs
            .cache
            .rows
            .iter()
            .chain(&self.reviews.cache.rows)
            .cloned()
            .collect();
        let facts = self.host.facts(&rows);

        self.silenced = facts.silenced;
        self.watch = facts.watch;
        self.workspaces = facts.workspaces;
    }

    fn decorate(&mut self) {
        self.decorated = self
            .host
            .decorate(&self.prs.cache.rows, &self.reviews.cache.rows);
    }

    /// Replace a list's rows; the cursor stays on the same PR when the new order moves it.
    fn install(&mut self, table: Table, next: Cache) {
        let url = self
            .rows_of(table)
            .get(self.list(table).selected)
            .map(|row| row.url.clone());

        self.list_mut(table).cache = next;

        if let Some(moved) =
            url.and_then(|url| self.rows_of(table).iter().position(|row| row.url == url))
        {
            self.list_mut(table).selected = moved;
        }

        if table == Table::Prs {
            self.read_facts();
        }
    }

    fn refresh(&mut self, table: Table, force: bool) {
        // a refresh redraws the footer, which would wipe the merge prompt the next key answers
        if table == Table::Prs && self.confirming.is_some() {
            return;
        }

        // nor move the rows under a binding's prompt; it runs once the prompt has closed
        if table == self.focus && self.keys.prompting() {
            return;
        }

        let now = self.host.now_ms();
        let list = self.list_mut(table);

        if list.busy {
            list.force_next = list.force_next || force;

            return;
        }

        list.busy = true;
        list.started_ms = now;
        "refreshing…".clone_into(&mut list.message);
        self.host.begin_refresh(table, force);
    }

    /// A refresh ended: show its rows and what it said, and run the full read a key asked for meanwhile.
    fn finish_refresh(&mut self, table: Table) {
        if !self.list(table).busy || self.child.is_some_and(|_| table == Table::Prs) {
            return;
        }

        let Some(done) = self.host.poll_refresh(table) else {
            return;
        };
        let cache = self.host.read(table);

        self.install(table, cache);

        let list = self.list_mut(table);
        let from_cache = list
            .cache
            .error
            .as_ref()
            .map(|error| format!("error: {error}"));

        list.message = if list.note.is_empty() {
            match done {
                Ok(said) => from_cache.unwrap_or(said),
                Err(error) => format!("error: {error}"),
            }
        } else {
            list.note.clone()
        };
        list.busy = false;

        if std::mem::take(&mut list.force_next) {
            self.refresh(table, true);
        }
    }

    fn run_child(&mut self, progress: &str, row: &PrRow, job: &Job, after: After) {
        if self.prs.busy {
            return;
        }

        self.prs.busy = true;
        self.prs.message = format!("{progress} {}#{}…", row.repo, row.number);
        self.child = Some(after);
        self.host.begin(job);
    }

    fn finish_child(&mut self) {
        let Some(after) = self.child else {
            return;
        };
        let Some(said) = self.host.poll() else {
            return;
        };

        self.child = None;
        self.prs.busy = false;
        self.prs.note = if said.ok {
            said.message
        } else {
            format!("error: {}", said.message)
        };
        self.prs.message.clone_from(&self.prs.note);

        match after {
            After::Refresh => self.refresh(Table::Prs, true),
            After::ReadFacts => self.read_facts(),
        }
    }

    /// Show what a binding key or prompt did in `table`'s footer; an open prompt draws itself.
    fn show_step(&mut self, table: Table, step: Step) {
        match step {
            Step::Pass | Step::Prompt => {}
            Step::Note { message, error } => {
                let list = self.list_mut(table);

                list.note = if error && !message.is_empty() {
                    format!("error: {message}")
                } else {
                    message
                };
                list.message.clone_from(&list.note);
            }
            Step::Start {
                binding,
                row,
                input,
            } => {
                self.bound = table;
                self.list_mut(table).message = format!("{}…", binding.label);

                let found = self.row_by_id(&row);

                match found {
                    Some((found_table, found_row)) => {
                        let target = self.host.target(found_table, &found_row);

                        self.host.begin_binding(&binding, &target, input.as_deref());
                    }
                    None => self.keys.finish(),
                }
            }
        }
    }

    /// A row as a binding names it: its table and link.
    fn row_id(table: Table, row: &PrRow) -> String {
        format!("{} {}", name(table), row.url)
    }

    fn row_by_id(&self, id: &str) -> Option<(Table, PrRow)> {
        let table = if id.starts_with("reviews ") {
            Table::Reviews
        } else {
            Table::Prs
        };
        let url = id.get(name(table).len().saturating_add(1)..)?;

        self.rows_of(table)
            .iter()
            .map(own_row)
            .find(|row| row.url == url)
            .map(|row| (table, row.clone()))
    }

    fn finish_binding(&mut self) {
        let Some(outcome) = self.host.poll_binding() else {
            return;
        };

        self.keys.finish();

        let table = self.bound;
        let list = self.list_mut(table);

        list.note = if outcome.ok {
            outcome.message
        } else {
            format!("error: {}", outcome.message)
        };
        list.message.clone_from(&list.note);

        let cache = self.host.read(table);

        self.install(table, cache);
        self.read_facts();
    }

    /// Run what the checklist asked for.
    fn run_effect(&mut self, effect: Option<Effect>) {
        let Some(effect) = effect else {
            return;
        };
        let Some(overlay) = self.overlay.clone() else {
            return;
        };

        match effect {
            Effect::Close => self.overlay = None,
            Effect::Save(held) => {
                let now = self.host.read_held(&overlay.ws);

                if now.is_none_or(|now| now.head != held.head || now.at != overlay.held.at) {
                    self.overlay = None;
                    "the feedback was refreshed while this was open. Open it again"
                        .clone_into(&mut self.reviews.message);
                } else if !self.host.write_held(&overlay.ws, &held) {
                    "could not save the feedback".clone_into(&mut self.reviews.message);
                }
            }
            Effect::Send {
                event,
                with_comments,
            } => {
                self.overlay = None;
                "posting…".clone_into(&mut self.reviews.message);
                self.sending = Some(Send {
                    ws: overlay.ws,
                    event,
                    with_comments,
                    confirmed: overlay.held,
                });
            }
        }
    }

    /// A key on a review request: the diff, the post checklist, an approval or a dismissal. Nothing is sent from here.
    fn on_review_key(&mut self, row: &PrRow, act: Act) {
        let ws = match self.host.review_ws(row) {
            Err(fault) => {
                self.reviews.message = format!("error: {fault}");

                return;
            }
            Ok(None) => {
                "no review environment for this PR (is review-env on, and is the repo registered?)"
                    .clone_into(&mut self.reviews.message);

                return;
            }
            Ok(Some(ws)) => ws,
        };

        match act {
            Act::View => self.reviews.message = self.host.diff(&ws),
            Act::Dismiss => {
                self.reviews.message =
                    format!("dismiss {ws} and stop reviewing this PR? y / any key cancels");
                self.confirm_dismiss = Some(ws);
            }
            Act::Post | Act::Approve => match self.host.read_held(&ws) {
                None => {
                    "feedback is not prepared yet. The agent is still reviewing"
                        .clone_into(&mut self.reviews.message);
                }
                Some(held) => self.overlay = Some(open_checklist(&ws, held, act == Act::Approve)),
            },
            Act::Move(_)
            | Act::NextTable
            | Act::Expand
            | Act::Enter
            | Act::Open
            | Act::Silence
            | Act::Refresh
            | Act::Quit
            | Act::Sort => {}
        }
    }

    /// Expand or fold the stack of the selected row; folding from a layer puts the cursor on the summary.
    fn toggle_selected_stack(&mut self, row: &PrRow) {
        let Some(key) = stack_key_of(Some(row)).map(str::to_owned) else {
            "not part of a stack".clone_into(&mut self.list_mut(self.focus).message);

            return;
        };

        self.expanded = toggle_stack(&self.expanded, &key);

        let at = self
            .rows_of(self.focus)
            .iter()
            .position(|found| found.stack.as_ref().is_some_and(|mark| mark.key == key))
            .unwrap_or(0);

        self.list_mut(self.focus).selected = at;
    }

    fn navigate(&mut self, act: Act, shown: Option<&PrRow>) {
        match act {
            Act::NextTable => self.focus = other(self.focus),
            Act::Expand => {
                if let Some(row) = shown {
                    self.toggle_selected_stack(row);
                }
            }
            Act::Move(nav) => {
                let next = move_across(
                    nav,
                    self.focus,
                    self.list(self.focus).selected,
                    self.lengths(),
                );

                self.focus = next.focus;
                self.list_mut(next.focus).selected = next.selected;
            }
            Act::Enter
            | Act::Open
            | Act::Silence
            | Act::Refresh
            | Act::Quit
            | Act::View
            | Act::Post
            | Act::Approve
            | Act::Dismiss
            | Act::Sort => {}
        }
    }

    /// A key that changes the focused list: sort, silence or reload.
    fn list_action(&mut self, act: Act, shown: Option<&PrRow>) {
        match act {
            Act::Sort => {
                // the cursor stays on the same PR when the order changes under it
                let url = self
                    .rows_of(Table::Reviews)
                    .get(self.reviews.selected)
                    .map(|row| row.url.clone());

                self.sort = self.sort.next();
                self.reviews.selected = url
                    .and_then(|url| {
                        self.rows_of(Table::Reviews)
                            .iter()
                            .position(|row| row.url == url)
                    })
                    .unwrap_or(0);
            }
            Act::Silence => {
                if let Some(row) = shown {
                    let layers: Vec<PrRow> = own_rows(row).into_iter().cloned().collect();

                    self.list_mut(self.focus).message = self.host.silence(&layers);
                    self.read_facts();
                }
            }
            Act::Refresh => {
                self.bindings = self.host.bindings(true).0;
                self.refresh(self.focus, true);
            }
            Act::Move(_)
            | Act::NextTable
            | Act::Expand
            | Act::Enter
            | Act::Open
            | Act::Quit
            | Act::View
            | Act::Post
            | Act::Approve
            | Act::Dismiss => {}
        }
    }

    /// What a key does once the checklist, the dismissal and the prompt have passed it by.
    fn pane_action(&mut self, key: &str, shown: Option<&PrRow>, chosen: Option<&PrRow>) -> Flow {
        let Some(act) = act_of(self.focus, key) else {
            // a key the pane does not bind may be a binding: one runs at a time, beside a refresh, and a prompt keeps its PR
            let id = chosen.map(|row| Self::row_id(self.focus, row));
            let host = &mut self.host;
            let step = self.keys.press(key, id.as_deref(), || host.bindings(true));

            self.show_step(self.focus, step);

            return Flow::Stay;
        };

        match act {
            Act::Quit => return Flow::Quit,
            Act::Move(_) | Act::NextTable | Act::Expand => self.navigate(act, shown),
            Act::View | Act::Post | Act::Approve | Act::Dismiss => {
                if let (Table::Reviews, Some(row)) = (self.focus, chosen) {
                    self.on_review_key(row, act);
                }
            }
            Act::Open | Act::Enter => {
                if let Some(row) = chosen {
                    self.host.open(&row.url);
                }
            }
            Act::Sort | Act::Silence | Act::Refresh => self.list_action(act, shown),
        }

        if self.sending.is_some() {
            return Flow::Work;
        }

        Flow::Stay
    }

    /// The merge confirmation or panel action of the key, when it is one: whether it armed a confirmation.
    fn confirm_key(&mut self, key: &str, chosen: Option<&PrRow>) -> Option<bool> {
        if self.focus != Table::Prs && self.confirming.is_none() {
            return None;
        }

        let rows = self.rows_of(Table::Prs);
        let current = |url: &str| rows.iter().map(own_row).find(|row| row.url == url).cloned();
        let step = key_step(
            self.confirming.as_ref(),
            key,
            if self.focus == Table::Prs {
                chosen
            } else {
                None
            },
            self.prs.busy,
            &current,
        );

        if !step.handled {
            return None;
        }

        let waiting = step.pending.is_some();

        self.confirming = step.pending;

        if let Some(message) = step.message {
            self.prs.message = message;
        }

        if let Some(run) = step.run {
            let word = run.action.key().1;

            self.run_child(
                word,
                &run.row,
                &Job::Act(run.action, Box::new(run.row.clone())),
                After::Refresh,
            );
        }

        Some(waiting)
    }

    /// A watch key on the chosen PR; whether it was one.
    fn watch_key(&mut self, key: &str, chosen: Option<&PrRow>) -> bool {
        if self.watch.is_none() || self.focus != Table::Prs {
            return false;
        }

        let mark = chosen.and_then(|row| self.watch.as_ref()?.marks.get(&row.url).copied());
        let (Some(step), Some(row)) = (watch_key_step(key, chosen, mark), chosen) else {
            return false;
        };

        match step {
            WatchStep::Message(message) => self.prs.message = message,
            WatchStep::Run { args, progress } => {
                self.run_child(&progress, row, &Job::Watch(args), After::ReadFacts);
            }
        }

        true
    }

    fn handle_key(&mut self, input: &Input, key: &str) -> Flow {
        let focus = self.focus;

        self.list_mut(focus).note.clear();

        let shown = self.rows_of(focus).get(self.list(focus).selected).cloned();
        // a folded stack's keys act on its bottom PR, never on the summary drawn for it
        let chosen = shown.as_ref().map(|row| own_row(row).clone());

        if let Some(overlay) = self.overlay.take() {
            let next = step_checklist(overlay, key);

            self.overlay = Some(next.state);
            self.run_effect(next.effect);

            return if self.sending.is_some() {
                Flow::Work
            } else {
                Flow::Stay
            };
        }

        if let Some(ws) = self.confirm_dismiss.take() {
            self.reviews.message = if key == "y" {
                self.host.dismiss(&ws)
            } else {
                String::new()
            };
            self.host.forget();

            return Flow::Stay;
        }

        if self.keys.prompting() {
            let rows = self.rows_of(focus);
            let step = self
                .keys
                .feed(std::slice::from_ref(input), &self.bindings, |id| {
                    rows.iter().any(|row| Self::row_id(focus, row) == id)
                });

            self.show_step(focus, step);

            return Flow::Stay;
        }

        // keys pasted after the one that armed a confirmation must not answer it
        match self.confirm_key(key, chosen.as_ref()) {
            Some(true) => return Flow::DropRest,
            Some(false) => return Flow::Stay,
            None => {}
        }

        if self.confirming.is_none() && self.watch_key(key, chosen.as_ref()) {
            return Flow::Stay;
        }

        self.pane_action(key, shown.as_ref(), chosen.as_ref())
    }

    /// The offset that keeps the focused table's cursor on screen; an unfocused table keeps its place.
    fn offset_of(&self, table: Table, rows: &[PrRow], selected: usize, body: usize) -> usize {
        let list = self.list(table);
        let lines = match table {
            Table::Prs => prs_view::line_count(rows),
            Table::Reviews => reviews::line_count(rows),
        };

        if table != self.focus {
            return list.offset.get().min(lines.saturating_sub(body));
        }

        match table {
            Table::Prs => prs_view::scroll(rows, selected, list.offset.get(), body),
            Table::Reviews => reviews::scroll(rows, selected, list.offset.get(), body),
        }
    }

    /// The footer of a table: an open prompt, else what it last said (a failed decorator's line when it said nothing), with a
    /// spinner while it works.
    fn footer(&self, table: Table, frame: Frame) -> String {
        let list = self.list(table);

        if let Some(text) = self.keys.prompt_text().filter(|_| table == self.focus) {
            return fit_tail(&text, frame.width.saturating_sub(4));
        }

        let said = if list.message.is_empty() {
            self.decorated
                .as_ref()
                .and_then(|done| done.error.as_ref())
                .map_or_else(String::new, |error| format!("error: {error}"))
        } else {
            list.message.clone()
        };

        if list.busy {
            format!("{} {said}", spinner(frame.now))
        } else {
            said
        }
    }

    /// The table's rows settled for the size: its cursor, scroll and footer.
    fn table_view(&self, table: Table, rows: &[PrRow], frame: Frame) -> Vec<String> {
        let focused = table == self.focus;
        let selected = self.list(table).selected.min(rows.len().saturating_sub(1));
        let body = frame.height.saturating_sub(chrome(table)).max(1);
        let offset = self.offset_of(table, rows, selected, body);

        self.list(table).offset.set(offset);

        let message = self.footer(table, frame);
        let bound = binding_legend(&self.bindings);
        let none = HashMap::new();
        let view = ViewState {
            selected: if focused { selected } else { usize::MAX },
            offset,
            height: frame.height,
            width: frame.width,
            message: &message,
            now_ms: frame.now,
            silenced: &self.silenced,
            watch: if table == Table::Prs {
                self.watch.as_ref()
            } else {
                None
            },
            workspaces: if table == Table::Prs {
                &self.workspaces
            } else {
                &none
            },
            bound: &bound,
            decor: self.decorated.as_ref().map(|done| &done.decor),
        };

        match table {
            Table::Prs => prs_view::render(rows, &view),
            Table::Reviews => reviews::render(
                rows,
                &reviews::State {
                    view,
                    sort: self.sort,
                },
            ),
        }
    }
}

/// The room and time a table is drawn with.
#[derive(Debug, Clone, Copy)]
struct Frame {
    height: usize,
    width: usize,
    now: i64,
}

impl<H: Host> Pane for PrPane<H> {
    fn render(&self, size: Size) -> Vec<String> {
        if let Some(overlay) = &self.overlay {
            return render_checklist(overlay, size.width, size.height);
        }

        let rows = [self.rows_of(Table::Prs), self.rows_of(Table::Reviews)];
        let need = |table: Table, found: &[PrRow]| {
            let lines = match table {
                Table::Prs => prs_view::line_count(found),
                Table::Reviews => reviews::line_count(found),
            };

            chrome(table).saturating_add(lines.max(1))
        };
        let (top, bottom) = split_height(
            size.height,
            Pair {
                prs: need(Table::Prs, &rows[0]),
                reviews: need(Table::Reviews, &rows[1]),
            },
            Pair {
                prs: chrome(Table::Prs).saturating_add(1),
                reviews: chrome(Table::Reviews).saturating_add(1),
            },
            self.focus,
        );
        let now = self.host.now_ms();
        let mut out = Vec::new();

        for (table, height, found) in [
            (Table::Prs, top, &rows[0]),
            (Table::Reviews, bottom, &rows[1]),
        ] {
            if height > 0 {
                out.extend(self.table_view(
                    table,
                    found,
                    Frame {
                        height,
                        width: size.width,
                        now,
                    },
                ));
            }
        }

        out
    }

    fn on_input(&mut self, input: &Input, _size: Size) -> Flow {
        let Input::Key(key) = input else {
            return Flow::Stay;
        };

        self.handle_key(input, key)
    }

    fn work(&mut self) {
        let Some(send) = self.sending.take() else {
            return;
        };

        self.reviews.message =
            self.host
                .post(&send.ws, send.event, send.with_comments, &send.confirmed);
        self.host.forget();
    }

    fn tick(&mut self) {
        for table in [Table::Prs, Table::Reviews] {
            self.finish_refresh(table);
        }

        self.finish_child();
        self.finish_binding();

        let now = self.host.now_ms();

        for table in [Table::Prs, Table::Reviews] {
            let list = self.list(table);
            let fresh = list.cache.at.max(list.started_ms);

            if now.saturating_sub(fresh) >= REFRESH_MS {
                self.refresh(table, false);
            }

            let latest = self.host.read(table);

            if latest.at > self.list(table).cache.at {
                self.install(table, latest);
            }
        }

        self.read_facts();
        self.decorate();
    }
}

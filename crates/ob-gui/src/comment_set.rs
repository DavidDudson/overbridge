//! Comments waiting for the agent, whatever they are on: the draft, what is held for each id and what one send carries.

use std::collections::BTreeMap;

use ob_gui_api::{Key, Modifiers};
use ob_gui_diff::{Typed, type_into};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum State {
    Unsent,
    Sent,
    /// Sent, and what it is on has changed since.
    Done,
}

impl State {
    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Unsent => "Not sent",
            Self::Sent => "With the agent",
            Self::Done => "Done",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Comment<A> {
    pub(crate) anchor: A,
    pub(crate) body: String,
    pub(crate) state: State,
}

impl<A> Comment<A> {
    pub(crate) fn sent(&self) -> bool {
        self.state != State::Unsent
    }
}

#[derive(Debug)]
pub(crate) struct Draft<K, A> {
    id: K,
    pub(crate) anchor: A,
    pub(crate) body: String,
    /// The held comment rewritten; None for a new one.
    held: Option<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Pressed {
    Ignored,
    Changed,
    /// The comments of the id shown are to be sent.
    Send,
}

#[derive(Debug)]
pub(crate) struct CommentSet<K, A> {
    picking: bool,
    draft: Option<Draft<K, A>>,
    held: BTreeMap<K, Vec<Comment<A>>>,
    /// What the one send in flight carries.
    sending: Option<(K, Vec<Comment<A>>)>,
}

impl<K, A> Default for CommentSet<K, A> {
    fn default() -> Self {
        Self {
            picking: false,
            draft: None,
            held: BTreeMap::new(),
            sending: None,
        }
    }
}

impl<K: Ord + Clone, A: Clone + PartialEq> CommentSet<K, A> {
    pub(crate) const fn picking(&self) -> bool {
        self.picking
    }

    pub(crate) fn toggle_picking(&mut self) {
        self.picking = !self.picking;
        if !self.picking {
            self.keep();
        }
    }

    pub(crate) fn stop_picking(&mut self) {
        if self.picking {
            self.toggle_picking();
        }
    }

    pub(crate) fn of(&self, id: &K) -> &[Comment<A>] {
        self.held.get(id).map_or(&[], Vec::as_slice)
    }

    pub(crate) fn draft(&self, id: &K) -> Option<&Draft<K, A>> {
        self.draft.as_ref().filter(|draft| draft.id == *id)
    }

    pub(crate) fn unsent(&self, id: &K) -> usize {
        self.of(id).iter().filter(|held| !held.sent()).count()
    }

    pub(crate) const fn sending(&self) -> bool {
        self.sending.is_some()
    }

    /// Writes on `anchor`, rewriting the comment at `found` when there is one.
    pub(crate) fn write(&mut self, id: &K, anchor: A, found: impl Fn(&A) -> bool) {
        self.keep();
        let found = self
            .of(id)
            .iter()
            .enumerate()
            .find(|(_, held)| found(&held.anchor));
        let held = found.map(|(index, _)| index);
        let body = found.map_or_else(String::new, |(_, held)| held.body.clone());
        self.draft = Some(Draft {
            id: id.clone(),
            anchor,
            body,
            held,
        });
    }

    /// Rewrites the comment at `index`, whether or not what it is on is still there.
    pub(crate) fn reopen(&mut self, id: &K, index: usize) {
        let Some(wanted) = self.of(id).get(index).cloned() else {
            return;
        };
        if self
            .draft(id)
            .is_some_and(|draft| draft.held == Some(index))
        {
            return;
        }
        self.keep();
        let held = self.of(id).iter().position(|item| *item == wanted);
        if held.is_some() {
            self.draft = Some(Draft {
                id: id.clone(),
                anchor: wanted.anchor,
                body: wanted.body,
                held,
            });
        }
    }

    /// Keeps the draft; an emptied one removes the comment.
    pub(crate) fn keep(&mut self) {
        let Some(draft) = self.draft.take() else {
            return;
        };
        let body = draft.body.trim().to_owned();
        let held = self.held.entry(draft.id).or_default();
        match draft.held.filter(|index| *index < held.len()) {
            Some(index) if body.is_empty() => {
                held.remove(index);
            }
            Some(index) => {
                if let Some(item) = held.get_mut(index)
                    && item.body != body
                {
                    item.body = body;
                    item.anchor = draft.anchor;
                    item.state = State::Unsent;
                }
            }
            None if body.is_empty() => {}
            None => held.push(Comment {
                anchor: draft.anchor,
                body,
                state: State::Unsent,
            }),
        }
    }

    /// A key while what `id` names is shown.
    pub(crate) fn key(&mut self, id: &K, key: &Key, text: Option<&str>) -> Pressed {
        let send = key.name == "enter" && key.modifiers == Modifiers::CTRL;
        let chord = key.modifiers.contains(Modifiers::CTRL)
            || key.modifiers.contains(Modifiers::ALT)
            || key.modifiers.contains(Modifiers::SUPER);
        if send {
            if self.draft(id).is_none() && self.unsent(id) == 0 {
                return Pressed::Ignored;
            }
            self.keep();
            return Pressed::Send;
        }
        if chord {
            return Pressed::Ignored;
        }
        if let Some(draft) = self.draft.as_mut().filter(|draft| draft.id == *id) {
            match type_into(&mut draft.body, &key.name, text) {
                Typed::Writing => {}
                Typed::Save => self.keep(),
                Typed::Cancel => self.draft = None,
            }
            return Pressed::Changed;
        }
        let plain = key.modifiers == Modifiers::NONE;
        if plain && (key.name == "c" || key.name == "escape" && self.picking) {
            self.toggle_picking();
            return Pressed::Changed;
        }

        Pressed::Ignored
    }

    /// The unsent comments of `id`, which stay held until [`Self::settle`]. None while a send is in flight.
    pub(crate) fn start_send(&mut self, id: &K) -> Option<Vec<Comment<A>>> {
        if self.sending.is_some() {
            return None;
        }
        self.keep();
        let unsent: Vec<Comment<A>> = self
            .of(id)
            .iter()
            .filter(|held| !held.sent())
            .cloned()
            .collect();
        if unsent.is_empty() {
            return None;
        }
        self.sending = Some((id.clone(), unsent.clone()));

        Some(unsent)
    }

    /// Marks what was sent, or keeps it unsent after a failure.
    pub(crate) fn settle(&mut self, accepted: bool) {
        let Some((id, sent)) = self.sending.take() else {
            return;
        };
        if !accepted {
            return;
        }
        for held in self.held.get_mut(&id).into_iter().flatten() {
            if sent.contains(held) {
                held.state = State::Sent;
            }
        }
    }

    /// Marks the sent comments of `id` that `changed` holds for.
    pub(crate) fn done(&mut self, id: &K, changed: impl Fn(&A) -> bool) -> bool {
        let mut any = false;
        for held in self.held.get_mut(id).into_iter().flatten() {
            if held.state == State::Sent && changed(&held.anchor) {
                held.state = State::Done;
                any = true;
            }
        }

        any
    }
}

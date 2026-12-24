//! One poll: gather the list, note what the decorators offered, arrange this sidebar's list.

use ob_sidebar::{Entry, Extras, Judge, Model, Readers, Source, gather};
use serde_json::Value;

use crate::presence::Presence;
use crate::views::{Offered, Views};

/// Card decorator ids, in config order.
type Configured<'a> = dyn Fn() -> Vec<String> + 'a;

pub struct Polling<'a, So, Ju, Ex> {
    source: So,
    judge: Ju,
    extras: Ex,
    configured: Box<Configured<'a>>,
    full: Vec<Entry>,
    presence: Option<Presence<'a>>,
}

impl<So, Ju, Ex> std::fmt::Debug for Polling<'_, So, Ju, Ex> {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("Polling")
            .field("cards", &self.full.len())
            .finish_non_exhaustive()
    }
}

/// Ids whose decorator gave a sort or group to any card.
fn offered(configured: &[String], full: &[Entry]) -> Offered {
    let giving = |gives: fn(&ob_sidebar::Decor, &str) -> bool| -> Vec<String> {
        configured
            .iter()
            .filter(|id| {
                full.iter()
                    .any(|card| card.decor.as_ref().is_some_and(|decor| gives(decor, id)))
            })
            .cloned()
            .collect()
    };

    Offered {
        sorts: giving(|decor, id| decor.sort.contains_key(id)),
        groups: giving(|decor, id| decor.group.contains_key(id)),
        configured: configured.to_vec(),
    }
}

impl<'a, So, Ju, Ex> Polling<'a, So, Ju, Ex>
where
    So: Source<State = Value>,
    Ju: Judge,
    Ex: Extras<Value>,
{
    #[must_use]
    pub const fn new(source: So, judge: Ju, extras: Ex, configured: Box<Configured<'a>>) -> Self {
        Self {
            source,
            judge,
            extras,
            configured,
            full: Vec::new(),
            presence: None,
        }
    }

    /// Also pings the server on each poll, throttled by `Presence`.
    #[must_use]
    pub fn with_presence(self, presence: Presence<'a>) -> Self {
        Self {
            presence: Some(presence),
            ..self
        }
    }

    /// A failed poll keeps the full list on screen.
    pub fn poll(&mut self, views: &mut Views, own: &str, last: &Model<Value>) -> Model<Value> {
        if let Some(presence) = self.presence.as_mut() {
            presence.beat();
        }

        let kept = Model {
            list: self.full.clone(),
            ..last.clone()
        };
        let mut model = gather(
            &mut Readers {
                source: &mut self.source,
                judge: &mut self.judge,
                extras: &mut self.extras,
            },
            &kept,
        );

        self.full.clone_from(&model.list);
        views.offer(offered(&(self.configured)(), &self.full));
        model.list = views.arrange(&self.full, own).list;

        model
    }

    /// Rearranges after a key, with no new read.
    pub fn rearrange(&self, views: &Views, own: &str, model: &mut Model<Value>) {
        model.list = views.arrange(&self.full, own).list;
    }
}

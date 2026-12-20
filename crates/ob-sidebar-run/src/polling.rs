//! One poll and what follows it: gather the list, note what the decorators offered, and arrange the list this sidebar draws (`refresh`,
//! `noteOffered` and `arrange` of `src/sidebar.ts`).

use ob_sidebar::{Entry, Extras, Judge, Model, Readers, Source, gather};
use serde_json::Value;

use crate::presence::Presence;
use crate::views::{Offered, Views};

/// The ids of the decorators that name the workspace cards, in config order.
type Configured<'a> = dyn Fn() -> Vec<String> + 'a;

/// The readers of one root and the full list their last poll gave.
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

/// The ids of `configured` whose decorator gave a sort (`sorts`) or a group (`groups`) to any card.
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

    /// The same readers, telling the server a sidebar is open on each poll (`Presence` throttles it).
    #[must_use]
    pub fn with_presence(self, presence: Presence<'a>) -> Self {
        Self {
            presence: Some(presence),
            ..self
        }
    }

    /// One poll. A poll that fails keeps the full list on screen; the views then note what was offered and arrange the list for `own`.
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

    /// The list again in the order and trim a key just changed, with no new read.
    pub fn rearrange(&self, views: &Views, own: &str, model: &mut Model<Value>) {
        model.list = views.arrange(&self.full, own).list;
    }
}

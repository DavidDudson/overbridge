use std::cell::RefCell;
use std::rc::Rc;

use serde_json::Value;

const FRESH_MS: f64 = 900.0;

pub(crate) type Seen = Option<Rc<Value>>;

pub(crate) fn handle<'a>(seen: &Rc<dyn Fn() -> Seen + 'a>) -> impl Fn() -> Seen + 'a {
    let seen = Rc::clone(seen);

    move || seen()
}

pub(crate) fn shared<'a>(
    fetch: &'a dyn Fn() -> Option<Value>,
    now_ms: impl Fn() -> f64 + 'a,
) -> Rc<dyn Fn() -> Seen + 'a> {
    let held: RefCell<Option<(f64, Seen)>> = RefCell::new(None);

    Rc::new(move || {
        let now = now_ms();

        if let Some((at, seen)) = held.borrow().as_ref()
            && now - at < FRESH_MS
        {
            return seen.clone();
        }
        let seen = fetch().map(Rc::new);

        held.replace(Some((now_ms(), seen.clone())));

        seen
    })
}

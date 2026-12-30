//! Reading elements out of the page: which one is at a point, and what the commented ones look like now.
//!
//! Every string here is the page's, so it is cleaned and capped before it leaves this module.

use serde_json::{Value, json};

use crate::input::Request;

/// A selector longer than this could not be sent back whole, so its element is dropped.
const SELECTOR_CHARS: usize = 300;
const TEXT_CHARS: usize = 200;
const SIGN_CHARS: usize = 16;
const MARK_CHARS: usize = 80;

/// Runs in the page and only reads it. `sign` leaves out sizes, which follow the window. `mark` is the markup alone.
const READ: &str = r"const one = (s) => document.querySelectorAll(s).length === 1;
const sel = (el) => {
  const parts = [];
  for (let n = el; n && n.nodeType === 1; n = n.parentElement) {
    if (n.id && one('#' + CSS.escape(n.id))) { parts.unshift('#' + CSS.escape(n.id)); break; }
    if (n === document.body || n === document.documentElement) { parts.unshift(n.localName); break; }
    let i = 1;
    for (let s = n.previousElementSibling; s; s = s.previousElementSibling) if (s.localName === n.localName) i++;
    parts.unshift(CSS.escape(n.localName) + ':nth-of-type(' + i + ')');
  }
  return parts.join(' > ');
};
const hash = (s) => {
  let h = 2166136261;
  for (let i = 0; i < s.length; i++) h = Math.imul(h ^ s.charCodeAt(i), 16777619);
  return (h >>> 0).toString(16);
};
const mark = (el) => hash(el.outerHTML) + ':' + el.textContent.length + ':' + el.localName;
const tags = (name) => Array.from(document.getElementsByTagName(name));
const read = (el) => {
  const r = el.getBoundingClientRect(), c = getComputedStyle(el);
  const s = el.outerHTML + [c.color, c.backgroundColor, c.font, c.padding, c.display, c.borderRadius].join(';');
  const html = el.outerHTML, text = el.textContent;
  const alike = tags(el.localName).filter((o) => o.textContent === text && o.outerHTML === html);
  return {selector: sel(el), parent: el.parentElement ? sel(el.parentElement) : '', sign: hash(s),
    mark: mark(el), nth: Math.max(0, alike.indexOf(el)), of: Math.max(1, alike.length),
    text: Array.from(String(el.innerText || el.getAttribute('alt') || '').trim().slice(0, 800)).slice(0, 400).join(''), hovered: el.matches(':hover'),
    left: r.left, top: r.top, width: r.width, height: r.height};
};";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Query {
    /// The element at a point, in the page's pixels.
    At { page: String, left: u32, top: u32 },
    /// Each element as it was last read.
    Probe { page: String, list: Vec<Target> },
}

/// An element to find again, as last read.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Target {
    /// The asker's own name for it.
    pub key: u64,
    pub selector: String,
    pub parent: String,
    pub mark: String,
    /// Its place among the `of` elements with its markup.
    pub nth: u32,
    pub of: u32,
}

/// In the page's pixels; an element scrolled off has a negative side.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Area {
    pub left: i32,
    pub top: i32,
    pub width: i32,
    pub height: i32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Element {
    pub selector: String,
    pub parent: String,
    pub text: String,
    /// Changes when the element's markup or colours do.
    pub sign: String,
    /// Changes when its tag or markup does, so it names the element wherever its siblings put it.
    pub mark: String,
    /// Its place among the `of` elements with its markup.
    pub nth: u32,
    pub of: u32,
    /// The pointer is on it, so `sign` may show its hover style.
    pub hovered: bool,
    pub area: Area,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Probed {
    pub key: u64,
    pub element: Option<Element>,
    /// Its parent is still on the page.
    pub parent: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    At(Option<Element>),
    /// Empty while the page is still loading.
    Probe(Vec<Probed>),
}

impl Query {
    #[must_use]
    pub fn request(&self) -> Request {
        let (Self::At { page, .. } | Self::Probe { page, .. }) = self;
        let page = json!(page);
        // a page that moved on since it was asked about answers nothing
        let guard = format!(
            "const bare = (u) => u.replace(/\\/$/, ''), asked = bare({page}); if (bare(location.href) !== asked && bare(location.href.split('#')[0]) !== asked) return null;"
        );
        let body = match self {
            Self::At { left, top, .. } => format!(
                "const el = document.elementFromPoint({left}, {top}); return el ? read(el) : null;"
            ),
            Self::Probe { list, .. } => {
                let list: Vec<Value> = list
                    .iter()
                    .map(|one| json!([one.selector, one.parent, one.mark, one.nth, one.of]))
                    .collect();
                let list = json!(list);
                // other elements are searched only when the selector may not hit the one asked for
                format!(
                    "if (document.readyState !== 'complete') return null; return {list}.map(([s, p, m, n, of]) => {{ const hit = document.querySelector(s); const same = of === 1 && hit && mark(hit) === m ? [hit] : tags(m.split(':').slice(2).join(':')).filter((o) => o.textContent.length === +m.split(':')[1] && mark(o) === m); return {{element: hit ? read(hit) : null, twin: same[n] ? read(same[n]) : null, count: same.length, parent: !!p && !!document.querySelector(p)}}; }});"
                )
            }
        };

        Request {
            method: "Runtime.evaluate",
            params: json!({
                "expression": format!("(() => {{ {guard} {READ} {body} }})()"),
                "returnByValue": true,
            }),
        }
    }

    /// What `Runtime.evaluate` answered; a probe is keyed by what it asked for, not the page's.
    #[must_use]
    pub fn answer(&self, result: &Value) -> Answer {
        let value = result.pointer("/result/value").unwrap_or(&Value::Null);

        match self {
            Self::At { .. } => Answer::At(element(value)),
            Self::Probe { list, .. } => {
                Answer::Probe(value.as_array().map_or_else(Vec::new, |found| {
                    list.iter()
                        .zip(found)
                        .map(|(target, one)| Probed {
                            key: target.key,
                            element: resolve(target, one),
                            parent: one.get("parent").and_then(Value::as_bool) == Some(true),
                        })
                        .collect()
                }))
            }
        }
    }
}

/// The target among what its selector hits and the element of its markup at its place.
///
/// Identical elements cannot be told apart, so their order decides while none has gone.
fn resolve(target: &Target, found: &Value) -> Option<Element> {
    let hit = found.get("element").and_then(element);
    let twin = found.get("twin").and_then(element);
    let count = found
        .get("count")
        .and_then(Value::as_u64)
        .unwrap_or_default();
    let of = u64::from(target.of);
    let hit_alike = hit.as_ref().is_some_and(|hit| hit.mark == target.mark);

    match twin {
        Some(twin) if count >= of && !(count > of && hit_alike) => Some(twin),
        _ => hit,
    }
}

fn element(value: &Value) -> Option<Element> {
    let text = |key: &str| value.get(key).and_then(Value::as_str).map(clean);
    let side = |key: &str| value.get(key).and_then(Value::as_f64).map(whole);
    let place = |key: &str| {
        let found = value.get(key).and_then(Value::as_u64)?;

        u32::try_from(found).ok()
    };
    let selector = text("selector")
        .filter(|found| !found.is_empty() && found.chars().count() <= SELECTOR_CHARS)?;

    Some(Element {
        selector,
        parent: text("parent")
            .filter(|found| found.chars().count() <= SELECTOR_CHARS)
            .unwrap_or_default(),
        text: capped(&text("text").unwrap_or_default(), TEXT_CHARS),
        sign: capped(&text("sign").unwrap_or_default(), SIGN_CHARS),
        mark: capped(&text("mark").unwrap_or_default(), MARK_CHARS),
        nth: place("nth").unwrap_or_default(),
        of: place("of").unwrap_or(1),
        hovered: value.get("hovered").and_then(Value::as_bool) == Some(true),
        area: Area {
            left: side("left")?,
            top: side("top")?,
            width: side("width")?,
            height: side("height")?,
        },
    })
}

/// Control, line-breaking and direction-changing characters become spaces; other invisible ones are dropped.
fn clean(text: &str) -> String {
    let breaks = |one: char| {
        one.is_control()
            || matches!(one, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}')
    };
    let unseen = |one: char| {
        matches!(one, '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}' | '\u{3164}' | '\u{ffa0}'
            | '\u{180b}'..='\u{180f}' | '\u{206a}'..='\u{206f}' | '\u{fe00}'..='\u{fe0f}' | '\u{fff0}'..='\u{fffb}'
            | '\u{1bca0}'..='\u{1bca3}' | '\u{1d173}'..='\u{1d17a}' | '\u{e0000}'..='\u{e0fff}')
    };

    text.chars()
        .map(|one| if breaks(one) { ' ' } else { one })
        .filter(|one| !unseen(*one))
        .collect()
}

fn capped(text: &str, limit: usize) -> String {
    let mut kept: String = text.chars().take(limit).collect();
    if kept.len() < text.len() {
        kept.push('…');
    }
    kept
}

fn whole(value: f64) -> i32 {
    format!("{:.0}", value.clamp(-1e6, 1e6))
        .parse()
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    fn found(selector: &str, text: &str) -> Value {
        json!({"selector": selector, "parent": "body", "sign": "ab", "text": text,
            "left": 1.4, "top": -20.6, "width": 30, "height": 8})
    }

    #[test]
    fn an_answer_is_cleaned_and_capped() {
        let query = Query::At {
            page: String::new(),
            left: 1,
            top: 2,
        };
        let text = format!("Buy\nnow\u{202e}\u{e0041}{}", "x".repeat(300));
        let Answer::At(Some(got)) =
            query.answer(&json!({"result": {"value": found("#buy", &text)}}))
        else {
            panic!("no element");
        };

        assert_eq!(got.text, format!("Buy now {}…", "x".repeat(192)));
        assert_eq!(
            got.area,
            Area {
                left: 1,
                top: -21,
                width: 30,
                height: 8
            }
        );
    }

    #[test]
    fn a_selector_too_long_to_send_back_is_no_element() {
        let query = Query::At {
            page: String::new(),
            left: 0,
            top: 0,
        };
        let long = "a".repeat(301);

        for value in [found(&long, ""), found("", ""), Value::Null] {
            assert_eq!(
                query.answer(&json!({"result": {"value": value}})),
                Answer::At(None)
            );
        }
    }

    fn target(key: u64, of: u32) -> Target {
        Target {
            key,
            mark: "m:li".to_owned(),
            of,
            ..Target::default()
        }
    }

    fn marked(selector: &str, mark: &str) -> Value {
        let mut value = found(selector, "");
        value["mark"] = json!(mark);
        value
    }

    #[test]
    fn a_probe_follows_the_element_of_the_same_markup() {
        let (same, other) = (marked("#hit", "m:li"), marked("#hit", "x:li"));
        let twin = marked("#twin", "m:li");
        let cases = [
            ("shifted by a sibling", 1, &other, &twin, 1, "#twin"),
            ("selector now misses", 1, &Value::Null, &twin, 1, "#twin"),
            ("changed in place", 1, &other, &Value::Null, 0, "#hit"),
            ("copy added, own still hit", 1, &same, &twin, 2, "#hit"),
            ("copy added, own shifted", 1, &other, &twin, 2, "#twin"),
            ("twins all there", 2, &same, &twin, 2, "#twin"),
            ("one of the twins changed", 2, &other, &twin, 1, "#hit"),
        ];

        for (name, of, hit, twin, count, expected) in cases {
            let query = Query::Probe {
                page: String::new(),
                list: vec![target(1, of)],
            };
            let value = json!([{"element": hit, "twin": twin, "count": count, "parent": true}]);
            let Answer::Probe(got) = query.answer(&json!({"result": {"value": value}})) else {
                panic!("no probe");
            };
            let got = got[0].element.as_ref().map(|one| one.selector.as_str());

            assert_eq!(got, Some(expected), "{name}");
        }
    }

    #[test]
    fn a_probe_keeps_the_keys_it_asked_for() {
        let query = Query::Probe {
            page: String::new(),
            list: vec![target(7, 1), target(9, 1)],
        };
        let value = json!([
            {"element": found("#forged", "A"), "parent": true},
            {"element": null, "parent": true},
        ]);
        let Answer::Probe(got) = query.answer(&json!({"result": {"value": value}})) else {
            panic!("no probe");
        };
        let got: Vec<(u64, bool, bool)> = got
            .iter()
            .map(|one| (one.key, one.element.is_some(), one.parent))
            .collect();

        assert_eq!(got, vec![(7, true, true), (9, false, true)]);
        assert_eq!(query.answer(&json!({})), Answer::Probe(Vec::new()));
    }
}

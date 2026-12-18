//! The configured buttons' `status` output for `top refresh`: `refreshButtons` in `src/top.ts`.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::Value;
use sha1::{Digest as _, Sha1};

use crate::prlist_refresh::Gh;
use crate::top_json::Json;
use crate::top_prs::{Claim, json_of};

/// A repo's button output is reused while its PR is unchanged, up to this age (ms).
const MAX_AGE_MS: i64 = 5 * 60_000;

const LIMIT: Duration = Duration::from_secs(60);

/// The colours a status may name.
const COLORS: [&str; 7] = ["red", "green", "yellow", "blue", "purple", "cyan", "grey"];

/// A configured button, as far as a refresh reads it.
pub(crate) struct Spec {
    id: String,
    status: Option<String>,
}

/// The `buttons` of a repo's resolved config; None when it is not a list of buttons with text ids.
pub(crate) fn specs_of(config: &Value) -> Option<Vec<Spec>> {
    config
        .get("buttons")?
        .as_array()?
        .iter()
        .map(|button| {
            let status = match button.get("status") {
                None | Some(Value::Null) => None,
                Some(Value::String(text)) => Some(text.clone()),
                Some(_) => return None,
            };

            Some(Spec {
                id: button.get("id")?.as_str()?.to_owned(),
                status,
            })
        })
        .collect()
}

/// What the last refresh left in the cache for these buttons.
pub(crate) struct Last<'a> {
    pub states: Option<&'a Json>,
    pub runs: Option<&'a Json>,
}

/// One claim's buttons to refresh.
pub(crate) struct Ask<'a> {
    pub gh: &'a dyn Gh,
    pub meta: &'a Path,
    pub ws: &'a str,
    pub claim: &'a Claim,
    pub dir: &'a Path,
    pub view: Option<&'a Value>,
    pub specs: &'a [Spec],
    pub last: Last<'a>,
    pub item: &'a str,
    pub force: bool,
}

/// A repo's button states, keyed `<repo>/<id>`, and what to store in `buttonRuns`.
pub(crate) struct Refreshed {
    pub states: Vec<(String, Json)>,
    pub run: Option<Json>,
}

fn view_file(meta: &Path, ws: &str, repo: &str, pr: u64) -> PathBuf {
    meta.join("pr-view")
        .join(ws)
        .join(format!("{repo}.pr{pr}.json"))
}

/// `writePrViewFile`: the view the buttons read, or a stale one removed. A failed write only costs the buttons the file.
fn write_view_file(ask: &Ask<'_>, view: Option<&Json>) {
    let Some(pr) = ask.claim.pr else { return };
    let file = view_file(ask.meta, ask.ws, &ask.claim.repo, pr);
    let wrote = view.is_some_and(|json| {
        file.parent()
            .is_some_and(|dir| std::fs::create_dir_all(dir).is_ok())
            && crate::top_refresh::write_atomic(&file, &format!("{}\n", json.compact())).is_some()
    });

    if !wrote {
        std::fs::remove_file(&file).unwrap_or_default();
    }
}

fn sha1_hex(text: &str) -> String {
    Sha1::digest(text.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// `buttonRunKey`: what a repo's buttons see.
fn run_key(claim: &Claim, view: Option<&Json>, specs: &[Spec]) -> String {
    let text = |value: Option<&str>| value.map_or(Json::Null, |word| Json::Str(word.to_owned()));
    let rows = specs.iter().map(|spec| {
        Json::Arr(vec![
            Json::Str(spec.id.clone()),
            text(spec.status.as_deref()),
        ])
    });
    let key = Json::Arr(vec![
        text(claim.branch.as_deref()),
        claim
            .pr
            .map_or(Json::Null, |number| Json::Int(number.to_string())),
        view.cloned().unwrap_or(Json::Null),
        Json::Arr(rows.collect()),
    ]);

    sha1_hex(&key.compact())
}

fn clock(entry: &Json, field: &str) -> Option<i64> {
    match entry.get(field)? {
        Json::Int(digits) => digits.parse().ok(),
        Json::Null | Json::Bool(_) | Json::Str(_) | Json::Arr(_) | Json::Obj(_) => None,
    }
}

/// JavaScript's `String.prototype.trim`.
fn js_trim(text: &str) -> &str {
    text.trim_matches(|ch: char| {
        matches!(ch, '\u{feff}' | '\u{2028}' | '\u{2029}') || (ch.is_whitespace() && ch != '\u{85}')
    })
}

/// `parseButtonStatus`; None for a reply this cannot read as JavaScript does.
fn parse_status(out: &str) -> Option<Json> {
    let trimmed = js_trim(out);

    if trimmed.starts_with('{')
        && let Ok(value) = serde_json::from_str::<Value>(trimmed)
    {
        let mut state = Vec::new();

        if let Some(text) = value
            .get("text")
            .and_then(Value::as_str)
            .filter(|text| !text.is_empty())
        {
            state.push(("text".to_owned(), Json::Str(text.to_owned())));
        }

        if let Some(color) = value
            .get("color")
            .and_then(Value::as_str)
            .filter(|name| COLORS.contains(name))
        {
            state.push(("color".to_owned(), Json::Str(color.to_owned())));
        }

        return Some(Json::Obj(state));
    }
    let line = js_trim(trimmed.split('\n').next().unwrap_or_default());

    Some(Json::Obj(if line.is_empty() {
        Vec::new()
    } else {
        vec![("text".to_owned(), Json::Str(line.to_owned()))]
    }))
}

/// `refreshButtons`: the `status` commands' output, run now or kept from the last cache.
pub(crate) fn refresh(ask: &Ask<'_>) -> Option<Refreshed> {
    let view = ask
        .view
        .map_or(Some(None), |found| json_of(found).map(Some))?;

    write_view_file(ask, view.as_ref());
    let key = run_key(ask.claim, view.as_ref(), ask.specs);
    let repo = &ask.claim.repo;
    let now = ask.gh.now();
    let last = ask.last.runs.and_then(|runs| runs.get(repo));
    let reuse = last.is_some_and(|run| {
        run.get("key").and_then(Json::as_str) == Some(&key)
            && clock(run, "at").is_some_and(|at| now.saturating_sub(at) < MAX_AGE_MS)
    });
    let state_key = |spec: &Spec| format!("{repo}/{}", spec.id);

    if !ask.force && view.is_some() && reuse {
        let kept = ask.specs.iter().filter_map(|spec| {
            let name = state_key(spec);

            ask.last
                .states
                .and_then(|states| states.get(&name))
                .map(|state| (name, state.clone()))
        });

        return Some(Refreshed {
            states: kept.collect(),
            run: last.cloned(),
        });
    }
    let pr_json = ask
        .claim
        .pr
        .map(|number| view_file(ask.meta, ask.ws, repo, number))
        .filter(|file| file.exists())
        .map(|file| file.display().to_string())
        .unwrap_or_default();
    let env = [
        ("OVERBRIDGE_NAME", ask.ws.to_owned()),
        ("OVERBRIDGE_REPO", repo.clone()),
        (
            "OVERBRIDGE_BRANCH",
            ask.claim.branch.clone().unwrap_or_default(),
        ),
        (
            "OVERBRIDGE_PR",
            ask.claim
                .pr
                .map(|number| number.to_string())
                .unwrap_or_default(),
        ),
        ("OVERBRIDGE_ITEM", ask.item.to_owned()),
        ("OVERBRIDGE_PR_JSON", pr_json),
    ];
    let mut states = Vec::new();

    for spec in ask.specs {
        let Some(status) = &spec.status else { continue };
        let mut cmd = vec!["env".to_owned()];

        cmd.extend(env.iter().map(|(name, value)| format!("{name}={value}")));
        cmd.extend(["sh".to_owned(), "-c".to_owned(), status.clone()]);
        let out = ask
            .gh
            .run_in(&cmd, ask.dir, LIMIT)
            .filter(|done| done.ok)
            .map(|done| done.stdout.trim().to_owned());

        if let Some(text) = out.filter(|text| !text.is_empty()) {
            states.push((state_key(spec), parse_status(&text)?));
        }
    }
    let run = Json::Obj(vec![
        ("key".to_owned(), Json::Str(key)),
        ("at".to_owned(), Json::Int(now.to_string())),
    ]);

    Some(Refreshed {
        states,
        run: Some(run),
    })
}

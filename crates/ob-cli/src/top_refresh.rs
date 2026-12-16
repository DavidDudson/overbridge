//! `overbridge top refresh [--ws name] [--force]`.
//!
//! Ported for a workspace whose refresh needs no outside read: no claim holds a PR, no repo config sets a work item
//! provider (read for a claimed branch), buttons or check-queue priority rules, and the root config has no owner layer. Then
//! the refresh asks `gh` nothing and only rewrites `<meta>/top/<ws>.json`: the branches, the class, `prsOpen: false`
//! and what the old cache carried. Everything else (a claimed PR, a provider, buttons, rules, a cache or state file this
//! cannot print back as JavaScript does) is left to TypeScript before anything is written.

use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use ob_config::{load_config_file, load_root_layers};
use serde_json::Value;

use crate::env::Env;
use crate::git::Git;
use crate::refresh::Exit;
use crate::top_json::{Json, parse};

pub fn run(env: &Env, _git: &dyn Git, args: &[&str], _log: &mut dyn FnMut(&str)) -> Exit {
    if refresh(env, args).is_some() {
        Exit::Code(0)
    } else {
        Exit::Fallback
    }
}

/// One claimed repo: its name and branch (none when released).
struct Claim {
    repo: String,
    branch: Option<String>,
}

/// A check queue class as the card carries it.
struct Class {
    rank: usize,
    name: String,
    icon: String,
}

fn refresh(env: &Env, args: &[&str]) -> Option<()> {
    let ws = workspace(env, args)?;
    let claims = claims_of(env, &ws)?;
    let old = old_cache(&env.meta().join("top").join(format!("{ws}.json")))?;
    let class = workspace_class(env, &ws, &claims)?;
    let claimed: Vec<(String, Json)> = claims
        .iter()
        .filter_map(|c| match c.branch.as_deref() {
            Some(b) if !b.is_empty() => Some((c.repo.clone(), Json::Str(b.to_owned()))),
            _ => None,
        })
        .collect();
    let mut cache = vec![
        ("links".to_owned(), old.links),
        ("branches".to_owned(), Json::Obj(claimed)),
        ("at".to_owned(), Json::Int(now_ms()?)),
    ];

    for (key, text) in [("headline", old.headline), ("title", old.title)] {
        if let Some(t) = text.filter(|t| !t.is_empty()) {
            cache.push((key.to_owned(), Json::Str(t)));
        }
    }
    if let Some(c) = class {
        cache.push(("priority".to_owned(), Json::Str(c.name)));
        cache.push(("priorityIcon".to_owned(), Json::Str(c.icon)));
    }
    cache.push(("prsOpen".to_owned(), Json::Bool(false)));

    write_atomic(
        &env.meta().join("top").join(format!("{ws}.json")),
        &format!("{}\n", Json::Obj(cache).pretty()),
    )
}

/// The workspace: `--ws` or the bound one; None for any other argument.
fn workspace(env: &Env, args: &[&str]) -> Option<String> {
    let mut ws: Option<&str> = None;
    let mut rest = args.iter();

    while let Some(arg) = rest.next() {
        match *arg {
            "--force" => {}
            "--ws" if ws.is_none() => ws = Some(rest.next()?),
            _ => return None,
        }
    }
    let name = ws.map(str::to_owned).or_else(|| env.name.clone())?;

    (!name.is_empty()).then_some(name)
}

/// The repo claims of `ws` in state order; None when one holds a PR or the record is of an odd shape.
fn claims_of(env: &Env, ws: &str) -> Option<Vec<Claim>> {
    let state = parse(&std::fs::read_to_string(env.meta().join("state.json")).ok()?)?;
    let repos = state.get("workspaces")?.get(ws)?.get("repos")?.fields()?;

    repos
        .iter()
        .map(|(repo, claim)| {
            claim.fields()?;
            if claim.get("pr").is_some() {
                return None;
            }
            let branch = match claim.get("branch") {
                None | Some(Json::Null) => None,
                Some(Json::Str(b)) => Some(b.clone()),
                Some(_) => return None,
            };

            Some(Claim {
                repo: repo.clone(),
                branch,
            })
        })
        .collect()
}

/// What a refresh carries over from the previous cache.
struct Old {
    links: Json,
    headline: Option<String>,
    title: Option<String>,
}

/// The previous cache: the empty one when the file is missing; None when it is not what `topCacheFault` accepts.
fn old_cache(file: &Path) -> Option<Old> {
    let text = match std::fs::read_to_string(file) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Some(Old {
                links: Json::Arr(Vec::new()),
                headline: None,
                title: None,
            });
        }
        Err(_) => return None,
    };
    let raw = parse(&text)?;
    let kind = |key: &str, ok: fn(&Json) -> bool| raw.get(key).is_none_or(ok);
    let well_formed = raw.fields().is_some()
        && ["headline", "title", "message", "priority", "priorityIcon"]
            .iter()
            .all(|k| kind(k, |v| matches!(v, Json::Str(_))))
        && ["prsOpen", "draftOnly"]
            .iter()
            .all(|k| kind(k, |v| matches!(v, Json::Bool(_))))
        && ["prActiveAt", "restCheckedAt"]
            .iter()
            .all(|k| kind(k, |v| matches!(v, Json::Int(_))))
        && ["merged", "branches", "buttons", "buttonRuns"]
            .iter()
            .all(|k| kind(k, |v| matches!(v, Json::Obj(_))))
        && matches!(raw.get("links"), Some(Json::Arr(_)))
        && matches!(raw.get("at"), Some(Json::Int(_)));

    if !well_formed {
        return None;
    }
    let text_of = |key: &str| raw.get(key).and_then(Json::as_str).map(str::to_owned);

    Some(Old {
        links: raw.get("links")?.clone(),
        headline: text_of("headline"),
        title: text_of("title"),
    })
}

/// The highest class of the claims, as `workspaceClass` finds it; Some(None) for a workspace with no claim; None when a
/// repo's config needs more than this reads.
#[expect(
    clippy::option_option,
    reason = "None means the config needs more than this reads; Some(None) is a workspace with no claim"
)]
fn workspace_class(env: &Env, ws: &str, claims: &[Claim]) -> Option<Option<Class>> {
    if claims.is_empty() {
        return Some(None);
    }
    let layers = load_root_layers(&env.root.join("config.yml")).ok()?;

    if layers
        .to_json()
        .get("owners")
        .and_then(Value::as_object)
        .is_none_or(|o| !o.is_empty())
    {
        return None;
    }
    let mut best: Option<Class> = None;

    for claim in claims {
        let file = env.root.join(ws).join(&claim.repo).join("overbridge.yml");
        let config = load_config_file(&file, Some(&claim.repo), &layers, None).ok()?;
        let class = claim_class(&config, claim)?;

        if best.as_ref().is_none_or(|b| class.rank < b.rank) {
            best = Some(class);
        }
    }

    Some(best)
}

/// One claim's class from its resolved config: the repo's `priority`, else the default class.
fn claim_class(config: &Value, claim: &Claim) -> Option<Class> {
    let has_branch = claim.branch.as_deref().is_some_and(|b| !b.is_empty());
    let provider = config
        .get("projectManagement")
        .is_some_and(|p| !p.is_null());

    if !config.get("buttons")?.as_array()?.is_empty() || (provider && has_branch) {
        return None;
    }
    let queue = config.get("checkQueue")?;

    if !queue.get("priorityRules")?.as_array()?.is_empty() {
        return None;
    }
    let classes = queue.get("classes")?.as_array()?;
    let names: Vec<&str> = classes
        .iter()
        .map(|c| c.get("name").and_then(Value::as_str))
        .collect::<Option<_>>()?;
    let default = classes
        .iter()
        .position(|c| c.get("default").and_then(Value::as_bool) == Some(true))
        .or(if names.is_empty() { None } else { Some(0) })
        .and_then(|i| names.get(i).copied())
        .unwrap_or_default();
    let want = match queue.get("priority") {
        None | Some(Value::Null) => default,
        Some(p) => p.as_str()?,
    };
    let default_rank = names.iter().position(|n| *n == default).unwrap_or(0);
    let rank = names
        .iter()
        .position(|n| *n == want)
        .unwrap_or(default_rank);
    let class = classes.get(rank)?;

    Some(Class {
        rank,
        name: class.get("name")?.as_str()?.to_owned(),
        icon: class
            .get("icon")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
    })
}

fn now_ms() -> Option<String> {
    let ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()?
        .as_millis();

    Some(ms.to_string())
}

/// Write `text` through a temp file and a rename, as `writeFileAtomic` does; None when it fails.
fn write_atomic(file: &Path, text: &str) -> Option<()> {
    std::fs::create_dir_all(file.parent()?).ok()?;
    let mut tmp = file.as_os_str().to_owned();
    tmp.push(format!(".{}.rs.tmp", std::process::id()));
    let tmp = std::path::PathBuf::from(tmp);

    if std::fs::write(&tmp, text).is_err() || std::fs::rename(&tmp, file).is_err() {
        drop(std::fs::remove_file(&tmp));

        return None;
    }

    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::GitCli;
    use pretty_assertions::assert_eq;

    const STATE: &str = r#"{"version":1,"workspaces":{"ws":{"repos":{"app":{"branch":"feat/x"},"lib":{}}},"pr":{"repos":{"app":{"branch":"b","pr":4}}}}}"#;

    fn fixture(state: &str, old: Option<&str>) -> (tempfile::TempDir, Env) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let meta = root.join(".overbridge");
        std::fs::create_dir_all(meta.join("top")).unwrap();
        std::fs::write(meta.join("state.json"), state).unwrap();
        if let Some(old) = old {
            std::fs::write(meta.join("top/ws.json"), old).unwrap();
        }
        let env = Env {
            cwd: root.clone(),
            root,
            name: Some("ws".to_owned()),
        };

        (dir, env)
    }

    fn refreshed(env: &Env, args: &[&str]) -> (Exit, Option<String>) {
        let exit = run(env, &GitCli, args, &mut |_| {});
        let text = std::fs::read_to_string(env.meta().join("top/ws.json")).ok();
        let masked = text.map(|t| {
            t.lines()
                .map(|l| {
                    if l.starts_with("  \"at\": ") {
                        "  \"at\": 0,"
                    } else {
                        l
                    }
                })
                .collect::<Vec<_>>()
                .join("\n")
        });

        (exit, masked)
    }

    #[test]
    fn rewrites_the_cache_keeping_links_headline_and_key_order() {
        let old = "{\n  \"links\": [\n    {\n      \"label\": \"ENG-1\",\n      \"url\": \"u\"\n    }\n  ],\n  \"branches\": {},\n  \"at\": 5,\n  \"headline\": \"ENG-1 old\",\n  \"prsOpen\": true,\n  \"message\": \"gone\"\n}\n";
        let (_d, env) = fixture(STATE, Some(old));

        let want = "{\n  \"links\": [\n    {\n      \"label\": \"ENG-1\",\n      \"url\": \"u\"\n    }\n  ],\n  \"branches\": {\n    \"app\": \"feat/x\"\n  },\n  \"at\": 0,\n  \"headline\": \"ENG-1 old\",\n  \"priority\": \"normal\",\n  \"priorityIcon\": \"\u{f070b}\",\n  \"prsOpen\": false\n}";

        assert_eq!(refreshed(&env, &[]), (Exit::Code(0), Some(want.to_owned())));
    }

    #[test]
    fn a_workspace_with_no_claim_has_no_class() {
        let (_d, env) = fixture(r#"{"version":1,"workspaces":{"ws":{"repos":{}}}}"#, None);
        let want =
            "{\n  \"links\": [],\n  \"branches\": {},\n  \"at\": 0,\n  \"prsOpen\": false\n}";

        assert_eq!(
            refreshed(&env, &["--ws", "ws", "--force"]),
            (Exit::Code(0), Some(want.to_owned()))
        );
    }

    #[test]
    fn what_needs_a_read_or_cannot_be_printed_back_is_left_alone() {
        let (_d, env) = fixture(STATE, None);
        let cases: [(&[&str], &str); 4] = [
            (&["--ws", "pr"], "a claimed PR"),
            (&["--ws", "missing"], "an unknown workspace"),
            (&["--bogus"], "an unknown flag"),
            (&["--ws"], "a flag with no value"),
        ];

        for (args, why) in cases {
            assert_eq!(refreshed(&env, args), (Exit::Fallback, None), "{why}");
        }

        let (_d, env) = fixture(STATE, Some("{\"links\":[],\"at\":1.5}"));
        std::fs::write(env.meta().join("top/ws.json"), "{\"links\":[],\"at\":1.5}").unwrap();
        assert_eq!(run(&env, &GitCli, &[], &mut |_| {}), Exit::Fallback);
    }

    #[test]
    fn a_provider_or_button_in_the_repo_config_is_left_to_typescript() {
        let (_d, env) = fixture(STATE, None);
        let repo = env.root.join("ws/app");
        std::fs::create_dir_all(&repo).unwrap();

        for config in [
            "version: 1\nproject-management:\n  name: github\n  project: o/r\n",
            "version: 1\nbuttons:\n  - id: b\n    label: B\n    run: true\n",
            "version: 1\ncheck-queue:\n  priority-rules:\n    - branch: x\n      priority: high\n",
        ] {
            std::fs::write(repo.join("overbridge.yml"), config).unwrap();

            assert_eq!(refreshed(&env, &[]), (Exit::Fallback, None), "{config}");
        }
    }
}

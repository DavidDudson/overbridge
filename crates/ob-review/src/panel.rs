//! The panel of a plan: candidates from config or every persona, minus `review.exclude`, then each guard.

use std::collections::BTreeMap;

use ob_provider::Registry;
use serde::Serialize;

use super::persona::{ChangedFile, Guard, Model, match_guard, parse_guard};
use super::reviewers::LocalReviewer;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Source {
    Built,
    Local,
}

impl Source {
    pub(super) const fn text(self) -> &'static str {
        match self {
            Self::Built => "built-in",
            Self::Local => "local",
        }
    }
}

/// A persona skill found on disk: its name (without `persona-`), where, and its frontmatter.
pub(super) struct PersonaFile {
    pub(super) name: String,
    pub(super) source: Source,
    pub(super) path: String,
    pub(super) front: BTreeMap<String, String>,
}

#[derive(Serialize)]
pub(super) struct Entry {
    pub(super) name: String,
    pub(super) source: &'static str,
    pub(super) path: String,
    pub(super) model: &'static str,
    pub(super) judge: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) addenda: Option<Vec<String>>,
}

#[derive(Serialize)]
pub(super) struct Skipped {
    pub(super) name: String,
    pub(super) reason: String,
}

pub(super) struct Panel {
    pub(super) personas: Vec<Entry>,
    pub(super) skipped: Vec<Skipped>,
    /// Whether `review.personas` chose the candidates, or the guards alone did.
    pub(super) from: &'static str,
    pub(super) code_review: bool,
    /// Each local reviewer, and whether it runs.
    pub(super) local: Vec<(LocalReviewer, bool)>,
}

/// What a local reviewer's `review.<id>.enabled` says.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Enabled {
    Auto,
    Yes,
    No,
}

pub(super) struct Config<'a> {
    pub(super) providers: Registry,
    pub(super) personas: Option<&'a [String]>,
    pub(super) exclude: &'a [String],
    /// Built-in personas left out because their provider is off, each with its id.
    pub(super) disabled: &'a [(&'a str, &'a str)],
    pub(super) local: &'a [(LocalReviewer, Enabled)],
}

struct Parsed<'a> {
    file: &'a PersonaFile,
    guard: Guard,
    addendum: bool,
    errors: Vec<String>,
}

/// Why the panel could not be chosen: an input the command refuses, or a glob it cannot compile.
pub(super) enum Refusal {
    Unknown,
    Glob,
}

fn skipped(name: &str, reason: String) -> Skipped {
    Skipped {
        name: name.to_owned(),
        reason,
    }
}

fn addendum_skips(
    exclude: &[String],
    parsed: &[Parsed<'_>],
    addenda: &[&Parsed<'_>],
    known: &BTreeMap<&str, &Parsed<'_>>,
) -> Vec<Skipped> {
    let mut out: Vec<Skipped> = exclude
        .iter()
        .filter(|name| {
            parsed
                .iter()
                .any(|one| one.file.name == **name && one.addendum)
        })
        .map(|name| skipped(name, "review.exclude".to_owned()))
        .collect();

    for addendum in addenda {
        match &addendum.guard.extends {
            None => {
                let reason = addendum
                    .errors
                    .iter()
                    .find(|found| found.starts_with("extends"))
                    .cloned()
                    .unwrap_or_else(|| "extends: expected a persona name".to_owned());

                out.push(skipped(&addendum.file.name, reason));
            }
            Some(base) if !known.contains_key(base.as_str()) => {
                out.push(skipped(
                    &addendum.file.name,
                    format!("extends {base}, which is not a persona"),
                ));
            }
            Some(_) => {}
        }
    }

    out
}

/// The entry for `name`, or why its guard keeps it out.
fn judge(
    name: &str,
    persona: &Parsed<'_>,
    files: &[ChangedFile],
    (providers, has_item): (Registry, bool),
    addenda: &[&Parsed<'_>],
) -> Result<Result<Entry, Skipped>, Refusal> {
    let verdict = match_guard(providers, &persona.guard, files, has_item).ok_or(Refusal::Glob)?;
    let for_it: Vec<&&Parsed<'_>> = addenda
        .iter()
        .filter(|one| one.guard.extends.as_deref() == Some(name))
        .collect();
    let mut widening = None;

    if !verdict.run {
        for one in &for_it {
            if one.guard.declared
                && match_guard(providers, &one.guard, files, has_item)
                    .ok_or(Refusal::Glob)?
                    .run
            {
                widening = Some(one);
                break;
            }
        }
    }

    if !verdict.run && widening.is_none() {
        return Ok(Err(skipped(
            name,
            verdict
                .reason
                .unwrap_or_else(|| "its guard does not match".to_owned()),
        )));
    }
    let judge = widening.map_or_else(
        || persona.guard.judge_hunks || !persona.guard.declared,
        |one| one.guard.judge_hunks,
    );
    let model = persona
        .guard
        .model
        .unwrap_or(if persona.file.source == Source::Local {
            Model::Sonnet
        } else {
            Model::Default
        });

    Ok(Ok(Entry {
        name: name.to_owned(),
        source: persona.file.source.text(),
        path: persona.file.path.clone(),
        model: model.text(),
        judge,
        addenda: (!for_it.is_empty())
            .then(|| for_it.iter().map(|one| one.file.path.clone()).collect()),
    }))
}

/// The panel for `files`.
pub(super) fn select(
    config: &Config<'_>,
    built_in: &[PersonaFile],
    local: &[PersonaFile],
    files: &[ChangedFile],
    has_item: bool,
) -> Result<Panel, Refusal> {
    let parsed: Vec<Parsed<'_>> = built_in
        .iter()
        .chain(local)
        .map(|file| {
            let (guard, errors) = parse_guard(&file.front);

            Parsed {
                file,
                guard,
                addendum: file.front.contains_key("extends"),
                errors,
            }
        })
        .collect();
    let mut known: BTreeMap<&str, &Parsed<'_>> = BTreeMap::new();

    for one in parsed.iter().filter(|one| !one.addendum) {
        known.insert(one.file.name.as_str(), one);
    }
    let exclude = config.exclude;
    let addenda: Vec<&Parsed<'_>> = parsed
        .iter()
        .filter(|one| one.addendum && !exclude.contains(&one.file.name))
        .collect();
    let names: Vec<String> = config.personas.map_or_else(
        || known.keys().map(|name| (*name).to_owned()).collect(),
        <[String]>::to_vec,
    );

    let outside =
        |name: &str| name == "code-review" || config.local.iter().any(|(one, _)| one.name == name);

    if names
        .iter()
        .any(|name| !known.contains_key(name.as_str()) && !outside(name))
    {
        return Err(Refusal::Unknown);
    }
    let mut personas = Vec::new();
    let mut skips = addendum_skips(exclude, &parsed, &addenda, &known);

    for name in names.iter().filter(|name| !outside(name)) {
        let Some(persona) = known.get(name.as_str()) else {
            continue;
        };

        if exclude.contains(name) {
            skips.push(skipped(name, "review.exclude".to_owned()));
            continue;
        }

        let off = config
            .disabled
            .iter()
            .find(|(persona, _)| persona == name)
            .filter(|_| persona.file.source != Source::Local);

        if let Some((_, provider)) = off {
            skips.push(skipped(name, format!("provider {provider} is off")));
            continue;
        }

        match judge(name, persona, files, (config.providers, has_item), &addenda)? {
            Ok(entry) => personas.push(entry),
            Err(skip) => skips.push(skip),
        }
    }
    let local = config
        .local
        .iter()
        .map(|&(one, enabled)| {
            let runs = enabled != Enabled::No
                && !exclude.iter().any(|name| name == one.name)
                && config.personas.is_none_or(|chosen| {
                    chosen.iter().any(|name| name == one.name) || enabled == Enabled::Yes
                });

            (one, runs)
        })
        .collect();

    Ok(Panel {
        personas,
        skipped: skips,
        from: if config.personas.is_some() {
            "config"
        } else {
            "guards"
        },
        code_review: !exclude.iter().any(|name| name == "code-review"),
        local,
    })
}

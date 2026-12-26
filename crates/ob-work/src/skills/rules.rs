use std::collections::{BTreeMap, HashSet};

use super::{Input, Problem, last_segment, re, skill_dir_of};

const SEVERITIES: &str = r"Blocker|Change Requested|Nit|Future|Question|do not report";

struct Rule<'a> {
    file: &'a str,
    line: usize,
    label: String,
    text: &'a str,
}

fn definitions<'a>(file: &'a str, text: &'a str) -> Vec<Rule<'a>> {
    let item = re(r"^(?:- \*\*([A-Z]?[0-9]+)\.|([A-Z]?[0-9]+)\. \*\*)");
    let main = file.ends_with("/SKILL.md");
    let mut reviewing = !main;
    let mut fenced = false;
    let mut out = Vec::new();

    for (idx, line) in text.split('\n').enumerate() {
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
        } else if main && line.starts_with("## ") {
            reviewing = line.starts_with("## What you review");
        } else if reviewing
            && !fenced
            && let Some(found) = item.captures(line)
            && let Some(label) = found.get(1).or_else(|| found.get(2))
        {
            out.push(Rule {
                file,
                line: idx.saturating_add(1),
                label: label.as_str().to_owned(),
                text: line,
            });
        }
    }

    out
}

fn split_label(label: &str) -> Option<(&str, u64)> {
    let at = label.find(|letter: char| letter.is_ascii_digit())?;
    let (prefix, digits) = label.split_at(at);

    Some((prefix, digits.parse().ok()?))
}

fn mentions(line: &str) -> Vec<String> {
    let references =
        re(r"\b[Rr]ules? ((?:[A-Z]?[0-9]+)(?:(?:, | and | or | to |-|, and )[A-Z]?[0-9]+)*)");
    let part = re(r"([A-Z]?[0-9]+)(?:(?: to |-)([A-Z]?[0-9]+))?");
    let mut out = Vec::new();

    for found in references.all(line) {
        let Some(numbers) = found.get(1) else {
            continue;
        };

        for range in part.all(numbers.as_str()) {
            let Some(first) = range.get(1).and_then(|one| split_label(one.as_str())) else {
                continue;
            };
            let last = range
                .get(2)
                .and_then(|one| split_label(one.as_str()))
                .map_or(first.1, |(_, number)| number);

            out.extend((first.1..=last.max(first.1)).map(|number| format!("{}{number}", first.0)));
        }
    }

    out
}

fn severity_section(text: &str) -> Vec<String> {
    text.split("\n## ")
        .find(|section| section.starts_with("Severity"))
        .map_or_else(Vec::new, |section| {
            section.split('\n').flat_map(mentions).collect()
        })
}

fn persona_rules(input: &Input<'_>, dir: &str) -> Vec<Problem> {
    let main = format!("{dir}/SKILL.md");
    let inside = format!("{dir}/");
    let files: Vec<(&str, &str)> = input
        .files
        .iter()
        .filter(|(path, _)| path.starts_with(&inside))
        .collect();
    let listed: HashSet<String> = input
        .files
        .get(&main)
        .map_or_else(Vec::new, severity_section)
        .into_iter()
        .collect();
    let severity = re(SEVERITIES);
    let other = re(r"persona-[a-z]");
    let mut seen: BTreeMap<String, String> = BTreeMap::new();
    let mut out = Vec::new();

    for (file, text) in &files {
        for rule in definitions(file, text) {
            let here = format!("{}:{}", rule.file, rule.line);

            if let Some(first) = seen.get(&rule.label) {
                out.push(Problem::at(
                    rule.file,
                    rule.line,
                    format!("rule {} is already defined at {first}", rule.label),
                ));
            } else {
                seen.insert(rule.label.clone(), here);
            }

            if !severity.is_match(rule.text) && !listed.contains(&rule.label) {
                out.push(Problem::at(
                    rule.file,
                    rule.line,
                    format!("rule {} has no severity", rule.label),
                ));
            }
        }
    }

    if seen.is_empty() {
        return out;
    }

    for (file, text) in &files {
        for (idx, line) in text.split('\n').enumerate() {
            if other.is_match(line) {
                continue;
            }

            out.extend(
                mentions(line)
                    .into_iter()
                    .filter(|label| !seen.contains_key(label))
                    .map(|label| {
                        Problem::at(
                            file,
                            idx.saturating_add(1),
                            format!("rule {label} is not defined in this persona"),
                        )
                    }),
            );
        }
    }

    out
}

fn unlinked(input: &Input<'_>) -> Vec<Problem> {
    input
        .files
        .iter()
        .filter_map(|(path, _)| {
            let dir = skill_dir_of(path)?;
            let inside = format!("{dir}/");

            if !path.starts_with(&format!("{dir}/references/")) {
                return None;
            }
            let name = last_segment(path);
            let linked = input.files.iter().any(|(from, text)| {
                from != path && from.starts_with(&inside) && text.contains(name)
            });

            (!linked).then(|| Problem::at(path, 1, "no file of this skill links it"))
        })
        .collect()
}

pub(super) fn problems(input: &Input<'_>) -> Vec<Problem> {
    let mut out = unlinked(input);

    for (path, _) in input.files.iter() {
        if let Some(dir) = skill_dir_of(path)
            && *path == *format!("{dir}/SKILL.md")
            && last_segment(&dir).starts_with("persona-")
        {
            out.extend(persona_rules(input, &dir));
        }
    }

    out
}

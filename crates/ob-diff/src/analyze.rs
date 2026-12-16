//! Tags the noise in each file: whole-file noise first (generated, rename, mode), then block by block,
//! then the kinds that need the whole diff to be proven (renames, threaded edits, mirrors, repeated files).

use std::collections::{HashMap, HashSet};

use crate::error::DiffError;
use crate::js::trim;
use crate::lexer::{self, Lang, is_directive};
use crate::patterns::{Patterns, patterns};
use crate::rules::{
    is_docs_file, is_mirror_file, mirror_keys_in, modifiers_only, normalize_key, rename_pairs,
    threaded_key,
};
use crate::types::{
    AnalyzedFile, AnalyzedHunk, Change, DiffLine, FileDiff, FileFacts, FileStatus, FocusOptions,
    Hunk, LineKind, Noise, Part, Token, TokenSet, changes,
};

/// A line must be at least this long, normalised, to count as moved: `}` and `return;` appear everywhere.
const MOVED_MIN_KEY: usize = 16;

/// A move hides only a run of this many such lines: one relocated guard clause must stay visible.
const MOVED_MIN_LINES: usize = 3;

type Pool = HashMap<String, usize>;

/// Tags the noise in each file.
pub fn analyze(files: &[FileDiff], options: &FocusOptions) -> Result<Vec<AnalyzedFile>, DiffError> {
    let pred = patterns()?;
    let mut analyzed = analyze_files(pred, files, options);
    cross_block(pred, &mut analyzed, &options.keep);

    Ok(group_repeats(analyzed, &options.keep))
}

fn analyze_files(pred: &Patterns, files: &[FileDiff], options: &FocusOptions) -> Vec<AnalyzedFile> {
    let keep = &options.keep;

    files
        .iter()
        .map(|file| {
            let lang = lexer::lang_of(&file.path);
            let unless_kept = |kind: Noise| {
                if keep.contains(&kind) {
                    None
                } else {
                    Some(kind)
                }
            };
            let plain =
                |noise: Option<Noise>, hunks: Vec<AnalyzedHunk>| to_analyzed(file, noise, hunks);
            let no_pools = || {
                analyze_all(
                    pred,
                    file,
                    lang,
                    &Pool::new(),
                    &Pool::new(),
                    keep,
                    None,
                    false,
                )
            };

            if !file.binary && lexer::is_generated(pred, file, &options.generated) {
                return plain(unless_kept(Noise::Generated), no_pools());
            }

            if file.status == FileStatus::Added
                && !file.binary
                && lexer::is_test_file(pred, &file.path)
            {
                return plain(unless_kept(Noise::Tests), no_pools());
            }

            if !file.binary && is_docs_file(&file.path) {
                return plain(unless_kept(Noise::Docs), no_pools());
            }

            if file.hunks.is_empty() && !file.binary {
                if file.status == FileStatus::Renamed && !file.mode_change {
                    return plain(unless_kept(Noise::Renamed), Vec::new());
                }

                if file.mode_change {
                    return plain(unless_kept(Noise::Mode), Vec::new());
                }
            }
            let mut removed_pool = Pool::new();
            let mut added_pool = Pool::new();

            for line in file.hunks.iter().flat_map(|handle| &handle.lines) {
                if line.kind != LineKind::Context && !trim(&line.text).is_empty() {
                    let pool = if line.kind == LineKind::Removed {
                        &mut removed_pool
                    } else {
                        &mut added_pool
                    };
                    *pool
                        .entry(lexer::line_key(pred, &line.text, lang))
                        .or_insert(0) += 1;
                }
            }

            plain(
                None,
                analyze_all(
                    pred,
                    file,
                    lang,
                    &removed_pool,
                    &added_pool,
                    keep,
                    options.facts.get(&file.path),
                    options.hide_imports,
                ),
            )
        })
        .collect()
}

fn to_analyzed(file: &FileDiff, noise: Option<Noise>, hunks: Vec<AnalyzedHunk>) -> AnalyzedFile {
    AnalyzedFile {
        path: file.path.clone(),
        old_path: file.old_path.clone(),
        status: file.status,
        similarity: file.similarity,
        mode_change: file.mode_change,
        binary: file.binary,
        noise,
        same_as: None,
        repeats: Vec::new(),
        hunks,
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "forwards the per-file context to analyze_hunk, which takes the same list"
)]
fn analyze_all(
    pred: &Patterns,
    file: &FileDiff,
    lang: &Lang,
    removed_pool: &Pool,
    added_pool: &Pool,
    keep: &HashSet<Noise>,
    facts: Option<&FileFacts>,
    hide_imports: bool,
) -> Vec<AnalyzedHunk> {
    file.hunks
        .iter()
        .map(|handle| {
            analyze_hunk(
                pred,
                file,
                handle,
                lang,
                removed_pool,
                added_pool,
                keep,
                facts,
                hide_imports,
            )
        })
        .collect()
}

fn texts(lines: &[&DiffLine]) -> Vec<String> {
    lines.iter().map(|line| line.text.clone()).collect()
}

fn tokens_for(facts: &FileFacts, gone: &[&DiffLine], came: &[&DiffLine], paired: bool) -> TokenSet {
    let pick = |lines: &[&DiffLine], map: &Option<HashMap<usize, Vec<Token>>>| -> Vec<Token> {
        lines
            .iter()
            .flat_map(|line| {
                map.as_ref()
                    .and_then(|msg| msg.get(&line.no))
                    .cloned()
                    .unwrap_or_default()
            })
            .collect()
    };

    TokenSet {
        removed: pick(gone, &facts.old_tokens),
        added: pick(came, &facts.new_tokens),
        paired,
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "a direct port of analyzeHunk; every argument is a distinct input of the step"
)]
#[expect(
    clippy::too_many_lines,
    reason = "one pass over a hunk, kept in the order of the original so the two stay comparable"
)]
fn analyze_hunk(
    pred: &Patterns,
    file: &FileDiff,
    hunk: &Hunk,
    lang: &Lang,
    removed_pool: &Pool,
    added_pool: &Pool,
    keep: &HashSet<Noise>,
    facts: Option<&FileFacts>,
    hide_imports: bool,
) -> AnalyzedHunk {
    let mut parts: Vec<Part> = Vec::new();
    let mut seen: Vec<String> = Vec::new(); // the new-side lines before the current part, for imports inside braces
    let lines = &hunk.lines;
    let mut idx = 0;

    while idx < lines.len() {
        if lines
            .get(idx)
            .is_some_and(|line| line.kind == LineKind::Context)
        {
            let mut ctx = Vec::new();

            while let Some(line) = lines.get(idx).filter(|line| line.kind == LineKind::Context) {
                ctx.push(line.text.clone());
                idx += 1;
            }
            seen.extend(ctx.iter().cloned());
            parts.push(Part::Context(ctx));
            continue;
        }
        let mut removed_lines: Vec<&DiffLine> = Vec::new();
        let mut added_lines: Vec<&DiffLine> = Vec::new();

        while let Some(line) = lines.get(idx).filter(|line| line.kind != LineKind::Context) {
            if line.kind == LineKind::Removed {
                removed_lines.push(line);
            } else {
                added_lines.push(line);
            }
            idx += 1;
        }
        let removed = texts(&removed_lines);
        let added = texts(&added_lines);
        let mut change = Change {
            removed: removed.clone(),
            added: added.clone(),
            ..Change::default()
        };
        let whole_file = matches!(file.status, FileStatus::Added | FileStatus::Deleted);
        let next = lines.get(idx).map_or("", |line| line.text.as_str());
        let mut noise = if whole_file {
            None
        } else {
            facts
                .and_then(|func| facts_verdict(pred, func, &removed_lines, &added_lines))
                .or_else(|| {
                    classify(
                        pred,
                        &removed,
                        &added,
                        next,
                        &seen,
                        lang,
                        removed_pool,
                        added_pool,
                        facts.is_none(),
                    )
                })
        };
        let paired = !removed_lines.is_empty() && !added_lines.is_empty();

        if let Some(func) = facts
            .filter(|func| func.old_tokens.is_some() && func.new_tokens.is_some() && !whole_file)
        {
            let set = tokens_for(func, &removed_lines, &added_lines, paired);

            if noise.is_none() && modifiers_only(&set.removed, &set.added) {
                noise = Some(Noise::Modifiers);
            }
            change.tokens = Some(set);
        }

        if hide_imports && !whole_file && lang.imports.is_some() {
            let removed_imports = lexer::import_lines(pred, &removed, &seen, lang);
            let added_imports = lexer::import_lines(pred, &added, &seen, lang);

            if noise == Some(Noise::Imports)
                || (noise.is_none() && (!removed_imports.is_empty() || !added_imports.is_empty()))
            {
                // keep only what is not an import; with nothing left the whole block is silent
                let rest_removed: Vec<&DiffLine> = removed_lines
                    .iter()
                    .enumerate()
                    .filter(|(num, _)| !removed_imports.contains(num))
                    .map(|(_, line)| *line)
                    .collect();
                let rest_added: Vec<&DiffLine> = added_lines
                    .iter()
                    .enumerate()
                    .filter(|(num, _)| !added_imports.contains(num))
                    .map(|(_, line)| *line)
                    .collect();
                let left: Vec<String> = texts(&rest_removed)
                    .into_iter()
                    .chain(texts(&rest_added))
                    .collect();

                if lexer::non_blank(&left).is_empty() {
                    change.noise = Some(Noise::Imports);
                    change.silent = true;
                    parts.push(Part::Change(change));
                    seen.extend(added);
                    continue;
                }

                if noise.is_none() {
                    change.removed = texts(&rest_removed);
                    change.added = texts(&rest_added);

                    if let Some(func) = facts {
                        trim_layout(&mut change, &rest_removed, &rest_added, func);
                    }

                    // the tokens follow the lines that stay, so the cross-block rules never see an import
                    if let Some(func) = facts.filter(|_| change.tokens.is_some()) {
                        change.tokens = Some(tokens_for(func, &rest_removed, &rest_added, paired));
                    }
                    parts.push(Part::Change(change));
                    seen.extend(added);
                    continue;
                }
            }
        }

        if let Some(num) = noise.filter(|num| !keep.contains(num)) {
            change.noise = Some(num);
        } else if noise.is_none()
            && let Some(func) = facts.filter(|_| !whole_file)
        {
            trim_layout(&mut change, &removed_lines, &added_lines, func);
        }
        parts.push(Part::Change(change));
        seen.extend(added);
    }

    AnalyzedHunk {
        header: hunk.header.clone(),
        parts,
    }
}

/// Drops from a signal block the lines the syntax-aware differ did not report: they only changed in layout.
fn trim_layout(change: &mut Change, removed: &[&DiffLine], added: &[&DiffLine], facts: &FileFacts) {
    let keep_removed: Vec<&DiffLine> = removed
        .iter()
        .filter(|line| facts.old_changed.contains(&line.no))
        .copied()
        .collect();
    let keep_added: Vec<&DiffLine> = added
        .iter()
        .filter(|line| facts.new_changed.contains(&line.no))
        .copied()
        .collect();
    let dropped = removed.len() - keep_removed.len() + (added.len() - keep_added.len());

    if dropped == 0 || (keep_removed.is_empty() && keep_added.is_empty()) {
        return;
    }
    change.removed = texts(&keep_removed);
    change.added = texts(&keep_added);
    change.layout = dropped;
}

/// The syntax-aware differ's verdict on a block: no line of it reported as changed means only layout moved,
/// and changed lines that are all comments (and not tool directives) are a comment edit. Else `None`.
fn facts_verdict(
    pred: &Patterns,
    facts: &FileFacts,
    removed: &[&DiffLine],
    added: &[&DiffLine],
) -> Option<Noise> {
    let changed_removed: Vec<&&DiffLine> = removed
        .iter()
        .filter(|line| facts.old_changed.contains(&line.no))
        .collect();
    let changed_added: Vec<&&DiffLine> = added
        .iter()
        .filter(|line| facts.new_changed.contains(&line.no))
        .collect();

    if changed_removed.is_empty() && changed_added.is_empty() {
        return Some(Noise::Format);
    }
    let comments = changed_removed
        .iter()
        .all(|line| facts.old_comment.contains(&line.no))
        && changed_added
            .iter()
            .all(|line| facts.new_comment.contains(&line.no));

    if comments
        && !changed_removed
            .iter()
            .chain(&changed_added)
            .any(|line| is_directive(pred, trim(&line.text)))
    {
        return Some(Noise::Comments);
    }

    None
}

/// With `lex_comments` off the syntax-aware differ owns the comment call, so the lexer's guess at it is skipped.
#[expect(
    clippy::too_many_arguments,
    reason = "a direct port of classify; every argument is a distinct input of the step"
)]
fn classify(
    pred: &Patterns,
    removed: &[String],
    added: &[String],
    next: &str,
    before: &[String],
    lang: &Lang,
    removed_pool: &Pool,
    added_pool: &Pool,
    lex_comments: bool,
) -> Option<Noise> {
    if lexer::format_only(pred, removed, added, next, lang) {
        return Some(Noise::Format);
    }
    let both: Vec<String> = removed.iter().chain(added).cloned().collect();

    if lexer::only_imports(pred, &both, before, lang) {
        return Some(Noise::Imports);
    }

    // every non-blank line must keep its count across the file, so a short changed line is never hidden with a moved one
    let real = lexer::non_blank(&both);
    let keys: Vec<String> = real
        .iter()
        .map(|line| lexer::line_key(pred, line, lang))
        .collect();
    let moved = !keys.is_empty()
        && keys.iter().all(|key_k| {
            removed_pool.get(key_k).copied().unwrap_or(0)
                == added_pool.get(key_k).copied().unwrap_or(0)
        });

    if moved
        && keys
            .iter()
            .filter(|key_k| key_k.chars().count() >= MOVED_MIN_KEY)
            .count()
            >= MOVED_MIN_LINES
    {
        return Some(Noise::Moved);
    }

    if lex_comments && lexer::only_comments(pred, &real, before, lang) {
        return Some(Noise::Comments);
    }

    None
}

const RENAME_MIN_USES: usize = 3;
const THREADED_MIN: usize = 3;

type At = (usize, usize, usize);

fn change_at(files: &[AnalyzedFile], (func, handle, pred): At) -> Option<&Change> {
    match files.get(func)?.hunks.get(handle)?.parts.get(pred)? {
        Part::Change(ch) => Some(ch),
        Part::Context(_) => None,
    }
}

fn change_at_mut(files: &mut [AnalyzedFile], (func, handle, pred): At) -> Option<&mut Change> {
    match files
        .get_mut(func)?
        .hunks
        .get_mut(handle)?
        .parts
        .get_mut(pred)?
    {
        Part::Change(ch) => Some(ch),
        Part::Context(_) => None,
    }
}

/// Marks a block as noise unless the user asked to keep that kind.
fn hide_block(ch: &mut Change, kind: Noise, note: String, keep: &HashSet<Noise>) {
    if keep.contains(&kind) {
        return;
    }
    ch.noise = Some(kind);
    ch.note = Some(note);
}

/// Where every signal block that carries difftastic tokens sits.
fn token_blocks(files: &[AnalyzedFile]) -> Vec<At> {
    let mut at = Vec::new();

    for (fi, func) in files.iter().enumerate() {
        if func.noise.is_some() || func.status != FileStatus::Modified {
            continue;
        }

        for (hi, handle) in func.hunks.iter().enumerate() {
            for (pi, pred) in handle.parts.iter().enumerate() {
                if matches!(pred, Part::Change(ch) if ch.noise.is_none() && ch.tokens.is_some()) {
                    at.push((fi, hi, pi));
                }
            }
        }
    }

    at
}

/// Marks the kinds that need the whole diff to be proven, from difftastic's changed tokens.
#[expect(
    clippy::too_many_lines,
    reason = "one pass in the order of the original, so the two stay comparable"
)]
fn cross_block(pred: &Patterns, files: &mut [AnalyzedFile], keep: &HashSet<Noise>) {
    let blocks = token_blocks(files);

    if blocks.is_empty() {
        return;
    }
    let tokens_of =
        |files: &[AnalyzedFile], at: At| change_at(files, at).and_then(|ch| ch.tokens.clone());
    let all_tokens: Vec<(At, TokenSet)> = blocks
        .iter()
        .filter_map(|at| tokens_of(files, *at).map(|ticket| (*at, ticket)))
        .collect();
    let added_text: HashSet<&str> = all_tokens
        .iter()
        .flat_map(|(_, ticket)| ticket.added.iter().map(|item| item.text.as_str()))
        .collect();
    let removed_text: HashSet<&str> = all_tokens
        .iter()
        .flat_map(|(_, ticket)| ticket.removed.iter().map(|item| item.text.as_str()))
        .collect();
    let mut uses: HashMap<&str, usize> = HashMap::new();
    let mut target: HashMap<&str, HashSet<&str>> = HashMap::new();
    let mut source: HashMap<&str, HashSet<&str>> = HashMap::new();
    let mut pairs_of: Vec<(At, Vec<(String, String)>)> = Vec::new();

    for (at, ticket) in &all_tokens {
        let Some(pairs) = rename_pairs(&ticket.removed, &ticket.added) else {
            continue;
        };

        for tok in &ticket.removed {
            *uses.entry(tok.text.as_str()).or_insert(0) += 1;
        }
        pairs_of.push((*at, pairs));
    }

    for (_, pairs) in &pairs_of {
        for (from, to) in pairs {
            target.entry(from.as_str()).or_default().insert(to.as_str());
            source.entry(to.as_str()).or_default().insert(from.as_str());
        }
    }
    let valid = |from: &str, to: &str| {
        target.get(from).is_some_and(|state| state.len() == 1)
            && source.get(to).is_some_and(|state| state.len() == 1)
            && !added_text.contains(from)
            && !removed_text.contains(to)
            && uses.get(from).copied().unwrap_or(0) >= RENAME_MIN_USES
    };
    let hides: Vec<(At, String)> = pairs_of
        .iter()
        .filter(|(_, pairs)| pairs.iter().all(|(from, to)| valid(from, to)))
        .map(|(at, pairs)| {
            (
                *at,
                pairs
                    .iter()
                    .map(|(from, to)| format!("{from}\u{2192}{to}"))
                    .collect::<Vec<_>>()
                    .join(" "),
            )
        })
        .collect();

    for (at, note) in hides {
        if let Some(ch) = change_at_mut(files, at) {
            hide_block(ch, Noise::Identifiers, note, keep);
        }
    }
    let mut threaded: Vec<(String, Vec<At>)> = Vec::new();

    for (at, ticket) in &all_tokens {
        if change_at(files, *at).is_none_or(|ch| ch.noise.is_some()) {
            continue;
        }

        if let Some(key) = threaded_key(&ticket.removed, &ticket.added, ticket.paired) {
            match threaded.iter_mut().find(|(key_k, _)| *key_k == key) {
                Some((_, group)) => group.push(*at),
                None => threaded.push((key, vec![*at])),
            }
        }
    }

    for (key, group) in threaded {
        if group.len() >= THREADED_MIN {
            for at in group.into_iter().skip(1) {
                if let Some(ch) = change_at_mut(files, at) {
                    hide_block(ch, Noise::Threaded, format!("{key} (as above)"), keep);
                }
            }
        }
    }
    let elsewhere: HashSet<String> = files
        .iter()
        .filter(|func| func.noise.is_none() && !is_mirror_file(&func.path))
        .flat_map(changes)
        .filter_map(|ch| ch.tokens.as_ref())
        .flat_map(|ticket| ticket.removed.iter().chain(&ticket.added))
        .map(|ticket| normalize_key(&ticket.text))
        .collect();

    for func in files
        .iter_mut()
        .filter(|func| func.noise.is_none() && is_mirror_file(&func.path))
    {
        for ch in func
            .hunks
            .iter_mut()
            .flat_map(|handle| handle.parts.iter_mut())
            .filter_map(|pred| {
                if let Part::Change(ch) = pred {
                    Some(ch)
                } else {
                    None
                }
            })
        {
            let keys = ch
                .tokens
                .as_ref()
                .filter(|_| ch.noise.is_none())
                .and_then(|ticket| {
                    mirror_keys_in(
                        pred,
                        &ticket
                            .removed
                            .iter()
                            .chain(&ticket.added)
                            .cloned()
                            .collect::<Vec<_>>(),
                    )
                });

            if let Some(keys) = keys.filter(|ks| {
                ks.iter()
                    .all(|key_k| key_k.chars().count() >= 3 && elsewhere.contains(key_k))
            }) {
                hide_block(
                    ch,
                    Noise::Mirrors,
                    keys.iter().take(3).cloned().collect::<Vec<_>>().join(" "),
                    keep,
                );
            }
        }
    }
}

/// Files that carry the same edit, line for line, as a file above show it once; this many make a group.
const MIN_REPEATS: usize = 3;

type Signature = Vec<(Vec<String>, Vec<String>)>;

/// The edit a modified file carries; `None` when it has none worth comparing.
fn signature(func: &AnalyzedFile) -> Option<Signature> {
    if func.noise.is_some()
        || func.status != FileStatus::Modified
        || func.binary
        || func.mode_change
    {
        return None;
    }
    let sig: Signature = changes(func)
        .filter(|ch| ch.noise.is_none())
        .map(|ch| {
            (
                ch.removed
                    .iter()
                    .map(|line| trim(line).to_owned())
                    .collect(),
                ch.added.iter().map(|line| trim(line).to_owned()).collect(),
            )
        })
        .collect();

    if sig.is_empty() { None } else { Some(sig) }
}

fn group_repeats(files: Vec<AnalyzedFile>, keep: &HashSet<Noise>) -> Vec<AnalyzedFile> {
    if keep.contains(&Noise::Repeated) {
        return files;
    }
    let mut groups: Vec<(Signature, Vec<usize>)> = Vec::new();

    for (idx, func) in files.iter().enumerate() {
        if let Some(sig) = signature(func) {
            match groups.iter_mut().find(|(state, _)| *state == sig) {
                Some((_, members)) => members.push(idx),
                None => groups.push((sig, vec![idx])),
            }
        }
    }
    let mut head_of: HashMap<usize, usize> = HashMap::new();
    let mut others_of: HashMap<usize, Vec<usize>> = HashMap::new();

    for (_, members) in groups.iter().filter(|(_, msg)| msg.len() >= MIN_REPEATS) {
        let Some((first, rest)) = members.split_first() else {
            continue;
        };

        others_of.insert(*first, rest.to_vec());

        for result in rest {
            head_of.insert(*result, *first);
        }
    }
    let paths: Vec<String> = files.iter().map(|func| func.path.clone()).collect();

    files
        .into_iter()
        .enumerate()
        .map(|(idx, mut func)| {
            if let Some(head) = head_of.get(&idx) {
                func.noise = Some(Noise::Repeated);
                func.same_as = paths.get(*head).cloned();
            } else if let Some(others) = others_of.get(&idx) {
                func.repeats = others
                    .iter()
                    .filter_map(|opts| paths.get(*opts).cloned())
                    .collect();
            }

            func
        })
        .collect()
}

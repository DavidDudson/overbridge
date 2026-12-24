//! Tags the noise in each file: whole-file noise first (generated, rename, mode), then block by block,
//! then the kinds that need the whole diff to be proven (renames, threaded edits, mirrors, repeated files).

use std::collections::{HashMap, HashSet};

use crate::error::DiffError;
use crate::facts::{Facts, facts_of};
use crate::js::trim;
use crate::lexer::{self, Lang, is_directive};
use crate::patterns::{Patterns, patterns};
use crate::rules::{
    changes_instructions, is_docs_file, is_mirror_file, mirror_keys_in, modifiers_only,
    normalize_key, rename_pairs, threaded_key, touches_instructions,
};
use crate::syntax::{Syntax, syntax_of};
use crate::types::{
    AnalyzedFile, AnalyzedHunk, Change, DiffLine, FileDiff, FileStatus, FocusOptions, Hunk,
    LineKind, Noise, Part, Token, TokenSet, changes,
};

/// A line must be at least this long, normalised, to count as moved: `}` and `return;` appear everywhere.
const MOVED_MIN_KEY: usize = 16;

/// A move hides only a run of this many such lines: one relocated guard clause must stay visible.
const MOVED_MIN_LINES: usize = 3;

type Pool = HashMap<String, usize>;

/// Tags the noise in each file.
///
/// # Errors
///
/// Returns [`DiffError::Pattern`] when a built-in pattern fails to compile.
pub fn analyze(files: &[FileDiff], options: &FocusOptions) -> Result<Vec<AnalyzedFile>, DiffError> {
    let pred = patterns()?;
    let mut analyzed = analyze_files(pred, files, options);
    cross_block(pred, &mut analyzed, &options.keep);

    Ok(group_repeats(analyzed, &options.keep))
}

fn analyze_files(pred: &Patterns, files: &[FileDiff], options: &FocusOptions) -> Vec<AnalyzedFile> {
    let keep = &options.keep;
    let every_kind = HashSet::from(Noise::ALL);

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
            let empty = Pool::new();
            let no_pools = || {
                analyze_hunks(&Scope {
                    pred,
                    file,
                    lang,
                    removed_pool: &empty,
                    added_pool: &empty,
                    keep,
                    syntax: None,
                    facts: None,
                    hide_imports: false,
                })
            };

            // decided before any rule, so a new rule cannot hide an instruction file
            if touches_instructions(&file.path, &file.old_path) {
                return plain(
                    None,
                    analyze_hunks(&Scope {
                        pred,
                        file,
                        lang,
                        removed_pool: &empty,
                        added_pool: &empty,
                        keep: &every_kind,
                        syntax: None,
                        facts: None,
                        hide_imports: false,
                    }),
                );
            }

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
                if line.kind == LineKind::Context || trim(&line.text).is_empty() {
                    continue;
                }
                let pool = if line.kind == LineKind::Removed {
                    &mut removed_pool
                } else {
                    &mut added_pool
                };
                let slot = pool
                    .entry(lexer::line_key(pred, &line.text, lang))
                    .or_insert(0);
                *slot = usize::saturating_add(*slot, 1);
            }

            plain(
                None,
                analyze_hunks(&Scope {
                    pred,
                    file,
                    lang,
                    removed_pool: &removed_pool,
                    added_pool: &added_pool,
                    keep,
                    syntax: syntax_of(&file.path),
                    facts: None,
                    hide_imports: options.hide_imports,
                }),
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
        notes: file.notes.clone(),
        binary: file.binary,
        noise,
        same_as: None,
        repeats: Vec::new(),
        hunks,
    }
}

/// What a hunk is analyzed against: its file, the language, the pools of line keys and the hunk's token facts.
#[derive(Clone, Copy)]
struct Scope<'a> {
    pred: &'a Patterns,
    file: &'a FileDiff,
    lang: &'a Lang,
    removed_pool: &'a Pool,
    added_pool: &'a Pool,
    keep: &'a HashSet<Noise>,
    /// The grammar to lex with, when the file's noise is to be judged and its language is known.
    syntax: Option<Syntax>,
    facts: Option<&'a Facts>,
    hide_imports: bool,
}

impl Scope<'_> {
    /// An added or deleted file: every line is new or gone, so no line-level noise applies.
    const fn whole_file(&self) -> bool {
        matches!(self.file.status, FileStatus::Added | FileStatus::Deleted)
    }
}

fn analyze_hunks(scope: &Scope<'_>) -> Vec<AnalyzedHunk> {
    scope
        .file
        .hunks
        .iter()
        .map(|handle| {
            let facts = scope.syntax.and_then(|syntax| facts_of(syntax, handle));
            let scope = Scope {
                facts: facts.as_ref(),
                ..*scope
            };

            analyze_hunk(&scope, handle)
        })
        .collect()
}

fn texts(lines: &[&DiffLine]) -> Vec<String> {
    lines.iter().map(|line| line.text.clone()).collect()
}

fn tokens_for(facts: &Facts, gone: &[&DiffLine], came: &[&DiffLine], paired: bool) -> TokenSet {
    let pick = |lines: &[&DiffLine], map: &HashMap<usize, Vec<Token>>| -> Vec<Token> {
        lines
            .iter()
            .flat_map(|line| map.get(&line.no).cloned().unwrap_or_default())
            .collect()
    };

    TokenSet {
        removed: pick(gone, &facts.old_tokens),
        added: pick(came, &facts.new_tokens),
        paired,
    }
}

/// One run of changed lines between two stretches of context.
struct Block<'a> {
    removed_lines: Vec<&'a DiffLine>,
    added_lines: Vec<&'a DiffLine>,
    removed: Vec<String>,
    added: Vec<String>,
}

impl<'a> Block<'a> {
    /// The run that starts at `start`, and the index just past it.
    fn take(lines: &'a [DiffLine], start: usize) -> (Self, usize) {
        let mut idx = start;
        let mut removed_lines: Vec<&DiffLine> = Vec::new();
        let mut added_lines: Vec<&DiffLine> = Vec::new();

        while let Some(line) = lines.get(idx).filter(|line| line.kind != LineKind::Context) {
            if line.kind == LineKind::Removed {
                removed_lines.push(line);
            } else {
                added_lines.push(line);
            }
            idx = idx.saturating_add(1);
        }
        let block = Self {
            removed: texts(&removed_lines),
            added: texts(&added_lines),
            removed_lines,
            added_lines,
        };

        (block, idx)
    }

    const fn paired(&self) -> bool {
        !self.removed_lines.is_empty() && !self.added_lines.is_empty()
    }
}

fn analyze_hunk(scope: &Scope<'_>, hunk: &Hunk) -> AnalyzedHunk {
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
                idx = idx.saturating_add(1);
            }
            seen.extend(ctx.iter().cloned());
            parts.push(Part::Context(ctx));
            continue;
        }
        let (block, end) = Block::take(lines, idx);
        idx = end;
        let next = lines.get(idx).map_or("", |line| line.text.as_str());

        parts.push(Part::Change(analyze_change(scope, &block, next, &seen)));
        seen.extend(block.added);
    }

    AnalyzedHunk {
        header: hunk.header.clone(),
        parts,
    }
}

/// The noise verdict of one block, first from the token facts, then from the line patterns.
fn block_noise(scope: &Scope<'_>, block: &Block<'_>, next: &str, seen: &[String]) -> Option<Noise> {
    scope
        .facts
        .and_then(|func| facts_verdict(scope.pred, func, &block.removed_lines, &block.added_lines))
        .or_else(|| classify(scope, block, next, seen))
}

/// Attach the changed tokens to `change`; a block that only changed modifiers gets that noise when it has none.
fn attach_tokens(
    scope: &Scope<'_>,
    block: &Block<'_>,
    change: &mut Change,
    noise: Option<Noise>,
) -> Option<Noise> {
    let Some(func) = scope.facts.filter(|_| !scope.whole_file()) else {
        return noise;
    };
    let set = tokens_for(
        func,
        &block.removed_lines,
        &block.added_lines,
        block.paired(),
    );
    let modifiers = noise.is_none() && modifiers_only(&set.removed, &set.added);

    change.tokens = Some(set);

    if modifiers {
        Some(Noise::Modifiers)
    } else {
        noise
    }
}

/// The verdict on one block of changes.
fn analyze_change(scope: &Scope<'_>, block: &Block<'_>, next: &str, seen: &[String]) -> Change {
    let mut change = Change {
        removed: block.removed.clone(),
        added: block.added.clone(),
        ..Change::default()
    };
    let whole_file = scope.whole_file();
    let noise = if whole_file {
        None
    } else {
        block_noise(scope, block, next, seen)
    };
    let noise = attach_tokens(scope, block, &mut change, noise);

    if scope.hide_imports
        && !whole_file
        && scope.lang.imports.is_some()
        && drop_imports(scope, block, seen, noise, &mut change)
    {
        return change;
    }

    if let Some(num) = noise.filter(|num| !scope.keep.contains(num)) {
        change.noise = Some(num);
    } else if noise.is_none()
        && !scope.keep.contains(&Noise::Format)
        && let Some(func) = scope.facts.filter(|_| !whole_file)
    {
        trim_layout(&mut change, &block.removed_lines, &block.added_lines, func);
    }

    change
}

fn without<'a>(lines: &[&'a DiffLine], hidden: impl Fn(usize) -> bool) -> Vec<&'a DiffLine> {
    lines
        .iter()
        .enumerate()
        .filter(|(num, _)| !hidden(*num))
        .map(|(_, line)| *line)
        .collect()
}

/// Narrow `change` to the lines that are not imports; the tokens follow, so the cross-block rules never see an import.
fn keep_non_imports(
    scope: &Scope<'_>,
    change: &mut Change,
    rest_removed: &[&DiffLine],
    rest_added: &[&DiffLine],
    paired: bool,
) {
    change.removed = texts(rest_removed);
    change.added = texts(rest_added);

    if let Some(func) = scope.facts {
        trim_layout(change, rest_removed, rest_added, func);
    }

    if let Some(func) = scope.facts.filter(|_| change.tokens.is_some()) {
        change.tokens = Some(tokens_for(func, rest_removed, rest_added, paired));
    }
}

/// Keeps only what is not an import; with nothing left the whole block is silent. `true` when that settled the block.
fn drop_imports(
    scope: &Scope<'_>,
    block: &Block<'_>,
    seen: &[String],
    noise: Option<Noise>,
    change: &mut Change,
) -> bool {
    let removed_imports = lexer::import_lines(scope.pred, &block.removed, seen, scope.lang);
    let added_imports = lexer::import_lines(scope.pred, &block.added, seen, scope.lang);

    if noise != Some(Noise::Imports)
        && (noise.is_some() || (removed_imports.is_empty() && added_imports.is_empty()))
    {
        return false;
    }
    let rest_removed = without(&block.removed_lines, |num| removed_imports.contains(&num));
    let rest_added = without(&block.added_lines, |num| added_imports.contains(&num));
    let left: Vec<String> = texts(&rest_removed)
        .into_iter()
        .chain(texts(&rest_added))
        .collect();

    if lexer::non_blank(&left).is_empty() {
        change.noise = Some(Noise::Imports);
        change.silent = true;

        return true;
    }

    if noise.is_some() {
        return false;
    }
    keep_non_imports(scope, change, &rest_removed, &rest_added, block.paired());

    true
}

/// Drops from a signal block the lines the facts do not report: they only changed in layout.
fn trim_layout(change: &mut Change, removed: &[&DiffLine], added: &[&DiffLine], facts: &Facts) {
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
    let dropped = removed
        .len()
        .saturating_sub(keep_removed.len())
        .saturating_add(added.len().saturating_sub(keep_added.len()));

    if dropped == 0 || (keep_removed.is_empty() && keep_added.is_empty()) {
        return;
    }
    change.removed = texts(&keep_removed);
    change.added = texts(&keep_added);
    change.layout = dropped;
}

/// The token facts' verdict on a block: changed lines that all differ only in comments (and are not tool directives)
/// are a comment edit. Else `None`. Layout is left to [`lexer::format_only`], which knows where a join changes meaning.
fn facts_verdict(
    pred: &Patterns,
    facts: &Facts,
    removed: &[&DiffLine],
    added: &[&DiffLine],
) -> Option<Noise> {
    let changed_removed: Vec<&&DiffLine> = removed
        .iter()
        .filter(|line| facts.old_changed.contains(&line.no) && !trim(&line.text).is_empty())
        .collect();
    let changed_added: Vec<&&DiffLine> = added
        .iter()
        .filter(|line| facts.new_changed.contains(&line.no) && !trim(&line.text).is_empty())
        .collect();

    if changed_removed.is_empty() && changed_added.is_empty() {
        return None;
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

/// With no token facts the line patterns' guess at comments stands; with them the facts own the comment call.
fn classify(scope: &Scope<'_>, block: &Block<'_>, next: &str, before: &[String]) -> Option<Noise> {
    let (pred, lang) = (scope.pred, scope.lang);

    if lexer::format_only(pred, &block.removed, &block.added, next, lang) {
        return Some(Noise::Format);
    }
    let both: Vec<String> = block.removed.iter().chain(&block.added).cloned().collect();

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
            scope.removed_pool.get(key_k).copied().unwrap_or(0)
                == scope.added_pool.get(key_k).copied().unwrap_or(0)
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

    if scope.facts.is_none() && lexer::only_comments(pred, &real, before, lang) {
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

/// Where every signal block that carries changed tokens sits.
fn token_blocks(files: &[AnalyzedFile]) -> Vec<At> {
    let mut at = Vec::new();

    for (fi, func) in files.iter().enumerate() {
        if func.noise.is_some() || func.status != FileStatus::Modified {
            continue;
        }

        for (hi, handle) in func.hunks.iter().enumerate() {
            let hits = handle.parts.iter().enumerate().filter(|(_, pred)| {
                matches!(pred, Part::Change(ch) if ch.noise.is_none() && ch.tokens.is_some())
            });
            at.extend(hits.map(|(pi, _)| (fi, hi, pi)));
        }
    }

    at
}

/// Marks the kinds that need the whole diff to be proven, from the changed tokens.
fn cross_block(pred: &Patterns, files: &mut [AnalyzedFile], keep: &HashSet<Noise>) {
    let blocks = token_blocks(files);

    if blocks.is_empty() {
        return;
    }
    let all_tokens: Vec<(At, TokenSet)> = blocks
        .iter()
        .filter_map(|at| {
            change_at(files, *at)
                .and_then(|ch| ch.tokens.clone())
                .map(|ticket| (*at, ticket))
        })
        .collect();

    hide_renames(files, &all_tokens, keep);
    hide_threaded(files, &all_tokens, keep);
    hide_mirrors(pred, files, keep);
}

/// A block whose removed and added tokens pair up as renames.
struct RenameCandidate<'a> {
    at: At,
    ticket: &'a TokenSet,
    pairs: Vec<(String, String)>,
}

/// How often each name is renamed from and to across the diff, to tell a consistent rename from a coincidence.
struct RenameIndex<'a> {
    uses: HashMap<&'a str, usize>,
    target: HashMap<&'a str, HashSet<&'a str>>,
    source: HashMap<&'a str, HashSet<&'a str>>,
    added_text: HashSet<&'a str>,
    removed_text: HashSet<&'a str>,
}

impl<'a> RenameIndex<'a> {
    fn new(all_tokens: &'a [(At, TokenSet)], candidates: &'a [RenameCandidate<'a>]) -> Self {
        let mut index = Self {
            uses: HashMap::new(),
            target: HashMap::new(),
            source: HashMap::new(),
            added_text: all_tokens
                .iter()
                .flat_map(|(_, ticket)| ticket.added.iter().map(|item| item.text.as_str()))
                .collect(),
            removed_text: all_tokens
                .iter()
                .flat_map(|(_, ticket)| ticket.removed.iter().map(|item| item.text.as_str()))
                .collect(),
        };

        for candidate in candidates {
            for tok in &candidate.ticket.removed {
                let uses = index.uses.entry(tok.text.as_str()).or_insert(0);
                *uses = usize::saturating_add(*uses, 1);
            }

            for (from, to) in &candidate.pairs {
                index
                    .target
                    .entry(from.as_str())
                    .or_default()
                    .insert(to.as_str());
                index
                    .source
                    .entry(to.as_str())
                    .or_default()
                    .insert(from.as_str());
            }
        }

        index
    }

    fn valid(&self, from: &str, to: &str) -> bool {
        self.target.get(from).is_some_and(|state| state.len() == 1)
            && self.source.get(to).is_some_and(|state| state.len() == 1)
            && !self.added_text.contains(from)
            && !self.removed_text.contains(to)
            && self.uses.get(from).copied().unwrap_or(0) >= RENAME_MIN_USES
    }
}

fn rename_note(pairs: &[(String, String)]) -> String {
    pairs
        .iter()
        .map(|(from, to)| format!("{from}\u{2192}{to}"))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Hide the blocks that only rename identifiers, each name consistently.
fn hide_renames(files: &mut [AnalyzedFile], all_tokens: &[(At, TokenSet)], keep: &HashSet<Noise>) {
    let candidates: Vec<RenameCandidate<'_>> = all_tokens
        .iter()
        .filter_map(|(at, ticket)| {
            rename_pairs(&ticket.removed, &ticket.added).map(|pairs| RenameCandidate {
                at: *at,
                ticket,
                pairs,
            })
        })
        .collect();
    let index = RenameIndex::new(all_tokens, &candidates);
    let hides: Vec<(At, String)> = candidates
        .iter()
        .filter(|candidate| {
            candidate
                .pairs
                .iter()
                .all(|(from, to)| index.valid(from, to))
        })
        .map(|candidate| (candidate.at, rename_note(&candidate.pairs)))
        .collect();

    for (at, note) in hides {
        if let Some(ch) = change_at_mut(files, at) {
            hide_block(ch, Noise::Identifiers, note, keep);
        }
    }
}

/// Group the blocks that thread the same edit, by key, in order of first appearance.
fn group_threaded(files: &[AnalyzedFile], all_tokens: &[(At, TokenSet)]) -> Vec<(String, Vec<At>)> {
    let mut threaded: Vec<(String, Vec<At>)> = Vec::new();

    for (at, ticket) in all_tokens {
        if change_at(files, *at).is_none_or(|ch| ch.noise.is_some()) {
            continue;
        }
        let Some(key) = threaded_key(&ticket.removed, &ticket.added, ticket.paired) else {
            continue;
        };

        match threaded.iter_mut().find(|(key_k, _)| *key_k == key) {
            Some((_, group)) => group.push(*at),
            None => threaded.push((key, vec![*at])),
        }
    }

    threaded
}

/// Show each threaded edit once and hide its repeats.
fn hide_threaded(files: &mut [AnalyzedFile], all_tokens: &[(At, TokenSet)], keep: &HashSet<Noise>) {
    let groups = group_threaded(files, all_tokens);

    for (key, group) in groups
        .into_iter()
        .filter(|(_, group)| group.len() >= THREADED_MIN)
    {
        for at in group.into_iter().skip(1) {
            if let Some(ch) = change_at_mut(files, at) {
                hide_block(ch, Noise::Threaded, format!("{key} (as above)"), keep);
            }
        }
    }
}

const fn change_of(part: &mut Part) -> Option<&mut Change> {
    if let Part::Change(ch) = part {
        Some(ch)
    } else {
        None
    }
}

/// The mirror keys of a block, when every one of them also appears in a changed block elsewhere.
fn mirrored_keys(pred: &Patterns, ch: &Change, elsewhere: &HashSet<String>) -> Option<Vec<String>> {
    let ticket = ch.tokens.as_ref().filter(|_| ch.noise.is_none())?;
    let tokens: Vec<Token> = ticket
        .removed
        .iter()
        .chain(&ticket.added)
        .cloned()
        .collect();

    mirror_keys_in(pred, &tokens).filter(|keys| {
        keys.iter()
            .all(|key_k| key_k.chars().count() >= 3 && elsewhere.contains(key_k))
    })
}

/// Hide the blocks of a mirror file whose keys are all changed elsewhere.
fn hide_mirrors(pred: &Patterns, files: &mut [AnalyzedFile], keep: &HashSet<Noise>) {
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
            .filter_map(change_of)
        {
            if let Some(keys) = mirrored_keys(pred, ch, &elsewhere) {
                let note = keys.iter().take(3).cloned().collect::<Vec<_>>().join(" ");

                hide_block(ch, Noise::Mirrors, note, keep);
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
        || changes_instructions(func)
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

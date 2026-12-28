use std::io::Read;

use serde_json::json;

use crate::{Exit, Io};

const TEMPLATE: &str = include_str!("../../../plugin/skills/ship-pr/TEMPLATE.md");
const USAGE: &str =
    "usage: overbridge pr body --check --type <type> (--body <text> | --body-file -)";
const TYPES: &[&str] = &[
    "feat",
    "fix",
    "perf",
    "refactor",
    "dependencies",
    "deps",
    "docs",
    "chore",
    "test",
    "ci",
    "build",
    "style",
    "revert",
];
const HTML: &[&str] = &["<details>", "<summary>", "<br>"];
const MAX_LABEL_WORDS: usize = 3;
const MAX_BULLETS: usize = 3;
const MAX_WORDS: usize = 25;
const CLOSERS: &[&str] = &[
    "close", "closes", "closed", "fix", "fixes", "fixed", "resolve", "resolves", "resolved",
];

struct Line<'body> {
    number: usize,
    text: &'body str,
    fenced: bool,
    folded: bool,
}

impl Line<'_> {
    const fn open(&self) -> bool {
        !self.fenced && !self.folded
    }
}

fn lines(body: &str) -> Vec<Line<'_>> {
    let (mut opened, mut folded) = (None::<&str>, 0_usize);

    body.lines()
        .enumerate()
        .map(|(index, raw)| {
            let text = raw.trim();
            let fence = ["```", "~~~"]
                .into_iter()
                .find(|mark| text.starts_with(mark));
            let receipts = text.starts_with("<!-- receipts");
            let inside = opened.is_some() || fence.is_some();
            opened = match opened {
                Some(mark) if fence == Some(mark) => None,
                Some(mark) => Some(mark),
                None => fence,
            };

            if !inside && (text.starts_with("<details") || receipts && text.contains(":start")) {
                folded = folded.saturating_add(1);
            }
            let line = Line {
                number: index.saturating_add(1),
                text,
                fenced: inside,
                folded: folded > 0,
            };

            if !inside && (text.contains("</details>") || receipts && text.contains(":end")) {
                folded = folded.saturating_sub(1);
            }

            line
        })
        .collect()
}

fn placeholders() -> Vec<&'static str> {
    TEMPLATE
        .match_indices('<')
        .filter_map(|(start, _)| {
            let rest = TEMPLATE.get(start..)?;
            let found = rest.get(..=rest.find('>')?)?;
            let plain = !found.contains('\n')
                && !found.starts_with("</")
                && !found.starts_with("<!")
                && !HTML.contains(&found);

            plain.then_some(found)
        })
        .collect()
}

fn at(line: &Line<'_>, message: &str) -> String {
    format!("line {}: {message}", line.number)
}

fn unfilled(all: &[Line<'_>]) -> Vec<String> {
    let known = placeholders();

    all.iter()
        .filter(|line| !line.fenced)
        .flat_map(|line| {
            known
                .iter()
                .filter(|name| without_code(line.text).contains(*name))
                .map(|name| at(line, &format!("placeholder {name} is left in")))
        })
        .collect()
}

fn is_heading(text: &str) -> bool {
    text.starts_with('#') && text.trim_start_matches('#').starts_with(' ')
}

fn is_checkbox(text: &str) -> bool {
    ["- [ ]", "- [x]", "- [X]", "* [ ]", "* [x]"]
        .iter()
        .any(|mark| text.starts_with(mark))
}

fn is_empty_label(all: &[Line<'_>], index: usize) -> bool {
    let Some(line) = all.get(index) else {
        return false;
    };
    let Some((label, value)) = line.text.split_once(":**") else {
        return false;
    };
    let value = value.trim().trim_end_matches('.').to_ascii_lowercase();
    let alone = all
        .get(index.saturating_add(1))
        .is_none_or(|next| next.text.is_empty());

    label.starts_with("**")
        && (matches!(value.as_str(), "none" | "n/a") || value.is_empty() && alone)
}

fn shape(all: &[Line<'_>]) -> Vec<String> {
    let mut found = Vec::new();

    for (index, line) in all.iter().enumerate().filter(|(_, line)| line.open()) {
        if is_heading(line.text) {
            found.push(at(line, "no headings"));
        }

        if is_checkbox(line.text) {
            found.push(at(line, "no checklists"));
        }

        if is_empty_label(all, index) {
            found.push(at(line, "drop the empty label"));
        }
    }

    found
}

fn core(all: &[Line<'_>]) -> Vec<String> {
    let first = all.iter().find(|line| !line.text.is_empty());

    first
        .is_none_or(|line| {
            line.text.starts_with(['-', '*', '#', '<']) || line.text.starts_with("```")
        })
        .then(|| "the body opens with the why, unlabelled".to_owned())
        .into_iter()
        .collect()
}

fn is_bullet(line: &Line<'_>) -> bool {
    line.open()
        && ["- ", "* ", "+ "]
            .iter()
            .any(|mark| line.text.starts_with(mark))
        && !is_checkbox(line.text)
}

// A dependency upgrade lists every mandatory migration as a bullet.
fn too_many(all: &[Line<'_>], kind: &str) -> Option<String> {
    all.iter()
        .filter(|line| is_bullet(line) && !line.text.starts_with("- **Flag "))
        .nth(MAX_BULLETS)
        .filter(|_| !matches!(kind, "dependencies" | "deps") && dependencies_at(all).is_none())
        .map(|line| at(line, &format!("at most {MAX_BULLETS} bullets")))
}

fn ends_sentence(word: &str) -> bool {
    word.trim_end_matches([')', '"', '\'', '*'])
        .ends_with(['.', '?', '!'])
}

fn longest_sentence(text: &str) -> usize {
    let one_word_code: Vec<&str> = text
        .split('`')
        .enumerate()
        .map(|(index, part)| if index % 2 == 0 { part } else { "code" })
        .collect();

    one_word_code
        .concat()
        .split_whitespace()
        .filter(|word| !matches!(*word, "-" | "*" | "+"))
        .fold((0_usize, 0_usize), |(longest, run), word| {
            let run = run.saturating_add(1);

            (longest.max(run), if ends_sentence(word) { 0 } else { run })
        })
        .0
}

fn is_prose(line: &Line<'_>) -> bool {
    line.open()
        && !line.text.is_empty()
        && !line.text.starts_with(['|', '!', '#', '<'])
        && !is_closing_line(line.text)
}

fn starts_block(line: &Line<'_>) -> bool {
    is_bullet(line) || line.text.starts_with("**")
}

fn joined(lines: &[&Line<'_>]) -> String {
    let text: Vec<&str> = lines.iter().map(|line| line.text).collect();

    text.join(" ")
}

fn long_sentences(all: &[Line<'_>]) -> Vec<String> {
    let why: Vec<&Line<'_>> = all
        .iter()
        .take_while(|line| !starts_block(line) && !line.text.starts_with("<details"))
        .collect();
    let paragraphs = why
        .split(|line| !is_prose(line))
        .filter_map(|paragraph| paragraph.first().map(|line| (*line, joined(paragraph))));
    let bullets = all
        .iter()
        .enumerate()
        .filter(|(_, line)| is_bullet(line))
        .map(|(index, line)| {
            let wrapped = all
                .iter()
                .skip(index.saturating_add(1))
                .take_while(|next| is_prose(next) && !starts_block(next));
            let whole: Vec<&Line<'_>> = std::iter::once(line).chain(wrapped).collect();

            (line, joined(&whole))
        });

    paragraphs
        .chain(bullets)
        .filter_map(|(line, text)| {
            let words = longest_sentence(&text);

            (words > MAX_WORDS).then(|| {
                at(
                    line,
                    &format!("a sentence has {words} words; keep each to {MAX_WORDS}"),
                )
            })
        })
        .collect()
}

fn run_length(text: &str) -> usize {
    text.len()
        .saturating_sub(text.trim_start_matches('`').len())
}

// A code span ends at a backtick run as long as the one that opened it.
fn after_code(text: &str) -> Option<&str> {
    let open = run_length(text);
    let mut rest = text.get(open..)?;

    loop {
        rest = rest.get(rest.find('`')?..)?;
        let run = run_length(rest);
        let after = rest.get(run..)?;

        if run == open {
            return Some(after);
        }
        rest = after;
    }
}

// Code, quoted text and link titles are not the author's sentence. An unclosed one is.
fn own_words(text: &str) -> String {
    let mut words = String::new();
    let mut rest = text;

    while let Some(first) = rest.chars().next() {
        let tail = rest.get(first.len_utf8()..).unwrap_or_default();
        let skipped = match first {
            '`' => after_code(rest),
            '"' => tail.split_once('"').map(|(_, after)| after),
            '[' => tail.split_once(']').map(|(_, after)| after),
            _ => None,
        };
        let literal = if first == '`' {
            run_length(rest)
        } else {
            first.len_utf8()
        };

        rest = skipped.unwrap_or_else(|| {
            words.push_str(rest.get(..literal).unwrap_or_default());
            rest.get(literal..).unwrap_or_default()
        });
    }

    words
}

fn introduces(next: &str) -> bool {
    let numbered = next
        .trim_start_matches(|first: char| first.is_ascii_digit())
        .strip_prefix(". ");

    ["- ", "* ", "+ ", "|", "!", "```", "~~~"]
        .iter()
        .any(|mark| next.starts_with(mark))
        || numbered.is_some_and(|rest| rest.len().saturating_add(2) < next.len())
}

fn after_bold_label(text: &str) -> Option<&str> {
    let (label, after) = text.strip_prefix("**")?.split_once("**")?;

    after
        .strip_prefix(':')
        .or_else(|| label.ends_with(':').then_some(after))
}

// A label of a few words, such as a trailer or a repo's opt-out line.
fn after_plain_label(text: &str) -> Option<&str> {
    let (label, after) = text.split_once(": ")?;
    let short = label.split_whitespace().count() <= MAX_LABEL_WORDS;
    let plain = label
        .chars()
        .all(|letter| letter.is_alphanumeric() || matches!(letter, ' ' | '-'));

    (short && plain && label.starts_with(char::is_uppercase)).then_some(after)
}

fn unlabelled(text: &str) -> &str {
    let item = ["- ", "* ", "+ "]
        .iter()
        .find_map(|mark| text.strip_prefix(mark));

    item.map_or_else(
        || {
            after_bold_label(text)
                .or_else(|| after_plain_label(text))
                .unwrap_or(text)
        },
        |item| after_bold_label(item).unwrap_or(item),
    )
}

// URLs and times have no space after the mark.
fn joins_clauses(text: &str, leads_list: bool) -> bool {
    let words = own_words(unlabelled(text));
    let words = words.trim_end();
    let words = words
        .strip_suffix(':')
        .filter(|_| leads_list)
        .unwrap_or(words);

    words
        .chars()
        .zip(words.chars().skip(1).chain([' ']))
        .any(|(mark, next)| matches!(mark, ':' | ';') && next.is_whitespace())
}

fn is_sentence_text(line: &Line<'_>) -> bool {
    let definition = line.text.starts_with('[') && line.text.contains("]: ");

    is_prose(line) && !line.text.starts_with('>') && !definition && !is_footer(line.text)
}

fn starts_statement(line: &Line<'_>) -> bool {
    starts_block(line) || after_plain_label(line.text).is_some()
}

fn joined_clauses(all: &[Line<'_>]) -> Vec<String> {
    all.iter()
        .enumerate()
        .filter(|(index, line)| {
            let continues = index
                .checked_sub(1)
                .and_then(|before| all.get(before))
                .is_some_and(|before| before.open() && is_sentence_text(before));

            line.open() && is_sentence_text(line) && (starts_statement(line) || !continues)
        })
        .filter(|(index, line)| {
            let mut rest = all.iter().skip(index.saturating_add(1)).peekable();
            let mut whole = vec![*line];
            whole.extend(std::iter::from_fn(|| {
                rest.next_if(|next| is_sentence_text(next) && !starts_statement(next))
            }));
            let next = rest.find(|next| !next.text.is_empty());

            joins_clauses(
                &joined(&whole),
                next.is_some_and(|next| introduces(next.text)),
            )
        })
        .map(|(_, line)| {
            at(
                line,
                "no colon or semicolon inside a sentence; write two sentences",
            )
        })
        .collect()
}

fn labelled(all: &[Line<'_>], label: &str) -> bool {
    all.iter()
        .any(|line| !line.fenced && line.text.starts_with(label))
}

fn dependencies_at(all: &[Line<'_>]) -> Option<usize> {
    all.iter()
        .position(|line| !line.fenced && line.text.starts_with("<summary>Dependencies:"))
}

fn spacing(all: &[Line<'_>], start: usize) -> Vec<String> {
    let blank = |index: usize| all.get(index).is_some_and(|line| line.text.is_empty());
    let end = all
        .iter()
        .enumerate()
        .skip(start)
        .find(|(_, line)| !line.fenced && line.text == "</details>");
    let spaced = blank(start.saturating_add(1))
        && end.is_some_and(|(index, _)| blank(index.saturating_sub(1)));

    all.get(start)
        .filter(|_| !spaced)
        .map(|line| {
            at(
                line,
                "keep a blank line after </summary> and before </details>",
            )
        })
        .into_iter()
        .collect()
}

fn block(all: &[Line<'_>], kind: &str) -> Vec<String> {
    let mut found = Vec::new();
    let dependencies = dependencies_at(all);

    if matches!(kind, "dependencies" | "deps") && dependencies.is_none() {
        found.push("a dependency PR needs the <details> Dependencies block".to_owned());
    }

    if kind != "feat" && labelled(all, "**Flag ") {
        found.push("only a feat PR has a Flag line".to_owned());
    }
    found.extend(
        dependencies
            .into_iter()
            .flat_map(|start| spacing(all, start)),
    );

    found
}

fn without_code(text: &str) -> String {
    text.split('`').step_by(2).collect::<Vec<_>>().join(" ")
}

fn is_reference(word: &str) -> bool {
    let number = word.split_once('#').map(|(_, number)| number);

    word.starts_with("https://")
        || number.is_some_and(|number| number.starts_with(|first: char| first.is_ascii_digit()))
}

fn closes(text: &str, keywords: &[&str]) -> bool {
    let plain = without_code(text);
    let words: Vec<&str> = plain.split_whitespace().collect();

    words.windows(2).any(|pair| match pair {
        [keyword, reference] => {
            let keyword = keyword.trim_end_matches(':').to_ascii_lowercase();

            keywords.contains(&keyword.as_str()) && is_reference(reference)
        }
        _ => false,
    })
}

fn is_closing_line(text: &str) -> bool {
    let mut words = text.split_whitespace();
    let keyword = words
        .next()
        .map(|word| word.trim_end_matches(':').to_ascii_lowercase());
    let known = keyword.is_some_and(|word| word == "refs" || CLOSERS.contains(&word.as_str()));

    known && words.next().is_some_and(is_reference)
}

fn is_footer(text: &str) -> bool {
    text.is_empty()
        || text.starts_with('🤖')
        || text.starts_with("Generated with ")
        || text
            .split_once(": ")
            .is_some_and(|(key, _)| key.to_ascii_lowercase().ends_with("-by"))
        || is_closing_line(text)
}

fn closing(all: &[Line<'_>]) -> Vec<String> {
    let mut found: Vec<String> = all
        .iter()
        .filter(|line| !line.fenced && !is_closing_line(line.text))
        .filter(|line| closes(line.text, CLOSERS))
        .map(|line| {
            at(
                line,
                "a closing keyword goes on a line of its own at the end",
            )
        })
        .collect();
    let late = all
        .iter()
        .skip_while(|line| line.fenced || !is_closing_line(line.text))
        .find(|line| !is_footer(line.text));

    found.extend(late.map(|line| at(line, "nothing but the footer follows the closing line")));

    found
}

fn problems(body: &str, kind: &str) -> Vec<String> {
    let all = lines(body);

    [
        unfilled(&all),
        shape(&all),
        core(&all),
        too_many(&all, kind).into_iter().collect(),
        long_sentences(&all),
        joined_clauses(&all),
        block(&all, kind),
        closing(&all),
    ]
    .concat()
}

struct Asked<'args> {
    kind: &'args str,
    body: &'args str,
    from_stdin: bool,
}

fn parse<'args>(args: &[&'args str]) -> Option<Asked<'args>> {
    let mut words = args.iter().copied();
    let (mut check, mut kind, mut body, mut file) = (false, None, None, None);

    while let Some(word) = words.next() {
        match word {
            "--check" => check = true,
            "--type" => kind = Some(words.next()?),
            "--body" => body = Some(words.next()?),
            "--body-file" => file = Some(words.next()?),
            _ => return None,
        }
    }
    let kind = kind.filter(|kind| check && TYPES.contains(kind))?;

    match (body, file) {
        (Some(body), None) => Some(Asked {
            kind,
            body,
            from_stdin: false,
        }),
        (None, Some("-")) => Some(Asked {
            kind,
            body: "",
            from_stdin: true,
        }),
        _ => None,
    }
}

pub(crate) fn run(args: &[&str], stdin: &mut dyn Read, io: &mut Io<'_>) -> Exit {
    let Some(asked) = parse(args) else {
        writeln!(io.err, "overbridge: {USAGE}").unwrap_or_default();

        return Exit::Code(1);
    };
    let mut piped = String::new();

    if asked.from_stdin && stdin.read_to_string(&mut piped).is_err() {
        writeln!(io.err, "overbridge: cannot read stdin").unwrap_or_default();

        return Exit::Code(1);
    }
    let body = if asked.from_stdin {
        piped.as_str()
    } else {
        asked.body
    };
    let found = problems(body, asked.kind);
    let out = json!({ "ok": found.is_empty(), "problems": found });
    writeln!(io.out, "{out}").unwrap_or_default();

    Exit::Code(i32::from(!found.is_empty()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    const WHY: &str = "Selecting a row loses the scroll.\n\n- selecting a row now keeps it\n";

    #[rstest]
    #[case::feat("feat", "\n<!-- receipts -->\n\nCloses #12\n\n🤖 Generated with x\n")]
    #[case::fix("fix", "\n**Cause:** a reset\n\nRefs o/r#3\n")]
    #[case::deps(
        "deps",
        "\n<details>\n<summary>Dependencies: added</summary>\n\n### x\n- [ ] y\n\n</details>\n"
    )]
    #[case::code_is_not_read("docs", "\n```\n# a\n<why: x> fixes #1\n```\n`Vec<u8>`<br>\n")]
    #[case::placeholder_in_code("docs", "\nSee `<Closes #123>`.\n")]
    #[case::other_trailers("docs", "\nCloses #1\n\nSigned-off-by: a\nGenerated with x\n")]
    fn a_filled_body_passes(#[case] kind: &str, #[case] rest: &str) {
        assert_eq!(
            problems(&format!("{WHY}{rest}"), kind),
            Vec::<String>::new()
        );
    }

    #[rstest]
    #[case::placeholder(
        "feat",
        "<Closes #123>",
        "line 4: placeholder <Closes #123> is left in"
    )]
    #[case::heading("feat", "## Summary", "line 4: no headings")]
    #[case::checklist("feat", "- [ ] tested", "line 4: no checklists")]
    #[case::empty_label("feat", "**Risk:** None", "line 4: drop the empty label")]
    #[case::flag("chore", "**Flag `k`:** off", "only a feat PR has a Flag line")]
    #[case::fourth_bullet("fix", "- b\n- c\n- d", "line 6: at most 3 bullets")]
    #[case::deps("deps", "", "a dependency PR needs the <details> Dependencies block")]
    #[case::spacing(
        "chore",
        "<details>\n<summary>Dependencies: added</summary>\nx\n</details>",
        "line 5: keep a blank line after </summary> and before </details>"
    )]
    #[case::inline_close(
        "feat",
        "This fixes #4 too",
        "line 4: a closing keyword goes on a line of its own at the end"
    )]
    #[case::not_last(
        "feat",
        "Closes #4\n\nMore",
        "line 6: nothing but the footer follows the closing line"
    )]
    fn each_rule_names_its_line(#[case] kind: &str, #[case] rest: &str, #[case] want: &str) {
        assert_eq!(problems(&format!("{WHY}{rest}"), kind), [want]);
    }

    #[rstest]
    #[case::colon("Bodies came out alike: one why, then bullets.")]
    #[case::semicolon("The list jumps; the row is lost.")]
    #[case::in_a_bullet("- it keeps the row: always")]
    #[case::after_a_label("**Cause:** a reset; the key changed")]
    #[case::bold_later("The list jumps; the row is **lost**: always.")]
    #[case::stray_quote("The 5\" panel breaks; the row is lost.")]
    #[case::nothing_listed("The row is lost:\n\nIt jumps.")]
    fn a_joined_sentence_is_found(#[case] rest: &str) {
        assert_eq!(
            problems(&format!("why\n\n{rest}"), "docs"),
            ["line 3: no colon or semicolon inside a sentence; write two sentences"]
        );
    }

    #[rstest]
    #[case::code("It prints `a: b; c`.")]
    #[case::fence("```\nerror: x;\n```")]
    #[case::url_and_time("See https://x.dev/a at 12:30.")]
    #[case::link_title("Part of [#32 Epic 4.3: Adjustments](https://x.dev).")]
    #[case::quoted("It failed with \"error: no row\".")]
    #[case::bold_labels("**Cause:** a reset\n\n**Risk**: a rollback")]
    #[case::leads_a_list("Two cases change:\n\n- one")]
    #[case::leads_numbers("Run these:\n1. one")]
    #[case::opt_outs("Not user-facing: internal\nMigration: no action needed")]
    #[case::trailer("Co-Authored-By: a <a@b.c>\nClaude-Session: https://x.dev")]
    #[case::repo_opt_out("Changelog: none needed")]
    #[case::double_backticks("It prints ``error: no row`` on start.")]
    #[case::wrapped_code("It prints `error:\nno row; stop` on start.")]
    #[case::block_quote("> error: no row")]
    #[case::tilde_fence("~~~\nerror: x\n~~~")]
    #[case::fence_in_tildes("~~~\n```\n~~~")]
    #[case::reference("[docs]: https://x.dev")]
    #[case::receipts("<!-- receipts:start -->\n[Diff](u): compare it: now\n<!-- receipts:end -->")]
    fn other_colons_pass(#[case] rest: &str) {
        assert_eq!(
            problems(&format!("why\n\n{rest}"), "docs"),
            Vec::<String>::new()
        );
    }

    #[test]
    fn a_backtick_line_does_not_close_a_tilde_fence() {
        assert_eq!(
            problems("why\n\n~~~\n```\n~~~\nThe list jumps; it is lost.", "docs").len(),
            1
        );
    }

    #[test]
    fn a_why_may_open_with_inline_code() {
        assert_eq!(
            problems("`ls` loses the scroll.\n\n- it keeps it\n", "docs"),
            Vec::<String>::new()
        );
    }

    #[test]
    fn a_body_without_a_why_fails() {
        assert_eq!(
            problems("**Why:** x", "docs"),
            ["the body opens with the why, unlabelled"]
        );
    }

    #[rstest]
    #[case::prose_only("fix", "The list jumps to the top.\n\nCloses #1\n")]
    #[case::flag_is_not_counted("feat", "why\n\n- a\n- b\n- c\n- **Flag `k`:** off\n")]
    #[case::table_is_not_prose(
        "docs",
        "why\n\n| a | b c d e f g h i j k l m n o p q r s t u v w x y z |\n"
    )]
    #[case::upgrade_typed_chore(
        "chore",
        "why\n\n- a\n- b\n- c\n- d\n\n<details>\n<summary>Dependencies: upgraded</summary>\n\nx\n\n</details>\n"
    )]
    #[case::migrations(
        "dependencies",
        "why\n\n- a\n- b\n- c\n- d\n\n<details>\n<summary>Dependencies: upgraded</summary>\n\nx\n\n</details>\n"
    )]
    fn a_short_or_exempt_body_passes(#[case] kind: &str, #[case] body: &str) {
        assert_eq!(problems(body, kind), Vec::<String>::new());
    }

    #[rstest]
    #[case::wrapped_bullet("why\n\n- LONG\n  LONG")]
    #[case::star_bullet("why\n\n* LONG LONG")]
    #[case::link_opens_the_why("[#1](url) LONG LONG")]
    #[case::after_a_fence("why\n\n```\nerr\n```\n\nLONG LONG")]
    fn a_long_sentence_is_found(#[case] shape: &str) {
        let body = shape.replace("LONG", &"w ".repeat(14));

        assert_eq!(problems(&body, "docs").len(), 1);
    }

    #[rstest]
    #[case::at_the_limit(24, 0)]
    #[case::over_it(25, 1)]
    fn a_wrapped_why_and_a_bullet_keep_sentences_short(#[case] filler: usize, #[case] each: usize) {
        let why = format!("{}\nend. Short.", "w ".repeat(filler));
        let bullet = format!("- `a long code span` {}", "w ".repeat(filler));

        assert_eq!(problems(&why, "docs").len(), each);
        assert_eq!(problems(&format!("why\n\n{bullet}"), "docs").len(), each);
    }

    #[rstest]
    #[case::clean(&["--check", "--type", "docs", "--body-file", "-"], 0, "{\"ok\":true,\"problems\":[]}\n")]
    #[case::found(
        &["--check", "--type", "deps", "--body", "why"],
        1,
        "{\"ok\":false,\"problems\":[\"a dependency PR needs the <details> Dependencies block\"]}\n"
    )]
    #[case::unknown_type(&["--check", "--type", "nope", "--body", "x"], 1, "")]
    #[case::no_check(&["--type", "docs", "--body", "x"], 1, "")]
    fn the_command_prints_json_and_exits_by_it(
        #[case] args: &[&str],
        #[case] code: i32,
        #[case] printed: &str,
    ) {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let exit = run(
            args,
            &mut WHY.as_bytes(),
            &mut Io {
                now_ms: 0,
                out: &mut out,
                err: &mut err,
            },
        );

        assert_eq!(exit, Exit::Code(code));
        assert_eq!(String::from_utf8(out).unwrap(), printed);
    }
}

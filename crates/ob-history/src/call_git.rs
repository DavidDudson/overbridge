//! Spotting `git <word>` in a Bash command text.

/// The index of the first character at or after from that keep rejects.
fn skip_while(text: &[char], from: usize, keep: impl Fn(char) -> bool) -> usize {
    from.saturating_add(text.iter().skip(from).take_while(|ch| keep(**ch)).count())
}

/// The regex (?:\s+-\S+(?:\s+\S+)?)*\s+WORD(?![\w-]) from the index from: the flags git may take before its subcommand.
fn after_git(text: &[char], from: usize, word: &[char]) -> bool {
    let first = skip_while(text, from, char::is_whitespace);
    if first == from {
        return false;
    }
    let rest = text.get(first..).unwrap_or_default();
    if rest.starts_with(word) {
        let next = rest.get(word.len()).copied();
        if next.is_none_or(|ch| !(ch.is_ascii_alphanumeric() || ch == '_' || ch == '-')) {
            return true;
        }
    }
    if rest.first() != Some(&'-') {
        return false;
    }
    let flag_start = first.saturating_add(1);
    let flag_end = skip_while(text, flag_start, |ch| !ch.is_whitespace());
    if flag_end <= flag_start {
        return false;
    }
    if after_git(text, flag_end, word) {
        return true;
    }
    let arg_start = skip_while(text, flag_end, char::is_whitespace);
    let arg_end = skip_while(text, arg_start, |ch| !ch.is_whitespace());
    arg_start > flag_end && arg_end > arg_start && after_git(text, arg_end, word)
}

/// The regex (?:^|[\s;&|(])git FLAGS \s+WORD(?![\w-]): a call a hook may run on, bare or inside a chain.
pub(crate) fn runs_git(command: &str, word: &str) -> bool {
    let text: Vec<char> = command.chars().collect();
    let word: Vec<char> = word.chars().collect();
    (0..text.len()).any(|idx| {
        let before = idx.checked_sub(1).and_then(|path| text.get(path));
        let boundary = before.is_none_or(|path| path.is_whitespace() || ";&|(".contains(*path));
        boundary
            && text
                .get(idx..)
                .is_some_and(|time| time.starts_with(&['g', 'i', 't']))
            && after_git(&text, idx.saturating_add(3), &word)
    })
}

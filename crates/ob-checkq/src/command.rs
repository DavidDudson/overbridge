//! `src/check-command.ts`: the chain refusal and the repo-local bin lookup.
//!
//! One check is one command: a shell script that chains several is refused, so each queues, runs and is timed on its
//! own. A bare program installed in one of the repo's bin dirs runs from there, as `npx` would. Paths given to
//! [`local_bin`] and [`with_local_bin`] are absolute POSIX paths; a relative one resolves against `/`.

use ob_shellview::js::{is_ws, trim};

const SHELLS: [&str; 4] = ["sh", "bash", "zsh", "dash"];

const VALUE_OPTIONS: [&str; 4] = ["-o", "+o", "-O", "+O"];

fn basename(path: &str) -> &str {
    path.trim_end_matches('/').rsplit('/').next().unwrap_or("")
}

/// `-c` among combined short options: `-c`, `-lc`, `-Ec`.
fn is_command_option(arg: &str) -> bool {
    arg.strip_prefix('-')
        .is_some_and(|rest| rest.contains('c') && rest.chars().all(|chr| chr.is_ascii_alphabetic()))
}

fn script_after_options(mut args: &[String]) -> Option<&str> {
    loop {
        let (arg, rest) = args.split_first()?;

        if arg == "--" || !arg.starts_with(['-', '+']) {
            return None;
        }

        if is_command_option(arg) {
            return rest.first().map(String::as_str);
        }

        args = if VALUE_OPTIONS.contains(&arg.as_str()) {
            rest.get(1..).unwrap_or(&[])
        } else {
            rest
        };
    }
}

/// The script a `sh -c '<script>'` argv runs; none for any other argv.
#[must_use]
pub fn shell_script(argv: &[String]) -> Option<&str> {
    let (program, rest) = argv.split_first()?;

    (!program.is_empty() && SHELLS.contains(&basename(program)))
        .then(|| script_after_options(rest))
        .flatten()
}

/// What the scan is inside, at most one of these at a time.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Code,
    Single,
    Double,
    /// After an unquoted `#` that starts a word, up to the end of the line.
    Comment,
}

/// What the next character is owed.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Pending {
    Nothing,
    /// The character after a backslash is taken literally.
    Escaped,
    /// The second character of `&&` or `||`, already split on.
    Skip,
}

struct Scan {
    parts: Vec<String>,
    current: String,
    mode: Mode,
    pending: Pending,
    /// Open parentheses inside a `$(`, its own included: a command substitution is part of the command around it.
    substitution: usize,
    in_backticks: bool,
    /// Inside `[[ ... ]]`, where `&&` and `||` join conditions, not commands.
    in_test: bool,
}

fn starts_word(prev: Option<char>) -> bool {
    prev.is_none_or(|pred| is_ws(pred) || matches!(pred, ';' | '&' | '|' | '('))
}

impl Scan {
    fn split(&mut self) {
        let part = std::mem::take(&mut self.current);
        self.parts.push(part);
    }

    fn add(&mut self, ch: char) {
        self.current.push(ch);
        self.pending = Pending::Nothing;
    }

    /// Characters that never split: inside quotes, a substitution, `[[ ]]` or a comment. False when `ch` is not one of them.
    fn nested(&mut self, ch: char, prev: Option<char>, next: Option<char>) -> bool {
        self.nested_comment(ch)
            || self.nested_quoted(ch)
            || self.nested_substitution(ch, prev)
            || self.nested_test(ch, prev, next)
    }

    fn nested_comment(&mut self, ch: char) -> bool {
        if self.mode != Mode::Comment {
            return false;
        }

        if ch == '\n' {
            self.split();
            self.mode = Mode::Code;
        }

        true
    }

    fn nested_quoted(&mut self, ch: char) -> bool {
        if self.mode == Mode::Single {
            self.add(ch);

            if ch == '\'' {
                self.mode = Mode::Code;
            }

            return true;
        }

        if ch == '\\' {
            self.add(ch);
            self.pending = Pending::Escaped;
            return true;
        }

        if self.mode == Mode::Double {
            self.add(ch);

            if ch == '"' {
                self.mode = Mode::Code;
            }

            return true;
        }

        false
    }

    fn nested_substitution(&mut self, ch: char, prev: Option<char>) -> bool {
        if ch == '`' {
            self.add(ch);
            self.in_backticks = !self.in_backticks;
            return true;
        }

        if ch == '(' && prev == Some('$') {
            self.add(ch);
            self.substitution = self.substitution.saturating_add(1);
            return true;
        }

        if self.substitution > 0 {
            self.add(ch);

            match ch {
                '(' => self.substitution = self.substitution.saturating_add(1),
                ')' => self.substitution = self.substitution.saturating_sub(1),
                _ => {}
            }

            return true;
        }

        if self.in_backticks {
            self.add(ch);
            return true;
        }

        false
    }

    fn nested_test(&mut self, ch: char, prev: Option<char>, next: Option<char>) -> bool {
        if ch == '[' && next == Some('[') && starts_word(prev) {
            self.add(ch);
            self.in_test = true;
            return true;
        }

        if self.in_test {
            self.add(ch);

            if ch == ']' && prev == Some(']') {
                self.in_test = false;
            }

            return true;
        }

        false
    }

    fn step(&mut self, ch: char, prev: Option<char>, next: Option<char>) {
        match self.pending {
            Pending::Skip => {
                self.pending = Pending::Nothing;
                return;
            }
            Pending::Escaped => {
                self.add(ch);
                return;
            }
            Pending::Nothing => {}
        }

        if self.nested(ch, prev, next) {
            return;
        }

        match ch {
            '\'' => {
                self.add(ch);
                self.mode = Mode::Single;
            }
            '"' => {
                self.add(ch);
                self.mode = Mode::Double;
            }
            '#' if starts_word(prev) => self.mode = Mode::Comment,
            ';' | '\n' => self.split(),
            '&' | '|' if next == Some(ch) => {
                self.split();
                self.pending = Pending::Skip;
            }
            // `&` alone runs the command before it in the background; `2>&1`, `&>` and `|&` are redirects
            '&' if prev != Some('>') && prev != Some('|') && next != Some('>') => self.split(),
            _ => self.add(ch),
        }
    }
}

/// Lines that only set shell options, such as `set -o pipefail`, run nothing a check measures.
fn is_set_only(part: &str) -> bool {
    part.strip_prefix("set")
        .is_some_and(|rest| rest.chars().next().is_none_or(is_ws))
}

/// The commands a script chains at its top level.
///
/// Chaining is `;`, `&&`, `||`, `&` or a newline. Quotes, `$(...)`, backticks, `[[ ]]`
/// and comments never split, and a pipeline is one command. A subshell or brace group splits like the rest, since it
/// chains as much as the top level does.
pub fn chained_commands(script: &str) -> Vec<String> {
    let chars: Vec<char> = script.chars().collect();
    let mut scan = Scan {
        parts: Vec::new(),
        current: String::new(),
        mode: Mode::Code,
        pending: Pending::Nothing,
        substitution: 0,
        in_backticks: false,
        in_test: false,
    };

    for (idx, ch) in chars.iter().enumerate() {
        let prev = idx.checked_sub(1).and_then(|pred| chars.get(pred)).copied();
        scan.step(*ch, prev, chars.get(idx.saturating_add(1)).copied());
    }

    scan.split();
    scan.parts
        .iter()
        .map(|pred| trim(pred))
        .filter(|pred| !pred.is_empty() && !is_set_only(pred))
        .map(str::to_owned)
        .collect()
}

/// Why `argv` is not one check, with how to queue it instead; none when it is one command.
#[must_use]
pub fn chain_refusal(argv: &[String], repo: &str) -> Option<String> {
    let parts = chained_commands(shell_script(argv)?);

    if parts.len() < 2 {
        return None;
    }

    let listed = parts
        .iter()
        .map(|pred| format!("`{pred}`"))
        .collect::<Vec<_>>()
        .join(", ");

    Some(
        [
            format!(
                "overbridge check runs one command, but this script chains {}: {listed}.",
                parts.len()
            ),
            "Queue each command as its own check, pass `--dir <path>` to run it in a folder of the repo rather than a `cd` inside it, and never wrap or pipe".to_owned(),
            "the check (no set -o pipefail, no | tail): shape its output with --quiet, --tail <n> or --grep <re>, which keep the exit code.".to_owned(),
            "Run a package bin such as nx, vitest, eslint or tsc by name; no sh -c or npx needed:".to_owned(),
            format!("  overbridge check {repo} --quiet -- vitest run <file>"),
            format!("  overbridge check {repo} -- nx affected -t lint --base=origin/<base>"),
        ]
        .join("\n"),
    )
}

/// `path.resolve` for an absolute path: the components left after `.`, `..` and repeated slashes.
fn components(path: &str) -> Vec<&str> {
    let mut out = Vec::new();

    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                out.pop();
            }
            other => out.push(other),
        }
    }

    out
}

/// `path.relative(from, to)`.
fn relative(from: &str, to: &str) -> String {
    let (file, item) = (components(from), components(to));
    let common = file
        .iter()
        .zip(&item)
        .take_while(|(left, right)| left == right)
        .count();
    let ups = file.len().saturating_sub(common);

    std::iter::repeat_n("..", ups)
        .chain(item.iter().skip(common).copied())
        .collect::<Vec<_>>()
        .join("/")
}

/// `path.dirname`.
fn dirname(path: &str) -> String {
    let trimmed = path.trim_end_matches('/');

    if path.is_empty() {
        return ".".to_owned();
    }

    if trimmed.is_empty() {
        return "/".to_owned();
    }

    match trimmed.rsplit_once('/') {
        None => ".".to_owned(),
        Some((head, _)) => {
            let head = head.trim_end_matches('/');

            if head.is_empty() {
                "/".to_owned()
            } else {
                head.to_owned()
            }
        }
    }
}

/// `path.join(...parts)`: the non-empty parts joined and normalised.
fn join(parts: &[&str]) -> String {
    let joined = parts
        .iter()
        .filter(|pred| !pred.is_empty())
        .copied()
        .collect::<Vec<_>>()
        .join("/");

    if joined.is_empty() {
        return ".".to_owned();
    }

    let absolute = joined.starts_with('/');
    let mut stack: Vec<&str> = Vec::new();

    for part in joined.split('/') {
        match part {
            "" | "." => {}
            ".." if stack.last().is_some_and(|line| *line != "..") => {
                stack.pop();
            }
            ".." if absolute => {}
            other => stack.push(other),
        }
    }

    let mut out = format!("{}{}", if absolute { "/" } else { "" }, stack.join("/"));

    if out.is_empty() {
        out.push('.');
    }

    if joined.ends_with('/') && !out.ends_with('/') {
        out.push('/');
    }

    out
}

/// The folders from `cwd` up to `root_dir` (inclusive), nearest first, never above it.
fn dirs(cwd: &str, root_dir: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut dir = cwd.to_owned();

    while !relative(root_dir, &dir).starts_with("..") && dirname(&dir) != dir {
        out.push(dir.clone());

        if dir == root_dir {
            break;
        }

        dir = dirname(&dir);
    }

    out
}

/// The copy of `program` in a `bin_dirs` folder nearest `cwd`, looking no higher than `root_dir`.
pub fn local_bin(
    program: &str,
    cwd: &str,
    root_dir: &str,
    bin_dirs: &[String],
    exists: &dyn Fn(&str) -> bool,
) -> Option<String> {
    dirs(cwd, root_dir)
        .iter()
        .flat_map(|dir| bin_dirs.iter().map(move |bin| join(&[dir, bin, program])))
        .find(|path| exists(path))
}

/// `argv` with a bare program swapped for its copy in `bin_dirs` when the repo has one, as `npx` picks it.
pub fn with_local_bin(
    argv: &[String],
    cwd: &str,
    root_dir: &str,
    bin_dirs: &[String],
    exists: &dyn Fn(&str) -> bool,
) -> Vec<String> {
    let Some((program, rest)) = argv.split_first() else {
        return Vec::new();
    };

    if program.is_empty() || program.contains('/') {
        return argv.to_vec();
    }

    local_bin(program, cwd, root_dir, bin_dirs, exists).map_or_else(
        || argv.to_vec(),
        |bin| std::iter::once(bin).chain(rest.iter().cloned()).collect(),
    )
}

/// `existsSync`: the default `exists` for a real filesystem.
#[must_use]
pub fn path_exists(path: &str) -> bool {
    std::path::Path::new(path).exists()
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    fn argv(left: &[&str]) -> Vec<String> {
        left.iter().map(|text| (*text).to_owned()).collect()
    }

    fn has(paths: &[&str]) -> impl Fn(&str) -> bool {
        let paths: Vec<String> = paths.iter().map(|pred| (*pred).to_owned()).collect();
        move |pred| paths.iter().any(|elem| elem == pred)
    }

    /// Recorded from `shellScript` in `src/check-command.ts`.
    #[test]
    fn shell_script_matches_the_ts_cases() {
        let cases: &[(&[&str], Option<&str>)] = &[
            (&["sh", "-c", "just test"], Some("just test")),
            (&["bash", "-lc", "just test"], Some("just test")),
            (&["/bin/bash", "-e", "-c", "just test"], Some("just test")),
            (&["bash", "-Ec", "just test"], Some("just test")),
            (
                &["bash", "-o", "pipefail", "-c", "just test"],
                Some("just test"),
            ),
            (&["just", "test"], None),
            (&["bash", "ci.sh"], None),
            (&["bash", "ci.sh", "-c", "a; b"], None),
            (&["bash", "--", "-c", "a; b"], None),
            (&["bash", "-c"], None),
            (&["bash", "-", " -c", "x"], None),
            (&["bash", "-", "-c", "x"], Some("x")),
            (&["bash/", "-c", "x"], Some("x")),
            (&["", "-c", "x"], None),
            (&["bash", "+o", "-c", "x"], None),
            (&["zsh", "-x", "-c", "a;b"], Some("a;b")),
            (&["bash", "-o"], None),
            (&["bash", "-cx", "a", "b"], Some("a")),
            (&["dash", "--rcfile", "-c", "x"], Some("x")),
        ];

        for (args, expected) in cases {
            assert_eq!(shell_script(&argv(args)), *expected, "{args:?}");
        }
    }

    /// Recorded from `chainedCommands` in `src/check-command.ts`.
    #[test]
    fn chained_commands_match_the_ts_cases() {
        let cases: &[(&str, &[&str])] = &[
            ("just lint; just test", &["just lint", "just test"]),
            (
                "cd a && vitest run || echo failed",
                &["cd a", "vitest run", "echo failed"],
            ),
            ("tsc --noEmit\nbun test", &["tsc --noEmit", "bun test"]),
            ("server & bun test", &["server", "bun test"]),
            (
                "vitest run 2>&1 | rg 'x;y' | tail -5",
                &["vitest run 2>&1 | rg 'x;y' | tail -5"],
            ),
            ("tsc &> out.log", &["tsc &> out.log"]),
            ("rg \"a && b\" src", &["rg \"a && b\" src"]),
            ("echo a\\; b", &["echo a\\; b"]),
            ("vitest run |& tail", &["vitest run |& tail"]),
            (
                "[[ -f a && -f b ]] && echo ok",
                &["[[ -f a && -f b ]]", "echo ok"],
            ),
            (
                "vitest run $(git diff --name-only; echo x)",
                &["vitest run $(git diff --name-only; echo x)"],
            ),
            (
                "vitest run $( (git diff --name-only); git ls-files --others)",
                &["vitest run $( (git diff --name-only); git ls-files --others)"],
            ),
            (
                "vitest run `git diff --name-only; echo x`",
                &["vitest run `git diff --name-only; echo x`"],
            ),
            ("tsc --noEmit # check; fast", &["tsc --noEmit"]),
            ("cmd >&2", &["cmd >&2"]),
            ("(cd a; vitest run)", &["(cd a", "vitest run)"]),
            ("{ lint; test; }", &["{ lint", "test", "}"]),
            (
                "set -o pipefail; nx affected -t test | tail",
                &["nx affected -t test | tail"],
            ),
            ("set\nfoo", &["foo"]),
            ("settle; set", &["settle"]),
            ("a # c1\nb # c2; d", &["a", "b"]),
            ("echo 'a ; b' \"c ; d\" e", &["echo 'a ; b' \"c ; d\" e"]),
            ("echo \"a \\\" ; b\"", &["echo \"a \\\" ; b\""]),
            ("echo a#b; echo #c", &["echo a#b", "echo"]),
            ("a;;b", &["a", "b"]),
            ("  ;  ", &[]),
            ("a &\n", &["a"]),
            ("x &>/dev/null & y", &["x &>/dev/null", "y"]),
            ("a ||| b", &["a", "| b"]),
            ("a |& b && c", &["a |& b", "c"]),
            ("echo é; echo 😀 ; x", &["echo é", "echo 😀", "x"]),
            ("if a; then b; fi", &["if a", "then b", "fi"]),
            ("a\r\nb", &["a", "b"]),
            ("echo \\", &["echo \\"]),
            ("echo '\\' ; z", &["echo '\\'", "z"]),
            ("$(a) ; b", &["$(a)", "b"]),
            ("$((1+2)); b", &["$((1+2))", "b"]),
            ("`a` ; `b ; c` ; d", &["`a`", "`b ; c`", "d"]),
            ("[[ a ]] ; [[ b || c ]]", &["[[ a ]]", "[[ b || c ]]"]),
            ("a[[ b ; c", &["a[[ b", "c"]),
            ("echo [[ x ; y ]]", &["echo [[ x ; y ]]"]),
        ];

        for (script, expected) in cases {
            assert_eq!(chained_commands(script), *expected, "{script:?}");
        }
    }

    #[test]
    fn chain_refusal_text_is_the_ts_text() {
        assert_eq!(
            chain_refusal(&argv(&["bash", "-c", "just lint && just test"]), "app"),
            Some("overbridge check runs one command, but this script chains 2: `just lint`, `just test`.\nQueue each command as its own check, pass `--dir <path>` to run it in a folder of the repo rather than a `cd` inside it, and never wrap or pipe\nthe check (no set -o pipefail, no | tail): shape its output with --quiet, --tail <n> or --grep <re>, which keep the exit code.\nRun a package bin such as nx, vitest, eslint or tsc by name; no sh -c or npx needed:\n  overbridge check app --quiet -- vitest run <file>\n  overbridge check app -- nx affected -t lint --base=origin/<base>".to_owned())
        );
    }

    #[rstest]
    #[case::pipe(&["bash", "-c", "vitest run x | tail -5"])]
    #[case::semicolon_in_arg(&["pnpm", "nx", "affected", "-t", "lint;test"])]
    #[case::script_file(&["bash", "ci.sh", "-c", "a; b"])]
    #[case::set_only(&["bash", "-c", "set -o pipefail; vitest run"])]
    fn one_command_is_not_refused(#[case] args: &[&str]) {
        assert_eq!(chain_refusal(&argv(args), "app"), None);
    }

    #[test]
    fn a_chain_behind_combined_options_is_refused() {
        let message = chain_refusal(&argv(&["bash", "-Ec", "lint && test"]), "app").unwrap();
        assert!(message.contains("chains 2: `lint`, `test`"), "{message}");
    }

    const BIN: &[&str] = &["node_modules/.bin"];

    fn bins(dirs: &[&str]) -> Vec<String> {
        argv(dirs)
    }

    #[test]
    fn local_bin_is_the_nearest_folder_up_to_the_repo() {
        let exists = has(&[
            "/ws/app/node_modules/.bin/nx",
            "/ws/app/libs/ui/node_modules/.bin/vitest",
        ]);
        let bin = bins(BIN);

        assert_eq!(
            local_bin("vitest", "/ws/app/libs/ui/src", "/ws/app", &bin, &exists),
            Some("/ws/app/libs/ui/node_modules/.bin/vitest".to_owned())
        );
        assert_eq!(
            local_bin("nx", "/ws/app/libs/ui", "/ws/app", &bin, &exists),
            Some("/ws/app/node_modules/.bin/nx".to_owned())
        );
    }

    #[test]
    fn local_bin_looks_only_in_the_configured_folders() {
        let exists = has(&["/ws/app/node_modules/.bin/nx", "/ws/app/bin/nx"]);

        assert_eq!(
            local_bin("nx", "/ws/app", "/ws/app", &bins(&["bin"]), &exists),
            Some("/ws/app/bin/nx".to_owned())
        );
        assert_eq!(
            local_bin("nx", "/ws/app", "/ws/app", &bins(&["./bin/"]), &exists),
            Some("/ws/app/bin/nx".to_owned())
        );
        assert_eq!(local_bin("nx", "/ws/app", "/ws/app", &[], &exists), None);
    }

    #[rstest]
    #[case::above_the_repo("/ws/app", "/ws/app", "/ws/node_modules/.bin/nx")]
    #[case::sibling("/ws/other", "/ws/app", "/ws/other/node_modules/.bin/nx")]
    #[case::dotdot_prefix("/ws/app/../other", "/ws/app", "/ws/other/node_modules/.bin/nx")]
    fn local_bin_never_leaves_the_repo(
        #[case] cwd: &str,
        #[case] root: &str,
        #[case] present: &str,
    ) {
        assert_eq!(
            local_bin("nx", cwd, root, &bins(BIN), &has(&[present])),
            None
        );
    }

    #[test]
    fn with_local_bin_swaps_only_a_bare_program_it_finds() {
        let exists = has(&["/ws/app/node_modules/.bin/nx"]);
        let bin = bins(BIN);
        let swap = |left: &[&str]| with_local_bin(&argv(left), "/ws/app", "/ws/app", &bin, &exists);

        assert_eq!(
            swap(&["nx", "affected", "-t", "lint"]),
            argv(&["/ws/app/node_modules/.bin/nx", "affected", "-t", "lint"])
        );
        assert_eq!(swap(&["just", "test"]), argv(&["just", "test"]));
        assert_eq!(swap(&["./nx", "build"]), argv(&["./nx", "build"]));
        assert_eq!(swap(&[]), Vec::<String>::new());
    }
}

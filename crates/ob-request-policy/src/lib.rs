//! What an agent may never ask the user to run: the argv deny list and the path rules (`src/request-policy.ts`).
//!
//! A request is an argv array that runs with no shell. This is the second line after the user's own click: it holds what the
//! approval screen cannot show (a script's contents, what a wrapper launches, a config key that runs a program). Pure: no
//! file or process is read, so the config parser can use it.

mod paths;

pub use paths::within;
use paths::{basename, join, resolve};

const ARGV_MAX_ITEMS: usize = 64;
/// The longest one argument may be, in UTF-16 units as JavaScript counts them.
pub const ARGV_ITEM_MAX: usize = 4096;
const ARGV_TOTAL_MAX: usize = 32768;
/// The longest reason an agent may give, in UTF-16 units.
pub const WHY_MAX: usize = 1000;

/// What the policy says of an argv.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    Ok,
    /// Never runs from a request.
    Deny(String),
    /// A sudo command: shown to the user, never run.
    Manual(String),
}

fn deny(reason: impl Into<String>) -> Verdict {
    Verdict::Deny(reason.into())
}

fn utf16_len(text: &str) -> usize {
    text.encode_utf16().count()
}

/// JavaScript's `trim` set: white space and line terminators, with the byte order mark and without U+0085.
const fn js_space(letter: char) -> bool {
    match letter {
        '\u{feff}' => true,
        '\u{85}' => false,
        other => other.is_whitespace(),
    }
}

/// Why `argv` is not an argv at all: a non-empty list of bounded strings with no NUL, whose program is a plain word.
#[must_use]
pub fn argv_problem(argv: &[String]) -> Option<String> {
    let Some(program) = argv.first() else {
        return Some("the request has no command".to_owned());
    };

    if argv.len() > ARGV_MAX_ITEMS {
        return Some(format!("at most {ARGV_MAX_ITEMS} arguments"));
    }

    if argv.iter().any(|arg| arg.contains('\0')) {
        return Some("an argument holds a NUL byte".to_owned());
    }

    if argv.iter().any(|arg| utf16_len(arg) > ARGV_ITEM_MAX) {
        return Some(format!(
            "an argument is longer than {ARGV_ITEM_MAX} characters"
        ));
    }

    if argv
        .iter()
        .fold(0_usize, |sum, arg| sum.saturating_add(utf16_len(arg)))
        > ARGV_TOTAL_MAX
    {
        return Some("the command is too long".to_owned());
    }

    if program.chars().all(js_space) || program.starts_with('-') {
        return Some("the program name is empty or starts with -".to_owned());
    }

    None
}

const PRIVILEGE: [&str; 6] = ["sudo", "sudoedit", "doas", "su", "pkexec", "run0"];

/// Program names by why they never run, whoever asks. Compared lower case, with a version suffix and `.exe` dropped.
const PROGRAMS: [(&str, &str); 10] = [
    (
        "sh bash zsh dash ksh mksh fish csh tcsh ash rbash busybox nu pwsh elvish xonsh yash posh",
        "a shell interpreter runs text the approval cannot show",
    ),
    (
        "python python2 python3 pypy pypy3 ruby perl php lua luajit node nodejs bun deno tclsh wish osascript awk gawk mawk nawk expect irb pry jshell groovy scala swift ghc runghc ocaml racket guile sbcl rscript julia tsx ts-node",
        "an interpreter runs code the approval cannot show",
    ),
    (
        "env xargs nohup timeout nice ionice setsid stdbuf time command builtin exec eval watch script chroot unshare nsenter strace ltrace gdb lldb parallel flock chrt taskset setpriv runuser systemd-run unbuffer entr direnv fakeroot proot bwrap firejail",
        "a wrapper launches another program, so the approval would not show what runs",
    ),
    (
        "make gmake just npm npx pnpm pnpx yarn corepack cargo go gradle gradlew mvn mvnw nx turbo vitest jest tsc pytest rake bundle bundler cmake ninja meson task mise bazel buck2 pip pip3 poetry uv uvx pipx gem composer dotnet nix-shell",
        "a build or task runner runs code the repository defines. Use overbridge check",
    ),
    (
        "sed vi vim nvim view emacs nano ed ex less more man pico micro hx",
        "it can run a command from inside (sed e, an editor or pager escape). Use the Edit tool",
    ),
    (
        "ssh scp sftp ssh-add ssh-agent ssh-keygen sshpass rsync nc ncat netcat socat telnet docker podman nerdctl lxc machinectl",
        "remote shells, raw sockets and containers are the user's",
    ),
    (
        "nix-build nix-env nix-instantiate nix-store home-manager nixos-rebuild darwin-rebuild tmux screen zellij byobu systemctl xdg-open gio open",
        "it builds or activates what a flake or unit defines, or drives the user's terminal session. The user runs it",
    ),
    (
        "sqlite sqlite3 cpio",
        "it can run a program from inside (sqlite3 .shell, cpio --rsh-command)",
    ),
    (
        "gpg gpg2 gpg-agent pass op age sops security secret-tool keyctl",
        "secret stores and key tools are the user's",
    ),
    (
        "dd shred wipefs fdisk sfdisk parted mount umount losetup cryptsetup crontab at batch reboot shutdown poweroff halt init telinit passwd chpasswd useradd userdel usermod groupadd visudo kill pkill killall iptables nft ufw chattr",
        "disk, account, scheduler and process-control commands are the user's",
    ),
];

/// The lower-cased base name of a program, then the same without a trailing version (`python3.12` gives `python`).
fn program_names(program: &str) -> [String; 2] {
    let lowered = basename(program).to_lowercase();
    let plain = lowered.strip_suffix(".exe").unwrap_or(&lowered).to_owned();
    let unversioned = plain
        .trim_end_matches(|letter: char| letter.is_ascii_digit() || letter == '.')
        .to_owned();

    [plain, unversioned]
}

fn program_reason(program: &str) -> Option<&'static str> {
    let candidates = program_names(program);

    if candidates.iter().any(|name| name.starts_with("mkfs")) {
        return Some("making a file system is the user's");
    }

    PROGRAMS
        .iter()
        .find(|(names, _why)| {
            candidates
                .iter()
                .any(|name| names.split(' ').any(|known| known == name))
        })
        .map(|(_names, why)| *why)
}

/// `--name` or an abbreviation of it that getopt accepts (at least `--` plus 2 letters), without a value.
fn abbrev(arg: &str, name: &str) -> bool {
    let Some(rest) = arg.strip_prefix("--") else {
        return false;
    };
    let given = rest.split('=').next().unwrap_or_default();

    given.chars().count() >= 2 && name.starts_with(given)
}

fn before_dashes(args: &[String]) -> &[String] {
    args.iter()
        .position(|arg| arg == "--")
        .map_or(args, |end| args.get(..end).unwrap_or(args))
}

/// `-` then letters only, the first run of which holds one of `wanted`: the regex `^-[A-Za-z]*[wanted]`.
fn short_run_has(arg: &str, wanted: &str) -> bool {
    arg.strip_prefix('-').is_some_and(|rest| {
        rest.chars()
            .take_while(char::is_ascii_alphabetic)
            .any(|letter| wanted.contains(letter))
    })
}

/// `^-[A-Za-z]*[rR][A-Za-z]*$`.
fn short_recursive(arg: &str) -> bool {
    arg.strip_prefix('-').is_some_and(|rest| {
        rest.chars().all(|letter| letter.is_ascii_alphabetic()) && rest.contains(['r', 'R'])
    })
}

fn recursive(arg: &str) -> bool {
    short_recursive(arg) || abbrev(arg, "recursive") || arg == "--no-preserve-root"
}

const GIT_GLOBAL_OK: [&str; 6] = [
    "--no-pager",
    "-P",
    "--no-optional-locks",
    "--literal-pathspecs",
    "--no-lazy-fetch",
    "--no-advice",
];

const GIT_SUBS: &str = "status log diff show ls-files ls-remote ls-tree rev-parse rev-list describe blame show-ref for-each-ref cat-file count-objects fsck reflog shortlog grep name-rev merge-base fetch pull push commit add restore rm mv merge rebase cherry-pick revert tag branch reset gc stash";

/// Long options of any git command that run a program or move the repository.
const GIT_LONG: [&str; 13] = [
    "upload-pack",
    "receive-pack",
    "exec",
    "ext-diff",
    "textconv",
    "config",
    "config-env",
    "git-dir",
    "work-tree",
    "output",
    "open-files-in-pager",
    "exec-path",
    "namespace",
];

const GIT_PUSH_OK: [&str; 14] = [
    "-u",
    "--set-upstream",
    "--tags",
    "--follow-tags",
    "--no-verify",
    "--dry-run",
    "-n",
    "--quiet",
    "-q",
    "--verbose",
    "-v",
    "--atomic",
    "--porcelain",
    "--progress",
];

fn git_option_reason(sub: &str, arg: &str) -> Option<String> {
    if GIT_LONG.iter().any(|name| abbrev(arg, name)) {
        return Some(format!(
            "git option {arg} runs a program or moves the repository"
        ));
    }

    if sub == "grep" && short_run_has(arg, "O") {
        return Some("git grep -O runs a pager program".to_owned());
    }

    if sub == "rebase" && (arg == "-x" || short_run_has(arg, "x")) {
        return Some("git rebase -x runs a command".to_owned());
    }

    None
}

fn git_push_reason(arg: &str) -> Option<String> {
    if arg == "--" {
        return None;
    }

    if arg.starts_with('-') {
        return (!GIT_PUSH_OK.contains(&arg) && arg != "--no-progress" && arg != "--all").then(|| {
            format!(
                "git push {arg} is not allowed (force, delete, mirror, prune and custom programs are the user's)"
            )
        });
    }

    (arg.starts_with('+') || arg.starts_with(':') || arg.contains(":+"))
        .then(|| "a force or delete refspec (+ref, :ref) never runs".to_owned())
}

fn git_verdict(args: &[String]) -> Verdict {
    let mut at = 0_usize;

    while let Some(arg) = args.get(at).filter(|arg| arg.starts_with('-')) {
        if !GIT_GLOBAL_OK.contains(&arg.as_str()) {
            return deny(format!(
                "git option {arg} changes configuration, the repository or helper programs. Set the request's cwd instead"
            ));
        }
        at = at.saturating_add(1);
    }
    let Some(sub) = args.get(at) else {
        return deny("git needs a subcommand");
    };

    if !GIT_SUBS.split(' ').any(|known| known == sub) {
        return deny(format!(
            "git {sub} is not one a request may run (aliases, external git-* commands and history rewrites are the user's)"
        ));
    }
    let rest = args.get(at.saturating_add(1)..).unwrap_or_default();

    if let Some(reason) = before_dashes(rest)
        .iter()
        .find_map(|arg| git_option_reason(sub, arg))
    {
        return deny(reason);
    }

    if sub == "push"
        && let Some(reason) = rest.iter().find_map(|arg| git_push_reason(arg))
    {
        return deny(reason);
    }

    Verdict::Ok
}

const GH_DENIED: [&str; 12] = [
    "auth",
    "config",
    "alias",
    "extension",
    "extensions",
    "ext",
    "secret",
    "ssh-key",
    "gpg-key",
    "codespace",
    "cs",
    "variable",
];

fn gh_verdict(args: &[String]) -> Verdict {
    let words: Vec<&String> = args
        .iter()
        .enumerate()
        .filter(|(at, arg)| {
            let before = at.checked_sub(1).and_then(|prev| args.get(prev));

            !(*arg == "-R"
                || *arg == "--repo"
                || before.is_some_and(|prev| prev == "-R" || prev == "--repo")
                || arg.starts_with("--repo=")
                || arg.starts_with('-'))
        })
        .map(|(_at, arg)| arg)
        .collect();
    let sub = words.first().map(|word| word.as_str());
    let action = words.get(1).map(|word| word.as_str());

    if let Some(name) = sub.filter(|name| GH_DENIED.contains(name) || *name == "ruleset") {
        return deny(format!(
            "gh {name} handles credentials, aliases or settings: the user's"
        ));
    }

    if sub == Some("repo")
        && let Some(name) = action
            .filter(|name| ["delete", "archive", "rename", "transfer", "deploy-key"].contains(name))
    {
        return deny(format!("gh repo {name} is the user's"));
    }

    Verdict::Ok
}

const NIX_DENIED: [&str; 14] = [
    "run", "shell", "develop", "eval", "repl", "bundle", "fmt", "build", "profile", "copy",
    "flake", "store", "daemon", "registry",
];

const FIND_DENIED: [&str; 8] = [
    "-exec", "-execdir", "-ok", "-okdir", "-delete", "-fprint", "-fprint0", "-fprintf",
];

const TAR_DENIED: [&str; 6] = [
    "to-command",
    "checkpoint-action",
    "use-compress-program",
    "rsh-command",
    "info-script",
    "new-volume-script",
];

/// An argument rule: the names it covers, what makes it refuse, and what it says.
struct ProgramRule {
    names: &'static [&'static str],
    denies: fn(&[String]) -> bool,
    message: fn(&str) -> String,
}

fn any_arg(args: &[String], test: impl Fn(&str) -> bool) -> bool {
    args.iter().any(|arg| test(arg))
}

const PROGRAM_RULES: [ProgramRule; 10] = [
    ProgramRule {
        names: &["rm", "chmod", "chown", "chgrp"],
        denies: |args| any_arg(before_dashes(args), recursive),
        message: |name| format!("recursive {name} never runs from a request"),
    },
    ProgramRule {
        names: &["find"],
        denies: |args| any_arg(args, |arg| FIND_DENIED.contains(&arg) || arg == "-fls"),
        message: |_name| "find with -exec, -delete or -fprint never runs from a request".to_owned(),
    },
    ProgramRule {
        names: &["tar"],
        denies: |args| {
            any_arg(args, |arg| {
                TAR_DENIED.iter().any(|option| abbrev(arg, option)) || short_run_has(arg, "IF")
            })
        },
        message: |_name| "tar options that run a program never run from a request".to_owned(),
    },
    ProgramRule {
        names: &["fd"],
        denies: |args| {
            any_arg(args, |arg| {
                arg == "-x"
                    || arg == "-X"
                    || short_run_has(arg, "xX")
                    || abbrev(arg, "exec")
                    || abbrev(arg, "exec-batch")
            })
        },
        message: |_name| "fd -x runs a program for each match".to_owned(),
    },
    ProgramRule {
        names: &["rg"],
        denies: |args| any_arg(args, |arg| abbrev(arg, "pre")),
        message: |_name| "rg --pre runs a program on each file".to_owned(),
    },
    ProgramRule {
        names: &["bat", "batcat"],
        denies: |args| any_arg(args, |arg| abbrev(arg, "pager")),
        message: |_name| "bat --pager runs a program".to_owned(),
    },
    ProgramRule {
        names: &["zip"],
        denies: |args| any_arg(args, |arg| arg == "-TT" || abbrev(arg, "unzip-command")),
        message: |_name| "zip -TT runs a program".to_owned(),
    },
    ProgramRule {
        names: &["gcc", "g++", "cc", "c++", "clang", "clang++"],
        denies: |args| any_arg(args, |arg| arg.starts_with("-wrapper")),
        message: |_name| "a compiler -wrapper runs a program".to_owned(),
    },
    ProgramRule {
        names: &["curl"],
        denies: |args| any_arg(args, |arg| arg == "-K" || abbrev(arg, "config")),
        message: |_name| "curl -K reads commands from a file".to_owned(),
    },
    ProgramRule {
        names: &["wget"],
        denies: |args| any_arg(args, |arg| arg == "-e" || abbrev(arg, "execute")),
        message: |_name| "wget -e runs wgetrc commands".to_owned(),
    },
];

fn nix_verdict(args: &[String]) -> Verdict {
    // any word, not only the first: a flag's value (--option x) would otherwise hide the subcommand
    args.iter()
        .find(|arg| NIX_DENIED.contains(&arg.as_str()) || *arg == "upgrade-nix")
        .map_or(Verdict::Ok, |sub| {
            deny(format!("nix {sub} runs arbitrary code"))
        })
}

/// What the program and its arguments say, ignoring paths. The config parser uses it too: an `allow` entry that fails here can never match.
#[must_use]
pub fn program_verdict(argv: &[String]) -> Verdict {
    if let Some(malformed) = argv_problem(argv) {
        return deny(malformed);
    }
    let Some((program, operands)) = argv.split_first() else {
        return deny("the request has no command");
    };

    if argv.iter().any(|arg| {
        program_names(arg)
            .iter()
            .any(|name| PRIVILEGE.contains(&name.as_str()))
    }) {
        return Verdict::Manual(
            "a command with sudo never runs from a request. It is shown to the user, who runs it themselves"
                .to_owned(),
        );
    }

    if let Some(reason) = program_reason(program) {
        return deny(format!("{}: {reason}", basename(program)));
    }
    let [name, _unversioned] = program_names(program);

    match name.as_str() {
        "git" => return git_verdict(operands),
        "gh" => return gh_verdict(operands),
        "nix" => return nix_verdict(operands),
        _ => {}
    }

    PROGRAM_RULES
        .iter()
        .find(|rule| rule.names.contains(&name.as_str()) && (rule.denies)(operands))
        .map_or(Verdict::Ok, |rule| deny((rule.message)(&name)))
}

/// Where a request runs and what it may name. `real` resolves symlinks; `resolved` is the program's own real path.
#[derive(Clone, Copy)]
pub struct PolicyCtx<'ctx> {
    pub home: &'ctx str,
    pub root: &'ctx str,
    pub meta: &'ctx str,
    pub ws_dir: &'ctx str,
    /// The workspace's scratch folder, the one place under the meta dir it may name.
    pub tmp: &'ctx str,
    pub cwd: &'ctx str,
    pub real: &'ctx dyn Fn(&str) -> String,
    pub resolved: Option<&'ctx str>,
}

impl std::fmt::Debug for PolicyCtx<'_> {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("PolicyCtx")
            .field("cwd", &self.cwd)
            .finish_non_exhaustive()
    }
}

const HOME_PROTECTED: [&str; 45] = [
    ".bashrc",
    ".bash_profile",
    ".bash_login",
    ".bash_logout",
    ".profile",
    ".zshrc",
    ".zshenv",
    ".zprofile",
    ".zlogin",
    ".zlogout",
    ".inputrc",
    ".xinitrc",
    ".xprofile",
    ".xsession",
    ".gitconfig",
    ".tmux.conf",
    ".vimrc",
    ".local/bin",
    ".config/systemd",
    ".config/autostart",
    ".config/fish",
    ".config/zsh",
    ".config/nvim",
    ".config/tmux",
    ".config/environment.d",
    ".config/home-manager",
    ".config/starship.toml",
    ".ssh",
    ".gnupg",
    ".claude",
    ".claude.json",
    ".aws",
    ".config/gh",
    ".config/overbridge",
    ".config/op",
    ".config/git",
    ".netrc",
    ".git-credentials",
    ".npmrc",
    ".pypirc",
    ".docker",
    ".kube",
    ".password-store",
    ".local/share/keyrings",
    ".config/overbridge",
];
const ETC_PROTECTED: [&str; 5] = [
    "/etc/shadow",
    "/etc/gshadow",
    "/etc/sudoers",
    "/etc/sudoers.d",
    "/etc/ssh",
];
const COMPONENT_PROTECTED: [&str; 4] = [".claude", ".agents", ".ssh", ".gnupg"];
const GIT_GUARDED: [&str; 3] = ["config", "config.worktree", "hooks"];

/// `BASENAME_PROTECTED`: configuration, secret and key file names.
fn basename_protected(name: &str) -> bool {
    let line_end = |letter: char| matches!(letter, '\n' | '\r' | '\u{2028}' | '\u{2029}');
    let dotted =
        |rest: &str| rest.is_empty() || (rest.starts_with('.') && !rest.contains(line_end));

    if [
        "config.yml",
        "overbridge.yml",
        "repos.toml",
        "authorized_keys",
        ".netrc",
    ]
    .contains(&name)
    {
        return true;
    }

    if name.strip_prefix(".env").is_some_and(dotted) {
        return true;
    }

    if ["id_rsa", "id_ed25519", "id_ecdsa", "id_dsa"]
        .iter()
        .find_map(|stem| name.strip_prefix(stem))
        .is_some_and(dotted)
    {
        return true;
    }

    [".pem", ".key", ".p12", ".pfx", ".kdbx"]
        .iter()
        .any(|ending| {
            name.strip_suffix(ending)
                .is_some_and(|head| !head.contains(line_end))
        })
}

fn credential_reason(abs: &str, home: &str) -> Option<String> {
    for rel in HOME_PROTECTED {
        if within(abs, &join(home, rel)) {
            return Some(format!("{abs} is a credential or agent configuration"));
        }
    }

    ETC_PROTECTED
        .iter()
        .any(|path| within(abs, path))
        .then(|| format!("{abs} is a system credential or policy file"))
}

fn name_reason(abs: &str, parts: &[&str]) -> Option<String> {
    if let Some(hit) = parts.iter().find(|part| COMPONENT_PROTECTED.contains(part)) {
        return Some(format!("{abs} is inside a {hit} folder"));
    }

    if basename_protected(parts.last().copied().unwrap_or_default()) {
        return Some(format!("{abs} is a configuration, secret or key file"));
    }

    parts
        .windows(2)
        .any(|pair| {
            matches!(pair, [first, second]
                if first.strip_suffix(".git").is_some() && GIT_GUARDED.contains(second))
        })
        .then(|| format!("{abs} is repository configuration or hooks, which run programs"))
}

/// Why `abs` (absolute, symlinks resolved) is off limits to a request that is not the user's own.
#[must_use]
pub fn protected_reason(abs: &str, ctx: &PolicyCtx<'_>) -> Option<String> {
    let in_tmp = within(abs, ctx.tmp);

    if !in_tmp && within(abs, ctx.meta) {
        return Some(format!("{abs} is overbridge's own state"));
    }
    let parts: Vec<&str> = abs.split('/').filter(|part| !part.is_empty()).collect();

    if let Some(found) = credential_reason(abs, ctx.home).or_else(|| name_reason(abs, &parts)) {
        return Some(found);
    }

    (within(abs, ctx.root) && !within(abs, ctx.ws_dir) && !in_tmp)
        .then(|| format!("{abs} is outside the workspace"))
}

/// The path-like values an argument carries: itself, the value of `--opt=value`, the tail of `-ovalue`.
fn candidates(arg: &str) -> Vec<String> {
    let mut out = vec![arg.to_owned()];
    let equals = if arg.starts_with('-') {
        arg.find('=').filter(|at| *at > 0)
    } else {
        None
    };

    if let Some(at) = equals {
        out.push(
            arg.get(at.saturating_add(1)..)
                .unwrap_or_default()
                .to_owned(),
        );
    } else if short_option_with_tail(arg) {
        out.push(arg.chars().skip(2).collect());
    }

    // `@file` (curl -d @path, gh api -F x=@path) reads the file: check what follows the @ as well
    for known in out.clone() {
        if let Some((_before, after)) = known.split_once('@') {
            out.push(after.to_owned());
        }
    }

    out.retain(|found| !found.is_empty());

    out
}

/// `^-[A-Za-z].`: a short option with something after its letter.
fn short_option_with_tail(arg: &str) -> bool {
    let mut letters = arg.chars();

    letters.next() == Some('-')
        && letters
            .next()
            .is_some_and(|letter| letter.is_ascii_alphabetic())
        && letters
            .next()
            .is_some_and(|tail| !matches!(tail, '\n' | '\r' | '\u{2028}' | '\u{2029}'))
}

/// Every argument checked as a path. Nothing here expands a variable, since no shell runs; `~` is expanded anyway, to be safe.
fn path_verdict(argv: &[String], ctx: &PolicyCtx<'_>) -> Verdict {
    let list = match argv.split_first() {
        Some((program, rest)) if !program.contains('/') => rest,
        Some(_) | None => argv,
    };

    list.iter()
        .flat_map(|arg| candidates(arg))
        .find_map(|found| candidate_reason(&found, ctx))
        .map_or(Verdict::Ok, deny)
}

/// Why one path-like value is off limits, as written and with its symlinks resolved.
fn candidate_reason(found: &str, ctx: &PolicyCtx<'_>) -> Option<String> {
    let expanded = if found == "~" || found.starts_with("~/") {
        join(ctx.home, found.get(1..).unwrap_or_default())
    } else {
        found.to_owned()
    };
    let abs = resolve(ctx.cwd, &expanded);
    let real = (ctx.real)(&abs);

    [abs.as_str(), real.as_str()]
        .into_iter()
        .find_map(|path| protected_reason(path, ctx))
}

/// Whether `argv` may be asked for at all, in `ctx`: ok, never (deny), or sudo (manual).
///
/// The program is judged by the name given and by the real file it resolves to; a program under the overbridge root is
/// agent-written, so it never runs.
#[must_use]
pub fn classify(argv: &[String], ctx: &PolicyCtx<'_>) -> Verdict {
    let program = program_verdict(argv);

    if program != Verdict::Ok {
        return program;
    }

    if let Some(resolved) = ctx.resolved {
        if let Some(reason) = program_reason(resolved) {
            return deny(format!("{}: {reason}", basename(resolved)));
        }

        if within(resolved, ctx.root) {
            return deny(format!(
                "{resolved} is inside the workspaces, so an agent wrote or can write it"
            ));
        }

        if argv
            .first()
            .is_some_and(|name| !name.starts_with('/') && name.contains('/'))
        {
            return deny("a relative program path is not allowed");
        }
    }

    path_verdict(argv, ctx)
}

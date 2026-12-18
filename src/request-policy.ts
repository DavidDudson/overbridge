// What an agent may never ask the user to run. Pure: node:path only, so the config parser can import it.
//
// A request is an argv array that runs with no shell. The deny list is the second line after the user's own click: it holds
// what the approval screen cannot show (a script's contents, what a wrapper launches, a config key that runs a program).
import { basename, isAbsolute, join, resolve, sep } from "node:path";

const ARGV_MAX_ITEMS = 64;
export const ARGV_ITEM_MAX = 4096;
const ARGV_TOTAL_MAX = 32768;
export const WHY_MAX = 1000;

export type Verdict = { kind: "ok" } | { kind: "deny"; reason: string } | { kind: "manual"; reason: string };

const OK: Verdict = { kind: "ok" };

/** A verdict that refuses `argv` for `reason`. */
export const refuse = (reason: string): Verdict => ({ kind: "deny", reason });

const deny = refuse;

/** Why `argv` is not an argv at all, or undefined: a non-empty list of bounded strings with no NUL, whose program is a plain word. */
export function argvProblem(argv: readonly string[]): string | undefined {
  if (argv.length === 0) return "the request has no command";

  if (argv.length > ARGV_MAX_ITEMS) return `at most ${ARGV_MAX_ITEMS} arguments`;

  if (argv.some((a) => a.includes("\0"))) return "an argument holds a NUL byte";

  if (argv.some((a) => a.length > ARGV_ITEM_MAX)) return `an argument is longer than ${ARGV_ITEM_MAX} characters`;

  if (argv.reduce((n, a) => n + a.length, 0) > ARGV_TOTAL_MAX) return "the command is too long";

  if (argv[0]!.trim() === "" || argv[0]!.startsWith("-")) return "the program name is empty or starts with -";

  return undefined;
}

const PRIVILEGE = new Set(["sudo", "sudoedit", "doas", "su", "pkexec", "run0"]);

const group = (names: string, reason: string): [Set<string>, string] => [new Set(names.split(/\s+/)), reason];

/** Program names by why they never run, whoever asks. Compared lower case, with a version suffix (`python3.12`) and `.exe` dropped. */
const PROGRAMS: readonly [Set<string>, string][] = [
  group("sh bash zsh dash ksh mksh fish csh tcsh ash rbash busybox nu pwsh elvish xonsh yash posh", "a shell interpreter runs text the approval cannot show"),
  group(
    "python python2 python3 pypy pypy3 ruby perl php lua luajit node nodejs bun deno tclsh wish osascript awk gawk mawk nawk expect irb pry jshell groovy scala swift ghc runghc ocaml racket guile sbcl rscript julia tsx ts-node",
    "an interpreter runs code the approval cannot show",
  ),
  group(
    "env xargs nohup timeout nice ionice setsid stdbuf time command builtin exec eval watch script chroot unshare nsenter strace ltrace gdb lldb parallel flock chrt taskset setpriv runuser systemd-run unbuffer entr direnv fakeroot proot bwrap firejail",
    "a wrapper launches another program, so the approval would not show what runs",
  ),
  group(
    "make gmake just npm npx pnpm pnpx yarn corepack cargo go gradle gradlew mvn mvnw nx turbo vitest jest tsc pytest rake bundle bundler cmake ninja meson task mise bazel buck2 pip pip3 poetry uv uvx pipx gem composer dotnet nix-shell",
    "a build or task runner runs code the repository defines: use overbridge check",
  ),
  group("sed vi vim nvim view emacs nano ed ex less more man pico micro hx", "it can run a command from inside (sed e, an editor or pager escape): use the Edit tool"),
  group("ssh scp sftp ssh-add ssh-agent ssh-keygen sshpass rsync nc ncat netcat socat telnet docker podman nerdctl lxc machinectl", "remote shells, raw sockets and containers are the user's"),
  group(
    "nix-build nix-env nix-instantiate nix-store home-manager nixos-rebuild darwin-rebuild tmux screen zellij byobu systemctl xdg-open gio open",
    "it builds or activates what a flake or unit defines, or drives the user's terminal session: the user runs it",
  ),
  group("sqlite sqlite3 cpio", "it can run a program from inside (sqlite3 .shell, cpio --rsh-command)"),
  group("gpg gpg2 gpg-agent pass op age sops security secret-tool keyctl", "secret stores and key tools are the user's"),
  group(
    "dd shred wipefs fdisk sfdisk parted mount umount losetup cryptsetup crontab at batch reboot shutdown poweroff halt init telinit passwd chpasswd useradd userdel usermod groupadd visudo kill pkill killall iptables nft ufw chattr",
    "disk, account, scheduler and process-control commands are the user's",
  ),
];

/** The lower-cased base name of a program, then the same without a trailing version (`python3.12` gives `python`). */
const programNames = (program: string): string[] => {
  const base = basename(program).toLowerCase().replace(/\.exe$/, "");

  return [base, base.replace(/[\d.]+$/, "")];
};

function programReason(program: string): string | undefined {
  const candidates = programNames(program);

  if (candidates.some((n) => n.startsWith("mkfs"))) return "making a file system is the user's";

  return PROGRAMS.find(([set]) => candidates.some((n) => set.has(n)))?.[1];
}

/** `--name` or an abbreviation of it that getopt accepts (at least `--` plus 2 letters), without a value. */
const abbrev = (arg: string, name: string): boolean => {
  if (!arg.startsWith("--")) return false;
  const given = arg.slice(2).split("=")[0]!;

  return given.length >= 2 && name.startsWith(given);
};

const beforeDashes = (args: readonly string[]): string[] => {
  const end = args.indexOf("--");

  return end < 0 ? [...args] : args.slice(0, end);
};

const RECURSIVE = (arg: string): boolean => /^-[A-Za-z]*[rR][A-Za-z]*$/.test(arg) || abbrev(arg, "recursive") || arg === "--no-preserve-root";

const GIT_GLOBAL_OK = new Set(["--no-pager", "-P", "--no-optional-locks", "--literal-pathspecs", "--no-lazy-fetch", "--no-advice"]);

const GIT_SUBS = new Set(
  "status log diff show ls-files ls-remote ls-tree rev-parse rev-list describe blame show-ref for-each-ref cat-file count-objects fsck reflog shortlog grep name-rev merge-base fetch pull push commit add restore rm mv merge rebase cherry-pick revert tag branch reset gc stash".split(" "),
);

/** Long options of any git command that run a program or move the repository. */
const GIT_LONG = ["upload-pack", "receive-pack", "exec", "ext-diff", "textconv", "config", "config-env", "git-dir", "work-tree", "output", "open-files-in-pager", "exec-path", "namespace"];

const GIT_PUSH_OK = new Set(["-u", "--set-upstream", "--tags", "--follow-tags", "--no-verify", "--dry-run", "-n", "--quiet", "-q", "--verbose", "-v", "--atomic", "--porcelain", "--progress", "--no-progress", "--all"]);

function gitOptionReason(sub: string, a: string): string | undefined {
  if (GIT_LONG.some((name) => abbrev(a, name))) return `git option ${a} runs a program or moves the repository`;

  if (sub === "grep" && /^-[A-Za-z]*O/.test(a)) return "git grep -O runs a pager program";

  if (sub === "rebase" && (a === "-x" || /^-[A-Za-z]*x/.test(a))) return "git rebase -x runs a command";

  return undefined;
}

function gitPushReason(a: string): string | undefined {
  if (a === "--") return undefined;

  if (a.startsWith("-")) return GIT_PUSH_OK.has(a) ? undefined : `git push ${a} is not allowed (force, delete, mirror, prune and custom programs are the user's)`;

  return a.startsWith("+") || a.startsWith(":") || a.includes(":+") ? "a force or delete refspec (+ref, :ref) never runs" : undefined;
}

function gitVerdict(args: readonly string[]): Verdict {
  let i = 0;

  while (args[i]?.startsWith("-")) {
    if (!GIT_GLOBAL_OK.has(args[i]!)) return deny(`git option ${args[i]} changes configuration, the repository or helper programs: set the request's cwd instead`);
    i++;
  }

  const sub = args[i];

  if (sub === undefined) return deny("git needs a subcommand");

  if (!GIT_SUBS.has(sub)) return deny(`git ${sub} is not one a request may run (aliases, external git-* commands and history rewrites are the user's)`);

  for (const a of beforeDashes(args.slice(i + 1))) {
    const reason = gitOptionReason(sub, a);

    if (reason) return deny(reason);
  }

  if (sub === "push") {
    for (const a of args.slice(i + 1)) {
      const reason = gitPushReason(a);

      if (reason) return deny(reason);
    }
  }

  return OK;
}

const GH_DENIED = new Set(["auth", "config", "alias", "extension", "extensions", "ext", "secret", "ssh-key", "gpg-key", "codespace", "cs", "variable", "ruleset"]);

function ghVerdict(args: readonly string[]): Verdict {
  const words = args.filter((a, i) => !(a === "-R" || a === "--repo" || args[i - 1] === "-R" || args[i - 1] === "--repo" || a.startsWith("--repo=") || a.startsWith("-")));
  const [sub, action] = words;

  if (sub !== undefined && GH_DENIED.has(sub)) return deny(`gh ${sub} handles credentials, aliases or settings: the user's`);

  if (sub === "repo" && action !== undefined && ["delete", "archive", "rename", "transfer", "deploy-key"].includes(action)) return deny(`gh repo ${action} is the user's`);

  return OK;
}

const NIX_DENIED = new Set(["run", "shell", "develop", "eval", "repl", "bundle", "fmt", "build", "profile", "copy", "flake", "store", "daemon", "registry", "upgrade-nix"]);

const FIND_DENIED = new Set(["-exec", "-execdir", "-ok", "-okdir", "-delete", "-fprint", "-fprint0", "-fprintf", "-fls"]);

const TAR_DENIED = ["to-command", "checkpoint-action", "use-compress-program", "rsh-command", "info-script", "new-volume-script"];

const RECURSIVE_CHECKED = new Set(["rm", "chmod", "chown", "chgrp"]);

interface ProgramRule {
  names: readonly string[];
  denies: (args: readonly string[]) => boolean;
  msg: (name: string) => string;
}

const PROGRAM_RULES: readonly ProgramRule[] = [
  { names: [...RECURSIVE_CHECKED], denies: (args) => beforeDashes(args).some(RECURSIVE), msg: (name) => `recursive ${name} never runs from a request` },
  { names: ["find"], denies: (args) => args.some((a) => FIND_DENIED.has(a)), msg: () => "find with -exec, -delete or -fprint never runs from a request" },
  {
    names: ["tar"],
    denies: (args) => args.some((a) => TAR_DENIED.some((o) => abbrev(a, o)) || /^-[A-Za-z]*[IF]/.test(a)),
    msg: () => "tar options that run a program never run from a request",
  },
  {
    names: ["fd"],
    denies: (args) => args.some((a) => a === "-x" || a === "-X" || /^-[A-Za-z]*[xX]/.test(a) || abbrev(a, "exec") || abbrev(a, "exec-batch")),
    msg: () => "fd -x runs a program for each match",
  },
  { names: ["rg"], denies: (args) => args.some((a) => abbrev(a, "pre")), msg: () => "rg --pre runs a program on each file" },
  { names: ["bat", "batcat"], denies: (args) => args.some((a) => abbrev(a, "pager")), msg: () => "bat --pager runs a program" },
  { names: ["zip"], denies: (args) => args.some((a) => a === "-TT" || abbrev(a, "unzip-command")), msg: () => "zip -TT runs a program" },
  { names: ["gcc", "g++", "cc", "c++", "clang", "clang++"], denies: (args) => args.some((a) => a.startsWith("-wrapper")), msg: () => "a compiler -wrapper runs a program" },
  { names: ["curl"], denies: (args) => args.some((a) => a === "-K" || abbrev(a, "config")), msg: () => "curl -K reads commands from a file" },
  { names: ["wget"], denies: (args) => args.some((a) => a === "-e" || abbrev(a, "execute")), msg: () => "wget -e runs wgetrc commands" },
];

function nixVerdict(args: readonly string[]): Verdict {
  // any word, not only the first: a flag's value (--option x) would otherwise hide the subcommand
  const sub = args.find((a) => NIX_DENIED.has(a));

  return sub !== undefined ? deny(`nix ${sub} runs arbitrary code`) : OK;
}

/** What the program and its arguments say, ignoring paths. For the config parser too: an `allow` entry that fails here can never match. */
export function programVerdict(argv: readonly string[]): Verdict {
  const malformed = argvProblem(argv);

  if (malformed) return deny(malformed);
  const [program = "", ...args] = argv;

  if (argv.some((a) => programNames(a).some((n) => PRIVILEGE.has(n)))) {
    return { kind: "manual", reason: "a command with sudo never runs from a request: it is shown to the user, who runs it themselves" };
  }

  const reason = programReason(program);

  if (reason) return deny(`${basename(program)}: ${reason}`);
  const name = programNames(program)[0]!;

  if (name === "git") return gitVerdict(args);

  if (name === "gh") return ghVerdict(args);

  if (name === "nix") return nixVerdict(args);
  const rule = PROGRAM_RULES.find((p) => p.names.includes(name) && p.denies(args));

  return rule ? deny(rule.msg(name)) : OK;
}

/** Where a request runs and what it may name. `real` resolves symlinks (`realPath`); `resolved` is the program's own real path. */
export interface PolicyCtx {
  home: string;
  root: string;
  meta: string;
  ws: string;
  wsDir: string;
  /** The workspace's scratch folder (`wsTmpPath`), the one place under the meta dir it may name. */
  tmp: string;
  cwd: string;
  real?: (p: string) => string;
  resolved?: string;
}

/** Whether `path` is `dir` or inside it. */
export const within = (path: string, dir: string): boolean => path === dir || path.startsWith(dir.endsWith(sep) ? dir : dir + sep);

const HOME_PROTECTED = [".bashrc", ".bash_profile", ".bash_login", ".bash_logout", ".profile", ".zshrc", ".zshenv", ".zprofile", ".zlogin", ".zlogout", ".inputrc", ".xinitrc", ".xprofile", ".xsession", ".gitconfig", ".tmux.conf", ".vimrc", ".local/bin", ".config/systemd", ".config/autostart", ".config/fish", ".config/zsh", ".config/nvim", ".config/tmux", ".config/environment.d", ".config/home-manager", ".config/starship.toml", ".ssh", ".gnupg", ".claude", ".claude.json", ".aws", ".config/gh", ".config/overbridge", ".config/op", ".config/git", ".netrc", ".git-credentials", ".npmrc", ".pypirc", ".docker", ".kube", ".password-store", ".local/share/keyrings"];
const ETC_PROTECTED = ["/etc/shadow", "/etc/gshadow", "/etc/sudoers", "/etc/sudoers.d", "/etc/ssh"];
const COMPONENT_PROTECTED = new Set([".claude", ".agents", ".ssh", ".gnupg"]);
const BASENAME_PROTECTED = /^(?:config\.yml|overbridge\.yml|repos\.toml|authorized_keys|id_(?:rsa|ed25519|ecdsa|dsa)(?:\..*)?|\.env(?:\..*)?|\.netrc|.*\.(?:pem|key|p12|pfx|kdbx))$/;
const GIT_GUARDED = new Set(["config", "config.worktree", "hooks"]);

function credentialReason(abs: string, home: string): string | undefined {
  for (const rel of HOME_PROTECTED) if (within(abs, join(home, rel))) return `${abs} is a credential or agent configuration`;

  for (const p of ETC_PROTECTED) if (within(abs, p)) return `${abs} is a system credential or policy file`;

  return undefined;
}

function nameReason(abs: string, parts: readonly string[]): string | undefined {
  const hit = parts.find((c) => COMPONENT_PROTECTED.has(c));

  if (hit) return `${abs} is inside a ${hit} folder`;

  if (BASENAME_PROTECTED.test(parts[parts.length - 1] ?? "")) return `${abs} is a configuration, secret or key file`;

  for (let i = 0; i < parts.length - 1; i++) {
    if ((parts[i] === ".git" || parts[i]!.endsWith(".git")) && GIT_GUARDED.has(parts[i + 1]!)) return `${abs} is repository configuration or hooks, which run programs`;
  }

  return undefined;
}

/** Why `abs` (absolute, symlinks resolved) is off limits to a request that is not the user's own, or undefined. */
export function protectedReason(abs: string, ctx: Pick<PolicyCtx, "home" | "root" | "meta" | "wsDir" | "tmp">): string | undefined {
  const inTmp = within(abs, ctx.tmp);

  if (!inTmp && within(abs, ctx.meta)) return `${abs} is overbridge's own state`;
  const found = credentialReason(abs, ctx.home) ?? nameReason(abs, abs.split(sep).filter(Boolean));

  if (found) return found;

  if (within(abs, ctx.root) && !within(abs, ctx.wsDir) && !inTmp) return `${abs} is outside the workspace`;

  return undefined;
}

/** The path-like values an argument carries: itself, the value of `--opt=value`, the tail of `-ovalue`. */
function candidates(arg: string): string[] {
  const out = [arg];
  const eq = arg.startsWith("-") ? arg.indexOf("=") : -1;

  if (eq > 0) out.push(arg.slice(eq + 1));
  else if (/^-[A-Za-z]./.test(arg)) out.push(arg.slice(2));

  // `@file` (curl -d @path, gh api -F x=@path) reads the file: check what follows the @ as well
  for (const c of [...out]) {
    const at = c.indexOf("@");

    if (at >= 0) out.push(c.slice(at + 1));
  }

  return out.filter((c) => c !== "");
}

/** Every argument checked as a path: a reason, or undefined. Nothing here expands a variable, since no shell runs; `~` is expanded anyway, to be safe. */
function pathVerdict(argv: readonly string[], ctx: PolicyCtx): Verdict {
  const real = ctx.real ?? ((p: string) => p);
  const list = argv[0]!.includes("/") ? argv : argv.slice(1);

  for (const arg of list) {
    for (const c of candidates(arg)) {
      const expanded = c === "~" || c.startsWith("~/") ? join(ctx.home, c.slice(1)) : c;
      const abs = resolve(ctx.cwd, expanded);

      for (const p of new Set([abs, real(abs)])) {
        const reason = protectedReason(p, ctx);

        if (reason) return deny(reason);
      }
    }
  }

  return OK;
}

/**
 * Whether `argv` may be asked for at all, in `ctx`: ok, never (deny), or sudo (manual: shown to the user, never run). The
 * program is judged by the name given and by the real file it resolves to; a program under the overbridge root is
 * agent-written, so it never runs.
 */
export function classify(argv: readonly string[], ctx: PolicyCtx): Verdict {
  const program = programVerdict(argv);

  if (program.kind !== "ok") return program;

  if (ctx.resolved !== undefined) {
    const reason = programReason(ctx.resolved);

    if (reason) return deny(`${basename(ctx.resolved)}: ${reason}`);

    if (within(ctx.resolved, ctx.root)) return deny(`${ctx.resolved} is inside the workspaces, so an agent wrote or can write it`);

    if (isAbsolute(argv[0]!) === false && argv[0]!.includes("/")) return deny("a relative program path is not allowed");
  }

  return pathVerdict(argv, ctx);
}

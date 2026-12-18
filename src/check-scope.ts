import { splitCommand } from "./split-command";

/** Finds an `overbridge check` command that runs the whole suite instead of what the branch changed. */

export const ScopeRule = {
  RunManyAll: "run-many-all",
  RunManyTooMany: "run-many-too-many",
  AffectedAll: "affected-all",
  UnscopedTest: "unscoped-test",
  SkipCache: "skip-cache",
} as const;

export type ScopeRule = (typeof ScopeRule)[keyof typeof ScopeRule];

export interface ScopeRefusal {
  rule: ScopeRule;
  /** Why the run is unscoped, naming the words that make it so. */
  reason: string;
  /** The nx target, when the command names one; it fills in the suggested `nx affected`. */
  target?: string;
}

const TEST_TARGETS = new Set(["test", "test:unit"]);
const SHELLS = new Set(["sh", "bash", "zsh", "dash", "ksh"]);
const RUNNERS = new Set(["npx", "pnpx", "bunx"]);
const PACKAGE_MANAGERS = new Set(["pnpm", "npm", "yarn", "bun"]);
const EXEC_SUBCOMMANDS = new Set(["exec", "dlx", "x"]);
const TEST_RUNNERS = new Set(["vitest", "jest"]);

/** Package manager flags that take the next word as their value (pnpm's `-w` is a switch, so it is not here). */
const PM_VALUE_FLAGS = new Set(["-C", "--dir", "--prefix", "--filter", "-F", "--cwd", "--workspace"]);

/** Programs that run the rest of their words as a command, with the flags that take a value and how many positionals come first. */
const PREFIXES = new Map<string, { valueFlags: ReadonlySet<string>; positionals: number }>([
  ["time", { valueFlags: new Set(), positionals: 0 }],
  ["command", { valueFlags: new Set(), positionals: 0 }],
  ["exec", { valueFlags: new Set(["-a"]), positionals: 0 }],
  ["nohup", { valueFlags: new Set(), positionals: 0 }],
  ["nice", { valueFlags: new Set(["-n"]), positionals: 0 }],
  ["timeout", { valueFlags: new Set(["-s", "-k", "--signal", "--kill-after"]), positionals: 1 }],
  ["xargs", { valueFlags: new Set(["-I", "-n", "-P", "-L", "-d", "-E", "-s"]), positionals: 0 }],
  ["setsid", { valueFlags: new Set(), positionals: 0 }],
  ["ionice", { valueFlags: new Set(["-c", "-n", "-p", "-P", "-u"]), positionals: 0 }],
  ["stdbuf", { valueFlags: new Set(["-i", "-o", "-e"]), positionals: 0 }],
  ["sudo", { valueFlags: new Set(["-u", "-g", "-h", "-p", "-C", "-D", "-R", "-T"]), positionals: 0 }],
  ["corepack", { valueFlags: new Set(), positionals: 0 }],
  ["cross-env", { valueFlags: new Set(), positionals: 0 }],
  ["dotenv", { valueFlags: new Set(["-e", "-c", "-p", "-v"]), positionals: 0 }],
]);

/** Programs whose `-c`/`--command`/`--run` value (or the words after `--`) is a command line: `nix develop -c`, `nix-shell --run`. */
const COMMAND_FLAG_PROGRAMS = new Set(["nix", "nix-shell", "nix-develop", "devenv", "mise", "direnv", "overbridge", "asdf", "fnm", "volta", "proto"]);
const COMMAND_FLAGS = new Set(["-c", "--command", "--run"]);

/** Interpreters run on a script: the script's name stands in for the program (`node node_modules/.bin/ng`, `node …/@angular/cli/bin/ng.js`). */
const SCRIPT_INTERPRETERS = new Set(["node", "nodejs", "bun", "deno"]);
const INTERPRETER_VALUE_FLAGS = new Set(["-r", "--require", "--import", "--loader", "--experimental-loader", "-e", "--eval", "-p", "--print", "--cwd", "--env-file", "--conditions", "-C"]);

/** Test runner and nx flags that take the next word as their value, so a path there is not a test filter. */
const TEST_VALUE_FLAGS = new Set(["--config", "-c", "--reporter", "--outputFile", "--project", "--root", "-r", "--dir", "--base", "--head", "--environment", "--pool", "--shard", "--configuration", "--testNamePattern", "-t", "--include"]);

const MAX_UNWRAP_DEPTH = 8;
const SKIP_CACHE = /^--skip-?nx-?cache(?:=(?!false$).*)?$/i;
const SKIP_CACHE_ENV = /^NX_SKIP_NX_CACHE=(?!false$|0$|$)/i;
const SPEC_FILE = /\.(?:spec|test)\.[cm]?[jt]sx?$/;
const SCOPED_TEST_FLAG = /^--(?:changed|related|onlyChanged|findRelatedTests|testFile|testPathPattern)(?:=|$)|^-o$/;
const PROJECTS_FLAG = /^(?:-p|--projects)(?:=(.*))?$/;
const TARGETS_FLAG = /^(?:-t|--targets?)(?:=(.*))?$/;

const basename = (word: string) => word.split("/").pop() ?? word;
const isAssignment = (word: string) => /^[A-Za-z_]\w*=/.test(word);

/**
 * `cmd` split into simple commands. splitCommand refuses redirects and substitutions, so those are retried with the
 * redirects dropped and each substitution split out as its own command, and split on spaces as a last resort.
 */
function segmentsOf(cmd: string): string[][] {
  const split = splitCommand(cmd);

  if ("segments" in split) {
    return split.segments;
  }

  const flattened = cmd.replace(/\$\(|[<>]\(|`|\)/g, " ; ").replace(/\d*(?:>>?|<)&?\s*[^\s;&|()]+/g, " ");
  const retried = splitCommand(flattened);

  if ("segments" in retried) {
    return retried.segments;
  }

  return flattened
    .split(/&&|\|\||;|\||\n/)
    .map((part) => part.trim().split(/\s+/).map((w) => w.replace(/^['"]|['"]$/g, "")).filter(Boolean))
    .filter((words) => words.length > 0);
}

interface SplitEnv {
  env: string[];
  rest: string[];
}

/** `words` without its leading `VAR=value` assignments and `env` wrapper; the assignments come back in `env`. */
function stripEnv(words: readonly string[]): SplitEnv {
  const start = words.findIndex((w) => !isAssignment(w));
  const lead = start < 0 ? [...words] : words.slice(0, start);
  const rest = start < 0 ? [] : words.slice(start);

  if (basename(rest[0] ?? "") !== "env") {
    return { env: lead, rest };
  }

  const at = firstPositional(rest, 1, new Set(["-u", "--unset", "-C", "--chdir", "-S", "--split-string"]));
  const inner = stripEnv(rest.slice(at));

  return { env: [...lead, ...inner.env], rest: inner.rest };
}

function firstPositional(words: readonly string[], from: number, valueFlags: ReadonlySet<string>): number {
  const at = words.slice(from).findIndex((w, i, rest) => {
    const previous = i > 0 ? rest[i - 1] : undefined;

    return !w.startsWith("-") && !(previous !== undefined && valueFlags.has(previous));
  });

  return at < 0 ? words.length : from + at;
}

export interface Invocation {
  env: string[];
  program: string;
  args: string[];
  /** A package script (`pnpm test`) rather than a binary. */
  isPackageScript: boolean;
  /** The package manager a package script ran through (`pnpm` in `pnpm build`). */
  manager?: string;
  /** The manager's own flags before the script (`--filter web`, `-C dir`), which pick where it runs. */
  managerFlags?: string[];
}

/**
 * The words a wrapper runs as its command, or undefined when `program` is no such wrapper: `direnv exec <dir> cmd`, `overbridge shell [repo] -- cmd`
 * (never `overbridge check`, the sanctioned path), `nix develop -c cmd`, `nix-shell --run "cmd"`, `devenv shell -- cmd`, `mise exec -- cmd`.
 */
function wrappedCommand(program: string, rest: readonly string[]): string[] | undefined {
  if (!COMMAND_FLAG_PROGRAMS.has(program)) return undefined;

  const sub = rest[firstPositional(rest, 1, new Set())];

  if (program === "overbridge" && sub !== "shell") return undefined;

  if (program === "direnv") {
    if (sub !== "exec") return undefined;
    const at = firstPositional(rest, rest.indexOf("exec") + 1, new Set());

    return rest.slice(at + 1);
  }

  const flag = rest.findIndex((w, i) => i > 0 && COMMAND_FLAGS.has(w));

  if (flag >= 0) {
    const value = rest[flag + 1];

    // the value is a command line (`--run "nx build"`) or, for nix develop, the program's own words
    return value === undefined ? [] : program === "nix-shell" || /\s/.test(value) ? ["sh", "-c", value] : rest.slice(flag + 1);
  }

  const dash = rest.indexOf("--");

  return dash >= 0 ? rest.slice(dash + 1) : undefined;
}

/** `node ./node_modules/.bin/ng build`: the script's name (no directory, no `.js`) and the words after it. */
function interpretedScript(program: string, rest: readonly string[]): { program: string; args: string[] } | undefined {
  if (!SCRIPT_INTERPRETERS.has(program)) return undefined;

  const at = firstPositional(rest, program === "deno" ? 2 : 1, INTERPRETER_VALUE_FLAGS);
  const script = rest[at];

  // `bun test`, `bun x` and `bun run` are the package manager's, not a script
  if (script === undefined || !/[\\/]|\.[cm]?[jt]s$/.test(script)) return undefined;

  return { program: basename(script).replace(/\.[cm]?[jt]s$/, ""), args: rest.slice(at + 1) };
}

/** Every command a shell command line runs, quote-aware and unwrapped as `invocations` does. */
export const commandInvocations = (cmd: string): Invocation[] => segmentsOf(cmd).flatMap((words) => invocations(words));

/** The package runner (`npx`, `pnpm dlx`, `bun x`, `npm exec` ...) a shell command line runs in command position, unwrapped like `invocations`; undefined when it runs none. Quoted text never matches. */
export const runnerIn = (cmd: string): string | undefined => segmentsOf(cmd).map((words) => runnerOf(words)).find((r) => r !== undefined);

/** The package runner a package manager's own words start (`dlx`, `bun x`, `npm exec`), or undefined. */
function managerRunner(program: string, rest: readonly string[]): string | undefined {
  const sub = rest[firstPositional(rest, 1, PM_VALUE_FLAGS)];

  return (sub === "dlx" && program !== "bun") || (program === "bun" && sub === "x") || (program === "npm" && sub === "exec") ? `${program} ${sub}` : undefined;
}

/** The runner inside a `sh -c` script, or undefined. */
function shellScriptRunner(rest: readonly string[], depth: number): string | undefined {
  const flag = rest.findIndex((w, i) => i > 0 && /^-[a-z]*c[a-z]*$/.test(w));
  const script = flag < 0 ? undefined : rest[flag + 1];

  return script === undefined ? undefined : segmentsOf(script).map((w) => runnerOf(w, depth + 1)).find((r) => r !== undefined);
}

function runnerOf(argv: readonly string[], depth = 0): string | undefined {
  const { rest } = stripEnv(argv);
  const program = basename(rest[0] ?? "");

  if (!program || depth > MAX_UNWRAP_DEPTH) {
    return undefined;
  }

  if (SHELLS.has(program)) return shellScriptRunner(rest, depth);

  const inner = wrappedCommand(program, rest);

  if (inner) return runnerOf(inner, depth + 1);

  const prefix = PREFIXES.get(program);

  if (prefix) {
    return runnerOf(rest.slice(firstPositional(rest, 1, prefix.valueFlags) + prefix.positionals), depth + 1);
  }

  if (RUNNERS.has(program)) {
    return program;
  }

  return PACKAGE_MANAGERS.has(program) ? managerRunner(program, rest) : undefined;
}

/** Every command `argv` runs, unwrapped from shells, env prefixes, runners, package managers and prefixes such as `timeout`. */
export function invocations(argv: readonly string[], depth = 0): Invocation[] {
  const { env, rest } = stripEnv(argv);
  const program = basename(rest[0] ?? "");
  const unwrap = (words: readonly string[]) => invocations([...env, ...words], depth + 1);

  if (!program || depth > MAX_UNWRAP_DEPTH) {
    return [];
  }

  if (SHELLS.has(program)) {
    const flag = rest.findIndex((w, i) => i > 0 && /^-[a-z]*c[a-z]*$/.test(w));
    const shellScript = flag < 0 ? undefined : rest[flag + 1];

    return shellScript === undefined ? [] : segmentsOf(shellScript).flatMap(unwrap);
  }

  const inner = wrappedCommand(program, rest);

  if (inner) return unwrap(inner);

  const prefix = PREFIXES.get(program);

  if (prefix) {
    const at = firstPositional(rest, 1, prefix.valueFlags);

    return unwrap(rest.slice(at + prefix.positionals));
  }

  const script = interpretedScript(program, rest);

  if (script) return [{ env, program: script.program, args: script.args, isPackageScript: false }];

  if (RUNNERS.has(program)) {
    return unwrap(rest.slice(firstPositional(rest, 1, new Set(["-p", "--package"]))));
  }

  if (PACKAGE_MANAGERS.has(program)) {
    return packageManagerCalls(program, env, rest, unwrap);
  }

  return [{ env, program, args: rest.slice(1), isPackageScript: false }];
}

function packageManagerCalls(program: string, env: string[], rest: readonly string[], unwrap: (words: readonly string[]) => Invocation[]): Invocation[] {
  const at = firstPositional(rest, 1, PM_VALUE_FLAGS);
  const sub = rest[at];

  if (sub === undefined) {
    return [];
  }

  if (EXEC_SUBCOMMANDS.has(sub)) {
    return unwrap(rest.slice(firstPositional(rest, at + 1, PM_VALUE_FLAGS)));
  }

  // `yarn workspace <name> <script>` runs the script in one package
  if (program === "yarn" && sub === "workspace") {
    return unwrap([program, ...rest.slice(at + 2)]);
  }

  if (sub === "run" || sub === "run-script") {
    const nameAt = firstPositional(rest, at + 1, PM_VALUE_FLAGS);
    const name = rest[nameAt];

    return name === undefined ? [] : [packageCall(env, name, rest.slice(nameAt + 1), program, [...rest.slice(1, at), ...rest.slice(at + 1, nameAt)])];
  }

  // `bun test` is bun's own runner, not a script
  if (program === "bun" && sub === "test") {
    return [{ env, program: "bun test", args: rest.slice(at + 1), isPackageScript: false }];
  }

  return [packageCall(env, sub, rest.slice(at + 1), program, rest.slice(1, at))];
}

/** `pnpm nx …` runs the nx binary and `pnpm vitest …` the runner; any other name is a package script. */
function packageCall(env: string[], name: string, args: string[], manager?: string, managerFlags: string[] = []): Invocation {
  const call: Invocation = { env, program: name, args, isPackageScript: name !== "nx" && !TEST_RUNNERS.has(name) };

  if (manager && call.isPackageScript) call.manager = manager;

  if (managerFlags.length && call.isPackageScript) call.managerFlags = managerFlags;

  return call;
}

/** The values of a list flag (`-p a,b`, `-p a b`, `--projects=a,b`), split on commas; undefined when the flag is absent. */
function flagValues(args: readonly string[], flag: RegExp): string[] | undefined {
  const lists = args.flatMap((w, i) => {
    const m = flag.exec(w);

    if (!m) {
      return [];
    }

    if (m[1] !== undefined) {
      return [[m[1]]];
    }

    const tail = args.slice(i + 1);
    const end = tail.findIndex((x) => x.startsWith("-"));

    return [end < 0 ? tail : tail.slice(0, end)];
  });

  return lists.length ? lists.flat().flatMap((v) => v.split(",")).map((v) => v.trim()).filter(Boolean) : undefined;
}

/**
 * A path that names a spec file or a folder below the project root. `.` and `./` are the whole project, and a word
 * starting with `@` or holding `:` is an nx project or target (`@scope/app`, `@scope/app:test`), not a path.
 */
function isNarrowPath(word: string): boolean {
  const trimmed = word.replace(/^\.\//, "").replace(/\/+$/, "");
  const isProjectName = word.startsWith("@") || word.includes(":");

  return SPEC_FILE.test(word) || (word.includes("/") && !isProjectName && trimmed !== "" && trimmed !== ".");
}

/** The values of every `--include=<glob>` and `--include <glob>`, whole: a brace glob keeps its commas. */
function includeValues(args: readonly string[]): string[] {
  return args.flatMap((w, i) => {
    if (w.startsWith("--include=")) {
      return [w.slice("--include=".length)];
    }

    const next = args[i + 1];

    return w === "--include" && next !== undefined && !next.startsWith("-") ? [next] : [];
  });
}

/** The spec or test marker and extension that end a glob's file name: `.spec.ts`, `.{spec,test}.ts`, `.spec.{ts,tsx}`, `.ts`. */
const GLOB_SUFFIX = /\.(?:\{?(?:spec|test)\b.*|[cm]?[jt]sx?|\{[^}]*\})$/i;

/**
 * An `--include` glob that picks out particular files: a file stem with no wildcard (`**\/a.spec.ts`,
 * `**\/{a,b}.spec.ts`), or a literal folder path two levels deep (`libs/app/**`). A glob that can match every spec
 * (`**\/*.spec.ts`, `**\/*.component.spec.ts`, `src/**\/*.spec.ts`) or is negated (`!…`) is not narrow.
 */
function isNarrowInclude(glob: string): boolean {
  if (glob.startsWith("!")) {
    return false;
  }

  const segments = glob.replace(/^\.\//, "").split("/");
  const stem = (segments.pop() ?? "").replace(GLOB_SUFFIX, "");
  const folders = segments.findIndex((s) => /[*?{]/.test(s));
  const literalFolders = folders < 0 ? segments.length : folders;

  return (stem !== "" && !/[*?[]|[!+@]\(/.test(stem)) || literalFolders >= 2;
}

/** A test run narrowed to changed files, related files, or named spec files or folders. */
function testScoped(args: readonly string[]): boolean {
  const includes = includeValues(args);

  // every `--include` must be narrow: runners union them, so one match-everything glob runs every test
  if (includes.length > 0 && includes.every(isNarrowInclude)) {
    return true;
  }

  return args.some((w, i) => {
    const previous = i > 0 ? args[i - 1] : undefined;
    const isFlagValue = previous !== undefined && TEST_VALUE_FLAGS.has(previous);

    return SCOPED_TEST_FLAG.test(w) || w === "related" || (!w.startsWith("-") && !isFlagValue && isNarrowPath(w));
  });
}

const unscopedTestRefusal = (what: string, target: string): ScopeRefusal => ({
  rule: ScopeRule.UnscopedTest,
  reason: `${what} runs every test`,
  target,
});

function runManyRefusal(args: readonly string[], maxProjects: number, targets: readonly string[]): ScopeRefusal | undefined {
  const target = targets[0] ?? "<target>";
  const projects = flagValues(args, PROJECTS_FLAG);

  if (!projects?.length || args.includes("--all")) {
    return { rule: ScopeRule.RunManyAll, reason: "nx run-many with no -p/--projects runs every project", target };
  }

  const pattern = projects.find((p) => p.includes("*") || p.startsWith("tag:"));

  if (pattern !== undefined) {
    return { rule: ScopeRule.RunManyTooMany, reason: `nx run-many -p ${pattern} is a pattern that can match any number of projects`, target };
  }

  if (projects.length > maxProjects) {
    return { rule: ScopeRule.RunManyTooMany, reason: `nx run-many -p lists ${projects.length} projects, over the cap of ${maxProjects} (check-scope.max-projects)`, target };
  }

  const test = targets.find((t) => TEST_TARGETS.has(t));

  return test && !testScoped(withoutProjects(args)) ? unscopedTestRefusal(`nx run-many -t ${test}`, test) : undefined;
}

/** `args` without `-p`/`--projects` and their values, which pick projects and narrow no test. */
function withoutProjects(args: readonly string[]): string[] {
  return args.filter((w, i) => {
    const owner = args.slice(0, i + 1).findLast((x) => x.startsWith("-"));

    return !PROJECTS_FLAG.test(w) && !(owner !== undefined && owner !== w && PROJECTS_FLAG.test(owner) && !owner.includes("="));
  });
}

function nxRefusal(args: readonly string[], maxProjects: number): ScopeRefusal | undefined {
  const sub = args[firstPositional(args, 0, new Set())];
  const targets = flagValues(args, TARGETS_FLAG) ?? [];

  if (sub === "run-many") {
    return runManyRefusal(args, maxProjects, targets);
  }

  // `affected:test` is the older spelling of `affected -t test`
  if (sub === "affected" || sub?.startsWith("affected:")) {
    const target = targets[0] ?? sub.split(":")[1] ?? "<target>";

    return args.includes("--all") ? { rule: ScopeRule.AffectedAll, reason: "nx affected --all runs every project", target } : undefined;
  }

  // `nx run app:test` and `nx test app`: the word after the subcommand names the project, not a test path
  const subAt = args.indexOf(sub ?? "");
  const projectAt = firstPositional(args, subAt + 1, new Set());
  const runTarget = sub === "run" ? args[projectAt] : undefined;
  const named = runTarget === undefined ? sub : runTarget.split(":").slice(1).join(":");
  const filters = args.filter((_, i) => i !== subAt && i !== projectAt);

  return named && TEST_TARGETS.has(named) && !testScoped(filters) ? unscopedTestRefusal(`nx ${named}`, named) : undefined;
}

type Env = Readonly<Record<string, string | undefined>>;

/** The `NX_SKIP_NX_CACHE=…` a call runs with: its own last assignment, else the inherited value; undefined when the cache stays on. */
function skipCacheEnv(call: Invocation, inherited: Env): string | undefined {
  const own = call.env.findLast((w) => w.startsWith("NX_SKIP_NX_CACHE="));
  const effective = own ?? (inherited.NX_SKIP_NX_CACHE === undefined ? undefined : `NX_SKIP_NX_CACHE=${inherited.NX_SKIP_NX_CACHE}`);

  if (effective === undefined || !SKIP_CACHE_ENV.test(effective)) {
    return undefined;
  }

  return own ?? `${effective} in the environment`;
}

function callRefusal(call: Invocation, maxProjects: number, inherited: Env): ScopeRefusal | undefined {
  const skip = call.args.find((w) => SKIP_CACHE.test(w)) ?? skipCacheEnv(call, inherited);

  if (skip) {
    return { rule: ScopeRule.SkipCache, reason: `${skip} turns off the nx cache, so every project runs again` };
  }

  if (call.program === "nx") {
    return nxRefusal(call.args, maxProjects);
  }

  if (call.isPackageScript) {
    return TEST_TARGETS.has(call.program) && !testScoped(call.args) ? unscopedTestRefusal(`the ${call.program} script`, call.program) : undefined;
  }

  if (TEST_RUNNERS.has(call.program)) {
    return testScoped(call.args) ? undefined : unscopedTestRefusal(call.program, "test");
  }

  return undefined;
}

/**
 * Why `argv` is not scoped to the branch's changes, or undefined when it is. `inherited` is the environment the
 * command starts with, read for `NX_SKIP_NX_CACHE`. Best effort: it reads common forms, not every shell construct.
 */
export function scopeRefusal(argv: readonly string[], maxProjects: number, inherited: Env = {}): ScopeRefusal | undefined {
  return invocations(argv)
    .map((call) => callRefusal(call, maxProjects, inherited))
    .find((r) => r !== undefined);
}

/** Why `command` is unscoped and what to run instead; `headline` is the first line. */
export function refusalMessage(headline: string, refusal: ScopeRefusal): string {
  const target = refusal.target ?? "<target>";

  return [
    headline,
    `  ${refusal.reason}.`,
    "CI runs the full suite, so scope the check to what the branch changed, such as:",
    `  nx affected -t ${target} --base=origin/<base>`,
    "  vitest run --changed origin/<base>",
    "  the same test command with --changed origin/<base> (after -- for a package script), --related <file>, --include <spec glob> or spec file paths",
    "where origin/<base> is the PR's base branch (the stack base on a stacked layer, else the default branch); for a layer below that is not pushed yet, use its local branch name.",
  ].join("\n");
}

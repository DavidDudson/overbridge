/**
 * The native tools that replace calling the overbridge CLI through an agent's Bash tool.
 *
 * One table drives three things, so they cannot drift: the MCP server's tool list (`mcp.ts`), the argv each call
 * runs, and the guard's refusal, which names the exact tool and arguments for a Bash call it recognises
 * (`guardAdvice`). A command with no entry here is allowed until it has one: the ban widens as rows are added.
 *
 * Pure, and importing only `json.ts`: the guard loads it on every tool call.
 */

/** The MCP server's name, so Claude's tool names are `mcp__overbridge__<tool>`. */
import { isJsonBoolean, isJsonString, type JsonObject } from "./json";

export const MCP_SERVER = "overbridge";
export const MCP_PREFIX = "mcp__" + MCP_SERVER + "__";

/** Who may call a tool: a workspace's agent, the orchestrator, or either. Mirrors what each guard lets a Bash call do. */
export type Scope = "any" | "workspace" | "orchestrator";

export interface Positional {
  name: string;
  description: string;
  /** A required word; an optional one before it is left out when the call has fewer words. */
  required?: boolean;
  /** Takes every remaining word, as an array. */
  rest?: boolean;
  /** The words are one text: joined with spaces, and passed after `--`. */
  text?: boolean;
}

export interface Flag {
  name: string;
  description: string;
  type: "boolean" | "string";
}

export interface ToolSpec {
  /** The MCP tool's name. */
  tool: string;
  /** The CLI words it replaces: `["item", "view"]`. */
  cli: readonly string[];
  /** Other spellings of the first word: `st` for `status`. */
  alias?: string;
  description: string;
  positionals: readonly Positional[];
  flags: readonly Flag[];
  /** The CLI's `--json` flag: the tool always passes it, and a Bash call's own is dropped. */
  json?: boolean;
  /** Never writes anything outside overbridge's own state. */
  readOnly: boolean;
  scope: Scope;
}

const flag = (name: string, description: string, type: Flag["type"] = "string"): Flag => ({ name, description, type });
const word = (name: string, description: string, required = false): Positional => ({ name, description, required });
const repoWord = word("repo", "Repo name; omit when the workspace holds one repo");

const spec = (s: Omit<ToolSpec, "positionals" | "flags" | "readOnly" | "scope"> & Partial<Pick<ToolSpec, "positionals" | "flags" | "readOnly" | "scope">>): ToolSpec => ({
  positionals: [],
  flags: [],
  readOnly: false,
  scope: "any",
  ...s,
});

export const TOOLS: readonly ToolSpec[] = [
  spec({ tool: "status", cli: ["status"], alias: "st", description: "Claims, heads, gh-stack position, dirty and iceboxed state of this workspace; all=true lists every workspace.", flags: [flag("all", "Every workspace, not only this one", "boolean")], json: true, readOnly: true }),
  spec({ tool: "ahead", cli: ["ahead"], description: "Workspaces whose branch holds commits main lacks.", json: true, readOnly: true, scope: "orchestrator" }),
  spec({ tool: "whoami", cli: ["whoami"], description: "The workspace for this session.", readOnly: true }),
  spec({ tool: "prereqs", cli: ["prereqs"], description: "Fails unless the skills overbridge's skills depend on are installed.", readOnly: true, scope: "workspace" }),
  spec({ tool: "ext", cli: ["ext"], description: "Extra instructions for a skill phase from skill-extensions and the repo's .overbridge/ext; empty when none. skill=list lists every file.", positionals: [word("skill", "Skill name, or 'list'", true), word("phase", "Phase name")], readOnly: true }),
  spec({ tool: "skill_begin", cli: ["skill", "begin"], description: "A skill's preamble in one call: prereqs, workspace, claims, the non-empty ext phases and config, as JSON {ok, workspace, claim, ext, config}; a failed step is {ok:false, step, done, next}.", positionals: [word("skill", "Skill name", true)], flags: [flag("phase", "Comma-separated ext phases to read"), flag("config", "Comma-separated extra config keys (project-management.name is always read)")], readOnly: true }),
  spec({ tool: "phase", cli: ["phase"], description: "Record where this workspace's work is (plan, implement, mob-review) for the sidebar; clear=true removes it.", positionals: [word("phase", "plan, implement or mob-review")], flags: [flag("stack", "Layer, as n/m"), flag("clear", "Remove the phase", "boolean")], scope: "workspace" }),
  spec({
    tool: "start",
    cli: ["start"],
    description: "Open a workspace for a work item (repo + id), for a task with no item (repo + task + prompt), or for a stack (repo + stack=true + ids, bottom first). Returns once its tab is open.",
    positionals: [word("repo", "Repo name", true), { name: "ids", description: "Work item id, or ids bottom first with stack=true", rest: true }],
    flags: [flag("prompt", "First prompt for the new agent"), flag("task", "Slug for work with no item"), flag("stack", "ids are a stack, bottom first", "boolean"), flag("name", "Workspace name for a stack"), flag("here", "Re-bind this workspace instead of opening one", "boolean"), flag("agent", "claude or agy"), flag("zero-comments", "The new workspace's agent adds no comments and edits no README or docs", "boolean"), flag("no-zero-comments", "Turn zero-comments mode off for the new workspace, over the repo's agent.zero-comments", "boolean")],
  }),
  spec({ tool: "send", cli: ["send"], description: "Type text into a workspace's agent pane and submit it. Quoting is not an issue: text is passed as one argument.", positionals: [word("workspace", "Workspace name", true), { name: "text", description: "The message", required: true, text: true }], scope: "orchestrator" }),
  spec({ tool: "tab", cli: ["tab"], description: "Open a workspace's tab when it has none, else focus it.", positionals: [word("workspace", "Workspace name", true)], flags: [flag("prompt", "Prompt for the agent when the tab opens")], scope: "orchestrator" }),
  spec({ tool: "rm", cli: ["rm"], description: "Remove a workspace and its worktrees; refuses unsaved work unless force=true.", positionals: [word("workspace", "Workspace name", true)], flags: [flag("force", "Remove despite unsaved work", "boolean")], scope: "orchestrator" }),
  spec({ tool: "cleanup", cli: ["cleanup"], description: "What each workspace and orphan folder is fit for: remove, review, rebind, ask or keep. Removes nothing.", flags: [flag("no-fetch", "Skip the fetch", "boolean")], json: true, readOnly: true, scope: "orchestrator" }),
  spec({ tool: "prs_triage", cli: ["prs", "triage"], description: "Every open PR of the user's with what is handling it: silenced, claimed, watched, waiting, pickup or unregistered.", readOnly: true, scope: "orchestrator" }),
  spec({ tool: "worklist", cli: ["worklist", "show"], description: "The Tickets tab's cached work list.", readOnly: true, scope: "orchestrator" }),
  spec({ tool: "pr_checks", cli: ["pr-checks"], description: "The PR's checks (name, state, bucket, link) from the server's shared read.", positionals: [repoWord], flags: [flag("pr", "PR number; default: this branch's PR")], readOnly: true }),
  spec({ tool: "checkout", cli: ["checkout"], alias: "co", description: "Claim and switch to a branch, PR number (#12) or PR URL; a stacked PR pulls its whole stack.", positionals: [repoWord, word("ref", "Branch, #pr or URL", true)], scope: "workspace" }),
  spec({ tool: "release", cli: ["release"], description: "Drop a branch's claim and detach the worktree in place. cleanup=true with a reason also marks the workspace ready for cleanup: use it when the work ends with no PR.", positionals: [repoWord], flags: [flag("cleanup", "Also mark the workspace ready for cleanup", "boolean"), flag("reason", "Why the workspace can go (with cleanup)"), flag("items", "Comma-separated follow-up item ids you filed (with cleanup)")] }),
  spec({ tool: "cleanup_mark", cli: ["cleanup", "mark"], description: "Mark this workspace ready for cleanup because it ended with no PR to ship (scope check said SPLIT, tickets filed, spike done, duplicate closed, blocked, abandoned). A clean workspace then reads as remove, with your reason; a commit, push or PR clears the mark.", flags: [flag("reason", "Why the workspace can go"), flag("items", "Comma-separated follow-up item ids you filed")], scope: "workspace" }),
  spec({ tool: "cleanup_unmark", cli: ["cleanup", "unmark"], description: "Take back this workspace's ready-for-cleanup mark.", scope: "workspace" }),
  spec({ tool: "pr_record", cli: ["pr"], description: "Record the open PR against this workspace after gh pr create.", positionals: [repoWord], scope: "workspace" }),
  spec({ tool: "pr_context", cli: ["pr", "context"], description: "The PR's context bundle from the server's cache: unresolved review threads (id, author, bot, text, path, line, hunk), reviews, failing checks with a log tail, conflict facts, with its age. fresh=true reads GitHub again; full=true keeps whole bodies.", positionals: [repoWord], flags: [flag("pr", "PR number; default: this branch's PR"), flag("fresh", "Read GitHub again instead of the held bundle", "boolean"), flag("full", "Whole comment bodies, hunks and log tails", "boolean")], json: true, readOnly: true }),
  spec({ tool: "pr_reply", cli: ["pr", "reply"], description: "Reply to a bot's review thread on a PR this workspace claims; audited.", positionals: [word("thread", "Thread id", true)], flags: [flag("body", "Reply text")], scope: "workspace" }),
  spec({ tool: "pr_resolve", cli: ["pr", "resolve"], description: "Resolve a bot's review thread on a PR this workspace claims; audited.", positionals: [word("thread", "Thread id", true)], scope: "workspace" }),
  spec({ tool: "item_view", cli: ["item", "view"], description: "{id,title,url} of a work item.", positionals: [word("id", "Item id", true)], readOnly: true }),
  spec({ tool: "item_brief", cli: ["item", "brief"], description: "One JSON document for a work item: title, body, newest comments, lineage, open PRs and branches naming it, the workspaces claiming it and its proposed branch. On failure {ok:false,step,done,next}.", positionals: [word("id", "Item id", true)], flags: [flag("fresh", "Read live, ignoring the cache", "boolean")], readOnly: true }),
  spec({ tool: "item_from_branch", cli: ["item", "from-branch"], description: "The item id a branch names, or null when it names none (default: current branch).", positionals: [word("branch", "Branch")], readOnly: true }),
  spec({ tool: "item_branch", cli: ["item", "branch"], description: "A branch name for an item.", positionals: [word("id", "Item id", true)], flags: [flag("title", "Item title")], readOnly: true }),
  spec({ tool: "item_assigned", cli: ["item", "assigned"], description: "Open items assigned to the user.", readOnly: true }),
  spec({ tool: "item_create", cli: ["item", "create"], description: "File a work item.", flags: [flag("title", "Title"), flag("body", "Body"), flag("parent", "Parent item id"), flag("tech-debt", "File under the tech-debt container", "boolean")], scope: "workspace" }),
  spec({ tool: "item_close", cli: ["item", "close"], description: "Close an item (done) or comment on it (partial) and file the gap under the same parent. Safe to rerun; on failure returns {ok:false,step,done,next}.", positionals: [word("id", "Item id", true)], flags: [flag("done", "Close the item", "boolean"), flag("partial", "Leave it open and comment", "boolean"), flag("gap", "What was left undone; filed as a new item under the same parent")], scope: "workspace" }),
  spec({ tool: "item_edit", cli: ["item", "edit"], description: "Replace a work item's body.", positionals: [word("id", "Item id", true)], flags: [flag("body", "New body")], scope: "workspace" }),
  spec({ tool: "config_get", cli: ["config", "get"], description: "One resolved config value.", positionals: [word("key", "Config key", true)], readOnly: true }),
  spec({ tool: "config_show", cli: ["config", "show"], description: "The resolved config.", readOnly: true }),
  spec({ tool: "config_check", cli: ["config", "check"], description: "Validate the repo's overbridge.yml.", readOnly: true }),
  spec({ tool: "review_plan", cli: ["review", "plan"], description: "mob-review's scope as JSON: writes diff.patch and files.txt, says whose code it is, picks the panel.", flags: [flag("base", "Base ref"), flag("out", "Output dir"), flag("trigger", "What started the panel: ship-pr, review-pr or manual")], readOnly: true, scope: "workspace" }),
  spec({ tool: "review_aggregate", cli: ["review", "aggregate"], description: "Merge the persona outputs in a dir: dedupe, rank, coverage table.", positionals: [word("dir", "Scratch dir holding <persona>.json", true)], flags: [flag("own", "The branch is the user's own", "boolean"), flag("theirs", "The branch is someone else's", "boolean")], scope: "workspace" }),
  spec({ tool: "review_stats", cli: ["review", "stats"], description: "Each reviewer's runs, hit rate and findings.", flags: [flag("days", "Window in days"), flag("repo", "Only this repo"), flag("ws", "Only this workspace")], json: true, readOnly: true, scope: "workspace" }),
  spec({ tool: "review_outcome", cli: ["review", "outcome"], description: "Record which of the panel's findings you fixed or skipped (ids from the aggregate summary), so review stats can rate each reviewer.", positionals: [word("dir", "Scratch dir holding plan.json and aggregate.json", true)], flags: [flag("fixed", "Comma-separated finding ids"), flag("skipped", "Comma-separated finding ids"), flag("confirmed", "Comma-separated finding ids a later check or review confirmed"), flag("contradicted", "Comma-separated finding ids a later check or review contradicted")], scope: "workspace" }),
  spec({ tool: "review_mark", cli: ["review", "mark"], description: "Record this tree as reviewed so a repeat panel run on it is skipped.", scope: "workspace" }),
  spec({ tool: "ship_prepare", cli: ["ship", "prepare"], description: "ship-pr's state as JSON: branch, claim, stack, item, commits ahead, PR, ownership.", readOnly: true, scope: "workspace" }),
  spec({ tool: "sync_main", cli: ["sync-main"], description: "Merge (or rebase onto) the default branch; stops at the first conflict, never pushes.", flags: [flag("rebase", "Rebase instead of merge", "boolean")], scope: "workspace" }),
  spec({ tool: "stack_verify", cli: ["stack", "verify"], description: "Line lower stack branches up with origin and check a push drops nothing.", flags: [flag("fix", "Fix what it finds", "boolean"), flag("below", "Comma-separated branches")], scope: "workspace" }),
  spec({ tool: "ci_rerun", cli: ["ci", "rerun"], description: "Rerun one failed check, within the 2-rerun budget.", positionals: [repoWord], flags: [flag("check", "Check name")], scope: "workspace" }),
  spec({ tool: "history", cli: ["history"], description: "Where this workspace's time went.", flags: [flag("by", "repo, commands, total, prs, skills, queue, denials, reviews or calls"), flag("hours", "Window in hours"), flag("idle", "Include idle", "boolean"), flag("tool", "With --by calls: bash, repl or all"), flag("slower-than", "With --by calls|commands: keep calls slower than this (30s, 1m)"), flag("larger-than", "With --by calls: keep calls whose output is over this many characters (50k)"), flag("failed", "With --by calls|commands: keep failed or denied", "boolean"), flag("retried", "With --by calls: keep calls the next call repeated", "boolean")], json: true, readOnly: true }),
  spec({ tool: "repo_ls", cli: ["repo", "ls"], description: "The registered repos.", readOnly: true }),
  spec({ tool: "repo_add", cli: ["repo", "add"], description: "Register a repo by name and ssh URL.", positionals: [word("name", "Repo name", true), word("url", "Clone URL", true)] }),
  spec({ tool: "review_hold", cli: ["review", "hold"], description: "Hold a review environment's findings from a scratch dir for the user to post.", positionals: [word("dir", "Scratch dir holding <persona>.json", true)], flags: [flag("summary", "One-paragraph summary")], scope: "workspace" }),
  spec({ tool: "gh_issues", cli: ["gh", "issues"], description: "Issues and PRs together in one GraphQL call from the server's shared cache (says its age); fresh=true reads live.", positionals: [{ name: "numbers", description: "Issue or PR numbers", required: true, rest: true }], flags: [flag("repo", "owner/name"), flag("fields", "Comma-separated fields"), flag("fresh", "Read live", "boolean")], readOnly: true }),
];

/**
 * Forms that stay shell, with why. They are never banned: the guard never refuses them and the MCP server has no tool for them.
 * `check` runs the user's heavy command and streams for up to the queue's time limit (an MCP call has no stream, no
 * partial output on a kill and no process group to stop), and its output is piped through `tail` under `pipefail` by
 * the agent; `shell` runs an arbitrary command line, which only the Bash tool's quoting and redirections express.
 */
export const STAYS_SHELL: readonly { cli: string; why: string }[] = [
  { cli: "check", why: "it runs the repo's heavy command in its dev shell, streams output and is killed by process group on a timeout: that is a Bash call, not a request/response tool" },
  { cli: "shell", why: "it runs an arbitrary command line in the repo's dev shell, which only the Bash tool can express" },
];

/**
 * Commands with no tool yet: allowed, and the reason, so the table says what is left. Moving one into TOOLS widens the ban.
 * `ci wait` and `ci logs`, `start --many` and the request channel wait on their own branches; each becomes a row when it lands.
 */
export const PLANNED: readonly { cli: string; why: string }[] = [
  { cli: "ci wait", why: "the guard lets it run only for a watch-started turn or a PR the watch skips; the tool must apply the same rule" },
  { cli: "relaunch", why: "launch settings; own-workspace and flag checks to carry over" },
  { cli: "model", why: "launch settings" },
  { cli: "app", why: "starts and stops the repo's apps" },
  { cli: "sync", why: "fetches every bare repo; user and orchestrator" },
  { cli: "repo unlock", why: "audited privileged command" },
  { cli: "repo under", why: "audited privileged command" },
  { cli: "scratch-tree", why: "audited privileged command" },
  { cli: "watch", why: "read-only forms only for agents" },
  { cli: "gh", why: "the other bulk reads: pr-state, linked, prs, search" },
  { cli: "artifacts", why: "writes a file the user reads" },
  { cli: "top", why: "user panels" },
  { cli: "stats", why: "export" },
  { cli: "icebox", why: "user and orchestrator" },
  { cli: "thaw", why: "user and orchestrator" },
];

export type Advice =
  | { kind: "native"; tool: string; args: JsonObject; spec: ToolSpec }
  | { kind: "shell"; why: string }
  | { kind: "planned"; why: string }
  | { kind: "unmapped"; why: string };

/** The tool's full MCP name. */
export const mcpName = (tool: string) => MCP_PREFIX + tool;

/** A tool call as Claude shows it, for a refusal: `mcp__overbridge__status {"all":true}`. */
export const callText = (tool: string, args: JsonObject) => mcpName(tool) + " " + JSON.stringify(args);

const matches = (s: ToolSpec, words: readonly string[]): boolean => s.cli.every((w, i) => (i === 0 && s.alias === words[0]) || words[i] === w);

/** The spec for the CLI words (after `overbridge`), longest prefix first. */
export function specFor(words: readonly string[]): ToolSpec | undefined {
  return TOOLS.filter((s) => matches(s, words)).sort((a, b) => b.cli.length - a.cli.length)[0];
}

/** Why `words` could not become tool arguments, or the arguments. */
export function toArgs(s: ToolSpec, rest: readonly string[]): { args: JsonObject } | { why: string } {
  const args: JsonObject = {};
  const flagged: JsonObject = {};
  const words: string[] = [];

  for (let i = 0; i < rest.length; i++) {
    const w = rest[i]!;

    if (w === "--") {
      words.push(...rest.slice(i + 1));
      break;
    }

    if (!w.startsWith("-") || w === "-") {
      words.push(w);
      continue;
    }

    const [raw, inline] = w.includes("=") ? [w.slice(0, w.indexOf("=")), w.slice(w.indexOf("=") + 1)] : [w, undefined];
    const name = raw.replace(/^--?/, "");
    const f = s.flags.find((x) => x.name === name) ?? (name === "a" && s.flags.find((x) => x.name === "all")) ?? undefined;

    if (name === "json" && s.json) continue;

    if (!f) return { why: "the flag " + raw + " has no tool argument" };

    if (f.type === "boolean") {
      flagged[f.name] = true;
      continue;
    }

    const value = inline ?? rest[++i];

    if (value === undefined) return { why: raw + " needs a value" };
    flagged[f.name] = value;
  }

  const required = s.positionals.filter((p) => p.required).length;
  const optional = Math.max(0, Math.min(s.positionals.length - required, words.length - required));
  let used = 0;
  let skipOptional = s.positionals.length - required - optional;

  for (const p of s.positionals) {
    if (!p.required && skipOptional > 0) {
      skipOptional--;
      continue;
    }

    if (p.rest) {
      args[p.name] = words.slice(used);
      used = words.length;
    } else if (p.text) {
      args[p.name] = words.slice(used).join(" ");
      used = words.length;
    } else if (used < words.length) {
      args[p.name] = words[used++];
    } else if (p.required) {
      return { why: "missing " + p.name };
    }
  }

  if (used < words.length) return { why: "extra words " + words.slice(used).join(" ") };

  // positionals first, then flags, in the order the tool lists them
  return { args: { ...args, ...flagged } };
}

/** The CLI argv a tool call runs, from validated `args`; the reverse of `toArgs`. A string if an argument is wrong. */
export function toArgv(s: ToolSpec, args: JsonObject): { argv: string[] } | { why: string } {
  const known = new Set([...s.positionals.map((p) => p.name), ...s.flags.map((f) => f.name)]);
  const extra = Object.keys(args).find((k) => !known.has(k));

  if (extra) return { why: "unknown argument " + extra };

  const argv = [...s.cli];
  const tail: string[] = [];

  for (const f of s.flags) {
    const v = args[f.name];

    if (v === undefined || v === null || v === false) continue;

    if (f.type === "boolean") {
      if (!isJsonBoolean(v) || !v) return { why: f.name + " must be a boolean" };
      argv.push("--" + f.name);
    } else if (isJsonString(v) && v !== "") {
      argv.push("--" + f.name, v);
    } else {
      return { why: f.name + " must be a non-empty string" };
    }
  }

  for (const p of s.positionals) {
    const v = args[p.name];

    if (v === undefined || v === null) {
      if (p.required) return { why: "missing " + p.name };
      continue;
    }

    if (p.rest) {
      const words = Array.isArray(v) ? v.filter((x): x is string => isJsonString(x) && x !== "") : undefined;

      if (!Array.isArray(v) || words?.length !== v.length) return { why: p.name + " must be an array of strings" };

      if (p.required && !words.length) return { why: "missing " + p.name };
      tail.push(...words);
    } else if (isJsonString(v) && v !== "") {
      if (p.text) tail.push("--", v);
      else if (v.startsWith("-")) return { why: p.name + " must not start with -" };
      else tail.push(v);
    } else {
      return { why: p.name + " must be a non-empty string" };
    }
  }

  if (s.json) argv.push("--json");

  return { argv: [...argv, ...tail] };
}

/** What to do instead of the CLI words `words` (everything after `overbridge`). */
export function adviceFor(words: readonly string[]): Advice | undefined {
  if (!words.length) return undefined;

  const stay = STAYS_SHELL.find((s) => s.cli === words[0]);

  if (stay) return { kind: "shell", why: stay.why };

  const s = specFor(words);

  if (s) {
    const got = toArgs(s, words.slice(s.cli.length));

    return "args" in got ? { kind: "native", tool: s.tool, args: got.args, spec: s } : { kind: "unmapped", why: got.why };
  }

  const planned = PLANNED.find((p) => p.cli.split(" ").every((w, i) => words[i] === w));

  return { kind: "planned", why: planned?.why ?? "no tool yet" };
}

/** Whether a caller of kind `who` may use `s`. */
export const allowedFor = (s: ToolSpec, who: "workspace" | "orchestrator") => s.scope === "any" || s.scope === who;

export interface Coverage {
  native: number;
  shell: number;
  open: number;
  share: number;
}

/** Counts of CLI calls by `<sub> [action]` label, split by what the table does with each. */
export function coverage(counts: Readonly<Record<string, number>>): Coverage {
  let native = 0;
  let shell = 0;
  let open = 0;

  for (const [label, n] of Object.entries(counts)) {
    const words = label.split(" ");
    const a = adviceFor(words);

    // history labels are the subcommand alone: it counts when it has a tool and none of its forms is still planned
    const whole = words.length === 1 && TOOLS.some((t) => t.cli[0] === words[0] || t.alias === words[0]) && !PLANNED.some((p) => p.cli.split(" ")[0] === words[0]);

    if (a?.kind === "native" || (a?.kind === "unmapped" && specFor(words)) || whole) native += n;
    else if (a?.kind === "shell") shell += n;
    else open += n;
  }

  const movable = native + open;

  return { native, shell, open, share: movable ? native / movable : 1 };
}

export const NATIVE_MODES = ["off", "nudge", "ban"] as const;

export type NativeMode = (typeof NATIVE_MODES)[number];

/** The root `native-tools` block and who is asking. `loaded`: this session's tool server is running, so a ban cannot strand the agent. */
export interface NativePolicy {
  mode: NativeMode;
  /** CLI forms (`status`, `item view`) or tool names that stay allowed through Bash. */
  allow: readonly string[];
  who: "workspace" | "orchestrator";
  loaded: boolean;
}

export interface NativeVerdict {
  /** Refuse the call, with this. */
  block?: string;
  /** Let it run and tell the agent this. */
  advice?: string;
}

/** The tool calls that replace each recognised `overbridge` invocation (the words after the program), apart from the allowed ones. */
export function replacements(invocations: readonly (readonly string[])[], policy: Pick<NativePolicy, "allow" | "who">): string[] {
  const out: string[] = [];

  for (const words of invocations) {
    const a = adviceFor(words);

    if (a?.kind !== "native" || !allowedFor(a.spec, policy.who)) continue;

    if (policy.allow.includes(a.spec.cli.join(" ")) || policy.allow.includes(a.tool)) continue;
    out.push(callText(a.tool, a.args));
  }

  return out;
}

/** What to do about a command's `overbridge` invocations under `policy`. */
export function nativeVerdict(invocations: readonly (readonly string[])[], policy: NativePolicy): NativeVerdict {
  if (policy.mode === "off") return {};
  const calls = replacements(invocations, policy);

  if (!calls.length) return {};

  const how = "call the native tool, not the CLI through Bash: " + calls.join("; ") + ". It returns the result directly (JSON where the CLI printed JSON), so there is nothing to quote or pipe to jq.";

  if (policy.mode === "ban" && policy.loaded) return { block: how + " (overbridge check and overbridge shell stay Bash; the user can keep a form in Bash with native-tools.allow in config.yml)" };

  if (policy.mode === "ban") return { advice: how + " This session did not load the tools (it started before they existed): relaunch it with overbridge relaunch to get them." };

  return { advice: how };
}

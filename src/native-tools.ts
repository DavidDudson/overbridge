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
import { isJsonBoolean, isJsonNumber, isJsonObject, isJsonString, type JsonObject, type JsonValue } from "./json";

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
  /** A number or key (an item id, an issue number): a JSON number is accepted as well as a string. */
  numeric?: boolean;
  /** A working value for the schema description and the example in an error. */
  example?: JsonValue;
}

export interface Flag {
  name: string;
  description: string;
  /** A string flag that is an id: a JSON number is accepted as well as a string or key. */
  numeric?: boolean;
  /** `number`: a number or numeric string (hours, a PR number); `list`: an array of words or one comma-separated string. */
  type: "boolean" | "string" | "number" | "list";
  example?: JsonValue;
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

const flag = (name: string, description: string, type: Flag["type"] = "string", example?: JsonValue): Flag => (example === undefined ? { name, description, type } : { name, description, type, example });
const word = (name: string, description: string, required = false, example?: JsonValue): Positional => (example === undefined ? { name, description, required } : { name, description, required, example });

/** An item id or number: `123`, `"123"` or a key such as `"ENG-123"`. */
const idWord = (name: string, description: string, required = false): Positional => ({ name, description, required, numeric: true, example: "123" });

/** A flag that is an item id or key: a number, a numeric string or a key such as "ENG-1". */
const idFlag = (name: string, description: string, example: JsonValue): Flag => ({ name, description, type: "string", numeric: true, example });

const prFlag = flag("pr", "PR number, such as 12 (default: this branch's PR)", "number", 12);
const repoWord = word("repo", "Repo name; omit when the workspace holds one repo");

const spec = (s: Omit<ToolSpec, "positionals" | "flags" | "readOnly" | "scope"> & Partial<Pick<ToolSpec, "positionals" | "flags" | "readOnly" | "scope">>): ToolSpec => ({
  positionals: [],
  flags: [],
  readOnly: false,
  scope: "any",
  ...s,
});

/** The fields `gh issues --fields` takes; a test keeps it equal to the CLI's list. */
export const GH_FIELDS = ["number", "kind", "repo", "title", "state", "url", "labels", "author", "updatedAt", "closedAt", "mergedAt", "body", "isDraft", "head", "base", "headSha", "mergeable", "mergeStateStatus", "reviewDecision", "checks", "unresolved", "closes", "closedBy"] as const;

/** The groupings `history --by` takes; a test keeps it equal to the CLI's list. */
export const HISTORY_BY = ["repo", "commands", "total", "prs", "skills", "queue", "usage", "machine", "denials", "errors", "reviews", "patterns", "output", "retries", "repl", "chains", "failures", "scripts", "gates", "cache", "blocked", "hooks", "jobs", "calls", "context"] as const;

export const TOOLS: readonly ToolSpec[] = [
  spec({ tool: "status", cli: ["status"], alias: "st", description: "Claims, heads, gh-stack position, dirty and iceboxed state of this workspace; all=true lists every workspace. A dirty worktree also lists changed (git status --porcelain lines, at most 50), so no separate git status is needed.", flags: [flag("all", "Every workspace, not only this one", "boolean")], json: true, readOnly: true }),
  spec({ tool: "ahead", cli: ["ahead"], description: "Workspaces whose branch holds commits main lacks.", json: true, readOnly: true, scope: "orchestrator" }),
  spec({ tool: "whoami", cli: ["whoami"], description: "The workspace for this session; from the orchestrator root, which is in none, says so instead of failing.", readOnly: true }),
  spec({ tool: "prereqs", cli: ["prereqs"], description: "Fails unless the skills overbridge's skills depend on are installed.", readOnly: true, scope: "workspace" }),
  spec({ tool: "ext", cli: ["ext"], description: "Extra instructions for a skill phase from skill-extensions and the repo's .overbridge/ext; empty when none. skill=list lists every file.", positionals: [word("skill", "Skill name, or 'list'", true), word("phase", "Phase name")], readOnly: true }),
  spec({ tool: "skill_begin", cli: ["skill", "begin"], description: "A skill's preamble in one call: prereqs, workspace, claims, the non-empty ext phases and config, as JSON {ok, workspace, claim, ext, config}; a failed step is {ok:false, step, done, next}.", positionals: [word("skill", "Skill name", true)], flags: [flag("phase", "Ext phases to read, as an array or comma-separated", "list", ["plan", "implement"]), flag("config", "Extra config keys (project-management.name is always read), as an array or comma-separated", "list", ["commands.test"])], readOnly: true }),
  spec({ tool: "phase", cli: ["phase"], description: "Record where this workspace's work is (plan, implement, mob-review) for the sidebar; clear=true removes it.", positionals: [word("phase", "plan, implement or mob-review", false, "implement")], flags: [flag("stack", "Layer, as n/m", "string", "2/3"), flag("clear", "Remove the phase", "boolean")], scope: "workspace" }),
  spec({
    tool: "start",
    cli: ["start"],
    description: "Open a workspace for a work item (repo + id), for a task with no item (repo + task + prompt), or for a stack (repo + stack=true + ids, bottom first). Returns once its tab is open.",
    positionals: [word("repo", "Repo name", true), { name: "ids", description: "Work item id, or ids bottom first with stack=true", rest: true, numeric: true, example: ["123"] }],
    flags: [flag("prompt", "First prompt for the new agent"), flag("task", "Slug for work with no item"), flag("stack", "ids are a stack, bottom first", "boolean"), flag("name", "Workspace name for a stack"), flag("here", "Re-bind this workspace instead of opening one", "boolean"), flag("unique", "Stamp the branch name with the time even when the plain name is free", "boolean"), flag("agent", "claude or agy"), flag("zero-comments", "The new workspace's agent adds no comments and edits no README or docs", "boolean"), flag("no-zero-comments", "Turn zero-comments mode off for the new workspace, over the repo's agent.zero-comments", "boolean")],
  }),
  spec({ tool: "send", cli: ["send"], description: "Type text into a workspace's agent pane and submit it. Quoting is not an issue: text is passed as one argument.", positionals: [word("workspace", "Workspace name", true), { name: "text", description: "The message", required: true, text: true }], scope: "orchestrator" }),
  spec({ tool: "block", cli: ["block"], description: "Freeze a workspace like icebox until another workspace merges (on), or until a PR anyone opened merges, fails CI or conflicts (on-pr); it is then thawed with what changed. Give exactly one of on and on-pr. An agent may block only its own workspace.", positionals: [word("workspace", "Workspace to freeze", true)], flags: [flag("on", "Workspace whose merge it waits on"), flag("on-pr", "PR it waits on, as owner/name#number or its URL", "string", "acme/app#12")] }),
  spec({ tool: "tab", cli: ["tab"], description: "Open a workspace's tab when it has none, else focus it.", positionals: [word("workspace", "Workspace name", true)], flags: [flag("prompt", "Prompt for the agent when the tab opens")], scope: "orchestrator" }),
  spec({ tool: "rm", cli: ["rm"], description: "Remove a workspace and its worktrees; refuses unsaved work unless force=true.", positionals: [word("workspace", "Workspace name", true)], flags: [flag("force", "Remove despite unsaved work", "boolean")], scope: "orchestrator" }),
  spec({ tool: "cleanup", cli: ["cleanup"], description: "What each workspace and orphan folder is fit for: remove, review, rebind, ask or keep. Removes nothing.", flags: [flag("no-fetch", "Skip the fetch", "boolean")], json: true, readOnly: true, scope: "orchestrator" }),
  spec({ tool: "prs_triage", cli: ["prs", "triage"], description: "Every open PR of the user's with what is handling it: silenced, claimed, watched, waiting, pickup or unregistered.", readOnly: true, scope: "orchestrator" }),
  spec({ tool: "worklist", cli: ["worklist", "show"], description: "The Tickets tab's cached work list.", readOnly: true, scope: "orchestrator" }),
  spec({ tool: "guard_propose", cli: ["guard", "propose"], description: "Propose a change to the root config.yml (a guard rule, a default such as defaults.agent.zero-comments, any root-only block) for the user to apply. Read the root config.yml first with the Read tool, so the diff's context lines match. Use it whenever the user asks for a config.yml change or the same rule keeps blocking you: never tell the user to edit config.yml by hand, and never work around the rule. why is shown to the user labelled as yours. diff is the change as a unified diff of config.yml (headers --- a/config.yml and +++ b/config.yml); it is checked against the current file and parsed as a root config, and a bad diff still saves the reason: fix it with guard_draft, never by proposing again. Only the user applies it (overbridge guard apply <id>). Not for commands: a blocked command goes through overbridge request.", flags: [flag("why", "Which setting or rule, what it changes and why it is safe", "string", "Turn on defaults.agent.zero-comments: the user asked for it"), flag("diff", "A unified diff of config.yml, as text", "string", "--- a/config.yml\n+++ b/config.yml\n@@ -1 +1,3 @@\n version: 1\n+defaults:\n+  agent: { zero-comments: true }\n"), flag("patch", "A file holding the diff, instead of diff")] }),
  spec({ tool: "guard_draft", cli: ["guard", "draft"], description: "Attach a fixed diff to a proposal this workspace (or the orchestrator) made, when guard_propose saved it without one. Re-read the root config.yml first. An admin workspace may draft any proposal.", positionals: [word("proposal", "Proposal id or a unique prefix of it", true, "3f2a9c1b")], flags: [flag("diff", "A unified diff of config.yml, as text", "string", "--- a/config.yml\n+++ b/config.yml\n@@ -1 +1,2 @@\n version: 1\n+reap: false\n"), flag("patch", "A file holding the diff, instead of diff")] }),
  spec({ tool: "guard_ls", cli: ["guard", "ls"], description: "Open config.yml change proposals: id, status, who asked, age, first line of the reason.", readOnly: true }),
  spec({ tool: "guard_show", cli: ["guard", "show"], description: "One proposal: the reason and the diff its patch makes to the current config.yml.", positionals: [word("proposal", "Proposal id or a unique prefix of it", true, "3f2a9c1b")], readOnly: true }),
  spec({ tool: "pr_checks", cli: ["pr-checks"], description: "The PR's checks (name, state, bucket, link) from the server's shared read.", positionals: [repoWord], flags: [prFlag], readOnly: true }),
  spec({ tool: "checkout", cli: ["checkout"], alias: "co", description: "Claim and switch to a branch, PR number (#12) or PR URL; a stacked PR pulls its whole stack.", positionals: [repoWord, word("ref", "Branch, #pr or URL", true)], scope: "workspace" }),
  spec({ tool: "release", cli: ["release"], description: "Drop a branch's claim and detach the worktree in place. cleanup=true with a reason also marks the workspace ready for cleanup: use it when the work ends with no PR.", positionals: [repoWord], flags: [flag("cleanup", "Also mark the workspace ready for cleanup", "boolean"), flag("reason", "Why the workspace can go (with cleanup)"), flag("items", "Comma-separated follow-up item ids you filed (with cleanup)")] }),
  spec({ tool: "cleanup_mark", cli: ["cleanup", "mark"], description: "Mark this workspace ready for cleanup because it ended with no PR to ship (scope check said SPLIT, tickets filed, spike done, duplicate closed, blocked, abandoned). A clean workspace then reads as remove, with your reason; a commit, push or PR clears the mark.", flags: [flag("reason", "Why the workspace can go"), flag("items", "Comma-separated follow-up item ids you filed")], scope: "workspace" }),
  spec({ tool: "local_review_ready", cli: ["local-review", "ready"], description: "Mark this workspace's committed work as done and awaiting the user's local review, in place of asking \"should I ship?\": the sidebar lists it with your summary. Then mark the riskiest chunks with local_review_risk and end the turn. A commit or PR clears the mark.", flags: [flag("summary", "One line: what the work does", "string", "Adds the local review section to the sidebar")], scope: "workspace" }),
  spec({ tool: "local_review_risk", cli: ["local-review", "risk"], description: "After local_review_ready, mark a chunk of the branch diff with the most risk, the core of the change, so the user's local review starts there. One call per chunk, a few per review at most.", flags: [flag("file", "Path of the changed file, relative to the repo", "string", "src/app.ts"), flag("lines", "New-file line or range the chunk covers; omit to mark the whole file", "string", "40-72"), flag("why", "One line: what makes this chunk risky", "string", "Rewrites the retry loop that every request goes through"), flag("repo", "Claimed repo; omit when the workspace holds one", "string", "app")], scope: "workspace" }),
  spec({ tool: "local_review_clear", cli: ["local-review", "clear"], description: "Take back this workspace's awaiting-local-review mark.", scope: "workspace" }),
  spec({ tool: "cleanup_unmark", cli: ["cleanup", "unmark"], description: "Take back this workspace's ready-for-cleanup mark.", scope: "workspace" }),
  spec({ tool: "pr_record", cli: ["pr"], description: "Record the open PR against this workspace after gh pr create.", positionals: [repoWord], scope: "workspace" }),
  spec({ tool: "pr_context", cli: ["pr", "context"], description: "The PR's context bundle from the server's cache: unresolved review threads (id, author, bot, text, path, line, hunk), reviews, failing checks with a log tail, conflict facts, with its age. fresh=true reads GitHub again; full=true keeps whole bodies.", positionals: [repoWord], flags: [prFlag, flag("fresh", "Read GitHub again instead of the held bundle", "boolean"), flag("full", "Whole comment bodies, hunks and log tails", "boolean")], json: true, readOnly: true }),
  spec({ tool: "pr_status", cli: ["pr", "status"], description: "One JSON line to decide a PR's next step: behind/ahead and conflicts, whether HEAD is pushed, checks grouped (failed with class, log tail and reruns left; gates; pending), unresolved threads split bot/human, reviews in flight, watch state and the next action with its command. Read from the server's cached bundle; fresh=true reads GitHub again. On failure {ok:false, step, done, next}.", positionals: [repoWord], flags: [prFlag, flag("fresh", "Read GitHub again instead of the held bundle", "boolean")], readOnly: true }),
  spec({ tool: "pr_reply", cli: ["pr", "reply"], description: "Reply to a bot's review thread on a PR this workspace claims; audited.", positionals: [word("thread", "Thread id", true)], flags: [flag("body", "Reply text", "string", "Claude says: Resolved")], scope: "workspace" }),
  spec({ tool: "pr_resolve", cli: ["pr", "resolve"], description: "Resolve a bot's review thread on a PR this workspace claims; audited.", positionals: [word("thread", "Thread id", true)], scope: "workspace" }),
  spec({ tool: "item_view", cli: ["item", "view"], description: "{id,title,url} of a work item.", positionals: [idWord("id", "Item id: a number or key", true)], readOnly: true }),
  spec({ tool: "item_brief", cli: ["item", "brief"], description: "One JSON document for a work item: title, body, newest comments, lineage, open PRs and branches naming it, the workspaces claiming it and its proposed branch. On failure {ok:false,step,done,next}.", positionals: [idWord("id", "Item id: a number or key", true)], flags: [flag("fresh", "Read live, ignoring the cache", "boolean")], readOnly: true }),
  spec({ tool: "item_from_branch", cli: ["item", "from-branch"], description: "The item id a branch names, or null when it names none (default: current branch).", positionals: [word("branch", "Branch")], readOnly: true }),
  spec({ tool: "item_branch", cli: ["item", "branch"], description: "A branch name for an item.", positionals: [idWord("id", "Item id: a number or key", true)], flags: [flag("title", "Item title")], readOnly: true }),
  spec({ tool: "item_assigned", cli: ["item", "assigned"], description: "Open items assigned to the user.", readOnly: true }),
  spec({ tool: "item_create", cli: ["item", "create"], description: "File a work item.", flags: [flag("title", "Title", "string", "Fix the login redirect"), flag("body", "Body", "string", "Steps to reproduce."), idFlag("parent", "Parent item id: a number or key", "100"), flag("tech-debt", "File under the tech-debt container", "boolean")], scope: "workspace" }),
  spec({ tool: "item_close", cli: ["item", "close"], description: "Close an item (done) or comment on it (partial) and file the gap under the same parent. Safe to rerun; on failure returns {ok:false,step,done,next}.", positionals: [idWord("id", "Item id: a number or key", true)], flags: [flag("done", "Close the item", "boolean", true), flag("partial", "Leave it open and comment", "boolean"), flag("gap", "What was left undone; filed as a new item under the same parent")], scope: "workspace" }),
  spec({ tool: "item_edit", cli: ["item", "edit"], description: "Replace a work item's body.", positionals: [idWord("id", "Item id: a number or key", true)], flags: [flag("body", "New body", "string", "The new body text.")], scope: "workspace" }),
  spec({ tool: "config_get", cli: ["config", "get"], description: "One resolved config value.", positionals: [word("key", "Config key", true)], readOnly: true }),
  spec({ tool: "config_show", cli: ["config", "show"], description: "The resolved config.", readOnly: true }),
  spec({ tool: "config_check", cli: ["config", "check"], description: "Validate the repo's overbridge.yml.", readOnly: true }),
  spec({ tool: "review_plan", cli: ["review", "plan"], description: "mob-review's scope as JSON: writes diff.patch and files.txt, says whose code it is, picks the panel.", flags: [flag("base", "Base ref"), flag("out", "Output dir"), flag("trigger", "What started the panel: ship-pr, review-pr or manual")], readOnly: true, scope: "workspace" }),
  spec({ tool: "review_aggregate", cli: ["review", "aggregate"], description: "Merge the persona outputs in a dir: dedupe, rank, coverage table.", positionals: [word("dir", "Scratch dir holding <persona>.json", true)], flags: [flag("own", "The branch is the user's own", "boolean"), flag("theirs", "The branch is someone else's", "boolean")], scope: "workspace" }),
  spec({ tool: "review_status", cli: ["review", "status"], description: "Which panel reviewers have written their <name>.json in the scratch dir: {expected, done, pending, complete}. One call instead of polling with test -s or ls.", positionals: [word("dir", "Scratch dir holding plan.json", true)], json: true, readOnly: true, scope: "workspace" }),
  spec({ tool: "review_coderabbit", cli: ["review", "coderabbit"], description: "Run the CodeRabbit CLI over the diff review plan scoped and write coderabbit-cli.json in the dir for review aggregate. Blocks until it ends or review.coderabbit.timeout-seconds; start it in the same message as the persona reviewers. Returns {status, reason?, findings, file}: skipped (CLI missing, not signed in, rate limited), timed-out and failed are reported, never a clean pass.", positionals: [word("dir", "Scratch dir holding plan.json", true)], scope: "workspace" }),
  spec({ tool: "review_stats", cli: ["review", "stats"], description: "Each reviewer's runs, hit rate and findings.", flags: [flag("days", "Window in days, a number such as 7", "number", 7), flag("repo", "Only this repo"), flag("ws", "Only this workspace")], json: true, readOnly: true, scope: "workspace" }),
  spec({ tool: "review_outcome", cli: ["review", "outcome"], description: "Record which of the panel's findings you fixed or skipped (ids from the aggregate summary), so review stats can rate each reviewer.", positionals: [word("dir", "Scratch dir holding plan.json and aggregate.json", true)], flags: [flag("fixed", "Finding ids, as an array or comma-separated", "list", ["f1"]), flag("skipped", "Finding ids, as an array or comma-separated", "list", ["f2"]), flag("confirmed", "Finding ids a later check or review confirmed, as an array or comma-separated", "list", ["f1"]), flag("contradicted", "Finding ids a later check or review contradicted, as an array or comma-separated", "list", ["f3"])], scope: "workspace" }),
  spec({ tool: "findings_ingest", cli: ["findings", "ingest"], description: "Record the PR's bot-opened review threads (CodeRabbit, Copilot, others) as findings with their full text. Run it before replying to or resolving threads; returns each finding's id and thread id.", positionals: [repoWord], flags: [prFlag, flag("fresh", "Read GitHub again instead of the held bundle", "boolean")], scope: "workspace" }),
  spec({ tool: "findings_dispose", cli: ["findings", "dispose"], description: "Record what became of findings: actioned, or not-actioned with a reason category and a one-line note. items is a JSON string of one object or an array: [{\"id\":\"a1b2c3d4\",\"outcome\":\"not-actioned\",\"reason\":\"incorrect-claim\",\"note\":\"the caller already validates it\"}]. id is the finding's id or its thread id. findings_taxonomy lists the reasons; ignored is the last resort.", flags: [flag("items", "JSON string: an object or an array of {id, outcome, reason?, note, fix?, duplicateOf?}", "string", "[{\"id\":\"a1b2c3d4\",\"outcome\":\"actioned\",\"note\":\"applied as suggested\"}]")], scope: "workspace" }),
  spec({ tool: "findings_add", cli: ["findings", "add"], description: "Record a finding the ingest could not see (a review-body comment, an outside-diff nitpick): source, reviewer, file, line, severity, summary and the reviewer's full recommendation text.", flags: [flag("items", "JSON string: an object or an array of {source, reviewer, file, line, severity, summary, recommendation}", "string", "{\"source\":\"coderabbit\",\"reviewer\":\"coderabbitai[bot]\",\"file\":\"src/a.ts\",\"line\":12,\"severity\":\"nit\",\"summary\":\"one line\",\"recommendation\":\"the full text\"}")], scope: "workspace" }),
  spec({ tool: "findings_link", cli: ["findings", "link"], description: "Say that findings from different reviewers are one issue, so overlap counts them once.", positionals: [{ name: "ids", description: "Two or more finding ids", required: true, rest: true, numeric: true, example: ["a1b2c3d4", "b-5e6f7a8b"] }], flags: [flag("key", "A name for the issue")], scope: "workspace" }),
  spec({ tool: "findings_ls", cli: ["findings", "ls"], description: "The recorded findings with their state (open, actioned, not-actioned:reason); full=true adds the reviewer's whole text and the decision note.", flags: [flag("days", "Window in days, a number such as 30", "number", 30), flag("source", "panel, coderabbit-cli, coderabbit, copilot or other-bot"), flag("open", "Only findings with no decision yet", "boolean"), flag("full", "Whole recommendation text", "boolean"), flag("ws", "Only this workspace"), flag("repo", "Only this repo")], json: true, readOnly: true, scope: "workspace" }),
  spec({ tool: "findings_stats", cli: ["findings", "stats"], description: "Per source and reviewer: findings, actioned share, noise share, not-actioned reasons, overlap with the other sources, unique share, plus the source overlap matrix.", flags: [flag("days", "Window in days, a number such as 30", "number", 30), flag("ws", "Only this workspace"), flag("repo", "Only this repo")], json: true, readOnly: true, scope: "workspace" }),
  spec({ tool: "findings_taxonomy", cli: ["findings", "taxonomy"], description: "The reasons a finding may be not-actioned, each with its meaning. Takes no arguments.", readOnly: true, scope: "workspace" }),
  spec({ tool: "review_mark", cli: ["review", "mark"], description: "Record this tree as reviewed so a repeat panel run on it is skipped. Takes no arguments.", scope: "workspace" }),
  spec({ tool: "ship_prepare", cli: ["ship", "prepare"], description: "ship-pr's state as JSON: branch, claim, stack, item, commits ahead, PR, ownership.", readOnly: true, scope: "workspace" }),
  spec({ tool: "propose_add", cli: ["propose", "add"], description: "Propose a rules, docs, markdown or comment change for the user to approve instead of making it: CLAUDE.md, AGENTS.md, skills, README and docs, any .md file, or a comment-only change. Give the change as a unified diff of one file (it must apply to the file as it is now) and why it earns its place. Works from any folder, in or out of a workspace; dir names the folder the diff's paths are relative to (default: the current repo, else the current folder), so a dotfile or another repo can be proposed too. Inside a workspace a change that touches code is refused: make that edit directly. Outside it any change may be proposed, since the user approves each one. applied=true says the diff is already in the working tree, so approving keeps it and denying reverts it. Nothing is applied until propose_review.", flags: [flag("why", "Why the change is worth making; shown to the user beside the diff", "string", "the hook order is not obvious from the code"), flag("diff", "A unified diff of one file, as text", "string", "--- a/CLAUDE.md\n+++ b/CLAUDE.md\n@@ -1,2 +1,3 @@\n # Title\n+New rule.\n body\n"), flag("patch", "A file holding the diff, instead of diff"), flag("applied", "The diff is already in the working tree", "boolean"), flag("dir", "Folder the diff's paths are relative to; default the current repo or folder", "string", "/home/me/.dotfiles")] }),
  spec({ tool: "propose_add_comments", cli: ["propose", "add-comments"], description: "Propose comments from a JSON file ([{file, line, text, why}]) as one proposal each, three per file at most, for the user to approve with propose_review. The comment step of zero-comments mode.", positionals: [word("file", "JSON file of proposals, relative to the repo directory", true, "proposals.json")] }),
  spec({ tool: "propose_update", cli: ["propose", "update"], description: "Send a revised diff for a proposal the user asked to change (propose_review returned it in changed with their note), then call propose_review again.", positionals: [{ name: "id", description: "Proposal number from propose_add or propose_status", required: true, numeric: true, example: 3 }], flags: [flag("diff", "The revised unified diff of the same file, as text", "string", "--- a/CLAUDE.md\n+++ b/CLAUDE.md\n@@ -1,2 +1,3 @@\n # Title\n+Reworded rule.\n body\n"), flag("patch", "A file holding the diff, instead of diff"), flag("why", "A new reason, when it changed")] }),
  spec({ tool: "propose_review", cli: ["propose", "review"], description: "Show the user the proposals one at a time in the workspace's diff pane (a floating pane when there is no workspace tab) and wait. Returns {done, approved, denied, changed, edited, pending, commit}: commit lists the files to commit per repo; each changed entry is a note from the user to act on with propose_update before calling this again. Returns early with closed=true if the user closes the pane, or timedOut=true after the wait; call it again to carry on.", flags: [flag("timeout-seconds", "How long to wait for the user, default 1800", "number", 600)] }),
  spec({ tool: "propose_status", cli: ["propose", "status"], description: "Where this workspace's proposals stand, in the same shape as propose_review, without waiting.", readOnly: true }),
  spec({ tool: "propose_clear", cli: ["propose", "clear"], description: "Forget the decided proposals once their files are committed. Refuses while any is still open." }),
  spec({ tool: "comment_recommend_table", cli: ["comment-recommend", "table"], description: "Zero-comments mode's end-of-work step: read proposed comments from a JSON file ([{file, line, text, why}]), cap them at three per file and return the numbered table. Refuses when the mode is off.", positionals: [word("file", "JSON file of proposals, relative to the repo directory", true, "proposals.json")], readOnly: true, scope: "workspace" }),
  spec({ tool: "comment_recommend_apply", cli: ["comment-recommend", "apply"], description: "Insert the chosen rows of the table above their lines, and change nothing else. Pass all, or pick as row numbers. Refuses when the mode is off.", positionals: [word("file", "The same proposals file the table was made from", true, "proposals.json")], flags: [flag("all", "Apply every row of the table", "boolean"), flag("pick", "Row numbers, as an array or comma-separated", "list", [1, 3])], scope: "workspace" }),
  spec({ tool: "sync_main", cli: ["sync-main"], description: "Merge (or rebase onto) the default branch; stops at the first conflict, never pushes.", flags: [flag("rebase", "Rebase instead of merge", "boolean")], scope: "workspace" }),
  spec({ tool: "stack_verify", cli: ["stack", "verify"], description: "Line lower stack branches up with origin and check a push drops nothing.", flags: [flag("fix", "Fix what it finds", "boolean"), flag("below", "Branches, as an array or comma-separated", "list", ["feat/1-a", "feat/2-b"])], scope: "workspace" }),
  spec({ tool: "ci_rerun", cli: ["ci", "rerun"], description: "Rerun one failed check, within the 2-rerun budget.", positionals: [repoWord], flags: [flag("check", "Check name")], scope: "workspace" }),
  spec({ tool: "history", cli: ["history"], description: "Where this workspace's time went.", flags: [flag("by", "Grouping: " + HISTORY_BY.join(", "), "string", "commands"), flag("hours", "Window in hours, a number such as 24 or 0.5", "number", 24), flag("idle", "Include idle", "boolean"), flag("tool", "With by=calls: bash, repl or all"), flag("slower-than", "With by=calls|commands: keep calls slower than this, such as 30s or 1m"), flag("larger-than", "With by=calls: keep calls whose output is over this many characters, such as 50k"), flag("failed", "With by=calls|commands: keep failed or denied", "boolean"), flag("retried", "With by=calls: keep calls the next call repeated", "boolean")], json: true, readOnly: true }),
  spec({ tool: "logs_ls", cli: ["logs", "ls"], description: "The engine's log components under <meta>/logs: files, size and last write.", readOnly: true }),
  spec({ tool: "logs_tail", cli: ["logs", "tail"], description: "The last lines of an engine log, one JSON object per line (ts, level, component, ws, pid, session, build, msg, err, op). Without component, every component, newest first.", positionals: [word("component", "server, sidebar, panes, watch, sweep, reclaim, priority, usage or reap")], flags: [flag("lines", "Lines to return, such as 50", "number", 50), flag("level", "Lowest level: error, warn, info or debug")], readOnly: true }),
  spec({ tool: "logs_path", cli: ["logs", "path"], description: "The path of the newest log file of a component, or the logs folder.", positionals: [word("component", "A component name")], readOnly: true }),
  spec({ tool: "repo_ls", cli: ["repo", "ls"], description: "The registered repos.", readOnly: true }),
  spec({ tool: "repo_add", cli: ["repo", "add"], description: "Register a repo by name and ssh URL.", positionals: [word("name", "Repo name", true), word("url", "Clone URL", true)] }),
  spec({ tool: "review_hold", cli: ["review", "hold"], description: "Hold a review environment's findings from a scratch dir for the user to post.", positionals: [word("dir", "Scratch dir holding <persona>.json", true)], flags: [flag("summary", "One-paragraph summary")], scope: "workspace" }),
  spec({ tool: "gh_issues", cli: ["gh", "issues"], description: "Issues and PRs together in one GraphQL call from the server's shared cache (says its age); fresh=true reads live.", positionals: [{ name: "numbers", description: "Issue or PR numbers: [12, 34], 12 or \"12,34\"; #12 and owner/name#12 work too", required: true, rest: true, numeric: true, example: [12, 34] }], flags: [flag("repo", "owner/name, such as acme/app. Needed from the orchestrator root, where no repo is the default", "string", "acme/app"), flag("fields", "Fields to return, from: " + GH_FIELDS.join(", ") + ". Comments are not a field: item_brief returns an item's newest comments", "list", ["number", "title", "state"]), flag("fresh", "Read live", "boolean")], readOnly: true }),
];

/**
 * Forms that stay shell, with why. They are never banned: the guard never refuses them and the MCP server has no tool for them.
 * `check` runs the user's heavy command and streams for up to the queue's time limit (an MCP call has no stream, no
 * partial output on a kill and no process group to stop); it shapes its own output (`--quiet`, `--tail`, `--grep`, exit code kept), so no pipe or wrapper is ever needed; `shell` runs an arbitrary command line, which only the Bash tool's quoting and redirections express.
 */
export const STAYS_SHELL: readonly { cli: string; why: string }[] = [
  { cli: "check", why: "it runs the repo's heavy command in its dev shell, streams output and is killed by process group on a timeout: that is a Bash call, not a request/response tool" },
  { cli: "shell", why: "it runs an arbitrary command line in the repo's dev shell, which only the Bash tool can express" },
];

/**
 * Commands with no tool yet: allowed, and the reason, so the table says what is left. Moving one into TOOLS widens the ban.
 * `ci logs`, `start --many` and the request channel wait on their own branches; each becomes a row when it lands.
 */
export const PLANNED: readonly { cli: string; why: string }[] = [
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
  { cli: "stats", why: "export writes a file the user reads; ob serves it" },
  { cli: "icebox", why: "user and orchestrator" },
  { cli: "guard apply", why: "the user's, from a terminal outside an agent; guard reject too" },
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

/** The kind of an argument, which decides what it accepts. */
export type Kind = "string" | "id" | "number" | "boolean" | "list";

export const kindOf = (p: Positional | Flag): Kind => ("type" in p ? (p.type === "string" && p.numeric ? "id" : p.type) : p.rest ? "list" : p.numeric ? "id" : "string");

export const EXAMPLES = new Map<string, JsonValue>([["repo", "app"], ["workspace", "ws1"], ["id", "123"], ["ref", "#12"], ["skill", "ship-pr"], ["key", "commands.test"], ["dir", "/tmp/review"], ["name", "app"], ["url", "git@github.com:acme/app.git"], ["text", "continue"], ["thread", "PRRT_kwDOAbc123"], ["phase", "plan"], ["branch", "feat/123-x"], ["title", "A title"], ["body", "text"], ["check", "build"], ["base", "main"], ["prompt", "Start on this"]]);

/** A working value for `p`: its own example, else one by name. */
export const exampleOf = (p: Positional | Flag): JsonValue | undefined => p.example ?? EXAMPLES.get(p.name) ?? (kindOf(p) === "boolean" ? true : undefined);

/** The arguments of a working call: every required one and every one with an example of its own. */
export function exampleArgs(s: ToolSpec): JsonObject {
  const out: JsonObject = {};

  for (const p of [...s.positionals, ...s.flags]) {
    const required = "required" in p && p.required === true;
    const ex = exampleOf(p);

    if (required || p.example !== undefined) out[p.name] = ex ?? "<" + p.name + ">";
  }

  return out;
}

/** A working call of `s`, as Claude shows it: `mcp__overbridge__history {"by":"commands","hours":24}`. */
export const exampleText = (s: ToolSpec) => callText(s.tool, exampleArgs(s));

const TYPE_TEXT: Readonly<Record<Kind, string>> = { string: "string", id: "number or string", number: "number or numeric string", boolean: "boolean", list: "array of strings, or one comma-separated string" };

/** An argument's description with its exact type and an example. */
export function describeParam(p: Positional | Flag): string {
  const ex = exampleOf(p);

  return p.description + " [" + TYPE_TEXT[kindOf(p)] + (ex === undefined ? "" : ", e.g. " + JSON.stringify(ex)) + "]";
}

/** A received value for an error message. */
function show(v: JsonValue | undefined): string {
  const text = JSON.stringify(v) ?? "undefined";
  const cut = text.length > 60 ? text.slice(0, 57) + "..." : text;

  if (Array.isArray(v) || isJsonObject(v)) return cut;

  return cut + " (" + (v === null ? "null" : isJsonString(v) ? "string" : isJsonNumber(v) ? "number" : isJsonBoolean(v) ? "boolean" : "undefined") + ")";
}

/** One word from a string or a finite number; undefined for anything else, and for a blank string. `keep` leaves a string as it was sent (text, a body), else it is trimmed. */
function wordOf(v: JsonValue | undefined, keep = false): string | undefined {
  if (isJsonString(v)) return v.trim() === "" ? undefined : keep ? v : v.trim();

  return isJsonNumber(v) && Number.isFinite(v) ? String(v) : undefined;
}

/** The words of a list argument: an array, or one string or number, split at commas and spaces. Undefined when an item is no word. */
function wordsOf(v: JsonValue): string[] | undefined {
  const items = Array.isArray(v) ? v : [v];
  const out: string[] = [];

  for (const item of items) {
    const w = wordOf(item);

    if (w === undefined) {
      if (isJsonString(item)) continue;

      return undefined;
    }

    out.push(...w.split(/[\s,]+/).filter(Boolean));
  }

  return out;
}

/** The CLI argv a tool call runs, from `args`; the reverse of `toArgs`. A message naming the value, the shape and a working call if an argument is wrong. */
export function toArgv(s: ToolSpec, args: JsonObject): { argv: string[] } | { why: string } {
  const known = [...s.positionals.map((p) => p.name), ...s.flags.map((f) => f.name)];
  const extra = Object.keys(args).find((k) => !known.includes(k) && !(k === "json" && s.json));
  const eg = " Example: " + exampleText(s);
  const bad = (name: string, expected: string, v: JsonValue | undefined) => ({ why: name + " must be " + expected + ", got " + show(v) + "." + eg });

  if (extra) return { why: "unknown argument '" + extra + "': " + (known.length ? s.tool + " takes " + known.join(", ") : s.tool + " takes no arguments") + "." + eg };

  const argv = [...s.cli];
  const tail: string[] = [];

  for (const f of s.flags) {
    const v = args[f.name];

    if (v === undefined || v === null || v === false || v === "") continue;

    if (f.type === "boolean") {
      if (v === "false") continue;

      if (!(v === true || v === "true")) return bad(f.name, "true or false", v);
      argv.push("--" + f.name);
    } else if (f.type === "list") {
      const words = wordsOf(v);

      if (!words) return bad(f.name, TYPE_TEXT.list, v);

      if (words.length) argv.push("--" + f.name, words.join(","));
    } else if (f.type === "number") {
      const n = wordOf(v)?.replace(/^#/, "");

      // the CLI reads it with Number(), so ".5" and "1e2" stay accepted; a zero, negative or non-finite one is not a window
      if (n === undefined || !(Number(n) > 0) || !Number.isFinite(Number(n))) return bad(f.name, "a positive number or numeric string, such as " + JSON.stringify(f.example ?? 24), v);
      argv.push("--" + f.name, n);
    } else {
      const w = wordOf(v, f.numeric !== true);

      if (w === undefined) return bad(f.name, "a non-empty string", v);
      argv.push("--" + f.name, w);
    }
  }

  for (const p of s.positionals) {
    const v = args[p.name];
    const empty = v === undefined || v === null || v === "" || (Array.isArray(v) && v.length === 0);

    if (empty) {
      if (p.required) return { why: "missing " + p.name + " (" + p.description + ")." + eg };
      continue;
    }

    if (p.rest) {
      const words = wordsOf(v);

      if (!words) return bad(p.name, "an array of " + (p.numeric ? "numbers or strings" : "strings") + ", or one string", v);

      if (p.required && !words.length) return { why: "missing " + p.name + " (" + p.description + ")." + eg };
      tail.push(...words);
      continue;
    }

    const w = wordOf(v, p.text === true || p.numeric !== true);

    if (w === undefined) return bad(p.name, p.numeric ? "a number or non-empty string" : "a non-empty string", v);

    if (p.text) tail.push("--", w);
    else if (w.trimStart().startsWith("-")) return { why: p.name + " must not start with -, got " + JSON.stringify(w) + "." + eg };
    else tail.push(w);
  }

  if (s.json) argv.push("--json");

  return { argv: [...argv, ...tail] };
}

/** Facts about a failed call the model needs and the CLI's own message lacks, by tool. */
export const HINTS: readonly { tool: string; match: RegExp; hint: string }[] = [
  { tool: "gh_issues", match: /unknown field/, hint: "Fields are listed above. Comments are not a field: item_brief returns an item's newest comments." },
  { tool: "gh_issues", match: /repo/, hint: 'Pass repo as owner/name, for example {"numbers":[12],"repo":"acme/app"}; the orchestrator root has no default repo.' },
  { tool: "start", match: /already exists on origin/, hint: 'The branch is already pushed: pull it with mcp__overbridge__checkout {"repo":"app","ref":"#12"} (a PR number or branch) instead of starting it again.' },
  { tool: "start", match: /is claimed by workspace/, hint: "Another workspace holds that branch or item, so do not retry: mcp__overbridge__status {\"all\":true} shows which, and the user decides who takes it." },
  { tool: "phase", match: /usage/, hint: 'Pass phase (plan, implement or mob-review) or clear=true, for example {"phase":"implement"}.' },
];

/** What a call that failed with `text` should tell the model: the message plus a hint and a working call when it was a usage mistake. */
export function failureText(s: ToolSpec, text: string): string {
  if (/^\s*[[{]/.test(text)) return text;
  const hint = HINTS.find((h) => h.tool === s.tool && h.match.test(text))?.hint;
  const usage = /usage|must be|must not|missing|unknown|invalid|required|needs a|no repo|expected/i.test(text);

  return text + (hint ? "\n" + hint : "") + (usage && !hint?.includes("for example") && !text.includes("Example:") ? "\n Example: " + exampleText(s) : "");
}

/** Calls that fail for a reason that is an answer: the text to return as a success. */
export function softFailure(s: ToolSpec, text: string): string | undefined {
  if (s.tool === "config_get" && /is not set/.test(text)) return text + " (an unset key is an answer, not a failure: treat it as absent; config_show lists every resolved key)";

  // a stopped merge is a result the JSON states, not a failed call
  if (s.tool === "sync_main" && /^\s*\{"status":\s*"conflict"/.test(text)) return text;

  if (s.tool === "whoami" && /not inside a workspace/.test(text)) return "none: this session is not inside a workspace (it is the orchestrator root). status with all=true lists every workspace.";

  return undefined;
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

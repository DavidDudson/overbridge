/**
 * Golden fixtures for the Rust port: each file in `proto/fixtures` holds one input and what the TypeScript
 * implementation did with it. `bun tools/record-fixtures.ts` records them; `test/proto-fixtures.test.ts`
 * replays every file, and the Rust crates read the same files. Inputs are synthetic: no real prompt or command text.
 */
import { mkdirSync, mkdtempSync, readdirSync, readFileSync, realpathSync, rmSync, statSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, relative } from "node:path";
import { AgentKind } from "../src/agent-kind";
import { recordHook } from "../src/agent-hook";
import { ghNudge, type GhKind, type GhRead, type NudgeState } from "../src/gh-nudge";
import { check, type GuardCtx, type HookInput } from "../src/guard";
import type { JsonObject, JsonValue } from "../src/json";
import { handle, type Who } from "../src/mcp";

import { EXAMPLES, HINTS, type NativePolicy, TOOLS } from "../src/native-tools";

export const FIXTURES_DIR = join(import.meta.dir, "..", "proto", "fixtures");

export type Verdict = { verdict: "allow" } | { verdict: "block"; reason: string } | { verdict: "nudge"; context: string };

export interface GuardCase {
  name: string;
  input: HookInput;
  ctx: { root: string; ws: string; home: string; review?: boolean; extra?: { readPaths: string[]; readRootConfig?: boolean; deny?: { regex: string; flags: string; reason: string }[]; requireCheck?: string[]; requireCheckScripts?: string[] }; checkWake?: boolean; repos?: string[]; native?: Pick<NativePolicy, "mode" | "allow" | "who" | "loaded">; /** The per-item gh read nudge, over a record held in memory: the clock, the window and the record as the store file holds it. */ ghNudge?: { now: number; windowMs: number; store?: NudgeState | [] }; shipAsk?: boolean; /** The agent whose call it is; absent is Claude. */ agent?: typeof AgentKind.Agy };
}

type HookPayload = Parameters<typeof recordHook>[0];

export interface HookCase {
  name: string;
  input: HookPayload;
}

type McpRequest = Parameters<typeof handle>[1];

export interface McpCase {
  name: string;
  who: Who;
  requests: McpRequest[];
  /** What the faked CLI answers to every call; absent, it exits 0 printing its argv as JSON. */
  exec?: { code: number; stdout: string; stderr?: string };
}

const CTX = { root: "/w", ws: "ws1", home: "/home/u" };
const bash = (command: string, cwd = "/w/ws1/app"): HookInput => ({ hook_event_name: "PreToolUse", cwd, tool_name: "Bash", tool_input: { command } });
const bgBash = (command: string): HookInput => ({ ...bash(command), tool_input: { command, run_in_background: true } });
const tool = (tool_name: string, tool_input: JsonObject): HookInput => ({ hook_event_name: "PreToolUse", cwd: "/w/ws1/app", tool_name, tool_input });
const NATIVE = { mode: "nudge", allow: [], who: "workspace", loaded: true } as const;

const slug = (s: string) => s.toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-|-$/g, "").slice(0, 60);

const BASH_CASES: [string, Partial<GuardCase["ctx"]>?][] = [
  ["git status"],
  ["git commit -m 'fix checkout flow'"],
  ["git push -u origin feat"],
  ["git checkout -- src/x.ts"],
  ["git restore src/x.ts"],
  ["git worktree list"],
  ["git switch main"],
  ["git checkout feature"],
  ["git checkout -b feat"],
  ["gh pr checkout 12"],
  ["git worktree add ../x"],
  ["overbridge guard apply abc12345"],
  ["overbridge admin start x"],
  ["overbridge guard ls"],
  ["overbridge check app -- just test"],
  ["overbridge rm ws2"],
  ["overbridge up --fresh"],
  ["gh pr view 5", { review: true }],
  ["gh pr diff 5", { review: true }],
  ["gh pr comment 5 -b hi", { review: true }],
  ["gh pr merge 5", { review: true }],
  ["git push origin HEAD", { review: true }],
  ["gh pr comment 5 -b hi"],
  ["overbridge review post"],
  ["gh pr checks --watch"],
  ["gh run watch 123"],
  ["cat /w/.overbridge/tmp/ws1/mob/diff.patch"],
  ["cat /w/ws2/app/x.ts"],
  ["overbridge status", { native: NATIVE }],
  ["overbridge status --all --json", { native: NATIVE }],
  ["overbridge phase plan", { native: NATIVE }],
  ["overbridge status", { native: { ...NATIVE, mode: "ban" } }],
  ["overbridge status", { native: { ...NATIVE, mode: "ban", loaded: false } }],
  ["overbridge status", { native: { ...NATIVE, mode: "off" } }],
  ["overbridge status", { native: { ...NATIVE, mode: "ban", allow: ["status"] } }],
];

const REQUIRE = { extra: { readPaths: [], requireCheck: ["tsc", "vitest", "nx"], requireCheckScripts: ["build"] }, repos: ["app"] };

/** Bash calls beyond the first list: [name, command, ctx]. The names are fixed so a case keeps its file when the list grows. */
const nudgeRead = (kind: GhKind, at: number, extra: Partial<GhRead> = {}): NudgeState["reads"][number] => ({ kind, at, read: { kind, numbers: [1], heads: [], state: false, loop: false, ...extra } });
const nudgeStore = (reads: NudgeState["reads"], nudged: NudgeState["nudged"] = {}): NudgeState => ({ reads, nudged });
const NUDGE = { now: 100_000, windowMs: 120_000 };

const BASH_MORE: [string, string, Partial<GuardCase["ctx"]>][] = [
  ["native-advice-then-block", "overbridge status && git worktree add ../x", { native: NATIVE }],
  ["native-ban-allows-the-shell-forms", "overbridge check app -- just test", { native: { ...NATIVE, mode: "ban" } }],
  ["gh-nudge-first-read", "gh issue view 1", { ghNudge: NUDGE }],
  ["gh-nudge-second-read", "gh issue view 2", { ghNudge: { ...NUDGE, store: nudgeStore([nudgeRead("issue view", 95_000)]) } }],
  ["gh-nudge-second-read-said-once", "gh issue view 3", { ghNudge: { ...NUDGE, store: nudgeStore([nudgeRead("issue view", 95_000)], { "issue view": 96_000 }) } }],
  ["gh-nudge-window-passed", "gh issue view 2", { ghNudge: { now: 100_000, windowMs: 60_000, store: nudgeStore([nudgeRead("issue view", 1_000)]) } }],
  ["gh-nudge-other-repo", "gh issue view 2 --repo o/r", { ghNudge: { ...NUDGE, store: nudgeStore([nudgeRead("issue view", 95_000)]) } }],
  ["gh-nudge-pr-state", "gh pr view 2 --json reviewDecision", { ghNudge: { ...NUDGE, store: nudgeStore([nudgeRead("pr view", 95_000)]) } }],
  ["gh-nudge-list-heads", "gh pr list --head b", { ghNudge: { ...NUDGE, store: nudgeStore([nudgeRead("pr list", 95_000, { numbers: [], heads: ["a"] })]) } }],
  ["gh-nudge-search", "gh search prs 'fix the thing' --limit 3", { ghNudge: { ...NUDGE, store: nudgeStore([nudgeRead("search", 95_000, { numbers: [], search: "x" })]) } }],
  ["gh-nudge-loop", "for n in 1 2 3; do gh issue view $n; done", { ghNudge: NUDGE }],
  ["gh-nudge-seq-loop", "for n in $(seq 4 6); do gh pr view $n; done", { ghNudge: NUDGE }],
  ["gh-nudge-chain-of-checks", "gh pr checks 5 && gh pr checks 6", { ghNudge: NUDGE }],
  ["gh-nudge-chain-two-repos", "gh issue view 1 -R a/b; gh issue view 2 -R c/d", { ghNudge: NUDGE }],
  ["gh-nudge-web-untouched", "gh pr view 5 --web", { ghNudge: NUDGE }],
  ["gh-nudge-comments-untouched", "gh issue view 5 --comments", { ghNudge: NUDGE }],
  ["gh-nudge-xargs", "echo 1 2 | xargs -n1 gh issue view", { ghNudge: NUDGE }],
  ["gh-nudge-blocked-call-not-recorded", "git worktree add ../x; gh issue view 1", { ghNudge: NUDGE }],
  ["gh-nudge-bad-record", "gh issue view 2", { ghNudge: { ...NUDGE, store: [] } }],
  ["more-git-c-app-switch-c-feat","git -C app switch -c feat",{}],
  ["more-cd-app-git-checkout","cd app && git checkout .",{}],
  ["more-git-worktree-list-git-worktree-remove-x","git worktree list; git worktree remove ../x",{}],
  ["more-cd-app-ws-send-ws2-hi","cd app && ws send ws2 hi",{}],
  ["more-overbridge-relaunch-ws1-dangerously-skip-permissions","overbridge relaunch ws1 -- --dangerously-skip-permissions",{}],
  ["more-overbridge-relaunch-ws1-env-node-options-x","overbridge relaunch ws1 --env NODE_OPTIONS=x",{}],
  ["more-overbridge-relaunch-ws1-no-code-mode-chrome","overbridge relaunch ws1 --no-code-mode --chrome",{}],
  ["more-overbridge-relaunch-ws1-prompt-see-envelope","overbridge relaunch ws1 --prompt 'see --envelope'",{}],
  ["more-overbridge-watch-wake-o-r-1","overbridge watch wake o/r#1",{}],
  ["more-printf-xyq-overbridge-checks","printf 'xyq' | overbridge checks",{}],
  ["more-overbridge-config-set-guard-deny","overbridge config set guard.deny '[]'",{}],
  ["more-overbridge-mods-install-https-example-test-x-git","overbridge mods install https://example.test/x.git",{}],
  ["more-x-overbridge-rm-ws2","x=$(overbridge rm ws2)",{}],
  ["more-overbridge-checkout-app-feat-ws-ws2","overbridge checkout app feat --ws ws2",{}],
  ["more-cd-w-ws2","cd ~/../../w/ws2",{}],
  ["more-ls-home-w-ws3","ls $HOME/../../w/ws3",{}],
  ["more-cd","cd ../..",{}],
  ["more-cd-parent","cd ..",{}],
  ["more-gh-stack-checkout-42","gh stack checkout 42",{}],
  ["more-gs-checkout-feat-api","gs checkout feat/api",{}],
  ["more-gh-stack-trunk","gh stack trunk",{}],
  ["more-gh-stack-unstack","gh stack unstack",{}],
  ["more-gh-stack-quoted-unstack","gh stack 'unstack'",{}],
  ["more-gh-stack-sub","gh stack $sub",{}],
  ["more-gh-stack-r-owner-repo-unstack","gh stack -R owner/repo unstack",{}],
  ["more-gh-stack-init-feat-auth","gh stack init feat/auth",{}],
  ["more-gh-stack-submit-auto","gh stack submit --auto",{}],
  ["more-gh-stack-version","gh stack --version",{}],
  ["more-gh-stack-foo-sync","gh stack --foo sync",{}],
  ["more-git-commit-m-gh-stack-checkout-docs","git commit -m 'gh stack checkout docs'",{}],
  ["more-for-i-in-1-2-3-do-gh-pr-checks-7-sleep-30-done","for i in 1 2 3; do gh pr checks 7; sleep 30; done",{}],
  ["more-while-true-do-gh-run-view-1-grep-q-done-break-sleep-20-done","while true; do gh run view 1 | grep -q done && break; sleep 20; done",{}],
  ["more-while-do-gh-pr-checks-7-sleep-30-done","while :\ndo\n  gh pr checks 7\n  sleep 30\ndone",{}],
  ["more-for-n-in-12-15-18-do-gh-pr-view-n-json-title-done","for n in 12 15 18; do gh pr view $n --json title; done",{}],
  ["more-overbridge-ci-wait-app-pr-7","overbridge ci wait app --pr 7",{}],
  ["more-cd-app-overbridge-ci-wait-app-pr-7-tail","cd app && overbridge ci wait app --pr 7 | tail",{}],
  ["more-timeout-k-5-300-overbridge-ci-wait-app-pr-7","timeout -k 5 300 overbridge ci wait app --pr 7",{}],
  ["more-sh-c-overbridge-ci-wait-app-pr-7","sh -c \"overbridge ci wait app --pr 7\"",{}],
  ["more-git-commit-m-note-overbridge-ci-wait-app-pr-7","git commit -m 'note; overbridge ci wait app --pr 7'",{}],
  ["more-overbridge-ci-rerun-app-pr-7","overbridge ci rerun app --pr 7",{}],
  ["more-gh-pr-checks-7-watch","gh pr checks 7 --watch",{}],
  ["more-bash-c-gh-pr-review-5-approve","bash -c 'gh pr review 5 --approve'",{}],
  ["more-overbridge-request-approve-abc123","overbridge request approve abc123",{}],
  ["more-overbridge-request-why-clear-a-lock-git-status","overbridge request --why 'clear a lock' -- git status",{}],
  ["more-overbridge-request-status-abc123","overbridge request status abc123",{}],
  ["more-cat-w-overbridge-requests-x-json","cat /w/.overbridge/requests/x.json",{}],
  ["more-overbridge-guard-propose-why-block-w-ws2-diff-git-worktree-a","overbridge guard propose --why 'block /w/ws2' --diff '+  - git worktree add'",{}],
  ["more-sd-a-b-w-config-yml","sd a b /w/config.yml",{}],
  ["more-git-commit-m-run-rm-rf-first","git commit -m \"run `rm -rf` first\"",{}],
  ["review-bash-c-gh-pr-review-5-approve","bash -c 'gh pr review 5 --approve'",{"review":true}],
  ["review-env-x-1-gh-pr-comment-5-b-hi","env X=1 gh pr comment 5 -b hi",{"review":true}],
  ["review-gh-pr-create","gh pr create",{"review":true}],
  ["review-gh-api-method-delete-repos-a-b-pulls-5","gh api --method=DELETE repos/a/b/pulls/5",{"review":true}],
  ["review-gh-api-graphql-raw-field-query-x","gh api graphql --raw-field query=x",{"review":true}],
  ["review-gh-api-repos-a-b-pulls-5-files","gh api repos/a/b/pulls/5/files",{"review":true}],
  ["review-gh-api-x-get-repos-a-b-pulls-5","gh api -X GET repos/a/b/pulls/5",{"review":true}],
  ["review-gh-search-prs-foo","gh search prs foo",{"review":true}],
  ["wake-sleep-120","sleep 120",{"checkWake":true}],
  ["wake-sleep-10-tail-5-tmp-x-tasks-abc-output","sleep 10 && tail -5 /tmp/x/tasks/abc.output",{"checkWake":true}],
  ["wake-git-commit-m-sleep-120","git commit -m 'sleep 120'",{"checkWake":true}],
  ["wake-sleep-5","sleep 5",{"checkWake":true}],
  ["require-tsc-noemit","tsc --noEmit",REQUIRE],
  ["require-cd-app-npx-vitest-run-a-test-ts","cd app && npx vitest run a.test.ts",REQUIRE],
  ["require-pnpm-exec-nx-affected-t-lint","pnpm exec nx affected -t lint",REQUIRE],
  ["require-pnpm-nx-build-portal","pnpm nx build portal",REQUIRE],
  ["require-overbridge-check-app-tsc-noemit","overbridge check app -- tsc --noEmit",REQUIRE],
  ["require-git-commit-m-run-tsc-and-vitest","git commit -m \"run tsc and vitest\"",REQUIRE],
  ["require-cat-tsconfig-json","cat tsconfig.json",REQUIRE],
  ["require-pnpm-build","pnpm build",REQUIRE],
  ["require-pnpm-install","pnpm install",REQUIRE],
  ["require-bunx-nx-run-app-build","bunx nx run app:build",REQUIRE],
  ["title-gh-pr-create-title-feat-xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx","gh pr create --title 'feat: xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx'",{}],
  ["title-git-commit-m-feat-short","git commit -m 'feat: short'",{}],
  ["title-git-commit-m-feat-yyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyy","git commit -m 'feat: yyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyy'",{}],
  ["deny-force-push","git push --force origin x",{"extra":{"readPaths":[],"deny":[{"regex":"\\bgit\\s+push\\s+--force(?:\\s|$)","flags":"","reason":"use --force-with-lease"}]}}],
  ["deny-force-with-lease","git push --force-with-lease origin x",{"extra":{"readPaths":[],"deny":[{"regex":"\\bgit\\s+push\\s+--force(?:\\s|$)","flags":"","reason":"use --force-with-lease"}]}}],
  ["read-paths-bash","cat /w/.seeds/app.env",{"extra":{"readPaths":["/w/.seeds"]}}],
];

const FILE_CASES: [string, JsonObject][] = [
  ["Write", { file_path: "/w/ws1/app/x.ts" }],
  ["Edit", { file_path: "src/x.ts" }],
  ["Read", { file_path: "/w/ws1/other/y" }],
  ["Read", { file_path: "/nix/store/abc/README" }],
  ["Write", { file_path: "/w/ws1/app/.overbridge-plans/shiny-plan.md" }],
  ["Write", { file_path: "/home/u/.claude/plans/p.md" }],
  ["Write", { file_path: "/w/ws1/.claude/plans/p.md" }],
  ["Write", { file_path: "/w/ws2/app/.overbridge-plans/p.md" }],
  ["Write", { file_path: "/w/.overbridge/tmp/ws1/mob/security.json" }],
  ["Write", { file_path: "/w/.overbridge/tmp/ws2/x.json" }],
  ["Write", { file_path: "/w/.overbridge/state.json" }],
  ["Read", { file_path: "/w/ws2/app/x.ts" }],
  ["Read", { file_path: "/w/ws10/app" }],
  ["Grep", { path: "../../ws2" }],
  ["Glob", { pattern: "/w/ws2/**/*.ts" }],
  ["Write", { file_path: "/tmp/x" }],
  ["Edit", { file_path: "~/.bashrc" }],
  ["Edit", { file_path: "/w/ws1/.claude/settings.json" }],
];

const EXTRA_FILE_CASES: [string, string, JsonObject, Partial<GuardCase["ctx"]>][] = [
  ["read-paths-allow", "Read", { file_path: "/w/shared/doc.md" }, { extra: { readPaths: ["/w/shared"] } }],
  ["read-paths-home", "Read", { file_path: "/home/u/notes/a.md" }, { extra: { readPaths: ["~/notes"] } }],
  ["read-paths-never-write", "Write", { file_path: "/w/shared/doc.md" }, { extra: { readPaths: ["/w/shared"] } }],
  ["read-root-config", "Read", { file_path: "/w/config.yml" }, {}],
  ["read-root-config-off", "Read", { file_path: "/w/config.yml" }, { extra: { readPaths: [], readRootConfig: false } }],
  ["read-root-config-review", "Read", { file_path: "/w/config.yml" }, { review: true }],
  ["write-root-config", "Edit", { file_path: "/w/config.yml" }, {}],
  ["write-claude-dir", "Write", { file_path: "/w/ws1/.claude/settings.json" }, {}],
  ["write-agents-dir", "MultiEdit", { file_path: "/w/ws1/.agents/hooks.json" }, {}],
  ["read-claude-dir", "Read", { file_path: "/w/ws1/.claude/settings.json" }, {}],
  ["notebook-outside", "NotebookEdit", { notebook_path: "/w/ws2/n.ipynb" }, {}],
  ["grep-paths-list", "Grep", { path: "/w/ws1", paths: ["/w/ws2/a"] }, {}],
  ["glob-absolute-pattern", "Glob", { pattern: "/w/ws2/**/*.ts" }, {}],
  ["glob-relative-pattern", "Glob", { pattern: "**/*.ts" }, {}],
  ["ls-home-relative", "LS", { path: "~/x" }, {}],
  ["read-dotdot-sibling", "Read", { file_path: "../../ws2/a" }, {}],
  ["other-tool-allowed", "WebFetch", { url: "https://example.com" }, {}],
];

const ask = (question: string, header?: string): HookInput => {
  const q: JsonObject = { question };

  if (header) q.header = header;
  q.options = [];

  return tool("AskUserQuestion", { questions: [q] });
};

const AGY = { ...CTX, agent: AgentKind.Agy };
const scriptCall = (command: string, commands: string[], cwd = "/w/ws1/app"): HookInput => ({ hook_event_name: "PreToolUse", cwd, tool_name: "Bash", tool_input: { command, commands } });
const BAN = { mode: "ban", allow: [], who: "workspace", loaded: true } as const;

/** What only agy's guard decides: the `.agents` rules, script literals, and no native-tools ban. The same calls under Claude are the control. */
const AGY_CASES: GuardCase[] = [
  { name: "agy-bash-agents-hooks-json", input: bash("cat .agents/hooks.json"), ctx: AGY },
  { name: "claude-bash-agents-hooks-json", input: bash("cat .agents/hooks.json"), ctx: CTX },
  { name: "agy-bash-skills-json-reversed", input: bash("cat skills.json ../.agents"), ctx: AGY },
  { name: "agy-bash-cd-agents", input: bash("cd ../.agents && ls"), ctx: AGY },
  { name: "agy-bash-rm-agents", input: bash("rm -rf .agents"), ctx: AGY },
  { name: "agy-bash-rm-agents-after-separator", input: bash("ls; rm -rf ../.agents/x"), ctx: AGY },
  { name: "agy-bash-redirect-into-agents", input: bash("echo x > .agents/y"), ctx: AGY },
  { name: "agy-bash-agents-near-miss-allowed", input: bash("rm -rf .agentsx other.agents"), ctx: AGY },
  { name: "agy-bash-ls-allowed", input: bash("ls -la"), ctx: AGY },
  { name: "agy-bash-cwd-inside-agents", input: bash("ls", "/w/ws1/.agents/sub"), ctx: AGY },
  { name: "claude-bash-cwd-inside-agents", input: bash("ls", "/w/ws1/.agents/sub"), ctx: CTX },
  { name: "agy-bash-native-ban-skipped", input: bash("overbridge status"), ctx: { ...AGY, native: BAN } },
  { name: "claude-bash-native-ban", input: bash("overbridge status"), ctx: { ...CTX, native: BAN } },
  { name: "agy-script-literal-blocked", input: scriptCall("echo ok", ["gh stack checkout 3"]), ctx: AGY },
  { name: "agy-script-literal-agents-rule", input: scriptCall("echo ok", ["rm -rf .agents"]), ctx: AGY },
  { name: "agy-script-literal-foreign-path", input: scriptCall("echo ok", ["ls /w/ws2/x"]), ctx: AGY },
  { name: "agy-script-literal-wrapper-not-checked", input: scriptCall("echo ok", ["overbridge status | tail"]), ctx: AGY },
  { name: "agy-script-command-wrapper-checked", input: scriptCall("overbridge status | tail", ["ls"]), ctx: AGY },
  { name: "agy-script-literal-ticks-not-checked", input: scriptCall("echo ok", ['echo "`ls`"']), ctx: AGY },
  { name: "agy-script-literals-all-allowed", input: scriptCall("echo ok", ["ls", "pwd", "cat a.ts"]), ctx: AGY },
  { name: "agy-script-literal-wake", input: scriptCall("echo ok", ["sleep 120"]), ctx: { ...AGY, checkWake: true } },
  { name: "agy-script-literal-deny-rule", input: scriptCall("echo ok", ["git push --force origin x"]), ctx: { ...AGY, extra: { readPaths: [], deny: [{ regex: "push --force", flags: "", reason: "no force" }] } } },
  { name: "agy-unreadable-tool", input: tool("AgyUnreadable", { agy_tool: "run_command", reason: "agy's run_command call has no CommandLine, so overbridge cannot check it" }), ctx: AGY },
  { name: "agy-write-agents-paths", input: tool("Write", { paths: ["/w/ws1/.agents/hooks.json"] }), ctx: AGY },
  { name: "agy-read-foreign-paths", input: tool("Read", { paths: ["/w/ws2/a.ts"] }), ctx: AGY },
  { name: "agy-write-paths-outside", input: tool("Write", { paths: ["/etc/x"], agy_tool: "mystery" }), ctx: AGY },
];

export const GUARD_CASES: GuardCase[] = [
  { name: "ask-ship-refused", input: ask("Should I ship it?"), ctx: { ...CTX, shipAsk: true } },
  { name: "ask-ship-in-header-refused", input: ask("Ready?", "Open a PR"), ctx: { ...CTX, shipAsk: true } },
  { name: "ask-ship-allowed-with-a-pr", input: ask("Should I ship it?"), ctx: CTX },
  { name: "ask-other-question-allowed", input: ask("Which database should we use?"), ctx: { ...CTX, shipAsk: true } },
  { name: "ask-no-questions-allowed", input: tool("AskUserQuestion", {}), ctx: { ...CTX, shipAsk: true } },
  ...EXTRA_FILE_CASES.map(([name, toolName, input, over]): GuardCase => ({ name: "extra-" + name, input: tool(toolName, input), ctx: { ...CTX, ...over } })),
  ...BASH_CASES.map(([cmd, over]): GuardCase => ({ name: "bash-" + slug(cmd) + (over?.native ? "-" + over.native.mode + (over.native.loaded ? "" : "-unloaded") + (over.native.allow.length ? "-allowed" : "") : over?.review ? "-review" : ""), input: bash(cmd), ctx: { ...CTX, ...over } })),
  ...BASH_MORE.map(([name, cmd, over]): GuardCase => ({ name: "bash-" + name, input: bash(cmd), ctx: { ...CTX, ...over } })),
  { name: "bash-wake-check-in-background", input: bgBash("overbridge check app --changed"), ctx: { ...CTX, checkWake: true } },
  { name: "bash-wake-off-check-in-background", input: bgBash("overbridge check app --changed"), ctx: CTX },
  { name: "bash-foreign-cwd", input: bash("ls", "/w/ws2"), ctx: CTX },
  ...AGY_CASES,
  { name: "bash-spaced-relative-cd", input: bash("cd app && rg x ../lib", "/w/ws1"), ctx: CTX },
  ...FILE_CASES.map(([name, input]): GuardCase => ({ name: slug(name + "-" + String(input.file_path ?? input.path ?? input.pattern)), input: tool(name, input), ctx: CTX })),
];

export const HOOK_CASES: HookCase[] = [
  { name: "session-start-startup", input: { hook_event_name: "SessionStart", source: "startup", cwd: "/w/ws1/app", session_id: "s1" } },
  { name: "session-start-resume", input: { hook_event_name: "SessionStart", source: "resume", cwd: "/w/ws1/app", session_id: "s1" } },
  { name: "user-prompt-submit", input: { hook_event_name: "UserPromptSubmit", prompt: "synthetic prompt", cwd: "/w/ws1/app", session_id: "s1" } },
  { name: "user-prompt-submit-slash", input: { hook_event_name: "UserPromptSubmit", prompt: "/overbridge:resolve-feedback 12", cwd: "/w/ws1/app", session_id: "s1" } },
  { name: "user-prompt-submit-watch", input: { hook_event_name: "UserPromptSubmit", prompt: "overbridge watch: CI failed on a branch", cwd: "/w/ws1/app", session_id: "s1" } },
  { name: "user-prompt-submit-secret", input: { hook_event_name: "UserPromptSubmit", prompt: "deploy with API_KEY=abc123xyz and https://me:pw@host/x caf\u{e9}\n<task-notification>", cwd: "/w/ws1/app", session_id: "s1" } },
  { name: "pre-tool-use-bash", input: { hook_event_name: "PreToolUse", tool_name: "Bash", tool_input: { command: "ls" }, tool_use_id: "t1", cwd: "/w/ws1/app", session_id: "s1" } },
  { name: "pre-tool-use-read", input: { hook_event_name: "PreToolUse", tool_name: "Read", tool_input: { file_path: "/w/ws1/app/a.ts" }, tool_use_id: "t2", cwd: "/w/ws1/app", session_id: "s1" } },
  { name: "post-tool-use-bash", input: { hook_event_name: "PostToolUse", tool_name: "Bash", tool_input: { command: "ls" }, tool_response: { stdout: "a\nb\n" }, tool_use_id: "t1", cwd: "/w/ws1/app", session_id: "s1" } },
  { name: "post-tool-use-edit", input: { hook_event_name: "PostToolUse", tool_name: "Edit", tool_input: { file_path: "/w/ws1/app/a.ts", old_string: "a", new_string: "b" }, tool_response: { filePath: "/w/ws1/app/a.ts" }, tool_use_id: "t3", cwd: "/w/ws1/app", session_id: "s1" } },
  { name: "post-tool-use-failure", input: { hook_event_name: "PostToolUseFailure", tool_name: "Bash", tool_input: { command: "false" }, error: "exit 1", tool_use_id: "t4", cwd: "/w/ws1/app", session_id: "s1" } },
  { name: "post-tool-use-bash-cat", input: { hook_event_name: "PostToolUse", tool_name: "Bash", tool_input: { command: "cat src/a.ts" }, tool_response: { stdout: "x\n" }, tool_use_id: "t5", cwd: "/w/ws1/app", session_id: "s1" } },
  { name: "post-tool-use-bash-rg", input: { hook_event_name: "PostToolUse", tool_name: "Bash", tool_input: { command: "rg -n foo src/a.ts" }, tool_response: { stdout: "src/a.ts:1:foo\n" }, tool_use_id: "t6", cwd: "/w/ws1/app", session_id: "s1" } },
  { name: "notification-permission", input: { hook_event_name: "Notification", notification_type: "permission_prompt", message: "needs permission to use Bash", cwd: "/w/ws1/app", session_id: "s1" } },
  { name: "notification-idle", input: { hook_event_name: "Notification", notification_type: "idle_prompt", message: "waiting for your input", cwd: "/w/ws1/app", session_id: "s1" } },
  { name: "stop", input: { hook_event_name: "Stop", stop_hook_active: false, cwd: "/w/ws1/app", session_id: "s1" } },
  { name: "session-end", input: { hook_event_name: "SessionEnd", reason: "other", cwd: "/w/ws1/app", session_id: "s1" } },
  { name: "pre-compact-manual", input: { hook_event_name: "PreCompact", trigger: "manual", cwd: "/w/ws1/app", session_id: "s1" } },
  { name: "post-compact", input: { hook_event_name: "PostCompact", trigger: "manual", cwd: "/w/ws1/app", session_id: "s1" } },
  { name: "subagent-start", input: { hook_event_name: "SubagentStart", agent_id: "a1", cwd: "/w/ws1/app", session_id: "s1" } },
  { name: "subagent-stop", input: { hook_event_name: "SubagentStop", agent_id: "a1", cwd: "/w/ws1/app", session_id: "s1" } },
];

const call = (id: number, name: string, args: JsonObject): McpRequest => ({ jsonrpc: "2.0", id, method: "tools/call", params: { name, arguments: args } });

export const MCP_CASES: McpCase[] = [
  { name: "initialize-and-list-workspace", who: "workspace", requests: [{ jsonrpc: "2.0", id: 1, method: "initialize", params: { protocolVersion: "2024-11-05" } }, { jsonrpc: "2.0", id: 2, method: "tools/list" }] },
  { name: "list-orchestrator", who: "orchestrator", requests: [{ jsonrpc: "2.0", id: 1, method: "tools/list" }] },
  { name: "call-status", who: "workspace", requests: [{ jsonrpc: "2.0", id: 1, method: "tools/call", params: { name: "mcp__overbridge__status", arguments: { all: true } } }] },
  { name: "call-unknown-tool", who: "workspace", requests: [{ jsonrpc: "2.0", id: 1, method: "tools/call", params: { name: "nope", arguments: {} } }] },
  { name: "call-bad-params", who: "workspace", requests: [{ jsonrpc: "2.0", id: 1, method: "tools/call", params: { arguments: {} } }] },
  { name: "call-argv-shapes", who: "workspace", requests: [
    call(1, "status", { all: true, json: true }),
    call(2, "item_view", { id: 123 }),
    call(3, "item_view", { id: " ENG-7 " }),
    call(4, "history", { by: "commands", hours: "24", failed: "true", idle: "false", tool: "bash" }),
    call(5, "history", { hours: "#0.5", "slower-than": "30s" }),
    call(6, "start", { repo: "app", ids: [1, "2", "3,4"], stack: true, prompt: "  keep my spaces  " }),
    call(7, "gh_issues", { numbers: "12, 34", repo: "acme/app", fields: ["number", "title"], fresh: true }),
    call(8, "gh_issues", { numbers: 12 }),
    call(9, "pr_context", { pr: 12, full: true, repo: "app" }),
    call(10, "checkout", { ref: "#12" }),
    call(11, "skill_begin", { skill: "ship-pr", phase: "plan,implement", config: [] }),
    call(12, "block", { workspace: "ws2", "on-pr": "acme/app#12" }),
    call(13, "phase", { clear: true }),
    call(14, "guard_propose", { why: "because", diff: "--- a/config.yml\n+++ b/config.yml\n" }),
  ] },
  { name: "call-orchestrator-argv", who: "orchestrator", requests: [
    call(1, "send", { workspace: "ws1", text: "  continue  with -x  " }),
    call(2, "rm", { workspace: "ws1", force: true }),
    call(3, "tab", { workspace: "ws1", prompt: "go" }),
    call(4, "ahead", {}),
    call(5, "checkout", { ref: "#12" }),
  ] },
  { name: "call-bad-arguments", who: "workspace", requests: [
    call(1, "item_view", {}),
    call(2, "item_view", { id: "" }),
    call(3, "item_view", { id: true }),
    call(4, "item_view", { id: -5, extra: 1 }),
    call(5, "item_view", { id: "-x" }),
    call(6, "status", { all: "maybe" }),
    call(7, "status", { nope: 1, other: 2 }),
    call(8, "whoami", { x: 1 }),
    call(9, "history", { hours: -1 }),
    call(10, "history", { hours: 0 }),
    call(11, "history", { hours: "abc" }),
    call(12, "history", { hours: { a: 1, b: [1, 2] } }),
    call(13, "history", { by: ["a long list of words to cut the shown value", "and more words after it so it is over sixty"] }),
    call(14, "history", { by: null, hours: "0x10" }),
    call(15, "start", { repo: "app", ids: [{}] }),
    call(16, "start", { repo: "app", ids: "" }),
    call(17, "gh_issues", { numbers: [] }),
    call(18, "gh_issues", { numbers: [12], fields: [1, {}] }),
    call(19, "send", {}),
    call(20, "history", { hours: "Infinity" }),
  ] },
  { name: "call-bad-arguments-orchestrator", who: "orchestrator", requests: [call(1, "send", { workspace: "ws1" }), call(2, "send", { workspace: "ws1", text: "   " }), call(3, "send", { workspace: "--force", text: "x" })] },
  { name: "call-failure-usage", who: "workspace", exec: { code: 1, stdout: "", stderr: "usage: overbridge item view <id>\n" }, requests: [call(1, "item_view", { id: 1 })] },
  { name: "call-failure-hint-start", who: "workspace", exec: { code: 1, stdout: "", stderr: "branch 12-x already exists on origin\n" }, requests: [call(1, "start", { repo: "app", ids: [12] })] },
  { name: "call-failure-hint-phase", who: "workspace", exec: { code: 2, stdout: "", stderr: "usage: overbridge phase <phase>" }, requests: [call(1, "phase", {})] },
  { name: "call-failure-hint-gh-issues", who: "workspace", exec: { code: 1, stdout: "", stderr: "unknown field comments (fields: number)" }, requests: [call(1, "gh_issues", { numbers: [1] })] },
  { name: "call-failure-hint-gh-issues-repo", who: "workspace", exec: { code: 1, stdout: "", stderr: "no repo here" }, requests: [call(1, "gh_issues", { numbers: [1] })] },
  { name: "call-failure-json", who: "workspace", exec: { code: 1, stdout: "", stderr: '{"ok": false, "step": "x", "next": "usage"}' }, requests: [call(1, "pr_status", {})] },
  { name: "call-failure-stdout-only", who: "workspace", exec: { code: 3, stdout: "  boom on stdout  \n", stderr: "  \n" }, requests: [call(1, "repo_ls", {})] },
  { name: "call-failure-no-output", who: "workspace", exec: { code: 4, stdout: "", stderr: "" }, requests: [call(1, "repo_ls", {})] },
  { name: "call-soft-config-get", who: "workspace", exec: { code: 1, stdout: "", stderr: "commands.test is not set" }, requests: [call(1, "config_get", { key: "commands.test" })] },
  { name: "call-soft-sync-main", who: "workspace", exec: { code: 1, stdout: '{"status":"conflict","files":["a"]}', stderr: "" }, requests: [call(1, "sync_main", {})] },
  { name: "call-soft-whoami", who: "orchestrator", exec: { code: 1, stdout: "", stderr: "overbridge: not inside a workspace" }, requests: [call(1, "whoami", {})] },
  { name: "call-success-json-compacted", who: "workspace", exec: { code: 0, stdout: '{\n  "a": [1, 2.50, 1e21, 1e-7, 100000000000000000000000, -0, 0.1],\n  "b": {"z": 1, "a": "é\\n", "z": 2}\n}\n', stderr: "" }, requests: [call(1, "repo_ls", {})] },
  { name: "call-success-text-and-empty", who: "workspace", exec: { code: 0, stdout: "  plain text  \n", stderr: "" }, requests: [call(1, "repo_ls", {}), call(2, "whoami", {})] },
  { name: "call-success-empty", who: "workspace", exec: { code: 0, stdout: "\n", stderr: "" }, requests: [call(1, "repo_ls", {})] },
  { name: "call-success-invalid-json-kept", who: "workspace", exec: { code: 0, stdout: '{"a": [1, 2', stderr: "" }, requests: [call(1, "repo_ls", {})] },
  { name: "call-success-cut-and-spill", who: "workspace", exec: { code: 0, stdout: "[" + Array.from({ length: 6000 }, (_, i) => i).join(",") + "]", stderr: "" }, requests: [call(1, "repo_ls", {})] },
  { name: "call-success-text-cut-and-spill", who: "workspace", exec: { code: 0, stdout: "x".repeat(30_001), stderr: "" }, requests: [call(1, "repo_ls", {})] },
  { name: "call-failure-cut", who: "workspace", exec: { code: 1, stdout: "", stderr: "e".repeat(30_050) }, requests: [call(1, "repo_ls", {})] },
  { name: "request-shapes", who: "workspace", requests: [
    { jsonrpc: "2.0", id: "abc", method: "ping" },
    { jsonrpc: "2.0", id: 1.5, method: "ping" },
    { jsonrpc: "2.0", id: null, method: "ping" },
    { jsonrpc: "2.0", id: 4, method: "tools/call", params: { name: "whoami", arguments: [] } },
    { jsonrpc: "2.0", id: 5, method: "tools/call", params: { name: 7 } },
    { jsonrpc: "2.0", id: 6, method: "tools/call", params: { name: "whoami", arguments: null } },
    { jsonrpc: "2.0", id: 7, method: "initialize", params: { protocolVersion: 3 } },
    { jsonrpc: "2.0", id: 8, method: "initialize" },
    { jsonrpc: "2.0", id: 9 },
    { jsonrpc: "2.0", method: "tools/call", params: { name: "whoami" } },
  ] },
  { name: "ping-and-unknown-method", who: "workspace", requests: [{ jsonrpc: "2.0", id: 1, method: "ping" }, { jsonrpc: "2.0", id: 2, method: "nope" }, { jsonrpc: "2.0", method: "notifications/initialized" }] },
];

/** The guard's verdict on `c`: a block reason wins over advice, which makes it a nudge. */
export const runGuard = (c: GuardCase): Verdict => judge(c).expect;

interface Judged {
  expect: Verdict;
  store?: JsonValue;
}

/** The record a case seeds; an array stands for a store file that holds something other than a record, which the guard must read as no record. */
function stored(store: NudgeState | [] | undefined): NudgeState | undefined {
  if (store === undefined || Array.isArray(store)) return undefined;

  return structuredClone(store);
}

/** The verdict on `c`, and the gh nudge's record after the call when the case has one. */
export function judge(c: GuardCase): Judged {
  const advice: string[] = [];
  let saved: JsonValue | undefined;
  const g = c.ctx.ghNudge;
  const nudge = g && ((view: string, raw: string) => ghNudge(view, raw, { load: () => stored(g.store), save: (s) => { saved = toJson(s); }, now: () => g.now, windowMs: g.windowMs }));
  const extra = c.ctx.extra && { ...c.ctx.extra, deny: (c.ctx.extra.deny ?? []).map((d) => ({ pattern: new RegExp(d.regex, d.flags), reason: d.reason })) };
  const ctx: GuardCtx = { ...c.ctx, extra, native: c.ctx.native && { policy: c.ctx.native, advise: (t) => advice.push(t) }, ghNudge: nudge };
  const reason = check(c.input, ctx);
  const store = g ? { store: saved ?? null } : {};

  if (reason) return { expect: { verdict: "block", reason }, ...store };

  return { expect: advice.length ? { verdict: "nudge", context: advice.join("\n") } : { verdict: "allow" }, ...store };
}

/** A plain-JSON copy of `value`: what a fixture file holds and what a replay compares. */
export function toJson<T extends object | null>(value: T): JsonValue {
  // SAFETY: JSON.parse of JSON.stringify output is JSON by construction
  return JSON.parse(JSON.stringify(value));
}

/** Where a long reply is saved while recording; the fixture names it `<tmp>` so a replay can use any folder. */
const SPILL_DIR = "/tmp/ob-proto-mcp";

/** The replies to `c.requests`, in order (a notification has none). The CLI is faked: it answers `c.exec`, or echoes its argv. */
export async function runMcp(c: McpCase): Promise<JsonValue> {
  const out: JsonValue[] = [];
  const fake = c.exec;
  const exec = async (argv: string[]) => (fake ? { code: fake.code, stdout: fake.stdout, stderr: fake.stderr ?? "" } : { code: 0, stdout: JSON.stringify({ argv }), stderr: "" });
  const saved = process.env.TMPDIR;

  process.env.TMPDIR = SPILL_DIR;

  try {
    for (const req of c.requests) {
      const reply = await handle(c.who, req, exec);

      if (reply) out.push(toJson(reply));
    }
  } finally {
    if (saved === undefined) delete process.env.TMPDIR;
    else process.env.TMPDIR = saved;
    rmSync(SPILL_DIR, { recursive: true, force: true });
  }

  return JSON.parse(normalize(JSON.stringify(out)).replaceAll(SPILL_DIR, "<tmp>"));
}

/** The tool table the Rust MCP server is built from: every row, the failure hints and the example values, as `proto/mcp-tools.json`. */
export function mcpTable(): JsonValue {
  return toJson({
    tools: TOOLS,
    hints: HINTS.map((h) => ({ tool: h.tool, match: { source: h.match.source, flags: h.match.flags }, hint: h.hint })),
    examples: Object.fromEntries(EXAMPLES),
  });
}

/** Clock readings and generated ids, so a recorded file never differs between runs. */
const normalize = (text: string) => text.replace(/[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}/g, "<uuid>").replace(/\d{12,}/g, "<ms>").replace(/\d{4}-\d{2}-\d{2}T[\d:.]+Z/g, "<iso>");

/** Every file under `dir` as relative path → normalized text. */
export function snapshot(dir: string): JsonObject {
  const out: JsonObject = {};

  const walk = (d: string) => {
    for (const name of readdirSync(d).sort()) {
      const p = join(d, name);

      if (statSync(p).isDirectory()) walk(p);
      else out[relative(dir, p)] = normalize(readFileSync(p, "utf8"));
    }
  };

  walk(dir);

  return out;
}

export interface HookResult {
  reply: JsonValue;
  files: JsonObject;
}

const ENV_KEYS = ["OVERBRIDGE_ROOT", "OVERBRIDGE_NAME"] as const;

/** Run one hook payload in a fresh workspace root; the reply is what the hook prints, `files` is what it wrote under `.overbridge`. */
export async function runHook(c: HookCase): Promise<HookResult> {
  const tmp = realpathSync(mkdtempSync(join(tmpdir(), "proto-hook-")));
  const saved = ENV_KEYS.map((k) => process.env[k]);

  try {
    mkdirSync(join(tmp, ".overbridge"), { recursive: true });
    process.env.OVERBRIDGE_ROOT = tmp;
    process.env.OVERBRIDGE_NAME = "ws1";

    const reply = await recordHook(c.input, AgentKind.Claude);

    return { reply: reply === undefined ? null : toJson(reply), files: snapshot(join(tmp, ".overbridge")) };
  } finally {
    ENV_KEYS.forEach((k, i) => {
      const v = saved[i];

      if (v === undefined) delete process.env[k];
      else process.env[k] = v;
    });
    rmSync(tmp, { recursive: true, force: true });
  }
}

/** One fixture file: its path under `proto/fixtures` and its JSON. */
export interface Fixture {
  path: string;
  json: JsonValue;
}

export async function record(): Promise<Fixture[]> {
  const out: Fixture[] = [];

  for (const c of GUARD_CASES) out.push({ path: `guard/${c.name}.json`, json: toJson({ name: c.name, input: c.input, ctx: c.ctx, ...judge(c) }) });

  for (const c of HOOK_CASES) out.push({ path: `hook/${c.name}.json`, json: toJson({ name: c.name, input: c.input, expect: await runHook(c) }) });

  // an absent exec is undefined, which JSON leaves out, so the key order stays name, who, requests, exec, expect
  for (const c of MCP_CASES) out.push({ path: `mcp/${c.name}.json`, json: toJson({ name: c.name, who: c.who, requests: c.requests, exec: c.exec, expect: await runMcp(c) }) });

  return out;
}

import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { getConfigValue, parseYaml, resolveConfig, rootLayersFrom, validateConfig, type ProjectConfig, type RootLayers } from "../src/project-config";
import { errorMessage, type Json } from "../src/util";

// The parity corpus for the Rust ob-config crate: every case runs through the TypeScript implementation and the
// outcome (config JSON or error text) is recorded in test/fixtures/config-corpus.json. test/config-corpus.test.ts
// regenerates it and fails on drift; crates/ob-config replays it and must match.

export const CORPUS_FILE = join(import.meta.dir, "..", "test", "fixtures", "config-corpus.json");

type Outcome = { ok: Json } | { err: string };

export type Case =
  | { name: string; kind: "repo"; yaml: string; root?: boolean; partial?: boolean }
  | { name: string; kind: "resolve"; root: string; repo?: string; repoName?: string; owner?: string }
  | { name: string; kind: "root"; yaml: string }
  | { name: string; kind: "get"; yaml: string; key: string }
  | { name: string; kind: "invalid-yaml"; yaml: string };

export type Recorded = Case & { expect: Outcome };

const here = (f: string) => readFileSync(join(import.meta.dir, "..", f), "utf8");
const CASES: Case[] = [];
const app = (extra: string) => "apps:\n  - id: a\n    start: x\n" + extra;
const repo = (name: string, yaml: string, extra: { root?: boolean; partial?: boolean } = {}): Case => ({ name, kind: "repo", yaml, ...extra });
const root = (name: string, yaml: string): Case => ({ name, kind: "root", yaml });

const REPO_YAML: [string, string][] = [
  ["empty", ""],
  ["version 2", "version: 2\n"],
  ["version 1", "version: 1\n"],
  ["bad ide name", "ide: emacs\n"],
  ["ide number", "ide: 3\n"],
  ["ide no name", "ide:\n  link: x://{path}\n"],
  ["ide typo and github", "ide:\n  name: zed\n  github: yes please\n  lnk: x\n"],
  ["ide link placeholders", 'ide:\n  name: zed\n  link: "x://{file}"\n'],
  ["ide zed", "ide: zed\n"],
  ["ide none", "ide:\n  name: none\n  github: false\n"],
  ["ide custom link", "ide:\n  name: vscode\n  link: 'x://{path}:{line}'\n"],
  ["pm bad name", "project-management:\n  name: trello\n  project: x\n"],
  ["pm no project", "project-management:\n  name: github\n"],
  ["pm number project", "project-management:\n  name: jira\n  project: 123\n  url: https://x\n"],
  ["pm templates", "project-management:\n  name: github\n  project: a/b\n  branch: '{type}/{slug}'\n  workspace: '{foo}-{id}'\n"],
  ["pm full", "project-management:\n  name: github\n  project: a/b\n  tech-debt: label:debt\n  branch: '{type}/{id}-{slug}'\n  workspace: '{repo}-{number}'\n  branch-types: { bug: fix, default: feat }\n  issue-type: Task\n  worklist-jql: ''\n  worklist-scope: all\n  worklist-project: Dav/2\n  worklist-statuses: [todo]\n"],
  ["pm worklist bad", "project-management:\n  name: github\n  project: a/b\n  worklist-scope: mine\n  worklist-project: nope\n  branch-types: [a]\n"],
  ["pm not mapping", "project-management: x\n"],
  ["review personas string", "review:\n  personas: security\n"],
  ["review full", "review:\n  personas: [a, b]\n  exclude: [c]\n  local-dir: .p\n  ship-pr: false\n  max-parallel: 4\n  record: false\n  coderabbit:\n    enabled: false\n    flags: [--foo]\n    timeout-seconds: 60\n"],
  ["review bad", "review:\n  ship-pr: maybe\n  record: 1\n  max-parallel: 21\n  coderabbit:\n    enabled: sometimes\n    flags: [--api-key, --base=x, ok]\n    timeout-seconds: 9000\n    wat: 1\n"],
  ["review not mapping", "review: x\n"],
  ["review coderabbit not mapping", "review:\n  coderabbit: x\n"],
  ["check-inputs not mapping", "check-inputs: x\n"],
  ["check-inputs empty", 'check-inputs:\n  "bun install": []\n'],
  ["check-inputs string", 'check-inputs:\n  "bun install": package.json\n'],
  ["check-inputs ok", 'check-inputs:\n  "bun install": [package.json, bun.lock]\n'],
  ["loop defaults", ""],
  ["loop pr false", "loop:\n  pr: false\n"],
  ["loop pr maybe", "loop:\n  pr: maybe\n"],
  ["loop not mapping", "loop: x\n"],
  ["loop typo", "loop:\n  nopr: true\n"],
  ["loop approve auto", "loop:\n  approve: auto\n"],
  ["loop approve true", "loop:\n  approve: true\n"],
  ["loop approve yes", "loop:\n  approve: yes\n"],
  ["not a mapping", "- a\n"],
  ["commands typo", "commands:\n  tset: x\n"],
  ["commands stranger", "commands:\n  deploy: x\n"],
  ["commands ok", "commands:\n  test: just test\n  lint: 5\n"],
  ["commands not mapping", "commands: x\n"],
  ["top key typo", "projet-management: {}\n"],
  ["extension keys", "x-foo:\n  a: 1\nx-bar: [1, 2]\nx-: 1\n"],
  ["apps missing start", "apps:\n  - id: a\n"],
  ["apps duplicate", "apps:\n  - id: a\n    start: x\n  - id: a\n    start: y\n"],
  ["apps typo key", app("    prot: [1]\n")],
  ["apps ports bad", app("    ports: [0, 70000]\n")],
  ["apps ports dup", app("    ports: [3000, 3000]\n")],
  ["apps when bad", app("    when: never\n")],
  ["apps ready both", app("    ready: { http: 'http://x', tcp: 1 }\n")],
  ["apps ready typo", app("    ready: { ftp: x }\n")],
  ["apps ready neither", app("    ready: {}\n")],
  ["apps ready tcp port token", app("    ports: [3000]\n    ready: { tcp: '{port}' }\n")],
  ["apps ready tcp true", app("    ready: { tcp: true }\n")],
  ["apps ready tcp bad", app("    ready: { tcp: nope }\n")],
  ["apps ready not mapping", app("    ready: x\n")],
  ["apps port token", app("    start: 'run {port}'\n")],
  ["apps full", "apps:\n  - id: web\n    label: Web\n    dir: web\n    start: 'serve {port}'\n    stop: 'kill {port}'\n    prepare: build\n    ports: [3000, 3001]\n    ready: { http: 'http://localhost:{port}' }\n    open: true\n    when: feature-branch\n"],
  ["apps open bad", app("    open: 1\n")],
  ["apps not list", "apps: x\n"],
  ["apps entry not mapping", "apps:\n  - x\n"],
  ["apps stop null", app("    stop: ~\n")],
  ["apps id bad", 'apps:\n  - id: "../x"\n    start: x\n'],
  ["apps id dotted", "apps:\n  - id: api.v2\n    start: x\n"],
  ["shell string", "shell: nix develop --command\n"],
  ["shell mapping", "shell:\n  enter: e\n  env: v\n  key: [a, b]\n"],
  ["shell number", "shell: 3\n"],
  ["shell no enter", "shell:\n  env: v\n"],
  ["shell key without env", "shell:\n  enter: e\n  key: [a]\n"],
  ["shell typo", "shell:\n  enter: e\n  entr: x\n"],
  ["shell key bad entries", "shell:\n  enter: e\n  env: v\n  key: [1, '']\n"],
  ["shell empty", "shell: ''\n"],
  ["check-queue defaults", "check-queue: {}\n"],
  ["check-queue repo ignores root keys", "check-queue:\n  timeout-seconds: 600\n  threads: 9\n  heavy-max-parallel: 0\n  timeout-rules: [{ match: x, seconds: 5 }]\n"],
  ["check-queue values", "check-queue:\n  max-load-percent: 400\n  max-cpu-percent: 90\n  max-parallel: 3\n  stall-seconds: 5\n  wait-seconds: 5\n  skip-queue-seconds: 0\n  reuse-ref-checks: false\n  bin-dirs: [bin, tools/bin]\n  priority: low\n"],
  ["check-queue bin-dirs empty", "check-queue:\n  bin-dirs: []\n"],
  ["check-queue reuse bad", "check-queue:\n  reuse-ref-checks: 1\n"],
  ["check-queue not mapping", "check-queue: 5\n"],
  ["check-queue float", "check-queue:\n  max-load-percent: 1.5\n"],
  ["check-queue zero", "check-queue:\n  max-parallel: 0\n"],
  ["check-queue negative", "check-queue:\n  skip-queue-seconds: -1\n"],
  ["check-queue string number", "check-queue:\n  wait-seconds: '10'\n"],
  ["check-queue typo", "check-queue:\n  timeout-secs: 10\n"],
  ["check-queue rules", "check-queue:\n  priority: low\n  priority-rules:\n    - { priority: high, item: '^TIP-' }\n    - { priority: low, branch: '^chore/' }\n    - { priority: high, type: '^Story$' }\n    - { priority: low, label: tech-debt }\n"],
  ["check-queue rules not list", "check-queue:\n  priority-rules: tip\n"],
  ["check-queue rule no pattern", "check-queue:\n  priority-rules:\n    - { priority: high }\n"],
  ["check-queue rule typo", "check-queue:\n  priority-rules:\n    - { priority: high, branch: x, colour: y }\n"],
  ["check-queue rule null patterns", "check-queue:\n  priority-rules:\n    - { priority: high, type: null, label: null }\n"],
  ["check-queue rule not mapping", "check-queue:\n  priority-rules: [x]\n"],
  ["check-scope in repo", "check-scope:\n  mode: warn\n"],
  ["check-assertions in repo", "check-assertions:\n  mode: off\n"],
  ["diff in repo", "diff:\n  generated: ['*.lock']\n"],
  ["ci in repo", "ci:\n  gates: [x]\n"],
  ["hooks in repo", "hooks:\n  post-add: x\n"],
  ["buttons in repo", "buttons:\n  - id: a\n    label: A\n    run: x\n"],
  ["mcp-servers in repo", "mcp-servers: [a]\n"],
  ["check-changed", "check-changed:\n  split: false\n  test-args: [--affected]\n"],
  ["check-changed bad", "check-changed:\n  split: 1\n  test-args: x\n  wat: 1\n"],
  ["check-changed not mapping", "check-changed: x\n"],
  ["icebox", "icebox:\n  prune: [node_modules, ./target/, dist]\n  idle-days: 3\n"],
  ["icebox bad paths", "icebox:\n  prune: [/abs, ../up, a/../b, .git, .claude/x, 'a*', 'a:b', 'a//b', '.']\n  idle-days: 0\n"],
  ["icebox not mapping", "icebox: x\n"],
  ["pre-commit", "pre-commit:\n  skip: false\n  run: 'lint {base}'\n"],
  ["pre-commit bad", "pre-commit:\n  skip: 1\n  run: ''\n  wat: 1\n"],
  ["pre-commit run only", "pre-commit:\n  run: x\n"],
  ["pre-commit not mapping", "pre-commit: x\n"],
  ["agent zero comments", "agent:\n  zero-comments: true\n"],
  ["agent bad", "agent:\n  zero-comments: 1\n"],
  ["agent not mapping", "agent: x\n"],
  ["board columns", "board:\n  columns:\n    In Progress: in-progress\n    ' Done ': done\n"],
  ["board bad", "board:\n  columns:\n    Todo: later\n  wat: 1\n"],
  ["board not mapping", "board: x\n"],
  ["board columns not mapping", "board:\n  columns: x\n"],
  ["everything at once", "ide: emacs\nversion: 3\ncommands:\n  tset: x\n"],
  ["null sections", "apps: ~\ncommands: ~\nreview: ~\nloop: ~\nshell: ~\nide: ~\ncheck-queue: ~\n"],
  ["overbridge.example.yml", here("overbridge.example.yml")],
  ["overbridge.yml", here("overbridge.yml")],
];

for (const [name, yaml] of REPO_YAML) CASES.push(repo(name, yaml));

const ROOT_REPO: [string, string][] = [
  ["hooks string and list", "hooks:\n  post-add: a\n  post-pr: [b, c]\n  pre-remove: ''\n"],
  ["hooks bad", "hooks:\n  post-add: [1]\n  nope: x\n"],
  ["hooks not mapping", "hooks: x\n"],
  ["hooks empty list", "hooks:\n  post-add: []\n"],
  ["check-scope", "check-scope:\n  mode: warn\n  max-projects: 9\n"],
  ["check-scope off", "check-scope:\n  mode: off\n"],
  ["check-scope bad", "check-scope:\n  mode: sometimes\n  max-projects: 0\n  wat: 1\n"],
  ["check-scope not mapping", "check-scope: x\n"],
  ["check-assertions", "check-assertions:\n  mode: fail\n  helpers: [expectOk]\n"],
  ["check-assertions off", "check-assertions:\n  mode: off\n"],
  ["check-assertions bad", "check-assertions:\n  mode: x\n  helpers: x\n"],
  ["diff", "diff:\n  generated: ['*.lock']\n  context: 2\n  relaxed-context: 5\n"],
  ["diff bad", "diff:\n  context: 0\n  wat: 1\n"],
  ["diff not mapping", "diff: x\n"],
  ["ci gates", "ci:\n  gates: ['^Approve', 'policy']\n"],
  ["ci gates bad regex", "ci:\n  gates: ['(']\n"],
  ["ci not mapping", "ci: x\n"],
  ["mcp-servers", "mcp-servers: [a, b]\n"],
  ["mcp-servers bad", "mcp-servers: [1, '']\n"],
  ["buttons", "buttons:\n  - id: a\n    label: A\n    run: x\n  - id: b\n    label: B\n    url: https://x\n    side: left\n  - id: c\n    label: C\n    status: s\n"],
  ["buttons bad", "buttons:\n  - id: a\n    label: A\n    run: x\n    url: y\n  - id: a\n    label: B\n  - id: '../x'\n    run: x\n    side: middle\n  - x\n"],
  ["buttons not list", "buttons: x\n"],
  ["check-queue root keys", "check-queue:\n  timeout-seconds: 360\n  max-load-percent: 50\n  threads: 4\n  heavy-max-parallel: 0\n  heavy-threads: 3\n  heavy-memory-mb: 2048\n  heavy-timeout-seconds: 600\n  timeout-headroom: 3\n  max-timeout-seconds: 900\n  timeout-rules: [{ match: 'nx run portal:build', seconds: 420 }]\n"],
  ["check-queue root keys bad", "check-queue:\n  heavy-timeout-seconds: 4000\n  max-timeout-seconds: 0\n  threads: -1\n  timeout-rules: [{ match: x }, { seconds: 5 }, 3, { match: x, seconds: 5, wat: 1 }]\n"],
  ["check-queue timeout-rules not list", "check-queue:\n  timeout-rules: x\n"],
  ["check-queue threads zero", "check-queue:\n  threads: 0\n"],
  ["partial pm", "project-management:\n  name: github\n"],
  ["partial app", "apps:\n  - id: a\n"],
  ["partial button", "buttons:\n  - id: a\n    label: A\n"],
];

for (const [name, yaml] of ROOT_REPO) {
  CASES.push(repo("root: " + name, yaml, { root: true }));
  CASES.push(repo("partial root: " + name, yaml, { root: true, partial: true }));
}

CASES.push(repo("partial: pm missing project", "project-management:\n  name: github\n", { partial: true }));

CASES.push(repo("partial: app missing start", "apps:\n  - id: a\n", { partial: true }));

CASES.push(repo("partial: shell missing enter", "shell:\n  env: x\n", { partial: true }));

const ROOT_YAML: [string, string][] = [
  ["empty", ""],
  ["version", "version: 2\n"],
  ["unknown key", "wat: 1\n"],
  ["defaults owners repos", "defaults:\n  loop: { approve: auto }\nowners:\n  Acme:\n    loop: { pr: false }\n  other: ~\nrepos:\n  app:\n    commands: { test: x }\n"],
  ["layers bad shapes", "defaults: x\nowners: x\nrepos: x\n"],
  ["layer entries bad", "owners:\n  a: x\nrepos:\n  b: [1]\n"],
  ["layer invalid content", "defaults:\n  loop: { approve: x }\nrepos:\n  a:\n    commands: { nope: 1 }\n"],
  ["layer root-only keys allowed", "defaults:\n  hooks: { post-add: x }\n  check-scope: { mode: warn }\n  mcp-servers: [a]\n"],
  ["skill-extensions etc", "skill-extensions: [a]\npersona-dirs: [b]\ngithub-orgs: [c, d]\n"],
  ["priority-classes", "priority-classes:\n  - { name: urgent, icon: '!', nice: 1 }\n  - { name: normal, icon: '-', default: true, background: true }\n"],
  ["priority-classes bad", "priority-classes:\n  - { name: a, icon: x, nice: 40, default: 1, background: 1 }\n  - { name: a, icon: y, default: true }\n  - { name: b, icon: z, default: true }\n  - x\n  - { icon: q }\n"],
  ["priority-classes empty", "priority-classes: []\n"],
  ["agent", "agent: agy\n"],
  ["agent bad", "agent: gemini\n"],
  ["agent-rules", "agent-rules:\n  - { agent: agy, priority: [p1], labels: [x], parent: ['a/b#3'] }\n"],
  ["agent-rules bad", "agent-rules:\n  - { agent: nope, parent: ['#4', ' 5 '] }\n  - { agent: claude }\n  - x\n  - { agent: claude, wat: 1, labels: [a] }\n"],
  ["agent-rules not list", "agent-rules: x\n"],
  ["agent-launch", "agent-launch:\n  claude:\n    env: { FOO: bar, N: 1, B: true }\n    args: [--chrome]\n"],
  ["agent-launch bad", "agent-launch:\n  claude:\n    env: { OVERBRIDGE_X: 1, '1A': x, OK: [1] }\n  wat: {}\n  agy: x\n"],
  ["agent-launch env not mapping", "agent-launch:\n  claude:\n    env: x\n    args: x\n"],
  ["agent-launch not mapping", "agent-launch: x\n"],
  ["bindings", "bindings:\n  sidebar:\n    N: { label: note, prompt: Note, run: 'overbridge note \"$OVERBRIDGE_INPUT\"' }\n    P: { label: priority, run: 7 }\n  tickets:\n    T: { label: ticket sync, send: /ticket-sync, to: '@root' }\n  prs: ~\n"],
  ["bindings bad", "bindings:\n  sidebar:\n    NN: { label: x, run: y }\n    ' ': { label: x, run: y }\n    B: x\n    C: { run: a, send: b, label: c }\n    D: { label: d }\n    E: { send: '!rm', to: root, wat: 1 }\n    F: { label: f, run: a, to: '@root' }\n    G: { label: '', run: '' }\n  tickets: x\n  wat: {}\n"],
  ["bindings not mapping", "bindings: x\n"],
  ["bindings empty", "bindings:\n  sidebar: {}\n"],
  ["flags", "cpu-priority: false\nreap: false\nbundled-mods: false\nmods-dir: m\n"],
  ["tmux-conf", "tmux-conf: ~/.config/overbridge/tmux.conf\n"],
  ["tmux-conf empty", "tmux-conf: ''\n"],
  ["x- keys", "x-acme:\n  squad: core\nx-oli: { groups: [MINE, REVIEWING, SIDE] }\nx-list: [1, 2]\n"],
  ["x- bare prefix", "x-: 1\n"],
  ["flags bad", "cpu-priority: 1\nreap: 1\nbundled-mods: 1\n"],
  ["agent-gate", "agent-gate:\n  max-running: 3\n  max-cpu-percent: 50\n  wait-seconds: 9\n"],
  ["agent-gate off", "agent-gate: false\n"],
  ["agent-gate bad", "agent-gate: x\n"],
  ["agent-gate typo", "agent-gate:\n  max-runing: 3\n"],
  ["check-wake", "check-wake:\n  agent-wait-seconds: 5\n  icebox-after-minutes: false\n"],
  ["check-wake off", "check-wake: false\n"],
  ["check-wake bad", "check-wake: x\n"],
  ["prices", "prices:\n  m:\n    input: 3\n    output: 15\n    cache-write-5m: 3.75\n    cache-read: 0.3\n"],
  ["prices bad", "prices:\n  a: x\n  b: { input: -1 }\n  c: { input: 1, output: 2, wat: 3 }\n"],
  ["prices not mapping", "prices: x\n"],
  ["perf", "perf:\n  idle-days: 3\n  live-export: false\n  usage-interval-seconds: 5\n"],
  ["perf bad", "perf:\n  idle-days: 0\n  wat: 1\n"],
  ["perf not mapping", "perf: x\n"],
  ["timeouts", "timeouts:\n  pass-seconds: 5\n  gh-seconds: 3600\n"],
  ["timeouts bad", "timeouts:\n  pass-seconds: 4000\n  wat: 1\n"],
  ["timeouts not mapping", "timeouts: x\n"],
  ["watch", "watch:\n  enabled: false\n  idle-minutes: 5\n  local-review: false\n  local-review-idle-minutes: 6\n  bots: ['^bot$']\n  nudge: false\n  nudge-cooldown-minutes: 7\n  nudge-max: 8\n  nudge-thaw: true\n  draft-hold-hours: 0\n  skip-main-red: false\n  conditional-poll: false\n  reconcile-minutes: 9\n"],
  ["watch bad", "watch:\n  enabled: 1\n  nudge: 1\n  idle-minutes: 0\n  reconcile-minutes: 2000\n  bots: ['(']\n  wat: 1\n"],
  ["watch not mapping", "watch: x\n"],
  ["watch webhooks", "watch:\n  webhooks:\n    enabled: true\n    port: 5000\n    secret-env: MY_SECRET\n    secret-command: [op, read]\n    max-body-kb: 10\n    events: [push, check_run]\n"],
  ["watch webhooks bad", "watch:\n  webhooks:\n    enabled: 1\n    port: 80\n    secret-env: 'abc def'\n    events: [nope]\n    wat: 1\n"],
  ["watch webhooks not mapping", "watch:\n  webhooks: x\n"],
  ["review-env", "review-env:\n  enabled: true\n  max-active: 5\n  include-teams: true\n"],
  ["review-env bad", "review-env:\n  enabled: 1\n  include-teams: 1\n  max-active: 0\n"],
  ["review-env not mapping", "review-env: x\n"],
  ["reclaim", "reclaim:\n  enabled: false\n  cpu-percent: 50\n  memory-percent: 60\n  samples: 2\n  grace-seconds: 1\n  machine:\n    dry-run: true\n    cpu-limit: 80\n    psi-cpu: 0\n    protect: [a]\n    pause: false\n"],
  ["reclaim off", "reclaim: false\n"],
  ["reclaim machine off", "reclaim:\n  machine: false\n"],
  ["reclaim bad", "reclaim:\n  enabled: 1\n  cpu-percent: 101\n  wat: 1\n  machine:\n    enabled: 1\n    dry-run: 1\n    cpu-limit: 0\n    wat: 1\n"],
  ["reclaim not mapping", "reclaim: x\n"],
  ["reclaim machine not mapping", "reclaim:\n  machine: x\n"],
  ["gh-bulk", "gh-bulk:\n  enabled: false\n  meta-ttl-seconds: 5\n  state-ttl-seconds: 0\n  max-entries: 9\n  nudge: false\n  window-seconds: 3\n"],
  ["gh-bulk off", "gh-bulk: false\n"],
  ["gh-bulk bad", "gh-bulk:\n  enabled: 1\n  max-entries: 0\n  wat: 1\n"],
  ["gh-bulk not mapping", "gh-bulk: x\n"],
  ["native-tools", "native-tools:\n  mode: nudge\n  allow: [a]\n"],
  ["native-tools off", "native-tools: false\n"],
  ["native-tools bad", "native-tools:\n  mode: x\n"],
  ["native-tools not mapping", "native-tools: x\n"],
  ["rust", "rust:\n  hook: shadow\n  cli: on\n"],
  ["rust bad mode", "rust:\n  hook: maybe\n"],
  ["rust unknown key", "rust:\n  gui: on\n"],
  ["rust not mapping", "rust: on\n"],
  ["request", "request:\n  enabled: false\n  env: [A]\n  max-pending: 2\n  expiry-seconds: 30\n  timeout-seconds: 40\n  max-per-hour: 5\n  output-bytes: 1000\n  grant-hours: 2\n  prompts: true\n  prompt-timeout-seconds: 9\n"],
  ["request bad", "request:\n  enabled: 1\n  prompts: 1\n  max-pending: 11\n  allow: x\n  wat: 1\n"],
  ["request allow shape", "request:\n  allow: [x, [1]]\n"],
  ["request not mapping", "request: x\n"],
  ["logs", "logs:\n  level: debug\n  max-size: 1MB\n  max-total: 1g\n  max-age: 2h\n  max-files: 3\n"],
  ["logs bad", "logs:\n  level: loud\n  max-size: big\n  max-total: 0\n  max-age: 0d\n  max-files: 0\n  wat: 1\n"],
  ["logs numbers", "logs:\n  max-size: 4096\n  max-age: 3\n  max-files: 2\n"],
  ["logs not mapping", "logs: x\n"],
  ["working-hours", "working-hours:\n  days: [mon, tue, mon]\n  start: '09:00'\n  end: '17:30'\n  breaks:\n    - { start: '12:00', end: '13:00' }\n"],
  ["working-hours bad", "working-hours:\n  days: [funday]\n  start: 9\n  end: '25:00'\n  wat: 1\n"],
  ["working-hours missing", "working-hours: {}\n"],
  ["working-hours order", "working-hours:\n  days: [mon]\n  start: '10:00'\n  end: '09:00'\n  breaks: [{ start: '08:00', end: '08:30' }, { start: '12:00', end: '11:00' }, x]\n"],
  ["working-hours breaks not list", "working-hours:\n  days: [mon]\n  start: '09:00'\n  end: '17:00'\n  breaks: x\n"],
  ["working-hours not mapping", "working-hours: x\n"],
  ["guard", "guard:\n  read-paths: [/a]\n  read-root-config: false\n  require-check: [tsc]\n  require-check-scripts: [build]\n  deny:\n    - { pattern: '^rm ', reason: no rm }\n"],
  ["guard bad", "guard:\n  read-root-config: 1\n  deny: x\n  wat: 1\n"],
  ["guard deny bad", "guard:\n  deny:\n    - x\n    - { pattern: '(', reason: r }\n    - { pattern: a }\n    - { pattern: a, reason: r, wat: 1 }\n"],
  ["guard not mapping", "guard: x\n"],
  ["guard deny slash", "guard:\n  deny:\n    - { pattern: 'rm -rf /', reason: r }\n    - { pattern: '[/]x', reason: r }\n    - { pattern: 'a\\/b', reason: r }\n"],
  ["guard deny empty", "guard:\n  deny:\n    - { pattern: '', reason: r }\n"],
  ["guard deny inline flag", "guard:\n  deny:\n    - { pattern: '(?i)rm -rf', reason: r }\n"],
  ["guard deny posix class", "guard:\n  deny:\n    - { pattern: '[[:alpha:]]', reason: r }\n"],
  ["guard deny text anchor", "guard:\n  deny:\n    - { pattern: '\\\\Arm', reason: r }\n"],
  ["decorators", "decorators:\n  - { id: oli, run: oli decorate }\n  - { id: team.badges, run: 'sh x', timeout-seconds: 5, refresh-seconds: 300, groups: [MINE, SIDE] }\n"],
  ["decorators bad", "decorators:\n  - x\n  - { id: '-x', run: r }\n  - { id: a, run: r, timeout-seconds: 500, refresh-seconds: 0, groups: x, wat: 1 }\n  - { id: b }\n  - { id: c, run: r }\n  - { id: c, run: r }\n"],
  ["decorators numeric id", "decorators:\n  - { id: 7, run: r, groups: [] }\n"],
  ["decorators empty", "decorators: []\n"],
  ["decorators not list", "decorators: x\n"],
  ["everything wrong", "version: 3\nwat: 1\nreap: 1\nagent: x\n"],
];

for (const [name, yaml] of ROOT_YAML) CASES.push(root(name, yaml));

const ROOTS = {
  plain: "",
  defaults: "defaults:\n  loop: { approve: auto }\n  commands: { test: root-test }\n  ci: { gates: [policy] }\n  check-queue: { timeout-seconds: 90, max-parallel: 2 }\n  ide: zed\n",
  owners: "defaults:\n  commands: { lint: d-lint }\n  ide: zed\nowners:\n  acme:\n    commands: { lint: o-lint, test: o-test }\n    ide: { name: vscode }\n    loop: { pr: false }\nrepos:\n  app:\n    commands: { test: r-test }\n    ide: { github: false }\n    review: { personas: ~ }\n",
  classes: "priority-classes:\n  - { name: urgent, icon: '!' }\n  - { name: normal, icon: '-', default: true }\ndefaults:\n  check-queue: { priority: urgent }\n",
  nullers: "defaults:\n  loop: { pr: false }\n  commands: { test: x }\n  check-queue: { timeout-seconds: 90, heavy-memory-mb: 100 }\nrepos:\n  app:\n    commands: ~\n    check-queue: { threads: 1 }\n",
  mcp: "defaults:\n  mcp-servers: [a]\nrepos:\n  app:\n    mcp-servers: [b]\n",
  extensions: "x-acme:\n  squad: core\n  team: a\ndefaults:\n  x-acme:\n    team: b\nrepos:\n  app:\n    x-acme:\n      lead: c\n",
  extensionOwners: "x-acme:\n  squad: core\n  team: a\ndefaults:\n  x-acme:\n    team: b\nowners:\n  acme:\n    x-acme:\n      tier: o\n      lead: o\nrepos:\n  app:\n    x-acme:\n      lead: c\n",
};

const RESOLVE: [string, keyof typeof ROOTS | string, string | undefined, string | undefined, string | undefined][] = [
  ["no repo file, plain root", "plain", undefined, "app", undefined],
  ["repo file only", "plain", "commands:\n  test: just test\nloop:\n  pr: false\n", "app", undefined],
  ["defaults under repo file", "defaults", "commands:\n  lint: l\n", "app", undefined],
  ["repo file overrides defaults", "defaults", "loop:\n  approve: ask\ncommands:\n  test: mine\n", "app", undefined],
  ["repo file timeout ignored", "defaults", "check-queue:\n  timeout-seconds: 600\n  max-parallel: 3\n", "app", undefined],
  ["repo file check-queue null keeps root limits", "defaults", "check-queue: ~\n", "app", undefined],
  ["repo file root-only rejected", "defaults", "ci:\n  gates: [x]\n", "app", undefined],
  ["repo file invalid", "defaults", "commands:\n  nope: 1\n", "app", undefined],
  ["owner layer", "owners", "commands:\n  build: b\n", "app", "Acme"],
  ["owner mismatch", "owners", "commands:\n  build: b\n", "app", "other"],
  ["no repo name", "owners", undefined, undefined, "acme"],
  ["ide name drops link", "owners", undefined, "app", "acme"],
  ["ide string under mapping", "owners", "ide: vscode\n", "app", "acme"],
  ["ide link mapping", "owners", "ide:\n  name: zed\n  link: 'z://{path}'\n", "app", "acme"],
  ["root repos override file", "owners", "commands:\n  test: file-test\n", "app", "acme"],
  ["custom classes", "classes", "check-queue:\n  priority: nope\n", "app", undefined],
  ["nullers", "nullers", "commands:\n  lint: x\n", "app", undefined],
  ["mcp servers layered", "mcp", undefined, "app", undefined],
  ["root x- keys under defaults and repos", "extensions", undefined, "app", undefined],
  ["repo file overrides root x- keys", "extensions", "x-acme:\n  squad: web\n", "app", undefined],
  ["owners over root x- keys", "extensionOwners", undefined, "app", "acme"],
  ["root x- keys alone", "x-acme:\n  squad: core\n", undefined, undefined, undefined],
  ["bad root", "defaults:\n  wat: 1\n", undefined, "app", undefined],
  ["root layer invalid", "defaults:\n  loop: { approve: x }\n", undefined, "app", undefined],
];

for (const [name, rootKey, repoYaml, repoName, owner] of RESOLVE) {
  // SAFETY: the test on the left checked that rootKey is a key of ROOTS.
  const rootYaml = rootKey in ROOTS ? ROOTS[rootKey as keyof typeof ROOTS] : rootKey;
  CASES.push({ name: "resolve: " + name, kind: "resolve", root: rootYaml, repo: repoYaml, repoName, owner });
}

const GETS: [string, string, string][] = [
  ["loop.pr default", "", "loop.pr"],
  ["loop.approve", "loop:\n  approve: auto\n", "loop.approve"],
  ["commands.test", "commands:\n  test: t\n", "commands.test"],
  ["commands.build unset", "", "commands.build"],
  ["project-management.name", "project-management:\n  name: github\n  project: a/b\n", "project-management.name"],
  ["review.local-dir", "", "review.local-dir"],
  ["review.coderabbit.timeout-seconds", "", "review.coderabbit.timeout-seconds"],
  ["check-queue.max-load-percent", "", "check-queue.max-load-percent"],
  ["extension", "x-foo:\n  a-b: 1\n", "x-foo.a-b"],
  ["extension missing", "", "x-foo.a"],
  ["unknown", "", "nope.nope"],
  ["through a scalar", "", "loop.pr.deeper"],
  ["whole section", "loop:\n  pr: false\n", "loop"],
];

for (const [name, yaml, key] of GETS) CASES.push({ name: "get: " + name, kind: "get", yaml, key });

const SCALARS: readonly (readonly [string, string])[] = [
  ["hex int", "check-queue:\n  max-load-percent: 0x10\n"],
  ["leading zero int", "check-queue:\n  max-load-percent: 010\n"],
  ["octal 0o", "check-queue:\n  max-load-percent: 0o10\n"],
  ["exponent int", "check-queue:\n  max-load-percent: 1e3\n"],
  ["fraction", "check-queue:\n  max-load-percent: 1.5\n"],
  ["integral float", "check-queue:\n  max-load-percent: 200.0\n"],
  ["plus sign", "check-queue:\n  max-load-percent: +5\n"],
  ["leading dot", "check-queue:\n  max-load-percent: .5\n"],
  ["underscore int", "check-queue:\n  max-load-percent: 1_000\n"],
  ["infinity", "check-queue:\n  max-load-percent: .inf\n"],
  ["yes as bool", "loop:\n  pr: yes\n"],
  ["on as bool", "loop:\n  pr: on\n"],
  ["True as bool", "loop:\n  pr: True\n"],
  ["quoted bool", "loop:\n  pr: \"true\"\n"],
  ["tilde null", "loop:\n  pr: ~\n"],
  ["Null word", "loop:\n  pr: Null\n"],
  ["number as string", "commands:\n  test: 123\n"],
  ["bool as string", "commands:\n  test: true\n"],
  ["null command", "commands:\n  test: null\n"],
  ["numeric key", "board:\n  columns:\n    1: todo\n"],
  ["two documents", "version: 1\n---\nloop:\n  pr: false\n"],
  ["comments only", "# nothing\n"],
  ["anchor and alias", "commands: &c\n  test: a\nreview:\n  exclude: [x]\n"],
  ["merge key", "base: &b\n  test: a\ncommands:\n  <<: *b\n"],
  ["block scalar", "commands:\n  test: |\n    a\n    b\n"],
  ["duplicate key", "loop:\n  pr: true\nloop:\n  pr: false\n"],
  ["flow mapping", "loop: { pr: false, approve: auto }\n"],
  ["unicode", "commands:\n  test: \"é 😀\"\n"],
];

for (const [name, yaml] of SCALARS) CASES.push({ name: "scalar: " + name, kind: "repo", yaml });

for (const [name, yaml] of [["tab indentation", "a:\n\tb: 1\n"], ["unclosed flow", "a: [1, 2\n"], ["bad mapping", "a: b: c\n"]] as const) CASES.push({ name: "invalid yaml: " + name, kind: "invalid-yaml", yaml });

function run(c: Case): Outcome {
  try {
    switch (c.kind) {
      case "repo":
        return { ok: plain(validateConfig(parseYaml(c.yaml, "f.yml"), "f.yml", { root: c.root ?? false, partial: c.partial ?? false })) };
      case "root":
        return { ok: plain(rootLayersFrom(parseYaml(c.yaml, "config.yml"), "config.yml")) };
      case "resolve": {
        const layers = rootLayersFrom(parseYaml(c.root, "config.yml"), "config.yml");
        const raw = c.repo === undefined ? undefined : parseYaml(c.repo, "overbridge.yml");

        return { ok: plain(resolveConfig(raw, c.repoName, "overbridge.yml", layers, c.owner ?? "")) };
      }

      case "get": {
        const config = validateConfig(parseYaml(c.yaml, "f.yml"), "f.yml");
        const value = getConfigValue(config, c.key);

        return { ok: value === undefined ? { missing: true } : { value } };
      }

      case "invalid-yaml":
        parseYaml(c.yaml, "f.yml");

        return { err: "expected invalid YAML" };
    }
  } catch (e) {
    return { err: errorMessage(e) };
  }
}

/** `value` as the plain JSON the corpus file stores: a RegExp becomes { regex, flags }. */
function plain(value: ProjectConfig | RootLayers): Json {
  // SAFETY: JSON.parse of JSON.stringify output holds only JSON values.
  return JSON.parse(JSON.stringify(value, (_key, v) => (v instanceof RegExp ? { regex: v.source, flags: v.flags } : v))) as Json;
}

export function buildCorpus(): Recorded[] {
  // SAFETY: run(c) is the outcome that Recorded adds to a Case.
  return CASES.map((c) => ({ ...c, expect: run(c) }) as Recorded);
}

export const corpusText = () => JSON.stringify(buildCorpus(), null, 1) + "\n";

if (import.meta.main) {
  writeFileSync(CORPUS_FILE, corpusText());
  console.log("wrote " + CORPUS_FILE);
}

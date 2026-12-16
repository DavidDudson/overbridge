import { describe, expect, test } from "bun:test";
import type { JsonObject } from "../src/json";
import { adviceFor, callText, coverage, describeParam, exampleArgs, failureText, GH_FIELDS, HISTORY_BY, PLANNED, softFailure, STAYS_SHELL, TOOLS, toArgs, toArgv } from "../src/native-tools";
import { CALL_VIEWS } from "../src/call-stats";
import { ALL_FIELDS } from "../src/gh-bulk-cmd";

const native = (cmd: string) => {
  const a = adviceFor(cmd.split(" "));

  if (a?.kind !== "native") throw new Error(cmd + " -> " + JSON.stringify(a));

  return { tool: a.tool, args: a.args };
};

describe("table", () => {
  test("tool names are unique and every spec round-trips its own argv", () => {
    expect(new Set(TOOLS.map((s) => s.tool)).size).toBe(TOOLS.length);

    for (const s of TOOLS) {
      const args: JsonObject = {};

      for (const p of s.positionals) if (p.required) args[p.name] = p.rest ? ["x"] : "x";
      const built = toArgv(s, args);

      if (!("argv" in built)) throw new Error(s.tool + ": " + built.why);
      const back = adviceFor(built.argv);

      expect(back?.kind === "native" && back.tool).toBe(s.tool);
    }
  });

  test("nothing is both a tool and shell or planned", () => {
    for (const s of TOOLS) {
      expect(STAYS_SHELL.some((x) => x.cli === s.cli.join(" "))).toBe(false);
      expect(PLANNED.some((x) => x.cli === s.cli.join(" "))).toBe(false);
    }
  });
});

describe("mapping from a Bash call", () => {
  test.each([
    ["status", "status", {}],
    ["status --all --json", "status", { all: true }],
    ["status -a", "status", { all: true }],
    ["whoami", "whoami", {}],
    ["prereqs", "prereqs", {}],
    ["ext loop-item plan", "ext", { skill: "loop-item", phase: "plan" }],
    ["ext list", "ext", { skill: "list" }],
    ["phase plan", "phase", { phase: "plan" }],
    ["phase implement --stack 2/3", "phase", { phase: "implement", stack: "2/3" }],
    ["phase --clear", "phase", { clear: true }],
    ["start app 12", "start", { repo: "app", ids: ["12"] }],
    ["start app --task spike --prompt hello", "start", { repo: "app", task: "spike", prompt: "hello" }],
    ["start app --stack 1 2 3 --name s", "start", { repo: "app", stack: true, name: "s", ids: ["1", "2", "3"] }],
    ["send ws1 -- hello there", "send", { workspace: "ws1", text: "hello there" }],
    ["send ws1 hello there", "send", { workspace: "ws1", text: "hello there" }],
    ["tab ws1", "tab", { workspace: "ws1" }],
    ["rm ws1 --force", "rm", { workspace: "ws1", force: true }],
    ["cleanup --json", "cleanup", {}],
    ["prs triage", "prs_triage", {}],
    ["pr checks", "pr_checks", {}],
    ["pr checks app --pr 5", "pr_checks", { repo: "app", pr: "5" }],
    ["checkout #12", "checkout", { ref: "#12" }],
    ["checkout app feat/x", "checkout", { repo: "app", ref: "feat/x" }],
    ["release", "release", {}],
    ["release --cleanup --reason done --items 4,5", "release", { cleanup: true, reason: "done", items: "4,5" }],
    ["cleanup mark --reason dup --items 9", "cleanup_mark", { reason: "dup", items: "9" }],
    ["cleanup unmark", "cleanup_unmark", {}],
    ["pr", "pr_record", {}],
    ["pr app", "pr_record", { repo: "app" }],
    ["pr reply T1 --body=ok", "pr_reply", { thread: "T1", body: "ok" }],
    ["pr resolve T1", "pr_resolve", { thread: "T1" }],
    ["item view 12", "item_view", { id: "12" }],
    ["item from-branch", "item_from_branch", {}],
    ["item create --title t --tech-debt", "item_create", { title: "t", "tech-debt": true }],
    ["item close 12 --partial --gap rest", "item_close", { id: "12", partial: true, gap: "rest" }],
    ["config get x.y", "config_get", { key: "x.y" }],
    ["review plan --base main", "review_plan", { base: "main" }],
    ["review aggregate /d --own", "review_aggregate", { dir: "/d", own: true }],
    ["ship prepare", "ship_prepare", {}],
    ["sync-main --rebase", "sync_main", { rebase: true }],
    ["stack verify --fix --below a,b", "stack_verify", { fix: true, below: "a,b" }],
    ["ci rerun --check lint", "ci_rerun", { check: "lint" }],
    ["history --by repo --hours 24 --json", "history", { by: "repo", hours: "24" }],
    ["repo ls", "repo_ls", {}],
    ["gh issues 1 2 --repo o/r --fresh", "gh_issues", { numbers: ["1", "2"], repo: "o/r", fresh: true }],
  ] satisfies [string, string, JsonObject][])("%s", (cmd, tool, args) => {
    expect(native(cmd)).toEqual({ tool, args });
  });

  test.each(["st --all", "co app feat/x", "spinup", "ps", "worktree ls"])("the culled command %s has no native tool", (cmd) => {
    expect(adviceFor(cmd.split(" "))?.kind).not.toBe("native");
  });

  test("the longest prefix wins: pr reply is not pr", () => {
    expect(native("pr reply T1").tool).toBe("pr_reply");
  });
});

describe("not native", () => {
  test("check and shell stay shell, with a reason", () => {
    for (const cmd of ["check app -- vitest run a.ts", "shell app -- ls", "check --graph-build build"]) {
      const a = adviceFor(cmd.split(" "));

      expect(a?.kind).toBe("shell");
      expect(a?.kind === "shell" && a.why.length).toBeGreaterThan(20);
    }
  });

  test("a command with no row is planned, so it stays allowed", () => {
    for (const cmd of ["ci logs --pr 5", "relaunch ws1", "repo unlock x", "app start", "totally-new"]) expect(adviceFor(cmd.split(" "))?.kind).toBe("planned");
  });

  test("a flag or word the tool cannot carry is unmapped, so it stays allowed", () => {
    expect(adviceFor(["status", "--wat"])?.kind).toBe("unmapped");
    expect(adviceFor(["status", "extra"])?.kind).toBe("unmapped");
    expect(adviceFor(["item", "view"])?.kind).toBe("unmapped");
    expect(adviceFor(["pr", "checks", "--pr"])?.kind).toBe("unmapped");
    expect(adviceFor(["pr", "reply", "T1", "--body-file", "f"])?.kind).toBe("unmapped");
  });

  test("an empty command has no advice", () => {
    expect(adviceFor([])).toBeUndefined();
  });
});

describe("toArgv", () => {
  const spec = (tool: string) => TOOLS.find((s) => s.tool === tool)!;

  test("builds the CLI argv, asking for JSON where the CLI has it", () => {
    expect(toArgv(spec("status"), { all: true })).toEqual({ argv: ["status", "--all", "--json"] });
    expect(toArgv(spec("pr_status"), { repo: "app", pr: "12" })).toEqual({ argv: ["pr", "status", "--pr", "12", "app"] });
    expect(toArgv(spec("start"), { repo: "app", ids: ["1", "2"], stack: true })).toEqual({ argv: ["start", "--stack", "app", "1", "2"] });
  });

  test("send's text is one argument after --, whatever quotes it holds", () => {
    const text = "it's a \"quoted\" $x and a back" + String.fromCharCode(96) + "tick" + String.fromCharCode(96);

    expect(toArgv(spec("send"), { workspace: "ws1", text })).toEqual({ argv: ["send", "ws1", "--", text] });
  });

  test("refuses unknown, missing and mistyped arguments", () => {
    expect(toArgv(spec("status"), { all: true, json: true })).toEqual({ argv: ["status", "--all", "--json"] });
    expect(toArgv(spec("status"), { json: false })).toEqual({ argv: ["status", "--json"] });
    expect(toArgv(spec("pr_status"), { repo: "app", json: true })).toMatchObject({ why: expect.stringContaining("unknown argument 'json'") });
    expect(toArgv(spec("status"), { nope: 1 })).toEqual({ why: "unknown argument 'nope': status takes all. Example: mcp__overbridge__status {}" });
    expect(toArgv(spec("item_view"), {})).toEqual({ why: 'missing id (Item id: a number or key). Example: mcp__overbridge__item_view {"id":"123"}' });
    expect(toArgv(spec("status"), { all: "yes" })).toEqual({ why: 'all must be true or false, got "yes" (string). Example: mcp__overbridge__status {}' });
    expect(toArgv(spec("start"), { repo: "app", ids: [{ a: 1 }] })).toEqual({ why: 'ids must be an array of numbers or strings, or one string, got [{"a":1}]. Example: mcp__overbridge__start {"repo":"app","ids":["123"]}' });
    expect(toArgv(spec("checkout"), { ref: "--force" })).toEqual({ why: 'ref must not start with -, got "--force". Example: mcp__overbridge__checkout {"ref":"#12"}' });
    expect(toArgv(spec("start"), { repo: true })).toEqual({ why: 'repo must be a non-empty string, got true (boolean). Example: mcp__overbridge__start {"repo":"app","ids":["123"]}' });
    expect(toArgv(spec("review_mark"), { dir: "/tmp/x" })).toEqual({ why: "unknown argument 'dir': review_mark takes no arguments. Example: mcp__overbridge__review_mark {}" });
  });

  test("numbers, numeric strings and bare scalars are accepted where an id or list is natural", () => {
    expect(toArgv(spec("gh_issues"), { numbers: [12, "34", "#56"] })).toEqual({ argv: ["gh", "issues", "12", "34", "#56"] });
    expect(toArgv(spec("gh_issues"), { numbers: 12 })).toEqual({ argv: ["gh", "issues", "12"] });
    expect(toArgv(spec("gh_issues"), { numbers: "12, 34" })).toEqual({ argv: ["gh", "issues", "12", "34"] });
    expect(toArgv(spec("gh_issues"), { numbers: [1], fields: ["number", "title"], repo: "a/b" })).toEqual({ argv: ["gh", "issues", "--repo", "a/b", "--fields", "number,title", "1"] });
    expect(toArgv(spec("item_view"), { id: 123 })).toEqual({ argv: ["item", "view", "123"] });
    expect(toArgv(spec("pr_checks"), { pr: 12 })).toEqual({ argv: ["pr", "checks", "--pr", "12"] });
    expect(toArgv(spec("pr_checks"), { pr: "#12" })).toEqual({ argv: ["pr", "checks", "--pr", "12"] });
    expect(toArgv(spec("start"), { repo: "app", ids: 7 })).toEqual({ argv: ["start", "app", "7"] });
  });

  test("hours is a number or a numeric string", () => {
    expect(toArgv(spec("history"), { hours: 24 })).toEqual({ argv: ["history", "--hours", "24", "--json"] });
    expect(toArgv(spec("history"), { hours: "0.5", by: "commands" })).toEqual({ argv: ["history", "--by", "commands", "--hours", "0.5", "--json"] });
    expect(toArgv(spec("review_stats"), { days: 7 })).toEqual({ argv: ["review", "stats", "--days", "7", "--json"] });
    expect(toArgv(spec("history"), { hours: "a day" })).toEqual({ why: 'hours must be a positive number or numeric string, such as 24, got "a day" (string). Example: mcp__overbridge__history {"by":"commands","hours":24}' });
    expect(toArgv(spec("history"), { hours: -1 })).toMatchObject({ why: expect.stringContaining("got -1 (number)") });
  });

  test("text keeps its whitespace; ids and numbers are trimmed", () => {
    expect(toArgv(spec("item_edit"), { id: " 12 ", body: "    code\n" })).toEqual({ argv: ["item", "edit", "--body", "    code\n", "12"] });
    expect(toArgv(spec("send"), { workspace: "ws1", text: "  indented\n" })).toEqual({ argv: ["send", "ws1", "--", "  indented\n"] });
    expect(toArgv(spec("item_edit"), { id: "1", body: "   " })).toMatchObject({ why: expect.stringContaining("body must be a non-empty string") });
  });

  test("numeric strings the CLI reads with Number() stay accepted", () => {
    expect(toArgv(spec("history"), { hours: ".5" })).toEqual({ argv: ["history", "--hours", ".5", "--json"] });
    expect(toArgv(spec("history"), { hours: "1e2" })).toEqual({ argv: ["history", "--hours", "1e2", "--json"] });
    expect(toArgv(spec("history"), { hours: "0" })).toMatchObject({ why: expect.stringContaining("got \"0\"") });
    expect(toArgv(spec("history"), { hours: "Infinity" })).toMatchObject({ why: expect.stringContaining("got \"Infinity\"") });
  });

  test("examples are complete: phase, item_create and item_edit show the arguments the CLI needs", () => {
    expect(exampleArgs(spec("phase"))).toMatchObject({ phase: "implement" });
    expect(exampleArgs(spec("item_create"))).toMatchObject({ title: expect.any(String), body: expect.any(String) });
    expect(exampleArgs(spec("item_edit"))).toMatchObject({ id: "123", body: expect.any(String) });
  });

  test("examples pick a mode and never contradict themselves", () => {
    expect(exampleArgs(spec("item_close"))).toMatchObject({ id: "123", done: true });
    expect(exampleArgs(spec("item_close"))).not.toHaveProperty("partial");
    const o = exampleArgs(spec("review_outcome"));
    const ids = (k: string) => (Array.isArray(o[k]) ? o[k] : []);

    expect(ids("fixed").filter((id) => ids("skipped").includes(id))).toEqual([]);
    expect(ids("confirmed").filter((id) => ids("contradicted").includes(id))).toEqual([]);
  });

  test("an empty optional argument is left out, an empty required one is missing", () => {
    expect(toArgv(spec("history"), { hours: "", by: "" })).toEqual({ argv: ["history", "--json"] });
    expect(toArgv(spec("gh_issues"), { numbers: [] })).toMatchObject({ why: expect.stringContaining("missing numbers") });
  });

  test("boolean flags take true and 'true'; false and 'false' leave them out", () => {
    expect(toArgv(spec("status"), { all: "true" })).toEqual({ argv: ["status", "--all", "--json"] });
    expect(toArgv(spec("status"), { all: "false" })).toEqual({ argv: ["status", "--json"] });
  });

  test("list flags take an array or one comma-separated string", () => {
    expect(toArgv(spec("skill_begin"), { skill: "ship-pr", phase: ["plan", "implement"] })).toEqual({ argv: ["skill", "begin", "--phase", "plan,implement", "ship-pr"] });
    expect(toArgv(spec("skill_begin"), { skill: "ship-pr", phase: "plan,implement" })).toEqual({ argv: ["skill", "begin", "--phase", "plan,implement", "ship-pr"] });
  });

  test("every tool's own example call builds an argv", () => {
    for (const s of TOOLS) {
      const built = toArgv(s, exampleArgs(s));

      if (!("argv" in built)) throw new Error(s.tool + ": " + built.why);
    }
  });

  test("a description carries its type and example", () => {
    expect(describeParam(spec("history").flags.find((f) => f.name === "hours")!)).toContain("[number or numeric string, e.g. 24]");
    expect(describeParam(spec("gh_issues").positionals[0]!)).toContain("e.g. [12,34]");
  });

  test("the field and grouping lists match the CLI's", () => {
    const fields: readonly string[] = GH_FIELDS;
    const groups: readonly string[] = HISTORY_BY;

    expect([...fields].sort()).toEqual([...ALL_FIELDS].sort());
    expect([...groups].sort()).toEqual(["repo", "commands", "total", "prs", "skills", "queue", "usage", "machine", "denials", "errors", "reviews", "calls", "cache", "blocked", "hooks", "jobs", "context", ...CALL_VIEWS].sort());
  });

  test("a failing usage gets a working call; JSON output and plain failures are left alone", () => {
    expect(failureText(spec("phase"), "overbridge: usage: overbridge phase <plan|implement|mob-review>")).toContain('{"phase":"implement"}');
    expect(failureText(spec("gh_issues"), "overbridge: unknown field 'comments'; fields: number")).toContain("item_brief");
    expect(failureText(spec("sync_main"), '{"status":"conflict","files":["a"]}')).toBe('{"status":"conflict","files":["a"]}');
    expect(failureText(spec("start"), "overbridge: 12-x already exists on origin; pull it")).toContain("mcp__overbridge__checkout");
    expect(failureText(spec("start"), "overbridge: a <- b is claimed by workspace ws2")).toContain("do not retry");
    expect(failureText(spec("status"), "overbridge: boom")).toBe("overbridge: boom");
  });

  test("an unset config key and a merge conflict are answers, not failures", () => {
    expect(softFailure(spec("config_get"), "overbridge: commands.lint is not set")).toContain("commands.lint is not set (an unset key is an answer");
    expect(softFailure(spec("sync_main"), '{"status":"conflict","files":["a"]}')).toBe('{"status":"conflict","files":["a"]}');
    expect(softFailure(spec("sync_main"), "overbridge: boom")).toBeUndefined();
    expect(softFailure(spec("config_get"), "overbridge: boom")).toBeUndefined();
  });

  test("whoami outside a workspace is an answer, not a failure", () => {
    expect(softFailure(spec("whoami"), "overbridge: not inside a workspace")).toContain("orchestrator");
    expect(softFailure(spec("status"), "overbridge: not inside a workspace")).toBeUndefined();  });

  test("toArgs refuses what has no home", () => {
    expect("why" in toArgs(spec("whoami"), ["x"])).toBe(true);
  });
});

describe("callText and coverage", () => {
  test("names the tool and its JSON arguments", () => {
    expect(callText("status", { all: true })).toBe('mcp__overbridge__status {"all":true}');
  });

  test("coverage counts what a ban would catch, apart from the shell forms", () => {
    const c = coverage({ check: 100, shell: 50, status: 30, start: 20, "ci wait": 10, "weird thing": 5 });

    expect(c).toEqual({ native: 50, shell: 150, open: 15, share: 50 / 65 });
  });
});

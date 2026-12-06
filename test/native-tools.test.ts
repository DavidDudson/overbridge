import { describe, expect, test } from "bun:test";
import { adviceFor, callText, coverage, PLANNED, STAYS_SHELL, TOOLS, toArgs, toArgv } from "../src/native-tools";

const native = (cmd: string) => {
  const a = adviceFor(cmd.split(" "));

  if (a?.kind !== "native") throw new Error(cmd + " -> " + JSON.stringify(a));

  return { tool: a.tool, args: a.args };
};

describe("table", () => {
  test("tool names are unique and every spec round-trips its own argv", () => {
    expect(new Set(TOOLS.map((s) => s.tool)).size).toBe(TOOLS.length);

    for (const s of TOOLS) {
      const args: Record<string, unknown> = {};

      for (const p of s.positionals) if (p.required) args[p.name] = p.rest ? ["x"] : "x";
      const argv = toArgv(s, args);

      expect(Array.isArray(argv)).toBe(true);
      const back = adviceFor(argv as string[]);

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
    ["st --all --json", "status", { all: true }],
    ["status -a", "status", { all: true }],
    ["whoami", "whoami", {}],
    ["prereqs", "prereqs", {}],
    ["ext start-item plan", "ext", { skill: "start-item", phase: "plan" }],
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
    ["pr-checks", "pr_checks", {}],
    ["pr-checks app --pr 5", "pr_checks", { repo: "app", pr: "5" }],
    ["checkout #12", "checkout", { ref: "#12" }],
    ["co app feat/x", "checkout", { repo: "app", ref: "feat/x" }],
    ["release", "release", {}],
    ["pr", "pr_record", {}],
    ["pr app", "pr_record", { repo: "app" }],
    ["pr reply T1 --body=ok", "pr_reply", { thread: "T1", body: "ok" }],
    ["pr resolve T1", "pr_resolve", { thread: "T1" }],
    ["item view 12", "item_view", { id: "12" }],
    ["item from-branch", "item_from_branch", {}],
    ["item create --title t --tech-debt", "item_create", { title: "t", "tech-debt": true }],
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
  ])("%s", (cmd, tool, args) => {
    expect(native(cmd as string)).toEqual({ tool, args });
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
    for (const cmd of ["ci wait --pr 5", "relaunch ws1", "repo add x y", "app start", "totally-new"]) expect(adviceFor(cmd.split(" "))?.kind).toBe("planned");
  });

  test("a flag or word the tool cannot carry is unmapped, so it stays allowed", () => {
    expect(adviceFor(["status", "--wat"])?.kind).toBe("unmapped");
    expect(adviceFor(["status", "extra"])?.kind).toBe("unmapped");
    expect(adviceFor(["item", "view"])?.kind).toBe("unmapped");
    expect(adviceFor(["pr-checks", "--pr"])?.kind).toBe("unmapped");
    expect(adviceFor(["pr", "reply", "T1", "--body-file", "f"])?.kind).toBe("unmapped");
  });

  test("an empty command has no advice", () => {
    expect(adviceFor([])).toBeUndefined();
  });
});

describe("toArgv", () => {
  const spec = (tool: string) => TOOLS.find((s) => s.tool === tool)!;

  test("builds the CLI argv, asking for JSON where the CLI has it", () => {
    expect(toArgv(spec("status"), { all: true })).toEqual(["status", "--all", "--json"]);
    expect(toArgv(spec("start"), { repo: "app", ids: ["1", "2"], stack: true })).toEqual(["start", "--stack", "app", "1", "2"]);
  });

  test("send's text is one argument after --, whatever quotes it holds", () => {
    const text = "it's a \"quoted\" $x and a back" + String.fromCharCode(96) + "tick" + String.fromCharCode(96);

    expect(toArgv(spec("send"), { workspace: "ws1", text })).toEqual(["send", "ws1", "--", text]);
  });

  test("refuses unknown, missing and mistyped arguments", () => {
    expect(toArgv(spec("status"), { nope: 1 })).toBe("unknown argument nope");
    expect(toArgv(spec("item_view"), {})).toBe("missing id");
    expect(toArgv(spec("status"), { all: "yes" })).toBe("all must be a boolean");
    expect(toArgv(spec("start"), { repo: "app", ids: "1" })).toBe("ids must be an array of strings");
    expect(toArgv(spec("checkout"), { ref: "--force" })).toBe("ref must not start with -");
    expect(toArgv(spec("start"), { repo: "" })).toBe("repo must be a non-empty string");
  });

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

import { describe, expect, test } from "bun:test";
import { existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { listMods } from "../src/mods";
import { CLI, env, remote, root, sh, tmp, ws, useE2e } from "./helpers/e2e";
import { initRoot, registerRepo } from "./helpers/register-repo";

useE2e({ init: false });

describe("workflow", () => {
  test("init + repo add", () => {
    initRoot(root);
    registerRepo("app", remote, undefined, root);
    expect(readFileSync(join(root, "repos.toml"), "utf8")).toContain("[repos.app]");
    expect(existsSync(join(root, ".bare", "app.git"))).toBe(true);
  });

  test("new workspaces get worktrees and claude scaffolding", () => {
    expect(ws(["new", "ws1", "-r", "app"]).out.trim()).toBe("ws1");
    expect(readFileSync(join(root, "ws1", "CLAUDE.md"), "utf8")).toContain("No cache yet");
    expect(readFileSync(join(root, "ws1", "CLAUDE.md"), "utf8")).not.toContain("## File references");

    const repos = [
      { name: "zeta", url: "https://github.com/u/zeta", isFork: true },
      { name: "Alpha", url: "https://github.com/u/Alpha", isArchived: true },
    ];

    mkdirSync(join(tmp, "cache", "overbridge"), { recursive: true });
    writeFileSync(join(tmp, "cache", "overbridge", "github-repos.json"), JSON.stringify(repos));
    expect(ws(["new", "ws2", "-r", "app"]).out.trim()).toBe("ws2");
    expect(readFileSync(join(root, "ws2", "CLAUDE.md"), "utf8")).toContain(
      "| Alpha | https://github.com/u/Alpha | archived |\n| zeta | https://github.com/u/zeta | fork |",
    );
    expect(existsSync(join(root, "ws1", "app", ".git"))).toBe(true);
  });

  test("a new workspace gets settings with hooks, plugins and permissions", () => {
    const settings = JSON.parse(readFileSync(join(root, "ws1", ".claude", "settings.json"), "utf8"));
    expect(settings.env.OVERBRIDGE_NAME).toBe("ws1");
    // one process decides and records the call; every hook has a timeout, so a stuck one never stalls a call for Claude's long default
    expect(settings.hooks.PreToolUse[0].hooks).toHaveLength(1);
    expect(settings.hooks.PreToolUse[0].hooks[0].command).toMatch(/ guard --record$/);
    expect(settings.hooks.PreToolUse[0].hooks[0].timeout).toBe(30);
    expect(settings.hooks.PostToolUse[0].hooks[0].timeout).toBe(15);
    expect(settings.plansDirectory).toBe(".overbridge-plans");
    // the copy a Claude started in a repo folder loads with --settings
    const copy = JSON.parse(readFileSync(join(root, ".overbridge", "workspaces", "ws1.settings.json"), "utf8"));
    expect(copy).toEqual(settings);
    mkdirSync(join(root, "ws1", "app", ".overbridge-plans"), { recursive: true });
    writeFileSync(join(root, "ws1", "app", ".overbridge-plans", "p.md"), "plan\n");
    expect(Bun.spawnSync(["git", "-C", join(root, "ws1", "app"), "status", "--porcelain"]).stdout.toString()).toBe("");
    rmSync(join(root, "ws1", "app", ".overbridge-plans"), { recursive: true });
    expect(settings.permissions.allow).toContain("Bash(gh pr ready:*)");
    expect(settings.permissions.allow).toContain("Bash(gh stack push:*)");
    expect(settings.permissions.allow).not.toContain("Bash(gh pr merge:*)");
    expect(settings.autoMode.allow[0]).toBe("$defaults");
    const marketplace = settings.extraKnownMarketplaces.overbridge.source;
    expect(marketplace.source).toBe("directory");
    expect(existsSync(join(marketplace.path, ".claude-plugin", "marketplace.json"))).toBe(true);
    const bundled = listMods(join(marketplace.path, "mods")).map((m) => [`${m.plugin}@overbridge-bundled-mods`, true]);
    expect(bundled.length).toBeGreaterThan(0);
    expect(settings.enabledPlugins).toEqual({ "overbridge@overbridge": true, "overbridge-review@overbridge": true, ...Object.fromEntries(bundled) });
    expect(settings.extraKnownMarketplaces["overbridge-bundled-mods"].source.path).toBe(join(marketplace.path, "mods"));

    for (const event of ["SessionStart", "UserPromptSubmit", "PostToolUse", "Notification", "PermissionRequest", "SubagentStart", "SubagentStop", "PreCompact", "Stop", "SessionEnd"]) {
      expect(settings.hooks[event][0].hooks[0].command).toBe("/bin/ob-hook");
    }
  });

});

describe("workflow: links and claims", () => {
  test("CLAUDE.md's file links follow the repo's ide over the root defaults, and a bad repo layer never blocks a launch", () => {
    const config = join(root, "config.yml");

    try {
      writeFileSync(config, "defaults:\n  ide: zed\nrepos:\n  app:\n    ide: { name: vscode, github: false }\n");
      expect(ws(["new", "links", "-r", "app"]).code).toBe(0);
      const md = readFileSync(join(root, "links", "CLAUDE.md"), "utf8");
      expect(md).toContain("(vscode://file/");
      expect(md).not.toContain("zed://");
      expect(md).not.toContain("↗");
      expect(ws(["rm", "links"]).code).toBe(0);
      writeFileSync(config, "defaults:\n  ide: zed\n");
      expect(ws(["new", "links", "-r", "app"]).code).toBe(0);
      expect(readFileSync(join(root, "links", "CLAUDE.md"), "utf8")).toContain("(zed://file/abs/path/to/repo/AGENTS.md:268) [↗](");
      expect(ws(["rm", "links"]).code).toBe(0);
    } finally {
      rmSync(config, { force: true });
    }
  });

  test("checkout claims, other workspace cannot steal", () => {
    const r = ws(["checkout", "app", "feat"], join(root, "ws1", "app"));
    expect(r.code).toBe(0);
    expect(sh(["git", "branch", "--show-current"], join(root, "ws1", "app"))).toBe("feat");

    const steal = ws(["checkout", "feat"], join(root, "ws2"));
    expect(steal.code).toBe(1);
    expect(steal.err).toContain("claimed by workspace ws1");

    expect(ws(["checkout", "existing"], join(root, "ws2")).code).toBe(0);
    expect(sh(["git", "rev-parse", "--abbrev-ref", "@{u}"], join(root, "ws2", "app"))).toBe("origin/existing");
  });

  test("status reflects claims", () => {
    const rows = JSON.parse(ws(["status", "--all", "--json"]).out);
    expect(rows.map((r: any) => [r.ws, r.branch, r.head])).toEqual([
      ["ws1", "feat", "feat"],
      ["ws2", "existing", "existing"],
    ]);
  });

  test("status counts the proposals still waiting on the user", () => {
    const batch = join(root, ".overbridge", "propose", "ws1.json");
    const proposal = (id: number, status: string) => ({ id, dir: root, file: "CLAUDE.md", kind: "rules", why: "x", diff: "", status, rev: 0 });

    mkdirSync(join(batch, ".."), { recursive: true });
    writeFileSync(batch, JSON.stringify({ v: 1, nextId: 3, proposals: [proposal(1, "pending"), proposal(2, "approved")] }));

    try {
      const rows = JSON.parse(ws(["status", "--all", "--json"]).out);
    expect(rows.map((r: any) => [r.ws, r.proposals])).toEqual([
      ["ws1", 1],
      ["ws2", 0],
    ]);
      expect(ws(["status", "--all"]).out).toContain("1 proposal waiting");
    } finally {
      rmSync(batch, { force: true });
    }
  });

});

describe("workflow: release and worklist", () => {
  test("release frees the branch", () => {
    expect(ws(["release", "--ws", "ws1"]).code).toBe(0);
    expect(ws(["checkout", "app", "feat", "--ws", "ws2"]).code).toBe(0);
    expect(sh(["git", "branch", "--show-current"], join(root, "ws2", "app"))).toBe("feat");
  });

  test("checkout adds a repo the workspace does not have yet", () => {
    expect(ws(["new", "empty"]).code).toBe(0);
    expect(ws(["checkout", "app", "other"], join(root, "empty")).code).toBe(0);
    expect(sh(["git", "branch", "--show-current"], join(root, "empty", "app"))).toBe("other");
    expect(ws(["rm", "empty"]).code).toBe(0);
  });

  test("rm refuses unpushed commits unless --force", () => {
    expect(ws(["new", "unpushed"]).code).toBe(0);
    expect(ws(["checkout", "app", "unpushed-br"], join(root, "unpushed")).code).toBe(0);
    const wt = join(root, "unpushed", "app");
    sh(["git", "-c", "user.name=t", "-c", "user.email=t@t", "commit", "--allow-empty", "-m", "local only"], wt);
    const r = ws(["rm", "unpushed"]);
    expect(r.code).not.toBe(0);
    expect(r.err).toContain("unpushed or unmerged commits");
    expect(existsSync(wt)).toBe(true);
    expect(ws(["rm", "--force", "unpushed"]).code).toBe(0);
  });

  test("rm refuses an orchestration tab, with or without --force", () => {
    for (const tab of ["@root", "@work"]) {
      for (const args of [["rm", tab], ["rm", "--force", tab], ["rm", "--background-finish", tab]]) {
        const r = ws(args);
        expect(r.code).not.toBe(0);
        expect(r.err).toContain(`${tab} is an orchestration tab`);
      }
    }
  });

  test("claude refuses the work list tab, which has no agent", () => {
    const r = ws(["claude", "@work"]);
    expect(r.code).not.toBe(0);
    expect(r.err).toContain("not Claude");
  });

  test("worklist show prints the cache and does not need a tty", () => {
    const r = ws(["worklist", "show"]);
    expect(r.code).toBe(0);
    expect(r.out).toContain("nothing assigned to you");
  });

  test("layout opens the orchestration tabs (Orchestrator, Tickets, Pull Requests, Requests, Local review, Stats, Explore), then one tab per workspace, each with sidebar and top panel", () => {
    for (const n of ["ws3", "ws4", "ws5"]) ws(["new", n]);
    const script = ws(["layout"]).out;
    expect(script.match(/^"(?:new-session|new-window)"/gm)?.length).toBe(12);
    expect(script.indexOf('"@root"')).toBeLessThan(script.indexOf('"ws3"'));
    expect(script).toMatch(/claude.* @root/);
    expect(script).toContain("worklist");
    expect(script).toMatch(/claude.* ws5/);
    expect(script).toMatch(/sidebar --ws ws5/);
    expect(script).toMatch(/top --ws ws5/);
  });

});

describe("workflow: removal", () => {
  test("rm removes worktree and state", () => {
    expect(ws(["rm", "ws1"]).code).toBe(0);
    expect(existsSync(join(root, "ws1"))).toBe(false);
    expect(sh(["git", "worktree", "list"], join(root, ".bare", "app.git"))).not.toContain("/ws1/");
  });

  test("go takes exactly one target, and help lists it", () => {
    const r = ws(["go"]);
    expect(r.code).toBe(1);
    expect(r.err).toContain("usage: overbridge go <n>|<name>|next|prev");
    expect(ws(["go", "1", "2"]).err).toContain("usage: overbridge go");
    expect(ws(["help"]).out).toContain("overbridge go <n>|<name>|next|prev");
  });

  test("new needs a name: workspaces are named for their work, not numbered", () => {
    const r = ws(["new", "-r", "app"]);
    expect(r.code).toBe(1);
    expect(r.err).toContain("usage: overbridge new <name>");
  });

  test("rm clears per-workspace files kept outside the workspace dir", () => {
    expect(ws(["new", "gone", "-r", "app"]).code).toBe(0);
    const files = ["top/gone.json", "agent/gone.json", "agent/gone.turn.json", "context/gone.json", "sidebars/gone", "pr-view/gone/app.pr3.json"].map((f) => join(root, ".overbridge", f));

    for (const f of files) {
      mkdirSync(join(f, ".."), { recursive: true });
      writeFileSync(f, "x");
    }

    expect(ws(["rm", "gone"]).code).toBe(0);

    for (const f of files) expect(existsSync(f)).toBe(false);

    expect(existsSync(join(root, ".overbridge", "pr-view", "gone"))).toBe(false);
  });

  test("rm stops the workspace's processes before it removes the folder", async () => {
    expect(ws(["new", "busy", "-r", "app"]).code).toBe(0);
    // macOS hides the environment of a system binary such as sleep from ps, so the child is bun
    const child = Bun.spawn({ cmd: [process.execPath, "-e", "setTimeout(() => {}, 60_000)"], env: { ...env(), OVERBRIDGE_NAME: "busy" }, stdout: "ignore", stderr: "ignore" });
    const r = ws(["rm", "busy"]);
    expect(r.code).toBe(0);
    expect(r.out + r.err).toContain(`stopped 1 process of busy (${child.pid})`);
    await child.exited;
    expect(existsSync(join(root, "busy"))).toBe(false);
  });

});

describe("workflow: stacks and clashes", () => {
  test("a gh-stack stack is claimed as a unit", () => {
    const bare = join(root, ".bare", "app.git");

    for (const n of ["sa", "sb"]) expect(ws(["new", n, "-r", "app"]).code).toBe(0);
    const sa = join(root, "sa", "app");
    // older gh-stack kept its catalog in git's common dir, the shared bare repo
    expect(sh(["git", "rev-parse", "--path-format=absolute", "--git-common-dir"], sa)).toBe(bare);
    expect(ws(["checkout", "app", "s1"], sa).code).toBe(0);
    const layer = (branch: string, pr?: number) => ({ branch, ...(pr && { pullRequest: { number: pr } }) });
    writeFileSync(
      join(bare, "gh-stack"),
      JSON.stringify({ schemaVersion: 1, stacks: [{ trunk: { branch: "main" }, branches: [layer("s1"), layer("s2", 77)] }] }),
    );

    const steal = ws(["checkout", "app", "s2"], join(root, "sb"));
    expect(steal.code).toBe(1);
    expect(steal.err).toContain("claimed by workspace sa");

    // `gh stack add s2` moves HEAD up the stack; `overbridge pr` moves the claim with it.
    sh(["git", "switch", "-q", "-c", "s2"], sa);
    expect(ws(["pr", "app"], sa).code).toBe(0);
    const row = JSON.parse(ws(["status", "--json"], sa).out)[0];
    expect([row.branch, row.head, row.stack.layers.length]).toEqual(["s2", "s2", 2]);
    expect(ws(["status"], sa).out).toContain("local 2/2");

    expect(ws(["checkout", "app", "s1"], join(root, "sb")).code).toBe(1);
    expect(ws(["release", "app"], sa).code).toBe(0);
    expect(ws(["checkout", "app", "s1"], join(root, "sb")).code).toBe(0);
  });

  test("a gh-stack catalog kept in a worktree's own git dir still claims the stack", () => {
    const bare = join(root, ".bare", "app.git");

    for (const n of ["wa", "wb"]) expect(ws(["new", n, "-r", "app"]).code).toBe(0);
    const wa = join(root, "wa", "app");
    expect(ws(["checkout", "app", "w1"], wa).code).toBe(0);
    rmSync(join(bare, "gh-stack"), { force: true });
    const gitDir = sh(["git", "rev-parse", "--path-format=absolute", "--git-dir"], wa);
    writeFileSync(join(gitDir, "gh-stack"), JSON.stringify({ schemaVersion: 1, stacks: [{ trunk: { branch: "main" }, branches: [{ branch: "w1" }, { branch: "w2" }] }] }));

    const steal = ws(["checkout", "app", "w2"], join(root, "wb"));
    expect(steal.code).toBe(1);
    expect(steal.err).toContain("claimed by workspace wa");
  });

  test("two branch names for one issue clash", () => {
    for (const n of ["ia", "ib"]) expect(ws(["new", n, "-r", "app"]).code).toBe(0);
    expect(ws(["checkout", "app", "fix/383-iwr-rule-elements"], join(root, "ia")).code).toBe(0);

    const twin = ws(["checkout", "app", "fix/383-defences"], join(root, "ib"));
    expect(twin.code).toBe(1);
    expect(twin.err).toContain("claimed by workspace ia");

    // Another issue, or a branch with no issue number, is free.
    expect(ws(["checkout", "app", "fix/384-defences-panel"], join(root, "ib")).code).toBe(0);
    expect(ws(["release", "app"], join(root, "ia")).code).toBe(0);
    expect(ws(["checkout", "app", "fix/383-defences"], join(root, "ib")).code).toBe(0);
  });
});

describe("explore sync", () => {
  const dirOf = () => join(root, "@explore", "app");
  const srcOf = () => join(tmp, "src");
  const head = () => sh(["git", "rev-parse", "HEAD"], dirOf());
  const tip = () => sh(["git", "rev-parse", "main"], remote);

  test("explore sync checks out the default branch and follows it", () => {
    const dir = dirOf();
    const src = srcOf();
    expect(ws(["explore", "sync", "app"]).code).toBe(0);
    expect(head()).toBe(tip());

    writeFileSync(join(src, "a.txt"), "one\n");
    sh(["git", "add", "a.txt"], src);
    sh(["git", "commit", "-q", "-m", "add a"], src);
    sh(["git", "push", "-q", remote, "main"], src);
    expect(ws(["explore", "sync", "app"]).code).toBe(0);
    expect(head()).toBe(tip());
  });

  test("explore sync leaves an untracked stray, local edits and colliding files alone", () => {
    const dir = dirOf();
    const src = srcOf();
    writeFileSync(join(dir, "stray.log"), "untracked\n");
    writeFileSync(join(src, "a.txt"), "two\n");
    sh(["git", "commit", "-q", "-am", "change a"], src);
    sh(["git", "push", "-q", remote, "main"], src);
    expect(ws(["explore", "sync", "app"]).err).toBe("");
    expect(head()).toBe(tip());

    writeFileSync(join(dir, "a.txt"), "edited\n");
    const dirty = ws(["explore", "sync", "app"]);
    expect(dirty.err).toContain("has local changes");
    expect(head()).toBe(tip());
    sh(["git", "checkout", "--", "a.txt"], dir);

    writeFileSync(join(dir, "b.txt"), "mine\n");
    writeFileSync(join(src, "b.txt"), "theirs\n");
    sh(["git", "add", "b.txt"], src);
    sh(["git", "commit", "-q", "-m", "add b"], src);
    const before = head();
    sh(["git", "push", "-q", remote, "main"], src);
    expect(ws(["explore", "sync", "app"]).err).toContain("could not move to origin/main");
    expect(head()).toBe(before);
    expect(readFileSync(join(dir, "b.txt"), "utf8")).toBe("mine\n");
    rmSync(join(dir, "b.txt"));
    expect(ws(["explore", "sync", "app"]).err).toBe("");
    expect(head()).toBe(tip());

  });

  test("explore sync keeps ignored local files and local commits", () => {
    const dir = dirOf();
    const src = srcOf();
    writeFileSync(join(src, ".gitignore"), "*.local\n");
    sh(["git", "add", ".gitignore"], src);
    sh(["git", "commit", "-q", "-m", "ignore local files"], src);
    sh(["git", "push", "-q", remote, "main"], src);
    expect(ws(["explore", "sync", "app"]).err).toBe("");
    writeFileSync(join(dir, "c.local"), "mine\n");
    writeFileSync(join(src, "c.local"), "theirs\n");
    sh(["git", "add", "-f", "c.local"], src);
    sh(["git", "commit", "-q", "-m", "add c.local"], src);
    const beforeIgnored = head();
    sh(["git", "push", "-q", remote, "main"], src);
    expect(ws(["explore", "sync", "app"]).err).toContain("could not move to origin/main");
    expect(head()).toBe(beforeIgnored);
    expect(readFileSync(join(dir, "c.local"), "utf8")).toBe("mine\n");
    rmSync(join(dir, "c.local"));
    expect(ws(["explore", "sync", "app"]).err).toBe("");
    expect(head()).toBe(tip());

    sh(["git", "commit", "-q", "--allow-empty", "-m", "local"], dir);
    const local = head();
    const ahead = ws(["explore", "sync", "app"]);
    expect(ahead.err).toContain("has commits not on origin/main");
    expect(head()).toBe(local);
  });
});

describe("config set", () => {
  test("--repo writes under repos.<name>, and a missing value prints the usage", () => {
    const file = join(root, "config.yml");
    const r = ws(["config", "set", "ide", "zed", "--repo", "app"]);

    try {
      expect(r.code).toBe(0);
      expect(readFileSync(file, "utf8")).toBe("repos:\n  app:\n    ide: zed\n");
      const agent = Bun.spawnSync({ cmd: [process.execPath, CLI, "config", "set", "defaults.ide", "zed"], cwd: tmp, env: { ...env(), CLAUDECODE: "1", OVERBRIDGE_NAME: "ws1" }, stderr: "pipe" });
      expect(agent.exitCode).not.toBe(0);
      expect(agent.stderr.toString()).toContain("ask them to run it");
      const usage = ws(["config", "set", "defaults.ide"]);
      expect(usage.code).not.toBe(0);
      expect(usage.err).toContain("usage: overbridge config set");
    } finally {
      rmSync(file, { force: true });
    }
  });
});

describe("thaw --prompt", () => {
  test("opens the thawed tab with the handoff read first, then the request", () => {
    expect(ws(["new", "frz", "-r", "app"]).code).toBe(0);
    const bin = join(tmp, "thaw-bin");
    const layouts = join(tmp, "thaw-layouts");
    mkdirSync(bin, { recursive: true });
    // a stand-in tmux: every command succeeds, prints a window id, and has its arguments appended to $LAYOUTS
    writeFileSync(join(bin, "tmux"), '#!/bin/sh\necho "$@" >> "$LAYOUTS"\necho @1\nexit 0\n', { mode: 0o755 });

    const inTmux = (args: string[]) =>
      Bun.spawnSync({
        cmd: [process.execPath, CLI, ...args],
        cwd: tmp,
        env: { ...env(), PATH: `${bin}:${process.env.PATH}`, TMUX: "/tmp/tmux-t,1,0", TMUX_PANE: "%1", LAYOUTS: layouts },
        stdout: "pipe",
        stderr: "pipe",
      });

    const iced = inTmux(["icebox", "frz"]);
    expect(iced.exitCode, iced.stderr.toString()).toBe(0);
    const thawed = inTmux(["thaw", "frz", "--prompt", "/pickup #7"]);
    expect(thawed.exitCode).toBe(0);
    expect(readFileSync(layouts, "utf8")).toContain("/read-handoff --then /pickup #7");
  });
});

import { beforeAll, describe, expect, test } from "bun:test";
import { copyFileSync, existsSync, mkdirSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { transcriptDir } from "../src/layout";
import { CLI, env, root, tmp, ws, useE2e } from "./helpers/e2e";

useE2e({ init: true });

describe("relaunch", () => {
  const bin = () => join(tmp, "rl-bin");
  const lines = (file: string) => (existsSync(file) ? readFileSync(file, "utf8").split("\n").filter(Boolean) : []);
  const launcherFile = (name: string) => join(root, ".overbridge", "agent", `${name}.launcher.json`);
  const launcherChild = (name: string): number | undefined => (existsSync(launcherFile(name)) ? JSON.parse(readFileSync(launcherFile(name), "utf8")).child : undefined);

  const until = async (done: () => boolean) => {
    const deadline = Date.now() + 10_000;

    while (!done() && Date.now() < deadline) await Bun.sleep(50);
  };

  /** A fake claude that logs each start to `runs`, runs `overbridge <ACTION>` once when ACTION is set, then idles. */
  beforeAll(() => {
    mkdirSync(bin(), { recursive: true });
    writeFileSync(
      join(bin(), "claude"),
      [
        "#!/bin/sh",
        'echo "CM=${CLAUDE_CODE_EXPERIMENTAL_CODE_MODE-unset} NAME=$OVERBRIDGE_NAME ARGS=$*" >> "$RUNS"',
        'if [ -n "$ACTION" ] && [ ! -e "$RUNS.acted" ]; then touch "$RUNS.acted"; "$BUN" "$CLI" $ACTION > "$RUNS.out" 2>&1; echo "exit=$?" >> "$RUNS.out"; fi',
        'if [ -n "$EXIT_FIRST" ] && [ ! -e "$RUNS.exited" ]; then touch "$RUNS.exited"; exit 1; fi',
        'if [ -n "$WRAP" ]; then sleep 30 & echo $! >> "$RUNS.pids"; wait; else exec sleep 30; fi',
        "",
      ].join("\n"),
      { mode: 0o755 },
    );
    // the same fake stands in for agy, so an agy workspace's argv lands in `runs` too
    copyFileSync(join(bin(), "claude"), join(bin(), "agy"));
  });

  const supervise = (name: string, extra: Record<string, string> = {}, args: string[] = []) => {
    const runs = join(tmp, `${name}-runs`);

    const p = Bun.spawn({
      cmd: [process.execPath, CLI, "claude", name, ...args],
      cwd: tmp,
      env: { ...env(), CLAUDE_CODE_EXPERIMENTAL_CODE_MODE: "1", PATH: `${bin()}:${process.env.PATH}`, RUNS: runs, BUN: process.execPath, CLI, ...extra },
      stdout: "pipe",
      stderr: "pipe",
    });

    return { p, runs };
  };

  /** Give `name`'s agent a conversation on disk, so `--continue` has something to resume. */
  const withConversation = (name: string) => {
    mkdirSync(transcriptDir(join(root, name)), { recursive: true });
    writeFileSync(join(transcriptDir(join(root, name)), "s.jsonl"), "{}\n");
  };

  const stop = async (name: string, p: Bun.Subprocess) => {
    p.kill("SIGTERM");
    await p.exited;
    expect(existsSync(launcherFile(name))).toBe(false);
  };

  test("starts Claude with Code Mode on when nothing sets it", async () => {
    expect(ws(["new", "cm"]).code).toBe(0);
    const { p, runs } = supervise("cm", { CLAUDE_CODE_EXPERIMENTAL_CODE_MODE: "" });
    await until(() => lines(runs).length === 1);
    expect(lines(runs)[0]).toStartWith("CM=1 NAME=cm");
    await stop("cm", p);
  });

  test("restarts the agent in place with the new env and args, resuming on /read-handoff", async () => {
    expect(ws(["new", "rl"]).code).toBe(0);
    withConversation("rl");
    const { p, runs } = supervise("rl");
    await until(() => lines(runs).length === 1 && launcherChild("rl") !== undefined);
    const first = launcherChild("rl");

    writeFileSync(join(root, "config.yml"), "agent-launch:\n  claude:\n    args: [--model, m]\n");
    // a piped caller is not a terminal, so it may set only the shorthands
    expect(ws(["relaunch", "rl", "--", "--permission-mode", "plan"]).err).toContain("in a terminal");
    // a model goes through `overbridge model`; relaunch's agent arguments stay the user's
    expect(ws(["relaunch", "rl", "--", "--model", "m"]).err).toContain("in a terminal");
    const r = ws(["relaunch", "rl", "--no-code-mode", "--chrome"]);
    expect(r.err).toBe("");
    expect(r.out).toContain("handoff at");
    await until(() => lines(runs).length === 2 && launcherChild("rl") !== undefined && launcherChild("rl") !== first);

    const [before, after] = lines(runs);
    // the caller's env reaches the agent, and the relaunch's own setting wins over it
    expect(before).toStartWith("CM=1 NAME=rl ARGS=--settings");
    expect(after).toStartWith("CM=0 NAME=rl ARGS=--settings");
    // root config args first, then the workspace's own
    expect(after).toEndWith("--model m --chrome --continue -- /read-handoff");
    expect(readdirSync(join(root, "rl", ".overbridge", "handoffs")).some((f) => f.endsWith("-relaunch.md"))).toBe(true);

    rmSync(join(root, "config.yml"));
    const fresh = ws(["relaunch", "rl", "--fresh", "--prompt", "x"]);
    expect(fresh.code).toBe(0);
    await until(() => lines(runs).length === 3);
    expect(lines(runs)[2]).toStartWith("CM=1 NAME=rl");
    expect(lines(runs)[2]).toEndWith("--name rl -- /read-handoff --then x");

    expect(ws(["relaunch", "rl", "--env", "OVERBRIDGE_NAME=other"]).err).toContain("OVERBRIDGE_* variables are set by overbridge");
    await stop("rl", p);
  }, 30_000);

  test("an agent with no conversation yet starts fresh on a relaunch and after an early exit, never with --continue", async () => {
    expect(ws(["new", "nc"]).code).toBe(0);
    const early = supervise("nc", { EXIT_FIRST: "1" }, ["--", "--", "/loop-item 7"]);
    await until(() => lines(early.runs).length === 2 && launcherChild("nc") !== undefined);
    expect(lines(early.runs)[0]).toEndWith("--name nc -- /loop-item 7");
    // the failed first launch is repeated with its prompt, not resumed
    expect(lines(early.runs)[1]).toEndWith("--name nc -- /loop-item 7");
    expect(lines(early.runs).join("\n")).not.toContain("--continue");

    expect(ws(["relaunch", "nc"]).code).toBe(0);
    await until(() => lines(early.runs).length === 3);
    expect(lines(early.runs)[2]).toEndWith("--name nc -- /read-handoff");
    expect(lines(early.runs)[2]).not.toContain("--continue");
    await stop("nc", early.p);
  }, 30_000);

  test("an agent that exits on its own is started again, resuming its conversation", async () => {
    expect(ws(["new", "rx"]).code).toBe(0);
    withConversation("rx");
    const { p, runs } = supervise("rx", { EXIT_FIRST: "1" });
    await until(() => lines(runs).length === 2 && launcherChild("rx") !== undefined);
    expect(lines(runs)[0]).not.toContain("--continue");
    expect(lines(runs)[1]).toEndWith("--name rx --continue");
    await stop("rx", p);
  }, 30_000);

  test("overbridge model restarts the agent on the model, keeps its other settings, and an agent may run it", async () => {
    expect(ws(["new", "md"]).code).toBe(0);
    withConversation("md");
    const { p, runs } = supervise("md", { ACTION: "model md opus" });
    await until(() => lines(runs).length === 2);
    expect(lines(runs)[1]).toContain("--model opus --continue -- /read-handoff");
    expect(ws(["model", "md"]).out.trim()).toBe("opus");

    expect(ws(["model", "md", "a b"]).err).toContain("model 'a b'");
    await stop("md", p);
  }, 30_000);

  test("an agy workspace opened with a prompt gets it as -i, never as a bare argument", async () => {
    expect(ws(["new", "ag", "--agent", "agy"]).code).toBe(0);
    // the argv a new tab runs: overbridge claude's own `--`, then the prompt after the agent's `--`
    const { p, runs } = supervise("ag", {}, ["--", "--", "/loop-item 12"]);
    await until(() => lines(runs).length === 1);
    expect(lines(runs)[0]).toEndWith("ARGS=-i /loop-item 12");
    await stop("ag", p);
  }, 30_000);

  test("an agent may relaunch its own workspace with the shorthands, but not another workspace", async () => {
    expect(ws(["new", "rl2"]).code).toBe(0);
    expect(ws(["new", "rl3"]).code).toBe(0);
    const target = supervise("rl3");
    await until(() => launcherChild("rl3") !== undefined);
    const other = supervise("rl2", { ACTION: "relaunch rl3 --chrome" });
    await until(() => lines(`${other.runs}.out`).some((l) => l.startsWith("exit=")));
    expect(lines(`${other.runs}.out`).join("\n")).toContain("an agent can relaunch only its own workspace (rl2), not rl3");
    expect(lines(target.runs)).toHaveLength(1);

    expect(ws(["new", "rl4"]).code).toBe(0);
    withConversation("rl4");
    const self = supervise("rl4", { ACTION: "relaunch rl4 --chrome" });
    await until(() => lines(self.runs).length === 2);
    expect(lines(self.runs)[1]).toContain("--chrome --continue -- /read-handoff");

    await Promise.all([stop("rl2", other.p), stop("rl3", target.p), stop("rl4", self.p)]);
  }, 30_000);
  test("a relaunch stops the whole process tree under a wrapper before starting again", async () => {
    expect(ws(["new", "rl5"]).code).toBe(0);
    const { p, runs } = supervise("rl5", { WRAP: "1" });
    await until(() => lines(`${runs}.pids`).length === 1);
    const [grandchild] = lines(`${runs}.pids`).map(Number);

    const alive = (pid: number) => {
      try {
        process.kill(pid, 0);

        return true;
      } catch {
        return false;
      }
    };

    expect(alive(grandchild!)).toBe(true);
    expect(ws(["relaunch", "rl5", "--chrome"]).code).toBe(0);
    await until(() => lines(runs).length === 2);
    expect(alive(grandchild!)).toBe(false);

    const [, second] = lines(`${runs}.pids`).map(Number);
    await stop("rl5", p);
    await until(() => !alive(second!));
    expect(alive(second!)).toBe(false);
  }, 30_000);
});

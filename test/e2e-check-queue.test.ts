import { describe, expect, test } from "bun:test";
import { existsSync, mkdirSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { estimateKey, estimatesFile } from "../src/check-estimate";
import { KILL_GRACE_ENV, readTickets, stopTicket } from "../src/check-tickets";
import { shellQuote } from "../src/util";
import { checkCmd, checkShell, env, root, tmp, ws, useE2e } from "./helpers/e2e";

useE2e({ init: true });

// the runner's own load must never hold a test at the gate, and each test spawns several CLIs
const CHECK_TEST_MS = 20_000;
const cq = () => join(root, "cq");
const queue = () => join(root, ".overbridge", "check-queue");

const config = (extra = "", skipQueueSeconds = 0) =>
  writeFileSync(join(cq(), "app", "overbridge.yml"), `shell: env FOO=queued\ncheck-queue:\n  max-load-percent: 100000\n  max-cpu-percent: 100000\n  skip-queue-seconds: ${skipQueueSeconds}\n${extra}`);

const check = (args: string[]) => ws(["check", ...args], cq());

/** A check runs one command, so a multi-step test command goes in a script file. */
const script = (name: string, body: string) => {
  const file = join(tmp, `${name}.sh`);
  writeFileSync(file, body);

  return ["--", "sh", file];
};

/** A shell wait that gives up after about 10 s, so a regression fails the test's own assertions instead of hanging it. */
const waitIn = (condition: string) => `i=0; until ${condition}; do i=$((i+1)); [ $i -gt 200 ] && exit 1; sleep 0.05; done`;

const spawnCheck = (args: string[], extraEnv: Record<string, string> = {}) =>
  Bun.spawn({ cmd: [...checkCmd(), "check", ...args], cwd: cq(), env: { ...env(), ...extraEnv }, stdout: "pipe", stderr: "pipe" });

/** Tickets only: a holder rewrites its ticket through a `.tmp` file, so the directory briefly holds both. */
const tickets = () => readdirSync(queue()).filter((name) => name.endsWith(".json"));

const waitFor = async (done: () => boolean) => {
  const deadline = Date.now() + 10_000;
  let seen = done();

  while (!seen && Date.now() < deadline) {
    await Bun.sleep(25);
    seen = done();
  }

  expect(seen).toBe(true);
};

/** Runs `fn` with a fake `nx` in the repo's bin dir that touches `marker`, and cleans up what it wrote. */
const withFakeNx = (fn: (marker: string, rootConfig: string) => void) => {
  const rootConfig = join(root, "config.yml");
  const marker = join(tmp, "unscoped-ran");
  const bin = join(cq(), "app", "node_modules", ".bin");
  mkdirSync(bin, { recursive: true });
  writeFileSync(join(bin, "nx"), `#!/bin/sh\ntouch ${marker}\n`, { mode: 0o755 });

  try {
    fn(marker, rootConfig);
  } finally {
    rmSync(rootConfig, { force: true });
    rmSync(join(cq(), "app", "node_modules"), { recursive: true, force: true });
  }
};

describe("check queue output and scope", () => {
  test("runs in the repo's dev shell, passes the exit code through and leaves no ticket", () => {
    expect(ws(["new", "cq", "-r", "app"]).code).toBe(0);
    config();
    const r = check(script("exit3", 'echo "$FOO $OVERBRIDGE_CHECK_HELD"; exit 3'));
    expect(r.code).toBe(3);
    expect(r.out.trim()).toBe("queued 1");
    expect(tickets()).toEqual([]);
    expect(check(["app", "--", "true"]).code).toBe(0);
    expect(check(["nope", "--", "true"]).err).toContain("nope is not in cq");
    expect(check(["app"]).code).toBe(1);
    expect(check(["--timeout-seconds", "x", "--", "true"]).err).toContain("--timeout-seconds expects a whole number");
    const chained = check(["--", "sh", "-c", "true && true"]);
    expect(chained.code).toBe(1);
    expect(chained.err).toContain("overbridge check runs one command, but this script chains 2");
  }, CHECK_TEST_MS);

  test("--quiet, --tail and --grep shape the output and keep the exit code", () => {
    config();
    const body = 'i=1; while [ $i -le 60 ]; do echo "line $i"; i=$((i+1)); done; echo "error: boom" >&2; exit ${CODE:-0}';
    const pass = check(["app", "--quiet", ...script("loud-pass", body)]);

    expect(pass.code).toBe(0);
    expect(pass.out + pass.err).not.toContain("line 1");
    expect(pass.out + pass.err).toContain("overbridge check passed");

    const fail = check(["app", "--quiet", "--force", ...script("loud-fail", body.replace("${CODE:-0}", "3"))]);

    expect(fail.code).toBe(3);
    expect((fail.out + fail.err)).toContain("line 60");
    expect((fail.out + fail.err)).not.toContain("line 1\n");
    expect((fail.out + fail.err)).toContain("earlier lines not shown");

    const grep = check(["app", "--grep", "error", "--force", ...script("grep-fail", body.replace("${CODE:-0}", "2"))]);

    expect(grep.code).toBe(2);
    expect((grep.out + grep.err)).toContain("error: boom");
    expect((grep.out + grep.err)).not.toContain("line 5");
    expect(check(["app", "--tail", "0", "--", "true"]).code).toBe(1);
    expect(check(["app", "--grep", "(", "--", "true"]).err).toContain("--grep expects a regular expression");
  }, CHECK_TEST_MS);

  test("refuses an unscoped run before it queues; the root config.yml sets the cap", () => {
    config();
    withFakeNx((marker, rootConfig) => {
      writeFileSync(rootConfig, "defaults:\n  check-scope:\n    max-projects: 2\n");
      const all = check(["--", "nx", "run-many", "-t", "lint"]);
      expect(all.code).toBe(1);
      expect(all.err).toContain("overbridge check refused");
      expect(all.err).toContain("nx affected -t lint --base=origin/<base>");
      expect(existsSync(marker)).toBe(false);
      expect(check(["--", "nx", "run-many", "-t", "lint", "-p", "a,b,c"]).err).toContain("over the cap of 2 (check-scope.max-projects)");
      expect(check(["--", "nx", "affected", "-t", "lint", "--skip-nx-cache"]).err).toContain("--skip-nx-cache turns off the nx cache");
      expect(check(["--", "pnpm", "test"]).err).toContain("the test script runs every test");
      expect(check(["--", "npx", "vitest"]).err).toContain("ask the user");
      expect(tickets()).toEqual([]);
    });
  }, CHECK_TEST_MS);

  test("the root config.yml check-scope mode warns or turns the refusal off", () => {
    config();
    withFakeNx((marker, rootConfig) => {
      writeFileSync(rootConfig, "defaults:\n  check-scope:\n    mode: warn\n");
      const warned = check(["--", "nx", "run-many", "-t", "lint"]);
      expect(warned.code).toBe(0);
      expect(warned.err).toContain("running it anyway (check-scope.mode: warn)");
      expect(existsSync(marker)).toBe(true);
      rmSync(marker);

      writeFileSync(rootConfig, "defaults:\n  check-scope:\n    mode: off\n");
      // the same command on the same tree already passed above, so only --force runs it again
      const off = check(["--force", "--", "nx", "run-many", "-t", "lint"]);
      expect(off.code).toBe(0);
      expect(off.err).not.toContain("unscoped");
      expect(existsSync(marker)).toBe(true);
    });
  }, CHECK_TEST_MS);
});

describe("check queue folders", () => {
  test("--dir runs the check in a folder of the repo and refuses one outside it", () => {
    config();
    const app = join(cq(), "app");
    mkdirSync(join(app, "sub"), { recursive: true });

    try {
      expect(ws(["check", "app", "--dir", "sub", "--force", "--", "pwd"], cq()).out.trim()).toBe(join(app, "sub"));
      expect(ws(["check", "--dir", "sub", "--force", "--", "pwd"], app).out.trim()).toBe(join(app, "sub"));
      expect(ws(["check", "--dir", "sub", "--force", "--", "pwd"], join(app, "sub")).out.trim()).toBe(join(app, "sub"));
      expect(ws(["check", "app", "--dir", "nope", "--", "pwd"], app).err).toContain("--dir nope: no folder at");
      expect(ws(["check", "app", "--dir", "..", "--", "pwd"], app).err).toContain("outside app");
      expect(ws(["check", "lib", "--dir", "sub", "--", "pwd"], app).err).toContain("lib is not in cq");
    } finally {
      rmSync(join(app, "sub"), { recursive: true, force: true });
    }
  }, CHECK_TEST_MS);

  test("a bare program runs from the nearest bin-dirs folder, and history keeps its name", () => {
    config();
    const app = join(cq(), "app");

    const bin = (dir: string, text: string) => {
      mkdirSync(join(dir, "node_modules", ".bin"), { recursive: true });
      writeFileSync(join(dir, "node_modules", ".bin", "hello"), `#!/bin/sh\necho ${text}\n`, { mode: 0o755 });
    };

    try {
      bin(app, "root");
      bin(join(app, "sub"), "sub");
      expect(ws(["check", "app", "--", "hello"], join(app, "sub")).out.trim()).toBe("sub");
      expect(ws(["check", "app", "--force", "--", "hello"], app).out.trim()).toBe("root");
      const history = readFileSync(join(root, ".overbridge", "history", "cq.jsonl"), "utf8").trim().split("\n").map((l) => JSON.parse(l));
      expect(history.at(-1)).toMatchObject({ kind: "check", command: "hello" });
    } finally {
      rmSync(join(app, "node_modules"), { recursive: true, force: true });
      rmSync(join(app, "sub"), { recursive: true, force: true });
    }
  }, CHECK_TEST_MS);

  test("check --changed takes no command and no --graph-build", () => {
    config();
    expect(check(["app", "--changed", "--", "echo", "x"]).code).not.toBe(0);
    expect(check(["app", "--changed", "--graph-build", "build"]).code).not.toBe(0);
  }, CHECK_TEST_MS);

  test("a nested check inside a held run runs at once", () => {
    config();
    const r = check(["--", "sh", "-c", `${checkShell()} check -- echo nested`]);
    expect(r.code).toBe(0);
    expect(r.out.trim()).toBe("nested");
  }, CHECK_TEST_MS);
});

describe("check queue scheduling", () => {
  test("two runs overlap while the load allows", async () => {
    config();
    const log = join(tmp, "overlap.log");
    // each run waits for the other's start line, so only a real overlap lets both finish
    const step = (name: string) => script(`overlap-${name}`, `echo start ${name} >> ${log}; ${waitIn(`[ $(wc -l < ${log}) -ge 2 ]`)}; echo end ${name} >> ${log}`);
    const first = spawnCheck(step("a"));
    await waitFor(() => existsSync(log));
    const second = spawnCheck(step("b"));
    expect(await first.exited).toBe(0);
    expect(await second.exited).toBe(0);
    // both start before either ends; two equal sleeps started close together can end in either order
    const lines = readFileSync(log, "utf8").trim().split("\n");
    expect(lines.slice(0, 2)).toEqual(["start a", "start b"]);
    expect(lines.slice(2).toSorted()).toEqual(["end a", "end b"]);
    expect(tickets()).toEqual([]);
  }, CHECK_TEST_MS);

  test("with max-parallel 1, two runs take turns instead of overlapping", async () => {
    config("  max-parallel: 1\n");
    // a long $TMPDIR (macOS) redacts every script path in this file to one estimate key, so earlier tests' runs would count
    rmSync(estimatesFile(join(root, ".overbridge")), { force: true });
    const log = join(tmp, "turns.log");
    const step = (name: string) => script(`turns-${name}`, `echo start ${name} >> ${log}; sleep 1; echo end ${name} >> ${log}`);
    const first = spawnCheck(step("a"));
    await waitFor(() => existsSync(log));
    const second = spawnCheck(step("b"));
    expect(await first.exited).toBe(0);
    expect(await second.exited).toBe(0);
    const waited = await new Response(second.stderr).text();
    expect(waited).toContain("waiting behind 1 in the queue (max-parallel 1)");
    // `a` has never finished before, so nothing estimates when `b` can start
    expect(waited).not.toContain("estimated start");
    expect(readFileSync(log, "utf8").trim().split("\n")).toEqual(["start a", "end a", "start b", "end b"]);
    const history = readFileSync(join(root, ".overbridge", "history", "cq.jsonl"), "utf8").trim().split("\n").map((l) => JSON.parse(l));
    // the run that queued keeps what held it: the max-parallel slot
    expect(history.some((r) => r.waitsMs?.parallel > 0)).toBe(true);
  }, CHECK_TEST_MS);

  test("the ticket records the workspace's class: the repo's priority, from the default classes", () => {
    config("  priority: low\n");
    const r = check(["--", "sh", "-c", `cat ${queue()}/*.json`]);
    expect(r.code).toBe(0);
    expect(JSON.parse(r.out.trim())).toMatchObject({ priority: "low", rank: 2, icon: "󰜮" });
  }, CHECK_TEST_MS);

  test("a waiting check moved in order.state starts before the one queued ahead of it", async () => {
    config("  max-parallel: 1\n");
    const log = join(tmp, "moved.log");
    const release = join(tmp, "moved.release");
    const step = (name: string, hold: boolean) => script(`moved-${name}`, `echo ${name} >> ${log}; ${hold ? waitIn(`[ -e ${release} ]`) : "true"}`);
    const first = spawnCheck(step("a", true));
    await waitFor(() => existsSync(log));
    const second = spawnCheck(step("b", false));
    await waitFor(() => tickets().length === 2);
    const third = spawnCheck(step("c", false));
    await waitFor(() => tickets().length === 3);
    const thirdTicket = tickets().toSorted().at(-1);
    expect(thirdTicket).toBeDefined();
    writeFileSync(join(queue(), "order.state"), JSON.stringify({ [thirdTicket ?? ""]: 0 }));
    writeFileSync(release, "");
    expect([await first.exited, await second.exited, await third.exited]).toEqual([0, 0, 0]);
    expect(readFileSync(log, "utf8").trim().split("\n")).toEqual(["a", "c", "b"]);
  }, CHECK_TEST_MS);

  test("a check whose own passing runs were quick skips the queue", async () => {
    config("  max-parallel: 1\n", 10);
    const log = join(tmp, "skip.log");
    const quick = script("skip-quick", `echo quick >> ${log}`);
    const command = quick.slice(1).map(shellQuote).join(" ");
    writeFileSync(estimatesFile(join(root, ".overbridge")), JSON.stringify({ [estimateKey("app", command)]: [100, 100, 100] }));
    const slow = spawnCheck(script("skip-slow", `echo start >> ${log}; ${waitIn(`grep -q quick ${log}`)}; echo end >> ${log}`));
    await waitFor(() => existsSync(log));
    expect(check(quick).code).toBe(0);
    expect(await slow.exited).toBe(0);
    expect(readFileSync(log, "utf8").trim().split("\n")).toEqual(["start", "quick", "end"]);
  }, CHECK_TEST_MS);
});

describe("check queue limits and kills", () => {
  test("stopTicket kills a running check, and history records it as killed", async () => {
    config();
    const marker = join(tmp, "killed.started");
    const run = spawnCheck(script("killed", `touch ${marker}; sleep 30`));
    await waitFor(() => existsSync(marker) && readTickets(queue()).some((t) => t.runPid !== undefined));
    readTickets(queue()).forEach((t) => stopTicket(t, queue()));
    expect(await run.exited).toBe(143);
    expect(tickets()).toEqual([]);
    const history = readFileSync(join(root, ".overbridge", "history", "cq.jsonl"), "utf8").trim().split("\n").map((l) => JSON.parse(l));
    expect(history.at(-1)).toMatchObject({ kind: "check", exit: 143, killed: true });
    expect(history.at(-1).runMs).toBeGreaterThan(0);
  }, CHECK_TEST_MS);

  test("a killed check that ignores TERM keeps its ticket until KILL ends its group", async () => {
    config();
    const marker = join(tmp, "stubborn.started");
    const run = spawnCheck(script("stubborn", `trap "" TERM; touch ${marker}; sleep 30`), { [KILL_GRACE_ENV]: "1000" });
    await waitFor(() => existsSync(marker) && readTickets(queue()).some((t) => t.runPid !== undefined));
    readTickets(queue()).forEach((t) => stopTicket(t, queue()));
    await Bun.sleep(300);
    expect(tickets()).toHaveLength(1);
    expect(await run.exited).toBe(143);
    expect(tickets()).toEqual([]);
  }, CHECK_TEST_MS);

  test("a run over its timeout is killed with 124 and told to split the work", () => {
    const r = check(["--timeout-seconds", "1", "--", "sleep", "30"]);
    expect(r.code).toBe(124);
    expect(r.err).toContain("stopped after 1s");
    expect(r.err).toContain("split it into smaller ones");
  }, CHECK_TEST_MS);

  test("--timeout-seconds cannot raise the limit, which only the root config.yml sets", () => {
    config("  timeout-seconds: 600\n");
    const r = check(["--timeout-seconds", "121", "--", "true"]);
    expect(r.code).toBe(1);
    expect(r.err).toContain("--timeout-seconds 121 is over the 120s limit");
    const rootConfig = join(root, "config.yml");

    try {
      writeFileSync(rootConfig, "defaults:\n  check-queue:\n    timeout-seconds: 300\n");
      expect(check(["--timeout-seconds", "200", "--", "true"]).code).toBe(0);
      expect(check(["--timeout-seconds", "301", "--", "true"]).err).toContain("over the 300s limit");
    } finally {
      rmSync(rootConfig, { force: true });
    }
  }, CHECK_TEST_MS);

  test("a run that uses no CPU for stall-seconds is killed with 137", () => {
    config("  stall-seconds: 1\n");
    const started = Date.now();
    const r = check(["--", "sleep", "30"]);
    expect(r.code).toBe(137);
    expect(r.err).toContain("used no CPU for 1s");
    expect(Date.now() - started).toBeLessThan(10_000);
  }, CHECK_TEST_MS);

  test("a waiter gives up with 75 after wait-seconds", async () => {
    config("  wait-seconds: 1\n  max-parallel: 1\n");
    const release = join(tmp, "busy.release");
    const holder = spawnCheck(script("busy", waitIn(`[ -e ${release} ]`)));
    await waitFor(() => tickets().length === 1);
    const r = check(["--", "true"]);
    writeFileSync(release, "");
    expect(r.code).toBe(75);
    expect(r.err).toContain("still busy after 1s");
    expect(await holder.exited).toBe(0);
  }, CHECK_TEST_MS);

  test("a dead holder's ticket is reaped and the command it left running is killed", async () => {
    config();
    const gone = Bun.spawn({ cmd: ["true"] });
    await gone.exited;
    const orphan = Bun.spawn({ cmd: ["sleep", "30"], detached: true, stdin: "ignore", stdout: "ignore", stderr: "ignore" });
    const ticket = { pid: gone.pid, ws: "ghost", repo: "app", command: "sleep 30", queuedAtMs: 1, runPid: orphan.pid, runningSinceMs: 1 };
    writeFileSync(join(queue(), `${String(1).padStart(15, "0")}-${gone.pid}.json`), JSON.stringify(ticket));
    const r = check(["--", "echo", "after"]);
    expect(r.code).toBe(0);
    expect(r.out.trim()).toBe("after");
    expect(r.err).toContain("holder from ghost died");
    expect(await orphan.exited).not.toBe(0);
    expect(tickets()).toEqual([]);
  }, CHECK_TEST_MS);
});

describe("check queue reuse", () => {
  test("a check that passed on this exact tree is not run again, unless forced or the tree changed", () => {
    config();
    const log = join(tmp, "tree-pass.log");
    const counted = script("tree-pass", `echo ran >> ${log}`);
    const runs = () => readFileSync(log, "utf8").trim().split("\n").length;
    const app = join(cq(), "app");
    const extra = join(app, "tree-pass-marker.txt");

    try {
      expect(check(["app", ...counted]).code).toBe(0);
      expect(runs()).toBe(1);
      const again = check(["app", ...counted]);
      expect(again.code).toBe(0);
      expect(again.err).toContain("already passed on this exact tree");
      expect(runs()).toBe(1);
      expect(check(["app", "--force", ...counted]).code).toBe(0);
      expect(runs()).toBe(2);
      writeFileSync(extra, "changed");
      expect(check(["app", ...counted]).code).toBe(0);
      expect(runs()).toBe(3);
    } finally {
      rmSync(extra, { force: true });
    }
  }, CHECK_TEST_MS);

  test("a check with check-inputs is reused while only unrelated files change", () => {
    const log = join(tmp, "inputs-pass.log");
    const counted = script("inputs-pass", `echo ran >> ${log}`);
    const app = join(cq(), "app");
    const input = join(app, "inputs-pass-input.txt");
    const other = join(app, "inputs-pass-other.txt");
    const cmd = counted.slice(1).map(shellQuote).join(" ");
    const runs = () => readFileSync(log, "utf8").trim().split("\n").length;

    config(`check-inputs:\n  "${cmd}": [inputs-pass-input.txt]\n`);
    writeFileSync(input, "one");

    try {
      expect(check(["app", ...counted]).code).toBe(0);
      expect(runs()).toBe(1);
      writeFileSync(other, "unrelated");
      const again = check(["app", ...counted]);
      expect(again.err).toContain("already passed on these exact inputs");
      expect(runs()).toBe(1);
      expect(check(["app", "--force", ...counted]).code).toBe(0);
      expect(runs()).toBe(2);
      writeFileSync(input, "two");
      expect(check(["app", ...counted]).code).toBe(0);
      expect(runs()).toBe(3);
    } finally {
      rmSync(input, { force: true });
      rmSync(other, { force: true });
    }
  }, CHECK_TEST_MS);

  test("a check that names a ref is skipped while the tree and the ref's commit are unchanged", () => {
    config();
    const log = join(tmp, "tree-ref.log");
    const ref = [...script("tree-ref", `echo ran >> ${log}`), "origin/main"];

    expect(check(["app", ...ref]).code).toBe(0);
    expect(check(["app", ...ref]).code).toBe(0);
    expect(readFileSync(log, "utf8").trim().split("\n")).toHaveLength(1);
  }, CHECK_TEST_MS);

  test("reuse-ref-checks: false runs a check that names a ref every time", () => {
    config("  reuse-ref-checks: false\n");
    const log = join(tmp, "tree-ref-off.log");
    const ref = [...script("tree-ref-off", `echo ran >> ${log}`), "origin/main"];

    expect(check(["app", ...ref]).code).toBe(0);
    expect(check(["app", ...ref]).code).toBe(0);
    expect(readFileSync(log, "utf8").trim().split("\n")).toHaveLength(2);
  }, CHECK_TEST_MS);

  test("a failing check is never recorded as a pass", () => {
    config();
    const log = join(tmp, "tree-fail.log");
    const failing = script("tree-fail", `echo ran >> ${log}; exit 1`);
    const first = check(["app", ...failing]);
    // --fresh: an unchanged failure is otherwise replayed (test/e2e-check-failures.test.ts)
    const second = check(["--fresh", "app", ...failing]);

    expect(first.code).not.toBe(0);
    expect(second.code).not.toBe(0);
    expect(second.err).not.toContain("already passed");
    expect(readFileSync(log, "utf8").trim().split("\n")).toHaveLength(2);
  }, CHECK_TEST_MS);
});

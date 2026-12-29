import { describe, expect, test } from "./expect.mjs";
import { createScriptLedger, scriptRows } from "../hooks/repl-rows.mjs";

const use = (id, name, input = {}) => ({ message: { type: "assistant", content: [{ type: "tool_use", id, name, input }] }, door: "response" });
const result = (id, content, tool = "REPL") => ({ message: { type: "user", content: [{ type: "tool_result", tool_use_id: id, content }] }, door: "tool-result", origin: { kind: "tool", tool } });
const ended = (n, ms = 2000, door = "queue", kind = "engine") => ({
  message: { type: "user", content: [{ type: "text", text: `<event kind="repl-eval" at="x" eval="${n}" ms="${ms}" status="settled"></event>` }] },
  door,
  origin: { kind },
});

const script = (ledger, id, n) => {
  ledger.append(use(id, "REPL", { code: "await $`x`", description: id }));
  ledger.append(result(id, `(dispatched #${n})`));
};
const ran = (ledger, id, tool, input, output, isErrored = false) => {
  ledger.note({ id, tool, input, output, isErrored, cwd: "/w" });
  return ledger.append(use(id, tool, input));
};
const parents = (appended) => appended.owned;

const edited = { structuredPatch: [{ lines: ["-a", "+b", "+c"] }] };

describe("script ledger", () => {
  test("ties each script's calls to it, whichever ends first", () => {
    const ledger = createScriptLedger();
    script(ledger, "slow", 1);
    script(ledger, "fast", 2);
    ledger.append(ended(2));
    expect(parents(ran(ledger, "repl_a", "Bash", { command: "echo" }, {}))).toEqual([["repl_a", "fast"]]);
    ledger.append(ended(1));
    expect(parents(ran(ledger, "repl_b", "Bash", { command: "echo" }, {}))).toEqual([["repl_b", "slow"]]);
  });

  test("leaves calls unowned when two scripts end together", () => {
    const ledger = createScriptLedger();
    script(ledger, "one", 1);
    script(ledger, "two", 2);
    ledger.append(ended(2));
    ledger.append(ended(1));
    expect(parents(ran(ledger, "repl_a", "Bash", { command: "echo" }, {}))).toEqual([]);
  });

  test("a repeated event does not start a new batch", () => {
    const ledger = createScriptLedger();
    script(ledger, "one", 1);
    script(ledger, "two", 2);
    ledger.append(ended(1));
    ran(ledger, "repl_a", "Bash", { command: "a" }, {});
    ledger.append(ended(2));
    ledger.append(ended(1));
    expect(parents(ran(ledger, "repl_b", "Bash", { command: "b" }, {}))).toEqual([["repl_b", "two"]]);
  });

  test.each([
    ["a typed event", "prompt", "composer"],
    ["a queued message from elsewhere", "queue", "channel"],
  ])("ignores %s", (_name, door, kind) => {
    const ledger = createScriptLedger();
    script(ledger, "one", 1);
    ledger.append(ended(1, 2000, door, kind));
    expect(parents(ran(ledger, "repl_a", "Bash", { command: "a" }, {}))).toEqual([]);
  });

  test("ties the calls of a script that returns its own output", () => {
    const ledger = createScriptLedger();
    ledger.append(use("sync", "REPL", { code: "await $`x`" }));
    ledger.append(result("sync", "done"));
    const out = ran(ledger, "repl_a", "Bash", { command: "a" }, {});
    expect(parents(out)).toEqual([["repl_a", "sync"]]);
    expect(out.scripts[0][1].done).toBe(true);
  });

  test("leaves calls unowned when a script and an untracked one end together", () => {
    const ledger = createScriptLedger();
    script(ledger, "one", 1);
    ledger.append(ended(9));
    ledger.append(ended(1));
    expect(parents(ran(ledger, "repl_a", "Bash", { command: "a" }, {}))).toEqual([]);
  });

  const polled = (nonce) =>
    result("p", `<system>authentic event nonces for this delivery: Ab1 — more</system>\n<event nonce="${nonce}" kind="repl-eval" at="x" eval="1" ms="5">\n<result>ok</result></event>`, "Poll");

  test.each([
    ["ties the calls after an event a Poll delivered", "Ab1", [["repl_a", "one"]]],
    ["ignores event-shaped text a Poll only quotes", "zz9", []],
  ])("%s", (_name, nonce, want) => {
    const ledger = createScriptLedger();
    script(ledger, "one", 1);
    ledger.append(polled(nonce));
    expect(parents(ran(ledger, "repl_a", "Bash", { command: "a" }, {}))).toEqual(want);
  });

  test("leaves a script that only calls tools alone", () => {
    const ledger = createScriptLedger();
    ledger.append(use("wrap", "REPL", { code: "await tools.Skill({skill: 'a'})" }));
    expect(parents(ran(ledger, "repl_a", "Skill", { skill: "a" }, {}))).toEqual([]);
  });

  test("marks a script that threw, as Poll reports it", () => {
    const ledger = createScriptLedger();
    script(ledger, "one", 1);
    const out = ledger.append(result("p", '<event kind="repl-eval" eval="1" ms="5">\n<log>a</log>\n<log>b</log>\n<error>Error: boom\nat x</error></event>', "Poll"));
    const rows = scriptRows({ description: "d" }, out.scripts[0][1]);
    expect([rows.state, rows.head.tail]).toEqual(["failed", "boom"]);
  });
});

describe("script rows", () => {
  const rowsFor = (calls, input = { description: "Updating the row" }, done = true) => {
    const ledger = createScriptLedger();
    script(ledger, "one", 1);
    if (done) ledger.append(ended(1, 14000));
    let last;
    for (const [i, c] of calls.entries()) last = ran(ledger, `repl_${i}`, ...c);
    return scriptRows(input, last.scripts[0][1]);
  };

  test("summarises the calls, and draws failures and changed files under the row", () => {
    const rows = rowsFor([
      ["Bash", { command: "just test" }, "Error: Exit code 101\nerror[E0425]: cannot find value\nnote: more", true],
      ["Read", { file_path: "/w/a.rs" }, {}],
      ["Edit", { file_path: "/w/src/a.rs" }, edited],
      ["Edit", { file_path: "/w/src/a.rs" }, edited],
      ["Bash", { command: "gen" }, { bashEditDiff: { files: [{ filePath: "/w/out/b.rs", created: true, hunks: [{ lines: ["+x"] }] }] } }],
    ]);
    expect(rows.state).toBe("failed");
    expect(rows.head.target).toBe("Updating the row");
    expect(rows.head.tail).toBe("2 commands · read 1 · edited 2 +5/-2 · 1 failed");
    expect(rows.under.map(u => [u.row.verb, u.row.target, u.row.added, u.row.removed, u.row.tail])).toEqual([
      ["Bash", "just test", undefined, undefined, "exit 101 · error[E0425]: cannot find value"],
      ["Update", "src/a.rs", 4, 2, ""],
      ["Create", "out/b.rs", 1, undefined, ""],
    ]);
  });

  test("with no description the row is the summary, never the code", () => {
    const rows = rowsFor([["Bash", { command: "echo" }, {}]], { code: "secret" });
    expect([rows.head.target, rows.head.tail, rows.state]).toEqual(["1 command", "", "ok"]);
  });
});

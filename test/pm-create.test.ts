import { describe, expect, test } from "bun:test";
import { githubProvider, type Runner } from "../src/pm/github";
import { jiraProvider } from "../src/pm/jira";

type Rule = [match: string[], answer: { ok?: boolean; stdout?: string; stderr?: string }];

/** A stub CLI: the first rule whose words all appear in the command answers; every call is recorded. */
function stub(rules: Rule[]) {
  const calls: string[][] = [];

  const runner: Runner = (cmd) => {
    calls.push(cmd);
    const r = rules.find(([words]) => words.every((w) => cmd.includes(w)))?.[1] ?? { ok: false, stderr: "unexpected call" };

    return { ok: r.ok ?? true, code: r.ok === false ? 1 : 0, stdout: r.stdout ?? "", stderr: r.stderr ?? "" };
  };

  return { runner, calls };
}

const gh = { name: "github", project: "acme/app" } as const;
const jira = { name: "jira", project: "ENG", url: "https://example.atlassian.net/" } as const;

describe("github createItem / updateItemBody", () => {
  test("creates an issue with labels", () => {
    const { runner, calls } = stub([[["issue", "create"], { stdout: "https://github.com/acme/app/issues/55\n" }]]);
    const item = githubProvider(gh, "/w", runner).createItem({ title: "T", body: "B", labels: ["a", "b"] });
    expect(item).toEqual({ id: "55", title: "T", url: "https://github.com/acme/app/issues/55" });
    expect(calls).toEqual([
      ["gh", "issue", "create", "-R", "acme/app", "--title", "T", "--body", "B", "--label", "a", "--label", "b"],
    ]);
  });

  test("attaches the new issue to its parent as a sub-issue", () => {
    const { runner, calls } = stub([
      [["issue", "create"], { stdout: "https://github.com/acme/app/issues/55" }],
      [["repos/acme/app/issues/55"], { stdout: "9001" }],
      [["POST"], { stdout: "{}" }],
    ]);

    githubProvider(gh, "/w", runner).createItem({ title: "T", body: "B", parent: "#17" });
    expect(calls.at(-1)).toEqual([
      "gh", "api", "-X", "POST", "repos/acme/app/issues/17/sub_issues", "-F", "sub_issue_id=9001",
    ]);
  });

  test("a failed parent link names the created issue", () => {
    const { runner } = stub([
      [["issue", "create"], { stdout: "https://github.com/acme/app/issues/55" }],
      [["repos/acme/app/issues/55"], { stdout: "9001" }],
      [["POST"], { ok: false, stderr: "Not Found" }],
    ]);

    expect(() => githubProvider(gh, "/w", runner).createItem({ title: "T", body: "B", parent: "17" })).toThrow(
      "created https://github.com/acme/app/issues/55 but could not attach it to #17",
    );
  });

  test("a failed create throws with gh's message", () => {
    const { runner } = stub([[["issue", "create"], { ok: false, stderr: "HTTP 403" }]]);
    expect(() => githubProvider(gh, "/w", runner).createItem({ title: "T", body: "B" })).toThrow("HTTP 403");
  });

  test("updateItemBody edits the issue body", () => {
    const { runner, calls } = stub([[["issue", "edit"], {}]]);
    githubProvider(gh, "/w", runner).updateItemBody("#9", "new body");
    expect(calls).toEqual([["gh", "issue", "edit", "9", "-R", "acme/app", "--body", "new body"]]);
  });
});

describe("jira createItem / updateItemBody", () => {
  test("creates a task and reads the key from the printed URL", () => {
    const { runner, calls } = stub([
      [["issue", "create"], { stdout: "✓ Issue created\nhttps://example.atlassian.net/browse/ENG-77\n" }],
    ]);

    const item = jiraProvider(jira, "/w", runner).createItem({ title: "T", body: "B", labels: ["debt"], parent: "12" });
    expect(item).toEqual({ id: "ENG-77", title: "T", url: "https://example.atlassian.net/browse/ENG-77" });
    expect(calls[0]).toEqual([
      "jira", "issue", "create", "-p", "ENG", "-t", "Task", "-s", "T", "-b", "B", "--no-input", "-l", "debt", "-P", "ENG-12",
    ]);
  });

  test("fails when no key is printed or the create fails", () => {
    const noKey = stub([[["issue", "create"], { stdout: "done" }]]).runner;
    expect(() => jiraProvider(jira, "/w", noKey).createItem({ title: "T", body: "B" })).toThrow("printed no key");
    const failing = stub([[["issue", "create"], { ok: false, stderr: "401" }]]).runner;
    expect(() => jiraProvider(jira, "/w", failing).createItem({ title: "T", body: "B" })).toThrow("401");
  });

  test("updateItemBody edits the ticket", () => {
    const { runner, calls } = stub([[["issue", "edit"], {}]]);
    jiraProvider(jira, "/w", runner).updateItemBody("eng-5", "new");
    expect(calls).toEqual([["jira", "issue", "edit", "ENG-5", "-b", "new", "--no-input"]]);
  });
});

describe("github close, comment, parent and find", () => {
  test("closeItem closes the issue and a failure names it", () => {
    const { runner, calls } = stub([[["issue", "close"], {}]]);
    githubProvider(gh, "/w", runner).closeItem("#9");
    expect(calls).toEqual([["gh", "issue", "close", "9", "-R", "acme/app"]]);
    const failing = stub([[["issue", "close"], { ok: false, stderr: "HTTP 403" }]]).runner;
    expect(() => githubProvider(gh, "/w", failing).closeItem("9")).toThrow("closing #9 failed: HTTP 403");
  });

  test("commentItem posts once: an identical comment already there is skipped", () => {
    const fresh = stub([[["issue", "view"], { stdout: "other" }], [["issue", "comment"], {}]]);
    expect(githubProvider(gh, "/w", fresh.runner).commentItem("9", "Partly done.")).toBe(true);
    expect(fresh.calls.at(-1)).toEqual(["gh", "issue", "comment", "9", "-R", "acme/app", "--body", "Partly done."]);
    const dup = stub([[["issue", "view"], { stdout: "x\nPartly done.\ny" }]]);
    expect(githubProvider(gh, "/w", dup.runner).commentItem("9", "Partly done.")).toBe(false);
    expect(dup.calls).toHaveLength(1);
  });

  test("closeItem and commentItem refuse an id that is not an issue number", () => {
    const { runner, calls } = stub([]);

    expect(() => githubProvider(gh, "/w", runner).closeItem("--web")).toThrow("not an issue number");
    expect(() => githubProvider(gh, "/w", runner).commentItem("9; x", "t")).toThrow("not an issue number");
    expect(calls).toEqual([]);
  });

  test("parentOf throws when the issue can't be read, since 'no parent' would be a wrong answer", () => {
    const { runner } = stub([[["repos/acme/app/issues/9"], { ok: false, stderr: "HTTP 502" }]]);

    expect(() => githubProvider(gh, "/w", runner).parentOf("9")).toThrow("reading #9 failed: HTTP 502");
  });

  test("parentOf reads the parent issue in this repo only", () => {
    const same = stub([[["repos/acme/app/issues/9"], { stdout: JSON.stringify({ parent_issue_url: "https://api.github.com/repos/acme/app/issues/3" }) }]]);
    expect(githubProvider(gh, "/w", same.runner).parentOf("9")).toBe("3");
    const other = stub([[["repos/acme/app/issues/9"], { stdout: JSON.stringify({ parent_issue_url: "https://api.github.com/repos/acme/other/issues/3" }) }]]);
    expect(githubProvider(gh, "/w", other.runner).parentOf("9")).toBeUndefined();
    expect(githubProvider(gh, "/w", stub([[["repos/acme/app/issues/9"], { stdout: "{}" }]]).runner).parentOf("9")).toBeUndefined();
  });

  test("findByBody returns the issue whose body holds the phrase, not a fuzzy search hit", () => {
    const rows = JSON.stringify([
      { number: 5, title: "nope", url: "u5", body: "unrelated" },
      { number: 6, title: "gap", url: "u6", body: "x\n[overbridge-gap-of: 9]" },
    ]);

    const { runner } = stub([[["issue", "list"], { stdout: rows }]]);

    expect(githubProvider(gh, "/w", runner).findByBody("[overbridge-gap-of: 9]")).toEqual({ id: "6", title: "gap", url: "u6" });
    expect(githubProvider(gh, "/w", stub([[["issue", "list"], { stdout: "[]" }]]).runner).findByBody("z")).toBeUndefined();
  });
});

describe("jira close, comment, parent and find", () => {
  test("closeItem moves the ticket to Done", () => {
    const { runner, calls } = stub([[["issue", "move"], {}]]);
    jiraProvider(jira, "/w", runner).closeItem("eng-5");
    expect(calls).toEqual([["jira", "issue", "move", "ENG-5", "Done"]]);
    const failing = stub([[["issue", "move"], { ok: false, stderr: "no transition" }]]).runner;
    expect(() => jiraProvider(jira, "/w", failing).closeItem("5")).toThrow("no transition");
  });

  test("commentItem adds once", () => {
    const fresh = stub([[["issue", "view"], { stdout: "none" }], [["comment", "add"], {}]]);
    expect(jiraProvider(jira, "/w", fresh.runner).commentItem("5", "Partly done.")).toBe(true);
    expect(fresh.calls.at(-1)).toEqual(["jira", "issue", "comment", "add", "ENG-5", "Partly done.", "--no-input"]);
    const dup = stub([[["issue", "view"], { stdout: "Partly done." }]]);
    expect(jiraProvider(jira, "/w", dup.runner).commentItem("5", "Partly done.")).toBe(false);
    const longer = stub([[["issue", "view"], { stdout: "Partly done. The rest: u" }], [["comment", "add"], {}]]);
    expect(jiraProvider(jira, "/w", longer.runner).commentItem("5", "Partly done.")).toBe(true);
  });

  test("parentOf reads the parent key, and throws on an unreadable ticket", () => {
    const raw = JSON.stringify({ fields: { parent: { key: "ENG-1" } } });
    expect(jiraProvider(jira, "/w", stub([[["issue", "view"], { stdout: raw }]]).runner).parentOf("5")).toBe("ENG-1");
    expect(jiraProvider(jira, "/w", stub([[["issue", "view"], { stdout: "{}" }]]).runner).parentOf("5")).toBeUndefined();
    expect(() => jiraProvider(jira, "/w", stub([[["issue", "view"], { ok: false }]]).runner).parentOf("5")).toThrow("reading ENG-5 failed");
  });

  test("findByBody searches the project text and keeps only a ticket whose own fields hold the phrase", () => {
    const marker = "[overbridge-gap-of: ENG-5]";
    const rows = JSON.stringify([{ key: "ENG-8", fields: { summary: "Fuzzy" } }, { key: "ENG-9", fields: { summary: "Gap" } }]);

    const { runner, calls } = stub([
      [["issue", "list"], { stdout: rows }],
      [["issue", "view", "ENG-8"], { stdout: JSON.stringify({ fields: { description: "something about overbridge" } }) }],
      [["issue", "view", "ENG-9"], { stdout: JSON.stringify({ fields: { description: `body ${marker}` } }) }],
    ]);

    expect(jiraProvider(jira, "/w", runner).findByBody(marker)).toEqual({ id: "ENG-9", title: "Gap", url: "https://example.atlassian.net/browse/ENG-9" });
    expect(calls[0]![4]).toContain("project = ENG AND text ~");
    expect(jiraProvider(jira, "/w", stub([[["issue", "list"], { stdout: "[]" }]]).runner).findByBody(marker)).toBeUndefined();

    const broken = stub([[["issue", "list"], { stdout: rows }], [["issue", "view"], { ok: false, stderr: "HTTP 503" }]]);

    expect(() => jiraProvider(jira, "/w", broken.runner).findByBody(marker)).toThrow("reading ENG-8 failed: HTTP 503");
  });
});

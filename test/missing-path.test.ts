import { describe, expect, test } from "bun:test";
import { enrichCall } from "../src/bash-pattern";
import type { ClaudeRecord } from "../src/history";
import { Cause, missingPath, missingRead, nearest, type PathFs, type PathScope } from "../src/missing-path";

const files = new Set(["/w/ws/repo/src/agent-hook.ts", "/w/ws/repo/src/guard.ts", "/w/ws/repo/README.md"]);

const dirs = new Set(["/w", "/w/ws", "/w/ws/repo", "/w/ws/repo/src", "/w/ws/.tmp", "/elsewhere"]);

const fs: PathFs = {
  exists: (p) => files.has(p) || dirs.has(p),
  list: (p) => [...files, ...dirs].flatMap((f) => (f.startsWith(p + "/") && !f.slice(p.length + 1).includes("/") ? [f.slice(p.length + 1)] : [])),
};

const scope: PathScope = { cwd: "/w/ws", roots: ["/w/ws", "/w/ws/.tmp"], repos: ["/w/ws/repo"] };

describe("missingPath", () => {
  test("an existing file has nothing to say", () => {
    expect(missingPath("/w/ws/repo/src/guard.ts", scope, fs)).toBeUndefined();
  });

  test("a relative path that exists under a repo is suggested absolute", () => {
    const m = missingPath("src/guard.ts", scope, fs);

    expect(m?.cause).toBe(Cause.Relative);
    expect(m?.hint).toContain("/w/ws/repo/src/guard.ts");
  });

  test("a close name in an existing folder is offered", () => {
    const m = missingPath("/w/ws/repo/src/agent-hooks.ts", scope, fs);

    expect(m?.cause).toBe(Cause.Near);
    expect(m?.hint).toContain("did you mean /w/ws/repo/src/agent-hook.ts");
  });

  test("a path outside the workspace says so and finds the same tail in a repo", () => {
    const m = missingPath("/elsewhere/old/repo/src/guard.ts", scope, fs);

    expect(m?.cause).toBe(Cause.Outside);
    expect(m?.hint).toContain("/w/ws/repo/src/guard.ts");
  });

  test("an outside path with no match names the workspace", () => {
    const m = missingPath("/elsewhere/nothing.md", scope, fs);

    expect(m?.cause).toBe(Cause.Outside);
    expect(m?.hint).toContain("outside the workspace (/w/ws)");
  });

  test("a missing folder points to the nearest one that exists", () => {
    const m = missingPath("/w/ws/repo/plans/a/b.md", scope, fs);

    expect(m?.cause).toBe(Cause.NoDir);
    expect(m?.hint).toContain("nearest folder that does is /w/ws/repo (holds: README.md, src)");
  });

  test("a folder with nothing close lists what it holds", () => {
    const m = missingPath("/w/ws/repo/zzzzzzzz.md", scope, fs);

    expect(m?.cause).toBe(Cause.Gone);
    expect(m?.hint).toContain("holds:");
  });
});

describe("nearest", () => {
  test("matches case and one typo, not a stranger", () => {
    expect(nearest("readme.md", ["README.md"])).toBe("README.md");
    expect(nearest("gaurd.ts", ["guard.ts", "main.ts"])).toBe("guard.ts");
    expect(nearest("zzz.ts", ["guard.ts"])).toBeUndefined();
  });
});

describe("missingRead", () => {
  test("only a Read has a file_path to check", () => {
    expect(missingRead("Bash", { file_path: "/nope" }, () => scope, fs)).toBeUndefined();
    expect(missingRead("Read", {}, () => scope, fs)).toBeUndefined();
    expect(missingRead("Read", { file_path: "/w/ws/repo/nope.md" }, () => scope, fs)?.cause).toBe(Cause.Gone);
  });
});

describe("enrichCall on a failed Read", () => {
  const rec = (tool: string): ClaudeRecord => ({ kind: "claude", at: 1, event: "PostToolUseFailure", tool, id: "t" });

  test("the failure class gains the cause, never the path", () => {
    const r = rec("Read");

    enrichCall(r, { error: "File does not exist.", tool_input: { file_path: "src/guard.ts" } }, () => scope);
    expect(r.fail).toMatch(/^error: not found \(/);
    expect(JSON.stringify(r)).not.toContain("guard.ts");
  });

  test("other tools and other errors keep their plain class", () => {
    const bash = rec("Bash");
    const denied = rec("Read");

    enrichCall(bash, { error: "File does not exist.", tool_input: { file_path: "/x" } }, () => scope);
    enrichCall(denied, { error: "permission denied", tool_input: { file_path: "/x" } }, () => scope);
    expect(bash.fail).toBe("error: not found");
    expect(denied.fail).toBe("error: permission denied");
  });
});

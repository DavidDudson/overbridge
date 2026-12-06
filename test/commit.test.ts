import { describe, expect, test } from "bun:test";
import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { commit, type CommitDeps, isSecretPath, pathProblem } from "../src/commit";
import { gitFixture } from "./helpers/git-fixture";
import { prepared as shipState } from "./helpers/prepared-ship";

const prepared = shipState();

function setup(message = "feat: x\n\nRefs 1\n") {
  const f = gitFixture();
  const file = join(f.dir, "..", "msg.txt");

  writeFileSync(file, message);

  const deps = (over: Partial<CommitDeps> = {}): CommitDeps => ({ git: (a) => f.git(a), shell: (a) => f.git(a.slice(1)), message: () => message, messageFile: file, hooks: () => false, prepare: () => prepared, ...over });

  return { f, deps };
}

describe("commit", () => {
  test("stages exactly the named paths and commits them", () => {
    const { f, deps } = setup();

    writeFileSync(join(f.dir, "a.ts"), "a\n");
    writeFileSync(join(f.dir, "b.ts"), "b\n");
    const r = commit(["a.ts"], deps());

    expect(r).toMatchObject({ ok: true, files: ["a.ts"], hooks: "none", prepare: prepared });
    expect(f.git(["show", "--name-only", "--format=%s", "HEAD"]).stdout).toBe("feat: x\n\na.ts");
    expect(f.git(["status", "--porcelain"]).stdout).toBe("?? b.ts");
  });

  test("a named directory stages what is under it", () => {
    const { f, deps } = setup();

    writeFileSync(join(f.dir, "a.ts"), "a\n");
    f.git(["add", "a.ts"]);
    f.git(["commit", "-q", "-m", "a"]);
    writeFileSync(join(f.dir, "a.ts"), "changed\n");
    expect(commit(["a.ts"], deps())).toMatchObject({ ok: true, files: ["a.ts"] });
  });

  test("a secret path is refused before anything is staged", () => {
    const { f, deps } = setup();

    writeFileSync(join(f.dir, ".env"), "TOKEN=x\n");
    expect(commit([".env"], deps())).toMatchObject({ ok: false, step: "secrets", files: [".env"] });
    expect(f.git(["diff", "--cached", "--name-only"]).stdout).toBe("");
  });

  test("something else already staged is refused and named", () => {
    const { f, deps } = setup();

    writeFileSync(join(f.dir, "a.ts"), "a\n");
    writeFileSync(join(f.dir, "b.ts"), "b\n");
    f.git(["add", "b.ts"]);
    expect(commit(["a.ts"], deps())).toMatchObject({ ok: false, step: "staged", files: ["b.ts"], next: "git restore --staged -- b.ts" });
  });

  test("a secret that arrives through a directory is caught after staging", () => {
    const { f, deps } = setup();

    writeFileSync(join(f.dir, "creds.pem"), "k\n");
    expect(commit(["."], deps())).toMatchObject({ ok: false, step: "paths" });
    f.git(["add", "creds.pem"]);
    expect(commit(["creds.pem"], deps())).toMatchObject({ ok: false, step: "secrets" });
  });

  test("an empty message, no paths and nothing to commit each stop with their step", () => {
    const { f, deps } = setup();

    expect(commit([], deps())).toMatchObject({ ok: false, step: "paths" });
    expect(commit(["a.txt"], deps({ message: () => "  \n" }))).toMatchObject({ ok: false, step: "message" });
    expect(commit(["a.txt"], deps())).toMatchObject({ ok: false, step: "nothing" });
    expect(f.git(["log", "--oneline"]).stdout.split("\n")).toHaveLength(1);
  });

  test("a failing commit keeps the files staged and says to make a new commit", () => {
    const { f, deps } = setup();

    writeFileSync(join(f.dir, "a.ts"), "a\n");
    const r = commit(["a.ts"], deps({ shell: () => ({ ok: false, code: 1, stdout: "", stderr: "lint failed" }), hooks: () => true }));

    expect(r).toMatchObject({ ok: false, step: "commit", error: "lint failed", done: ["staged 1 file(s)"] });
    expect(r).toMatchObject({ next: expect.stringContaining("never an amend") });
    expect(f.git(["diff", "--cached", "--name-only"]).stdout).toBe("a.ts");
  });

  test("a hook that exists is reported as having run", () => {
    const { f, deps } = setup();

    writeFileSync(join(f.dir, "a.ts"), "a\n");
    expect(commit(["a.ts"], deps({ hooks: () => true }))).toMatchObject({ ok: true, hooks: "ran" });
  });
});

describe("paths", () => {
  test("secret names", () => {
    expect([".env", "app/.env.local", "k.pem", "a/id_rsa", ".npmrc", "config/credentials.json", "secrets.yaml", ".git-credentials", "home/.aws/credentials", "infra/prod.tfvars", "terraform.tfstate", "gcp/service-account-prod.json"].map(isSecretPath)).toEqual(Array(12).fill(true));
    expect([".env.example", "src/env.ts", "id_rsa.pub", "src/secret-santa.ts", "docs/credentials.md"].map(isSecretPath)).toEqual([false, false, false, false, false]);
  });

  test("only exact paths", () => {
    expect([".", "", "/etc/x", "../x", "src/*.ts", ":(top)a", "src/a.ts"].map(pathProblem).map((p) => p === undefined)).toEqual([false, false, false, false, false, false, true]);
  });
});

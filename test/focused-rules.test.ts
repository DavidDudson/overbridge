import { describe, expect, test } from "bun:test";
import { analyze, changes, type FileFacts, Noise, parseDiff } from "../src/focused-diff";
import { isDocsFile, isMirrorFile, mirrorKeys, modifiersOnly, renamePairs, threadedKey, type Token } from "../src/focused-rules";

const t = (text: string, kind = "normal"): Token => ({ text, kind });

/** One-hunk diff for `path` plus the facts difftastic would give: `tokens` names the changed tokens of a `-`/`+` line. */
function fixture(path: string, body: string[], tokens: (line: string) => Token[]) {
  const old = body.filter((l) => l[0] !== "+").length;
  const now = body.filter((l) => l[0] !== "-").length;
  const diff = [`diff --git a/${path} b/${path}`, "index 111..222 100644", `--- a/${path}`, `+++ b/${path}`, `@@ -1,${old} +1,${now} @@`, ...body, ""].join("\n");
  const f = { oldChanged: new Set<number>(), newChanged: new Set<number>(), oldComment: new Set<number>(), newComment: new Set<number>(), oldTokens: new Map<number, Token[]>(), newTokens: new Map<number, Token[]>() };
  let o = 0;
  let n = 0;

  for (const l of body) {
    if (l[0] !== "+") o++;

    if (l[0] !== "-") n++;

    if (l[0] === "-") {
      f.oldChanged.add(o);
      f.oldTokens.set(o, tokens(l));
    }

    if (l[0] === "+") {
      f.newChanged.add(n);
      f.newTokens.set(n, tokens(l));
    }
  }

  return { diff, facts: new Map<string, FileFacts>([[path, f]]) };
}

const kinds = (diff: string, facts: Map<string, FileFacts>) =>
  analyze(parseDiff(diff), { facts })
    .flatMap((f) => changes(f))
    .map((c) => c.noise);

describe("rules", () => {
  test("renamePairs: only names, in step, never reserved words", () => {
    expect([...renamePairs([t("count")], [t("total")])!]).toEqual([["count", "total"]]);
    expect(renamePairs([t("count")], [t("1")])).toBeUndefined();
    expect(renamePairs([t("count")], [t('"x"', "string")])).toBeUndefined();
    expect(renamePairs([t("true")], [t("false")])).toBeUndefined();
    expect(renamePairs([t("a"), t("a")], [t("b"), t("c")])).toBeUndefined();
  });

  test("modifiersOnly and threadedKey", () => {
    expect(modifiersOnly([t("export", "keyword")], [])).toBe(true);
    expect(modifiersOnly([t("export", "keyword")], [t("x")])).toBe(false);
    expect(threadedKey([], [t(","), t("target")], true)).toBe("+, target");
    expect(threadedKey([], [t(",", "delimiter")], true)).toBeUndefined();
    expect(threadedKey([], [t("target")], false)).toBeUndefined();
  });

  test("file kinds go by path conventions only", () => {
    expect(isDocsFile("docs/guide.md")).toBe(true);
    expect(isDocsFile("CLAUDE.md")).toBe(false);
    expect(isDocsFile("pkg/skills/x/SKILL.md")).toBe(false);
    expect(isDocsFile("src/a.ts")).toBe(false);
    expect(isMirrorFile("config.schema.json")).toBe(true);
    expect(isMirrorFile("app.example.yml")).toBe(true);
    expect(isMirrorFile("package.json")).toBe(false);
    expect(mirrorKeys([t('"relaxed-context"', "string"), t('"description"', "string"), t('"Lines kept once relaxed"', "string")])).toEqual(["relaxedcontext"]);
  });
});

describe("cross-block noise", () => {
  const rename = (n: number) => {
    const body = ["-const count = 1;", "+const total = 1;"];

    for (let i = 1; i < n; i++) body.push(" gap();", "-use(count);", "+use(total);");

    return fixture("a.ts", body, (l) => [l[0] === "-" ? t("count") : t("total")]);
  };

  test("a consistent rename at three places is hidden, at two it is shown", () => {
    const three = rename(3);
    const two = rename(2);

    expect(kinds(three.diff, three.facts).every((k) => k === Noise.Identifiers)).toBe(true);
    expect(changes(analyze(parseDiff(three.diff), { facts: three.facts })[0]!)[0]!.note).toBe("count→total");
    expect(kinds(two.diff, two.facts)).toEqual([undefined, undefined]);
  });

  test("a swap is not a rename: the old name stays in an added line", () => {
    const body = ["-f(a);", "+f(b);", " x();", "-f(b);", "+f(a);", " y();", "-g(a);", "+g(b);"];
    const fx = fixture("a.ts", body, (l) => [t(l.includes("(a)") ? (l[0] === "-" ? "a" : "b") : l[0] === "-" ? "b" : "a")]);

    expect(kinds(fx.diff, fx.facts).some((k) => k === Noise.Identifiers)).toBe(false);
  });

  test("removing export is hidden, and --keep modifiers shows it", () => {
    const fx = fixture("a.ts", ["-export const x = 1;", "+const x = 1;"], (l) => (l[0] === "-" ? [t("export", "keyword")] : []));

    expect(kinds(fx.diff, fx.facts)).toEqual([Noise.Modifiers]);
    expect(analyze(parseDiff(fx.diff), { facts: fx.facts, keep: new Set([Noise.Modifiers]) }).flatMap((f) => changes(f)).map((c) => c.noise)).toEqual([undefined]);
  });

  test("an argument threaded through call sites: first shown, the rest hidden", () => {
    const body = ["-a(1);", "+a(1, ctx);", " ;", "-b(2);", "+b(2, ctx);", " ;", "-c(3);", "+c(3, ctx);"];
    const fx = fixture("a.ts", body, (l) => (l[0] === "+" ? [t(","), t("ctx")] : []));

    expect(kinds(fx.diff, fx.facts)).toEqual([undefined, Noise.Threaded, Noise.Threaded]);
  });

  test("lockfiles of any manager collapse as generated", () => {
    for (const path of ["yarn.lock", "sub/Cargo.lock", "x/uv.lock", "deno.lock", "go.sum", "infra/.terraform.lock.hcl", "app/Podfile.lock", "pnpm-lock.yaml"]) {
      expect(analyze(parseDiff(fixture(path, ["-a", "+b"], () => []).diff))[0]!.noise).toBe(Noise.Generated);
    }

    expect(analyze(parseDiff(fixture("src/lock.ts", ["-a", "+b"], () => []).diff))[0]!.noise).toBeUndefined();
  });

  test("removing export is hidden, and --keep modifiers shows it", () => {
    const fx = fixture("a.ts", ["-export const x = 1;", "+const x = 1;"], (l) => (l[0] === "-" ? [t("export", "keyword")] : []));

    expect(kinds(fx.diff, fx.facts)).toEqual([Noise.Modifiers]);
    expect(analyze(parseDiff(fx.diff), { facts: fx.facts, keep: new Set([Noise.Modifiers]) }).flatMap((f) => changes(f)).map((c) => c.noise)).toEqual([undefined]);
  });

  test("an argument threaded through call sites: first shown, the rest hidden", () => {
    const body = ["-a(1);", "+a(1, ctx);", " ;", "-b(2);", "+b(2, ctx);", " ;", "-c(3);", "+c(3, ctx);"];
    const fx = fixture("a.ts", body, (l) => (l[0] === "+" ? [t(","), t("ctx")] : []));

    expect(kinds(fx.diff, fx.facts)).toEqual([undefined, Noise.Threaded, Noise.Threaded]);
  });

  test("lockfiles of any manager collapse as generated", () => {
    for (const path of ["yarn.lock", "sub/Cargo.lock", "x/uv.lock", "deno.lock", "go.sum", "infra/.terraform.lock.hcl", "app/Podfile.lock", "pnpm-lock.yaml"]) {
      expect(analyze(parseDiff(fixture(path, ["-a", "+b"], () => []).diff))[0]!.noise).toBe(Noise.Generated);
    }

    expect(analyze(parseDiff(fixture("src/lock.ts", ["-a", "+b"], () => []).diff))[0]!.noise).toBeUndefined();
  });

  test("two names renamed to one is not a rename", () => {
    const body = ["-f(a);", "+f(z);", " x();", "-f(a);", "+f(z);", " x();", "-f(a);", "+f(z);", " y();", "-g(b);", "+g(z);", " y();", "-g(b);", "+g(z);", " y();", "-g(b);", "+g(z);"];
    const fx = fixture("a.ts", body, (l) => [t(l[0] === "+" ? "z" : l.includes("(a)") ? "a" : "b")]);

    expect(kinds(fx.diff, fx.facts).some((k) => k === Noise.Identifiers)).toBe(false);
  });

  test("docs files are listed, instruction files are shown", () => {
    const d = fixture("docs/a.md", ["-old", "+new"], () => []);
    const i = fixture("CLAUDE.md", ["-old", "+new"], () => []);

    expect(analyze(parseDiff(d.diff))[0]!.noise).toBe(Noise.Docs);
    expect(analyze(parseDiff(i.diff))[0]!.noise).toBeUndefined();
  });

  test("a schema block restating a setting another changed file names is a mirror", () => {
    const code = fixture("src/cfg.ts", ["-const a = 1;", "+const relaxedContext = 3;"], (l) => (l[0] === "+" ? [t("relaxedContext")] : []));
    const schema = fixture("cfg.schema.json", ['+  "relaxed-context": { "type": "integer" }'], () => [t('"relaxed-context"', "string")]);
    const both = [code.diff, schema.diff].join("");
    const facts = new Map([...code.facts, ...schema.facts]);
    const out = analyze(parseDiff(both), { facts });

    expect(changes(out[1]!).map((c) => c.noise)).toEqual([Noise.Mirrors]);

    const alone = analyze(parseDiff(schema.diff), { facts: schema.facts });

    expect(changes(alone[0]!).map((c) => c.noise)).toEqual([undefined]);
  });

  test("a mirror needs every key named by whole token: one stray key or a substring keeps it shown", () => {
    const code = fixture("src/cfg.ts", ["-const a = 1;", "+const relaxedContext = importantPort;"], (l) => (l[0] === "+" ? [t("relaxedContext"), t("importantPort")] : []));
    const two = fixture("cfg.schema.json", ['+  "relaxed-context": 1, "unrelated-setting": 2'], () => [t('"relaxed-context"', "string"), t('"unrelated-setting"', "string")]);
    const sub = fixture("cfg2.schema.json", ['+  "port": 1'], () => [t('"port"', "string")]);

    for (const schema of [two, sub]) {
      const out = analyze(parseDiff([code.diff, schema.diff].join("")), { facts: new Map([...code.facts, ...schema.facts]) });

      expect(changes(out[1]!).map((c) => c.noise)).toEqual([undefined]);
    }
  });

  test("requirements.txt and agent instruction files are never docs", () => {
    for (const path of ["requirements.txt", "notes.txt", ".github/copilot-instructions.md", "x.instructions.md", "CLAUDE.local.md", ".claude/commands/a.md"]) {
      expect(isDocsFile(path)).toBe(false);
    }

    expect(isMirrorFile("db/schema.json")).toBe(false);
  });
});

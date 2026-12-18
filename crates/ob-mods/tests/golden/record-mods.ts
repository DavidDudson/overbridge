/**
 * Records `cases.json` from the TypeScript `src/mods.ts` and `src/upgrade.ts`: `bun crates/ob-mods/tests/golden/record-mods.ts crates/ob-mods/tests/golden/cases.json`.
 * Each case is a folder tree, scripted `git`, `claude` and `pnpm` answers and an argument list; the file holds what the TypeScript printed,
 * ran and changed. The Rust test replays them. The deleted TypeScript is recoverable from git history (the commit before the port).
 */

import { mkdtempSync, mkdirSync, writeFileSync, readFileSync, readdirSync, lstatSync, readlinkSync, realpathSync, symlinkSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, dirname, relative } from "node:path";
const SRC = join(import.meta.dir, "..", "..", "..", "..", "src");
const mods = await import(SRC + "/mods");
const up = await import(SRC + "/upgrade");
const { OverbridgeError } = await import(SRC + "/util");

const FIXED = Date.UTC(2026, 0, 2, 3, 4, 5, 678);
const RealDate = Date;
class FixedDate extends RealDate { constructor(...a: any[]) { if (a.length) super(...(a as [any])); else super(FIXED); } static now() { return FIXED; } }
(globalThis as any).Date = FixedDate;

type Rule = { contains: string; ok?: boolean; stdout?: string; stderr?: string; once?: boolean; writes?: Record<string, string> };
type Case = { name: string; kind: "mods" | "upgrade"; argv: string[]; files?: Record<string, string>; links?: Record<string, string>; rules?: Rule[]; bundledEnabled?: boolean; underClaude?: boolean; };

function snapshot(dir: string): Record<string, string> {
  const out: Record<string, string> = {};
  const walk = (d: string) => {
    for (const name of readdirSync(d).sort()) {
      const p = join(d, name);
      const st = lstatSync(p);
      const rel = relative(dir, p);
      if (st.isSymbolicLink()) out[rel] = "-> " + readlinkSync(p);
      else if (st.isDirectory()) { out[rel + "/"] = ""; walk(p); }
      else out[rel] = readFileSync(p, "utf8");
    }
  };
  walk(dir);
  return out;
}

const J = (o: unknown) => JSON.stringify(o, null, 2) + "\n";
const plugin = (name: string, version?: string) => J({ name, ...(version ? { version } : {}) });
const market = (name: string, plugins: [string, string][]) => J({ name, owner: { name: "overbridge" }, description: "d", plugins: plugins.map(([n, s]) => ({ name: n, source: s })) });

function run(orig: Case) {
  const base = realpathSync(mkdtempSync(join(tmpdir(), "mods-gold-")));
  const c: Case = JSON.parse(JSON.stringify(orig).split("{dir}").join(base));
  const sub = (s: string) => s.split("{dir}").join(base);
  const un = (s: string) => s.split(base).join("{dir}");
  const put = (rel: string, text: string) => { const p = join(base, rel); mkdirSync(dirname(p), { recursive: true }); writeFileSync(p, text); };
  mkdirSync(join(base, "root"), { recursive: true });
  for (const [rel, text] of Object.entries(c.files ?? {})) put(rel, text);
  for (const [rel, target] of Object.entries(c.links ?? {})) { mkdirSync(dirname(join(base, rel)), { recursive: true }); symlinkSync(sub(target), join(base, rel)); }
  const before = snapshot(base);
  const rules = (c.rules ?? []).map((r) => ({ ...r, used: false }));
  const ran: string[] = [];
  const out: string[] = [];
  const runner = (cmd: string[]) => {
    let joined = un(cmd.join(" "));
    joined = joined.replace(/^BUN \S+\/src\/cli\.ts/, "CLI");
    ran.push(joined);
    const rule = rules.find((r) => !r.used && joined.includes(un(r.contains)));
    if (rule) {
      if (rule.once) rule.used = true;
      for (const [rel, text] of Object.entries(rule.writes ?? {})) put(sub(rel).slice(base.length + 1), text);
    }
    return { ok: rule?.ok ?? true, code: (rule?.ok ?? true) ? 0 : 1, stdout: rule?.stdout ?? "", stderr: rule?.stderr ?? "" };
  };
  const dir = join(base, "mods");
  const bundled = join(base, "pkg", "mods");
  const deps = { dir, bundled, bundledEnabled: c.bundledEnabled ?? true, run: runner as any, out: (l: string) => void out.push(un(l)) };
  let code = 0;
  let err: string | null = null;
  try {
        if (c.kind === "mods") {
      const name = c.argv.includes("--name") ? c.argv[c.argv.indexOf("--name") + 1] : undefined;
      const pos = c.argv.filter((a, i) => a !== "--name" && c.argv[i - 1] !== "--name");
      const [s = "ls", a] = pos;
      if (s !== "ls" && c.underClaude) throw new OverbridgeError(mods.agentModsRefusal({ CLAUDECODE: "1" }, [])!);
      if (s === "install") mods.installMod(a, name, deps);
      else if (s === "update") code = mods.updateMods(a, deps) ? 1 : 0;
      else if (s === "rm") mods.removeMod(a, deps);
      else if (s === "ls") { const hint = mods.listMods(dir).length ? [] : ["no mods installed in " + dir]; out.push(un([...hint, ...mods.listModLines(deps)].join("\n"))); }
    } else {
      code = up.upgrade(c.argv[0], {
        run: runner as any, out: deps.out, modsDir: dir, root: join(base, "root"), rootConfig: join(base, "root", "config.yml"), bun: "BUN",
        bundledEnabled: c.bundledEnabled ?? true,
        modsRefusal: c.underClaude ? mods.agentModsRefusal({ CLAUDECODE: "1" }, []) : undefined,
        running: join(base, "running"),
      });
    }
  } catch (e) { err = un(e instanceof Error ? e.message : String(e)); code = 1; }
  const after = snapshot(base);
  const changed: Record<string, string | null> = {};
  for (const [k, v] of Object.entries(after)) if (before[k] !== v) changed[k] = un(v);
  for (const k of Object.keys(before)) if (!(k in after)) changed[k] = null;
  rmSync(base, { recursive: true, force: true });
  return { name: orig.name, kind: orig.kind, argv: orig.argv, files: orig.files ?? {}, links: orig.links ?? {}, rules: orig.rules ?? [], bundledEnabled: orig.bundledEnabled ?? true, underClaude: orig.underClaude ?? false, code, out, err, ran, changed };
}

const M = "mods";
const cases: Case[] = [];
const add = (c: Case) => void cases.push(c);
const modFiles = (folder: string, name: string, version?: string, extra: Record<string, string> = {}) => ({ [M + "/" + folder + "/.claude-plugin/plugin.json"]: plugin(name, version), ...extra });
const cloneRule = (folder: string, name: string, version = "1.0.0"): Rule => ({ contains: "git clone", writes: { ["{dir}/mods/" + folder + "/.claude-plugin/plugin.json"]: plugin(name, version), ["{dir}/mods/" + folder + "/.git/HEAD"]: "ref" } });

// install
add({ name: "install-git", kind: "mods", argv: ["install", "https://example.com/o/cool-mod.git"], rules: [cloneRule("cool-mod", "cool")] });
add({ name: "install-git-named", kind: "mods", argv: ["install", "git@example.com:o/x.git", "--name", "mine"], rules: [cloneRule("mine", "mine-plugin")] });
add({ name: "install-clone-fails", kind: "mods", argv: ["install", "https://example.com/o/bad.git"], rules: [{ contains: "git clone", ok: false, stderr: "fatal: repository not found" }] });
add({ name: "install-link", kind: "mods", argv: ["install", "{dir}/src-mod"], files: { "src-mod/.claude-plugin/plugin.json": plugin("linked", "0.2.0") } });
add({ name: "install-missing-path", kind: "mods", argv: ["install", "{dir}/nope"] });
add({ name: "install-bad-name", kind: "mods", argv: ["install", "https://example.com/o/mod.git", "--name", "-bad"] });
add({ name: "install-already", kind: "mods", argv: ["install", "https://example.com/o/cool.git"], files: modFiles("cool", "cool", "1.0.0") });
add({ name: "install-no-manifest-name", kind: "mods", argv: ["install", "{dir}/plain"], files: { "plain/readme.md": "x" } });
add({ name: "install-validate-rejects", kind: "mods", argv: ["install", "{dir}/src-mod"], files: { "src-mod/.claude-plugin/plugin.json": plugin("linked") }, rules: [{ contains: "claude plugin validate", ok: false, stderr: "bad hooks", stdout: "oops" }] });
add({ name: "install-plugin-name-clash", kind: "mods", argv: ["install", "{dir}/src-mod"], files: { "src-mod/.claude-plugin/plugin.json": plugin("same"), ...modFiles("old", "same", "1.0.0") } });
add({ name: "install-under-claude", kind: "mods", argv: ["install", "{dir}/src-mod"], underClaude: true });
// update
add({ name: "update-none", kind: "mods", argv: ["update"] });
add({ name: "update-unknown-name", kind: "mods", argv: ["update", "ghost"], files: modFiles("a", "a") });
const gitFiles = (folder: string, name: string, version = "1.0.0") => modFiles(folder, name, version, { [M + "/" + folder + "/.git/HEAD"]: "ref" });
add({ name: "update-pulled", kind: "mods", argv: ["update"], files: gitFiles("a", "a"), rules: [{ contains: "rev-parse", stdout: "abc123" }, { contains: "git pull", stdout: "Updating\nFast-forward\n 1 file changed" }] });
add({ name: "update-pull-fails", kind: "mods", argv: ["update", "a"], files: gitFiles("a", "a"), rules: [{ contains: "rev-parse", stdout: "abc123" }, { contains: "git pull", ok: false, stderr: "fatal: not ff" }] });
add({ name: "update-check-fails-reset", kind: "mods", argv: ["update"], files: gitFiles("a", "a"), rules: [{ contains: "rev-parse", stdout: "abc123", once: true }, { contains: "git pull", stdout: "ok" }, { contains: "claude plugin validate", ok: false, stderr: "broken" }, { contains: "rev-parse", stdout: "def456" }] });
add({ name: "update-check-fails-reset-fails", kind: "mods", argv: ["update"], files: gitFiles("a", "a"), rules: [{ contains: "rev-parse", stdout: "abc123", once: true }, { contains: "git pull", stdout: "ok" }, { contains: "claude plugin validate", ok: false, stderr: "broken" }, { contains: "rev-parse", stdout: "def456" }, { contains: "git reset", ok: false, stderr: "conflict" }] });
add({ name: "update-check-fails-not-moved", kind: "mods", argv: ["update"], files: gitFiles("a", "a"), rules: [{ contains: "claude plugin validate", ok: false, stderr: "broken" }, { contains: "rev-parse", stdout: "abc123" }] });
add({ name: "update-link-and-folder", kind: "mods", argv: ["update"], files: { ...modFiles("plain", "plain"), "src/.claude-plugin/plugin.json": plugin("lk") }, links: { "mods/lk": "{dir}/src" } });
add({ name: "update-folder-no-name", kind: "mods", argv: ["update"], files: { "mods/odd/readme": "x" } });
// ls
add({ name: "ls-empty", kind: "mods", argv: ["ls"] });
add({ name: "ls-default-word", kind: "mods", argv: [], files: gitFiles("a", "a", "1.2.3"), rules: [{ contains: "remote get-url", stdout: "https://example.com/a.git" }] });
add({ name: "ls-mixed", kind: "mods", argv: ["ls"], files: { ...gitFiles("a", "a", "1.0.0"), ...modFiles("b", "b"), "src/.claude-plugin/plugin.json": plugin("lk", "2.0.0"), "mods/.claude-plugin/marketplace.json": market("overbridge-mods", [["a", "./a"], ["lk", "./lk"]]) }, links: { "mods/lk": "{dir}/src" }, rules: [{ contains: "remote get-url", ok: false }] });
add({ name: "ls-invalid", kind: "mods", argv: ["ls"], files: { ...modFiles("a", "a"), "mods/.claude-plugin/marketplace.json": market("overbridge-mods", [["a", "./a"]]) }, rules: [{ contains: "claude plugin validate", ok: false, stderr: "first line\nsecond" }] });
const bundledFiles = { "pkg/mods/.claude-plugin/marketplace.json": market("overbridge-bundled-mods", [["bm", "./bm"], ["other", "./other"]]), "pkg/mods/bm/.claude-plugin/plugin.json": plugin("bm", "1.0.0"), "pkg/mods/other/.claude-plugin/plugin.json": plugin("other", "0.1.0"), "pkg/mods/unlisted/.claude-plugin/plugin.json": plugin("unlisted") };
add({ name: "ls-bundled", kind: "mods", argv: ["ls"], files: { ...bundledFiles, ...modFiles("mine", "other", "9.0.0"), "mods/.claude-plugin/marketplace.json": market("overbridge-mods", [["other", "./mine"]]) } });
add({ name: "ls-bundled-off", kind: "mods", argv: ["ls"], bundledEnabled: false, files: bundledFiles });
add({ name: "ls-bundled-empty-marketplace", kind: "mods", argv: ["ls"], files: { "pkg/mods/.claude-plugin/marketplace.json": "{}" } });
// rm
add({ name: "rm-folder", kind: "mods", argv: ["rm", "a"], files: { ...modFiles("a", "a"), ...modFiles("b", "b"), "mods/.claude-plugin/marketplace.json": market("overbridge-mods", [["a", "./a"], ["b", "./b"]]) } });
add({ name: "rm-link", kind: "mods", argv: ["rm", "lk"], files: { "src/.claude-plugin/plugin.json": plugin("lk") }, links: { "mods/lk": "{dir}/src" } });
add({ name: "rm-missing", kind: "mods", argv: ["rm", "ghost"] });
add({ name: "rm-bad-name", kind: "mods", argv: ["rm", "../x"] });

// upgrade
const PK = "@daviddudson/overbridge";
const pkgFiles = (root: string, version: string, plugins: string[] = ["overbridge-plugin"], mk = "overbridge") => ({ [root + "/package.json"]: J({ name: PK, version }), [root + "/.claude-plugin/marketplace.json"]: market(mk, plugins.map((p) => [p, "./" + p] as [string, string])) });
const g = "g/" + PK;
const pnpmRoot: Rule = { contains: "pnpm root -g", stdout: "{dir}/g" };
const newPkg = (version: string) => ({ contains: "pnpm add -g", writes: pkgFiles("{dir}/" + g, version) as Record<string, string> });
add({ name: "upgrade-bad-version", kind: "upgrade", argv: ["nope"], rules: [pnpmRoot] });
add({ name: "upgrade-registry-unreachable", kind: "upgrade", argv: [], rules: [pnpmRoot, { contains: "pnpm view", ok: false, stderr: "ERR_PNPM_META_FETCH_FAIL ETIMEDOUT" }] });
add({ name: "upgrade-view-garbage", kind: "upgrade", argv: [], rules: [pnpmRoot, { contains: "pnpm view", stdout: "not a version" }] });
add({ name: "upgrade-latest-adds-marketplace", kind: "upgrade", argv: [], rules: [pnpmRoot, { contains: "pnpm view", stdout: "1.4.0" }, newPkg("1.4.0"), { contains: "marketplace list", stdout: "[]" }, { contains: "plugin update", stdout: "Updated\nplugin overbridge-plugin updated" }, { contains: "mods ls", stdout: "no mods" }, { contains: "config check", stdout: "config ok" }] });
add({ name: "upgrade-already-installed-keep", kind: "upgrade", argv: ["v1.4.0"], files: pkgFiles(g, "1.4.0"), rules: [pnpmRoot, { contains: "marketplace list", stdout: JSON.stringify([{ name: "overbridge", source: "directory", path: "{dir}/" + g }]) }, { contains: "plugin install", ok: false, stderr: "already installed" }, { contains: "plugin update", stdout: "" }] });
add({ name: "upgrade-replaces-marketplace", kind: "upgrade", argv: ["1.5.0"], files: pkgFiles(g, "1.4.0"), rules: [pnpmRoot, { contains: "pnpm add -g", writes: pkgFiles("{dir}/g/@daviddudson/overbridge", "1.5.0") as Record<string, string> }, { contains: "marketplace list", stdout: JSON.stringify([{ name: "overbridge", source: "github", repo: "o/old" }]) }] });
add({ name: "upgrade-add-fails-restores", kind: "upgrade", argv: ["1.5.0"], files: pkgFiles(g, "1.4.0"), rules: [pnpmRoot, { contains: "pnpm add -g", writes: pkgFiles("{dir}/g/@daviddudson/overbridge", "1.5.0") as Record<string, string> }, { contains: "marketplace list", stdout: JSON.stringify([{ name: "overbridge", source: "github", repo: "o/old" }]) }, { contains: "marketplace add {dir}/g", ok: false, stderr: "nope" }] });
add({ name: "upgrade-plugin-install-fails", kind: "upgrade", argv: ["1.5.0"], files: pkgFiles(g, "1.4.0"), rules: [pnpmRoot, { contains: "pnpm add -g", writes: pkgFiles("{dir}/g/@daviddudson/overbridge", "1.5.0") as Record<string, string> }, { contains: "marketplace list", stdout: "[]" }, { contains: "plugin install", ok: false, stderr: "e1" }, { contains: "plugin update", ok: false, stderr: "e2" }] });
add({ name: "upgrade-pnpm-add-fails", kind: "upgrade", argv: ["1.5.0"], files: pkgFiles(g, "1.4.0"), rules: [pnpmRoot, { contains: "pnpm add -g", ok: false, stderr: "ECONNREFUSED 1.2.3.4" }] });
add({ name: "upgrade-reports-no-install", kind: "upgrade", argv: ["1.5.0"], rules: [pnpmRoot] });
add({ name: "upgrade-two-installs-warns", kind: "upgrade", argv: ["1.5.0"], files: { ...pkgFiles("g/other/node_modules/" + PK, "1.2.0"), ...pkgFiles(g, "1.4.0") }, rules: [pnpmRoot, { contains: "pnpm add -g", writes: pkgFiles("{dir}/g/@daviddudson/overbridge", "1.5.0") as Record<string, string> }, { contains: "marketplace list", stdout: "[]" }] });
add({ name: "upgrade-no-marketplace-file", kind: "upgrade", argv: ["1.5.0"], rules: [pnpmRoot, { contains: "pnpm add -g", writes: { ["{dir}/g/@daviddudson/overbridge/package.json"]: J({ version: "1.5.0" }) } }] });
const shadowPkg = { ...pkgFiles(g, "1.4.0"), [g + "/mods/.claude-plugin/marketplace.json"]: market("overbridge-bundled-mods", [["bm", "./bm"]]), [g + "/mods/bm/.claude-plugin/plugin.json"]: plugin("bm", "1.0.0") };
const userShadow = (version?: string) => ({ ...modFiles("mine", "bm", version), "mods/.claude-plugin/marketplace.json": market("overbridge-mods", [["bm", "./mine"]]) });
const shadowRules: Rule[] = [pnpmRoot, { contains: "marketplace list", stdout: "[]" }];
add({ name: "upgrade-shadow-stale", kind: "upgrade", argv: ["1.4.0"], files: { ...shadowPkg, ...userShadow("0.5.0") }, rules: shadowRules });
add({ name: "upgrade-shadow-newer", kind: "upgrade", argv: ["1.4.0"], files: { ...shadowPkg, ...userShadow("2.0.0") }, rules: shadowRules });
add({ name: "upgrade-shadow-dead", kind: "upgrade", argv: ["1.4.0"], files: { ...shadowPkg, "mods/.claude-plugin/marketplace.json": market("overbridge-mods", [["bm", "./gone"]]) }, rules: shadowRules });
add({ name: "upgrade-shadow-link", kind: "upgrade", argv: ["1.4.0"], files: { ...shadowPkg, "src/.claude-plugin/plugin.json": plugin("bm", "0.1.0"), "mods/.claude-plugin/marketplace.json": market("overbridge-mods", [["bm", "./lk"]]) }, links: { "mods/lk": "{dir}/src" }, rules: shadowRules });
add({ name: "upgrade-shadow-bundled-off", kind: "upgrade", argv: ["1.4.0"], bundledEnabled: false, files: { ...shadowPkg, ...userShadow("0.5.0") }, rules: shadowRules });
add({ name: "upgrade-shadow-under-claude", kind: "upgrade", argv: ["1.4.0"], underClaude: true, files: { ...shadowPkg, ...userShadow("0.5.0") }, rules: shadowRules });
add({ name: "upgrade-checks-fail", kind: "upgrade", argv: ["1.4.0"], files: pkgFiles(g, "1.4.0"), rules: [pnpmRoot, { contains: "marketplace list", stdout: "[]" }, { contains: "mods ls", ok: false, stderr: "bad mod" }, { contains: "config check", ok: false, stdout: "bad key" }] });
add({ name: "upgrade-running-elsewhere", kind: "upgrade", argv: ["1.4.0"], files: pkgFiles(g, "1.4.0"), rules: [pnpmRoot, { contains: "marketplace list", stdout: "[]" }] });

const recorded = cases.map(run);
writeFileSync(process.argv[2] ?? "cases.json", JSON.stringify({ now: FIXED, cases: recorded }, null, 2) + "\n");
console.log(recorded.length, "cases");

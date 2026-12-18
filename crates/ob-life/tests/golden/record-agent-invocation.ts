// Records agent-invocation.json from the TypeScript (`bun crates/ob-life/tests/golden/record-agent-invocation.ts` from the repo root, at a commit
// that still has `firstLaunch` in src/commands.ts): each case of agent-invocation-cases.json is built in a fresh root and `firstLaunch` runs over it
// in a child process of its own, since the root is read from the environment. The golden keeps the world, the spawn spec, what the launch wrote and
// what it printed on stderr, with the root and the package folder replaced by @ROOT@ and @PKG@.
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";

const here = import.meta.dir;
const pkg = realpathSync(join(here, "../../../.."));

interface World {
  config?: string;
  workspaces: Record<string, Record<string, unknown>>;
  files?: Record<string, string>;
  git?: string[];
  hooks?: Record<string, string>;
  transcripts?: string[];
}
interface Case {
  ws: string;
  world: World;
  extra?: string[];
  env?: Record<string, string>;
}

/** What a launch leaves that the golden keeps, relative to the root. */
const KEPT = [".overbridge/plugins.settings.json", ".overbridge/agent/w1.shell", "claude-config/.claude.json", "agy-settings.json"];

function launchEnv(root: string, extra: Record<string, string> = {}): Record<string, string> {
  return {
    PATH: process.env.PATH ?? "",
    HOME: join(root, "home"),
    XDG_CACHE_HOME: join(root, "cache"),
    CLAUDE_CONFIG_DIR: join(root, "claude-config"),
    OVERBRIDGE_AGY_SETTINGS: join(root, "agy-settings.json"),
    OVERBRIDGE_ROOT: root,
    OVERBRIDGE_HOOK_BIN: "/opt/ob-hook",
    OVERBRIDGE_OB: "/opt/ob",
    OVERBRIDGE_PACKAGE: pkg,
    OVERBRIDGE_SELF: "/usr/bin/ob",
    GIT_CONFIG_GLOBAL: "/dev/null",
    GIT_CONFIG_NOSYSTEM: "1",
    ...extra,
  };
}

function build(root: string, world: World) {
  for (const dir of ["home", "claude-config", ".overbridge"]) mkdirSync(join(root, dir), { recursive: true });
  writeFileSync(join(root, ".overbridge/state.json"), JSON.stringify({ version: 1, workspaces: world.workspaces }, null, 2) + "\n");

  if (world.config !== undefined) writeFileSync(join(root, "config.yml"), world.config);

  for (const [ws, record] of Object.entries(world.workspaces)) {
    for (const repo of Object.keys((record.repos ?? {}) as object)) mkdirSync(join(root, ws, repo), { recursive: true });
    mkdirSync(join(root, ws), { recursive: true });
  }

  for (const [path, text] of Object.entries(world.files ?? {})) {
    mkdirSync(dirname(join(root, path)), { recursive: true });
    writeFileSync(join(root, path), text);
  }

  for (const path of world.git ?? []) Bun.spawnSync({ cmd: ["git", "init", "-q", join(root, path)], env: launchEnv(root) });

  for (const [path, text] of Object.entries(world.hooks ?? {})) {
    const file = join(root, path, ".git/hooks/pre-commit");
    writeFileSync(file, text);
    chmodSync(file, 0o755);
  }

  for (const path of world.transcripts ?? []) {
    const folder = join(root, "claude-config/projects", join(root, path).replace(/[^a-zA-Z0-9]/g, "-"));
    mkdirSync(folder, { recursive: true });
    writeFileSync(join(folder, "s.jsonl"), "{}\n");
  }
}

function listing(dir: string): string[] {
  return existsSync(dir) ? readdirSync(dir).sort() : [];
}

/** The child: one launch, printed as JSON. */
async function launch(ws: string, extra: string[]) {
  const { firstLaunch } = await import("../../../../src/commands");
  const { spawnSpecOf } = await import("../../../../src/spawn-spec");

  try {
    console.log(JSON.stringify({ spec: spawnSpecOf(firstLaunch(ws, extra)) }));
  } catch (e) {
    console.log(JSON.stringify({ error: (e as Error).message }));
  }
}

if (process.argv[2] === "--launch") {
  await launch(process.argv[3]!, JSON.parse(process.argv[4]!));
  process.exit(0);
}

const cases = JSON.parse(readFileSync(join(here, "agent-invocation-cases.json"), "utf8")) as Record<string, Case>;
const golden: Record<string, unknown> = {};

for (const [name, one] of Object.entries(cases)) {
  const root = realpathSync(mkdtempSync(join(tmpdir(), "ob-launch-")));
  build(root, one.world);
  const ran = Bun.spawnSync({ cmd: ["bun", join(here, "record-agent-invocation.ts"), "--launch", one.ws, JSON.stringify(one.extra ?? [])], env: launchEnv(root, one.env), stdout: "pipe", stderr: "pipe" });
  const out = JSON.parse(ran.stdout.toString());
  const files: Record<string, string> = {};

  for (const file of KEPT) if (existsSync(join(root, file))) files[file] = readFileSync(join(root, file), "utf8");
  const redact = (text: string) => text.replaceAll(root, "@ROOT@").replaceAll(pkg, "@PKG@");
  golden[name] = JSON.parse(
    redact(JSON.stringify({ ...one, ...out, files, hooks: listing(join(root, ".overbridge/tmp", one.ws, "git-hooks")), stderr: ran.stderr.toString().trim() })),
  );
  rmSync(root, { recursive: true, force: true });
}

writeFileSync(join(here, "agent-invocation.json"), JSON.stringify(golden, null, 2) + "\n");

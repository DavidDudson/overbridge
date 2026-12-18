// Records claude.json from the TypeScript (`bun crates/ob-life/tests/golden/record-claude.ts` from the repo root, at a commit that still has
// `firstSessionArgs` and `orchestrationArgs` in src/commands.ts): each case of claude-cases.json runs in a fresh root in a child process of its
// own, since the root is read from the environment. The golden keeps the first session's args, the orchestrator's argv, the settings file the tab's
// Claude loads and the Code Mode env the loop adds, with the root and the package folder replaced by @ROOT@ and @PKG@.
import { existsSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const here = import.meta.dir;
const pkg = realpathSync(join(here, "../../../.."));

interface Case {
  tab: string;
  extra: string[];
  config?: string;
}

function launchEnv(root: string): Record<string, string> {
  return {
    PATH: process.env.PATH ?? "",
    HOME: join(root, "home"),
    XDG_CACHE_HOME: join(root, "cache"),
    CLAUDE_CONFIG_DIR: join(root, "claude-config"),
    OVERBRIDGE_ROOT: root,
    OVERBRIDGE_HOOK_BIN: "/opt/ob-hook",
    OVERBRIDGE_OB: "/opt/ob",
    OVERBRIDGE_PACKAGE: pkg,
    OVERBRIDGE_SELF: "/usr/bin/ob",
  };
}

/** The child: one case, printed as JSON. */
async function launch(tab: string, extra: string[]) {
  const { firstSessionArgs, orchestrationArgs } = await import("../../../../src/commands");
  const { scaffoldOrchestration } = await import("../../../../src/scaffold");
  const { codeModeDefault, CODE_MODE_ENV } = await import("../../../../src/agent-launch");
  const { loadRootLayers } = await import("../../../../src/project-config");
  const { AgentKind } = await import("../../../../src/agent-kind");

  try {
    // the loop reads the root config's Code Mode first, so a root config that does not load stops it before anything is written
    const fromRoot = loadRootLayers().agentLaunch[AgentKind.Claude]?.env[CODE_MODE_ENV];
    const first = firstSessionArgs({ tab }, extra);
    const settings = scaffoldOrchestration(tab);
    const env = { ...codeModeDefault(), ...(fromRoot === undefined ? {} : { [CODE_MODE_ENV]: fromRoot }) };

    console.log(JSON.stringify({ first, argv: orchestrationArgs(settings, first), settings: readFileSync(settings, "utf8"), env }));
  } catch (e) {
    console.log(JSON.stringify({ error: (e as Error).message }));
  }
}

if (process.argv[2] === "--launch") {
  await launch(process.argv[3]!, JSON.parse(process.argv[4]!));
  process.exit(0);
}

const cases = JSON.parse(readFileSync(join(here, "claude-cases.json"), "utf8")) as Record<string, Case>;
const golden: Record<string, unknown> = {};

for (const [name, one] of Object.entries(cases)) {
  const root = realpathSync(mkdtempSync(join(tmpdir(), "ob-claude-")));

  for (const dir of ["home", "claude-config", ".overbridge"]) mkdirSync(join(root, dir), { recursive: true });
  writeFileSync(join(root, ".overbridge/state.json"), JSON.stringify({ version: 1, workspaces: {} }, null, 2) + "\n");

  if (one.config !== undefined) writeFileSync(join(root, "config.yml"), one.config);
  const ran = Bun.spawnSync({ cmd: ["bun", join(here, "record-claude.ts"), "--launch", one.tab, JSON.stringify(one.extra)], env: launchEnv(root), stdout: "pipe", stderr: "pipe" });
  const out = JSON.parse(ran.stdout.toString());
  const redact = (text: string) => text.replaceAll(root, "@ROOT@").replaceAll(pkg, "@PKG@");

  golden[name] = JSON.parse(redact(JSON.stringify({ ...one, ...out, stderr: ran.stderr.toString().trim(), planned: existsSync(join(root, ".overbridge/orchestration/plans")) })));
  rmSync(root, { recursive: true, force: true });
}

writeFileSync(join(here, "claude.json"), JSON.stringify(golden, null, 2) + "\n");

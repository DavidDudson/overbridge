import { existsSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { HELD_ENV } from "../src/check-tickets";
import { ISOLATED_ENV } from "./helpers/isolation";

/** Variables a workspace, the check queue or a multiplexer sets that would point a test at real state. */
const INHERITED = ["OVERBRIDGE_NAME", "OVERBRIDGE_SELF", "OVERBRIDGE_TAB", "OVERBRIDGE_MUX", HELD_ENV, "TMUX", "TMUX_PANE"];

const tempDir = (prefix: string) => mkdtempSync(join(tmpdir(), `overbridge-${prefix}-`));

const root = tempDir("root");
const claudeConfig = tempDir("claude-config");
const agyConfig = tempDir("agy-config");
const cacheHome = tempDir("cache");

/** The `ob` the config readers run: the one the caller names, else the newest build under target/. */
const named = ["OVERBRIDGE_OB", "OVERBRIDGE_E2E_BIN"].map((name) => process.env[name]).find(Boolean);
const built = ["release", "debug"].map((profile) => resolve(import.meta.dir, "..", "target", profile, "ob")).find((path) => existsSync(path));
const obBinary = named ?? built;

const obEnv = Object.fromEntries(obBinary === undefined ? [] : [["OVERBRIDGE_OB", obBinary]]);

// Bun builds a child's environment from the one it started with and ignores later `process.env` edits,
// so the isolated values have to be in place before `bun test` starts for spawned CLIs to see them.
const env = {
  ...obEnv,
  ...Object.fromEntries(Object.entries(process.env).filter(([key]) => !INHERITED.includes(key))),
  OVERBRIDGE_ROOT: root,
  CLAUDE_CONFIG_DIR: claudeConfig,
  OVERBRIDGE_AGY_SETTINGS: join(agyConfig, "settings.json"),
  // the repo list and dev-shell caches live under it, so a test must not read or write the user's real ones
  XDG_CACHE_HOME: cacheHome,
  // a hook a test spawns would otherwise count the shells of the Claude session running the suite as its background tasks
  OVERBRIDGE_BG_SESSION: "parent",
  // Outside a session `defaultMux` targets `sessionName()`, which is the live session by default.
  OVERBRIDGE_SESSION: `overbridge-test-${process.pid}`,
  // a fake multiplexer never starts an agent, so waiting for one would only time out
  OVERBRIDGE_NO_AGENT_CHECK: "1",
  [ISOLATED_ENV]: "1",
};

// Ctrl-C reaches the child through the terminal; outliving it lets `finally` remove the temp dirs.
["SIGINT", "SIGTERM"].forEach((signal) => process.on(signal, () => undefined));

try {
  const run = Bun.spawnSync({ cmd: [process.execPath, "test", ...Bun.argv.slice(2)], env, stdin: "inherit", stdout: "inherit", stderr: "inherit" });

  process.exitCode = run.exitCode ?? 1;
} finally {
  [root, claudeConfig, agyConfig, cacheHome].forEach((dir) => rmSync(dir, { recursive: true, force: true }));
}

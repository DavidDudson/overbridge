import { guiEnabled, guiTheme } from "./config";

type GuiLaunch = { kind: "disabled" } | { kind: "missing" } | { kind: "run"; bin: string };

/** What `overbridge gui` does: nothing while `[gui] enabled` is off, else run `OVERBRIDGE_GUI_BIN` or `ob-gui` from PATH. */
export function resolveGui(enabled: boolean, env: Record<string, string | undefined>, which: (name: string) => string | null): GuiLaunch {
  if (!enabled) return { kind: "disabled" };
  const bin = env.OVERBRIDGE_GUI_BIN || which("ob-gui");

  return bin ? { kind: "run", bin } : { kind: "missing" };
}

const GUI_DISABLED = "the GUI is off: set [gui] enabled = true in repos.toml (tmux stays the default)";
const GUI_MISSING = "ob-gui is not installed: put it on PATH or set OVERBRIDGE_GUI_BIN";

/** `overbridge gui [args]`: opens the window and returns its exit code. */
export async function guiCommand(args: string[]): Promise<number> {
  const launch = resolveGui(guiEnabled(), process.env, (name) => Bun.which(name));

  if (launch.kind === "disabled") {
    console.error(GUI_DISABLED);

    return 1;
  }

  if (launch.kind === "missing") {
    console.error(GUI_MISSING);

    return 1;
  }

  // a window stays open as long as the user keeps it, so it has no time limit
  const theme = guiTheme();
  const env = theme === undefined ? process.env : { ...process.env, OB_GUI_THEME: theme };
  const child = Bun.spawn({ cmd: [launch.bin, ...args], env, stdin: "inherit", stdout: "inherit", stderr: "inherit" });

  return await child.exited;
}

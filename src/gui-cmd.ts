import { guiDefault, guiEnabled, guiTheme } from "./config";
import { root } from "./paths";
import { socketPath } from "./server-net";

type GuiLaunch = { kind: "disabled" } | { kind: "missing" } | { kind: "run"; bin: string };

/** What `overbridge gui` does: nothing while `[gui] enabled` is off, else run `OVERBRIDGE_GUI_BIN` or `ob-gui` from PATH. */
export function resolveGui(enabled: boolean, env: Record<string, string | undefined>, which: (name: string) => string | null): GuiLaunch {
  if (!enabled) return { kind: "disabled" };
  const bin = env.OVERBRIDGE_GUI_BIN || which("ob-gui");

  return bin ? { kind: "run", bin } : { kind: "missing" };
}

/** What a bare `overbridge up` does: the GUI only when it is the default and can run; `fallback` is tmux with a reason. */
export function chooseUp(defaultOn: boolean, launch: GuiLaunch): "tmux" | "gui" | "fallback" {
  if (!defaultOn) return "tmux";

  return launch.kind === "run" ? "gui" : "fallback";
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
  // the socket and root let the top pane read the server's views; unset, the pane says there is no server
  const base = { ...process.env, OB_GUI_SOCKET: socketPath(), OB_GUI_ROOT: root() };
  const env = theme === undefined ? base : { ...base, OB_GUI_THEME: theme };

  const child = Bun.spawn({ cmd: [launch.bin, ...args], env, stdin: "inherit", stdout: "inherit", stderr: "inherit" });

  return await child.exited;
}

/** `overbridge up` with no name: the window when `[gui] default` says so, else undefined and the caller starts tmux. */
export async function upInGui(): Promise<number | undefined> {
  const launch = resolveGui(guiEnabled(), process.env, (name) => Bun.which(name));
  const choice = chooseUp(guiDefault(), launch);

  if (choice === "tmux") return undefined;

  if (choice === "fallback") {
    console.error(`${launch.kind === "disabled" ? GUI_DISABLED : GUI_MISSING}; starting tmux instead`);

    return undefined;
  }

  return guiCommand([]);
}

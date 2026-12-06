// `overbridge admin start [name] [-r repo]...`: the user starts an admin workspace. Refused under an agent: an agent never opens one.
import { createWorkspace } from "./commands";
import { adminName } from "./admin";
import { boundWorkspace } from "./request-cmd";
import { agentModsRefusal, ancestorNames } from "./mods";
import { realPath } from "./paths";
import { withState } from "./state";
import { requireTab, TabFocus } from "./tab";
import { OverbridgeError } from "./util";

const USAGE = "usage: overbridge admin start [name] [-r repo]... (the workspace is named admin-<name>; run it yourself, outside any agent)";

export interface AdminDeps {
  underAgent: boolean;
  create: (name: string, repos: string[]) => void;
  mark: (name: string, since: string) => void;
  open: (name: string) => void;
  now: () => Date;
}

/** Create the workspace, mark it admin and open its tab. The mark is written before the tab opens, so the agent never starts unmarked. */
export function startAdmin(args: readonly string[], deps: AdminDeps): string {
  if (deps.underAgent) throw new OverbridgeError("overbridge admin: an admin workspace is started by the user, from a terminal outside Claude");
  const [sub, ...rest] = args;

  if (sub !== "start") throw new OverbridgeError(USAGE);
  const repos: string[] = [];
  let name = "";

  for (let i = 0; i < rest.length; i++) {
    const a = rest[i]!;

    if (a === "-r" || a === "--repo") {
      const repo = rest[++i];

      if (!repo) throw new OverbridgeError(USAGE);
      repos.push(repo);
    } else if (a.startsWith("-") || name) throw new OverbridgeError(USAGE);
    else name = a;
  }

  const ws = adminName(name || "home");
  deps.create(ws, repos);
  deps.mark(ws, deps.now().toISOString());
  deps.open(ws);

  return ws;
}

export function defaultAdminDeps(): AdminDeps {
  return {
    underAgent: agentModsRefusal(process.env, ancestorNames()) !== undefined || ancestorNames().includes("agy") || boundWorkspace(realPath(process.cwd())) !== undefined,
    create: (name, repos) => createWorkspace(name, repos),
    mark: (name, since) =>
      withState((s) => {
        const w = s.workspaces[name];

        if (w) w.admin = { since };
      }),
    open: (name) => requireTab(name, undefined, TabFocus.Background),
    now: () => new Date(),
  };
}

export function adminCommand(args: readonly string[]): number {
  console.log(startAdmin(args, defaultAdminDeps()));

  return 0;
}

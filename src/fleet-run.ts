import { readAgentState } from "./agent-state";
import { fleetRows, namesOf, type Fleet, type FleetInput, sendMany, type SendManyResult } from "./fleet";
import * as git from "./git";
import { worktreePath } from "./paths";
import { send } from "./send";
import { displayStacks, stackOf } from "./stack";
import { agentOf, getWorkspace, isIceboxed, readState } from "./state";
import { naturalSort } from "./util";

/** Every workspace as one row: claims, heads, dirty, stack position and agent state. A workspace being removed is left out. */
export function fleetRun(only: readonly string[] = []): Fleet {
  const s = readState();
  const stacks = new Map<string, ReturnType<typeof displayStacks>>();

  const inputs = Object.keys(s.workspaces)
    .sort(naturalSort)
    .filter((ws) => getWorkspace(s, ws).removing === undefined)
    .map((ws): FleetInput => {
      const w = getWorkspace(s, ws);

      const repos = Object.entries(w.repos).map(([repo, c]) => {
        const wt = worktreePath(ws, repo);
        const head = git.head(wt);
        const known = stacks.get(repo) ?? displayStacks(repo);
        stacks.set(repo, known);
        const stack = stackOf(known, head) ?? stackOf(known, c.branch);
        const at = stack?.layers.findIndex((l) => l.branch === head) ?? -1;

        return { repo, branch: c.branch ?? "", pr: c.pr, head, dirty: git.isDirty(wt), stack: stack && at >= 0 ? at + 1 + "/" + stack.layers.length : undefined };
      });

      return { ws, agent: agentOf(w), state: readAgentState(ws), iceboxed: isIceboxed(w), repos };
    });

  return fleetRows(inputs, only);
}

/** `send` into each named workspace; see `sendMany`. */
export const fleetSendRun = (list: string, text: string): SendManyResult => sendMany(namesOf(list), text, (ws, t) => send(ws, t));

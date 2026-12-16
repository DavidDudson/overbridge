import { type AuditAction, type AuditRecord, historyStore } from "./history";
import { agentModsRefusal, ancestorNames } from "./mods";
import { isInside, workspaceOf, wsTmpPath } from "./paths";
import { fail, OverbridgeError } from "./util";

/**
 * What an audited command writes to the workspace's history, allowed or refused. Never throws: the log must not turn a done action into a
 * failure; a record that could not be written is said on stderr instead.
 */
export const auditWith =
  (append: (ws: string, r: AuditRecord) => void) =>
  (ws: string, action: AuditAction, target: string, ok: boolean, detail?: string) => {
    try {
      const record: AuditRecord = { kind: "audit", at: Date.now(), action, target, ok };

      if (detail) record.detail = detail;
      append(ws, record);
    } catch (e) {
      console.error(`warning: audit record not written: ${e instanceof Error ? e.message : String(e)}`);
    }
  };

export const audit = auditWith((ws, r) => historyStore().append(ws, r));

export type Refuse = (why: string) => never;

/** A function that records a refused run of `action` and fails with the reason. `target` is read when it refuses, since it may be learned on the way. */
export function refuser(record: typeof audit, ws: string, action: AuditAction, target: () => string): Refuse {
  return (why) => {
    record(ws, action, target(), false, why);

    return fail(why);
  };
}

/**
 * The workspace an audited command acts for: the one this process is bound to. An `OVERBRIDGE_NAME` that names a workspace other than
 * the folder the command runs in is refused, since the guard cannot see an env prefix and the folder it can. From a folder outside every
 * workspace (the agent's scratch folder, say) an agent is allowed only in its own workspace's scratch folder; anyone else may run from anywhere.
 */
export function auditedWs(requireWs: () => string, cwd = process.cwd(), isAgent: () => boolean = () => agentModsRefusal(process.env, ancestorNames()) !== undefined): string {
  const ws = requireWs();
  const here = workspaceOf(cwd);

  if (here !== undefined && here !== ws) throw new OverbridgeError(`this shell is in workspace ${here} but is bound to ${ws}; run it from ${ws}`);

  if (here === undefined && isAgent() && !isInside(cwd, wsTmpPath(ws))) throw new OverbridgeError(`run this from ${ws}'s own folder: this shell is outside every workspace`);

  return ws;
}

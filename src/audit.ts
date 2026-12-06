import { AuditAction, type AuditRecord, historyStore } from "./history";
import { workspaceOf } from "./paths";
import { OverbridgeError } from "./util";

/** What an audited command writes to the workspace's history, allowed or refused. Never throws: the log must not turn a done action into a failure. */
export function audit(ws: string, action: AuditAction, target: string, ok: boolean, detail?: string, append: (ws: string, r: AuditRecord) => void = (w, r) => historyStore().append(w, r), now = Date.now()) {
  try {
    const record: AuditRecord = { kind: "audit", at: now, action, target, ok };

    if (detail) record.detail = detail;
    append(ws, record);
  } catch {
    // best effort
  }
}

/**
 * The workspace an audited command acts for: the one this process is bound to. An `OVERBRIDGE_NAME` that names a workspace other
 * than the folder the command runs in is refused, since the guard cannot see an env prefix and the folder it can.
 */
export function auditedWs(requireWs: () => string, cwd = process.cwd()): string {
  const ws = requireWs();
  const here = workspaceOf(cwd);

  if (here !== undefined && here !== ws) throw new OverbridgeError(`this shell is in workspace ${here} but is bound to ${ws}; run it from ${ws}`);

  return ws;
}

export { AuditAction };

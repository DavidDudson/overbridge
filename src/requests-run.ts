// The @requests pane: a tty loop over requests-view.ts. Approval runs the request here, in the pane's own process, which is the
// user's terminal and never the agent's. The digest taken from the row is what the approval binds to.
import { defaultDeps, runDeps } from "./request-cmd";
import { metaDir } from "./paths";
import { approve, deny, type RunDeps } from "./request-run";
import { listRequests, PERMISSION_KIND, readRequest } from "./request-store";
import { createPainter } from "./mux-view";
import { decodeInput, ENTER_SCREEN, frame, LEAVE_SCREEN } from "./term";
import { detailFits, emptyModel, reload, type RequestAction, renderRequests, type RequestsModel, stepRequests } from "./requests-view";
import { Decision } from "./request-store";

export const REQUESTS_REFRESH_MS = 1_000;

/** Carry out a confirmed decision and say how it went in one line. */
const READ_FAILED = "could not read requests";

export async function decide(action: RequestAction, deps?: RunDeps): Promise<string> {
  try {
    return await carryOut(action, deps ?? runDeps(defaultDeps()));
  } catch (e) {
    return `failed: ${e instanceof Error ? e.message : String(e)}`;
  }
}

async function carryOut(action: RequestAction, deps: RunDeps): Promise<string> {
  const permission = readRequest(deps.meta, action.id)?.kind === PERMISSION_KIND;

  if (action.kind === "deny") {
    const out = deny(action.id, action.digest, deps);

    if (permission) return out.ok ? "declined: the agent is told to carry on with other work" : `not declined: ${out.reason}`;

    return out.ok ? "denied: the agent is told and the same command is blocked for an hour (a sudo request is only cleared)" : `not denied: ${out.reason}`;
  }

  const out = await approve(action.id, action.scope === "workspace" ? Decision.Workspace : Decision.Once, action.digest, deps);

  if (!out.ok) return permission ? `not allowed: ${out.reason}` : `not run: ${out.reason}`;

  if (permission) return "allowed once: the agent's tool call goes ahead";
  const r = out.record.result;

  return `ran: ${r?.timedOut ? "timed out" : `exit ${r?.exit ?? "none"}`}; the output went to the agent`;
}

export async function requestsPane(): Promise<void> {
  let model: RequestsModel = emptyModel();
  let busy = false;
  const painter = createPainter((text) => process.stdout.write(text));

  const size = () => ({ height: process.stdout.rows || 24, width: process.stdout.columns || 80 });

  const draw = () => {
    const { height, width } = size();
    painter.paint(frame(renderRequests(model, Date.now(), height, width), height, width));
  };

  const refresh = () => {
    try {
      const stale = model.notice.startsWith(READ_FAILED);
      model = reload(stale ? { ...model, notice: "" } : model, listRequests(metaDir()), Date.now());
    } catch (e) {
      model = { ...model, notice: `${READ_FAILED}: ${e instanceof Error ? e.message : String(e)}` };
    }

    draw();
  };

  const quit = () => {
    process.stdout.write(LEAVE_SCREEN);
    process.stdin.setRawMode?.(false);
    process.exit(0);
  };

  process.stdout.write(ENTER_SCREEN);
  process.stdin.setRawMode?.(true);
  process.stdin.setEncoding("utf8");

  process.stdin.on("data", (data: string) => {
    for (const input of decodeInput(data)) {
      if (input.kind !== "key") continue;

      if (input.key === "q" || input.key === "ctrl-c") quit();

      if (busy) continue;
      const { height, width } = size();
      const armed = model.pending !== undefined;
      const { model: next, act } = stepRequests({ ...model, fits: detailFits(model, Date.now(), height, width) }, input.key);
      model = next;

      // a confirmation is a separate, read step: keys pasted after the one that armed it are dropped, so "Ay" cannot approve
      if (!armed && model.pending) break;

      if (act) {
        busy = true;
        model = { ...model, notice: "working…" };
        void decide(act).then((notice) => {
          busy = false;
          model = { ...model, notice };
          refresh();
        });
      }
    }

    draw();
  });

  process.stdout.on("resize", () => {
    painter.invalidate();
    draw();
  });
  setInterval(refresh, REQUESTS_REFRESH_MS);
  refresh();
  await new Promise(() => {});
}

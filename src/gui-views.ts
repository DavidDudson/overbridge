/**
 * `GET /view/<path>`: the GUI view models as JSON. Pure over injected readers, so a test feeds fakes and checks each
 * reply against `proto/schemas/gui-*.schema.json`. The real readers are in `gui-views-run.ts`.
 */
import type { AgentRecord, TurnSummary } from "./agent-state";
import { agentModel, prsModel, requestsModel, reviewModel, sidebarModel, statsModel, topModel, turnsModel, worklistModel } from "./gui-model";
import type { FindingsStats } from "./findings";
import type { IdleWorkspace } from "./idle-workspaces";
import { isJsonObject, type JsonObject, parseJson } from "./json";
import type { LocalReviewRow } from "./local-review";
import { NAME_RE } from "./paths";
import type { PrListCache, PrListKind } from "./prlist-data";
import type { RequestRecord } from "./request-store";
import type { State } from "./state";
import type { TopCache } from "./top";
import type { RingTurn } from "./turn-snapshot";
import type { WorklistCache } from "./worklist-data";

export interface ViewReaders {
  state: () => State;
  agent: (ws: string) => AgentRecord | undefined;
  turn: (ws: string) => TurnSummary | undefined;
  top: (ws: string) => TopCache;
  worklist: () => WorklistCache;
  prList: (kind: PrListKind) => PrListCache;
  stats: () => { at: number; idleDays: number; idle: readonly IdleWorkspace[]; findings: FindingsStats };
  ring: (ws: string) => readonly RingTurn[];
  /** The requests that wait on the user. */
  requests: () => readonly RequestRecord[];
  review: (state: State) => readonly LocalReviewRow[];
}

type ViewModel = ReturnType<typeof worklistModel> | ReturnType<typeof sidebarModel> | ReturnType<typeof topModel> | ReturnType<typeof statsModel> | ReturnType<typeof turnsModel> | ReturnType<typeof requestsModel> | ReturnType<typeof reviewModel> | ReturnType<typeof agentModel> | ReturnType<typeof prsModel>;

export interface ViewReply {
  status: 200 | 404;
  body: JsonObject;
}

const missing = (what: string): ViewReply => ({ status: 404, body: { error: what } });

/** The model as plain JSON: an undefined field is dropped, as on the wire. */
function ok<Model>(model: Model): ViewReply {
  const body = parseJson(JSON.stringify(model));

  return isJsonObject(body) ? { status: 200, body } : missing("the view is not an object");
}

/** The model for `path` (`sidebar`, `top/<ws>`, `prs/reviews`, ...); 404 for an unknown view, a bad name or an unknown workspace. */
export function viewOf(path: string, r: ViewReaders): ViewReply {
  const [view, arg, extra] = path.split("/");

  if (extra !== undefined) return missing(`no view ${path}`);

  const state = () => r.state();

  const forWs = (build: (ws: string, s: State) => ViewModel): ViewReply => {
    if (arg === undefined || !NAME_RE.test(arg)) return missing(`no view ${path}`);

    const s = state();

    return Object.hasOwn(s.workspaces, arg) ? ok(build(arg, s)) : missing(`no workspace ${arg}`);
  };

  const alone = (build: () => ViewModel): ViewReply => (arg === undefined ? ok(build()) : missing(`no view ${path}`));

  switch (view) {
    case "sidebar":
      return alone(() => {
        const s = state();
        const names = Object.keys(s.workspaces);
        const agents = Object.fromEntries(names.map((ws) => [ws, r.agent(ws)]));
        const turns = Object.fromEntries(names.map((ws) => [ws, r.turn(ws)]));

        return sidebarModel(s, agents, turns);
      });
    case "agent":
      return forWs((ws) => agentModel(ws, r.agent(ws) ?? { state: "empty", agents: 0 }, r.turn(ws)));
    case "top":
      return forWs((ws) => topModel(ws, r.top(ws)));
    case "worklist":
      return alone(() => worklistModel(r.worklist()));
    case "prs": {
      if (arg !== "prs" && arg !== "reviews") return missing(`no view ${path}`);

      const list = r.prList(arg);

      return ok(prsModel(arg, list.at, list.rows));
    }

    case "stats":
      return alone(() => {
        const s = r.stats();

        return statsModel(s.at, s.idleDays, s.idle, s.findings);
      });
    case "turns":
      return forWs((ws) => turnsModel(ws, r.ring(ws)));
    case "requests":
      return alone(() => requestsModel(r.requests()));
    case "review":
      return alone(() => reviewModel(r.review(state())));
    default:
      return missing(`no view ${path}`);
  }
}

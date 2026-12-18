/**
 * `GET /view/<path>`: the GUI view models as JSON. `ob view` (`crates/ob-view`) builds `sidebar`, `agent/<ws>`, `turns/<ws>`,
 * `requests`, `top/<ws>`, `worklist` and `prs/<kind>`: obd answers those itself, and a server with no obd asks `ob view`
 * (`obView` in `gui-views-run.ts`). The two views with no Rust reader yet are built here, pure over injected readers.
 */
import type { FindingsStats } from "./findings";
import type { IdleWorkspace } from "./idle-workspaces";
import { isJsonObject, type JsonObject, parseJson } from "./json";
import { reviewModel, statsModel } from "./gui-model";
import type { LocalReviewRow } from "./local-review";
import type { State } from "./state";

export interface ViewReaders {
  state: () => State;
  stats: () => { at: number; idleDays: number; idle: readonly IdleWorkspace[]; findings: FindingsStats };
  review: (state: State) => readonly LocalReviewRow[];
}

export interface ViewReply {
  status: 200 | 404;
  body: JsonObject;
}

const RUST_VIEWS: readonly string[] = ["sidebar", "agent", "turns", "requests", "top", "worklist", "prs"];

/** Whether `ob view` builds the view of `path`. */
export const isRustView = (path: string): boolean => RUST_VIEWS.includes(path.split("/")[0] ?? "");

const missing = (what: string): ViewReply => ({ status: 404, body: { error: what } });

/** The model as plain JSON: an undefined field is dropped, as on the wire. */
function ok<Model>(model: Model): ViewReply {
  const body = parseJson(JSON.stringify(model));

  return isJsonObject(body) ? { status: 200, body } : missing("the view is not an object");
}

/** The model for `stats` or `review`; 404 for any other path. */
export function viewOf(path: string, r: ViewReaders): ViewReply {
  switch (path) {
    case "stats": {
      const s = r.stats();

      return ok(statsModel(s.at, s.idleDays, s.idle, s.findings));
    }

    case "review":
      return ok(reviewModel(r.review(r.state())));

    default:
      return missing(`no view ${path}`);
  }
}

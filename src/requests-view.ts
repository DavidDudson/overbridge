// The @requests inbox: what agents have asked the user to run, drawn by overbridge from the stored request and never by a model.
// Pure: the pane (requests-run.ts) feeds it the records and the keys, and carries out the action a key asks for.
import { Action, Keyset, legendOf, resolve } from "./keys";
import { ageText, describeRequest, escapeArg, shortId } from "./request-view";
import { effectiveStatus, PERMISSION_KIND, type RequestRecord, Status } from "./request-store";
import { bold, boxBottom, boxDivider, boxRow, boxTop, cell, colorize, dim, fit, inverse, textWidth } from "./term";

/** What a decision applies to: this run only, or this exact argv in this folder for the workspace while no outside text is in play. */
export type Scope = "once" | "workspace";

/** What a key asks the pane to do, once the user has confirmed it after reading the request. */
export type RequestAction = { kind: "approve"; scope: Scope; id: string; digest: string } | { kind: "deny"; id: string; digest: string };

export interface Pending {
  /** The decision waiting for a y. */
  action: RequestAction;
  /** The prompt that names it. */
  prompt: string;
}

export interface RequestsModel {
  rows: RequestRecord[];
  selected: number;
  pending?: Pending;
  /** False when the selected request does not fit on screen whole: approving is refused until the terminal is larger. Set by the pane from `detailFits`. */
  fits?: boolean;
  /** The last outcome or refusal, shown in place of the legend. */
  notice: string;
}

/** Rows of frame and chrome around the list and the detail: top border, header, divider, divider, footer, bottom border. */
export const REQUESTS_CHROME = 6;

/** The requests that wait on the user, oldest first: pending ones, and sudo commands shown to be run by hand. */
export function waitingRows(records: readonly RequestRecord[], now: number): RequestRecord[] {
  return records.filter((r) => [Status.Pending, Status.Manual].includes(effectiveStatus(r, now))).toSorted((a, b) => a.createdAt - b.createdAt);
}

/** What one key did: the next model, and the decision to carry out when the user confirmed one. */
export interface Step {
  model: RequestsModel;
  act?: RequestAction;
}

/** Requests waiting, and how many of them are tainted. */
export interface Waiting {
  count: number;
  tainted: number;
}

export const emptyModel = (): RequestsModel => ({ rows: [], selected: 0, notice: "" });

/** The model over fresh records, keeping the cursor on the same request and dropping a decision whose request is gone or changed. */
export function reload(model: RequestsModel, records: readonly RequestRecord[], now: number): RequestsModel {
  const rows = waitingRows(records, now);
  const id = model.rows[model.selected]?.id;
  const moved = rows.findIndex((r) => r.id === id);
  const stale = model.pending !== undefined && !rows.some((r) => r.id === model.pending?.action.id && r.digest === model.pending.action.digest);
  const next: RequestsModel = { rows, selected: moved >= 0 ? moved : Math.max(0, Math.min(model.selected, rows.length - 1)), notice: model.notice };

  if (model.fits !== undefined) next.fits = model.fits;

  if (model.pending && !stale) next.pending = model.pending;

  return next;
}

const KEYSET = Keyset.requests;

const confirmPrompt = (rec: RequestRecord, scope: Scope | "deny"): string => {
  const what = rec.kind === PERMISSION_KIND ? (scope === "deny" ? "Decline this permission prompt" : "Allow this tool call once") : scope === "deny" ? "Deny" : scope === "once" ? "Run exactly as shown" : "Run exactly as shown, and again for this workspace while no outside text is in play";

  return `${what}? ${shortId(rec.id)}  y = yes, any other key = cancel`;
};

/** One key. A decision key only arms a confirmation; the y that follows returns the action. */
export function stepRequests(model: RequestsModel, key: string): Step {
  const sel = model.rows[model.selected];

  if (model.pending) {
    if (key === "y") return { model: { ...model, pending: undefined, notice: "" }, act: model.pending.action };

    return { model: { ...model, pending: undefined, notice: "cancelled: nothing changed" } };
  }

  const arm = (scope: Scope | "deny"): Step => {
    if (!sel) return { model: { ...model, notice: "nothing selected" } };

    if (scope !== "deny" && sel.status === Status.Manual) return { model: { ...model, notice: "a sudo command is never run here: run it yourself, then press d to clear it" } };

    if (scope !== "deny" && model.fits === false) return { model: { ...model, notice: "the whole request does not fit: enlarge the pane to approve (deny still works)" } };

    if (scope === "workspace" && sel.kind === PERMISSION_KIND) return { model: { ...model, notice: "a permission prompt can only be allowed once" } };

    if (scope === "workspace" && sel.tainted) return { model: { ...model, notice: "a request from a turn with outside text can only be approved once" } };
    const action: RequestAction = scope === "deny" ? { kind: "deny", id: sel.id, digest: sel.digest } : { kind: "approve", scope, id: sel.id, digest: sel.digest };

    return { model: { ...model, notice: "", pending: { action, prompt: confirmPrompt(sel, scope) } } };
  };

  if (key === "w") return arm("workspace");

  switch (resolve(KEYSET, key)) {
    case Action.Down:
      return { model: { ...model, selected: Math.max(0, Math.min(model.rows.length - 1, model.selected + 1)), notice: "" } };
    case Action.Up:
      return { model: { ...model, selected: Math.max(0, model.selected - 1), notice: "" } };
    case Action.Top:
      return { model: { ...model, selected: 0, notice: "" } };
    case Action.Bottom:
      return { model: { ...model, selected: Math.max(0, model.rows.length - 1), notice: "" } };
    case Action.Approve:
      return arm("once");
    case Action.Delete:
      return arm("deny");
    default:
      return { model };
  }
}

const LEGEND = legendOf(KEYSET, { [Action.Approve]: "approve once", [Action.Delete]: "deny" }) + "  w approve for workspace";

const row = (r: RequestRecord, now: number, inner: number): string => {
  const flag = r.status === Status.Manual ? "sudo " : r.kind === PERMISSION_KIND ? "PERM " : r.tainted ? "TAINT" : "     ";

  return fit(`${cell(shortId(r.id), 8)} ${cell(r.ws, 24)} ${cell(ageText(now - r.createdAt), 4)} ${flag} ${r.argv.slice(0, 6).map(escapeArg).join(" ")}`, inner);
};

interface Layout {
  inner: number;
  listRows: number;
  detailRows: number;
}

function layoutOf(model: RequestsModel, height: number, width: number): Layout {
  const body = Math.max(2, height - REQUESTS_CHROME);
  const listRows = Math.min(Math.max(1, model.rows.length), Math.max(1, Math.floor(body / 3)));

  return { inner: width - 4, listRows, detailRows: Math.max(1, body - listRows) };
}

/** Whether the selected request is drawn whole: every line of it in the rows left, none cut at the width. Approving needs it. */
export function detailFits(model: RequestsModel, now: number, height: number, width: number): boolean {
  const sel = model.rows[model.selected];

  if (!sel) return true;
  const { inner, detailRows } = layoutOf(model, height, width);
  const lines = describeRequest(sel, now);

  return lines.length <= detailRows && lines.every((l) => textWidth(l) <= inner);
}

/** The inbox as screen rows: the list on top, the whole selected request below it exactly as the approval will run it. */
export function renderRequests(model: RequestsModel, now: number, height: number, width: number): string[] {
  const { inner, listRows, detailRows } = layoutOf(model, height, width);
  const offset = Math.min(Math.max(0, model.selected - listRows + 1), Math.max(0, model.rows.length - listRows));
  const visible = model.rows.slice(offset, offset + listRows);

  const list = visible.map((r, i) => {
    const text = row(r, now, inner);
    const line = offset + i === model.selected ? inverse(text) : text;

    return boxRow(r.tainted ? colorize(line, "yellow") : line);
  });

  const listPad = Array.from({ length: listRows - visible.length }, (_, i) => boxRow(model.rows.length === 0 && i === 0 ? dim(fit("no requests are waiting", inner)) : fit("", inner)));
  const sel = model.rows[model.selected];
  const detail = (sel ? describeRequest(sel, now) : []).slice(0, detailRows).map((l) => boxRow(fit(l, inner)));
  const detailPad = Array.from({ length: detailRows - detail.length }, () => boxRow(fit("", inner)));

  const footer = model.pending ? bold(colorize(fit(model.pending.prompt, inner), "yellow")) : model.notice ? bold(fit(model.notice, inner)) : dim(fit(LEGEND, inner));
  const head = dim(fit(`${cell("id", 8)} ${cell("workspace", 24)} ${cell("age", 4)} ${cell("", 5)} command`, inner));

  return [boxTop("Requests", width), boxRow(head), ...list, ...listPad, boxDivider(width), ...detail, ...detailPad, boxRow(footer), boxBottom(width, `${model.rows.length} waiting`, model.rows.length ? "yellow" : "blue")];
}

/** The sidebar's count: requests waiting, and whether any is tainted. */
export function waitingCount(records: readonly RequestRecord[], now: number): Waiting {
  const rows = waitingRows(records, now);

  return { count: rows.length, tainted: rows.filter((r) => r.tainted).length };
}

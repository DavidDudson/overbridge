import { type ActionDeps, forwarded } from "./lifecycle-actions";
import { defaultMux, type Mux } from "./mux";
import { findPane } from "./panes";
import { flatLine } from "./term";
import { fail } from "./util";

/** Type `text`, flattened to one line, into `ws`'s agent pane and submit it. Throws when there is no pane or the multiplexer refuses. */
export function typeInto(ws: string, text: string, mux: Mux = defaultMux()) {
  const pane = findPane(mux.listPanes(), ws, "claude");

  if (!pane) fail(`${ws} has no running agent pane in this tmux session; open its tab with \`overbridge tab ${ws}\``);

  if (!mux.sendText(pane.id, flatLine(text))) fail(`could not type into ${ws}'s agent pane (${pane.id}); tmux refused the input`);
}

/** The most bytes of text the daemon's `send` action takes. */
const SEND_MAX = 32768;

/**
 * Ask obd to type `text` into `ws`'s agent (the `send` action), so a frontend never touches the pane itself. Text the action
 * refuses by rule (a leading dash, too long) and a daemon that is not there fall back to `typeInto`. Throws what `typeInto` throws,
 * or the daemon's refusal.
 */
export async function sendInto(ws: string, text: string, mux: Mux = defaultMux(), deps?: ActionDeps): Promise<void> {
  const plain = flatLine(text);
  const done = plain.startsWith("-") || Buffer.byteLength(plain) > SEND_MAX ? undefined : await forwarded("send", { workspace: ws, text: plain }, deps);

  if (done === undefined) return typeInto(ws, text, mux);

  if (done.code !== 0) fail(done.stderr.replace(/^overbridge: /, "").trim() || `could not send to ${ws}`);
}

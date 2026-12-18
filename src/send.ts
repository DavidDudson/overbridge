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

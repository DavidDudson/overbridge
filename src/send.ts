import { type ActionDeps, forwarded } from "./lifecycle-actions";
import { call, type Reply } from "./server-net";
import { flatLine } from "./term";
import { fail } from "./util";

/** The most bytes of text the daemon's `send` action takes. */
const SEND_MAX = 32768;

/**
 * Ask obd to type `text` into `ws`'s agent (the `send` action), so a frontend never touches the pane itself. Throws the daemon's
 * refusal, and when no daemon answers, or the text is one the action refuses by rule (a leading dash, too long).
 */
export async function sendInto(ws: string, text: string, deps?: ActionDeps): Promise<void> {
  const plain = flatLine(text);

  if (plain.startsWith("-")) fail(`could not send to ${ws}: text starting with a dash is refused`);

  if (Buffer.byteLength(plain) > SEND_MAX) fail(`could not send to ${ws}: text over ${SEND_MAX} bytes is refused`);

  const done = await forwarded("send", { workspace: ws, text: plain }, deps);

  if (done === undefined) fail(`could not send to ${ws}: obd is not running`);

  if (done.code !== 0) fail(done.stderr.replace(/^overbridge: /, "").trim() || `could not send to ${ws}`);
}

const SESSION_TIMEOUT_MS = 5_000;

/** Type `text`, flattened to one line, into `ws`'s agent session through obd's session writer, then press enter. Throws when obd is down, the session is not running or the write is refused. */
export async function typeIntoSession(
  ws: string,
  text: string,
  post: (method: string, path: string, o: { timeoutMs: number; body: string }) => Promise<Reply | undefined> = call,
): Promise<void> {
  const path = `/session/agent-${ws}/input`;
  const typed = await post("POST", path, { timeoutMs: SESSION_TIMEOUT_MS, body: flatLine(text) });

  if (typed === undefined) fail(`${ws} has no running agent session: obd is not running`);

  if (typed.status === 404) fail(`${ws} has no running agent session; open its tab with \`overbridge tab ${ws}\``);

  if (typed.status !== 200) fail(`could not type into ${ws}'s agent session; obd refused the input`);

  const sent = await post("POST", path, { timeoutMs: SESSION_TIMEOUT_MS, body: "\r" });

  if (sent?.status !== 200) fail(`could not type into ${ws}'s agent session; obd refused the input`);
}

/** `ob view <path>`: the model of a GUI view, read by a child. Never loaded by the hook. */
import { bounded } from "./bounded";
import { childError } from "./child";
import { isJsonObject, type JsonObject, parseJson } from "./json";
import { obBinary } from "./ob-child";
import { timeoutMs } from "./timeouts";
import { spawnCwd } from "./util";

export interface ViewReply {
  status: 200 | 404;
  body: JsonObject;
}

const WORD = /^\w[\w.-]*$/;

/** The model of a view `ob` builds. A view or workspace it does not know is a 404; any other failure throws. */
export async function obView(path: string): Promise<ViewReply> {
  const words = path.split("/");

  if (words.length > 2 || words.some((word) => !WORD.test(word))) return { status: 404, body: { error: `no view ${path}` } };

  const proc = Bun.spawn({ cmd: [obBinary("ob view"), "view", ...words], cwd: spawnCwd(), stdin: "ignore", stdout: "pipe", stderr: "pipe" });
  const [code, out, err] = await Promise.all([bounded(proc, timeoutMs("query")), new Response(proc.stdout).text(), new Response(proc.stderr).text()]);

  if (code === 0) {
    const body = parseJson(out);

    if (isJsonObject(body)) return { status: 200, body };

    throw new Error(`ob view ${path}: the reply is not an object`);
  }

  const unknown = /^overbridge: (no (?:view|workspace) .*)$/m.exec(err);

  if (unknown?.[1]) return { status: 404, body: { error: unknown[1] } };

  throw new Error(childError(`ob view ${path}`, { code, stderr: err }));
}

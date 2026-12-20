import { customButtonFor } from "./top";
import { errorMessage } from "./util";

/** What one daemon-run button press said: the exit code and the line for the message row. */
export interface ButtonRun {
  code: number;
  message: string;
}

interface ButtonRunDeps {
  find?: typeof customButtonFor;
  /** Starts `command` detached in `dir` with `env` on top of ours. */
  start?: (command: string, dir: string, env: Record<string, string>) => void;
}

const startDetached = (command: string, dir: string, env: Record<string, string>): void => {
  Bun.spawn({ cmd: ["sh", "-c", command], cwd: dir, env: { ...process.env, ...env }, stdin: "ignore", stdout: "ignore", stderr: "ignore", detached: true }).unref();
};

/** `overbridge top run <id> --ws <ws> --repo <repo>`: run the `run` command of one configured button, as the panel would. */
export async function runCustomButton(ws: string, repo: string, id: string, deps: ButtonRunDeps = {}): Promise<ButtonRun> {
  const button = await (deps.find ?? customButtonFor)(ws, repo, id);

  if (!button) return { code: 1, message: `no button ${id} in ${repo}` };

  if (!button.spec.run) return { code: 1, message: `button ${id} has no run command` };
  try {
    (deps.start ?? startDetached)(button.spec.run, button.dir, button.env);
  } catch (e) {
    return { code: 1, message: errorMessage(e) };
  }

  return { code: 0, message: `ran ${button.spec.label}` };
}

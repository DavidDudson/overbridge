import { call, startServer } from "./server-net";
import { type ClaimedPr, ghCommand, type GhDeps } from "./gh-bulk-cmd";
import type { GhReply, GhRequest } from "./gh-bulk-api";
import { requireWs } from "./commands";
import { currentWorkspace, worktreePath } from "./paths";
import { getWorkspace, readState } from "./state";
import { slugOfDir } from "./repo-slug";
import { prChecksTarget } from "./commands";

/** The real server, directory and stdio for `overbridge gh`. */
export function defaultGhDeps(): GhDeps {
  return {
    send: async (req: GhRequest) => {
      const r = await call("POST", "/gh/read", { timeoutMs: 60_000, body: JSON.stringify(req) });

      if (!r) {
        startServer();

        return undefined;
      }

      // an older server (404) or another build (409) cannot serve it: read GitHub directly
      if (r.status !== 200) return undefined;

      try {
        // SAFETY: the server sends a GhReply
        return JSON.parse(r.body) as GhReply;
      } catch {
        return undefined;
      }
    },
    repo: () => {
      const here = slugOfDir(process.cwd());

      if (here) return here;
      const ws = currentWorkspace();

      if (!ws) return undefined;
      const repos = Object.keys(getWorkspace(readState(), ws).repos);

      return repos.length === 1 ? slugOfDir(worktreePath(ws, repos[0]!)) : undefined;
    },
    claimed: () => {
      try {
        requireWs();
        const t = prChecksTarget(undefined, undefined);

        const claim: ClaimedPr = { repo: t.slug, pr: t.pr };

        if (t.head) claim.head = t.head;

        return claim;
      } catch {
        return undefined;
      }
    },
    out: (text) => void process.stdout.write(text),
    err: (text) => console.error(text),
  };
}

export const ghMain = (args: string[]): Promise<number> => ghCommand(args, defaultGhDeps());

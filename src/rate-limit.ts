import { watchdog } from "./bounded";
import { countGh } from "./job-meter";
import { timeoutMs } from "./timeouts";
import { errorText } from "./server-cache";

/**
 * GitHub rate-limit handling for the server. A `gh` failure that reads as a rate limit pauses every `gh` key until GitHub's
 * reset time: the keys serve what they hold (stale) and the pane message says so, instead of every refresh retrying into a
 * limit that only gets longer. Pure: the clock and the reset lookup are injected.
 */

/** What `gh` prints for a primary or secondary limit, and GraphQL's error type for one. */
const LIMITED = /api rate limit|secondary rate limit|rate limit exceeded|abuse detection|\bRATE_LIMITED\b/i;

export const isRateLimited = (text: string): boolean => LIMITED.test(text);

/** Secondary and abuse limits apply to every GitHub API, whichever budget the call spent. */
const EVERY_API = /secondary rate limit|abuse detection/i;

/** Which budget a call that hit a limit spent: GraphQL's points, REST's core requests, or one the caller cannot tell. */
export const RateBudget = { GraphQl: "graphql", Core: "core", Unknown: "unknown" } as const;

export type RateBudget = (typeof RateBudget)[keyof typeof RateBudget];

/** The budget a `gh` command spends: `gh api graphql` and `gh pr view` use GraphQL, `gh api repos/...` uses REST. */
export function budgetOf(cmd: readonly string[]): RateBudget {
  if (cmd[0] !== "gh") {
    return RateBudget.Unknown;
  }

  if (cmd[1] === "pr" || (cmd[1] === "api" && cmd[2] === "graphql")) {
    return RateBudget.GraphQl;
  }

  return cmd[1] === "api" && cmd[2]?.startsWith("repos/") ? RateBudget.Core : RateBudget.Unknown;
}

/** Whether a limit hit on `budget` with this reply leaves REST usable: only a primary GraphQL limit does. */
const graphQlOnly = (text: string, budget: RateBudget): boolean => budget === RateBudget.GraphQl && !EVERY_API.test(text);

/** Pause used until the reset time is known (or when it cannot be read). */
export const DEFAULT_PAUSE_MS = 5 * 60_000;

/** A reset closer than this is stretched, and one further than the longest window (an hour) is cut back. */
export const MIN_PAUSE_MS = 30_000;
export const MAX_PAUSE_MS = 65 * 60_000;

export interface RateGateOptions {
  now?: () => number;
  /** When GitHub says the limit resets (ms since epoch), or undefined when it cannot be read. */
  lookupReset?: () => Promise<number | undefined>;
  log?: (msg: string) => void;
}

export interface RateStats {
  paused: boolean;
  /** When the pause ends (ms since epoch). */
  untilMs?: number;
  /** Times the limit was hit since the server started. */
  trips: number;
  message?: string;
}

const clock = (ms: number) => new Date(ms).toLocaleTimeString("en-GB");

export class RateGate {
  private untilMs = 0;
  private trips = 0;
  /** The pause (its trip number) a forced refresh has already been let through. */
  private forcedIn = 0;
  /** The current pause came only from GraphQL's primary limit, so REST reads may go on. */
  private restOpen = false;
  private readonly now: () => number;
  private readonly lookupReset: () => Promise<number | undefined>;
  private readonly log: (msg: string) => void;

  constructor(o: RateGateOptions = {}) {
    this.now = o.now ?? Date.now;
    this.lookupReset = o.lookupReset ?? (async () => undefined);
    this.log = o.log ?? (() => undefined);
  }

  /** Why `gh` is paused, worded for the pane's message row; undefined when it is not. */
  message(): string | undefined {
    const now = this.now();

    return now < this.untilMs ? `GitHub rate limit reached: gh calls paused until ${clock(this.untilMs)}, showing cached data` : undefined;
  }

  /** Why REST reads are paused too, worded as `message`; undefined when there is no pause or only GraphQL's budget ran out. */
  restMessage(): string | undefined {
    return this.restOpen ? undefined : this.message();
  }

  /**
   * Whether a forced refresh (the user's `r`) may call `gh` now. Always, outside a pause. Inside one, the first only: it
   * tells whether the limit is really still on, and if it is the failure moves nothing, so holding `r` cannot keep calling
   * into the limit.
   */
  allowForced(): boolean {
    if (this.message() === undefined) return true;

    if (this.forcedIn === this.trips) return false;
    this.forcedIn = this.trips;

    return true;
  }

  /**
   * Look at a failure's text. A rate-limit reply pauses `gh` (not shortened if already paused longer) and returns true; the
   * pause is the default at first and is moved to the real reset as soon as that is read.
   */
  observe(text: string, budget: RateBudget = RateBudget.Unknown): boolean {
    if (!isRateLimited(text)) return false;
    const now = this.now();

    // a failure from a call that started before the pause says nothing new about when it ends, but it can show REST is limited too
    if (now < this.untilMs) {
      this.restOpen = this.restOpen && graphQlOnly(text, budget);

      return true;
    }

    this.restOpen = graphQlOnly(text, budget);
    this.trips++;
    this.untilMs = now + DEFAULT_PAUSE_MS;
    this.log(`GitHub rate limit hit: pausing gh until ${clock(this.untilMs)}`);
    void this.learnReset(now);

    return true;
  }

  /** Move the pause to the real reset once `gh` says when it is; a failed lookup keeps the default pause. */
  private async learnReset(now: number): Promise<void> {
    try {
      const reset = await this.lookupReset();

      if (reset === undefined) return;
      this.untilMs = Math.min(Math.max(reset, now + MIN_PAUSE_MS), now + MAX_PAUSE_MS);
      this.log(`GitHub rate limit resets at ${clock(this.untilMs)}`);
    } catch (e) {
      this.log(`rate limit reset lookup failed: ${errorText(e)}`);
    }
  }

  stats(): RateStats {
    const message = this.message();
    const stats: RateStats = { paused: message !== undefined, trips: this.trips };

    if (message !== undefined) {
      stats.untilMs = this.untilMs;
      stats.message = message;
    }

    return stats;
  }
}

/** Runs `gh` with these arguments and resolves its trimmed stdout. */
export type GhOutput = (args: string[]) => Promise<string>;

const ghOutput: GhOutput = async (args) => {
  countGh();
  const p = Bun.spawn(["gh", ...args], { stdout: "pipe", stderr: "ignore", stdin: "ignore" });
  const limitMs = timeoutMs("gh");
  const dog = watchdog(p, limitMs);

  try {
    const out = (await new Response(p.stdout).text()).trim();
    await p.exited;

    if (dog.fired()) throw new Error(`gh ${args[0] ?? ""} timed out after ${limitMs / 1000}s`);

    return out;
  } finally {
    dog.cancel();
  }
};

const RATE_LIMIT_QUERY = "query{rateLimit{remaining resetAt}}";

/** GraphQL's own `rateLimit` reading; undefined when the reply cannot be read. */
async function graphqlReset(gh: GhOutput): Promise<number | undefined> {
  const [remaining, resetAt] = (await gh(["api", "graphql", "-f", `query=${RATE_LIMIT_QUERY}`, "--jq", ".data.rateLimit | \"\\(.remaining) \\(.resetAt)\""])).split(" ");
  const ms = Date.parse(resetAt ?? "");

  return remaining === "0" && Number.isFinite(ms) ? ms : undefined;
}

/** The earliest reset among the used-up `gh api rate_limit` resources other than GraphQL. */
async function restReset(gh: GhOutput): Promise<number | undefined> {
  const seconds = Number(await gh(["api", "rate_limit", "--jq", '[.resources | to_entries[] | select(.key != "graphql" and .value.remaining == 0) | .value.reset] | min // empty']));

  return Number.isFinite(seconds) && seconds > 0 ? seconds * 1000 : undefined;
}

/**
 * When the used-up budget resets: the earlier of GraphQL's and REST's. GraphQL's comes from its own `rateLimit` field,
 * because `gh api rate_limit` can show GraphQL points left while GraphQL refuses every call.
 */
export async function ghResetLookup(gh: GhOutput = ghOutput): Promise<number | undefined> {
  const resets = (await Promise.all([graphqlReset(gh), restReset(gh)])).flatMap((ms) => ms ?? []);

  return resets.length > 0 ? Math.min(...resets) : undefined;
}

import { mkdirSync, readFileSync, renameSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { isJsonObject, parseJson } from "./json";
import { metaDir } from "./paths";
import type { RustConfig, WebhookConfig } from "./project-config";
import { runAsync } from "./util";
import { appendHint } from "./watch-hints";
import { DeliveryRing, handleDelivery, WakeBatcher, type WebhookHint } from "./webhook";

/** The receiver itself: a loopback listener over the pure core. Only the server starts it, and only when `watch.webhooks.enabled`. */

/** How long a secret read by command is kept before the command runs again. */
export const SECRET_TTL_MS = 5 * 60_000;

/** The longest the secret command may run. */
export const SECRET_COMMAND_MS = 10_000;

/** How long a failed secret command is not run again, so unauthenticated requests cannot spawn it over and over. */
export const SECRET_RETRY_MS = 30_000;

export const deliveriesPath = () => join(metaDir(), "webhook-deliveries.json");

/** Whether obd binds the receiver's port: this server runs behind it and `rust.server` is `on` (`shadow` cannot, two listeners cannot share a port). `off` is the rollback. */
export const obdOwnsReceiver = (behindObd: boolean, rust: Pick<RustConfig, "server">): boolean => behindObd && rust.server === "on";

/** Whether a delivery for `repo` concerns anything watched: a repo with a listed PR, or an owner named in `github-orgs`. */
export function isRelevant(repo: string, listedRepos: ReadonlySet<string>, orgs: readonly string[]): boolean {
  const slug = repo.toLowerCase();

  return listedRepos.has(slug) || orgs.some((o) => slug.startsWith(`${o.toLowerCase()}/`));
}

export interface WebhookWiring {
  /** Drop the server's gh-bulk and PR-context entries for these PRs (none: the repo's). */
  invalidate: (repo: string, numbers: number[]) => void;
  /** Make the cached @prs list count as old, so the next refresh reads. */
  expireList: () => void;
  relevant: (repo: string) => boolean;
  /** Ask the sidebars for a watch tick now. */
  wake: () => void;
  log: (line: string) => void;
  /** Bind this port instead of the configured one (tests use 0). */
  port?: number;
  env?: Record<string, string | undefined>;
  now?: () => number;
}

export interface Webhooks {
  port: number;
  stop: () => Promise<void>;
}

function loadRing(now: () => number): DeliveryRing {
  try {
    const raw = parseJson(readFileSync(deliveriesPath(), "utf8"));

    return new DeliveryRing(now, isJsonObject(raw) ? Object.fromEntries(Object.entries(raw).flatMap(([k, v]) => (Number.isFinite(v) ? [[k, Number(v)]] : []))) : {});
  } catch {
    return new DeliveryRing(now);
  }
}

function saveRing(ring: DeliveryRing): void {
  mkdirSync(metaDir(), { recursive: true });
  const tmp = `${deliveriesPath()}.${process.pid}.tmp`;
  writeFileSync(tmp, JSON.stringify(ring) + "\n", { mode: 0o600 });
  renameSync(tmp, deliveriesPath());
}

/** The secret: the named variable, else the command's first output line (kept `SECRET_TTL_MS`). Undefined when neither gives one. */
export function secretSource(cfg: Pick<WebhookConfig, "secretEnv" | "secretCommand">, env: Record<string, string | undefined>, now: () => number, runner = runAsync): () => Promise<string | undefined> {
  let held: { value: string; at: number } | undefined;
  let failedAt: number | undefined;
  let inflight: Promise<string | undefined> | undefined;

  return async () => {
    const fromEnv = env[cfg.secretEnv];

    if (fromEnv) return fromEnv;

    if (held && now() - held.at < SECRET_TTL_MS) return held.value;

    if (cfg.secretCommand.length === 0 || (failedAt !== undefined && now() - failedAt < SECRET_RETRY_MS)) return undefined;

    inflight ??= runner(cfg.secretCommand, { timeoutMs: SECRET_COMMAND_MS })
      .then((r) => (r.ok ? r.stdout.trim().split("\n")[0] : undefined))
      .catch(() => undefined)
      .then((value) => {
        inflight = undefined;
        failedAt = value ? undefined : now();

        if (value) held = { value, at: now() };

        return value;
      });

    return inflight;
  };
}

/** Start the listener. Returns undefined when it is off or cannot bind; never throws. */
export function startWebhooks(cfg: WebhookConfig, w: WebhookWiring): Webhooks | undefined {
  if (!cfg.enabled) return undefined;

  const now = w.now ?? Date.now;
  const maxBytes = cfg.maxBodyKb * 1024;
  const ring = loadRing(now);
  const secret = secretSource(cfg, w.env ?? process.env, now);

  const schedule = (fn: () => void, ms: number) => {
    const timer = setTimeout(fn, ms);

    return () => clearTimeout(timer);
  };

  const batcher = new WakeBatcher({ now, schedule, fire: w.wake });
  const dropLogged = new Set<string>();

  if (!(w.env ?? process.env)[cfg.secretEnv] && cfg.secretCommand.length === 0) {
    w.log(`webhooks: no secret, set ${cfg.secretEnv} in the server's environment or watch.webhooks.secret-command; every delivery gets 503`);
  }

  const onHint = (h: WebhookHint) => {
    if (!w.relevant(h.repo)) {
      // once per repo, so a repo missing from the cached @prs list is diagnosable
      if (!dropLogged.has(h.repo)) {
        dropLogged.add(h.repo);
        w.log(`webhooks: ignoring ${h.event} for ${h.repo}: no listed PR and not under github-orgs`);
      }

      return;
    }

    // the hint first: a refresh that runs between the two steps then still reads in full
    appendHint(h);
    w.invalidate(h.repo, h.numbers);
    w.expireList();
    batcher.poke();
  };

  try {
    const server = Bun.serve({
      hostname: "127.0.0.1",
      port: w.port ?? cfg.port,
      maxRequestBodySize: maxBytes,
      fetch: async (req) => {
        const url = new URL(req.url);
        let body: Uint8Array;

        try {
          body = new Uint8Array(await req.arrayBuffer());
        } catch {
          return new Response("unreadable body", { status: 400 });
        }

        const r = await handleDelivery(
          { method: req.method, path: url.pathname, header: (n) => req.headers.get(n) ?? undefined, body },
          { secret, ring, now, events: new Set(cfg.events), maxBytes, onHint, persist: saveRing },
        );

        return new Response(r.body, { status: r.status });
      },
      error: () => new Response("error", { status: 500 }),
    });

    w.log(`webhooks: listening on 127.0.0.1:${server.port}`);

    return { port: server.port ?? 0, stop: () => {
        batcher.dispose();

        return server.stop(true);
      },
    };
  } catch (e) {
    w.log(`webhooks: could not listen on 127.0.0.1:${w.port ?? cfg.port}: ${e instanceof Error ? e.message : String(e)}`);

    return undefined;
  }
}

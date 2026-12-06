import { type ContextProbe, type FailingCheck, type GitRunner, type PrContext, type RawContext, conflictOf, contextKeyOf, failingRows, isFresh, logTargetOf } from "./pr-context";
import { type LogsReply, type LogsRequest, renderSections } from "./ci-logs";
import { type Parsed } from "./gh-bulk";

/**
 * The server's PR context bundles: one `PrContext` per PR, kept in a file and served until it is stale. Pure over injected reads
 * (GraphQL, the item store's probe, CI logs, git, the file), so the fake-clock tests need no network and no disk.
 * Single flight per PR; a rate-limit pause or a failed read serves the held bundle as stale instead of failing.
 */

/** Failing checks whose log is read per bundle. */
export const MAX_LOGS = 6;

/** Log lines kept per failing check in the file; the render cuts it further unless `--full`. */
export const LOG_LINES = 120;

export interface ContextDeps {
  graphql: (slug: string, pr: number) => Promise<Parsed<RawContext>>;
  probe: (slug: string, pr: number) => ContextProbe | undefined;
  logs: (req: LogsRequest) => Promise<LogsReply>;
  /** Git in the server's clone of `slug`; undefined when none is registered. */
  git: (slug: string) => GitRunner | undefined;
  read: (slug: string, pr: number) => PrContext | undefined;
  write: (bundle: PrContext) => void;
  /** The PRs of `slug` that have a bundle. */
  list: (slug: string) => number[];
  /** Why GitHub may not be called (the rate-limit gate), or undefined. */
  paused: () => string | undefined;
  now: () => number;
}

export type ContextReply = { ok: true; bundle: PrContext; ageMs: number; stale?: true; note?: string } | { ok: false; reason: string; paused?: true };

export interface ContextStats {
  builds: number;
  hits: number;
  stale: number;
  failed: number;
  dirty: number;
}

const keyOf = (slug: string, pr: number) => slug + "#" + pr;

export class PrContextStore {
  private readonly flights = new Map<string, Promise<ContextReply>>();
  /** PRs written to since their bundle was read, with the order of the write. */
  private readonly dirty = new Map<string, number>();
  private seq = 0;
  private readonly counters = { builds: 0, hits: 0, stale: 0, failed: 0 };

  constructor(private readonly deps: ContextDeps) {}

  stats(): ContextStats {
    return { ...this.counters, dirty: this.dirty.size };
  }

  /** A write the server knows of: the bundles of `numbers` (all of the repo's when none) are read again next time. Resolves how many. */
  invalidate(slug: string, numbers?: readonly number[]): number {
    const targets = numbers ?? this.deps.list(slug);

    for (const n of targets) this.dirty.set(keyOf(slug, n), ++this.seq);

    return targets.length;
  }

  /** The bundle of `slug#pr`: the held one while it answers, else read again (always, with `fresh`). */
  get(slug: string, pr: number, fresh: boolean): Promise<ContextReply> {
    const key = keyOf(slug, pr);
    const flying = this.flights.get(key);

    if (flying && !fresh) return flying;

    // a forced read starts after the call: behind a read already out, never joined to it
    const flight: Promise<ContextReply> = (flying ?? Promise.resolve())
      .then(
        () => undefined,
        () => undefined,
      )
      .then(() => this.resolve(slug, pr, fresh))
      .finally(() => {
        if (this.flights.get(key) === flight) this.flights.delete(key);
      });

    this.flights.set(key, flight);

    return flight;
  }

  private async resolve(slug: string, pr: number, fresh: boolean): Promise<ContextReply> {
    const key = keyOf(slug, pr);
    const held = this.deps.read(slug, pr);
    const now = this.deps.now();
    const probe = this.deps.probe(slug, pr);

    if (held && !fresh && isFresh(held, probe, this.dirty.has(key), now)) {
      this.counters.hits++;

      return { ok: true, bundle: held, ageMs: now - held.builtAt };
    }

    const paused = this.deps.paused();

    if (paused) return this.stale(held, paused, true);

    const seen = this.seq;

    try {
      const bundle = await this.build(slug, pr, held);
      let note: string | undefined;

      try {
        this.deps.write(bundle);
      } catch (e) {
        note = "bundle built but not saved: " + (e instanceof Error ? e.message : String(e));
      }

      // a write that landed while this read was out is not covered by it
      if ((this.dirty.get(key) ?? 0) <= seen) this.dirty.delete(key);
      this.counters.builds++;

      return note === undefined ? { ok: true, bundle, ageMs: 0 } : { ok: true, bundle, ageMs: 0, note };
    } catch (e) {
      this.counters.failed++;

      return this.stale(held, e instanceof Error ? e.message : String(e), false);
    }
  }

  private stale(held: PrContext | undefined, why: string, paused: boolean): ContextReply {
    if (!held) return paused ? { ok: false, reason: why, paused: true } : { ok: false, reason: why };
    this.counters.stale++;

    return { ok: true, bundle: held, ageMs: this.deps.now() - held.builtAt, stale: true, note: why };
  }

  private async build(slug: string, pr: number, held: PrContext | undefined): Promise<PrContext> {
    const { rows, ...raw } = (await this.deps.graphql(slug, pr)).value;
    const failing: FailingCheck[] = [];

    const failed = failingRows(rows);

    if (failed.length > MAX_LOGS) raw.truncated = [...raw.truncated, "failing"];

    for (const row of failed.slice(0, MAX_LOGS)) {
      const check: FailingCheck = { name: row.name, state: row.state, link: row.link };
      const target = logTargetOf(row.link);
      const kept = held?.failing.find((f) => f.link === row.link && f.logTail !== undefined);

      if (kept?.logTail !== undefined) check.logTail = kept.logTail;
      else if (!target) check.logError = "not a GitHub Actions check: no log to read";
      else {
        const reply = await this.deps.logs({ slug, ...target });

        if (reply.ok) check.logTail = renderSections(reply.sections, { tail: LOG_LINES });
        else check.logError = reply.reason;
      }

      failing.push(check);
    }

    const git = this.deps.git(slug);
    const conflict = git ? conflictOf(git, raw.baseSha, raw.headSha) : { known: false, reason: "no clone of " + slug + " is registered" };

    return { ...raw, rows: rows.map((r) => ({ name: r.name, bucket: r.bucket, link: r.link })), failing, conflict, builtAt: this.deps.now(), key: contextKeyOf(raw.headSha, raw.threads, raw.reviews) };
  }
}

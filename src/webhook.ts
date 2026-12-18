import { createHmac, timingSafeEqual } from "node:crypto";
import { isJsonObject, type JsonObject, type JsonValue, numberField, objectField, parseJson, stringField } from "./json";

/**
 * The webhook receiver's decisions, pure over injected deps and clock: verify the HMAC, refuse a replayed delivery, turn an
 * event into a hint (which PRs of which repo moved). Not imported by the agent hook.
 */

/** A delivery that moved `repo`; no `numbers` means the event cannot say which PR (a push, a check suite on a fork). */
export interface WebhookHint {
  repo: string;
  numbers: number[];
  event: string;
  delivery: string;
  at: number;
}

/** How long a delivery id is remembered, and how many are kept. */
export const RING_TTL_MS = 60 * 60_000;
export const RING_MAX = 1000;

/** Delivery ids seen, so a captured request or GitHub's retry does nothing twice. Redelivery reuses the id, so one already handled is dropped. */
export class DeliveryRing {
  private seen = new Map<string, number>();

  constructor(private readonly now: () => number, initial: Record<string, number> = {}) {
    for (const [id, at] of Object.entries(initial)) this.seen.set(id, at);
  }

  private prune(): void {
    const cutoff = this.now() - RING_TTL_MS;

    for (const [id, at] of this.seen) {
      if (at <= cutoff || this.seen.size > RING_MAX) this.seen.delete(id);
    }
  }

  has(id: string): boolean {
    this.prune();

    return this.seen.has(id);
  }

  add(id: string): void {
    this.seen.set(id, this.now());
    this.prune();
  }

  toJSON(): Record<string, number> {
    this.prune();

    return Object.fromEntries(this.seen);
  }
}

/** Whether `header` (`sha256=<hex>`) is the HMAC-SHA256 of `body` under `secret`. Constant time. */
export function verifySignature(secret: string, body: Uint8Array | string, header: string | undefined): boolean {
  const m = /^sha256=([0-9a-f]{64})$/i.exec(header ?? "");

  if (!m || secret === "") return false;

  const want = createHmac("sha256", secret).update(body).digest();

  return timingSafeEqual(want, Buffer.from(m[1]!, "hex"));
}

const asNumbers = (v: JsonValue | undefined): number[] =>
  (Array.isArray(v) ? v : []).flatMap((p) => (isJsonObject(p) && numberField(p, "number") !== undefined ? [numberField(p, "number")!] : []));

const own = (o: JsonObject | undefined, key: string): JsonObject | undefined => (o ? objectField(o, key) : undefined);

/** The PR numbers one event's payload names (`pr` is `pull_request.number`), or undefined for a payload that is about no PR. */
type HintNumbers = (payload: JsonObject, pr: number | undefined) => number[] | undefined;

const prOnly: HintNumbers = (_payload, pr) => (pr === undefined ? undefined : [pr]);

const HINT_NUMBERS = new Map<string, HintNumbers>([
  ["pull_request", (payload, pr) => {
    const n = numberField(payload, "number") ?? pr;

    return n === undefined ? [] : [n];
  }],
  ["pull_request_review", prOnly],
  ["pull_request_review_comment", prOnly],
  ["issue_comment", (payload) => {
    const issue = own(payload, "issue");
    const n = issue ? numberField(issue, "number") : undefined;

    // a comment on a plain issue says nothing about a PR
    return issue && issue.pull_request !== undefined && n !== undefined ? [n] : undefined;
  }],
  ["check_suite", (payload) => asNumbers(own(payload, "check_suite")?.pull_requests)],
  ["check_run", (payload) => asNumbers(own(payload, "check_run")?.pull_requests)],
  ["push", () => []],
]);

/** The repo and PR numbers an event names, or undefined for an event that is not about a PR's state. */
export function hintFrom(event: string, payload: JsonValue, delivery: string, at: number): WebhookHint | undefined {
  if (!isJsonObject(payload)) return undefined;

  const repo = stringField(own(payload, "repository") ?? {}, "full_name");

  if (!repo) return undefined;

  const pr = numberField(own(payload, "pull_request") ?? {}, "number");
  const numbers = HINT_NUMBERS.get(event)?.(payload, pr);

  return numbers === undefined ? undefined : { repo, numbers: [...new Set(numbers)], event, delivery, at };
}

export interface DeliveryDeps {
  /** The shared secret, or undefined when it cannot be read (the receiver then refuses everything with 503). */
  secret: () => Promise<string | undefined> | string | undefined;
  ring: DeliveryRing;
  now: () => number;
  events: ReadonlySet<string>;
  maxBytes: number;
  onHint: (hint: WebhookHint) => void;
  /** Called after a verified, new delivery so the ring can be kept across restarts. */
  persist?: (ring: DeliveryRing) => void;
}

export interface DeliveryRequest {
  method: string;
  path: string;
  header: (name: string) => string | undefined;
  /** The body as read, at most `maxBytes` + 1 of it. */
  body: Uint8Array;
}

export interface DeliveryReply {
  status: number;
  body: string;
}

const reply = (status: number, body: string): DeliveryReply => ({ status, body });

const routeError = (req: DeliveryRequest, maxBytes: number): DeliveryReply | undefined => {
  if (req.path !== "/webhook") return reply(404, "not found");

  if (req.method !== "POST") return reply(405, "POST only");

  return req.body.byteLength > maxBytes ? reply(413, "body too large") : undefined;
};

async function readSecret(deps: DeliveryDeps): Promise<string | undefined> {
  try {
    return await deps.secret();
  } catch {
    return undefined;
  }
}

/** One delivery, start to end. Nothing is parsed before the signature checks out. */
export async function handleDelivery(req: DeliveryRequest, deps: DeliveryDeps): Promise<DeliveryReply> {
  const refused = routeError(req, deps.maxBytes);

  if (refused) return refused;

  const secret = await readSecret(deps);

  if (!secret) return reply(503, "no secret configured");

  if (!verifySignature(secret, req.body, req.header("x-hub-signature-256"))) return reply(401, "bad signature");

  const delivery = req.header("x-github-delivery");
  const event = req.header("x-github-event");

  if (!delivery || !/^[0-9A-Za-z-]{8,64}$/.test(delivery) || !event) return reply(400, "missing delivery or event header");

  if (deps.ring.has(delivery)) return reply(200, "duplicate");

  // marked only once handled, so GitHub's redelivery of one that failed is not taken for a duplicate
  const handled = (r: DeliveryReply): DeliveryReply => {
    deps.ring.add(delivery);

    try {
      deps.persist?.(deps.ring);
    } catch {
      // the ring then lives in memory only
    }

    return r;
  };

  if (event === "ping") return handled(reply(200, "pong"));

  if (!deps.events.has(event)) return handled(reply(202, "ignored"));

  let payload: JsonValue;

  try {
    payload = parseJson(new TextDecoder().decode(req.body));
  } catch {
    return reply(400, "body is not JSON");
  }

  const hint = hintFrom(event, payload, delivery, deps.now());

  if (!hint) return handled(reply(202, "ignored"));

  try {
    deps.onHint(hint);
  } catch {
    return reply(500, "handler failed");
  }

  return handled(reply(202, "accepted"));
}

export interface WakeDeps {
  now: () => number;
  /** Run `fn` once after `ms`; returns a cancel. */
  schedule: (fn: () => void, ms: number) => () => void;
  fire: () => void;
}

/** Collapses a burst of events into one watch wake: after `delayMs`, and never closer than `minGapMs` to the last. */
export class WakeBatcher {
  private pending = false;
  private cancel: (() => void) | undefined;
  private last = Number.NEGATIVE_INFINITY;

  constructor(private readonly deps: WakeDeps, private readonly delayMs = 2_000, private readonly minGapMs = 15_000) {}

  poke(): void {
    if (this.pending) return;

    this.pending = true;
    const wait = Math.max(this.delayMs, this.last + this.minGapMs - this.deps.now());

    this.cancel = this.deps.schedule(() => {
      this.pending = false;
      this.cancel = undefined;
      this.last = this.deps.now();
      this.deps.fire();
    }, wait);
  }

  /** Cancel a wake still waiting, so none fires after shutdown. */
  dispose(): void {
    this.cancel?.();
    this.cancel = undefined;
    this.pending = false;
  }
}

/**
 * Records the TypeScript webhook receiver's decisions (`src/webhook.ts`) as golden fixtures for the Rust port
 * (`crates/obd/src/webhook.rs`): signature checks, the replay ring, the hint each event becomes, whole deliveries and the wake batcher.
 * Run: `bun tools/record-webhook-fixtures.ts`. The Rust tests read `proto/fixtures/webhook/cases.json`;
 * `test/webhook-fixtures.test.ts` fails when it no longer matches what this code records.
 */
import { createHmac } from "node:crypto";
import { writeFileSync } from "node:fs";
import { join } from "node:path";
import type { JsonValue } from "../src/json";
import { DeliveryRing, handleDelivery, hintFrom, RING_MAX, verifySignature, WakeBatcher, type WebhookHint } from "../src/webhook";

export const FIXTURE = join(import.meta.dir, "../proto/fixtures/webhook/cases.json");

const SECRET = "s3cret";
const T0 = 1_000_000;
const sign = (body: string, secret = SECRET) => `sha256=${createHmac("sha256", secret).update(body).digest("hex")}`;
const bytes = (s: string) => new TextEncoder().encode(s);

function signatures() {
  const body = "{}";
  const good = sign(body);
  const upper = "sha256=" + good.slice(7).toUpperCase();

  const cases: { secret: string; body: string; header: string | null }[] = [
    { secret: SECRET, body, header: good },
    { secret: SECRET, body, header: upper },
    { secret: SECRET, body, header: "SHA256=" + good.slice(7) },
    { secret: SECRET, body, header: sign(body, "other") },
    { secret: SECRET, body: "{ }", header: good },
    { secret: SECRET, body, header: null },
    { secret: SECRET, body, header: "sha256=abc" },
    { secret: SECRET, body, header: good.replace("sha256=", "sha1=") },
    { secret: SECRET, body, header: good + "0" },
    { secret: SECRET, body, header: " " + good },
    { secret: "", body, header: sign(body, "") },
    { secret: "sécret ✓", body: "{\"emoji\":\"😀\"}", header: sign("{\"emoji\":\"😀\"}", "sécret ✓") },
    { secret: SECRET, body: "", header: sign("") },
  ];

  return cases.map((c) => ({ ...c, ok: verifySignature(c.secret, c.body, c.header ?? undefined) }));
}

const repoOf = (full_name = "o/r") => ({ full_name });

function hints() {
  const at = T0;

  const cases: { event: string; payload: JsonValue }[] = [
    { event: "pull_request", payload: { number: 7, repository: repoOf(), pull_request: { number: 7 } } },
    { event: "pull_request", payload: { repository: repoOf(), pull_request: { number: 8 } } },
    { event: "pull_request", payload: { number: 9, repository: repoOf() } },
    { event: "pull_request", payload: { repository: repoOf() } },
    { event: "pull_request_review", payload: { repository: repoOf(), pull_request: { number: 3 } } },
    { event: "pull_request_review", payload: { repository: repoOf() } },
    { event: "pull_request_review_comment", payload: { repository: repoOf(), pull_request: { number: 4 } } },
    { event: "issue_comment", payload: { repository: repoOf(), issue: { number: 5, pull_request: {} } } },
    { event: "issue_comment", payload: { repository: repoOf(), issue: { number: 5 } } },
    { event: "issue_comment", payload: { repository: repoOf(), issue: { pull_request: {} } } },
    { event: "issue_comment", payload: { repository: repoOf() } },
    { event: "check_suite", payload: { repository: repoOf(), check_suite: { pull_requests: [{ number: 1 }, { number: 2 }, { number: 1 }, { id: 5 }, "x"] } } },
    { event: "check_suite", payload: { repository: repoOf(), check_suite: { pull_requests: [] } } },
    { event: "check_suite", payload: { repository: repoOf(), check_suite: {} } },
    { event: "check_run", payload: { repository: repoOf(), check_run: { pull_requests: [{ number: 6 }] } } },
    { event: "check_run", payload: { repository: repoOf() } },
    { event: "push", payload: { repository: repoOf("Acme/App") } },
    { event: "workflow_run", payload: { repository: repoOf() } },
    { event: "pull_request", payload: { number: 7 } },
    { event: "pull_request", payload: { number: 7, repository: { full_name: "" } } },
    { event: "pull_request", payload: { number: 7, repository: {} } },
    { event: "pull_request", payload: [] },
    { event: "pull_request", payload: "text" },
    { event: "pull_request", payload: null },
  ];

  return cases.map((c) => ({ event: c.event, payload: c.payload, delivery: "d-0001-abcd", at, hint: hintFrom(c.event, c.payload, "d-0001-abcd", at) ?? null, line: JSON.stringify(hintFrom(c.event, c.payload, "d-0001-abcd", at) ?? null) }));
}

type RingOp = { op: "add" | "has"; id: string; expect?: boolean } | { op: "advance"; ms: number } | { op: "fill"; count: number; prefix: string };

function ringScenarios() {
  const scenarios: { name: string; initial: Record<string, number>; ops: RingOp[] }[] = [
    { name: "remembers an id until its hour is up", initial: {}, ops: [{ op: "add", id: "aaaaaaaa" }, { op: "has", id: "aaaaaaaa" }, { op: "advance", ms: 3_599_999 }, { op: "has", id: "aaaaaaaa" }, { op: "advance", ms: 1 }, { op: "has", id: "aaaaaaaa" }] },
    { name: "drops the oldest past the cap", initial: {}, ops: [{ op: "fill", count: RING_MAX + 5, prefix: "fill-" }, { op: "has", id: "fill-0" }, { op: "has", id: "fill-4" }, { op: "has", id: "fill-5" }, { op: "has", id: "fill-1004" }] },
    { name: "loads what was saved, minus what expired", initial: { "old-0001": T0 - 3_600_000, "new-0001": T0 - 10 }, ops: [{ op: "has", id: "old-0001" }, { op: "has", id: "new-0001" }] },
    { name: "adding a seen id again refreshes its time and keeps its place", initial: { "one-0001": T0 - 3_000_000, "two-0001": T0 - 2_000_000 }, ops: [{ op: "add", id: "one-0001" }, { op: "advance", ms: 1_000_000 }, { op: "has", id: "one-0001" }, { op: "has", id: "two-0001" }] },
  ];

  return scenarios.map((s) => {
    let t = T0;
    const ring = new DeliveryRing(() => t, s.initial);
    const results: { has: boolean }[] = [];

    for (const o of s.ops) {
      if (o.op === "advance") t += o.ms;
      else if (o.op === "add") ring.add(o.id);
      else if (o.op === "fill") for (let i = 0; i < o.count; i++) ring.add(o.prefix + i);
      else results.push({ has: ring.has(o.id) });
    }

    return { ...s, has: results.map((r) => r.has), saved: ring.toJSON(), savedText: JSON.stringify(ring) };
  });
}

interface DeliveryCase {
  name: string;
  secret: { kind: "value"; value: string } | { kind: "none" } | { kind: "throws" };
  events: string[];
  maxBytes: number;
  onHint: "ok" | "throws";
  persist: "ok" | "throws" | "none";
  requests: { method: string; path: string; headers: Record<string, string>; body: string; advance?: number }[];
}

const EVENTS = ["pull_request", "issue_comment", "check_suite", "check_run", "push", "pull_request_review"];
/** A PR event body of exactly `n` bytes. */

const padded = (n: number) => {
  const empty = JSON.stringify({ repository: repoOf(), pull_request: { number: 1 }, pad: "" });

  return JSON.stringify({ repository: repoOf(), pull_request: { number: 1 }, pad: "x".repeat(n - empty.length) });
};

const prBody = (extra: Record<string, JsonValue> = {}) => JSON.stringify({ number: 7, repository: repoOf(), pull_request: { number: 7 }, ...extra });

const req = (body: string, headers: Record<string, string | null> = {}, over: { method?: string; path?: string; advance?: number; sig?: string } = {}) => {
  const all = { "x-hub-signature-256": over.sig ?? sign(body), "x-github-delivery": "11111111-aaaa", "x-github-event": "pull_request", ...headers };
  const h: Record<string, string> = {};

  for (const [k, v] of Object.entries(all)) if (v !== null) h[k] = v;

  const out: DeliveryCase["requests"][number] = { method: over.method ?? "POST", path: over.path ?? "/webhook", headers: h, body };

  if (over.advance !== undefined) out.advance = over.advance;

  return out;
};

function deliveries() {
  const base = (name: string, requests: DeliveryCase["requests"], o: Partial<DeliveryCase> = {}): DeliveryCase => ({
    name,
    secret: { kind: "value", value: SECRET },
    events: EVENTS,
    maxBytes: 1024,
    onHint: "ok",
    persist: "ok",
    requests,
    ...o,
  });

  const body = prBody();

  const cases: DeliveryCase[] = [
    base("accepts a signed pull_request", [req(body)]),
    base("refuses a path other than /webhook", [req(body, {}, { path: "/hook" })]),
    base("refuses a method other than POST", [req(body, {}, { method: "GET" })]),
    base("refuses a body over the cap before reading the secret", [req("x".repeat(1025))], {}),
    base("takes a body exactly at the cap", [req(padded(1024)), req(padded(1025), { "x-github-delivery": "33333333-cccc" })]),
    base("503s when no secret is configured", [req(body)], { secret: { kind: "none" } }),
    base("503s when the secret source throws", [req(body)], { secret: { kind: "throws" } }),
    base("503s on an empty secret", [req(body)], { secret: { kind: "value", value: "" } }),
    base("401s a bad signature", [req(body, {}, { sig: sign(body, "other") })]),
    base("401s a missing signature", [req(body, { "x-hub-signature-256": null })]),
    base("400s a missing delivery id", [req(body, { "x-github-delivery": null })]),
    base("400s a delivery id with a bad shape", [req(body, { "x-github-delivery": "short" }), req(body, { "x-github-delivery": "has space in it" }), req(body, { "x-github-delivery": "x".repeat(65) })]),
    base("400s a missing event", [req(body, { "x-github-event": null })]),
    base("answers ping with pong and remembers it", [req("{}", { "x-github-event": "ping" }), req("{}", { "x-github-event": "ping" })]),
    base("ignores an event it was not asked for, once", [req(body, { "x-github-event": "release" }), req(body, { "x-github-event": "release" })]),
    base("400s a body that is not JSON and does not remember it", [req("not json"), req("not json")]),
    base("ignores an event that names no PR state", [req(JSON.stringify({ repository: repoOf() }), { "x-github-event": "workflow_run" }), req(JSON.stringify({ repository: repoOf() }), { "x-github-event": "pull_request_review", "x-github-delivery": "44444444-dddd" })], { events: [...EVENTS, "workflow_run"] }),
    base("drops a replay of a handled delivery", [req(body), req(body)]),
    base("takes the same id again once an hour has passed", [req(body), req(body, {}, { advance: 3_600_000 })]),
    base("takes a redelivery of one whose handler failed", [req(body), req(body)], { onHint: "throws" }),
    base("still answers 202 when persisting fails", [req(body)], { persist: "throws" }),
    base("works without a persist hook", [req(body)], { persist: "none" }),
    base("a push becomes a hint with no PR numbers", [req(JSON.stringify({ repository: repoOf() }), { "x-github-event": "push", "x-github-delivery": "22222222-bbbb" })]),
    base("check_suite lists each PR once", [req(JSON.stringify({ repository: repoOf(), check_suite: { pull_requests: [{ number: 2 }, { number: 2 }, { number: 3 }] } }), { "x-github-event": "check_suite" })]),
    base("an empty body with a good signature is not JSON", [req("")]),
  ];

  return cases.map((c) => {
    let t = T0;
    const got: WebhookHint[] = [];
    const ring = new DeliveryRing(() => t);
    let persisted = 0;

    const deps = {
      secret: () => {
        if (c.secret.kind === "throws") throw new Error("no keychain");

        return c.secret.kind === "value" ? c.secret.value : undefined;
      },
      ring,
      now: () => t,
      events: new Set(c.events),
      maxBytes: c.maxBytes,
      onHint: (h: WebhookHint) => {
        if (c.onHint === "throws") throw new Error("disk full");

        got.push(h);
      },
      persist:
        c.persist === "none"
          ? undefined
          : () => {
              persisted++;

              if (c.persist === "throws") throw new Error("read-only");
            },
    };

    return { c, got, ring, persisted: () => persisted, run: async () => {
      const replies = [];

      for (const r of c.requests) {
        t += r.advance ?? 0;
        const lower = new Map(Object.entries(r.headers));

        replies.push(await handleDelivery({ method: r.method, path: r.path, header: (n) => lower.get(n), body: bytes(r.body) }, deps));
      }

      return replies;
    } };
  });
}

type BatchOp = { op: "poke" } | { op: "advance"; ms: number } | { op: "dispose" };

function batches() {
  const scenarios: { name: string; delayMs?: number; minGapMs?: number; ops: BatchOp[] }[] = [
    { name: "one wake after the delay for a burst", ops: [{ op: "poke" }, { op: "poke" }, { op: "advance", ms: 500 }, { op: "poke" }, { op: "advance", ms: 1500 }] },
    { name: "waits out the gap after a wake", ops: [{ op: "poke" }, { op: "advance", ms: 2000 }, { op: "advance", ms: 1000 }, { op: "poke" }, { op: "advance", ms: 11_999 }, { op: "advance", ms: 1 }] },
    { name: "a poke after the gap waits only the delay", ops: [{ op: "poke" }, { op: "advance", ms: 2000 }, { op: "advance", ms: 20_000 }, { op: "poke" }, { op: "advance", ms: 2000 }] },
    { name: "dispose cancels a wake still waiting and the next poke starts over", ops: [{ op: "poke" }, { op: "dispose" }, { op: "advance", ms: 5000 }, { op: "poke" }, { op: "advance", ms: 2000 }] },
    { name: "custom delay and gap", delayMs: 100, minGapMs: 1000, ops: [{ op: "poke" }, { op: "advance", ms: 100 }, { op: "poke" }, { op: "advance", ms: 899 }, { op: "advance", ms: 1 }] },
  ];

  return scenarios.map((s) => {
    let t = T0;
    const tasks: { at: number; fn: () => void; live: boolean }[] = [];
    const fires: number[] = [];
    const schedules: number[] = [];

    const b = new WakeBatcher(
      {
        now: () => t,
        schedule: (fn, ms) => {
          const task = { at: t + ms, fn, live: true };
          tasks.push(task);
          schedules.push(ms);

          return () => void (task.live = false);
        },
        fire: () => void fires.push(t - T0),
      },
      s.delayMs,
      s.minGapMs,
    );

    const run = (to: number) => {
      for (;;) {
        const due = tasks.filter((x) => x.live && x.at <= to).sort((a, c) => a.at - c.at)[0];

        if (!due) break;

        due.live = false;
        t = due.at;
        due.fn();
      }

      t = to;
    };

    for (const o of s.ops) {
      if (o.op === "poke") b.poke();
      else if (o.op === "dispose") b.dispose();
      else run(t + o.ms);
    }

    return { ...s, schedules, fires };
  });
}

export async function record() {
  const ds = deliveries();
  const delivery = [];

  for (const d of ds) {
    const replies = await d.run();
    delivery.push({ ...d.c, replies, hints: d.got, ring: Object.keys(d.ring.toJSON()), persisted: d.persisted() });
  }

  return { signature: signatures(), hint: hints(), ring: ringScenarios(), delivery, batcher: batches() };
}

if (import.meta.main) {
  writeFileSync(FIXTURE, JSON.stringify(await record(), null, 1) + "\n");
}

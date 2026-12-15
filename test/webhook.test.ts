import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { createHmac } from "node:crypto";
import { mkdirSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { DeliveryRing, handleDelivery, hintFrom, RING_MAX, RING_TTL_MS, verifySignature, WakeBatcher, type WebhookHint } from "../src/webhook";
import { isRelevant, obdOwnsReceiver, SECRET_RETRY_MS, secretSource, SECRET_TTL_MS, startWebhooks } from "../src/webhook-run";
import type { JsonObject } from "../src/json";
import { appendHint, dropHints, HINT_MAX_AGE_MS, hintsPending, takeHints } from "../src/watch-hints";
import { defaultWebhookConfig } from "../src/project-config";

const SECRET = "s3cret";
const sign = (body: string, secret = SECRET) => `sha256=${createHmac("sha256", secret).update(body).digest("hex")}`;
const bytes = (s: string) => new TextEncoder().encode(s);

const prBody = (extra: JsonObject = {}) => JSON.stringify({ number: 7, repository: { full_name: "o/r" }, pull_request: { number: 7 }, ...extra });

function harness(o: { secret?: string | undefined; events?: string[]; maxBytes?: number; failing?: boolean; persistFails?: boolean } = {}) {
  let t = 1_000_000;
  const hints: WebhookHint[] = [];
  const ring = new DeliveryRing(() => t);

  const deps = {
    secret: () => ("secret" in o ? o.secret : SECRET),
    ring,
    now: () => t,
    events: new Set(o.events ?? ["pull_request", "issue_comment", "check_suite", "check_run", "push", "pull_request_review"]),
    maxBytes: o.maxBytes ?? 1024,
    onHint: (h: WebhookHint) => {
      if (o.failing) throw new Error("disk full");

      hints.push(h);
    },
    persist: o.persistFails
      ? () => {
          throw new Error("read-only");
        }
      : undefined,
  };

  const send = (body: string, h: Record<string, string> = {}, over: { method?: string; path?: string } = {}) => {
    const headers = new Headers({ "x-hub-signature-256": sign(body), "x-github-delivery": "11111111-aaaa", "x-github-event": "pull_request", ...h });

    return handleDelivery({ method: over.method ?? "POST", path: over.path ?? "/webhook", header: (n) => headers.get(n) ?? undefined, body: bytes(body) }, deps);
  };

  return { send, hints, ring, advance: (ms: number) => void (t += ms) };
}

describe("signature", () => {
  test("accepts the HMAC and nothing else", () => {
    const body = "{}";
    expect(verifySignature(SECRET, body, sign(body))).toBe(true);
    expect(verifySignature(SECRET, body, sign(body, "other"))).toBe(false);
    expect(verifySignature(SECRET, "{ }", sign(body))).toBe(false);
    expect(verifySignature(SECRET, body, undefined)).toBe(false);
    expect(verifySignature(SECRET, body, "sha256=abc")).toBe(false);
    expect(verifySignature(SECRET, body, sign(body).replace("sha256=", "sha1="))).toBe(false);
    expect(verifySignature("", body, sign(body, ""))).toBe(false);
  });
});

describe("delivery", () => {
  test("a signed pull_request becomes a hint", async () => {
    const h = harness();
    expect(await h.send(prBody())).toEqual({ status: 202, body: "accepted" });
    expect(h.hints).toMatchObject([{ repo: "o/r", numbers: [7], event: "pull_request", delivery: "11111111-aaaa" }]);
  });

  test("a bad or missing signature is 401 and parses nothing", async () => {
    const h = harness();
    expect((await h.send(prBody(), { "x-hub-signature-256": sign(prBody(), "wrong") })).status).toBe(401);
    expect((await h.send("not json at all", { "x-hub-signature-256": "" })).status).toBe(401);
    expect(h.hints).toEqual([]);
  });

  test("an unreadable secret refuses everything with 503", async () => {
    expect((await harness({ secret: undefined }).send(prBody())).status).toBe(503);
    expect((await harness({ secret: "" }).send(prBody())).status).toBe(503);
  });

  test("a replayed delivery id does nothing twice, and an unsigned one cannot poison the ring", async () => {
    const h = harness();
    await h.send(prBody(), { "x-hub-signature-256": "sha256=" + "0".repeat(64) });
    expect(h.ring.has("11111111-aaaa")).toBe(false);
    expect((await h.send(prBody())).status).toBe(202);
    expect(await h.send(prBody())).toEqual({ status: 200, body: "duplicate" });
    expect(h.hints).toHaveLength(1);

    // after the ring forgets it, the id is new again
    h.advance(RING_TTL_MS + 1);
    expect((await h.send(prBody())).status).toBe(202);
  });

  test("a handler that throws answers 500 and leaves the id unseen, so the redelivery is handled", async () => {
    const bad = harness({ failing: true });
    expect((await bad.send(prBody())).status).toBe(500);
    expect(bad.ring.has("11111111-aaaa")).toBe(false);
    expect((await bad.send(prBody())).status).toBe(500);

    const ok = harness({ persistFails: true });
    expect((await ok.send(prBody())).status).toBe(202);
    expect(ok.ring.has("11111111-aaaa")).toBe(true);
  });

  test("the ring is bounded", () => {
    let t = 0;
    const ring = new DeliveryRing(() => t);

    for (let i = 0; i < RING_MAX + 50; i++) ring.add(`id-${i}`);

    expect(Object.keys(ring.toJSON()).length).toBeLessThanOrEqual(RING_MAX);
    expect(new DeliveryRing(() => t, ring.toJSON()).has(`id-${RING_MAX + 49}`)).toBe(true);
  });

  test("a body past the limit is 413 before anything else", async () => {
    const h = harness({ maxBytes: 10 });
    expect((await h.send(prBody())).status).toBe(413);
    expect(h.hints).toEqual([]);
  });

  test("wrong path, wrong method, missing headers", async () => {
    const h = harness();
    expect((await h.send(prBody(), {}, { path: "/other" })).status).toBe(404);
    expect((await h.send(prBody(), {}, { method: "GET" })).status).toBe(405);
    expect((await h.send(prBody(), { "x-github-delivery": "" })).status).toBe(400);
    expect((await h.send(prBody(), { "x-github-event": "" })).status).toBe(400);
    expect((await h.send(prBody(), { "x-github-delivery": "../../etc/passwd" })).status).toBe(400);
  });

  test("ping is answered, events not enabled are acknowledged and ignored", async () => {
    const h = harness({ events: ["push"] });
    expect(await h.send("{}", { "x-github-event": "ping" })).toEqual({ status: 200, body: "pong" });
    expect((await h.send(prBody(), { "x-github-delivery": "22222222-bbbb" })).status).toBe(202);
    expect(h.hints).toEqual([]);
  });

  test("a signed body that is not JSON is 400", async () => {
    expect((await harness().send("nope")).status).toBe(400);
  });
});

describe("hintFrom", () => {
  const repo = { repository: { full_name: "o/r" } };
  const at = (event: string, payload: JsonObject) => hintFrom(event, payload, "d", 1);

  test("pull_request and review events name the PR", () => {
    expect(at("pull_request", { ...repo, number: 3 })?.numbers).toEqual([3]);
    expect(at("pull_request_review", { ...repo, pull_request: { number: 4 } })?.numbers).toEqual([4]);
    expect(at("pull_request_review_comment", { ...repo, pull_request: { number: 5 } })?.numbers).toEqual([5]);
    expect(at("pull_request_review", repo)).toBeUndefined();
  });

  test("an issue comment counts only on a PR", () => {
    expect(at("issue_comment", { ...repo, issue: { number: 6, pull_request: {} } })?.numbers).toEqual([6]);
    expect(at("issue_comment", { ...repo, issue: { number: 6 } })).toBeUndefined();
  });

  test("check events name their PRs, or the whole repo when they cannot", () => {
    expect(at("check_suite", { ...repo, check_suite: { pull_requests: [{ number: 8 }, { number: 9 }] } })?.numbers).toEqual([8, 9]);
    expect(at("check_run", { ...repo, check_run: { pull_requests: [{ number: 8 }, { number: 8 }] } })?.numbers).toEqual([8]);
    expect(at("check_run", { ...repo, check_run: { pull_requests: [] } })?.numbers).toEqual([]);
    expect(at("push", { ...repo, ref: "refs/heads/x" })?.numbers).toEqual([]);
  });

  test("unknown events, bad payloads and a missing repo give nothing", () => {
    expect(at("star", repo)).toBeUndefined();
    expect(at("pull_request", { number: 1 })).toBeUndefined();
    expect(hintFrom("push", [], "d", 1)).toBeUndefined();
  });
});

describe("WakeBatcher", () => {
  function rig() {
    let t = 0;
    const fires: number[] = [];
    const timers: { at: number; fn: () => void }[] = [];

    const schedule = (fn: () => void, ms: number) => {
      const timer = { at: t + ms, fn };
      timers.push(timer);

      return () => void timers.splice(timers.indexOf(timer), 1);
    };

    const batcher = new WakeBatcher({ now: () => t, schedule, fire: () => void fires.push(t) }, 2_000, 15_000);

    const advance = (ms: number) => {
      t += ms;

      for (const x of timers.filter((x) => x.at <= t)) {
        timers.splice(timers.indexOf(x), 1);
        x.fn();
      }
    };

    return { batcher, advance, fires, timers };
  }

  test("a burst is one wake, after the delay", () => {
    const r = rig();
    r.batcher.poke();
    r.batcher.poke();
    r.batcher.poke();
    expect(r.timers).toHaveLength(1);
    r.advance(1_999);
    expect(r.fires).toEqual([]);
    r.advance(1);
    expect(r.fires).toEqual([2_000]);
  });

  test("dispose cancels a wake still waiting", () => {
    const r = rig();
    r.batcher.poke();
    r.batcher.dispose();
    r.advance(60_000);
    expect(r.fires).toEqual([]);
    r.batcher.poke();
    r.advance(2_000);
    expect(r.fires).toHaveLength(1);
  });

  test("wakes are at least the gap apart", () => {
    const r = rig();
    r.batcher.poke();
    r.advance(2_000);
    r.advance(1_000);
    r.batcher.poke();
    r.advance(13_999);
    expect(r.fires).toEqual([2_000]);
    r.advance(1);
    expect(r.fires).toEqual([2_000, 17_000]);
  });
});

describe("secret and relevance", () => {
  test("the variable wins; the command is cached and bounded; neither gives undefined", async () => {
    let t = 0;
    let runs = 0;
    const runner = async () => ({ ok: true, code: 0, stdout: "from-cmd\nignored", stderr: "" });
    const counting = async (...a: Parameters<typeof runner>) => (runs++, runner(...a));
    const cfg = { secretEnv: "S", secretCommand: ["op", "read", "x"] };
    expect(await secretSource(cfg, { S: "from-env" }, () => t, counting)()).toBe("from-env");
    expect(runs).toBe(0);

    const get = secretSource(cfg, {}, () => t, counting);
    expect(await get()).toBe("from-cmd");
    expect(await get()).toBe("from-cmd");
    expect(runs).toBe(1);
    t += SECRET_TTL_MS;
    await get();
    expect(runs).toBe(2);

    expect(await secretSource({ secretEnv: "S", secretCommand: [] }, {}, () => t)()).toBeUndefined();

    // a failing command is not re-run on every request, and concurrent requests share one run
    let failRuns = 0;
    const failing = async () => ({ ok: false, code: 1, stdout: "", stderr: (failRuns++, "locked") });
    const get2 = secretSource(cfg, {}, () => t, failing);
    await Promise.all([get2(), get2(), get2()]);
    expect(failRuns).toBe(1);
    await get2();
    expect(failRuns).toBe(1);
    t += SECRET_RETRY_MS + 1;
    await get2();
    expect(failRuns).toBe(2);
    expect(await secretSource(cfg, {}, () => t, async () => ({ ok: false, code: 1, stdout: "", stderr: "no" }))()).toBeUndefined();
  });

  test("a repo is relevant when listed or under a configured owner", () => {
    const listed = new Set(["o/r"]);
    expect(isRelevant("O/R", listed, [])).toBe(true);
    expect(isRelevant("o/other", listed, ["O"])).toBe(true);
    expect(isRelevant("x/y", listed, ["o"])).toBe(false);
  });
});

describe("hint file", () => {
  let tmp: string;
  const saved = process.env.OVERBRIDGE_ROOT;

  beforeEach(() => {
    tmp = mkdtempSync(join(tmpdir(), "overbridge-hints-"));
    process.env.OVERBRIDGE_ROOT = tmp;
    mkdirSync(join(tmp, ".overbridge"), { recursive: true });
  });

  afterEach(() => {
    if (saved === undefined) delete process.env.OVERBRIDGE_ROOT;
    else process.env.OVERBRIDGE_ROOT = saved;
    rmSync(tmp, { recursive: true, force: true });
  });

  const hint = (at: number, n = 1): WebhookHint => ({ repo: "o/r", numbers: [n], event: "push", delivery: "d", at });

  test("hints are taken once, whole, and young ones only", () => {
    expect(hintsPending()).toBe(false);
    expect(takeHints(1_000)).toEqual([]);
    appendHint(hint(1_000, 1));
    appendHint(hint(1_000 + HINT_MAX_AGE_MS + 5, 2));
    expect(hintsPending()).toBe(true);
    expect(takeHints(1_000 + HINT_MAX_AGE_MS + 10).map((h) => h.numbers)).toEqual([[2]]);
    expect(hintsPending()).toBe(false);

    // taken hints stay until dropped, so a refresh that dies after taking them does not lose them
    expect(takeHints(1_000 + HINT_MAX_AGE_MS + 10).map((h) => h.numbers)).toEqual([[2]]);
    appendHint(hint(1_000 + HINT_MAX_AGE_MS + 6, 3));
    expect(takeHints(1_000 + HINT_MAX_AGE_MS + 10).map((h) => h.numbers)).toEqual([[2], [3]]);
    dropHints();
    expect(takeHints(1_000 + HINT_MAX_AGE_MS + 10)).toEqual([]);
  });

  test("a corrupt line is skipped", () => {
    appendHint(hint(10));
    require("node:fs").appendFileSync(join(tmp, ".overbridge", "watch-hints.jsonl"), "garbage\n{\"repo\":1}\n");
    expect(takeHints(20)).toHaveLength(1);
  });

  test("the listener verifies, dedupes and hands a relevant hint on; an unrelated repo is dropped", async () => {
    const calls: string[] = [];
    const cfg = { ...defaultWebhookConfig(), enabled: true, secretEnv: "WH" };

    const rt = startWebhooks(cfg, {
      port: 0,
      env: { WH: SECRET },
      invalidate: (repo, numbers) => void calls.push(`inv ${repo} ${numbers}`),
      expireList: () => void calls.push("expire"),
      relevant: (repo) => repo === "o/r",
      wake: () => void calls.push("wake"),
      log: () => undefined,
    });

    expect(rt).toBeDefined();

    const post = (body: string, id: string, sig = sign(body)) =>
      fetch(`http://127.0.0.1:${rt!.port}/webhook`, { method: "POST", body, headers: { "x-hub-signature-256": sig, "x-github-delivery": id, "x-github-event": "pull_request" } });

    try {
      expect((await post(prBody(), "aaaaaaaa-1", "sha256=" + "0".repeat(64))).status).toBe(401);
      expect((await post(prBody(), "aaaaaaaa-2")).status).toBe(202);
      expect((await post(prBody(), "aaaaaaaa-2")).status).toBe(200);
      expect((await post(prBody({ repository: { full_name: "x/y" } }), "aaaaaaaa-3")).status).toBe(202);
      expect((await post("x".repeat(cfg.maxBodyKb * 1024 + 10), "aaaaaaaa-4")).status).toBe(413);
    } finally {
      await rt!.stop();
    }

    expect(calls).toEqual(["inv o/r 7", "expire"]);
    expect(takeHints(Date.now()).map((h) => h.numbers)).toEqual([[7]]);
  });

  test("off, it listens to nothing", () => {
    expect(startWebhooks({ ...defaultWebhookConfig(), enabled: false }, { invalidate: () => undefined, expireList: () => undefined, relevant: () => true, wake: () => undefined, log: () => undefined })).toBeUndefined();
  });
});

test("obd binds the receiver only behind obd with rust.server on, so off stays the TS rollback", () => {
  const cases: [boolean, "off" | "shadow" | "on", boolean][] = [
    [true, "on", true],
    [true, "shadow", false],
    [true, "off", false],
    [false, "on", false],
  ];

  for (const [behind, server, owns] of cases) expect(obdOwnsReceiver(behind, { server })).toBe(owns);
});

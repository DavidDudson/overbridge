/**
 * Per-delivery latency of the TypeScript receiver (`src/webhook-run.ts`) over loopback, and the process's resident memory: the twin of
 * `crates/obd/examples/webhook_bench.rs`, with the same signed request, one connection each, and a hint and the replay ring written per delivery.
 * Run: `bun tools/bench-webhook.ts`.
 */
import { createHmac } from "node:crypto";
import { mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { connect } from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";

const root = mkdtempSync(join(tmpdir(), "webhook-bench-"));

process.env.OVERBRIDGE_ROOT = root;

process.env.BENCH_SECRET = "s3cret";

const { metaDir } = await import("../src/paths");
const { defaultWebhookConfig } = await import("../src/project-config");
const { startWebhooks } = await import("../src/webhook-run");

const WARMUP = 200;
const COUNT = 2000;
const BODY = '{"number":7,"repository":{"full_name":"o/r"},"pull_request":{"number":7}}';
const rssKib = () => Number(/VmRSS:\s+(\d+)/.exec(readFileSync("/proc/self/status", "utf8"))?.[1] ?? 0);

const before = rssKib();

const hooks = startWebhooks(
  { ...defaultWebhookConfig(), enabled: true, secretEnv: "BENCH_SECRET", events: ["pull_request"] },
  { invalidate: () => {}, expireList: () => {}, relevant: () => true, wake: () => {}, log: () => {}, port: 0 },
);

if (!hooks) throw new Error("could not bind");

void metaDir;

const sig = createHmac("sha256", "s3cret").update(BODY).digest("hex");

const send = (i: number) =>
  new Promise<void>((resolve, reject) => {
    const s = connect(hooks.port, "127.0.0.1");
    const chunks: Buffer[] = [];

    s.on("connect", () =>
      s.write(
        `POST /webhook HTTP/1.1\r\nhost: localhost\r\nconnection: close\r\ncontent-length: ${BODY.length}\r\nx-hub-signature-256: sha256=${sig}\r\nx-github-delivery: bench-${String(i).padStart(8, "0")}\r\nx-github-event: pull_request\r\n\r\n${BODY}`,
      ),
    );
    s.on("data", (c: Buffer) => chunks.push(c));
    s.on("error", reject);
    s.on("close", () => {
      const text = Buffer.concat(chunks).toString();

      if (text.startsWith("HTTP/1.1 202")) resolve();
      else reject(new Error(text));
    });
  });

const times: number[] = [];

for (let i = 0; i < WARMUP + COUNT; i++) {
  const t = performance.now();
  await send(i);

  if (i >= WARMUP) times.push(performance.now() - t);
}

times.sort((a, b) => a - b);

const pct = (p: number) => times[Math.min(Math.floor(times.length * p), times.length - 1)]!;
const mean = times.reduce((a, b) => a + b, 0) / times.length;

writeFileSync(1, `ts bun receiver: ${COUNT} deliveries, p50 ${pct(0.5).toFixed(3)} ms, p99 ${pct(0.99).toFixed(3)} ms, mean ${mean.toFixed(3)} ms; rss ${before} KiB idle-with-listener ${rssKib()} KiB after\n`);

await hooks.stop();

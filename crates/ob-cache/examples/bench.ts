/** Cost of one `get` on a warm key (a hit) and on a key that always refetches (a miss with an instant fetch). */

import { Cache } from "../../../src/server-cache";

const RUNS = 200_000;
const cache = new Cache<number>();
const hit = { ttlMs: Number.MAX_SAFE_INTEGER / 4, staleMs: Number.MAX_SAFE_INTEGER / 4 };
const miss = { ttlMs: 0, staleMs: 0 };
const fetch = async () => 1;

async function perCallNs(f: () => Promise<object>): Promise<number> {
  for (let i = 0; i < 1_000; i++) await f();
  const start = performance.now();

  for (let i = 0; i < RUNS; i++) await f();

  return ((performance.now() - start) * 1e6) / RUNS;
}

await cache.get("warm", fetch, hit);

const hitNs = await perCallNs(() => cache.get("warm", fetch, hit));
const missNs = await perCallNs(() => cache.get("cold", fetch, miss));

console.log(`ts hit_ns=${hitNs.toFixed(0)} miss_ns=${missNs.toFixed(0)}`);

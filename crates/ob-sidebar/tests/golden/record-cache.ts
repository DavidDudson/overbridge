// Records tests/golden/cache.json from the TypeScript: run it from the repo root with `bun run crates/ob-sidebar/tests/golden/record-cache.ts`.
import { writeFileSync } from "node:fs";
import { cacheIsStale, STALE_CACHE_MS } from "../../../../src/sidebar";
import { cardId, cardLabel } from "../../../../src/top";
import { NOW, pick } from "./record-entries";

const HEADLINES = [undefined, "", "ENG-12", "12", "ENG-12 Add dark mode", "12 feat(ui): add dark mode", "  ENG-12 padded", "#7 fix!: crash"];
const TITLES = [undefined, "", "feat(ui): add dark mode", "Fix!: crash", "feat:", "featuring x", "REVERT(a b): undo", "chore(: odd", "docs: ", "plain title", "test!:x"];
const labels = Array.from({ length: 200 }, () => {
  const cache = { headline: pick(HEADLINES), title: pick(TITLES) };

  const ws = pick(["w1", "ws-2"]);

  return { cache, ws, label: cardLabel(ws, cache), id: cardId(cache) ?? null };
});
const stale = Array.from({ length: 60 }, () => {
  const at = pick([undefined, 0, NOW, NOW - STALE_CACHE_MS, NOW - STALE_CACHE_MS - 1, NOW - 3_600_000]);

  return { at: at ?? null, out: cacheIsStale(at, NOW) };
});

writeFileSync(new URL("./cache.json", import.meta.url), `${JSON.stringify({ labels, stale, staleMs: STALE_CACHE_MS })}\n`);

import type { TokenTotals } from "./usage";

/**
 * Cost in USD: tokens x the price of the model that made the calls. Prices are never built in (they go stale): they
 * come from the root `config.yml` (`prices`), per model, in USD per million tokens. A model with no price gives no
 * cost at all (`undefined`), never 0, so a total can say how many turns it could not price.
 */

/** USD per million tokens. A cache price left out means that kind of token cannot be priced (the cost is then unknown if the model used it). */
export interface ModelPrice {
  input: number;
  output: number;
  /** Cache write with the five-minute lifetime. */
  cacheWrite5m?: number;
  /** Cache write with the one-hour lifetime. */
  cacheWrite1h?: number;
  cacheRead?: number;
}

/** Model name (or a prefix of it, such as `claude-sonnet-5-5`) to its price. */
export type PriceTable = Record<string, ModelPrice>;

/** Token counts the cost reads. */
export type PricedTokens = Pick<TokenTotals, "input" | "output" | "cacheCreate" | "cacheCreate1h" | "cacheRead">;

/** The price of `model`: an exact key, else the longest key that prefixes it (a dated model id matches its undated key). */
export function priceFor(prices: PriceTable, model: string): ModelPrice | undefined {
  const exact = prices[model];

  if (exact) return exact;

  const key = Object.keys(prices)
    .filter((k) => model.startsWith(k))
    .sort((a, b) => b.length - a.length)[0];

  return key === undefined ? undefined : prices[key];
}

const PER_MILLION = 1_000_000;

/** The cost of `t` on one model, or undefined when a kind of token it used has no price. */
export function tokensCost(t: PricedTokens, price: ModelPrice): number | undefined {
  const write5m = Math.max(0, t.cacheCreate - t.cacheCreate1h);

  const parts: [number, number | undefined][] = [
    [t.input, price.input],
    [t.output, price.output],
    [write5m, price.cacheWrite5m],
    [t.cacheCreate1h, price.cacheWrite1h],
    [t.cacheRead, price.cacheRead],
  ];

  let usd = 0;

  for (const [count, per] of parts) {
    if (count === 0) continue;

    if (per === undefined) return undefined;
    usd += (count * per) / PER_MILLION;
  }

  return usd;
}

/** What the cost reads from a usage record: totals, calls by model and, when kept, the totals per model. */
export interface CostInput extends PricedTokens {
  models: Record<string, number>;
  byModel?: Record<string, PricedTokens> | undefined;
}

/**
 * The cost of a usage record in USD. With per-model totals each model is priced on its own; without them (records from
 * before they were kept) the cost is known only when one model made every call. Undefined when any model has no price.
 */
export function usageCost(u: CostInput, prices: PriceTable | undefined): number | undefined {
  if (!prices) return undefined;

  if (u.byModel && Object.keys(u.byModel).length) {
    let sum = 0;

    for (const [model, t] of Object.entries(u.byModel)) {
      const price = priceFor(prices, model);
      const cost = price && tokensCost(t, price);

      if (cost === undefined) return undefined;
      sum += cost;
    }

    return sum;
  }

  const models = Object.keys(u.models);
  const price = models.length === 1 ? priceFor(prices, models[0]!) : undefined;

  return price && tokensCost(u, price);
}

/** `$1.23`, `$0.04`, `<$0.01`: a cost for display; `n/a` when unknown. */
export function formatUsd(usd: number | undefined): string {
  if (usd === undefined) return "n/a";

  if (usd > 0 && usd < 0.01) return "<$0.01";

  return `$${usd.toFixed(2)}`;
}

/** A running cost: dollars of the turns that could be priced, and how many could not. No priced turn means no cost. */
export interface CostTotals {
  usd: number;
  /** Turns (or subagents) priced. */
  priced: number;
  /** Turns with usage that had no price for a model. */
  unpriced: number;
}

export const emptyCost = (): CostTotals => ({ usd: 0, priced: 0, unpriced: 0 });

/** Add one record's cost (undefined = unpriced) into `into`. */
export function addCost(into: CostTotals, usd: number | undefined): void {
  if (usd === undefined) into.unpriced++;
  else {
    into.usd += usd;
    into.priced++;
  }
}

/** The total, or undefined when nothing was priced. */
export const costOf = (c: CostTotals | undefined): number | undefined => (c && c.priced > 0 ? c.usd : undefined);

/** `$1.23` plus a note when some turns had no price: `$1.23 (+3 unpriced)`. */
export function costLabel(c: CostTotals | undefined): string {
  const usd = costOf(c);

  if (usd === undefined) return "n/a";

  return c!.unpriced > 0 ? `${formatUsd(usd)} (+${c!.unpriced} unpriced)` : formatUsd(usd);
}

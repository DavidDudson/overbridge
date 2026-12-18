//! The root config's price table and what a usage record costs at it (`src/prices.ts`).

use serde::Deserialize;

use crate::ordered::Ordered;
use crate::record::{Tokens, Usage};

/// One model's price, USD per million tokens.
#[derive(Debug, Clone, Copy, Deserialize)]
pub struct ModelPrice {
    pub input: f64,
    pub output: f64,
    #[serde(rename = "cacheWrite5m")]
    pub cache_write_5m: Option<f64>,
    #[serde(rename = "cacheWrite1h")]
    pub cache_write_1h: Option<f64>,
    #[serde(rename = "cacheRead")]
    pub cache_read: Option<f64>,
}

/// Model name (or a prefix of it) to its price, in the order the config lists them.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(transparent)]
pub struct Prices(Ordered<ModelPrice>);

impl Prices {
    /// The price of `model`: an exact key, else the longest key that prefixes it.
    #[must_use]
    pub fn price_for(&self, model: &str) -> Option<ModelPrice> {
        if let Some(exact) = self.0.get(model) {
            return Some(*exact);
        }
        self.0
            .iter()
            .filter(|(key, _)| model.starts_with(key))
            .fold(
                None::<(usize, ModelPrice)>,
                |best, (key, price)| match best {
                    Some((len, _)) if len >= key.len() => best,
                    _ => Some((key.len(), *price)),
                },
            )
            .map(|(_, price)| price)
    }
}

const PER_MILLION: f64 = 1_000_000.0;

/// The cost of `t` on one model, or none when a kind of token it used has no price.
#[must_use]
pub fn tokens_cost(item: &Tokens, price: &ModelPrice) -> Option<f64> {
    let write_5m = (item.cache_create - item.cache_create_1h).max(0.0);
    let parts = [
        (item.input, Some(price.input)),
        (item.output, Some(price.output)),
        (write_5m, price.cache_write_5m),
        (item.cache_create_1h, price.cache_write_1h),
        (item.cache_read, price.cache_read),
    ];
    let mut usd = 0.0;
    for (count, per) in parts {
        if count == 0.0 {
            continue;
        }
        usd += count * per? / PER_MILLION;
    }
    Some(usd)
}

/// The cost of a usage record in USD: each model priced on its own with per-model totals, else only when one model made every call.
/// None when any model has no price, or there are no prices.
#[must_use]
pub fn usage_cost(usage: &Usage, prices: Option<&Prices>) -> Option<f64> {
    let prices = prices?;
    if let Some(by_model) = usage.by_model.as_ref().filter(|meta| !meta.is_empty()) {
        let mut sum = 0.0;
        for (model, item) in by_model.iter() {
            sum += tokens_cost(item, &prices.price_for(model)?)?;
        }
        return Some(sum);
    }
    if usage.models.len() != 1 {
        return None;
    }
    let (model, _) = usage.models.iter().next()?;
    tokens_cost(&usage.tokens, &prices.price_for(model)?)
}

/// `CostTotals`: dollars of the turns (or subagents) that could be priced, and how many could not.
#[derive(Debug, Clone, Copy, Default)]
pub struct CostTotals {
    /// Total of the priced records.
    pub usd: f64,
    /// Records priced.
    pub priced: f64,
    /// Records with usage that had no price for a model.
    pub unpriced: f64,
}

impl CostTotals {
    /// `addCost`: add one record's cost (none = unpriced).
    pub fn add(&mut self, usd: Option<f64>) {
        match usd {
            None => self.unpriced += 1.0,
            Some(usd) => {
                self.usd += usd;
                self.priced += 1.0;
            }
        }
    }

    /// `addCostTotals`: add another total in.
    pub fn merge(&mut self, from: &Self) {
        self.usd += from.usd;
        self.priced += from.priced;
        self.unpriced += from.unpriced;
    }

    /// As `JSON.stringify` writes it.
    #[must_use]
    pub fn to_json(&self) -> serde_json::Value {
        let mut meta = serde_json::Map::new();
        meta.insert("usd".to_owned(), crate::num::num(self.usd));
        meta.insert("priced".to_owned(), crate::num::num(self.priced));
        meta.insert("unpriced".to_owned(), crate::num::num(self.unpriced));
        serde_json::Value::Object(meta)
    }
}

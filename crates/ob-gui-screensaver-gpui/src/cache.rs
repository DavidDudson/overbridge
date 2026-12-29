//! Bitmaps kept by what they cost in bytes, the least recently used going first.

use std::collections::HashMap;
use std::hash::Hash;

#[derive(Debug)]
struct Entry<V> {
    value: V,
    bytes: usize,
    used: u64,
}

#[derive(Debug)]
pub(crate) struct Cache<K, V> {
    cap: usize,
    held: usize,
    /// Counts uses; a frame's entries are those used since it began.
    clock: u64,
    frame: u64,
    entries: HashMap<K, Entry<V>>,
}

impl<K: Clone + Eq + Hash, V: Clone> Cache<K, V> {
    pub(crate) fn new(cap: usize) -> Self {
        Self {
            cap,
            held: 0,
            clock: 0,
            frame: 0,
            entries: HashMap::new(),
        }
    }

    pub(crate) const fn begin_frame(&mut self) {
        self.clock = self.clock.saturating_add(1);
        self.frame = self.clock;
    }

    /// The value under `key`, made if it is not held; `make` also says how many bytes it takes.
    pub(crate) fn get_or_insert(&mut self, key: &K, make: impl FnOnce() -> (V, usize)) -> V {
        self.clock = self.clock.saturating_add(1);
        if let Some(entry) = self.entries.get_mut(key) {
            entry.used = self.clock;
            return entry.value.clone();
        }
        let (value, bytes) = make();
        self.held = self.held.saturating_add(bytes);
        let entry = Entry {
            value: value.clone(),
            bytes,
            used: self.clock,
        };
        self.entries.insert(key.clone(), entry);
        value
    }

    /// What no longer fits, never what this frame used: a backdrop over the cap would otherwise be made every frame.
    pub(crate) fn trim(&mut self) -> Vec<V> {
        if self.held <= self.cap {
            return Vec::new();
        }
        let mut old: Vec<(u64, K)> = self
            .entries
            .iter()
            .filter(|(_, entry)| entry.used < self.frame)
            .map(|(key, entry)| (entry.used, key.clone()))
            .collect();
        old.sort_unstable_by_key(|(used, _)| *used);
        old.into_iter()
            .map_while(|(_, key)| {
                if self.held <= self.cap {
                    return None;
                }
                let entry = self.entries.remove(&key)?;
                self.held = self.held.saturating_sub(entry.bytes);
                Some(entry.value)
            })
            .collect()
    }

    pub(crate) fn drain(&mut self) -> impl Iterator<Item = V> + '_ {
        self.held = 0;
        self.entries.drain().map(|(_, entry)| entry.value)
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::Cache;

    fn drawn(cache: &mut Cache<u8, u8>, keys: &[u8]) -> Vec<u8> {
        cache.begin_frame();
        for key in keys {
            cache.get_or_insert(key, || (*key, 10));
        }
        cache.trim()
    }

    #[test]
    fn the_least_recently_used_goes_first() {
        let mut cache = Cache::new(30);

        assert_eq!(drawn(&mut cache, &[1, 2, 3]), Vec::<u8>::new());
        assert_eq!(drawn(&mut cache, &[1]), Vec::<u8>::new());
        assert_eq!(drawn(&mut cache, &[4]), vec![2]);
    }

    #[test]
    fn what_a_frame_uses_stays_though_it_is_over_the_cap() {
        let mut cache = Cache::new(10);

        assert_eq!(drawn(&mut cache, &[1, 2]), Vec::<u8>::new());
        assert_eq!(drawn(&mut cache, &[2]), vec![1]);
    }
}

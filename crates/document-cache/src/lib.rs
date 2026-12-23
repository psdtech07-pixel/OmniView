//! Byte-bounded LRU cache for OmniView document rendering assets.

use std::collections::HashMap;
use std::hash::Hash;

/// Cache hit/miss statistics for diagnostics and benchmarking.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CacheStats {
    pub hits: u64,
    pub misses: u64,
    pub evictions: u64,
    pub entries: usize,
    pub used_bytes: usize,
    pub budget_bytes: usize,
}

#[derive(Debug)]
struct CacheEntry<V> {
    value: V,
    byte_size: usize,
    last_access: u64,
}

/// Safe, `unsafe`-free byte-bounded LRU cache.
#[derive(Debug)]
pub struct LruByteCache<K, V> {
    entries: HashMap<K, CacheEntry<V>>,
    budget_bytes: usize,
    used_bytes: usize,
    clock: u64,
    hits: u64,
    misses: u64,
    evictions: u64,
}

impl<K: Eq + Hash + Clone, V> LruByteCache<K, V> {
    /// Creates a new cache capped at `budget_bytes`.
    pub fn new(budget_bytes: usize) -> Self {
        Self {
            entries: HashMap::new(),
            budget_bytes,
            used_bytes: 0,
            clock: 0,
            hits: 0,
            misses: 0,
            evictions: 0,
        }
    }

    pub fn used_bytes(&self) -> usize {
        self.used_bytes
    }

    pub fn budget_bytes(&self) -> usize {
        self.budget_bytes
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn stats(&self) -> CacheStats {
        CacheStats {
            hits: self.hits,
            misses: self.misses,
            evictions: self.evictions,
            entries: self.entries.len(),
            used_bytes: self.used_bytes,
            budget_bytes: self.budget_bytes,
        }
    }

    /// Inserts `value` accounting for `byte_size`.
    ///
    /// Returns `false` if the single item exceeds the total budget and was not cached.
    pub fn insert(&mut self, key: K, value: V, byte_size: usize) -> bool {
        if byte_size > self.budget_bytes {
            return false;
        }
        if let Some(old) = self.entries.remove(&key) {
            self.used_bytes = self.used_bytes.saturating_sub(old.byte_size);
        }

        while self.used_bytes.saturating_add(byte_size) > self.budget_bytes {
            if !self.evict_lru() {
                break;
            }
        }

        self.clock = self.clock.wrapping_add(1);
        self.used_bytes += byte_size;
        self.entries.insert(
            key,
            CacheEntry {
                value,
                byte_size,
                last_access: self.clock,
            },
        );
        true
    }

    /// Fetches a reference to `key`, promoting it to most-recently-used.
    pub fn get(&mut self, key: &K) -> Option<&V> {
        if let Some(entry) = self.entries.get_mut(key) {
            self.clock = self.clock.wrapping_add(1);
            entry.last_access = self.clock;
            self.hits += 1;
            Some(&entry.value)
        } else {
            self.misses += 1;
            None
        }
    }

    /// Removes a specific entry, freeing its accounted byte usage.
    pub fn remove(&mut self, key: &K) -> Option<V> {
        let removed = self.entries.remove(key)?;
        self.used_bytes = self.used_bytes.saturating_sub(removed.byte_size);
        Some(removed.value)
    }

    /// Evicts every entry matching `predicate` (e.g., all tiles belonging to a closed tab).
    pub fn evict_matching(&mut self, mut predicate: impl FnMut(&K) -> bool) -> usize {
        let keys: Vec<K> = self
            .entries
            .keys()
            .filter(|k| predicate(k))
            .cloned()
            .collect();
        let count = keys.len();
        for key in keys {
            if let Some(removed) = self.entries.remove(&key) {
                self.used_bytes = self.used_bytes.saturating_sub(removed.byte_size);
                self.evictions += 1;
            }
        }
        count
    }

    /// Clears the entire cache immediately.
    pub fn clear(&mut self) {
        self.evictions += self.entries.len() as u64;
        self.entries.clear();
        self.used_bytes = 0;
    }

    fn evict_lru(&mut self) -> bool {
        let oldest_key = self
            .entries
            .iter()
            .min_by_key(|(_, entry)| entry.last_access)
            .map(|(k, _)| k.clone());
        let Some(key) = oldest_key else {
            return false;
        };
        if let Some(removed) = self.entries.remove(&key) {
            self.used_bytes = self.used_bytes.saturating_sub(removed.byte_size);
            self.evictions += 1;
            true
        } else {
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evicts_least_recently_used_within_byte_budget() {
        let mut cache = LruByteCache::new(100);
        assert!(cache.insert("a", 1, 40));
        assert!(cache.insert("b", 2, 40));
        assert_eq!(cache.used_bytes(), 80);

        // Touch "a" so "b" becomes LRU.
        assert_eq!(cache.get(&"a"), Some(&1));

        // Insert "c" (40 bytes) -> must evict "b".
        assert!(cache.insert("c", 3, 40));
        assert_eq!(cache.get(&"b"), None);
        assert_eq!(cache.get(&"a"), Some(&1));
        assert_eq!(cache.get(&"c"), Some(&3));
        assert_eq!(cache.used_bytes(), 80);
        assert_eq!(cache.stats().evictions, 1);

        // Oversized single entry rejected without breaking existing cache.
        assert!(!cache.insert("huge", 9, 200));
        assert_eq!(cache.used_bytes(), 80);
    }

    #[test]
    fn evicts_matching_and_clears() {
        let mut cache = LruByteCache::new(200);
        cache.insert(("doc1", 0), "p0", 20);
        cache.insert(("doc1", 1), "p1", 20);
        cache.insert(("doc2", 0), "p0", 20);

        assert_eq!(cache.evict_matching(|(doc, _)| *doc == "doc1"), 2);
        assert_eq!(cache.len(), 1);
        assert_eq!(cache.used_bytes(), 20);

        cache.clear();
        assert!(cache.is_empty());
        assert_eq!(cache.used_bytes(), 0);
    }
}

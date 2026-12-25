use indexmap::IndexMap;
use parking_lot::Mutex;
use std::hash::Hash;

/// Rows by key, in insertion order.
#[derive(Debug)]
pub(super) struct Table<K, V>(Mutex<IndexMap<K, V>>);

impl<K, V> Default for Table<K, V> {
    fn default() -> Self {
        Self(Mutex::new(IndexMap::new()))
    }
}

impl<K: Hash + Eq + Clone, V: Clone> Table<K, V> {
    pub(super) fn put(&self, key: K, value: V) {
        self.0.lock().insert(key, value);
    }

    pub(super) fn get(&self, key: &K) -> Option<V> {
        self.0.lock().get(key).cloned()
    }

    pub(super) fn keys(&self) -> Vec<K> {
        self.0.lock().keys().cloned().collect()
    }

    pub(super) fn remove(&self, key: &K) -> Option<V> {
        self.0.lock().shift_remove(key)
    }

    pub(super) fn retain(&self, keep: impl Fn(&V) -> bool) {
        self.0.lock().retain(|_, value| keep(value));
    }

    pub(super) fn select(&self, matches: impl Fn(&V) -> bool) -> Vec<V> {
        self.0
            .lock()
            .values()
            .filter(|value| matches(value))
            .cloned()
            .collect()
    }

    pub(super) fn update_where(&self, matches: impl Fn(&V) -> bool, change: impl Fn(&mut V)) {
        self.0
            .lock()
            .values_mut()
            .filter(|value| matches(value))
            .for_each(change);
    }

    /// A row and everything below it.
    pub(super) fn tree(&self, root: &K, parent: impl Fn(&V) -> Option<&K>) -> Vec<V> {
        let rows = self.0.lock();
        let mut tree: IndexMap<&K, &V> = rows.get_key_value(root).into_iter().collect();
        let mut at = 0;
        while let Some(key) = tree.get_index(at).map(|(key, _)| *key) {
            let below = rows.iter().filter(|(_, value)| parent(value) == Some(key));
            tree.extend(below);
            at += 1;
        }
        tree.into_values().cloned().collect()
    }

    /// Removes a row and everything below it, and returns the removed keys.
    pub(super) fn remove_tree(&self, root: &K, parent: impl Fn(&V) -> Option<&K>) -> Vec<K> {
        let mut rows = self.0.lock();
        let mut removed = Vec::new();
        let mut frontier = vec![root.clone()];
        while let Some(key) = frontier.pop() {
            if rows.shift_remove(&key).is_none() {
                continue;
            }
            let below = rows.iter().filter(|(_, value)| parent(value) == Some(&key));
            frontier.extend(below.map(|(key, _)| key.clone()));
            removed.push(key);
        }
        removed
    }
}

//! The `KeyValueStore` trait and `MemoryStore`.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, MutexGuard};

/// One write of a batch: a namespace, a key and a value. A value of `None` deletes the key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Write {
	pub namespace: String,
	pub key: String,
	pub value: Option<Vec<u8>>,
}

impl Write {
	pub fn set(namespace: impl Into<String>, key: impl Into<String>, value: Vec<u8>) -> Self {
		Self {
			namespace: namespace.into(),
			key: key.into(),
			value: Some(value),
		}
	}

	pub fn delete(namespace: impl Into<String>, key: impl Into<String>) -> Self {
		Self {
			namespace: namespace.into(),
			key: key.into(),
			value: None,
		}
	}
}

/// A store of values (bytes) by namespace and key. Use a namespace for each plugin or each type
/// of data (for example `minigame:stats`), so that two plugins do not use the same keys.
///
/// Only the storage worker thread calls a store, one call at a time, in the order of the
/// requests. So a store can block, and needs `Send` but not `Sync`.
pub trait KeyValueStore: Send + 'static {
	/// The value of a key, or `None` if the key has no value.
	fn get(&mut self, namespace: &str, key: &str) -> anyhow::Result<Option<Vec<u8>>>;

	/// Set the value of a key.
	fn set(&mut self, namespace: &str, key: &str, value: &[u8]) -> anyhow::Result<()>;

	/// Remove a key. Returns true if the key had a value.
	fn delete(&mut self, namespace: &str, key: &str) -> anyhow::Result<bool>;

	/// The keys of a namespace, in order.
	fn keys(&mut self, namespace: &str) -> anyhow::Result<Vec<String>>;

	/// The keys and the values of a namespace, in the order of the keys.
	fn entries(&mut self, namespace: &str) -> anyhow::Result<Vec<(String, Vec<u8>)>> {
		let mut entries = Vec::new();
		for key in self.keys(namespace)? {
			if let Some(value) = self.get(namespace, &key)? {
				entries.push((key, value));
			}
		}
		Ok(entries)
	}

	/// Write all values of a batch. A store with transactions writes all of them or none.
	fn write_batch(&mut self, writes: &[Write]) -> anyhow::Result<()> {
		for write in writes {
			match &write.value {
				Some(value) => self.set(&write.namespace, &write.key, value)?,
				None => {
					self.delete(&write.namespace, &write.key)?;
				}
			}
		}
		Ok(())
	}

	/// Make sure that all writes are on disk. The worker calls it before it stops.
	fn flush(&mut self) -> anyhow::Result<()> {
		Ok(())
	}
}

type Namespaces = HashMap<String, BTreeMap<String, Vec<u8>>>;

/// A store in memory. The data is lost when the process stops. The clones of a `MemoryStore`
/// share the same data, so a test can give one clone to a server and read the other.
#[derive(Debug, Clone, Default)]
pub struct MemoryStore {
	data: Arc<Mutex<Namespaces>>,
}

impl MemoryStore {
	pub fn new() -> Self {
		Self::default()
	}

	fn lock(&self) -> MutexGuard<'_, Namespaces> {
		// A panic in another thread cannot leave the maps in a bad state.
		self.data.lock().unwrap_or_else(|e| e.into_inner())
	}

	/// The value of a key, read on this thread.
	pub fn value(&self, namespace: &str, key: &str) -> Option<Vec<u8>> {
		self.lock().get(namespace).and_then(|n| n.get(key)).cloned()
	}

	/// The number of keys in a namespace.
	pub fn len(&self, namespace: &str) -> usize {
		self.lock().get(namespace).map_or(0, BTreeMap::len)
	}
}

impl KeyValueStore for MemoryStore {
	fn get(&mut self, namespace: &str, key: &str) -> anyhow::Result<Option<Vec<u8>>> {
		Ok(self.value(namespace, key))
	}

	fn set(&mut self, namespace: &str, key: &str, value: &[u8]) -> anyhow::Result<()> {
		self.lock().entry(namespace.to_string()).or_default().insert(key.to_string(), value.to_vec());
		Ok(())
	}

	fn delete(&mut self, namespace: &str, key: &str) -> anyhow::Result<bool> {
		Ok(self.lock().get_mut(namespace).is_some_and(|n| n.remove(key).is_some()))
	}

	fn keys(&mut self, namespace: &str) -> anyhow::Result<Vec<String>> {
		Ok(self.lock().get(namespace).map(|n| n.keys().cloned().collect()).unwrap_or_default())
	}

	fn entries(&mut self, namespace: &str) -> anyhow::Result<Vec<(String, Vec<u8>)>> {
		Ok(self.lock().get(namespace).map(|n| n.iter().map(|(k, v)| (k.clone(), v.clone())).collect()).unwrap_or_default())
	}
}

#[cfg(test)]
pub(crate) mod tests {
	use super::*;

	/// The checks that each store must pass.
	pub(crate) fn check_store(store: &mut dyn KeyValueStore) {
		assert_eq!(store.get("a", "x").unwrap(), None);
		store.set("a", "x", b"1").unwrap();
		store.set("a", "w", b"2").unwrap();
		store.set("b", "x", b"3").unwrap();
		store.set("a", "x", b"4").unwrap();
		assert_eq!(store.get("a", "x").unwrap(), Some(b"4".to_vec()));
		assert_eq!(store.get("b", "x").unwrap(), Some(b"3".to_vec()));
		assert_eq!(store.keys("a").unwrap(), ["w", "x"]);
		assert_eq!(store.entries("a").unwrap(), [("w".to_string(), b"2".to_vec()), ("x".to_string(), b"4".to_vec())]);
		assert!(store.delete("a", "w").unwrap());
		assert!(!store.delete("a", "w").unwrap());
		assert_eq!(store.keys("a").unwrap(), ["x"]);
		store.write_batch(&[Write::set("c", "1", b"one".to_vec()), Write::set("c", "2", b"two".to_vec()), Write::delete("a", "x")]).unwrap();
		assert_eq!(store.keys("c").unwrap(), ["1", "2"]);
		assert_eq!(store.get("a", "x").unwrap(), None);
		assert!(store.keys("none").unwrap().is_empty());
		store.flush().unwrap();
	}

	#[test]
	fn memory_store() {
		let store = MemoryStore::new();
		check_store(&mut store.clone());
		assert_eq!(store.value("b", "x"), Some(b"3".to_vec()));
		assert_eq!(store.len("c"), 2);
	}
}

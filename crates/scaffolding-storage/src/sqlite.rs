//! `SqliteStore`: a `KeyValueStore` in one SQLite file.

use crate::store::{KeyValueStore, Write};
use anyhow::Context;
use rusqlite::{Connection, OptionalExtension, params};
use std::path::Path;

/// A store in one SQLite database. All namespaces are in one table (`kv`), with the namespace
/// and the key as the primary key. The database uses write-ahead logging, so a crash does not
/// lose the writes that are complete.
pub struct SqliteStore {
	conn: Connection,
}

impl SqliteStore {
	/// Open the database file, and make it (and its folders) if it does not exist.
	pub fn open(path: impl AsRef<Path>) -> anyhow::Result<Self> {
		let path = path.as_ref();
		if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
			std::fs::create_dir_all(parent).with_context(|| format!("cannot make the folder {}", parent.display()))?;
		}
		let conn = Connection::open(path).with_context(|| format!("cannot open the database {}", path.display()))?;
		conn.pragma_update(None, "journal_mode", "WAL").context("cannot turn on write-ahead logging")?;
		conn.pragma_update(None, "synchronous", "NORMAL").context("cannot set the sync mode")?;
		Self::init(conn)
	}

	/// A database in memory, for tests.
	pub fn open_in_memory() -> anyhow::Result<Self> {
		Self::init(Connection::open_in_memory().context("cannot open a database in memory")?)
	}

	fn init(conn: Connection) -> anyhow::Result<Self> {
		conn.execute_batch(
			"CREATE TABLE IF NOT EXISTS kv (
				namespace TEXT NOT NULL,
				key TEXT NOT NULL,
				value BLOB NOT NULL,
				PRIMARY KEY (namespace, key)
			) WITHOUT ROWID;",
		)
		.context("cannot make the kv table")?;
		Ok(Self {
			conn,
		})
	}
}

fn set(conn: &Connection, namespace: &str, key: &str, value: &[u8]) -> rusqlite::Result<usize> {
	conn.prepare_cached("INSERT INTO kv (namespace, key, value) VALUES (?1, ?2, ?3) ON CONFLICT (namespace, key) DO UPDATE SET value = excluded.value")?
		.execute(params![namespace, key, value])
}

fn delete(conn: &Connection, namespace: &str, key: &str) -> rusqlite::Result<usize> {
	conn.prepare_cached("DELETE FROM kv WHERE namespace = ?1 AND key = ?2")?.execute(params![namespace, key])
}

impl KeyValueStore for SqliteStore {
	fn get(&mut self, namespace: &str, key: &str) -> anyhow::Result<Option<Vec<u8>>> {
		let value = self
			.conn
			.prepare_cached("SELECT value FROM kv WHERE namespace = ?1 AND key = ?2")?
			.query_row(params![namespace, key], |row| row.get(0))
			.optional()?;
		Ok(value)
	}

	fn set(&mut self, namespace: &str, key: &str, value: &[u8]) -> anyhow::Result<()> {
		set(&self.conn, namespace, key, value)?;
		Ok(())
	}

	fn delete(&mut self, namespace: &str, key: &str) -> anyhow::Result<bool> {
		Ok(delete(&self.conn, namespace, key)? > 0)
	}

	fn keys(&mut self, namespace: &str) -> anyhow::Result<Vec<String>> {
		let mut stmt = self.conn.prepare_cached("SELECT key FROM kv WHERE namespace = ?1 ORDER BY key")?;
		let keys = stmt.query_map(params![namespace], |row| row.get(0))?.collect::<rusqlite::Result<Vec<String>>>()?;
		Ok(keys)
	}

	fn entries(&mut self, namespace: &str) -> anyhow::Result<Vec<(String, Vec<u8>)>> {
		let mut stmt = self.conn.prepare_cached("SELECT key, value FROM kv WHERE namespace = ?1 ORDER BY key")?;
		let entries = stmt.query_map(params![namespace], |row| Ok((row.get(0)?, row.get(1)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
		Ok(entries)
	}

	fn write_batch(&mut self, writes: &[Write]) -> anyhow::Result<()> {
		let tx = self.conn.transaction()?;
		for write in writes {
			match &write.value {
				Some(value) => set(&tx, &write.namespace, &write.key, value)?,
				None => delete(&tx, &write.namespace, &write.key)?,
			};
		}
		tx.commit()?;
		Ok(())
	}

	fn flush(&mut self) -> anyhow::Result<()> {
		// Move the write-ahead log into the database file.
		self.conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")?;
		Ok(())
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::store::tests::check_store;

	#[test]
	fn sqlite_store_in_memory() {
		check_store(&mut SqliteStore::open_in_memory().unwrap());
	}

	#[test]
	fn sqlite_file_keeps_the_data() {
		let dir = std::env::temp_dir().join(format!("scaffolding-storage-{}", uuid::Uuid::new_v4()));
		let path = dir.join("sub").join("test.db");
		{
			let mut store = SqliteStore::open(&path).unwrap();
			check_store(&mut store);
		}
		let mut store = SqliteStore::open(&path).unwrap();
		assert_eq!(store.get("b", "x").unwrap(), Some(b"3".to_vec()));
		assert_eq!(store.keys("c").unwrap(), ["1", "2"]);
		drop(store);
		let _ = std::fs::remove_dir_all(dir);
	}
}

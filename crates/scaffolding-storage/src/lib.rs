//! Plugin storage: a key-value store off the game loop, and player attachments that stay after a
//! restart.
//!
//! `StoragePlugin` starts a worker thread with a `KeyValueStore`: by default a SQLite file
//! (`storage.db`, with the `sqlite` feature). The game loop never waits for the disk. Each
//! request goes to the worker, and its result comes back to the game loop through a channel,
//! where a callback gets it with `&mut GameContext`:
//!
//! ```ignore
//! Server::builder(config).plugin(StoragePlugin::new().path("data/storage.db"))
//!
//! scaffolding_storage::save(ctx, "myplugin:warps", "spawn", &warp);
//! scaffolding_storage::load_then(ctx, "myplugin:warps", "spawn", |ctx, result: anyhow::Result<Option<Warp>>| {
//!     // On the game loop again.
//! });
//! ```
//!
//! For player data, use a `StoredAttachment` and no storage code:
//!
//! ```ignore
//! #[derive(Default, Serialize, Deserialize)]
//! struct Coins(u64);
//!
//! impl StoredAttachment for Coins {
//!     const KEY: &'static str = "myplugin:coins";
//! }
//!
//! // In `Plugin::on_enable`:
//! scaffolding_storage::register::<Coins>(ctx);
//! // In a listener: the attachment is a normal attachment.
//! ctx.players.get_mut(player).unwrap().attachments_mut().get_or_insert_with(Coins::default).0 += 1;
//! ```
//!
//! The plugin loads the registered attachments of each player when it joins (it fires
//! `PlayerDataLoaded` when they are there), and saves them when the player leaves, at each
//! autosave, and at shutdown. A player whose load failed is not saved, so its stored values stay.
//!
//! Register `StoragePlugin` before the plugins that use it: plugins stop in the opposite order,
//! so the others can still save while they stop. The storage stops last, and waits until all
//! writes are on disk.
//!
//! The `scaffolding` crate has it as `scaffolding::storage` with the `storage` feature.

mod player;
#[cfg(feature = "sqlite")]
mod sqlite;
mod store;
#[cfg(test)]
mod tests;
mod worker;

pub use player::{PlayerDataLoaded, StoredAttachment, forget, is_enabled, is_loaded, load_all, load_offline, register, save_offline, save_player, save_players};
#[cfg(feature = "sqlite")]
pub use sqlite::SqliteStore;
pub use store::{KeyValueStore, MemoryStore, Write};
pub use worker::Storage;

use log::{error, info, warn};
use scaffolding_core::event::{PlayerJoin, PlayerLeave, Priority, ServerTick};
use scaffolding_core::{GameContext, Plugin};
use serde::Serialize;
use serde::de::DeserializeOwned;
#[cfg(feature = "sqlite")]
use std::path::PathBuf;

/// The default ticks between two autosaves of the online players (5 minutes at 20 TPS).
pub const DEFAULT_AUTOSAVE_INTERVAL: u64 = 6000;

/// The default SQLite file of `StoragePlugin::new`.
#[cfg(feature = "sqlite")]
pub const DEFAULT_PATH: &str = "storage.db";

enum Backend {
	#[cfg(feature = "sqlite")]
	Sqlite(PathBuf),
	Custom(Box<dyn KeyValueStore>),
}

/// The settings of the storage (a resource).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StorageSettings {
	/// The ticks between two saves of the online players. 0 turns the autosave off.
	pub autosave_interval: u64,
}

/// Starts the storage worker, and loads and saves the stored attachments of the players. See
/// the crate documentation.
pub struct StoragePlugin {
	backend: Option<Backend>,
	autosave_interval: u64,
}

impl Default for StoragePlugin {
	fn default() -> Self {
		Self::new()
	}
}

impl StoragePlugin {
	/// A storage in the SQLite file `storage.db` in the working folder. Without the `sqlite`
	/// feature, the storage is in memory, and the data is lost at shutdown.
	pub fn new() -> Self {
		#[cfg(feature = "sqlite")]
		let backend = Backend::Sqlite(PathBuf::from(DEFAULT_PATH));
		#[cfg(not(feature = "sqlite"))]
		let backend = {
			warn!("The storage has no SQLite (the `sqlite` feature is off), so its data is lost at shutdown");
			Backend::Custom(Box::new(MemoryStore::new()))
		};
		Self {
			backend: Some(backend),
			autosave_interval: DEFAULT_AUTOSAVE_INTERVAL,
		}
	}

	/// Use this SQLite file. The plugin makes it, and its folders, if it does not exist.
	#[cfg(feature = "sqlite")]
	pub fn path(mut self, path: impl Into<PathBuf>) -> Self {
		self.backend = Some(Backend::Sqlite(path.into()));
		self
	}

	/// Use another store, for example a `MemoryStore` for tests, or a store of your own.
	pub fn store(mut self, store: impl KeyValueStore) -> Self {
		self.backend = Some(Backend::Custom(Box::new(store)));
		self
	}

	/// The ticks between two saves of the online players. 0 turns the autosave off. The default
	/// is 6000.
	pub fn autosave_interval(mut self, ticks: u64) -> Self {
		self.autosave_interval = ticks;
		self
	}

	fn open(backend: Backend) -> Box<dyn KeyValueStore> {
		match backend {
			#[cfg(feature = "sqlite")]
			Backend::Sqlite(path) => match SqliteStore::open(&path) {
				Ok(store) => {
					info!("Storage: {}", path.display());
					Box::new(store)
				}
				Err(e) => {
					error!("Cannot open the storage {}, so the storage is in memory and its data is lost at shutdown: {e:#}", path.display());
					Box::new(MemoryStore::new())
				}
			},
			Backend::Custom(store) => store,
		}
	}
}

impl Plugin for StoragePlugin {
	fn name(&self) -> &str {
		"storage"
	}

	fn on_enable(&mut self, ctx: &mut GameContext) {
		let Some(backend) = self.backend.take() else {
			warn!("The storage plugin is enabled two times");
			return;
		};
		let storage = match Storage::spawn_boxed(Self::open(backend)) {
			Ok(storage) => storage,
			Err(e) => {
				error!("Cannot start the storage thread, so no plugin data is saved: {e}");
				return;
			}
		};
		ctx.resources.insert(storage);
		ctx.resources.insert(StorageSettings {
			autosave_interval: self.autosave_interval,
		});
		// The load starts before the other listeners of the join run.
		ctx.events.listen::<PlayerJoin>().priority(Priority::LOWEST).handle(|ctx, e| player::start_load(ctx, e.player));
		// The save runs after the other listeners of the leave, so that it has their changes.
		ctx.events.listen::<PlayerLeave>().priority(Priority::MONITOR).handle(|ctx, e| player::save_left(ctx, &e.player));
		ctx.events.on(|ctx, _: &mut ServerTick| {
			let interval = ctx.resources.get::<StorageSettings>().map_or(0, |s| s.autosave_interval);
			if interval > 0 && ctx.tick.is_multiple_of(interval) {
				save_players(ctx);
			}
		});
	}

	fn on_disable(&mut self, ctx: &mut GameContext) {
		let Some(storage) = storage(ctx) else { return };
		let writes = player::all_writes(ctx);
		if !writes.is_empty() {
			let count = writes.len();
			// `close` waits for this write. Its result comes after the game loop stops, so
			// the worker logs the error, and the receiver is dropped.
			drop(storage.run(move |store| {
				store.write_batch(&writes).inspect_err(|e| error!("Cannot save {count} stored player values at shutdown: {e:#}"))
			}));
		}
		storage.close();
		info!("The storage stopped");
	}
}

/// The storage of `StoragePlugin`, or `None` if the plugin is not enabled.
pub fn storage(ctx: &GameContext) -> Option<Storage> {
	ctx.resources.get::<Storage>().cloned()
}

/// Run `f` with the store on the storage thread, then `then` on the game loop with the result.
/// Without `StoragePlugin`, `then` gets an error at the next tick.
pub fn run_then<T: Send + 'static>(
	ctx: &mut GameContext,
	f: impl FnOnce(&mut dyn KeyValueStore) -> anyhow::Result<T> + Send + 'static,
	then: impl FnOnce(&mut GameContext, anyhow::Result<T>) + Send + 'static,
) {
	match storage(ctx) {
		Some(storage) => {
			let rx = storage.run(f);
			ctx.scheduler.spawn_async_then(async move { rx.await.unwrap_or_else(|_| Err(anyhow::anyhow!("the storage request failed"))) }, then);
		}
		None => {
			ctx.scheduler.run_later(1, move |ctx| then(ctx, Err(anyhow::anyhow!("there is no storage (add StoragePlugin)"))));
		}
	}
}

/// Read the bytes of a key, and call `then` on the game loop.
pub fn get_then(ctx: &mut GameContext, namespace: &str, key: &str, then: impl FnOnce(&mut GameContext, anyhow::Result<Option<Vec<u8>>>) + Send + 'static) {
	let (namespace, key) = (namespace.to_string(), key.to_string());
	run_then(ctx, move |store| store.get(&namespace, &key), then);
}

/// Set the bytes of a key. A failed write gives an error in the log.
pub fn set(ctx: &mut GameContext, namespace: &str, key: &str, value: Vec<u8>) {
	write_logged(ctx, Write::set(namespace, key, value));
}

/// Delete a key. A failed delete gives an error in the log.
pub fn delete(ctx: &mut GameContext, namespace: &str, key: &str) {
	write_logged(ctx, Write::delete(namespace, key));
}

fn write_logged(ctx: &mut GameContext, write: Write) {
	let label = format!("{}/{}", write.namespace, write.key);
	run_then(
		ctx,
		move |store| store.write_batch(std::slice::from_ref(&write)),
		move |_, result| {
			if let Err(e) = result {
				error!("Cannot write {label} to the storage: {e:#}");
			}
		},
	);
}

/// Read the keys of a namespace, and call `then` on the game loop.
pub fn keys_then(ctx: &mut GameContext, namespace: &str, then: impl FnOnce(&mut GameContext, anyhow::Result<Vec<String>>) + Send + 'static) {
	let namespace = namespace.to_string();
	run_then(ctx, move |store| store.keys(&namespace), then);
}

/// Read a value (JSON) of a key, and call `then` on the game loop.
pub fn load_then<T: DeserializeOwned + Send + 'static>(ctx: &mut GameContext, namespace: &str, key: &str, then: impl FnOnce(&mut GameContext, anyhow::Result<Option<T>>) + Send + 'static) {
	let (namespace, key) = (namespace.to_string(), key.to_string());
	run_then(
		ctx,
		move |store| Ok(store.get(&namespace, &key)?.map(|bytes| serde_json::from_slice(&bytes)).transpose()?),
		then,
	);
}

/// Write a value (JSON) to a key. The value is serialized now, on the game loop, and written on
/// the storage thread. A failed write gives an error in the log.
pub fn save<T: Serialize + ?Sized>(ctx: &mut GameContext, namespace: &str, key: &str, value: &T) {
	match serde_json::to_vec(value) {
		Ok(bytes) => set(ctx, namespace, key, bytes),
		Err(e) => error!("Cannot serialize {namespace}/{key} for the storage: {e}"),
	}
}

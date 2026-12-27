//! Player attachments that stay after a restart: `StoredAttachment`.

use crate::store::Write;
use crate::{run_then, storage};
use log::{error, warn};
use scaffolding_core::attachment::Attachments;
use scaffolding_core::event::Event;
use scaffolding_core::{GameContext, Player, PlayerId};
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::any::Any;
use uuid::Uuid;

/// An attachment type that the storage loads when a player joins and saves when the player
/// leaves. Register it with `register` (in `Plugin::on_enable`). The value is JSON in the
/// namespace `KEY`, with the UUID of the player as the key.
///
/// ```ignore
/// #[derive(Default, Serialize, Deserialize)]
/// struct Coins(u64);
///
/// impl StoredAttachment for Coins {
///     const KEY: &'static str = "myplugin:coins";
/// }
///
/// scaffolding_storage::register::<Coins>(ctx);
/// ```
pub trait StoredAttachment: Serialize + DeserializeOwned + Any + Send {
	/// The namespace of the values. Use the name of the plugin (`myplugin:coins`), so that two
	/// plugins do not use the same namespace.
	const KEY: &'static str;

	/// The load of a player completed, and the player has a value already (a plugin changed it
	/// before the load). `self` is that value, and `stored` is the value from the store. The
	/// default keeps `stored`. A counter can add the two values, so that no change is lost.
	fn merge(&mut self, stored: Self) {
		*self = stored;
	}
}

/// The load of the stored attachments of a player is complete. Before this event, the player
/// does not have its stored values yet.
#[derive(Debug, Clone)]
pub struct PlayerDataLoaded {
	pub player: PlayerId,
	/// The error, if the load failed. Then the player has no stored values, and the storage does
	/// not save the player when it leaves, so that the stored values stay.
	pub error: Option<String>,
}

impl Event for PlayerDataLoaded {
	fn player(&self) -> Option<PlayerId> {
		Some(self.player)
	}
}

struct StoredType {
	key: &'static str,
	save: fn(&Attachments) -> Option<anyhow::Result<Vec<u8>>>,
	load: fn(&mut Attachments, &[u8]) -> anyhow::Result<()>,
}

fn save_one<T: StoredAttachment>(attachments: &Attachments) -> Option<anyhow::Result<Vec<u8>>> {
	attachments.get::<T>().map(|value| Ok(serde_json::to_vec(value)?))
}

fn load_one<T: StoredAttachment>(attachments: &mut Attachments, bytes: &[u8]) -> anyhow::Result<()> {
	let stored: T = serde_json::from_slice(bytes)?;
	match attachments.get_mut::<T>() {
		Some(current) => current.merge(stored),
		None => {
			attachments.insert(stored);
		}
	}
	Ok(())
}

/// The registered types (a resource).
#[derive(Default)]
pub(crate) struct StoredTypes {
	types: Vec<StoredType>,
}

/// The load state of a player (an attachment).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LoadState {
	Loading,
	Loaded,
	Failed,
}

/// Load and save the attachments of type `T` with the storage. Returns false if another type
/// has the same `KEY`, and then `T` is not added. It does not need `StoragePlugin`: without it,
/// the values stay in memory only.
pub fn register<T: StoredAttachment>(ctx: &mut GameContext) -> bool {
	let types = ctx.resources.get_or_insert_with(StoredTypes::default);
	if types.types.iter().any(|t| t.key == T::KEY) {
		warn!("Two stored attachment types have the key {}, so the second one is not stored", T::KEY);
		return false;
	}
	types.types.push(StoredType {
		key: T::KEY,
		save: save_one::<T>,
		load: load_one::<T>,
	});
	true
}

/// True if the stored attachments of a player are loaded.
pub fn is_loaded(ctx: &GameContext, player: PlayerId) -> bool {
	ctx.players.get(player).and_then(|p| p.get::<LoadState>()) == Some(&LoadState::Loaded)
}

fn keys(ctx: &GameContext) -> Vec<&'static str> {
	ctx.resources.get::<StoredTypes>().map(|t| t.types.iter().map(|t| t.key).collect()).unwrap_or_default()
}

/// Start the load of a player that joined.
pub(crate) fn start_load(ctx: &mut GameContext, player: PlayerId) {
	let keys = keys(ctx);
	let Some(p) = ctx.players.get_mut(player) else { return };
	if keys.is_empty() {
		p.attach(LoadState::Loaded);
		ctx.fire(&mut PlayerDataLoaded {
			player,
			error: None,
		});
		return;
	}
	p.attach(LoadState::Loading);
	let uuid = p.uuid.to_string();
	run_then(
		ctx,
		move |store| {
			let mut values = Vec::with_capacity(keys.len());
			for key in keys {
				values.push((key, store.get(key, &uuid)?));
			}
			Ok(values)
		},
		move |ctx, result| finish_load(ctx, player, result),
	);
}

/// The stored bytes of each registered key of a player.
type LoadedValues = Vec<(&'static str, Option<Vec<u8>>)>;

fn finish_load(ctx: &mut GameContext, player: PlayerId, result: anyhow::Result<LoadedValues>) {
	let Some(types) = ctx.resources.get::<StoredTypes>() else { return };
	let error = match (&result, ctx.players.get_mut(player)) {
		// The player left, and its save did not run.
		(_, None) => return,
		(Ok(values), Some(p)) => {
			for (key, bytes) in values {
				let (Some(t), Some(bytes)) = (types.types.iter().find(|t| t.key == *key), bytes) else { continue };
				if let Err(e) = (t.load)(p.attachments_mut(), bytes) {
					// The other types still load. The stored value of this type stays, because
					// the player has no value to save over it, or has a newer value.
					warn!("Cannot read the stored attachment {key} of {}: {e:#}", p.name);
				}
			}
			p.attach(LoadState::Loaded);
			None
		}
		(Err(e), Some(p)) => {
			error!("Cannot load the stored data of {} ({}), so it is not saved when the player leaves: {e:#}", p.name, p.uuid);
			p.attach(LoadState::Failed);
			Some(format!("{e:#}"))
		}
	};
	ctx.fire(&mut PlayerDataLoaded {
		player,
		error,
	});
}

/// The writes of the stored attachments of a player with loaded data.
fn writes(types: &StoredTypes, player: &Player) -> Vec<Write> {
	if player.get::<LoadState>() != Some(&LoadState::Loaded) {
		return Vec::new();
	}
	let uuid = player.uuid.to_string();
	let mut writes = Vec::new();
	for t in &types.types {
		match (t.save)(player.attachments()) {
			Some(Ok(bytes)) => writes.push(Write::set(t.key, uuid.as_str(), bytes)),
			Some(Err(e)) => error!("Cannot write the stored attachment {} of {}: {e:#}", t.key, player.name),
			// A missing value does not delete the stored value. Use `forget` for that.
			None => {}
		}
	}
	writes
}

fn write_batch(ctx: &mut GameContext, name: String, writes: Vec<Write>) {
	if writes.is_empty() {
		return;
	}
	run_then(
		ctx,
		move |store| store.write_batch(&writes),
		move |_, result| {
			if let Err(e) = result {
				error!("Cannot save the stored data of {name}: {e:#}");
			}
		},
	);
}

/// Save the stored attachments of an online player now. Returns false if the player is not
/// online, or its data is not loaded (then a save could write over the stored values).
pub fn save_player(ctx: &mut GameContext, player: PlayerId) -> bool {
	let Some(p) = ctx.players.get(player) else { return false };
	if p.get::<LoadState>() != Some(&LoadState::Loaded) {
		return false;
	}
	let writes = ctx.resources.get::<StoredTypes>().map(|t| writes(t, p)).unwrap_or_default();
	let name = p.name.clone();
	write_batch(ctx, name, writes);
	true
}

/// Save the stored attachments of a player that left.
pub(crate) fn save_left(ctx: &mut GameContext, player: &Player) {
	let writes = ctx.resources.get::<StoredTypes>().map(|t| writes(t, player)).unwrap_or_default();
	write_batch(ctx, player.name.clone(), writes);
}

/// Save the stored attachments of all online players with loaded data.
pub fn save_players(ctx: &mut GameContext) {
	let ids: Vec<PlayerId> = ctx.players.iter().map(|(id, _)| id).collect();
	for id in ids {
		save_player(ctx, id);
	}
}

/// The stored writes of all online players, in one batch (for the shutdown).
pub(crate) fn all_writes(ctx: &GameContext) -> Vec<Write> {
	let Some(types) = ctx.resources.get::<StoredTypes>() else { return Vec::new() };
	ctx.players.values().flat_map(|p| writes(types, p)).collect()
}

fn decode<T: StoredAttachment>(bytes: Option<Vec<u8>>) -> anyhow::Result<Option<T>> {
	bytes.map(|b| serde_json::from_slice(&b)).transpose().map_err(Into::into)
}

/// Read the stored value of type `T` of a player that can be offline, and call `then` on the
/// game loop. For an online player, read the attachment instead: the stored value can be older.
pub fn load_offline<T: StoredAttachment>(ctx: &mut GameContext, uuid: Uuid, then: impl FnOnce(&mut GameContext, anyhow::Result<Option<T>>) + Send + 'static) {
	let key = uuid.to_string();
	run_then(ctx, move |store| store.get(T::KEY, &key), move |ctx, result| then(ctx, result.and_then(decode::<T>)));
}

/// Write the stored value of type `T` of an offline player. The value of an online player is
/// written again when it leaves, so change its attachment instead.
pub fn save_offline<T: StoredAttachment>(ctx: &mut GameContext, uuid: Uuid, value: &T) {
	let bytes = match serde_json::to_vec(value) {
		Ok(bytes) => bytes,
		Err(e) => {
			error!("Cannot write the stored attachment {} of {uuid}: {e:#}", T::KEY);
			return;
		}
	};
	write_batch(ctx, uuid.to_string(), vec![Write::set(T::KEY, uuid.to_string(), bytes)]);
}

/// Delete the stored value of type `T` of a player. An online player keeps its attachment,
/// which is saved again when it leaves: detach it first.
pub fn forget<T: StoredAttachment>(ctx: &mut GameContext, uuid: Uuid) {
	write_batch(ctx, uuid.to_string(), vec![Write::delete(T::KEY, uuid.to_string())]);
}

/// Read the stored values of type `T` of all players (for example for a leaderboard), and call
/// `then` on the game loop. A value that does not read is left out, with a warning.
pub fn load_all<T: StoredAttachment>(ctx: &mut GameContext, then: impl FnOnce(&mut GameContext, anyhow::Result<Vec<(Uuid, T)>>) + Send + 'static) {
	run_then(
		ctx,
		|store| {
			let entries = store.entries(T::KEY)?;
			Ok(entries
				.into_iter()
				.filter_map(|(key, bytes)| {
					let uuid = Uuid::parse_str(&key).inspect_err(|e| warn!("The stored attachment {} has a bad key {key}: {e}", T::KEY)).ok()?;
					let value = serde_json::from_slice(&bytes).inspect_err(|e| warn!("Cannot read the stored attachment {} of {uuid}: {e}", T::KEY)).ok()?;
					Some((uuid, value))
				})
				.collect())
		},
		then,
	);
}

/// True if the storage plugin is enabled.
pub fn is_enabled(ctx: &GameContext) -> bool {
	storage(ctx).is_some_and(|s| !s.is_closed())
}

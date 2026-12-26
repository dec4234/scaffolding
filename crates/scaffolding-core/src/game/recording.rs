//! The automatic packet recordings (`[recording]`, `GameContext::recording`). See
//! `network::recording`.

use crate::game::GameContext;
use crate::instance::chunk::ChunkPos;
use crate::instance::chunk_coord;
use crate::network::recording::{ChunkArea, RecordingError, RecordingInfo, RecordingScope, session_file};
use crate::player::{Player, PlayerId};
use log::{info, warn};
use std::path::{Path, PathBuf};

/// An automatic recording of one player.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ActiveRecording {
	/// The instance at the start.
	instance: crate::instance::InstanceId,
	/// True if the recording has chunk areas. It stops when the player changes the instance.
	chunks: bool,
}

/// Start a recording of the player in `folder`. With areas, the file gets only their chunks.
fn start(folder: &Path, player: &Player, areas: Vec<ChunkArea>) -> Result<PathBuf, RecordingError> {
	let path = session_file(folder, &player.name, player.connection.id);
	let info = RecordingInfo::new(player.name.clone(), player.uuid).with_entity_id(player.entity_id());
	if areas.is_empty() {
		player.connection.start_recording(path.clone(), info)?;
	} else {
		player.connection.start_recording_in(path.clone(), info, areas)?;
	}
	Ok(path)
}

impl GameContext {
	/// The areas that apply to the player now, or `None` if the scope does not record it.
	fn recording_areas(&self, player: &Player) -> Option<Vec<ChunkArea>> {
		if self.recording.scope == RecordingScope::Off {
			return None;
		}
		let name = self.instances.get(player.instance).and_then(|i| i.name());
		let chunk = ChunkPos::new(chunk_coord(player.position.x), chunk_coord(player.position.z));
		self.recording.scope.areas_for(&player.name, &player.uuid, player.instance, name, chunk)
	}

	/// Start the automatic recording of a joining player before the join packets, so that the
	/// file has the whole join. Give the result to `joined_recording` after the insert.
	pub(crate) fn start_join_recording(&self, player: &Player) -> Option<ActiveRecording> {
		let areas = self.recording_areas(player)?;
		let active = ActiveRecording {
			instance: player.instance,
			chunks: !areas.is_empty(),
		};
		match start(&self.recording.folder, player, areas) {
			Ok(path) => info!("Recording the packets of {} to {}", player.name, path.display()),
			Err(e) => warn!("Cannot record the packets of {}: {e}", player.name),
		}
		// Also after an error, so that the server does not try again in each tick.
		Some(active)
	}

	pub(crate) fn joined_recording(&mut self, player: PlayerId, active: Option<ActiveRecording>) {
		if let Some(active) = active {
			self.recording.active.insert(player, active);
		}
	}

	/// Start and stop the automatic recordings: a player who came into the scope (a new scope, or
	/// a move into a chunk area) gets a recording, and a player who left the scope loses it.
	pub(crate) fn sync_recordings(&mut self) {
		if self.recording.scope == RecordingScope::Off && self.recording.active.is_empty() {
			return;
		}
		let players = &self.players;
		self.recording.active.retain(|id, _| players.contains(*id));
		let ids: Vec<PlayerId> = self.players.iter().map(|(id, _)| id).collect();
		for id in ids {
			let Some(player) = self.players.get(id) else { continue };
			let areas = self.recording_areas(player);
			let active = self.recording.active.get(&id).copied();
			let left = match (&areas, active) {
				(None, Some(_)) => true,
				// A recording of chunk areas is for one instance.
				(Some(_), Some(active)) => active.chunks && active.instance != player.instance,
				_ => false,
			};
			if left {
				if let Some(stopped) = player.connection.stop_recording() {
					info!("Stopped the packet recording {}", stopped.path().display());
				}
				self.recording.active.remove(&id);
				continue;
			}
			// Not in the scope, or a recording runs (also one of a plugin: do not change it).
			if areas.is_none() || active.is_some() || player.connection.is_recording() {
				continue;
			}
			let Some(active) = self.start_join_recording(player) else { continue };
			let started = player.connection.is_recording();
			self.recording.active.insert(id, active);
			// The client has its chunks and entities already: send them again, so that the file
			// has them. Pausing forgets them, and the entity sync removes the entities and spawns
			// them again with the chunks.
			if started
				&& let Some(p) = self.players.get_mut(id)
				&& p.chunks.view().is_some()
				&& !p.chunks.is_paused()
			{
				p.chunks.pause();
				p.chunks.resume();
			}
		}
	}
}

#[cfg(test)]
mod tests {
	use crate::game::tests::{packets, setup};
	use crate::instance::chunk::ChunkPos;
	use crate::network::recording::{ChunkArea, Recording, RecordingScope};
	use crate::player::Vec3;
	use sandstone::protocol::packets::Packet;
	use uuid::Uuid;

	fn folder() -> std::path::PathBuf {
		std::env::temp_dir().join(format!("scaffolding-auto-recording-{}", Uuid::new_v4()))
	}

	#[test]
	fn a_player_scope_records_only_the_listed_players() {
		let (mut ctx, player, _, _rx) = setup(2);
		let folder = folder();
		ctx.recording.folder = folder.clone();
		ctx.recording.scope = RecordingScope::Players(vec!["Somebody".into()]);
		ctx.sync_recordings();
		assert!(!ctx.players.get(player).unwrap().is_recording());

		ctx.recording.scope = RecordingScope::Players(vec!["tester".into()]);
		ctx.sync_recordings();
		assert!(ctx.players.get(player).unwrap().is_recording());
		assert!(ctx.recording.is_automatic(player));

		ctx.recording.scope = RecordingScope::Off;
		ctx.sync_recordings();
		assert!(!ctx.players.get(player).unwrap().is_recording());
		assert!(!ctx.recording.is_automatic(player));
		let _ = std::fs::remove_dir_all(folder);
	}

	#[test]
	fn a_plugin_recording_is_not_changed() {
		let (mut ctx, player, _, _rx) = setup(2);
		let folder = folder();
		ctx.recording.folder = folder.clone();
		ctx.players.get(player).unwrap().start_recording(folder.join("manual.screc")).unwrap();
		ctx.recording.scope = RecordingScope::World;
		ctx.sync_recordings();
		assert!(!ctx.recording.is_automatic(player));
		ctx.recording.scope = RecordingScope::Off;
		ctx.sync_recordings();
		assert!(ctx.players.get(player).unwrap().is_recording());
		let _ = ctx.players.get(player).unwrap().stop_recording();
		let _ = std::fs::remove_dir_all(folder);
	}

	#[tokio::test]
	async fn a_chunk_scope_records_while_the_player_is_in_an_area_and_sends_the_view_again() {
		let (mut ctx, player, [a, b, _], mut rx) = setup(2);
		let folder = folder();
		ctx.recording.folder = folder.clone();
		// The player is at chunk 0, 0. The area is around chunk 10, 0 in instance a.
		ctx.recording.scope = RecordingScope::Chunks(vec![ChunkArea::new(ChunkPos::new(9, -1), ChunkPos::new(11, 1)).in_instance(a)]);
		ctx.sync_recordings();
		assert!(!ctx.players.get(player).unwrap().is_recording());

		packets(&mut rx);
		ctx.players.get_mut(player).unwrap().position = Vec3::new(160.5, -60.0, 0.5);
		ctx.sync_recordings();
		assert!(ctx.players.get(player).unwrap().is_recording());
		ctx.send_chunks();
		assert!(packets(&mut rx).iter().any(|p| matches!(p, Packet::SetCenterChunk(_))), "the view is sent again");

		// The same area in another instance is not in the scope.
		ctx.players.get_mut(player).unwrap().instance = b;
		ctx.sync_recordings();
		assert!(!ctx.players.get(player).unwrap().is_recording());
		ctx.players.get_mut(player).unwrap().instance = a;
		ctx.sync_recordings();
		assert!(ctx.players.get(player).unwrap().is_recording());

		ctx.players.get_mut(player).unwrap().position = Vec3::new(0.5, -60.0, 0.5);
		ctx.sync_recordings();
		assert!(!ctx.players.get(player).unwrap().is_recording());

		// Wait for the writer threads, then read the files.
		for _ in 0..100 {
			let count = std::fs::read_dir(&folder).map_or(0, |d| d.filter_map(Result::ok).filter(|e| Recording::read(e.path()).is_ok()).count());
			if count == 2 {
				break;
			}
			tokio::time::sleep(std::time::Duration::from_millis(20)).await;
		}
		let files = std::fs::read_dir(&folder).unwrap().count();
		assert_eq!(files, 2, "one file for each visit");
		let _ = std::fs::remove_dir_all(folder);
	}
}

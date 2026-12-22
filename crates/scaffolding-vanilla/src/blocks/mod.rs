//! Vanilla placement rules: the states of blocks that depend on the player or on the blocks
//! next to them.
//!
//! - `connect`: fences, walls, glass panes and bars connect to their neighbors, and stairs make
//!   corners.
//! - `openable`: doors (two blocks), trapdoors and fence gates. A player opens and closes them.
//! - `attached`: torches, signs, hanging signs, banners, heads, coral fans, ladders, buttons,
//!   levers and lanterns hang on the block that the player clicked. They break when that block
//!   goes.
//! - `multi`: beds, tall plants (two blocks) and double chests.
//! - `slab`: slabs, and double slabs from two slabs.
//! - `plant`: cocoa, big dripleaf and mushrooms.
//! - `redstone`: buttons, levers and pressure plates, with their timing and sounds.
//! - `facing`: furnaces, pistons, observers, hoppers, rods, repeaters, bells, logs and other
//!   blocks that turn when the player places them.
//! - `item_frame`: item frames and glow item frames. They are entities, not blocks: a player
//!   hangs them on blocks and puts items in them.
//! - `pick`: the pick block key (the middle mouse button) selects the item of a block in the
//!   inventory. In creative mode, the player gets the item if the inventory does not have it.
//! - `container`: chests, barrels, shulker boxes, dispensers, droppers, hoppers and ender
//!   chests open and keep their items. The lids open for all players near them.
//! - `animated`: note blocks, bells and decorated pots play their sounds and animations.
//! - `fluid`: water and lava flow. This is a separate plugin, `FluidPlugin`, and the world
//!   generation uses the same rules.
//! - `bucket`: players fill and empty buckets of water and lava. `FluidPlugin` adds it.
//!
//! Blocks with a `waterlogged` property and no other rule get `WaterloggedRule`: they are in
//! water when the player places them in a water source.
//!
//! `BlocksPlugin` registers all of them, and these listeners:
//!
//! - Item frames and pick block.
//! - The open and close sounds of doors, trapdoors and fence gates, the timing and sounds of
//!   buttons, levers and pressure plates, and entities that press pressure plates.
//! - A block that a rule breaks (`BlockBreakByUpdate`, for example a torch with no block behind
//!   it) drops its item, and the players near it see the break. A waterlogged block leaves its
//!   water. The other half of a door, a bed or a tall plant that a creative player breaks does
//!   not drop an item.
//! - The players near a block that another player breaks see the break.
//!
//! Use `register` to add the rules without the plugin. The listeners need the plugin.

pub mod animated;
pub mod attached;
pub mod bucket;
pub mod connect;
pub mod container;
pub mod facing;
pub mod fluid;
pub mod item_frame;
pub mod multi;
pub mod openable;
pub mod pick;
pub mod plant;
pub mod redstone;
pub mod slab;

#[cfg(test)]
mod tests;

use log::debug;
use sandstone::protocol::game::world::block_physics::collision_shape;
use sandstone::protocol::game::world::block_state_table::BLOCKS;
use sandstone::protocol::game::world::block_states::{AIR, WATER};
use sandstone::protocol::packets::packet_parts::block::BlockFace;
use sandstone::protocol::packets::{Packet, WorldEventPacket};
use sandstone::protocol_types::datatypes::game_types::{Position, WorldEventType};
use scaffolding_core::entity::ai::Random;
use scaffolding_core::event::{BlockBreak, BlockBreakByUpdate};
use scaffolding_core::instance::block::{ALL_FACES, BlockPos, block_index, block_name, face_by_name, face_name, nearest_looking, opposite, property, with_property};
use scaffolding_core::instance::placement::{BlockPlacementRule, PlacementRules, PlacementState, is_face_sturdy};
use scaffolding_core::player::gamemode::GameMode;
use scaffolding_core::ui::Sound;
use scaffolding_core::{GameContext, Instance, InstanceId, PlayerId, Plugin, Priority, Vec3};

/// Registers the vanilla placement rules when it is enabled.
pub struct BlocksPlugin;

impl Plugin for BlocksPlugin {
	fn name(&self) -> &str {
		"vanilla-blocks"
	}

	fn on_enable(&mut self, ctx: &mut GameContext) {
		let count = register(&mut ctx.placement_rules);
		debug!("Registered placement rules for {count} blocks");
		item_frame::register_events(ctx);
		pick::register_events(ctx);
		container::register_events(ctx);
		animated::register_events(ctx);
		openable::register_events(ctx);
		redstone::register_events(ctx);
		register_break_events(ctx);
	}
}

/// The distance at which players see a block break (vanilla `levelEvent`).
const BREAK_EVENT_RANGE: f64 = 64.0;

/// Show the break of a block (the particles and the sound, vanilla level event 2001) to the
/// players near it, except `except`.
fn send_break(ctx: &GameContext, instance: InstanceId, pos: BlockPos, state: i32, except: Option<PlayerId>) {
	let packet = Packet::WorldEvent(WorldEventPacket::new(WorldEventType::BlockBreak, Position::new(pos.x as i64, pos.y as i64, pos.z as i64), state, false));
	let center = center(pos);
	for player in ctx.players.in_instance(instance).filter(|p| Some(p.id) != except) {
		let (dx, dy, dz) = (player.position.x - center.x, player.position.y - center.y, player.position.z - center.z);
		if dx * dx + dy * dy + dz * dz <= BREAK_EVENT_RANGE * BREAK_EVENT_RANGE {
			player.connection.send(packet.clone());
		}
	}
}

/// The center of a block.
fn center(pos: BlockPos) -> Vec3 {
	Vec3::new(pos.x as f64 + 0.5, pos.y as f64 + 0.5, pos.z as f64 + 0.5)
}

/// True for a part of a block with two parts: a door, a bed or a tall plant.
fn is_multi_part(state: i32) -> bool {
	let name = short_name(state);
	name.ends_with("_door") || name.ends_with("_bed") || matches!(property(state, "half"), Some("upper" | "lower"))
}

/// The listeners of block breaks: the break of a block that a rule removed (its water, its item
/// and its particles), and the break particles of a player break for the other players.
fn register_break_events(ctx: &mut GameContext) {
	ctx.events.listen::<BlockBreak>().priority(Priority::MONITOR).ignore_cancelled().handle(|ctx, e| {
		// The client of the player shows the break itself.
		send_break(ctx, e.instance, e.position, e.block, Some(e.player));
	});
	ctx.events.listen::<BlockBreakByUpdate>().priority(Priority::HIGH).handle(|ctx, e| {
		send_break(ctx, e.instance, e.position, e.block, None);
		// Like vanilla `Level.destroyBlock`: the block leaves its fluid.
		if is_true(e.block, "waterlogged")
			&& let Some(world) = ctx.instances.get_mut(e.instance)
			&& world.get_block(e.position).is_some_and(scaffolding_core::instance::block::is_air)
			&& world.set_block(e.position, WATER)
		{
			ctx.update_neighbors(e.instance, e.position);
		}
		if !e.drop_items {
			return;
		}
		// Like vanilla `DoorBlock.playerWillDestroy`: a creative player that breaks one part
		// gets no item from the other part.
		let creative = e.cause.and_then(|id| ctx.players.get(id)).is_some_and(|p| p.game_mode == GameMode::Creative);
		if creative && is_multi_part(e.block) {
			return;
		}
		let Some(item) = crate::block_drops::block_drop(e.block) else { return };
		// Vanilla `Block.popResource`: a random point near the center, and a small random push.
		let mut random = Random::from_counter();
		let mut offset = || random.float() * 0.5 - 0.25;
		let center = center(e.position);
		let at = Vec3::new(center.x + offset(), center.y + offset() - 0.125, center.z + offset());
		let velocity = Vec3::new(random.float() * 0.2 - 0.1, 0.2, random.float() * 0.2 - 0.1);
		crate::death::spawn_item(ctx, e.instance, at, item, velocity);
	});
}

/// Play a block sound at the center of `pos` for the players near it, except `except` (a player
/// whose client plays the sound itself).
pub(crate) fn play_block_sound(ctx: &GameContext, instance: InstanceId, pos: BlockPos, sound: &Sound, except: Option<PlayerId>) {
	let center = center(pos);
	let Some(except) = except else {
		ctx.play_sound(instance, center, sound);
		return;
	};
	let range = sound.audible_distance();
	for player in ctx.players.in_instance(instance).filter(|p| p.id != except) {
		let (dx, dy, dz) = (player.position.x - center.x, player.position.y - center.y, player.position.z - center.z);
		if dx * dx + dy * dy + dz * dz <= range * range {
			player.play_sound_at(sound, center);
		}
	}
}

/// Blocks with a `waterlogged` property and no other rule: they are in water when the player
/// places them in a water source.
pub struct WaterloggedRule;

impl BlockPlacementRule for WaterloggedRule {
	fn block_place(&self, state: &PlacementState) -> Option<i32> {
		Some(waterlog(state, state.block))
	}
}

/// Add the vanilla rules to `rules`. A rule replaces an earlier rule for the same block. Returns
/// the number of blocks that got a rule.
pub fn register(rules: &mut PlacementRules) -> usize {
	let mut count = 0;
	for info in BLOCKS {
		let name = info.name.strip_prefix("minecraft:").unwrap_or(info.name);
		let has = |p: &str| info.properties.iter().any(|(n, _)| *n == p);
		let values = |p: &str| info.properties.iter().find(|(n, _)| *n == p).map_or(&[][..], |(_, v)| *v);
		let registered = if name.ends_with("_fence") && has("north") {
			rules.register(name, connect::FenceRule) as usize
		} else if name.ends_with("_fence_gate") {
			rules.register(name, openable::FenceGateRule) as usize
		} else if values("north").contains(&"low") {
			rules.register(name, connect::WallRule) as usize
		} else if (name.ends_with("_pane") || name.ends_with("_bars")) && has("north") {
			rules.register(name, connect::PaneRule) as usize
		} else if name.ends_with("_stairs") && has("shape") {
			rules.register(name, connect::StairsRule) as usize
		} else if name.ends_with("_door") && has("hinge") {
			rules.register(name, openable::DoorRule) as usize
		} else if name.ends_with("_trapdoor") && has("open") {
			rules.register(name, openable::TrapdoorRule) as usize
		} else if name.ends_with("_bed") && has("part") {
			rules.register(name, multi::BedRule) as usize
		} else if values("half").contains(&"lower") {
			rules.register(name, multi::DoublePlantRule) as usize
		} else if name.ends_with("chest") && values("type").contains(&"single") {
			rules.register(name, multi::ChestRule) as usize
		} else if name.ends_with("_slab") && values("type").contains(&"double") {
			rules.register(name, slab::SlabRule) as usize
		} else if name.ends_with("_hanging_sign") && !name.contains("_wall_") {
			let wall_name = name.replacen("_hanging_sign", "_wall_hanging_sign", 1);
			match scaffolding_core::instance::block::block_by_name(&wall_name) {
				Some(wall) => {
					rules.register(
						name,
						attached::HangingSignRule {
							wall: wall.default_id,
						},
					) as usize
						+ rules.register(&wall_name, attached::WallHangingSignRule) as usize
				}
				None => 0,
			}
		} else if name == "note_block" {
			rules.register(name, animated::NoteBlockRule) as usize
		} else if name == "cocoa" {
			rules.register(name, plant::CocoaRule) as usize
		} else if name == "big_dripleaf" {
			rules.register(name, plant::BigDripleafRule) as usize
		} else if name == "big_dripleaf_stem" {
			rules.register(name, plant::BigDripleafStemRule) as usize
		} else if name == "brown_mushroom" || name == "red_mushroom" {
			rules.register(name, plant::MushroomRule) as usize
		} else if redstone::plate_kind(name).is_some() {
			rules.register(name, redstone::PressurePlateRule) as usize
		} else if name.ends_with("_button") || name == "lever" {
			rules.register(name, attached::FaceAttachedRule) as usize
		} else if name == "ladder" || name == "tripwire_hook" {
			rules.register(name, attached::LadderRule) as usize
		} else if name.ends_with("lantern") && has("hanging") {
			rules.register(name, attached::LanternRule) as usize
		} else if let Some((standing, wall_name, wall)) = attached::standing_and_wall(name) {
			rules.register(name, standing) as usize + rules.register(&wall_name, wall) as usize
		} else if facing::register(rules, name, info) {
			1
		} else if has("waterlogged") && !rules.contains(info.default_id) {
			// A wall block (a wall sign) has the rule of its standing block, which can come later
			// in the table and replaces this rule.
			rules.register(name, WaterloggedRule) as usize
		} else {
			0
		};
		count += registered;
	}
	count
}

/// Where the rules read the blocks next to a block: an instance, or a region of the world
/// generation (the shape updates of generated blocks use the same rules).
pub trait BlockReader {
	/// The block at `pos`, or air if it is not loaded.
	fn block_at(&self, pos: BlockPos) -> i32;
}

impl BlockReader for Instance {
	fn block_at(&self, pos: BlockPos) -> i32 {
		self.get_block(pos).unwrap_or(AIR)
	}
}

/// The state of a block after a change of its neighbors, for the blocks that connect to their
/// neighbors (fences, walls, panes, bars, stairs) or hang on another block (torches, signs,
/// banners, ladders, buttons, levers, lanterns): vanilla `Block.updateFromNeighbourShapes` for
/// these blocks. `None` for another block. Air means that the block breaks.
pub fn neighbor_update(reader: &dyn BlockReader, pos: BlockPos, state: i32) -> Option<i32> {
	connect::neighbor_update(reader, pos, state).or_else(|| attached::neighbor_update(reader, pos, state))
}

/// The block at `pos`, or air if the chunk is not loaded.
pub(crate) fn get(reader: &dyn BlockReader, pos: BlockPos) -> i32 {
	reader.block_at(pos)
}

/// The block name with no namespace, for example `oak_fence`.
pub(crate) fn short_name(state: i32) -> &'static str {
	let name = block_name(state).unwrap_or("");
	name.strip_prefix("minecraft:").unwrap_or(name)
}

/// True if each face of the block is sturdy (vanilla `isSolidRender`, near enough): a full
/// block that is not glass or leaves.
pub(crate) fn is_solid_render(state: i32) -> bool {
	let name = short_name(state);
	if name.ends_with("_leaves") || name.contains("glass") || name == "spawner" || name == "barrier" {
		return false;
	}
	ALL_FACES.into_iter().all(|face| is_face_sturdy(state, face))
}

/// True if two states are of the same block.
pub(crate) fn same_block(a: i32, b: i32) -> bool {
	block_index(a).is_some() && block_index(a) == block_index(b)
}

/// The state with one property changed, or the same state if the block has no such property.
pub(crate) fn set(state: i32, name: &str, value: &str) -> i32 {
	with_property(state, name, value).unwrap_or(state)
}

pub(crate) fn set_bool(state: i32, name: &str, value: bool) -> i32 {
	set(
		state,
		name,
		if value {
			"true"
		} else {
			"false"
		},
	)
}

pub(crate) fn is_true(state: i32, name: &str) -> bool {
	property(state, name) == Some("true")
}

/// The `facing` property as a face.
pub(crate) fn facing(state: i32) -> Option<BlockFace> {
	property(state, "facing").and_then(face_by_name)
}

pub(crate) fn set_facing(state: i32, face: BlockFace) -> i32 {
	set(state, "facing", face_name(face))
}

/// True for air, water and lava: a block that a placed block replaces.
pub(crate) fn is_replaceable(state: i32) -> bool {
	scaffolding_core::instance::block::is_air(state) || matches!(short_name(state), "water" | "lava")
}

/// True if the state has a collision shape (vanilla `isSolid`, near enough). A sign or a banner
/// stands on such a block.
pub(crate) fn is_solid(state: i32) -> bool {
	collision_shape(state).is_none_or(|s| !s.is_empty())
}

/// Set `waterlogged=true` if the block goes in a water source.
pub(crate) fn waterlog(state: &PlacementState, block: i32) -> i32 {
	let water = get(state.instance, state.position);
	if short_name(water) == "water" && property(water, "level") == Some("0") {
		set_bool(block, "waterlogged", true)
	} else {
		block
	}
}

/// The directions to try for a block that hangs on another block, best first (vanilla
/// `getNearestLookingDirections`): the direction to the clicked block, then the directions
/// nearest to the look of the player.
pub(crate) fn looking_directions(state: &PlacementState) -> Vec<BlockFace> {
	let first = opposite(state.face);
	let mut faces = vec![first];
	faces.extend(nearest_looking(state.yaw, state.pitch).into_iter().filter(|f| *f != first));
	faces
}

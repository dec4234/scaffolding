//! Buckets: a player fills an empty bucket from a water or lava source, and empties a water or
//! lava bucket to place the fluid (vanilla `BucketItem`).
//!
//! The client sends a Use Item packet for a right click with a bucket, so the rules run in
//! `ItemUse`. The server finds the block that the player looks at with its own ray (vanilla
//! `getPlayerPOVHitResult`), in the block interaction range of the player:
//!
//! - An empty bucket stops at a fluid source and at blocks. It takes a water or lava source, and
//!   the water of a waterlogged block (vanilla `BucketPickup`).
//! - A water or lava bucket goes through fluids. It puts a source in the block next to the face
//!   that the ray hits. A water bucket puts its water in a waterlogged block that the ray hits.
//!   The fluid destroys a block that is not solid (a flower, a torch), and the block drops its
//!   item. Water boils away in the Nether.
//!
//! In survival mode the bucket changes to the full or empty bucket. In creative mode the player
//! keeps the bucket, and gets a full bucket only if the inventory has none of that kind.
//!
//! The listener runs at `Priority::MONITOR` and skips a cancelled `ItemUse`, so a plugin that
//! protects an area cancels `ItemUse` to stop buckets.
//!
//! Not done: powder snow buckets, buckets of fish and axolotls, cauldrons and dispensers.

use super::fluid::{FluidState, Kind, Pos, drop_block_items, is_container, is_liquid_block, is_solid, relative};
use super::play_block_sound;
use sandstone::protocol::game::world::block_physics::collision_shape;
use sandstone::protocol::game::world::block_states::AIR;
use sandstone::protocol::packets::packet_parts::block::BlockFace;
use scaffolding_core::entity::ai::Random;
use scaffolding_core::event::ItemUse;
use scaffolding_core::instance::block::{BlockPos, is_air, property, with_property};
use scaffolding_core::instance::dimension::DimensionType;
use scaffolding_core::item::ItemStack;
use scaffolding_core::player::gamemode::GameMode;
use scaffolding_core::ui::{Particle, ParticleEffect, Sound, SoundCategory};
use scaffolding_core::{GameContext, Hand, InstanceId, PlayerId, Priority, Vec3};

/// The block interaction range of a player in survival mode (vanilla `block_interaction_range`).
const SURVIVAL_RANGE: f64 = 4.5;
/// The block interaction range of a player in creative mode.
const CREATIVE_RANGE: f64 = 5.0;

pub(crate) fn register_events(ctx: &mut GameContext) {
	ctx.events.listen::<ItemUse>().priority(Priority::MONITOR).ignore_cancelled().handle(use_bucket);
}

/// The fluid in a bucket item: `Some(Kind::Empty)` for an empty bucket, `None` for an item that
/// is not a bucket of this module.
fn bucket_content(item: &str) -> Option<Kind> {
	match item {
		"minecraft:bucket" => Some(Kind::Empty),
		"minecraft:water_bucket" => Some(Kind::Water),
		"minecraft:lava_bucket" => Some(Kind::Lava),
		_ => None,
	}
}

/// The block that a ray hit, and the face of the block where it went in.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Hit {
	pos: Pos,
	face: BlockFace,
}

fn use_bucket(ctx: &mut GameContext, e: &mut ItemUse) {
	let Some(content) = bucket_content(e.item.name()) else { return };
	let Some(player) = ctx.players.get(e.player).filter(|p| !p.is_dead() && p.game_mode != GameMode::Spectator) else {
		return;
	};
	// Vanilla `mayUseItemAt`: a player in adventure mode cannot build.
	if player.game_mode == GameMode::Adventure {
		return;
	}
	let instance = player.instance();
	let creative = player.game_mode == GameMode::Creative;
	let range = if creative {
		CREATIVE_RANGE
	} else {
		SURVIVAL_RANGE
	};
	let eye = player.eye_position();
	let direction = look_direction(player.yaw, player.pitch);
	let Some(world) = ctx.instances.get(instance) else { return };
	let block = |pos: Pos| world.get_block(BlockPos::new(pos.0, pos.1, pos.2));
	let Some(hit) = ray(&block, eye, direction, range, content == Kind::Empty) else { return };
	let border = world.world_border();
	let at = BlockPos::new(hit.pos.0, hit.pos.1, hit.pos.2);
	let next = relative(hit.pos, hit.face);
	if !border.contains_block(at) || !border.contains_block(BlockPos::new(next.0, next.1, next.2)) {
		return;
	}
	let nether = world.dimension_type.name == DimensionType::THE_NETHER.name;
	if content == Kind::Empty {
		if let Some(filled) = pick_up(ctx, instance, hit.pos, e.player) {
			fill_bucket(ctx, e.player, e.hand, &e.item, filled, creative);
		}
		return;
	}
	let target_state = block(hit.pos).unwrap_or(AIR);
	let target = if content == Kind::Water && is_container(target_state) {
		hit.pos
	} else {
		next
	};
	if empty_contents(ctx, instance, target, content, Some(hit), nether, e.player) && !creative {
		set_hand(ctx, e.player, e.hand, ItemStack::of("bucket"));
	}
}

/// The direction that a player looks in, from its yaw and pitch in degrees.
pub(crate) fn look_direction(yaw: f32, pitch: f32) -> Vec3 {
	let (yaw, pitch) = ((yaw as f64).to_radians(), (pitch as f64).to_radians());
	Vec3::new(-yaw.sin() * pitch.cos(), -pitch.sin(), yaw.cos() * pitch.cos())
}

const FULL: [f64; 6] = [0.0, 0.0, 0.0, 1.0, 1.0, 1.0];

/// The boxes of a block that stop a ray, in the block's own coordinates. The server has no
/// outline shapes, so it uses the collision shape, clamped to the block. The ray goes through a
/// block with no collision (a flower, a torch, grass): their outlines are small, and the fluid
/// replaces them when the ray hits the block below. Fluids do not stop the ray here.
fn block_boxes(state: i32) -> Vec<[f64; 6]> {
	if is_air(state) || is_liquid_block(state) {
		return Vec::new();
	}
	match collision_shape(state) {
		Some(boxes) => boxes.iter().map(|b| [b[0].max(0.0), b[1].max(0.0), b[2].max(0.0), b[3].min(1.0), b[4].min(1.0), b[5].min(1.0)]).collect(),
		None => vec![FULL],
	}
}

/// The box of a fluid source (vanilla `FluidState.getShape`): 8/9 high, or a full block if the
/// same fluid is above it.
fn source_box(state: i32, above: i32) -> Option<[f64; 6]> {
	let fluid = FluidState::of(state);
	if fluid.kind == Kind::Empty || !fluid.source {
		return None;
	}
	let height = if FluidState::of(above).kind == fluid.kind {
		1.0
	} else {
		fluid.amount as f64 / 9.0
	};
	Some([0.0, 0.0, 0.0, 1.0, height, 1.0])
}

/// The distance along the ray where it goes into a box, and the face where it goes in. `origin`
/// is in the block's own coordinates. A ray that starts in the box hits it at once, on the face
/// that looks back at the player (vanilla `VoxelShape.clip`).
fn clip_box(b: &[f64; 6], origin: [f64; 3], direction: [f64; 3], max: f64) -> Option<(f64, BlockFace)> {
	let mut near = f64::NEG_INFINITY;
	let mut far = f64::INFINITY;
	let mut near_axis = 0;
	for axis in 0..3 {
		let (lo, hi) = (b[axis], b[axis + 3]);
		if direction[axis].abs() < 1e-12 {
			if origin[axis] < lo || origin[axis] > hi {
				return None;
			}
			continue;
		}
		let mut t0 = (lo - origin[axis]) / direction[axis];
		let mut t1 = (hi - origin[axis]) / direction[axis];
		if t0 > t1 {
			std::mem::swap(&mut t0, &mut t1);
		}
		if t0 > near {
			near = t0;
			near_axis = axis;
		}
		far = far.min(t1);
	}
	if near > far || far < 0.0 || near > max {
		return None;
	}
	let axis = if near < 0.0 {
		// Inside the box: the face toward the player on the main axis of the ray.
		(0..3).max_by(|&a, &b| direction[a].abs().total_cmp(&direction[b].abs())).unwrap_or(1)
	} else {
		near_axis
	};
	let face = match (axis, direction[axis] > 0.0) {
		(0, true) => BlockFace::West,
		(0, false) => BlockFace::East,
		(1, true) => BlockFace::Bottom,
		(1, false) => BlockFace::Top,
		(_, true) => BlockFace::North,
		(_, false) => BlockFace::South,
	};
	Some((near.max(0.0), face))
}

/// Find the first block on a ray from `origin` in `direction` (a unit vector), up to `range`
/// blocks (vanilla `BlockGetter.clip`). With `sources`, a fluid source also stops the ray.
/// `block` gives `None` for a block that is not loaded, and the ray stops there with no hit.
fn ray(block: &dyn Fn(Pos) -> Option<i32>, origin: Vec3, direction: Vec3, range: f64, sources: bool) -> Option<Hit> {
	ray_hit(block, origin, direction, range, sources).map(|(pos, face, _)| Hit {
		pos,
		face,
	})
}

/// The same as `ray`, but give the block, the face and the distance along the ray to the hit
/// point.
pub(crate) fn ray_hit(block: &dyn Fn(Pos) -> Option<i32>, origin: Vec3, direction: Vec3, range: f64, sources: bool) -> Option<(Pos, BlockFace, f64)> {
	let o = [origin.x, origin.y, origin.z];
	let d = [direction.x, direction.y, direction.z];
	let mut cell = [o[0].floor() as i32, o[1].floor() as i32, o[2].floor() as i32];
	let mut step = [0i32; 3];
	let mut next = [f64::INFINITY; 3];
	let mut delta = [f64::INFINITY; 3];
	for axis in 0..3 {
		if d[axis] > 0.0 {
			step[axis] = 1;
			delta[axis] = 1.0 / d[axis];
			next[axis] = (cell[axis] as f64 + 1.0 - o[axis]) / d[axis];
		} else if d[axis] < 0.0 {
			step[axis] = -1;
			delta[axis] = -1.0 / d[axis];
			next[axis] = (cell[axis] as f64 - o[axis]) / d[axis];
		}
	}
	// A ray of 5 blocks crosses at most 3 * 6 cells.
	for _ in 0..64 {
		let pos = (cell[0], cell[1], cell[2]);
		let state = block(pos)?;
		let local = [o[0] - cell[0] as f64, o[1] - cell[1] as f64, o[2] - cell[2] as f64];
		let mut boxes = block_boxes(state);
		if sources && let Some(b) = source_box(state, block(relative(pos, BlockFace::Top)).unwrap_or(AIR)) {
			boxes.push(b);
		}
		let best = boxes.iter().filter_map(|b| clip_box(b, local, d, range)).min_by(|a, b| a.0.total_cmp(&b.0));
		if let Some((distance, face)) = best {
			return Some((pos, face, distance));
		}
		let axis = (0..3).min_by(|&a, &b| next[a].total_cmp(&next[b])).unwrap_or(0);
		if next[axis] > range {
			return None;
		}
		cell[axis] += step[axis];
		next[axis] += delta[axis];
	}
	None
}

fn get(ctx: &GameContext, instance: InstanceId, pos: Pos) -> Option<i32> {
	ctx.instances.get(instance)?.get_block(BlockPos::new(pos.0, pos.1, pos.2))
}

/// Set a block and update its neighbors, so the fluid gets its ticks. Returns false if the block
/// is not loaded or did not change.
fn set(ctx: &mut GameContext, instance: InstanceId, pos: Pos, state: i32, player: PlayerId) -> bool {
	let at = BlockPos::new(pos.0, pos.1, pos.2);
	let Some(world) = ctx.instances.get_mut(instance) else { return false };
	if world.get_block(at).is_none() || !world.set_block(at, state) {
		return false;
	}
	ctx.update_neighbors_from(instance, at, Some(player));
	true
}

/// Play a bucket sound for the players near `pos`, except `player`, whose client plays it.
fn bucket_sound(ctx: &GameContext, instance: InstanceId, pos: Pos, name: &str, player: PlayerId) {
	let sound = Sound::new(name).category(SoundCategory::Blocks).volume(1.0).pitch(1.0);
	play_block_sound(ctx, instance, BlockPos::new(pos.0, pos.1, pos.2), &sound, Some(player));
}

/// Take the fluid at `pos` (vanilla `BucketPickup.pickupBlock`). Returns the full bucket, or
/// `None` if there is nothing to take.
fn pick_up(ctx: &mut GameContext, instance: InstanceId, pos: Pos, player: PlayerId) -> Option<&'static str> {
	let state = get(ctx, instance, pos)?;
	let fluid = FluidState::of(state);
	let (new, filled, sound) = if is_liquid_block(state) && fluid.source {
		match fluid.kind {
			Kind::Water => (AIR, "water_bucket", "minecraft:item.bucket.fill"),
			Kind::Lava => (AIR, "lava_bucket", "minecraft:item.bucket.fill_lava"),
			Kind::Empty => return None,
		}
	} else if property(state, "waterlogged") == Some("true") {
		(with_property(state, "waterlogged", "false")?, "water_bucket", "minecraft:item.bucket.fill")
	} else {
		return None;
	};
	if !set(ctx, instance, pos, new, player) {
		return None;
	}
	bucket_sound(ctx, instance, pos, sound, player);
	Some(filled)
}

/// Put a source of `content` at `pos` (vanilla `BucketItem.emptyContents`). If the block cannot
/// take it, try the block next to the face of `hit`. Returns true if the bucket is empty now.
fn empty_contents(ctx: &mut GameContext, instance: InstanceId, pos: Pos, content: Kind, hit: Option<Hit>, nether: bool, player: PlayerId) -> bool {
	let Some(state) = get(ctx, instance, pos) else { return false };
	let replaceable = !is_solid(state);
	let container_takes = content == Kind::Water && property(state, "waterlogged") == Some("false");
	let can_place = is_air(state) || replaceable || container_takes;
	if !can_place {
		return match hit {
			Some(hit) => empty_contents(ctx, instance, relative(hit.pos, hit.face), content, None, nether, player),
			None => false,
		};
	}
	// Vanilla `water_evaporates`: water boils away in the Nether.
	if nether && content == Kind::Water {
		let mut random = Random::from_counter();
		let pitch = 2.6 + (random.float() - random.float()) * 0.8;
		let sound = Sound::new("minecraft:block.fire.extinguish").category(SoundCategory::Blocks).volume(0.5).pitch(pitch as f32);
		play_block_sound(ctx, instance, BlockPos::new(pos.0, pos.1, pos.2), &sound, Some(player));
		let center = Vec3::new(pos.0 as f64 + 0.5, pos.1 as f64 + 0.5, pos.2 as f64 + 0.5);
		ctx.spawn_particle(instance, center, &ParticleEffect::new(Particle::LargeSmoke).count(8).offset(0.5, 0.5, 0.5));
		return true;
	}
	let empty_sound = match content {
		Kind::Lava => "minecraft:item.bucket.empty_lava",
		_ => "minecraft:item.bucket.empty",
	};
	if container_takes {
		let Some(new) = with_property(state, "waterlogged", "true") else { return false };
		if !set(ctx, instance, pos, new, player) {
			return false;
		}
		bucket_sound(ctx, instance, pos, empty_sound, player);
		return true;
	}
	if replaceable && !is_liquid_block(state) && !is_air(state) {
		drop_block_items(ctx, instance, pos, state);
	}
	let source = FluidState::source(content, false).legacy_block();
	// A source of the same fluid is already there: the bucket is still empty after it.
	if !set(ctx, instance, pos, source, player) && !(is_liquid_block(state) && FluidState::of(state).source) {
		return false;
	}
	bucket_sound(ctx, instance, pos, empty_sound, player);
	true
}

/// Set the item in a hand of a player.
fn set_hand(ctx: &mut GameContext, player: PlayerId, hand: Hand, item: Option<ItemStack>) {
	if let Some(p) = ctx.players.get_mut(player) {
		let slot = p.hand_slot(hand);
		p.inventory_mut().set(slot, item);
	}
}

/// Give the full bucket for an empty bucket in `hand` (vanilla `ItemUtils.createFilledResult`).
fn fill_bucket(ctx: &mut GameContext, player: PlayerId, hand: Hand, held: &ItemStack, filled: &str, creative: bool) {
	let Some(filled) = ItemStack::of(filled) else { return };
	let Some(p) = ctx.players.get_mut(player) else { return };
	if creative {
		let name = filled.name().to_string();
		if p.inventory().count_items(|i| i.name() == name) == 0 && p.inventory_mut().add_item(filled).is_some() {
			log::debug!("No room for a full bucket in the inventory of a creative player");
		}
		return;
	}
	if held.count() <= 1 {
		let slot = p.hand_slot(hand);
		p.inventory_mut().set(slot, filled);
		return;
	}
	let slot = p.hand_slot(hand);
	p.inventory_mut().set(slot, held.copy_with_count(held.count() - 1));
	if let Some(left) = p.inventory_mut().add_item(filled) {
		ctx.drop_item(player, left);
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::FluidPlugin;
	use sandstone::protocol::game::world::block_states::{LAVA, STONE, WATER};
	use sandstone::protocol::packets::packet_parts::player::UseItemHand;
	use sandstone::protocol::packets::{Packet, UseItemPacket};
	use sandstone::protocol_types::datatypes::var_types::VarInt;
	use scaffolding_core::instance::block::default_state;
	use scaffolding_core::instance::generator::{FlatGenerator, FlatLayer};
	use scaffolding_core::testing;
	use scaffolding_core::{ChunkPos, Instance, Plugin};

	fn floor(pos: Pos) -> Option<i32> {
		Some(if pos.1 < 0 { STONE } else { AIR })
	}

	#[test]
	fn the_ray_hits_the_top_of_the_floor() {
		let down = look_direction(0.0, 90.0);
		let hit = ray(&floor, Vec3::new(0.5, 1.62, 0.5), down, 4.5, false).unwrap();
		assert_eq!(hit, Hit { pos: (0, -1, 0), face: BlockFace::Top });
		let ahead = look_direction(0.0, 45.0);
		let hit = ray(&floor, Vec3::new(0.5, 1.62, 0.5), ahead, 4.5, false).unwrap();
		assert_eq!(hit, Hit { pos: (0, -1, 2), face: BlockFace::Top }, "yaw 0 looks to +z");
		assert!(ray(&floor, Vec3::new(0.5, 1.62, 0.5), look_direction(0.0, 0.0), 4.5, false).is_none(), "no block ahead");
		assert!(ray(&floor, Vec3::new(0.5, 10.0, 0.5), down, 4.5, false).is_none(), "out of range");
	}

	#[test]
	fn only_an_empty_bucket_stops_at_a_source() {
		let flowing = with_property(WATER, "level", "3").unwrap();
		let world = move |pos: Pos| {
			Some(match pos.1 {
				..-1 => STONE,
				-1 => WATER,
				0 if pos.2 == 1 => flowing,
				_ => AIR,
			})
		};
		let down = look_direction(0.0, 90.0);
		let at = Vec3::new(0.5, 1.62, 0.5);
		assert_eq!(ray(&world, at, down, 4.5, true).unwrap().pos, (0, -1, 0), "the empty bucket takes the source");
		assert_eq!(ray(&world, at, down, 4.5, false).unwrap().pos, (0, -2, 0), "a full bucket goes through water");
		let over_flowing = Vec3::new(0.5, 1.62, 1.5);
		assert_eq!(ray(&world, over_flowing, down, 4.5, true).unwrap().pos, (0, -1, 1), "flowing water does not stop the ray");
	}

	#[test]
	fn the_ray_goes_through_a_torch_and_hits_the_side_of_a_block() {
		let torch = default_state("torch").unwrap();
		let world = move |pos: Pos| Some(if pos == (0, 1, 2) { torch } else if pos == (0, 1, 3) { STONE } else { AIR });
		let south = look_direction(0.0, 0.0);
		assert_eq!(ray(&world, Vec3::new(0.5, 1.5, 0.5), south, 4.5, false).unwrap(), Hit { pos: (0, 1, 3), face: BlockFace::North });
	}

	/// A flat stone world with the fluid plugin, and a player on the floor at (0.5, -60, 0.5).
	fn world(dimension: DimensionType, game_mode: GameMode) -> (GameContext, InstanceId, PlayerId) {
		let mut ctx = testing::context();
		let mut instance = Instance::new(dimension, FlatGenerator::new(&dimension, &[FlatLayer::new(STONE, 4)], "minecraft:plains"));
		for x in -1..=1 {
			for z in -1..=1 {
				instance.load_chunk(ChunkPos::new(x, z));
			}
		}
		let y = dimension.min_y + 4;
		let instance = ctx.instances.add(instance);
		let (player, _client) = testing::add_player(&mut ctx, "Steve", instance, Vec3::new(0.5, y as f64, 0.5), game_mode);
		testing::confirm_teleport(&mut ctx, player);
		FluidPlugin.on_enable(&mut ctx);
		(ctx, instance, player)
	}

	fn hold(ctx: &mut GameContext, player: PlayerId, item: &str) {
		let p = ctx.players.get_mut(player).unwrap();
		let slot = p.hand_slot(Hand::Main);
		p.inventory_mut().set(slot, ItemStack::of(item));
	}

	fn held(ctx: &GameContext, player: PlayerId) -> Option<String> {
		ctx.players.get(player).unwrap().item_in_hand(Hand::Main).map(|i| i.name().to_string())
	}

	/// Right click with yaw 0 and pitch 45: the ray hits the floor two blocks to the south.
	fn use_item(ctx: &mut GameContext, player: PlayerId) {
		testing::receive(ctx, player, Packet::UseItem(UseItemPacket::new(UseItemHand::MainHand, VarInt(1), 0.0, 45.0)));
	}

	fn block(ctx: &GameContext, instance: InstanceId, pos: BlockPos) -> i32 {
		ctx.instances.get(instance).unwrap().get_block(pos).unwrap()
	}

	#[test]
	fn a_player_places_and_takes_water_and_lava() {
		let (mut ctx, instance, player) = world(DimensionType::OVERWORLD, GameMode::Survival);
		let target = BlockPos::new(0, -60, 2);
		hold(&mut ctx, player, "water_bucket");
		use_item(&mut ctx, player);
		assert_eq!(block(&ctx, instance, target), WATER);
		assert_eq!(held(&ctx, player).as_deref(), Some("minecraft:bucket"));

		use_item(&mut ctx, player);
		assert_eq!(block(&ctx, instance, target), AIR, "the empty bucket takes the source");
		assert_eq!(held(&ctx, player).as_deref(), Some("minecraft:water_bucket"));

		hold(&mut ctx, player, "lava_bucket");
		use_item(&mut ctx, player);
		assert_eq!(block(&ctx, instance, target), LAVA);
		for _ in 0..40 {
			testing::tick(&mut ctx);
		}
		assert_eq!(FluidState::of(block(&ctx, instance, BlockPos::new(0, -60, 3))).kind, Kind::Lava, "the lava flows");
		hold(&mut ctx, player, "bucket");
		use_item(&mut ctx, player);
		assert_eq!(block(&ctx, instance, target), AIR);
		assert_eq!(held(&ctx, player).as_deref(), Some("minecraft:lava_bucket"));
	}

	#[test]
	fn water_destroys_a_torch_and_fills_a_waterlogged_block() {
		let (mut ctx, instance, player) = world(DimensionType::OVERWORLD, GameMode::Survival);
		let target = BlockPos::new(0, -60, 2);
		let torch = default_state("torch").unwrap();
		ctx.instances.get_mut(instance).unwrap().set_block(target, torch);
		hold(&mut ctx, player, "water_bucket");
		use_item(&mut ctx, player);
		assert_eq!(block(&ctx, instance, target), WATER, "the ray goes through the torch, and the water goes in its place");
		assert!(!ctx.entities.is_empty(), "the torch drops its item");

		let (mut ctx, instance, player) = world(DimensionType::OVERWORLD, GameMode::Survival);
		let slab = default_state("oak_slab").unwrap();
		ctx.instances.get_mut(instance).unwrap().set_block(target, slab);
		hold(&mut ctx, player, "water_bucket");
		use_item(&mut ctx, player);
		assert_eq!(property(block(&ctx, instance, target), "waterlogged"), Some("true"));
		use_item(&mut ctx, player);
		assert_eq!(property(block(&ctx, instance, target), "waterlogged"), Some("false"), "the bucket takes the water back");
	}

	#[test]
	fn creative_keeps_the_bucket_and_water_boils_in_the_nether() {
		let (mut ctx, instance, player) = world(DimensionType::OVERWORLD, GameMode::Creative);
		hold(&mut ctx, player, "water_bucket");
		use_item(&mut ctx, player);
		assert_eq!(block(&ctx, instance, BlockPos::new(0, -60, 2)), WATER);
		assert_eq!(held(&ctx, player).as_deref(), Some("minecraft:water_bucket"), "creative keeps the full bucket");

		let (mut ctx, instance, player) = world(DimensionType::THE_NETHER, GameMode::Survival);
		hold(&mut ctx, player, "water_bucket");
		use_item(&mut ctx, player);
		assert_eq!(block(&ctx, instance, BlockPos::new(0, 4, 2)), AIR, "the water boils away");
		assert_eq!(held(&ctx, player).as_deref(), Some("minecraft:bucket"));
	}

	#[test]
	fn adventure_mode_cannot_use_buckets() {
		let (mut ctx, instance, player) = world(DimensionType::OVERWORLD, GameMode::Adventure);
		hold(&mut ctx, player, "water_bucket");
		use_item(&mut ctx, player);
		assert_eq!(block(&ctx, instance, BlockPos::new(0, -60, 2)), AIR);
	}

	#[test]
	fn bucket_items() {
		assert_eq!(bucket_content("minecraft:bucket"), Some(Kind::Empty));
		assert_eq!(bucket_content("minecraft:lava_bucket"), Some(Kind::Lava));
		assert_eq!(bucket_content("minecraft:milk_bucket"), None);
		assert_eq!(FluidState::source(Kind::Lava, false).legacy_block(), LAVA);
	}
}

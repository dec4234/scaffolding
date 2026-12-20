//! Buttons, levers and pressure plates: the blocks that a player or an entity switches on. They
//! have the vanilla timing and sounds, and `signal` gives their redstone signal for the redstone
//! simulation (not yet in Scaffolding).
//!
//! - A button stays pressed for 30 ticks (wood) or 20 ticks (stone), with a scheduled block tick.
//! - A lever stays on or off until the next use.
//! - A pressure plate goes down when an entity touches it, and it checks again each 20 ticks (10
//!   ticks for the weighted plates). Wooden plates detect all entities, stone plates only
//!   players and mobs. The weighted plates give a signal from the number of entities.

use super::{BlockReader, get, is_true, play_block_sound, set, set_bool, short_name};
use sandstone::protocol::game::world::block_states::AIR;
use sandstone::protocol::packets::packet_parts::block::BlockFace;
use scaffolding_core::entity::physics::Aabb;
use scaffolding_core::event::{BlockTick, BlockUse, ServerTick};
use scaffolding_core::instance::block::{BlockPos, property};
use scaffolding_core::instance::placement::{BlockPlacementRule, PlacementState, UpdateState, can_support_center, face_covers};
use scaffolding_core::player::gamemode::GameMode;
use scaffolding_core::ui::{Sound, SoundCategory};
use scaffolding_core::{GameContext, InstanceId, Priority, Vec3};
use std::collections::BTreeSet;

/// The sounds of a kind of wood or metal (vanilla `BlockSetType`), as the name part of the sound
/// events: `block.<set>_button.click_on`.
pub(crate) fn sound_set(name: &str) -> &'static str {
	if name.starts_with("iron_") || name == "heavy_weighted_pressure_plate" || name == "light_weighted_pressure_plate" {
		"iron"
	} else if name.contains("copper") {
		"copper"
	} else if name.starts_with("bamboo") {
		"bamboo_wood"
	} else if name.starts_with("cherry") {
		"cherry_wood"
	} else if name.starts_with("crimson") || name.starts_with("warped") {
		"nether_wood"
	} else if name.starts_with("stone") || name.starts_with("polished_blackstone") {
		"stone"
	} else {
		"wooden"
	}
}

/// A block sound with the `Blocks` category.
pub(crate) fn block_sound(name: String, volume: f32, pitch: f32) -> Sound {
	Sound::new(name).category(SoundCategory::Blocks).volume(volume).pitch(pitch)
}

fn is_button(name: &str) -> bool {
	name.ends_with("_button")
}

/// The ticks that a button stays pressed: 30 for wood, 20 for stone.
pub fn button_press_ticks(name: &str) -> u32 {
	if sound_set(name) == "stone" {
		20
	} else {
		30
	}
}

fn button_sound(name: &str, on: bool) -> Sound {
	let click = if on {
		"click_on"
	} else {
		"click_off"
	};
	block_sound(format!("minecraft:block.{}_button.{click}", sound_set(name)), 1.0, 1.0)
}

/// The vanilla lever sound: volume 0.3, pitch 0.6 for on and 0.5 for off.
fn lever_sound(on: bool) -> Sound {
	block_sound(
		"minecraft:block.lever.click".into(),
		0.3,
		if on {
			0.6
		} else {
			0.5
		},
	)
}

/// What a pressure plate detects (vanilla `PressurePlateBlock.Sensitivity` and the weighted
/// plates).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlateKind {
	/// All entities (wooden plates).
	Everything,
	/// Players and mobs (stone plates).
	Mobs,
	/// The signal comes from the number of entities, up to this weight: 15 for the light
	/// (gold) plate and 150 for the heavy (iron) plate.
	Weighted(u32),
}

/// The kind of a pressure plate by its name (with no namespace). `None` for another block.
pub fn plate_kind(name: &str) -> Option<PlateKind> {
	if !name.ends_with("_pressure_plate") {
		return None;
	}
	Some(match name {
		"light_weighted_pressure_plate" => PlateKind::Weighted(15),
		"heavy_weighted_pressure_plate" => PlateKind::Weighted(150),
		_ if sound_set(name) == "stone" => PlateKind::Mobs,
		_ => PlateKind::Everything,
	})
}

/// The ticks between the checks of a pressed plate: 20, or 10 for the weighted plates.
fn plate_check_ticks(kind: PlateKind) -> u32 {
	match kind {
		PlateKind::Weighted(_) => 10,
		_ => 20,
	}
}

fn plate_sound(name: &str, on: bool) -> Sound {
	let set = match sound_set(name) {
		"iron" => "metal",
		set => set,
	};
	let click = if on {
		"click_on"
	} else {
		"click_off"
	};
	block_sound(format!("minecraft:block.{set}_pressure_plate.{click}"), 1.0, 1.0)
}

/// The redstone signal (0 to 15) of a button, a lever or a pressure plate. 0 for other blocks.
/// The redstone simulation can read it (milestone 28 of the plan).
pub fn signal(state: i32) -> u8 {
	if let Some(power) = property(state, "power").and_then(|p| p.parse::<u8>().ok()) {
		return power.min(15);
	}
	let name = short_name(state);
	if (is_button(name) || name == "lever" || plate_kind(name).is_some()) && is_true(state, "powered") {
		15
	} else {
		0
	}
}

/// The state of a pressure plate with a new signal: `power` for the weighted plates, `powered`
/// for the others.
fn with_signal(state: i32, signal: u8) -> i32 {
	if property(state, "power").is_some() {
		set(state, "power", &signal.to_string())
	} else {
		set_bool(state, "powered", signal > 0)
	}
}

/// True if the top of the block under a plate holds it (vanilla `canSupportRigidBlock` or
/// `canSupportCenter`): the top face covers the center or the border of the block.
pub(crate) fn holds_plate(reader: &dyn BlockReader, pos: BlockPos) -> bool {
	let below = get(reader, pos.offset(0, -1, 0));
	const EDGE: f64 = 2.0 / 16.0;
	let rigid = [[0.0, 0.0, 1.0, EDGE], [0.0, 1.0 - EDGE, 1.0, 1.0], [0.0, 0.0, EDGE, 1.0], [1.0 - EDGE, 0.0, 1.0, 1.0]]
		.into_iter()
		.all(|region| face_covers(below, BlockFace::Top, region));
	rigid || can_support_center(below, BlockFace::Top)
}

/// Pressure plates stand on a block and break when it goes.
pub struct PressurePlateRule;

impl BlockPlacementRule for PressurePlateRule {
	fn block_place(&self, state: &PlacementState) -> Option<i32> {
		holds_plate(state.instance, state.position).then_some(state.block)
	}

	fn block_update(&self, state: &UpdateState) -> i32 {
		if state.from_face != BlockFace::Bottom || holds_plate(state.instance, state.position) {
			state.block
		} else {
			AIR
		}
	}
}

/// The box in which a plate detects entities (vanilla `TOUCH_AABB`).
fn touch_box(pos: BlockPos) -> Aabb {
	let (x, y, z) = (pos.x as f64, pos.y as f64, pos.z as f64);
	Aabb::new(Vec3::new(x + 1.0 / 16.0, y, z + 1.0 / 16.0), Vec3::new(x + 15.0 / 16.0, y + 0.25, z + 15.0 / 16.0))
}

/// Entities that never press a plate: they have no body in vanilla.
fn ignores_plates(type_name: &str) -> bool {
	matches!(
		type_name,
		"minecraft:marker" | "minecraft:interaction" | "minecraft:block_display" | "minecraft:item_display" | "minecraft:text_display"
	)
}

/// The boxes of the players and entities in an instance that can press a plate of `kind`.
fn pressing_boxes(ctx: &GameContext, instance: InstanceId, kind: PlateKind) -> Vec<Aabb> {
	let players = ctx.players.in_instance(instance).filter(|p| p.game_mode != GameMode::Spectator && !p.is_dead()).map(|p| {
		Aabb::of_entity(
			p.position,
			0.6,
			if p.is_sneaking() {
				1.5
			} else {
				1.8
			},
		)
	});
	let entities = ctx
		.entities
		.in_instance(instance)
		.filter(|(_, e)| !ignores_plates(e.entity_type().name()))
		.filter(|(_, e)| match e.health() {
			Some(health) => !health.is_dead(),
			None => kind != PlateKind::Mobs,
		})
		.map(|(_, e)| e.bounding_box());
	players.chain(entities).collect()
}

/// The signal that a plate of `kind` at `pos` gets from the entities on it (vanilla
/// `getSignalStrength`).
fn plate_signal(ctx: &GameContext, instance: InstanceId, pos: BlockPos, kind: PlateKind) -> u8 {
	let area = touch_box(pos);
	let count = pressing_boxes(ctx, instance, kind).iter().filter(|b| b.intersects(&area)).count() as u32;
	match kind {
		PlateKind::Weighted(max) => {
			if count == 0 {
				0
			} else {
				let fraction = count.min(max) as f64 / max as f64;
				(fraction * 15.0).ceil() as u8
			}
		}
		_ => {
			if count > 0 {
				15
			} else {
				0
			}
		}
	}
}

/// Vanilla `BasePressurePlateBlock.checkPressed`: set the signal of the plate from the entities
/// on it, play the sound of a change, and check again later while something presses it.
fn check_plate(ctx: &mut GameContext, instance: InstanceId, pos: BlockPos, state: i32) {
	let name = short_name(state);
	let Some(kind) = plate_kind(name) else { return };
	let old = signal(state);
	let new = plate_signal(ctx, instance, pos, kind);
	if old != new {
		let Some(world) = ctx.instances.get_mut(instance) else { return };
		if world.set_block(pos, with_signal(state, new)) {
			ctx.update_neighbors(instance, pos);
		}
	}
	if new == 0 && old > 0 {
		play_block_sound(ctx, instance, pos, &plate_sound(name, false), None);
	} else if new > 0 && old == 0 {
		play_block_sound(ctx, instance, pos, &plate_sound(name, true), None);
	}
	if new > 0 {
		ctx.schedule_block_tick(instance, pos, plate_check_ticks(kind));
	}
}

/// The plates that the players and entities touch now and that are not pressed (vanilla
/// `entityInside`): each box checks the blocks at the height of its feet.
fn touched_plates(ctx: &GameContext) -> BTreeSet<(InstanceId, BlockPos)> {
	const EPSILON: f64 = 1.0e-7;
	let mut plates = BTreeSet::new();
	let boxes = ctx
		.players
		.values()
		.filter(|p| p.game_mode != GameMode::Spectator && !p.is_dead())
		.map(|p| (p.instance(), Aabb::of_entity(p.position, 0.6, 1.8)))
		.chain(
			ctx.entities
				.iter()
				.filter(|(_, e)| !ignores_plates(e.entity_type().name()))
				.map(|(_, e)| (e.instance(), e.bounding_box())),
		);
	for (instance, area) in boxes {
		let Some(world) = ctx.instances.get(instance) else { continue };
		let y = (area.min.y + EPSILON).floor() as i32;
		for x in (area.min.x + EPSILON).floor() as i32..=(area.max.x - EPSILON).floor() as i32 {
			for z in (area.min.z + EPSILON).floor() as i32..=(area.max.z - EPSILON).floor() as i32 {
				let pos = BlockPos::new(x, y, z);
				let Some(state) = world.get_block(pos) else { continue };
				if signal(state) == 0 && plate_kind(short_name(state)).is_some() && area.intersects(&touch_box(pos)) {
					plates.insert((instance, pos));
				}
			}
		}
	}
	plates
}

/// The vanilla sounds and timing of buttons, levers and pressure plates.
pub(crate) fn register_events(ctx: &mut GameContext) {
	ctx.events.listen::<BlockUse>().priority(Priority::MONITOR).ignore_cancelled().handle(|ctx, e| {
		let name = short_name(e.block);
		let (was, is) = (is_true(e.block, "powered"), is_true(e.new_block, "powered"));
		if is_button(name) && is && !was {
			ctx.schedule_block_tick(e.instance, e.position, button_press_ticks(name));
			// The client of the player plays the sound itself.
			play_block_sound(ctx, e.instance, e.position, &button_sound(name, true), Some(e.player));
		} else if name == "lever" && is != was {
			play_block_sound(ctx, e.instance, e.position, &lever_sound(is), None);
		}
	});
	ctx.events.on(|ctx, e: &mut BlockTick| {
		let name = short_name(e.block);
		if is_button(name) && is_true(e.block, "powered") {
			let Some(world) = ctx.instances.get_mut(e.instance) else { return };
			if world.set_block(e.position, set_bool(e.block, "powered", false)) {
				ctx.update_neighbors(e.instance, e.position);
			}
			play_block_sound(ctx, e.instance, e.position, &button_sound(name, false), None);
		} else if plate_kind(name).is_some() && signal(e.block) > 0 {
			check_plate(ctx, e.instance, e.position, e.block);
		}
	});
	ctx.events.on(|ctx, _: &mut ServerTick| {
		for (instance, pos) in touched_plates(ctx) {
			if let Some(state) = ctx.instances.get(instance).and_then(|w| w.get_block(pos)) {
				check_plate(ctx, instance, pos, state);
			}
		}
	});
}

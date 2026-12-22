//! Blocks that show an animation with a block action: note blocks, bells and decorated pots.
//!
//! - A note block gets its `instrument` from the block under it, or from a mob head on top of
//!   it (`NoteBlockRule`). A player uses it to change the note (0 to 24) and hits it to play the
//!   note. The note plays only if the block above is air, or a head is on top. The clients get
//!   block action 0 (the note particle, with the color of the note) and the sound of the
//!   instrument.
//! - A player rings a bell from a correct side (vanilla `BellBlock.isProperHit`): the side of a
//!   floor bell in a line with its facing, a side of a wall bell across its facing, or any side
//!   of a ceiling bell, below the top of the bell. The clients get block action 1 with the
//!   direction of the hit (the swing) and `block.bell.use`.
//! - A player puts items into a decorated pot (one type of item, up to a stack). The pot keeps
//!   them in its block entity (the vanilla `item` tag) and drops them when it breaks. The clients
//!   get block action 1: parameter 0 (a wobble) when the item goes in, and 1 (another wobble)
//!   when it does not fit or the hand is empty.
//!
//! Not done: the redstone signals of note blocks and bells (28), projectiles that ring bells or
//! break pots, the glow of raiders near a bell, and the sounds of player heads.

use crate::blocks::play_block_sound;
use crate::blocks::{get, set, short_name};
use scaffolding_core::entity::ai::Random;
use scaffolding_core::event::{BlockAttack, BlockBreak, BlockBreakByUpdate, PlayerInteractBlock};
use scaffolding_core::instance::block::{BlockPos, block_index, property};
use scaffolding_core::instance::chunk::BlockEntity;
use scaffolding_core::instance::placement::{BlockPlacementRule, PlacementState, UpdateState};
use scaffolding_core::player::Hand;
use scaffolding_core::player::gamemode::GameMode;
use scaffolding_core::sandstone::protocol::game::effects::particle::Particle;
use scaffolding_core::sandstone::protocol::game::effects::sound::SoundCategory;
use scaffolding_core::sandstone::protocol::game::info::registry::vanilla_registries::VANILLA_TAGS;
use scaffolding_core::sandstone::protocol::packets::packet_parts::block::BlockFace;
use scaffolding_core::ui::{ParticleEffect, Sound};
use scaffolding_core::{Cancellable, GameContext, InstanceId, ItemStack, PlayerId, Priority, Vec3};
use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

/// The highest note of a note block.
const MAX_NOTE: u8 = 24;

/// The block indices of the vanilla block tags that the instruments use, made once.
fn tag(name: &str, block: usize) -> bool {
	static TAGS: OnceLock<HashMap<&'static str, HashSet<usize>>> = OnceLock::new();
	TAGS.get_or_init(|| {
		VANILLA_TAGS
			.iter()
			.filter(|(registry, _)| *registry == "minecraft:block")
			.flat_map(|(_, tags)| tags.iter())
			.filter(|(tag, _)| matches!(*tag, "minecraft:mineable/pickaxe" | "minecraft:mineable/axe" | "minecraft:wool" | "minecraft:sand"))
			.map(|(tag, ids)| (*tag, ids.iter().filter_map(|id| usize::try_from(*id).ok()).collect()))
			.collect()
	})
	.get(name)
	.is_some_and(|ids| ids.contains(&block))
}

/// The instrument of a mob head (vanilla `NoteBlockInstrument.worksAboveNoteBlock`), or `None`.
fn head_instrument(state: i32) -> Option<&'static str> {
	let name = short_name(state);
	let mob = name.strip_suffix("_head").or_else(|| name.strip_suffix("_skull"))?;
	let mob = mob.strip_suffix("_wall").unwrap_or(mob);
	Some(match mob {
		"zombie" => "zombie",
		"skeleton" => "skeleton",
		"creeper" => "creeper",
		"dragon" => "dragon",
		"wither_skeleton" => "wither_skeleton",
		"piglin" => "piglin",
		"player" => "custom_head",
		_ => return None,
	})
}

/// The instrument that a block gives to a note block above it (the vanilla `instrument` of the
/// block), near enough: the stone-like blocks give `basedrum` and the wood blocks `bass`.
pub fn instrument_below(state: i32) -> &'static str {
	let name = short_name(state);
	match name {
		"iron_block" => return "iron_xylophone",
		"gold_block" => return "bell",
		"emerald_block" => return "bit",
		"packed_ice" => return "chime",
		"bone_block" => return "xylophone",
		"glowstone" => return "pling",
		"clay" => return "flute",
		"soul_sand" => return "cow_bell",
		"hay_block" => return "banjo",
		"pumpkin" | "carved_pumpkin" | "jack_o_lantern" => return "didgeridoo",
		"sea_lantern" | "beacon" => return "hat",
		"gravel" | "suspicious_gravel" => return "snare",
		_ => {}
	}
	if name.contains("glass") {
		return "hat";
	}
	if name.ends_with("_concrete_powder") {
		return "snare";
	}
	let Some(block) = block_index(state) else { return "harp" };
	if tag("minecraft:sand", block) {
		"snare"
	} else if tag("minecraft:wool", block) {
		"guitar"
	} else if tag("minecraft:mineable/pickaxe", block) {
		"basedrum"
	} else if tag("minecraft:mineable/axe", block) {
		"bass"
	} else {
		"harp"
	}
}

/// The instrument of the note block at `pos` (vanilla `NoteBlock.setInstrument`): a mob head on
/// top, else the block under it. A head under it gives `harp`.
fn instrument_at(reader: &dyn crate::blocks::BlockReader, pos: BlockPos) -> &'static str {
	if let Some(head) = head_instrument(get(reader, pos.offset(0, 1, 0))) {
		return head;
	}
	let below = get(reader, pos.offset(0, -1, 0));
	if head_instrument(below).is_some() {
		return "harp";
	}
	instrument_below(below)
}

/// Note blocks take the instrument of the blocks around them.
pub struct NoteBlockRule;

impl BlockPlacementRule for NoteBlockRule {
	fn block_place(&self, state: &PlacementState) -> Option<i32> {
		Some(set(state.block, "instrument", instrument_at(state.instance, state.position)))
	}

	fn block_update(&self, state: &UpdateState) -> i32 {
		set(state.block, "instrument", instrument_at(state.instance, state.position))
	}
}

/// The note of a note block state (0 to 24).
fn note(state: i32) -> u8 {
	property(state, "note").and_then(|n| n.parse().ok()).unwrap_or(0)
}

/// The sound of an instrument (a mob head plays the sound of its mob), or `None` for a player
/// head (vanilla plays the `note_block_sound` of the head).
fn instrument_sound(instrument: &str) -> Option<String> {
	Some(match instrument {
		"custom_head" => return None,
		"zombie" | "skeleton" | "creeper" | "wither_skeleton" | "piglin" => format!("minecraft:block.note_block.imitate.{instrument}"),
		"dragon" => "minecraft:block.note_block.imitate.ender_dragon".to_string(),
		_ => format!("minecraft:block.note_block.{instrument}"),
	})
}

/// Play the note of the note block at `pos` (vanilla `NoteBlock.playNote` and
/// `triggerEvent`): only if the block above is air or a head is on top.
pub fn play_note(ctx: &mut GameContext, instance: InstanceId, pos: BlockPos) {
	let Some(world) = ctx.instances.get(instance) else { return };
	let Some(state) = world.get_block(pos).filter(|s| short_name(*s) == "note_block") else { return };
	let instrument = property(state, "instrument").unwrap_or("harp");
	if !head_instrument_name(instrument) && !scaffolding_core::instance::block::is_air(get(world, pos.offset(0, 1, 0))) {
		return;
	}
	ctx.block_action(instance, pos, 0, 0);
	let Some(sound) = instrument_sound(instrument) else { return };
	// A mob head is not tuned.
	let pitch = if head_instrument_name(instrument) {
		1.0
	} else {
		2f32.powf((f32::from(note(state)) - 12.0) / 12.0)
	};
	let sound = Sound::new(sound).category(SoundCategory::Records).volume(3.0).pitch(pitch);
	play_block_sound(ctx, instance, pos, &sound, None);
}

/// True for the instruments of mob heads.
fn head_instrument_name(instrument: &str) -> bool {
	matches!(instrument, "zombie" | "skeleton" | "creeper" | "dragon" | "wither_skeleton" | "piglin" | "custom_head")
}

/// The axis of a face: 0 for x, 1 for y, 2 for z.
fn axis(face: BlockFace) -> u8 {
	match face {
		BlockFace::West | BlockFace::East => 0,
		BlockFace::Bottom | BlockFace::Top => 1,
		BlockFace::North | BlockFace::South => 2,
	}
}

/// True if a hit on `face` at the height `y` (0 to 1 in the block) rings the bell (vanilla
/// `BellBlock.isProperHit`).
pub fn bell_proper_hit(state: i32, face: BlockFace, y: f64) -> bool {
	if axis(face) == 1 || y > 0.8124 {
		return false;
	}
	let facing = match property(state, "facing") {
		Some("north") => BlockFace::North,
		Some("south") => BlockFace::South,
		Some("west") => BlockFace::West,
		_ => BlockFace::East,
	};
	match property(state, "attachment") {
		Some("floor") => axis(facing) == axis(face),
		Some("single_wall" | "double_wall") => axis(facing) != axis(face),
		Some("ceiling") => true,
		_ => false,
	}
}

/// Ring the bell at `pos`, hit on `face` (vanilla `BellBlock.attemptToRing`): block action 1 with
/// the direction, and the ring sound.
pub fn ring_bell(ctx: &mut GameContext, instance: InstanceId, pos: BlockPos, face: BlockFace) {
	if !ctx.block_action(instance, pos, 1, face as u8) {
		return;
	}
	let sound = Sound::new("minecraft:block.bell.use").category(SoundCategory::Blocks).volume(2.0).pitch(1.0);
	play_block_sound(ctx, instance, pos, &sound, None);
}

/// The item in the decorated pot at `pos`.
pub fn pot_item(ctx: &GameContext, instance: InstanceId, pos: BlockPos) -> Option<ItemStack> {
	let entity = ctx.instances.get(instance)?.block_entity(pos)?;
	match entity.data.get("item")? {
		scaffolding_core::sandstone::protocol_types::datatypes::nbt::NbtTag::Compound(item) => ItemStack::from_nbt(item),
		_ => None,
	}
}

/// Set the item in the decorated pot at `pos`. Returns false if the block is not a decorated pot.
pub fn set_pot_item(ctx: &mut GameContext, instance: InstanceId, pos: BlockPos, item: Option<&ItemStack>) -> bool {
	let Some(world) = ctx.instances.get_mut(instance) else { return false };
	if world.get_block(pos).is_none_or(|s| short_name(s) != "decorated_pot") {
		return false;
	}
	let Some(mut entity) = world.block_entity(pos).cloned().or_else(|| BlockEntity::empty("decorated_pot")) else { return false };
	match item {
		Some(item) => entity.data.add("item", item.to_nbt()),
		None => {
			entity.data.remove("item");
		}
	}
	world.set_block_entity(pos, entity)
}

/// The wobble of a decorated pot (vanilla `DecoratedPotBlockEntity.WobbleStyle`).
fn wobble(ctx: &mut GameContext, instance: InstanceId, pos: BlockPos, positive: bool) {
	ctx.block_action(instance, pos, 1, if positive { 0 } else { 1 });
}

/// A player uses a decorated pot (vanilla `DecoratedPotBlock.useItemOn`).
fn use_pot(ctx: &mut GameContext, player: PlayerId, instance: InstanceId, pos: BlockPos, hand: Hand) {
	let Some(p) = ctx.players.get(player) else { return };
	let creative = p.game_mode == GameMode::Creative;
	let (slot, held) = (p.hand_slot(hand), p.item_in_hand(hand).cloned());
	let inside = pot_item(ctx, instance, pos);
	let fits = held.as_ref().filter(|h| inside.as_ref().is_none_or(|i| i.is_similar(h) && i.count() < i.max_stack_size()));
	let Some(held) = fits.cloned() else {
		let sound = Sound::new("minecraft:block.decorated_pot.insert_fail").category(SoundCategory::Blocks).volume(1.0).pitch(1.0);
		play_block_sound(ctx, instance, pos, &sound, None);
		wobble(ctx, instance, pos, false);
		return;
	};
	let new = match inside {
		Some(i) => {
			let count = i.count() + 1;
			i.with_count(count)
		}
		None => held.copy_with_count(1),
	};
	if !set_pot_item(ctx, instance, pos, Some(&new)) {
		return;
	}
	if !creative && let Some(p) = ctx.players.get_mut(player) {
		let rest = (held.count() > 1).then(|| held.copy_with_count(held.count() - 1));
		p.inventory_mut().set(slot, rest);
	}
	let fill = new.count() as f32 / new.max_stack_size().max(1) as f32;
	let sound = Sound::new("minecraft:block.decorated_pot.insert").category(SoundCategory::Blocks).volume(1.0).pitch(0.7 + 0.5 * fill);
	play_block_sound(ctx, instance, pos, &sound, None);
	let at = Vec3::new(pos.x as f64 + 0.5, pos.y as f64 + 1.2, pos.z as f64 + 0.5);
	ctx.spawn_particle(instance, at, &ParticleEffect::new(Particle::DustPlume).count(7));
	wobble(ctx, instance, pos, true);
}

/// A broken decorated pot drops its item.
fn break_pot(ctx: &mut GameContext, instance: InstanceId, pos: BlockPos, state: i32) {
	if short_name(state) != "decorated_pot" {
		return;
	}
	let Some(item) = pot_item(ctx, instance, pos) else { return };
	let mut random = Random::from_counter();
	let at = Vec3::new(pos.x as f64 + 0.5, pos.y as f64 + 0.5, pos.z as f64 + 0.5);
	let velocity = Vec3::new(random.float() * 0.1 - 0.05, 0.2, random.float() * 0.1 - 0.05);
	crate::death::spawn_item(ctx, instance, at, item, velocity);
}

/// Register the listeners of note blocks, bells and decorated pots. `BlocksPlugin` calls this.
pub(crate) fn register_events(ctx: &mut GameContext) {
	ctx.events.listen::<PlayerInteractBlock>().priority(Priority::NORMAL).handle(|ctx, e| {
		let name = short_name(e.block);
		if !matches!(name, "note_block" | "bell" | "decorated_pot") {
			return;
		}
		let Some(player) = ctx.players.get(e.player) else { return };
		// Like vanilla: a sneaking player with an item uses the item.
		if player.game_mode == GameMode::Spectator || (player.is_sneaking() && (player.item_in_hand(Hand::Main).is_some() || player.item_in_hand(Hand::Off).is_some())) {
			return;
		}
		match name {
			"note_block" => {
				// A head on the top face goes on the note block.
				let head = e.item.as_ref().and_then(|i| scaffolding_core::instance::block::block_for_item(i.item())).is_some_and(|b| head_instrument(b).is_some());
				if head && e.face == BlockFace::Top {
					return;
				}
				e.cancel();
				if e.hand != Hand::Main {
					return;
				}
				let next = (note(e.block) + 1) % (MAX_NOTE + 1);
				let state = set(e.block, "note", &next.to_string());
				if let Some(world) = ctx.instances.get_mut(e.instance) {
					world.set_block(e.position, state);
				}
				play_note(ctx, e.instance, e.position);
			}
			"bell" => {
				if !bell_proper_hit(e.block, e.face, e.cursor.y) {
					return;
				}
				e.cancel();
				if e.hand == Hand::Main {
					ring_bell(ctx, e.instance, e.position, e.face);
				}
			}
			_ => {
				e.cancel();
				if e.hand == Hand::Main {
					use_pot(ctx, e.player, e.instance, e.position, e.hand);
				}
			}
		}
	});

	ctx.events.listen::<BlockAttack>().handle(|ctx, e| {
		if short_name(e.block) == "note_block" {
			play_note(ctx, e.instance, e.position);
		}
	});

	ctx.events.listen::<BlockBreak>().priority(Priority::MONITOR).ignore_cancelled().handle(|ctx, e| break_pot(ctx, e.instance, e.position, e.block));
	ctx.events.listen::<BlockBreakByUpdate>().priority(Priority::MONITOR).ignore_cancelled().handle(|ctx, e| break_pot(ctx, e.instance, e.position, e.block));
}

#[cfg(test)]
mod tests {
	use super::*;
	use scaffolding_core::instance::block::default_state;

	#[test]
	fn instruments_come_from_the_block_below() {
		let of = |name: &str| instrument_below(default_state(name).unwrap());
		assert_eq!(of("stone"), "basedrum");
		assert_eq!(of("oak_planks"), "bass");
		assert_eq!(of("sand"), "snare");
		assert_eq!(of("glass"), "hat");
		assert_eq!(of("gold_block"), "bell");
		assert_eq!(of("white_wool"), "guitar");
		assert_eq!(of("dirt"), "harp");
		assert_eq!(head_instrument(default_state("zombie_head").unwrap()), Some("zombie"));
		assert_eq!(head_instrument(default_state("wither_skeleton_wall_skull").unwrap()), Some("wither_skeleton"));
		assert_eq!(head_instrument(default_state("stone").unwrap()), None);
	}

	#[test]
	fn bells_ring_from_the_correct_sides() {
		let bell = default_state("bell").unwrap();
		let floor = scaffolding_core::instance::block::with_property(set(bell, "attachment", "floor"), "facing", "north").unwrap();
		assert!(bell_proper_hit(floor, BlockFace::North, 0.5));
		assert!(bell_proper_hit(floor, BlockFace::South, 0.5));
		assert!(!bell_proper_hit(floor, BlockFace::East, 0.5));
		assert!(!bell_proper_hit(floor, BlockFace::Top, 0.5));
		assert!(!bell_proper_hit(floor, BlockFace::North, 0.9), "above the bell");
		let wall = set(floor, "attachment", "single_wall");
		assert!(bell_proper_hit(wall, BlockFace::East, 0.5));
		assert!(!bell_proper_hit(wall, BlockFace::North, 0.5));
		let ceiling = set(floor, "attachment", "ceiling");
		assert!(bell_proper_hit(ceiling, BlockFace::West, 0.5));
	}
}

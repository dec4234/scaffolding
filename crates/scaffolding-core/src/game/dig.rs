//! Dig cracks: the other players see the crack on a block that a player digs (vanilla
//! `ServerPlayerGameMode.incrementDestroyProgress` and `Level.destroyBlockProgress`).
//!
//! The client of the digger shows its own crack. The server finds the stage from the time since
//! the dig started and `destroy_progress`, and sends a Set Block Destroy Stage packet (0 to 9) to
//! the players within 32 blocks when the stage changes. When the dig stops, the block breaks or
//! changes, or the player leaves, the crack is removed (stage -1).
//!
//! `destroy_progress` uses the hardness of the block, the vanilla tool rules (the `mineable` and
//! `incorrect_for_*_tool` block tags), the ground check, the water check and the `DigSpeed` of the
//! player. The core does not know enchantments or effects: a plugin sets `Player::dig_speed`
//! (`scaffolding-vanilla` sets it from Efficiency, Haste, Mining Fatigue and Aqua Affinity). The
//! rule "this block needs a tool for its drops" comes from the tags and the hardness.
//!
//! The same progress decides when a survival dig may finish, like vanilla
//! `ServerPlayerGameMode.handleBlockBreakAction`: a block breaks at the start of a dig if one tick
//! breaks it, and at the end of a dig if the progress is 0.7 or more (for the latency). If the
//! client finishes the dig too early, the server waits until the progress is 1 and breaks the
//! block then. A finish without a started dig on the same block does not break it.

use crate::game::GameContext;
use crate::game::block_events::within;
use crate::instance::InstanceId;
use crate::instance::block::{BlockPos, block_index, block_name, property};
use crate::item::ItemStack;
use crate::player::{Hand, Player, PlayerId};
use sandstone::protocol::game::info::registry::vanilla_registries::VANILLA_TAGS;
use sandstone::protocol::game::world::block_physics::hardness;
use sandstone::protocol::packets::{Packet, SetBlockDestroyStagePacket};
use sandstone::protocol_types::datatypes::var_types::VarInt;
use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

/// The distance at which players see the crack of a block that another player digs.
pub const DIG_CRACK_RANGE: f64 = 32.0;

/// The changes to the dig speed of a player that come from enchantments, effects and attributes
/// (vanilla `Player.getDestroySpeed`). The core does not know these, so a plugin sets them in
/// `Player::dig_speed`. The default is a player with no enchantments and no effects.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DigSpeed {
	/// Added to the speed of a tool that is faster than the hand on the block (vanilla attribute
	/// `mining_efficiency`; Efficiency gives level * level + 1).
	pub efficiency: f32,
	/// Multiplies the speed (Haste, Mining Fatigue, and the attribute `block_break_speed`).
	pub multiplier: f32,
	/// Multiplies the speed while the eyes are in water (vanilla attribute
	/// `submerged_mining_speed`: 0.2, or 1 with Aqua Affinity).
	pub submerged: f32,
}

impl Default for DigSpeed {
	fn default() -> Self {
		Self {
			efficiency: 0.0,
			multiplier: 1.0,
			submerged: 0.2,
		}
	}
}

/// The progress at which a finished dig breaks the block (vanilla: 0.7, for the latency).
const FINISH_PROGRESS: f32 = 0.7;

/// The dig of a player that the other players see.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Dig {
	pub instance: InstanceId,
	pub pos: BlockPos,
	/// The state of the block when the dig started.
	pub state: i32,
	/// The tick of the start.
	pub started: u64,
	/// The last stage that was sent, or -1.
	pub stage: i8,
	/// The client finished the dig too early: the block breaks when the progress is 1.
	pub delayed: bool,
}

/// The block indices of each vanilla block tag that the dig rules use, made once.
fn tags() -> &'static HashMap<&'static str, HashSet<usize>> {
	static TAGS: OnceLock<HashMap<&'static str, HashSet<usize>>> = OnceLock::new();
	TAGS.get_or_init(|| {
		VANILLA_TAGS
			.iter()
			.filter(|(registry, _)| *registry == "minecraft:block")
			.flat_map(|(_, tags)| tags.iter())
			.filter(|(tag, _)| {
				tag.starts_with("minecraft:mineable/")
					|| tag.starts_with("minecraft:incorrect_for_")
					|| tag.starts_with("minecraft:needs_")
					|| matches!(*tag, "minecraft:sword_efficient" | "minecraft:sword_instantly_mines" | "minecraft:leaves" | "minecraft:wool")
			})
			.map(|(tag, ids)| (*tag, ids.iter().filter_map(|id| usize::try_from(*id).ok()).collect()))
			.collect()
	})
}

fn in_tag(tag: &str, block: usize) -> bool {
	tags().get(tag).is_some_and(|ids| ids.contains(&block))
}

/// The speed of a tool on a block (vanilla `Tool.getMiningSpeed`), and true if the tool is
/// correct for the drops of the block (vanilla `Tool.isCorrectForDrops`).
fn tool_speed(block: usize, name: &str, tool: Option<&ItemStack>) -> (f32, bool) {
	let Some(item) = tool.map(|t| t.name().trim_start_matches("minecraft:")) else { return (1.0, false) };
	if item == "shears" {
		return match name {
			"cobweb" => (15.0, true),
			"vine" | "glow_lichen" => (2.0, true),
			_ if in_tag("minecraft:leaves", block) => (15.0, true),
			_ if in_tag("minecraft:wool", block) => (5.0, false),
			_ => (1.0, false),
		};
	}
	let Some((material, kind)) = item.rsplit_once('_') else { return (1.0, false) };
	if kind == "sword" {
		return if name == "cobweb" {
			(15.0, true)
		} else if in_tag("minecraft:sword_instantly_mines", block) {
			(f32::MAX, false)
		} else if in_tag("minecraft:sword_efficient", block) {
			(1.5, false)
		} else {
			(1.0, false)
		};
	}
	if !matches!(kind, "pickaxe" | "axe" | "shovel" | "hoe") {
		return (1.0, false);
	}
	let (speed, incorrect) = match material {
		"wooden" => (2.0, "wooden"),
		"stone" => (4.0, "stone"),
		"copper" => (5.0, "copper"),
		"iron" => (6.0, "iron"),
		"diamond" => (8.0, "diamond"),
		"netherite" => (9.0, "netherite"),
		"golden" => (12.0, "gold"),
		_ => return (1.0, false),
	};
	// The `incorrect_for_*` rule refuses the drops but sets no speed, so the tool keeps the speed
	// of its `mineable/*` rule (a wooden pickaxe digs iron ore at 2, with no drops).
	if in_tag(&format!("minecraft:mineable/{kind}"), block) {
		let correct = !in_tag(&format!("minecraft:incorrect_for_{incorrect}_tool"), block);
		return (speed, correct);
	}
	(1.0, false)
}

/// True if the block drops nothing without a correct tool. Vanilla has a property for this, and
/// sandstone does not have it, so this is an estimate: the stone-like blocks (pickaxe blocks
/// with a hardness of 1 or more), the blocks that need a tier, cobwebs and snow.
fn needs_tool(block: usize, name: &str, hardness: f32) -> bool {
	in_tag("minecraft:needs_stone_tool", block)
		|| in_tag("minecraft:needs_iron_tool", block)
		|| in_tag("minecraft:needs_diamond_tool", block)
		|| (in_tag("minecraft:mineable/pickaxe", block) && hardness >= 1.0)
		|| matches!(name, "cobweb" | "snow" | "snow_block")
}

/// True if a block drops its items when a player breaks it with `tool` (vanilla
/// `Player.hasCorrectToolForDrops`): the block needs no tool, or the tool is correct for it.
pub fn has_correct_tool_for_drops(state: i32, tool: Option<&ItemStack>) -> bool {
	let (Some(block), Some(hardness), Some(name)) = (block_index(state), hardness(state), block_name(state)) else {
		return true;
	};
	let name = name.trim_start_matches("minecraft:");
	!needs_tool(block, name, hardness) || tool_speed(block, name, tool).1
}

/// The part of a block that one tick of digging breaks (vanilla
/// `BlockBehaviour.getDestroyProgress`) for a player with no enchantments and no effects. See
/// `destroy_progress_with`.
pub fn destroy_progress(state: i32, tool: Option<&ItemStack>, on_ground: bool, eyes_in_water: bool) -> f32 {
	destroy_progress_with(state, tool, DigSpeed::default(), on_ground, eyes_in_water)
}

/// The part of a block that one tick of digging breaks (vanilla
/// `BlockBehaviour.getDestroyProgress`): the speed of the tool (with the changes of `speed`),
/// divided by the hardness, divided by 30 (with a correct tool) or 100. Digging in the air is 5
/// times slower, and digging with the eyes in water multiplies the speed by `speed.submerged`. 0
/// for a block that cannot break, and 1 or more for a block that breaks at once.
pub fn destroy_progress_with(state: i32, tool: Option<&ItemStack>, speed: DigSpeed, on_ground: bool, eyes_in_water: bool) -> f32 {
	let (Some(block), Some(hardness), Some(name)) = (block_index(state), hardness(state), block_name(state)) else {
		return 0.0;
	};
	if hardness < 0.0 {
		return 0.0;
	}
	if hardness == 0.0 {
		return 1.0;
	}
	let name = name.trim_start_matches("minecraft:");
	let changes = speed;
	let (mut speed, correct) = tool_speed(block, name, tool);
	if speed > 1.0 && speed < f32::MAX {
		speed += changes.efficiency;
	}
	speed *= changes.multiplier;
	if eyes_in_water {
		speed *= changes.submerged;
	}
	if !on_ground {
		speed /= 5.0;
	}
	let divisor = if correct || !needs_tool(block, name, hardness) {
		30.0
	} else {
		100.0
	};
	speed / hardness / divisor
}

/// The crack stage after `ticks` ticks of digging (vanilla: `(int) (progress * (ticks + 1) * 10)`),
/// at most 9.
fn stage(progress: f32, ticks: u64) -> i8 {
	let value = progress * (ticks as f32 + 1.0) * 10.0;
	if value >= 9.0 { 9 } else { value.max(0.0) as i8 }
}

/// Send the stage of the dig of `digger` to the players within 32 blocks, except the digger.
fn send_stage(ctx: &GameContext, digger: PlayerId, entity_id: i32, dig: &Dig, stage: i8) {
	let packet = Packet::SetBlockDestroyStage(SetBlockDestroyStagePacket::new(VarInt(entity_id), dig.pos.to_position(), stage));
	for player in ctx.players.in_instance(dig.instance).filter(|p| p.id != digger) {
		if within(player.position, dig.pos, DIG_CRACK_RANGE) {
			player.connection.send(packet.clone());
		}
	}
}

/// True if the eyes of the player are in water.
fn eyes_in_water(ctx: &GameContext, player: &Player) -> bool {
	let eye = player.eye_position();
	let pos = BlockPos::new(eye.x.floor() as i32, eye.y.floor() as i32, eye.z.floor() as i32);
	ctx.instances
		.get(player.instance)
		.and_then(|i| i.get_block(pos))
		.is_some_and(|s| block_name(s) == Some("minecraft:water") || property(s, "waterlogged") == Some("true"))
}

impl GameContext {
	/// The part of the block at `pos` that one tick of digging by the player breaks, with the
	/// item in the main hand, the dig speed, the ground check and the water check.
	pub fn player_destroy_progress(&self, id: PlayerId, pos: BlockPos) -> f32 {
		let Some(player) = self.players.get(id) else { return 0.0 };
		let Some(state) = self.instances.get(player.instance).and_then(|i| i.get_block(pos)) else { return 0.0 };
		self.progress_of(player, state)
	}

	fn progress_of(&self, player: &Player, state: i32) -> f32 {
		let in_water = eyes_in_water(self, player);
		destroy_progress_with(state, player.item_in_hand(Hand::Main), player.dig_speed, player.on_ground, in_water)
	}

	/// True if a finished dig of the player on `pos` may break the block now. If the dig is too
	/// short, it becomes a delayed dig that breaks the block when the progress is 1. A finish
	/// without a started dig on the same block returns false.
	pub(crate) fn finish_dig(&mut self, id: PlayerId, pos: BlockPos) -> bool {
		let Some(player) = self.players.get(id) else { return false };
		let Some(dig) = player.digging.filter(|d| d.pos == pos && d.instance == player.instance) else { return false };
		let progress = self.progress_of(player, dig.state) * (self.tick.saturating_sub(dig.started) + 1) as f32;
		if progress >= FINISH_PROGRESS {
			return true;
		}
		if let Some(d) = self.players.get_mut(id).and_then(|p| p.digging.as_mut()) {
			d.delayed = true;
		}
		false
	}

	/// A player starts to dig a block that does not break at once.
	pub(crate) fn start_dig(&mut self, id: PlayerId, pos: BlockPos, state: i32) {
		self.end_dig(id);
		let tick = self.tick;
		let Some(player) = self.players.get_mut(id) else { return };
		player.digging = Some(Dig {
			instance: player.instance,
			pos,
			state,
			started: tick,
			stage: -1,
			delayed: false,
		});
	}

	/// The dig of a player stops: the crack is removed for the other players.
	pub(crate) fn end_dig(&mut self, id: PlayerId) {
		let Some(player) = self.players.get_mut(id) else { return };
		let Some(dig) = player.digging.take() else { return };
		let entity_id = player.entity_id();
		if dig.stage >= 0 {
			send_stage(self, id, entity_id, &dig, -1);
		}
	}

	/// Remove the crack of a player that left (the player is no longer in `players`).
	pub(crate) fn end_dig_of_left(&self, player: &Player) {
		if let Some(dig) = player.digging.filter(|d| d.stage >= 0) {
			send_stage(self, player.id, player.entity_id(), &dig, -1);
		}
	}

	/// Each tick: send the new crack stage of each dig, and break the blocks of the delayed digs
	/// that are done.
	pub(crate) fn tick_digs(&mut self) {
		let digging: Vec<PlayerId> = self.players.iter().filter(|(_, p)| p.digging.is_some()).map(|(id, _)| id).collect();
		for id in digging {
			let Some(player) = self.players.get(id) else { continue };
			let Some(dig) = player.digging else { continue };
			let current = self.instances.get(dig.instance).and_then(|i| i.get_block(dig.pos));
			if player.instance != dig.instance || current != Some(dig.state) {
				self.end_dig(id);
				continue;
			}
			let progress = self.progress_of(player, dig.state);
			let ticks = self.tick.saturating_sub(dig.started);
			if dig.delayed && progress * (ticks + 1) as f32 >= 1.0 {
				self.end_dig(id);
				self.break_dug_block(id, dig.pos);
				continue;
			}
			let stage = stage(progress, ticks);
			if stage == dig.stage {
				continue;
			}
			send_stage(self, id, player.entity_id(), &dig, stage);
			if let Some(d) = self.players.get_mut(id).and_then(|p| p.digging.as_mut()) {
				d.stage = stage;
			}
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::instance::block::default_state;

	#[test]
	fn progress_follows_the_vanilla_rules() {
		let stone = default_state("stone").unwrap();
		let dirt = default_state("dirt").unwrap();
		let pickaxe = ItemStack::of("iron_pickaxe").unwrap();
		let wooden = ItemStack::of("wooden_pickaxe").unwrap();
		let shovel = ItemStack::of("diamond_shovel").unwrap();
		// Stone (hardness 1.5) by hand needs a tool: 1 / 1.5 / 100.
		assert!((destroy_progress(stone, None, true, false) - 1.0 / 150.0).abs() < 1e-6);
		// An iron pickaxe: 6 / 1.5 / 30.
		assert!((destroy_progress(stone, Some(&pickaxe), true, false) - 6.0 / 45.0).abs() < 1e-6);
		// Dirt (hardness 0.5) by hand does not need a tool: 1 / 0.5 / 30.
		assert!((destroy_progress(dirt, None, true, false) - 1.0 / 15.0).abs() < 1e-6);
		assert!((destroy_progress(dirt, Some(&shovel), true, false) - 8.0 / 15.0).abs() < 1e-6);
		// In the air, 5 times slower.
		assert!((destroy_progress(dirt, None, false, false) - 1.0 / 75.0).abs() < 1e-6);
		// A wooden pickaxe on diamond ore (hardness 3) is not correct, but keeps its speed: 2 / 3 / 100.
		let ore = default_state("diamond_ore").unwrap();
		assert!((destroy_progress(ore, Some(&wooden), true, false) - 2.0 / 300.0).abs() < 1e-6);
		let iron_ore = default_state("iron_ore").unwrap();
		assert!((destroy_progress(iron_ore, Some(&wooden), true, false) - 2.0 / 300.0).abs() < 1e-6);
		assert!(!has_correct_tool_for_drops(iron_ore, Some(&wooden)));
		assert_eq!(destroy_progress(default_state("bedrock").unwrap(), None, true, false), 0.0);
		assert_eq!(destroy_progress(default_state("short_grass").unwrap(), None, true, false), 1.0);
	}

	#[test]
	fn dig_speed_follows_the_vanilla_order() {
		let stone = default_state("stone").unwrap();
		let pickaxe = ItemStack::of("iron_pickaxe").unwrap();
		// Efficiency V adds 26 to the speed of a fast tool: (6 + 26) / 1.5 / 30.
		let efficiency = DigSpeed {
			efficiency: 26.0,
			..DigSpeed::default()
		};
		assert!((destroy_progress_with(stone, Some(&pickaxe), efficiency, true, false) - 32.0 / 45.0).abs() < 1e-6);
		// Not to the hand.
		assert!((destroy_progress_with(stone, None, efficiency, true, false) - 1.0 / 150.0).abs() < 1e-6);
		// Haste II (1.4) and Aqua Affinity (1 under water).
		let haste = DigSpeed {
			multiplier: 1.4,
			submerged: 1.0,
			..DigSpeed::default()
		};
		assert!((destroy_progress_with(stone, Some(&pickaxe), haste, true, true) - 6.0 * 1.4 / 45.0).abs() < 1e-6);
		// Under water without Aqua Affinity: 5 times slower.
		assert!((destroy_progress_with(stone, Some(&pickaxe), DigSpeed::default(), true, true) - 6.0 * 0.2 / 45.0).abs() < 1e-6);
	}

	#[test]
	fn drops_need_the_correct_tool() {
		let stone = default_state("stone").unwrap();
		let dirt = default_state("dirt").unwrap();
		let ore = default_state("diamond_ore").unwrap();
		assert!(!has_correct_tool_for_drops(stone, None));
		assert!(has_correct_tool_for_drops(stone, Some(&ItemStack::of("wooden_pickaxe").unwrap())));
		assert!(has_correct_tool_for_drops(dirt, None));
		assert!(!has_correct_tool_for_drops(ore, Some(&ItemStack::of("stone_pickaxe").unwrap())));
		assert!(has_correct_tool_for_drops(ore, Some(&ItemStack::of("iron_pickaxe").unwrap())));
	}

	#[test]
	fn stages_go_from_0_to_9() {
		assert_eq!(stage(0.25, 0), 2);
		assert_eq!(stage(0.25, 1), 5);
		assert_eq!(stage(0.25, 3), 9);
		assert_eq!(stage(0.25, 100), 9);
		assert_eq!(stage(0.0, 100), 0);
	}
}

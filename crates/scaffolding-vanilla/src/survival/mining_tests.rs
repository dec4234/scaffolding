//! Tests of mining: the dig speed, the drops with the tool rules, durability and ore experience.

use super::tests::World;
use super::*;
use crate::durability;
use crate::enchantment;
use scaffolding_core::entity::EntityType;
use scaffolding_core::inventory::slot;
use scaffolding_core::sandstone::protocol::game::player::inventory::components::{EnchantmentEntry, EnchantmentList, StructuredComponent};
use scaffolding_core::sandstone::protocol::packets::packet_parts::block::BlockFace;
use scaffolding_core::sandstone::protocol::packets::packet_parts::player::PlayerActionStatus;
use scaffolding_core::sandstone::protocol::packets::{Packet, PlayerActionPacket};
use scaffolding_core::sandstone::protocol_types::datatypes::game_types::Position;
use scaffolding_core::sandstone::protocol_types::datatypes::var_types::VarInt;
use scaffolding_core::{BlockPos, ItemStack, testing};

fn enchanted(item: &str, enchantment: i32, level: i32) -> ItemStack {
	ItemStack::of(item).unwrap().with_component(StructuredComponent::Enchantments(EnchantmentList {
		entries: vec![EnchantmentEntry {
			type_id: VarInt(enchantment),
			level: VarInt(level),
		}]
		.into(),
	}))
}

fn hold(w: &mut World, item: Option<ItemStack>) {
	let p = w.ctx.players.get_mut(w.player).unwrap();
	let held = p.hand_slot(scaffolding_core::Hand::Main);
	p.inventory_mut().set(held, item);
}

fn held(w: &World) -> Option<ItemStack> {
	let p = w.ctx.players.get(w.player).unwrap();
	p.inventory().get(p.hand_slot(scaffolding_core::Hand::Main)).cloned()
}

/// Dig a block for long enough and finish the dig.
fn mine(w: &mut World, pos: BlockPos) {
	let action = |status, sequence| {
		Packet::PlayerAction(PlayerActionPacket::new(status, Position::new(pos.x as i64, pos.y as i64, pos.z as i64), BlockFace::Top, VarInt(sequence)))
	};
	testing::receive(&mut w.ctx, w.player, action(PlayerActionStatus::StartedDigging, 1));
	w.ctx.tick += 2000;
	testing::receive(&mut w.ctx, w.player, action(PlayerActionStatus::FinishedDigging, 2));
	w.ticks(1);
}

fn dropped(w: &World) -> Vec<(String, i32)> {
	let mut items: Vec<(String, i32)> = w
		.ctx
		.entities
		.iter()
		.filter_map(|(_, e)| e.dropped_item())
		.map(|d| (d.stack().name().trim_start_matches("minecraft:").to_string(), d.stack().count()))
		.collect();
	items.sort();
	items
}

fn clear_items(w: &mut World) {
	let ids: Vec<_> = w.ctx.entities.iter().map(|(id, _)| id).collect();
	for id in ids {
		w.ctx.remove_entity(id);
	}
}

#[test]
fn the_dig_speed_follows_enchantments_and_effects() {
	let mut w = World::new(SurvivalPlugin::default());
	hold(&mut w, Some(enchanted("diamond_pickaxe", enchantment::EFFICIENCY, 5)));
	effects::add_effect(&mut w.ctx, w.player, effects::Effect::new(effects::EffectType::HASTE, 100, 1));
	w.ticks(1);
	let speed = w.ctx.players.get(w.player).unwrap().dig_speed;
	assert_eq!(speed.efficiency, 26.0);
	assert!((speed.multiplier - 1.4).abs() < 1e-6);
	assert_eq!(speed.submerged, 0.2);

	effects::add_effect(&mut w.ctx, w.player, effects::Effect::new(effects::EffectType::MINING_FATIGUE, 100, 0));
	w.ctx.players.get_mut(w.player).unwrap().inventory_mut().set(slot::HEAD, enchanted("iron_helmet", enchantment::AQUA_AFFINITY, 1));
	w.ticks(1);
	let speed = w.ctx.players.get(w.player).unwrap().dig_speed;
	assert!((speed.multiplier - 1.4 * 0.3).abs() < 1e-6);
	assert_eq!(speed.submerged, 1.0);
}

#[test]
fn blocks_drop_their_loot_with_the_correct_tool() {
	let mut w = World::new(SurvivalPlugin::default());
	let stone = BlockPos::new(1, -61, 0);
	// Stone by hand drops nothing.
	hold(&mut w, None);
	mine(&mut w, stone);
	assert_eq!(w.ctx.instances.get(w.instance).unwrap().get_block(stone), Some(0), "the stone broke");
	assert_eq!(dropped(&w), []);

	// With a pickaxe: cobblestone, and the pickaxe takes 1 damage.
	let stone = BlockPos::new(2, -61, 0);
	hold(&mut w, ItemStack::of("iron_pickaxe"));
	mine(&mut w, stone);
	assert_eq!(dropped(&w), [("cobblestone".to_string(), 1)]);
	assert_eq!(held(&w).map(|i| durability::damage(&i)), Some(1));
	clear_items(&mut w);

	// Silk Touch on an ore: the ore and no experience.
	let ore = BlockPos::new(1, -61, 1);
	w.set_block(ore, "diamond_ore");
	hold(&mut w, Some(enchanted("iron_pickaxe", enchantment::SILK_TOUCH, 1)));
	mine(&mut w, ore);
	if crate::data::is_available() {
		assert_eq!(dropped(&w), [("diamond_ore".to_string(), 1)]);
	}
	let orbs = |w: &World| w.ctx.entities.iter().filter(|(_, e)| e.entity_type() == EntityType::from_name("experience_orb").unwrap()).count();
	assert_eq!(orbs(&w), 0);
	clear_items(&mut w);

	// Without Silk Touch: diamonds and 3 to 7 experience.
	let ore = BlockPos::new(2, -61, 1);
	w.set_block(ore, "diamond_ore");
	hold(&mut w, ItemStack::of("iron_pickaxe"));
	mine(&mut w, ore);
	assert_eq!(dropped(&w), [("diamond".to_string(), 1)]);
	assert!(orbs(&w) >= 1);
}

#[test]
fn a_tool_breaks_at_its_max_damage() {
	let mut w = World::new(SurvivalPlugin::default());
	let tool = ItemStack::of("golden_pickaxe").unwrap().with_component(StructuredComponent::Damage(VarInt(31)));
	hold(&mut w, Some(tool));
	w.client.packets();
	mine(&mut w, BlockPos::new(1, -61, 0));
	assert_eq!(held(&w), None, "the pickaxe broke");
	let packets = w.client.packets();
	assert!(packets.iter().any(|p| matches!(p, Packet::EntityEvent(e) if e.entity_status as i32 == 47)), "the break particles");
	assert!(packets.iter().any(|p| matches!(p, Packet::SoundEffect(_))), "the break sound");
}

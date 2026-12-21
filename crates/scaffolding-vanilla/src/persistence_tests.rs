//! The "done when" condition of world persistence: an Anvil world with a full chest, dropped
//! items and mobs survives a restart, and an arena reset gives the template back to the
//! connected players.

use crate::blocks::BlocksPlugin;
use crate::blocks::container::{container_items, items_to_nbt, set_container_items};
use crate::mobs::{self, MobKind, MobState, MobsPlugin};
use crate::storage::anvil::AnvilChunkLoader;
use scaffolding_core::instance::block::default_state;
use scaffolding_core::instance::chunk::{BlockEntity, GeneratedEntity};
use scaffolding_core::instance::dimension::DimensionType;
use scaffolding_core::instance::generator::{FlatGenerator, FlatLayer};
use scaffolding_core::instance::template::InstanceTemplate;
use scaffolding_core::player::gamemode::GameMode;
use scaffolding_core::sandstone::protocol::game::world::block_states::{AIR, STONE};
use scaffolding_core::sandstone::protocol::packets::Packet;
use scaffolding_core::testing;
use scaffolding_core::{BlockPos, ChunkPos, EntityType, GameContext, Instance, InstanceId, ItemStack, Plugin, SavePolicy, Vec3};
use std::path::Path;
use std::sync::Arc;

const CHEST: BlockPos = BlockPos::new(1, -60, 1);

fn full_chest() -> Vec<Option<ItemStack>> {
	(0..27).map(|i| ItemStack::of(if i % 2 == 0 { "diamond" } else { "oak_log" }).map(|s| s.with_count(i + 1))).collect()
}

/// A game with the vanilla blocks and mobs (no natural spawning), and the Anvil world in `dir`.
fn server(dir: &Path) -> (GameContext, InstanceId) {
	let mut ctx = testing::context();
	BlocksPlugin.on_enable(&mut ctx);
	MobsPlugin::new().natural_spawning(false).on_enable(&mut ctx);
	let ty = DimensionType::OVERWORLD;
	let instance = Instance::new(ty, FlatGenerator::new(&ty, &[FlatLayer::new(STONE, 4)], "minecraft:plains"))
		.with_loader(AnvilChunkLoader::new(dir, ty))
		.with_save_policy(SavePolicy::OnUnload);
	let id = ctx.instances.add(instance);
	ctx.instances.get_mut(id).unwrap().load_chunk(ChunkPos::new(0, 0));
	testing::tick(&mut ctx);
	(ctx, id)
}

#[tokio::test]
async fn an_anvil_world_survives_a_restart() {
	let dir = std::env::temp_dir().join(format!("scaffolding-vanilla-persistence-{}", std::process::id()));
	let _ = std::fs::remove_dir_all(&dir);

	let (mut ctx, id) = server(&dir);
	ctx.instances.get_mut(id).unwrap().set_block(CHEST, default_state("chest").unwrap());
	assert!(set_container_items(&mut ctx, id, CHEST, &full_chest()));
	ctx.spawn_item(id, Vec3::new(4.5, -60.0, 4.5), ItemStack::of("emerald").unwrap().with_count(7), Vec3::default());
	mobs::spawn(&mut ctx, id, MobKind::Cow, Vec3::new(8.5, -60.0, 8.5)).unwrap();
	mobs::spawn(&mut ctx, id, MobKind::Zombie, Vec3::new(10.5, -60.0, 8.5)).unwrap();
	testing::tick(&mut ctx);
	assert!(ctx.save_instance(id));
	testing::wait_for_saves(&mut ctx).await;
	drop(ctx);

	let (ctx, id) = server(&dir);
	assert_eq!(container_items(&ctx, id, CHEST), Some(full_chest()), "the chest keeps its items");
	let item = ctx.entities.iter().find_map(|(_, e)| e.dropped_item().map(|d| d.stack().clone()));
	assert_eq!(item, Some(ItemStack::of("emerald").unwrap().with_count(7)));
	let mut kinds: Vec<MobKind> = ctx.entities.iter().filter_map(|(_, e)| e.get::<MobState>().map(|s| s.kind)).collect();
	kinds.sort_by_key(|k| k.name());
	assert_eq!(kinds, vec![MobKind::Cow, MobKind::Zombie], "the mobs come back with their state");
	drop(ctx);
	std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn an_arena_reset_restores_the_template_for_connected_players() {
	let ty = DimensionType::OVERWORLD;
	let mut template = InstanceTemplate::new(ty);
	for x in -8..24 {
		for z in -8..24 {
			template.set_block(BlockPos::new(x, -61, z), STONE);
		}
	}
	template.set_block(CHEST, default_state("chest").unwrap());
	let mut chest = BlockEntity::empty("minecraft:chest").unwrap();
	chest.data.add("Items", items_to_nbt(&full_chest()));
	assert!(template.set_block_entity(CHEST, chest));
	assert!(template.add_entity(GeneratedEntity::new(EntityType::from_name("cow").unwrap(), Vec3::new(6.5, -60.0, 6.5))));

	let mut ctx = testing::context();
	BlocksPlugin.on_enable(&mut ctx);
	MobsPlugin::new().natural_spawning(false).on_enable(&mut ctx);
	let id = ctx.instances.add(Instance::from_template(Arc::new(template)));
	let (player, mut client) = testing::add_player(&mut ctx, "Steve", id, Vec3::new(4.5, -60.0, 4.5), GameMode::Survival);
	testing::confirm_teleport(&mut ctx, player);
	for _ in 0..3 {
		testing::tick(&mut ctx);
	}
	let cow = |ctx: &GameContext| ctx.entities.iter().filter(|(_, e)| e.get::<MobState>().is_some_and(|s| s.kind == MobKind::Cow)).count();
	assert_eq!(cow(&ctx), 1, "the template cow is a vanilla mob");

	// The match changes the arena.
	assert!(set_container_items(&mut ctx, id, CHEST, &[ItemStack::of("dirt")]));
	ctx.instances.get_mut(id).unwrap().set_block(BlockPos::new(2, -61, 2), AIR);
	let cow_id = ctx.entities.iter().find(|(_, e)| e.get::<MobState>().is_some()).map(|(id, _)| id).unwrap();
	ctx.remove_entity(cow_id);
	ctx.spawn_item(id, Vec3::new(3.5, -60.0, 3.5), ItemStack::of("stick").unwrap(), Vec3::default());
	testing::tick(&mut ctx);
	client.packets();

	assert!(ctx.reset_instance(id).unwrap() > 0);
	testing::tick(&mut ctx);
	let world = ctx.instances.get(id).unwrap();
	assert_eq!(world.get_block(BlockPos::new(2, -61, 2)), Some(STONE));
	assert_eq!(container_items(&ctx, id, CHEST), Some(full_chest()));
	assert_eq!(cow(&ctx), 1, "the cow spawns again");
	assert_eq!(ctx.entities.iter().filter(|(_, e)| e.dropped_item().is_some()).count(), 0, "the dropped item is gone");
	assert!(ctx.players.get(player).is_some(), "the player stays connected");
	let sent = client.packets();
	assert!(
		sent.iter().any(|p| matches!(p, Packet::BlockUpdate(u) if u.block_id.0 == STONE) || matches!(p, Packet::SectionBlocksUpdate(_))),
		"the player gets the blocks of the template"
	);
	assert!(sent.iter().any(|p| matches!(p, Packet::SpawnEntity(_))), "the player sees the cow");
}

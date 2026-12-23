//! Crafting, smelting and the work blocks: `CraftingPlugin`.
//!
//! - The vanilla recipes of the server jar (see `recipes`) are the `Crafter` of the server, so
//!   the 2x2 grid of the player inventory crafts.
//! - Crafting tables open a 3x3 crafting menu. Its grid items go back to the player when the menu
//!   closes.
//! - Furnaces, blast furnaces and smokers smelt with the vanilla rules (see `furnace`).
//! - Stonecutters cut blocks with the stonecutting recipes, and smithing tables upgrade diamond
//!   gear to netherite (see `stations`).
//! - Players get the stonecutter recipes and the item sets of the furnaces and the smithing table
//!   when they join (Update Recipes), so the client shows the stonecutter recipes and predicts
//!   the slots of the menus.
//! - Like vanilla `stillValid`, a menu of a block closes when the block goes or the player is more
//!   than 8 blocks away.
//!
//! Not done: the recipe book, the special crafting recipes, armor trims, campfire cooking, and
//! the other work blocks (anvils, grindstones, enchanting tables, looms, cartography tables and
//! brewing stands).

pub mod furnace;
pub mod recipes;
pub mod stations;

use furnace::{FurnaceLogic, FurnaceState, OUTPUT};
use recipes::{VanillaCrafter, recipes};
use scaffolding_core::entity::ai::Random;
use scaffolding_core::event::{BlockBreak, BlockTick, PlayerInteractBlock, PlayerJoin, ServerTick};
use scaffolding_core::instance::block::{BlockPos, block_index, block_name};
use scaffolding_core::inventory::{Menu, MenuKind, MenuShare};
use scaffolding_core::player::gamemode::GameMode;
use scaffolding_core::sandstone::protocol::game::player::inventory::slotdata::ItemStackTemplate;
use scaffolding_core::sandstone::protocol::game::player::inventory::slots::SlotDisplay;
use scaffolding_core::sandstone::protocol::packets::packet_parts::{PropertySet, StonecutterRecipe};
use scaffolding_core::sandstone::protocol::packets::{Packet, UpdateRecipesPacket};
use scaffolding_core::sandstone::protocol::serialization::serializer_types::PrefixedArray;
use scaffolding_core::sandstone::protocol_types::datatypes::internal_types::{IDSet, Identifier};
use scaffolding_core::sandstone::protocol_types::datatypes::var_types::VarInt;
use scaffolding_core::{Cancellable, GameContext, Hand, InstanceId, ItemStack, PlayerId, Plugin, Priority, TextComponent, Vec3};
use std::collections::HashMap;
use std::sync::Arc;

/// The distance at which a menu of a block closes (vanilla `stillValid`: 8 blocks from the
/// center).
const MENU_RANGE: f64 = 8.0;
/// The ticks between the checks of the open menus.
const MENU_CHECK_INTERVAL: u64 = 5;

/// Adds the crafting grids, the crafting table, the furnaces, the stonecutter and the smithing
/// table.
pub struct CraftingPlugin;

impl Plugin for CraftingPlugin {
	fn name(&self) -> &str {
		"vanilla-crafting"
	}

	fn on_enable(&mut self, ctx: &mut GameContext) {
		ctx.set_crafter(Arc::new(VanillaCrafter));
		ctx.resources.insert(StationMenus::default());
		ctx.resources.insert(OpenFurnaces::default());
		ctx.events.listen::<PlayerJoin>().handle(|ctx, e| send_recipes(ctx, e.player));
		ctx.events.listen::<PlayerInteractBlock>().priority(Priority::NORMAL).handle(|ctx, e| {
			let Some(station) = Station::of(e.block) else { return };
			let Some(player) = ctx.players.get(e.player) else { return };
			// Like vanilla: a sneaking player with an item uses the item.
			if player.game_mode == GameMode::Spectator || (player.is_sneaking() && (player.item_in_hand(Hand::Main).is_some() || player.item_in_hand(Hand::Off).is_some())) {
				return;
			}
			e.cancel();
			if e.hand == Hand::Main {
				open(ctx, e.player, e.instance, e.position, e.block, station);
			}
		});
		ctx.events.listen::<BlockTick>().handle(|ctx, e| {
			if furnace::kind_of(e.block).is_some() {
				tick_furnace(ctx, e.instance, e.position);
			}
		});
		ctx.events.listen::<BlockBreak>().priority(Priority::MONITOR).ignore_cancelled().handle(|ctx, e| {
			if furnace::kind_of(e.block).is_some() {
				break_furnace(ctx, e.instance, e.position);
			}
		});
		ctx.events.listen::<ServerTick>().handle(|ctx, e| {
			if e.tick.is_multiple_of(MENU_CHECK_INTERVAL) {
				check_menus(ctx);
			}
		});
	}
}

/// A work block with a menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Station {
	CraftingTable,
	Furnace,
	Stonecutter,
	SmithingTable,
}

impl Station {
	fn of(state: i32) -> Option<Self> {
		Some(match block_name(state)? {
			"minecraft:crafting_table" => Station::CraftingTable,
			"minecraft:stonecutter" => Station::Stonecutter,
			"minecraft:smithing_table" => Station::SmithingTable,
			_ if furnace::kind_of(state).is_some() => Station::Furnace,
			_ => return None,
		})
	}
}

/// The block of the open menu of each player, for the checks of `check_menus`.
#[derive(Default)]
struct StationMenus(HashMap<PlayerId, (InstanceId, BlockPos, Option<usize>)>);

/// The share key of each furnace with an open menu.
#[derive(Default)]
struct OpenFurnaces(HashMap<(InstanceId, BlockPos), MenuShare>);

/// Send the stonecutter recipes and the item sets (Update Recipes).
fn send_recipes(ctx: &GameContext, player: PlayerId) {
	let Some(p) = ctx.players.get(player) else { return };
	p.connection.send(Packet::UpdateRecipes(recipes_packet()));
}

/// The Update Recipes packet: the item sets of the furnaces and the smithing table, and the
/// stonecutter recipes in the order that the button numbers use.
pub fn recipes_packet() -> UpdateRecipesPacket {
	let all = recipes();
	let set = |name: &str, items: Vec<i32>| {
		let mut items = items;
		items.sort_unstable();
		items.dedup();
		Identifier::new("minecraft", name).ok().map(|identifier| PropertySet {
			identifier,
			items: PrefixedArray::new(items.into_iter().map(VarInt).collect()),
		})
	};
	let cooking = |kind| all.cooking.iter().filter(|r| r.kind == kind).flat_map(|r| r.ingredient.0.clone()).collect::<Vec<i32>>();
	use recipes::CookingKind as K;
	let sets: Vec<PropertySet> = [
		set("furnace_input", cooking(K::Smelting)),
		set("blast_furnace_input", cooking(K::Blasting)),
		set("smoker_input", cooking(K::Smoking)),
		set("campfire_input", cooking(K::Campfire)),
		set("smithing_template", all.smithing.iter().flat_map(|r| r.template.0.clone()).collect()),
		set("smithing_base", all.smithing.iter().flat_map(|r| r.base.0.clone()).collect()),
		set("smithing_addition", all.smithing.iter().flat_map(|r| r.addition.0.clone()).collect()),
	]
	.into_iter()
	.flatten()
	.collect();
	let cuts = all
		.stonecutting
		.iter()
		.map(|r| StonecutterRecipe {
			id_set: IDSet {
				typ: VarInt(r.ingredient.0.len() as i32 + 1),
				tag_name: None,
				ids: Some(r.ingredient.0.iter().copied().map(VarInt).collect()),
			},
			slot_display: SlotDisplay::ItemStack(ItemStackTemplate {
				item_id: VarInt(r.result.item()),
				item_count: VarInt(r.result.count()),
				components_to_add: Vec::new(),
				components_to_remove: Vec::new(),
			}),
		})
		.collect();
	UpdateRecipesPacket::new(PrefixedArray::new(sets), PrefixedArray::new(cuts))
}

/// Give items to a player; the items that do not fit fall at the feet of the player.
fn give_back(ctx: &mut GameContext, player: PlayerId, items: Vec<ItemStack>) {
	for item in items {
		let Some(p) = ctx.players.get_mut(player) else { return };
		let Some(rest) = p.inventory_mut().add_item(item) else { continue };
		let (instance, at) = (p.instance(), p.position);
		crate::death::spawn_item(ctx, instance, Vec3::new(at.x, at.y + 1.0, at.z), rest, Vec3::new(0.0, 0.1, 0.0));
	}
}

/// A close handler that gives the items of the input slots back to the player (vanilla
/// `clearContainer`).
fn return_inputs(inputs: std::ops::Range<usize>) -> impl FnOnce(&mut GameContext, PlayerId, &mut Menu) + Send + 'static {
	move |ctx, player, menu| {
		ctx.resources.get_mut::<StationMenus>().map(|m| m.0.remove(&player));
		let items: Vec<ItemStack> = inputs.filter_map(|i| menu.set(i, None)).collect();
		give_back(ctx, player, items);
	}
}

fn open(ctx: &mut GameContext, player: PlayerId, instance: InstanceId, pos: BlockPos, state: i32, station: Station) {
	let menu = match station {
		Station::CraftingTable => Menu::crafting_table(TextComponent::translatable("container.crafting"), Arc::new(VanillaCrafter)).on_close(return_inputs(1..10)),
		Station::Stonecutter => Menu::new(MenuKind::Stonecutter, TextComponent::translatable("container.stonecutter"))
			.with_logic(stations::StonecutterLogic::default())
			.on_close(return_inputs(0..1)),
		Station::SmithingTable => Menu::new(MenuKind::Smithing, TextComponent::translatable("container.upgrade")).with_logic(stations::SmithingLogic).on_close(return_inputs(0..3)),
		Station::Furnace => {
			let Some(menu) = furnace_menu(ctx, instance, pos) else { return };
			menu
		}
	};
	ctx.open_menu(player, menu);
	if ctx.players.get(player).is_some_and(|p| p.menu().is_some())
		&& let Some(menus) = ctx.resources.get_mut::<StationMenus>()
	{
		menus.0.insert(player, (instance, pos, block_index(state)));
	}
}

/// The menu of the furnace at `pos`, with its items and properties, shared with the other
/// viewers of the furnace.
fn furnace_menu(ctx: &mut GameContext, instance: InstanceId, pos: BlockPos) -> Option<Menu> {
	let (kind, state) = furnace::state_at(ctx, instance, pos)?;
	let share = *ctx.resources.get_mut::<OpenFurnaces>()?.0.entry((instance, pos)).or_insert_with(MenuShare::new);
	let (menu_kind, title) = furnace::menu_of(kind);
	let mut menu = Menu::new(menu_kind, TextComponent::translatable(title)).shared(share).with_logic(FurnaceLogic {
		kind,
	});
	for (i, item) in state.items.iter().enumerate() {
		menu.set(i, item.clone());
	}
	for (i, value) in state.properties().into_iter().enumerate() {
		menu.set_property(i, value);
	}
	let menu = menu
		.on_change(move |ctx, _, menu| furnace_items_changed(ctx, instance, pos, menu))
		.on_take(move |ctx, player, slot, _| {
			if slot == OUTPUT {
				award_furnace_experience(ctx, player, instance, pos);
			}
		})
		.on_close(move |ctx, player, _| {
			ctx.resources.get_mut::<StationMenus>().map(|m| m.0.remove(&player));
		});
	Some(menu)
}

/// A click changed the items of a furnace menu: write them into the block entity and start the
/// ticks. A new input item starts its cook from 0.
fn furnace_items_changed(ctx: &mut GameContext, instance: InstanceId, pos: BlockPos, menu: &Menu) {
	let Some((kind, mut state)) = furnace::state_at(ctx, instance, pos) else { return };
	let old_input = state.items.first().cloned().flatten();
	state.items = (0..3).map(|i| menu.get(i).cloned()).collect();
	let new_input = state.items.first().cloned().flatten();
	if old_input.as_ref().map(ItemStack::item) != new_input.as_ref().map(ItemStack::item) {
		state.cook_spent = 0;
		state.cook_total = furnace::cook_time(kind, new_input.as_ref());
	}
	furnace::write_state(ctx, instance, pos, &state);
	ctx.schedule_block_tick(instance, pos, 1);
}

/// One tick of a furnace: the vanilla rules, the block entity, the next tick and the menus of the
/// viewers.
fn tick_furnace(ctx: &mut GameContext, instance: InstanceId, pos: BlockPos) {
	let Some((kind, mut state)) = furnace::state_at(ctx, instance, pos) else { return };
	if furnace::tick(kind, &mut state) {
		furnace::write_state(ctx, instance, pos, &state);
	}
	if state.is_lit() || state.cook_spent > 0 {
		ctx.schedule_block_tick(instance, pos, 1);
	}
	let Some(share) = ctx.resources.get::<OpenFurnaces>().and_then(|o| o.0.get(&(instance, pos))).copied() else { return };
	let mut viewers = 0;
	for (_, player) in ctx.players.iter_mut() {
		let Some(menu) = player.menu_mut().filter(|m| m.share() == Some(share)) else { continue };
		viewers += 1;
		for (i, item) in state.items.iter().enumerate() {
			if menu.get(i) != item.as_ref() {
				menu.set(i, item.clone());
			}
		}
		for (i, value) in state.properties().into_iter().enumerate() {
			menu.set_property(i, value);
		}
	}
	if viewers == 0
		&& let Some(open) = ctx.resources.get_mut::<OpenFurnaces>()
	{
		open.0.remove(&(instance, pos));
	}
}

/// A player took items from the output: the experience of the used recipes.
fn award_furnace_experience(ctx: &mut GameContext, player: PlayerId, instance: InstanceId, pos: BlockPos) {
	let Some((_, mut state)) = furnace::state_at(ctx, instance, pos) else { return };
	if state.recipes_used.is_empty() {
		return;
	}
	let mut random = Random::from_counter();
	let xp = furnace::take_experience(&mut state, &mut random);
	furnace::write_state(ctx, instance, pos, &state);
	let Some(p) = ctx.players.get(player) else { return };
	let (at, world) = (p.position, p.instance());
	if xp > 0 {
		crate::experience::spawn_orbs(ctx, world, at, xp);
	}
}

/// A broken furnace drops its items and the experience of its used recipes.
fn break_furnace(ctx: &mut GameContext, instance: InstanceId, pos: BlockPos) {
	let Some((_, mut state)) = furnace::state_at(ctx, instance, pos) else { return };
	let viewers: Vec<PlayerId> = ctx.resources.get::<StationMenus>().map(|m| m.0.iter().filter(|(_, v)| v.0 == instance && v.1 == pos).map(|(p, _)| *p).collect()).unwrap_or_default();
	for player in viewers {
		ctx.close_menu(player);
	}
	let mut random = Random::from_counter();
	let xp = furnace::take_experience(&mut state, &mut random);
	for item in state.items.into_iter().flatten() {
		crate::loot::pop_resource(ctx, instance, pos, item, &mut random);
	}
	if xp > 0 {
		crate::experience::spawn_orbs(ctx, instance, furnace::center(pos), xp);
	}
}

/// Close the menus whose block is gone or too far (vanilla `stillValid`).
fn check_menus(ctx: &mut GameContext) {
	let Some(menus) = ctx.resources.get::<StationMenus>() else { return };
	let mut close = Vec::new();
	for (player, (instance, pos, block)) in &menus.0 {
		let Some(p) = ctx.players.get(*player) else {
			close.push(*player);
			continue;
		};
		let current = ctx.instances.get(*instance).and_then(|w| w.get_block(*pos)).and_then(block_index);
		let center = furnace::center(*pos);
		let (dx, dy, dz) = (p.position.x - center.x, p.position.y - center.y, p.position.z - center.z);
		if p.instance() != *instance || current != *block || dx * dx + dy * dy + dz * dz > MENU_RANGE * MENU_RANGE || p.menu().is_none() {
			close.push(*player);
		}
	}
	for player in close {
		if let Some(m) = ctx.resources.get_mut::<StationMenus>() {
			m.0.remove(&player);
		}
		ctx.close_menu(player);
	}
}

/// The state of a furnace, for tests and plugins.
pub fn furnace_state(ctx: &GameContext, instance: InstanceId, pos: BlockPos) -> Option<FurnaceState> {
	furnace::state_at(ctx, instance, pos).map(|(_, s)| s)
}

#[cfg(test)]
mod tests;

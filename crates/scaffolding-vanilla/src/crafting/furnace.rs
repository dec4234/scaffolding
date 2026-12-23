//! Furnaces, blast furnaces and smokers (vanilla `AbstractFurnaceBlockEntity`).
//!
//! The state of a furnace is in its block entity, in the vanilla tags (`Items`,
//! `lit_time_remaining`, `lit_total_time`, `cooking_time_spent`, `cooking_total_time` and
//! `RecipesUsed`), so it is saved with the chunk and a vanilla server reads it.
//!
//! - A furnace works in scheduled block ticks: one tick each game tick while it burns fuel or has
//!   cook progress. The ticks are saved with the chunk, so a furnace goes on after a restart. A
//!   change of its items starts the ticks.
//! - Each tick follows the vanilla rules: the fuel burns down, a new fuel item burns when there
//!   is an input with a recipe and room for the result, the cook progress goes up while the fuel
//!   burns and goes down by 2 when it does not, and a done cook moves the result into the output.
//!   A blast furnace and a smoker cook two times faster and burn fuel two times faster (the 26.3
//!   `fast_cooking` rules). The `lit` property of the block follows the fuel.
//! - The menu has the vanilla slots (input, fuel, output) and properties (fuel time, cook
//!   progress). The fuel slot takes fuel and buckets. Many players can open one furnace.
//! - A player that takes items from the output gets the experience of the recipes that the
//!   furnace used (vanilla `RecipesUsed`).
//! - A broken furnace drops its items and its experience.

use super::recipes::{CookingKind, recipes};
use crate::blocks::container::{items_from_nbt, items_to_nbt};
use scaffolding_core::entity::ai::Random;
use scaffolding_core::instance::block::{BlockPos, block_name, property, with_property};
use scaffolding_core::instance::chunk::BlockEntity;
use scaffolding_core::inventory::{MenuKind, MenuLogic};
use scaffolding_core::sandstone::protocol_types::datatypes::nbt::{NbtCompound, NbtTag};
use scaffolding_core::tags::item_has_tag;
use scaffolding_core::{GameContext, InstanceId, ItemStack, Vec3};
use std::collections::BTreeMap;
use std::ops::Range;

/// The furnace slots.
pub const INPUT: usize = 0;
pub const FUEL: usize = 1;
pub const OUTPUT: usize = 2;

/// The kind of a furnace block.
pub fn kind_of(state: i32) -> Option<CookingKind> {
	match block_name(state)? {
		"minecraft:furnace" => Some(CookingKind::Smelting),
		"minecraft:blast_furnace" => Some(CookingKind::Blasting),
		"minecraft:smoker" => Some(CookingKind::Smoking),
		_ => None,
	}
}

/// The menu kind and the vanilla title of a furnace kind.
pub fn menu_of(kind: CookingKind) -> (MenuKind, &'static str) {
	match kind {
		CookingKind::Blasting => (MenuKind::BlastFurnace, "container.blast_furnace"),
		CookingKind::Smoking => (MenuKind::Smoker, "container.smoker"),
		_ => (MenuKind::Furnace, "container.furnace"),
	}
}

/// True for the blocks that cook and burn two times faster (the 26.3 `fast_cooking` predicate).
fn is_fast(kind: CookingKind) -> bool {
	matches!(kind, CookingKind::Blasting | CookingKind::Smoking)
}

/// The burn time of a fuel in a furnace, in ticks (vanilla `FuelValues`), or `None` for no fuel.
pub fn fuel_time(item: &ItemStack) -> Option<i32> {
	let name = item.name().trim_start_matches("minecraft:");
	let id = item.item();
	let tag = |t: &str| item_has_tag(t, id);
	Some(match name {
		"lava_bucket" => 20000,
		"coal_block" => 16000,
		"dried_kelp_block" => 4001,
		"blaze_rod" => 2400,
		"coal" | "charcoal" => 1600,
		"bamboo" | "scaffolding" => 50,
		"stick" | "bowl" | "dead_bush" | "azalea" | "flowering_azalea" | "short_dry_grass" | "tall_dry_grass" => 100,
		"bow" | "crossbow" | "fishing_rod" | "ladder" | "crafting_table" | "cartography_table" | "fletching_table" | "smithing_table" | "loom" | "bookshelf" | "chiseled_bookshelf" | "lectern" | "composter" | "note_block"
		| "jukebox" | "barrel" | "chest" | "trapped_chest" | "daylight_detector" | "mangrove_roots" | "bamboo_mosaic" | "bamboo_mosaic_stairs" => 300,
		"bamboo_mosaic_slab" => 150,
		"wooden_pickaxe" | "wooden_axe" | "wooden_shovel" | "wooden_hoe" | "wooden_sword" | "wooden_spear" => 200,
		_ if tag("minecraft:boats") || tag("minecraft:chest_boats") => 1200,
		_ if tag("minecraft:hanging_signs") => 800,
		_ if tag("minecraft:logs") || tag("minecraft:planks") || tag("minecraft:bamboo_blocks") || tag("minecraft:wooden_stairs") || tag("minecraft:wooden_trapdoors") || tag("minecraft:wooden_pressure_plates") || tag("minecraft:wooden_fences") || tag("minecraft:fence_gates") || tag("minecraft:banners") || tag("minecraft:wooden_shelves") => 300,
		_ if tag("minecraft:signs") || tag("minecraft:wooden_doors") => 200,
		_ if tag("minecraft:wooden_slabs") => 150,
		_ if tag("minecraft:wooden_buttons") || tag("minecraft:saplings") || tag("minecraft:wool") => 100,
		_ if tag("minecraft:wool_carpets") => 67,
		_ => return None,
	})
}

/// The state of a furnace, from its block entity.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct FurnaceState {
	pub items: Vec<Option<ItemStack>>,
	pub lit_remaining: i32,
	pub lit_total: i32,
	pub cook_spent: i32,
	pub cook_total: i32,
	/// The recipes that made the items in the output since the last take, with their counts.
	pub recipes_used: BTreeMap<String, i32>,
}

fn short(data: &NbtCompound, key: &str) -> i32 {
	match data.get(key) {
		Some(NbtTag::Short(v)) => *v as i32,
		Some(NbtTag::Int(v)) => *v,
		_ => 0,
	}
}

impl FurnaceState {
	pub fn read(data: &NbtCompound) -> Self {
		let mut recipes_used = BTreeMap::new();
		if let Some(NbtTag::Compound(used)) = data.get("RecipesUsed") {
			for (id, count) in used.iter() {
				if let NbtTag::Int(n) = count {
					recipes_used.insert(id.clone(), *n);
				}
			}
		}
		Self {
			items: data.get("Items").map_or_else(|| vec![None; 3], |t| items_from_nbt(t, 3)),
			lit_remaining: short(data, "lit_time_remaining"),
			lit_total: short(data, "lit_total_time"),
			cook_spent: short(data, "cooking_time_spent"),
			cook_total: short(data, "cooking_total_time"),
			recipes_used,
		}
	}

	pub fn write(&self, data: &mut NbtCompound) {
		let clamp = |v: i32| v.clamp(0, i16::MAX as i32) as i16;
		data.add("Items", items_to_nbt(&self.items));
		data.add("lit_time_remaining", clamp(self.lit_remaining));
		data.add("lit_total_time", clamp(self.lit_total));
		data.add("cooking_time_spent", clamp(self.cook_spent));
		data.add("cooking_total_time", clamp(self.cook_total));
		let mut used = NbtCompound::new_no_name();
		for (id, count) in &self.recipes_used {
			used.add(id.as_str(), *count);
		}
		data.add("RecipesUsed", NbtTag::Compound(used));
	}

	pub fn is_lit(&self) -> bool {
		self.lit_remaining > 0
	}

	fn item(&self, slot: usize) -> Option<&ItemStack> {
		self.items.get(slot).and_then(Option::as_ref)
	}

	/// The values of the menu properties.
	pub fn properties(&self) -> [i16; 4] {
		let clamp = |v: i32| v.clamp(0, i16::MAX as i32) as i16;
		[clamp(self.lit_remaining), clamp(self.lit_total), clamp(self.cook_spent), clamp(self.cook_total)]
	}
}

/// The cook time of an input in a furnace kind (0 without a recipe).
pub fn cook_time(kind: CookingKind, input: Option<&ItemStack>) -> i32 {
	let Some(recipe) = input.and_then(|i| recipes().cooking_for(kind, i)) else { return 0 };
	if is_fast(kind) {
		(recipe.time / 2).max(1)
	} else {
		recipe.time
	}
}

/// One tick of a furnace (vanilla `AbstractFurnaceBlockEntity.serverTick`). Returns true if the
/// state changed.
pub fn tick(kind: CookingKind, state: &mut FurnaceState) -> bool {
	let before = state.clone();
	if state.is_lit() {
		state.lit_remaining -= 1;
	}
	let has_input = state.item(INPUT).is_some();
	let has_fuel = state.item(FUEL).is_some();
	if state.is_lit() || (has_fuel && has_input) {
		let recipe = state.item(INPUT).and_then(|i| recipes().cooking_for(kind, i)).cloned();
		let can_burn = recipe.as_ref().is_some_and(|r| fits(state.item(OUTPUT), &r.result));
		if !state.is_lit() && can_burn {
			let fuel = state.item(FUEL).cloned();
			let time = fuel.as_ref().and_then(fuel_time).unwrap_or(0);
			let time = if is_fast(kind) { time / 2 } else { time };
			state.lit_remaining = time;
			state.lit_total = time;
			if state.is_lit()
				&& let Some(fuel) = fuel
			{
				let left = fuel.count() - 1;
				state.items[FUEL] = if left > 0 {
					Some(fuel.copy_with_count(left))
				} else {
					super::recipes::remainder(&fuel)
				};
			}
		}
		if state.is_lit() && can_burn {
			state.cook_spent += 1;
			if state.cook_total <= 0 {
				state.cook_total = cook_time(kind, state.item(INPUT));
			}
			if state.cook_spent >= state.cook_total
				&& let Some(recipe) = recipe
			{
				state.cook_spent = 0;
				burn(state, &recipe.result);
				*state.recipes_used.entry(recipe.id.clone()).or_insert(0) += 1;
				state.cook_total = cook_time(kind, state.item(INPUT));
			}
		} else {
			state.cook_spent = 0;
		}
	} else if state.cook_spent > 0 {
		state.cook_spent = (state.cook_spent - 2).clamp(0, state.cook_total.max(0));
	}
	*state != before
}

/// True if `result` fits into the output.
fn fits(output: Option<&ItemStack>, result: &ItemStack) -> bool {
	match output {
		None => true,
		Some(out) => out.is_similar(result) && out.count() + result.count() <= out.max_stack_size(),
	}
}

/// Move one cook into the output and use one input (a wet sponge fills a bucket in the fuel
/// slot, like vanilla).
fn burn(state: &mut FurnaceState, result: &ItemStack) {
	let Some(input) = state.items[INPUT].take() else { return };
	state.items[OUTPUT] = Some(match state.items[OUTPUT].take() {
		Some(out) => out.copy_with_count(out.count() + result.count()),
		None => result.clone(),
	});
	if input.name() == "minecraft:wet_sponge" && state.item(FUEL).is_some_and(|f| f.name() == "minecraft:bucket") {
		state.items[FUEL] = ItemStack::of("water_bucket");
	}
	let left = input.count() - 1;
	state.items[INPUT] = (left > 0).then(|| input.copy_with_count(left));
}

/// The experience of the used recipes, and an empty list (vanilla
/// `awardUsedRecipesAndPopExperience`): the sum of count times experience, with the fraction as
/// a chance of one more point.
pub fn take_experience(state: &mut FurnaceState, random: &mut Random) -> i32 {
	let all = recipes();
	let mut total = 0;
	for (id, count) in std::mem::take(&mut state.recipes_used) {
		let Some(recipe) = all.cooking.iter().find(|r| r.id == id) else { continue };
		let xp = count as f32 * recipe.experience;
		let whole = xp.floor() as i32;
		let fraction = xp - whole as f32;
		total += whole + i32::from(fraction > 0.0 && (random.float() as f32) < fraction);
	}
	total
}

/// The rules of the furnace menu slots.
pub struct FurnaceLogic {
	pub kind: CookingKind,
}

impl MenuLogic for FurnaceLogic {
	fn may_place(&self, slot: usize, item: &ItemStack) -> bool {
		match slot {
			INPUT => true,
			FUEL => fuel_time(item).is_some() || item.name() == "minecraft:bucket",
			_ => false,
		}
	}

	fn reports_takes(&self, slot: usize) -> bool {
		slot == OUTPUT
	}

	fn quick_move_targets(&self, item: &ItemStack, _size: usize) -> Vec<Range<usize>> {
		if recipes().cooking_for(self.kind, item).is_some() {
			vec![INPUT..INPUT + 1]
		} else if self.may_place(FUEL, item) {
			vec![FUEL..FUEL + 1]
		} else {
			Vec::new()
		}
	}
}

/// The state of the furnace at a position, or `None` if the block is not a furnace.
pub fn state_at(ctx: &GameContext, instance: InstanceId, pos: BlockPos) -> Option<(CookingKind, FurnaceState)> {
	let world = ctx.instances.get(instance)?;
	let kind = kind_of(world.get_block(pos)?)?;
	Some((kind, world.block_entity(pos).map(|b| FurnaceState::read(&b.data)).unwrap_or_else(|| FurnaceState {
		items: vec![None; 3],
		..FurnaceState::default()
	})))
}

/// Write the state of a furnace into its block entity and set the `lit` property.
pub fn write_state(ctx: &mut GameContext, instance: InstanceId, pos: BlockPos, state: &FurnaceState) {
	let Some(world) = ctx.instances.get_mut(instance) else { return };
	let Some(block) = world.get_block(pos) else { return };
	let Some(name) = block_name(block) else { return };
	let Some(mut entity) = world.block_entity(pos).cloned().or_else(|| BlockEntity::empty(name)) else { return };
	state.write(&mut entity.data);
	world.set_block_entity(pos, entity);
	let lit = if state.is_lit() { "true" } else { "false" };
	if property(block, "lit") != Some(lit)
		&& let Some(new) = with_property(block, "lit", lit)
	{
		world.set_block(pos, new);
	}
}

/// The center of a block.
pub(crate) fn center(pos: BlockPos) -> Vec3 {
	Vec3::new(pos.x as f64 + 0.5, pos.y as f64 + 0.5, pos.z as f64 + 0.5)
}

#[cfg(test)]
mod tests {
	use super::*;

	fn state(input: Option<ItemStack>, fuel: Option<ItemStack>) -> FurnaceState {
		FurnaceState {
			items: vec![input, fuel, None],
			..FurnaceState::default()
		}
	}

	#[test]
	fn fuel_values() {
		assert_eq!(fuel_time(&ItemStack::of("coal").unwrap()), Some(1600));
		assert_eq!(fuel_time(&ItemStack::of("oak_planks").unwrap()), Some(300));
		assert_eq!(fuel_time(&ItemStack::of("oak_slab").unwrap()), Some(150));
		assert_eq!(fuel_time(&ItemStack::of("lava_bucket").unwrap()), Some(20000));
		assert_eq!(fuel_time(&ItemStack::of("stone").unwrap()), None);
	}

	#[test]
	fn a_furnace_smelts_with_the_vanilla_timing() {
		if !crate::data::is_available() {
			return;
		}
		let mut s = state(ItemStack::of("raw_iron").map(|i| i.with_count(2)), ItemStack::of("oak_planks"));
		assert!(tick(CookingKind::Smelting, &mut s));
		assert_eq!((s.lit_remaining, s.lit_total, s.cook_spent, s.cook_total), (300, 300, 1, 200));
		assert_eq!(s.items[FUEL], None, "the plank burns");
		for _ in 0..199 {
			tick(CookingKind::Smelting, &mut s);
		}
		assert_eq!(s.items[OUTPUT].as_ref().map(|i| (i.name(), i.count())), Some(("minecraft:iron_ingot", 1)));
		assert_eq!(s.items[INPUT].as_ref().map(ItemStack::count), Some(1));
		assert_eq!(s.recipes_used.values().sum::<i32>(), 1);
		// 101 ticks of fuel are left: not enough for the second ingot, so the progress goes back.
		assert_eq!(s.lit_remaining, 101);
		for _ in 0..100 {
			tick(CookingKind::Smelting, &mut s);
		}
		assert!(s.is_lit());
		assert_eq!(s.cook_spent, 100);
		tick(CookingKind::Smelting, &mut s);
		assert!(!s.is_lit());
		assert_eq!(s.cook_spent, 98);
		let mut random = Random::new(1);
		let xp = take_experience(&mut s, &mut random);
		assert!((0..=1).contains(&xp));
		assert!(s.recipes_used.is_empty());
	}

	#[test]
	fn a_blast_furnace_is_two_times_faster() {
		if !crate::data::is_available() {
			return;
		}
		let mut s = state(ItemStack::of("raw_iron"), ItemStack::of("coal"));
		tick(CookingKind::Blasting, &mut s);
		assert_eq!((s.lit_total, s.cook_total), (800, 100));
		let mut s = state(ItemStack::of("beef"), ItemStack::of("coal"));
		assert!(!tick(CookingKind::Blasting, &mut s), "no blasting recipe for beef: the coal stays");
		assert!(s.items[FUEL].is_some());
	}

	#[test]
	fn the_state_survives_the_block_entity_form() {
		let mut s = state(ItemStack::of("raw_gold"), ItemStack::of("coal"));
		s.lit_remaining = 55;
		s.cook_total = 200;
		s.recipes_used.insert("minecraft:iron_ingot".into(), 3);
		let mut data = NbtCompound::new_no_name();
		s.write(&mut data);
		assert_eq!(FurnaceState::read(&data), s);
	}
}

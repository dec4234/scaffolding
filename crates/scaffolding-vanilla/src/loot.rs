//! Block loot tables: the items that a block drops, from the vanilla loot tables of the server jar
//! (see `data`), with the tool rules (Silk Touch, Fortune, shears), the block state, the
//! explosion decay and the random counts.
//!
//! `block_loot` reads the table of the block (`loot_table/blocks/<name>`) and runs it with a
//! `LootContext`. The parts of the vanilla format that block tables use are known:
//!
//! - Entries: `item`, `alternatives`, `group`, `sequence` and `empty`, with weights. `dynamic`
//!   entries (the contents of a block entity) give nothing: the block code drops them.
//! - Conditions: `survives_explosion`, `match_block` (`block_state_property`), `match_tool`
//!   (items and enchantments), `table_bonus`, `random_chance`, `location_check` (the block at an
//!   offset), `entity_properties` (only the check that an entity broke the block), `any_of`,
//!   `all_of`, `inverted`, and the references to the predicates of the jar (for example
//!   `minecraft:tool/can_silk_touch`).
//! - Modifiers: `set_count`, `apply_bonus` (`ore_drops`, `uniform_bonus_count`,
//!   `binomial_with_bonus_count`), `explosion_decay`, `limit_count` and `copy_components` (the
//!   custom name only).
//!
//! An unknown condition fails and an unknown modifier does nothing. Without the vanilla data (a
//! build with `SCAFFOLDING_SKIP_TEMPLATES=1`), `block_loot` returns `None` and the callers use
//! `block_drops::block_drop`.

use crate::enchantment;
use scaffolding_core::ItemStack;
use scaffolding_core::entity::ai::Random;
use scaffolding_core::instance::block::{block_name, property};
use scaffolding_core::sandstone::protocol_types::datatypes::nbt::{NbtCompound, NbtTag};
use scaffolding_core::tags::{block_has_tag, item_has_tag};
use scaffolding_core::instance::block::BlockPos;
use scaffolding_core::{GameContext, InstanceId, TextComponent, Vec3};
use serde_json::Value;

/// The block at an offset from the broken block (x, y, z), for `location_check`.
pub type BlockAt<'a> = &'a dyn Fn(i32, i32, i32) -> Option<i32>;

/// What the loot table of a block knows about the break.
#[derive(Clone, Copy)]
pub struct LootContext<'a> {
	/// The state of the broken block.
	pub state: i32,
	/// The data of its block entity.
	pub block_entity: Option<&'a NbtCompound>,
	/// The tool of the player that broke the block.
	pub tool: Option<&'a ItemStack>,
	/// The radius of the explosion that broke the block (`None` for a break by a player).
	pub explosion_radius: Option<f32>,
	/// True if an entity broke the block (a player). Snow layers drop only then.
	pub has_entity: bool,
	/// The blocks near the broken block (for tall plants). `None` makes `location_check` fail.
	pub block_at: Option<BlockAt<'a>>,
}

impl<'a> LootContext<'a> {
	/// A break by a player with a tool.
	pub fn player(state: i32, tool: Option<&'a ItemStack>) -> Self {
		Self {
			state,
			block_entity: None,
			tool,
			explosion_radius: None,
			has_entity: true,
			block_at: None,
		}
	}

	/// A break by an explosion of `radius`.
	pub fn explosion(state: i32, radius: f32) -> Self {
		Self {
			state,
			block_entity: None,
			tool: None,
			explosion_radius: Some(radius),
			has_entity: false,
			block_at: None,
		}
	}

	pub fn with_block_entity(mut self, data: Option<&'a NbtCompound>) -> Self {
		self.block_entity = data;
		self
	}

	pub fn with_neighbors(mut self, block_at: BlockAt<'a>) -> Self {
		self.block_at = Some(block_at);
		self
	}

	/// A break with no entity (a block that a rule or a fluid removed).
	pub fn without_entity(mut self) -> Self {
		self.has_entity = false;
		self
	}

	/// The level of an enchantment (by name) on the tool.
	fn level(&self, name: &str) -> i32 {
		let Some(tool) = self.tool else { return 0 };
		enchantment::by_name(name).map_or(0, |id| enchantment::level(tool, id))
	}
}

/// The items that a block drops, or `None` if the block has no loot table (no vanilla data, or a
/// block with no table, like air). The stacks have at most their max stack size.
pub fn block_loot(ctx: &LootContext, random: &mut Random) -> Option<Vec<ItemStack>> {
	let name = block_name(ctx.state)?.trim_start_matches("minecraft:");
	let json = crate::data::get(&format!("loot_table/blocks/{name}"))?;
	let table: Value = serde_json::from_str(json).ok()?;
	Some(run_table(&table, ctx, random))
}

/// The items that a block drops: the vanilla loot table, or the item of `block_drops::block_drop`
/// in a build with no vanilla data (with the explosion chance of `1 / radius`).
pub fn drops(ctx: &LootContext, random: &mut Random) -> Vec<ItemStack> {
	if let Some(items) = block_loot(ctx, random) {
		return items;
	}
	if let Some(r) = ctx.explosion_radius.filter(|r| *r > 1.0)
		&& random.float() >= 1.0 / r as f64
	{
		return Vec::new();
	}
	crate::block_drops::block_drop(ctx.state).into_iter().collect()
}

/// Spawn an item at a random point near the center of a block, with a small random push
/// (vanilla `Block.popResource`).
pub fn pop_resource(ctx: &mut GameContext, instance: InstanceId, pos: BlockPos, item: ItemStack, random: &mut Random) {
	let mut offset = || random.float() * 0.5 - 0.25;
	let at = Vec3::new(pos.x as f64 + 0.5 + offset(), pos.y as f64 + 0.5 + offset() - 0.125, pos.z as f64 + 0.5 + offset());
	let velocity = Vec3::new(random.float() * 0.2 - 0.1, 0.2, random.float() * 0.2 - 0.1);
	crate::death::spawn_item(ctx, instance, at, item, velocity);
}

/// Drop the items of a block that broke with no player and no explosion (vanilla
/// `Block.dropResources` with no tool), with its block entity and the blocks near it.
pub fn drop_block(ctx: &mut GameContext, instance: InstanceId, pos: BlockPos, state: i32, block_entity: Option<&NbtCompound>) {
	let mut random = Random::from_counter();
	let items = {
		let world = ctx.instances.get(instance);
		let block_at = |dx: i32, dy: i32, dz: i32| world.and_then(|w| w.get_block(pos.offset(dx, dy, dz)));
		let context = LootContext::player(state, None).without_entity().with_block_entity(block_entity).with_neighbors(&block_at);
		drops(&context, &mut random)
	};
	for item in items {
		pop_resource(ctx, instance, pos, item, &mut random);
	}
}

/// Run a loot table (its JSON) and return the stacks.
pub fn run_table(table: &Value, ctx: &LootContext, random: &mut Random) -> Vec<ItemStack> {
	let mut out = Vec::new();
	for pool in table.get("pools").and_then(Value::as_array).into_iter().flatten() {
		if !conditions(pool, ctx, random) {
			continue;
		}
		let rolls = pool.get("rolls").map_or(1, |r| int(r, random)).max(0);
		for _ in 0..rolls {
			let mut candidates = Vec::new();
			for entry in pool.get("entries").and_then(Value::as_array).into_iter().flatten() {
				expand(entry, ctx, random, &mut candidates);
			}
			let Some(entry) = pick(&candidates, random) else { continue };
			let Some(mut stack) = create(entry, ctx, random) else { continue };
			for owner in [pool, table] {
				stack = modifiers(owner, stack, ctx, random);
			}
			out.push(stack);
		}
	}
	split(out)
}

/// Split the stacks with more items than their max stack size (vanilla `createStackSplitter`).
fn split(stacks: Vec<(String, i32, Option<TextComponent>)>) -> Vec<ItemStack> {
	let mut out = Vec::new();
	for (item, count, name) in stacks {
		let Some(mut stack) = ItemStack::of(&item) else { continue };
		if let Some(name) = name {
			stack = stack.with_name(name);
		}
		let max = stack.max_stack_size().max(1);
		let mut left = count;
		while left > 0 {
			let n = left.min(max);
			out.push(stack.copy_with_count(n));
			left -= n;
		}
	}
	out
}

/// Add the item entries that `entry` gives to `out` (vanilla `LootPoolEntryContainer.expand`).
/// Returns true if the entry gave something (for `alternatives` and `sequence`).
fn expand<'v>(entry: &'v Value, ctx: &LootContext, random: &mut Random, out: &mut Vec<&'v Value>) -> bool {
	if !conditions(entry, ctx, random) {
		return false;
	}
	let children = || entry.get("children").and_then(Value::as_array).into_iter().flatten();
	match short(entry.get("type")) {
		"item" => {
			out.push(entry);
			true
		}
		"empty" => true,
		"alternatives" => children().any(|c| expand(c, ctx, random, out)),
		"group" => {
			let mut any = false;
			for c in children() {
				any |= expand(c, ctx, random, out);
			}
			any
		}
		"sequence" => {
			for c in children() {
				if !expand(c, ctx, random, out) {
					return false;
				}
			}
			true
		}
		_ => false,
	}
}

/// Pick one entry by weight.
fn pick<'v>(entries: &[&'v Value], random: &mut Random) -> Option<&'v Value> {
	let weight = |e: &Value| e.get("weight").and_then(Value::as_i64).unwrap_or(1).max(0) as u32;
	let total: u32 = entries.iter().map(|e| weight(e)).sum();
	if total == 0 {
		return None;
	}
	let mut n = random.below(total);
	for e in entries {
		let w = weight(e);
		if n < w {
			return Some(e);
		}
		n -= w;
	}
	None
}

/// The stack of an item entry after its modifiers, as (item, count, custom name).
type Stack = (String, i32, Option<TextComponent>);

fn create(entry: &Value, ctx: &LootContext, random: &mut Random) -> Option<Stack> {
	let name = entry.get("name").and_then(Value::as_str)?;
	Some(modifiers(entry, (name.to_string(), 1, None), ctx, random))
}

/// The last part of a namespaced type name (`minecraft:item` gives `item`).
fn short(value: Option<&Value>) -> &str {
	value.and_then(Value::as_str).map_or("", |s| s.trim_start_matches("minecraft:"))
}

/// The conditions of an object (`condition` or `conditions`): true if all pass.
fn conditions(owner: &Value, ctx: &LootContext, random: &mut Random) -> bool {
	["condition", "conditions"].iter().filter_map(|k| owner.get(*k)).all(|c| condition(c, ctx, random))
}

/// One condition: a reference to a predicate of the jar, a list (all must pass) or an object.
fn condition(c: &Value, ctx: &LootContext, random: &mut Random) -> bool {
	match c {
		Value::String(reference) => {
			let path = format!("predicate/{}", reference.trim_start_matches("minecraft:"));
			let Some(value) = crate::data::get(&path).and_then(|j| serde_json::from_str::<Value>(j).ok()) else { return false };
			condition(&value, ctx, random)
		}
		Value::Array(list) => list.iter().all(|c| condition(c, ctx, random)),
		Value::Object(_) => {
			let kind = short(c.get("type").or_else(|| c.get("condition")));
			let terms = || c.get("terms").and_then(Value::as_array).into_iter().flatten();
			match kind {
				"survives_explosion" => ctx.explosion_radius.is_none_or(|r| r <= 0.0 || random.float() <= 1.0 / r as f64),
				"match_block" | "block_state_property" => {
					let blocks = c.get("blocks").or_else(|| c.get("block"));
					blocks.is_none_or(|b| block_matches(b, ctx.state)) && c.get("state").or_else(|| c.get("properties")).is_none_or(|s| state_matches(s, ctx.state))
				}
				"match_tool" => c.get("predicate").is_none_or(|p| tool_matches(p, ctx)),
				"any_of" => terms().any(|t| condition(t, ctx, random)),
				"all_of" => terms().all(|t| condition(t, ctx, random)),
				"inverted" => c.get("term").is_some_and(|t| !condition(t, ctx, random)),
				"table_bonus" => {
					let level = c.get("enchantment").and_then(Value::as_str).map_or(0, |e| ctx.level(e));
					let chances = c.get("chances").and_then(Value::as_array);
					let chance = chances.and_then(|list| list.get((level.max(0) as usize).min(list.len().saturating_sub(1)))).and_then(Value::as_f64).unwrap_or(0.0);
					random.float() < chance
				}
				"random_chance" => {
					let chance = c.get("chance").map_or(0.0, |v| float(v, random));
					random.float() < chance
				}
				"location_check" => {
					let offset = |k: &str| c.get(k).and_then(Value::as_i64).unwrap_or(0) as i32;
					let Some(block) = c.get("predicate").and_then(|p| p.get("block")) else { return true };
					let Some(block_at) = ctx.block_at else { return false };
					let Some(state) = block_at(offset("offsetX"), offset("offsetY"), offset("offsetZ")) else { return false };
					block.get("blocks").is_none_or(|b| block_matches(b, state)) && block.get("state").is_none_or(|s| state_matches(s, state))
				}
				// Only the check that an entity broke the block.
				"entity_properties" => ctx.has_entity,
				_ => {
					log::debug!("unknown loot condition {kind}");
					false
				}
			}
		}
		_ => false,
	}
}

/// True if a block state is in a block list: a name, a `#tag`, or a list of these.
fn block_matches(blocks: &Value, state: i32) -> bool {
	match blocks {
		Value::String(s) if s.starts_with('#') => block_has_tag(s, state),
		Value::String(s) => block_name(state).is_some_and(|n| n.trim_start_matches("minecraft:") == s.trim_start_matches("minecraft:")),
		Value::Array(list) => list.iter().any(|b| block_matches(b, state)),
		_ => false,
	}
}

/// True if the properties of a state match: `{"age": "7"}` or `{"age": {"min": 5, "max": 7}}`.
fn state_matches(state_json: &Value, state: i32) -> bool {
	let Some(map) = state_json.as_object() else { return true };
	map.iter().all(|(name, wanted)| {
		let Some(value) = property(state, name) else { return false };
		match wanted {
			Value::String(s) => s == value,
			Value::Bool(b) => value == b.to_string(),
			Value::Number(n) => n.to_string() == value,
			Value::Object(range) => {
				let Ok(v) = value.parse::<i64>() else { return false };
				let end = |k: &str| range.get(k).and_then(|e| e.as_i64().or_else(|| e.as_str().and_then(|s| s.parse().ok())));
				end("min").is_none_or(|m| v >= m) && end("max").is_none_or(|m| v <= m)
			}
			_ => false,
		}
	})
}

/// An item predicate on the tool: `items` (a name, a `#tag` or a list) and the enchantments.
fn tool_matches(predicate: &Value, ctx: &LootContext) -> bool {
	let Some(tool) = ctx.tool else { return false };
	if let Some(items) = predicate.get("items")
		&& !item_matches(items, tool)
	{
		return false;
	}
	let enchantments = predicate.get("predicates").and_then(|p| p.get("minecraft:enchantments")).or_else(|| predicate.get("enchantments"));
	if let Some(list) = enchantments.and_then(Value::as_array) {
		return list.iter().all(|e| {
			let names: Vec<&str> = match e.get("enchantments") {
				Some(Value::String(s)) => vec![s.as_str()],
				Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).collect(),
				_ => vec![],
			};
			let level = names.iter().map(|n| ctx.level(n)).max().unwrap_or(0);
			match e.get("levels") {
				Some(Value::Number(n)) => n.as_i64() == Some(level as i64),
				Some(Value::Object(range)) => {
					let end = |k: &str| range.get(k).and_then(Value::as_i64);
					end("min").is_none_or(|m| level as i64 >= m) && end("max").is_none_or(|m| level as i64 <= m)
				}
				_ => level > 0,
			}
		});
	}
	true
}

fn item_matches(items: &Value, tool: &ItemStack) -> bool {
	match items {
		Value::String(s) if s.starts_with('#') => item_has_tag(s, tool.item()),
		Value::String(s) => tool.name().trim_start_matches("minecraft:") == s.trim_start_matches("minecraft:"),
		Value::Array(list) => list.iter().any(|i| item_matches(i, tool)),
		_ => false,
	}
}

/// Run the modifiers of an object (`modifier` or `functions`) on a stack.
fn modifiers(owner: &Value, mut stack: Stack, ctx: &LootContext, random: &mut Random) -> Stack {
	for key in ["modifier", "functions"] {
		let list: Vec<&Value> = match owner.get(key) {
			Some(Value::Array(list)) => list.iter().collect(),
			Some(m @ Value::Object(_)) => vec![m],
			_ => continue,
		};
		for m in list {
			if conditions(m, ctx, random) {
				stack = modifier(m, stack, ctx, random);
			}
		}
	}
	stack
}

fn modifier(m: &Value, stack: Stack, ctx: &LootContext, random: &mut Random) -> Stack {
	let (item, count, name) = stack;
	let kind = short(m.get("type").or_else(|| m.get("function")));
	let count = match kind {
		"set_count" => {
			let n = m.get("count").map_or(1, |c| int(c, random));
			if m.get("add").and_then(Value::as_bool) == Some(true) {
				count + n
			} else {
				n
			}
		}
		"explosion_decay" => match ctx.explosion_radius {
			Some(r) if r > 0.0 => (0..count).filter(|_| random.float() <= 1.0 / r as f64).count() as i32,
			_ => count,
		},
		"limit_count" => {
			let limit = m.get("limit");
			let end = |k: &str| limit.and_then(|l| l.get(k)).map(|v| v.as_i64().map_or(0, |n| n as i32));
			let mut c = count;
			if let Some(min) = end("min") {
				c = c.max(min);
			}
			if let Some(max) = end("max") {
				c = c.min(max);
			}
			c
		}
		"apply_bonus" => {
			let level = m.get("enchantment").and_then(Value::as_str).map_or(0, |e| ctx.level(e));
			let parameters = m.get("parameters");
			let param = |k: &str| parameters.and_then(|p| p.get(k)).and_then(Value::as_f64);
			match short(m.get("formula")) {
				"ore_drops" if level > 0 => {
					let bonus = (random.below(level as u32 + 2) as i32 - 1).max(0);
					count * (bonus + 1)
				}
				"uniform_bonus_count" => {
					let multiplier = param("bonusMultiplier").unwrap_or(1.0) as i32;
					count + random.below((multiplier * level + 1).max(1) as u32) as i32
				}
				"binomial_with_bonus_count" => {
					let extra = param("extra").unwrap_or(0.0) as i32;
					let probability = param("probability").unwrap_or(0.0);
					count + (0..level + extra).filter(|_| random.float() < probability).count() as i32
				}
				_ => count,
			}
		}
		"copy_components" => {
			let includes_name = m.get("include").and_then(Value::as_array).is_some_and(|l| l.iter().any(|c| c.as_str() == Some("minecraft:custom_name")));
			let custom = ctx.block_entity.and_then(|b| b.get("CustomName")).cloned().and_then(|t: NbtTag| TextComponent::try_from(t).ok());
			if includes_name && let Some(custom) = custom {
				return (item, count, Some(custom));
			}
			count
		}
		_ => count,
	};
	(item, count.max(0), name)
}

/// An int number provider: a number, `constant`, `uniform` or `binomial`.
fn int(v: &Value, random: &mut Random) -> i32 {
	match v {
		Value::Number(n) => n.as_f64().map_or(0, |f| f.floor() as i32),
		Value::Object(_) => match short(v.get("type")) {
			"uniform" => {
				let min = v.get("min").map_or(0, |m| int(m, random));
				let max = v.get("max").map_or(0, |m| int(m, random));
				if max <= min {
					min
				} else {
					min + random.below((max - min + 1) as u32) as i32
				}
			}
			"binomial" => {
				let n = v.get("n").map_or(0, |m| int(m, random));
				let p = v.get("p").map_or(0.0, |m| float(m, random));
				(0..n).filter(|_| random.float() < p).count() as i32
			}
			_ => v.get("value").map_or(0, |m| int(m, random)),
		},
		_ => 0,
	}
}

/// A float number provider.
fn float(v: &Value, random: &mut Random) -> f64 {
	match v {
		Value::Number(n) => n.as_f64().unwrap_or(0.0),
		Value::Object(_) => match short(v.get("type")) {
			"uniform" => {
				let min = v.get("min").map_or(0.0, |m| float(m, random));
				let max = v.get("max").map_or(0.0, |m| float(m, random));
				min + random.float() * (max - min)
			}
			_ => v.get("value").map_or(0.0, |m| float(m, random)),
		},
		_ => 0.0,
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use scaffolding_core::instance::block::{default_state, with_property};
	use scaffolding_core::sandstone::protocol::game::player::inventory::components::{EnchantmentEntry, EnchantmentList, StructuredComponent};
	use scaffolding_core::sandstone::protocol::serialization::serializer_types::PrefixedArray;
	use scaffolding_core::sandstone::protocol_types::datatypes::var_types::VarInt;

	fn enchanted(item: &str, enchantment: i32, level: i32) -> ItemStack {
		ItemStack::of(item).unwrap().with_component(StructuredComponent::Enchantments(EnchantmentList {
			entries: PrefixedArray::new(vec![EnchantmentEntry {
				type_id: VarInt(enchantment),
				level: VarInt(level),
			}]),
		}))
	}

	fn drops(block: i32, tool: Option<&ItemStack>, seed: u64) -> Vec<(String, i32)> {
		let mut random = Random::new(seed);
		block_loot(&LootContext::player(block, tool), &mut random)
			.unwrap()
			.into_iter()
			.map(|s| (s.name().trim_start_matches("minecraft:").to_string(), s.count()))
			.collect()
	}

	#[test]
	fn ores_follow_silk_touch_and_fortune() {
		if !crate::data::is_available() {
			return;
		}
		let ore = default_state("diamond_ore").unwrap();
		let pickaxe = ItemStack::of("iron_pickaxe").unwrap();
		assert_eq!(drops(ore, Some(&pickaxe), 1), [("diamond".to_string(), 1)]);
		let silk = enchanted("iron_pickaxe", enchantment::SILK_TOUCH, 1);
		assert_eq!(drops(ore, Some(&silk), 1), [("diamond_ore".to_string(), 1)]);
		// Fortune III gives 1 to 4 diamonds, and more than 1 on some breaks.
		let fortune = enchanted("iron_pickaxe", enchantment::FORTUNE, 3);
		let counts: Vec<i32> = (0..200).map(|seed| drops(ore, Some(&fortune), seed)[0].1).collect();
		assert!(counts.iter().all(|c| (1..=4).contains(c)));
		assert!(counts.iter().any(|c| *c > 1));
	}

	#[test]
	fn plants_and_slabs_follow_the_block_state() {
		if !crate::data::is_available() {
			return;
		}
		let wheat = default_state("wheat").unwrap();
		assert_eq!(drops(wheat, None, 1), [("wheat_seeds".to_string(), 1)]);
		let ripe = with_property(wheat, "age", "7").unwrap();
		let items = drops(ripe, None, 1);
		assert_eq!(items[0], ("wheat".to_string(), 1));
		assert!(items[1..].iter().all(|(i, n)| i == "wheat_seeds" && (0..=3).contains(n)));

		let slab = with_property(default_state("oak_slab").unwrap(), "type", "double").unwrap();
		assert_eq!(drops(slab, None, 1), [("oak_slab".to_string(), 2)]);
		assert_eq!(drops(default_state("stone").unwrap(), None, 1), [("cobblestone".to_string(), 1)]);
		// Grass drops itself only with shears.
		let grass = default_state("short_grass").unwrap();
		assert_eq!(drops(grass, Some(&ItemStack::of("shears").unwrap()), 1), [("short_grass".to_string(), 1)]);
		assert!((0..50).all(|seed| drops(grass, None, seed).iter().all(|(i, _)| i == "wheat_seeds")));
	}

	#[test]
	fn explosions_decay_the_drops() {
		if !crate::data::is_available() {
			return;
		}
		let dirt = default_state("dirt").unwrap();
		let mut random = Random::new(7);
		let kept: usize = (0..400).map(|_| block_loot(&LootContext::explosion(dirt, 4.0), &mut random).unwrap().len()).sum();
		// 1 in 4 survives.
		assert!((50..150).contains(&kept), "{kept}");
	}
}

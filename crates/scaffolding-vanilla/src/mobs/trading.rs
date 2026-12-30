//! Villager and wandering trader trades, villager levels, restocks, gossip and reputation.
//!
//! The trades come from the vanilla data of the server jar (`trade_set`, `tags/villager_trade`
//! and `villager_trade`): each villager level of a profession has a trade set with an amount
//! and a tag of trades. A villager gets the trades of a level when it first trades at the level
//! (`Offers`), the same as vanilla. A trade with a villager type condition (a cartographer map)
//! is only for villagers of those types.
//!
//! An explorer map trade (the `exploration_map` modifier of a cartographer) searches for the
//! nearest structure of its tag within its search radius from the villager, on a worker thread
//! (`/locate` does the same search). The trade comes when the search ends: the map shows the
//! area of the structure at scale 2, with its icon and the vanilla biome preview (`MapsPlugin`
//! must be enabled). If no structure is found, the trade is dropped, as vanilla does. A search
//! that has not ended when the server stops is lost with its trade, and vanilla's
//! `skip_existing_chunks` (skip structures that were explored) is not used.
//!
//! - A click on a villager with a profession (not a nitwit) or on a wandering trader opens the
//!   merchant window (`MenuKind::Merchant`). A villager with no profession shakes its head.
//! - The prices change with the demand of each trade (vanilla `getCostA`), with the reputation
//!   of the player (`reputation`) and with Hero of the Village.
//! - Each trade gives the villager experience (`xp` of the trade): at 10, 70, 150 and 250 it goes
//!   to the next level (novice to master) and gets the new trades of the level when the window
//!   closes. The player gets experience orbs (3 to 6 for each trade, more for a level up).
//! - At its job site in its work time, a villager restocks its used trades, up to two times each
//!   day (`MobState::restocks`), and the demand changes.
//!
//! Gossip (vanilla `GossipContainer`): each villager keeps gossip about players. The reputation
//! of a player with a villager is the sum of the gossip values times their weights: major
//! negative -5, minor negative -1, minor positive 1, major positive 5, trading 1. A trade adds 2
//! trading, a hit adds 25 minor negative, a kill of a villager adds 25 major negative to the
//! villagers that see it, and a cure adds 20 major positive and 25 minor positive. Gossip loses
//! value each day, and villagers that meet share it (`share_gossip`). Iron golems attack a
//! player whose reputation with a villager near them is -100 or lower.

use super::{MobKind, MobState, mob_state};
use scaffolding_core::entity::ai::Random;
use scaffolding_core::inventory::{Menu, MenuKind, MenuLogic};
use scaffolding_core::sandstone::protocol::packets::packet_parts::item::{Trade, TradeItem};
use scaffolding_core::sandstone::protocol::packets::{MerchantOffersPacket, Packet};
use scaffolding_core::sandstone::protocol::serialization::serializer_types::{PrefixedArray, PrefixedOptional};
use scaffolding_core::sandstone::protocol_types::datatypes::nbt::{NbtCompound, NbtList, NbtTag};
use scaffolding_core::sandstone::protocol_types::datatypes::var_types::VarInt;
use scaffolding_core::ui::Sound;
use scaffolding_core::{Entity, EntityId, GameContext, ItemStack, PlayerId};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::{Arc, Mutex};
use uuid::Uuid;

/// The experience at which a villager reaches each level (novice 1 to master 5).
pub const LEVEL_XP: [i32; 5] = [0, 10, 70, 150, 250];

/// The villager types, in the vanilla registry order.
pub const VILLAGER_TYPES: [&str; 7] = ["desert", "jungle", "plains", "savanna", "snow", "swamp", "taiga"];

// ---------------------------------------------------------------------------------------------
// Trade data
// ---------------------------------------------------------------------------------------------

/// A trade of the vanilla data.
#[derive(Debug, Clone)]
pub struct TradeDef {
	pub wants: (String, Value),
	pub additional_wants: Option<(String, Value)>,
	pub gives: (String, Value),
	pub max_uses: i32,
	pub xp: i32,
	pub reputation_discount: f32,
	/// The villager types of the trade (all types if `None`).
	pub types: Option<Vec<String>>,
	pub modifiers: Vec<Value>,
	pub double_price: Option<String>,
}

fn item_of(v: &Value) -> Option<(String, Value)> {
	let id = v.get("id")?.as_str()?.to_string();
	Some((id, v.get("count").cloned().unwrap_or(Value::from(1))))
}

fn parse_trade(json: &str) -> Option<TradeDef> {
	let v: Value = serde_json::from_str(json).ok()?;
	let types = v.pointer("/merchant_predicate/predicate/minecraft:predicates/minecraft:villager~1variant").map(|t| match t {
		Value::Array(list) => list.iter().filter_map(|x| x.as_str()).map(|s| s.trim_start_matches("minecraft:").to_string()).collect(),
		Value::String(s) => vec![s.trim_start_matches("minecraft:").to_string()],
		_ => Vec::new(),
	});
	Some(TradeDef {
		wants: item_of(v.get("wants")?)?,
		additional_wants: v.get("additional_wants").and_then(item_of),
		gives: item_of(v.get("gives")?)?,
		max_uses: v.get("max_uses").and_then(Value::as_i64).unwrap_or(4) as i32,
		xp: v.get("xp").and_then(Value::as_i64).unwrap_or(1) as i32,
		reputation_discount: v.get("reputation_discount").and_then(Value::as_f64).unwrap_or(0.0) as f32,
		types,
		modifiers: match v.get("given_item_modifier") {
			Some(Value::Array(list)) => list.clone(),
			Some(m @ Value::Object(_)) => vec![m.clone()],
			_ => Vec::new(),
		},
		double_price: v.get("double_trade_price_enchantments").and_then(Value::as_str).map(str::to_string),
	})
}

/// The trades of a tag of `tags/villager_trade` (with the tags in it).
fn tag_trades(tag: &str, depth: u32, out: &mut Vec<TradeDef>) {
	let path = format!("tags/villager_trade/{}", tag.trim_start_matches('#').trim_start_matches("minecraft:"));
	let Some(json) = crate::data::get(&path) else { return };
	let Ok(v) = serde_json::from_str::<Value>(json) else { return };
	let Some(values) = v.get("values").and_then(Value::as_array) else { return };
	for value in values {
		let name = match value {
			Value::String(s) => s.as_str(),
			Value::Object(o) => match o.get("id").and_then(Value::as_str) {
				Some(s) => s,
				None => continue,
			},
			_ => continue,
		};
		if name.starts_with('#') {
			if depth < 8 {
				tag_trades(name, depth + 1, out);
			}
		} else if let Some(def) = crate::data::get(&format!("villager_trade/{}", name.trim_start_matches("minecraft:"))).and_then(parse_trade) {
			out.push(def);
		}
	}
}

/// A trade set (`farmer/level_1`, `wandering_trader/common`): the number of trades to pick and
/// the trades.
pub fn trade_set(name: &str) -> Option<(usize, Vec<TradeDef>)> {
	let v: Value = serde_json::from_str(crate::data::get(&format!("trade_set/{name}"))?).ok()?;
	let amount = number(v.get("amount").unwrap_or(&Value::from(1)), &mut Random::new(0)).max(0) as usize;
	let mut trades = Vec::new();
	match v.get("trades")? {
		Value::String(s) if s.starts_with('#') => tag_trades(s, 0, &mut trades),
		Value::String(s) => trades.extend(crate::data::get(&format!("villager_trade/{}", s.trim_start_matches("minecraft:"))).and_then(parse_trade)),
		Value::Array(list) => {
			for s in list.iter().filter_map(Value::as_str) {
				trades.extend(crate::data::get(&format!("villager_trade/{}", s.trim_start_matches("minecraft:"))).and_then(parse_trade));
			}
		}
		_ => {}
	}
	Some((amount, trades))
}

/// A number provider of the vanilla data: a number, `uniform`, `binomial`, `add` or `constant`.
pub fn number(v: &Value, random: &mut Random) -> i32 {
	if let Some(n) = v.as_f64() {
		return n as i32;
	}
	match v.get("type").and_then(Value::as_str).map(|t| t.trim_start_matches("minecraft:")) {
		Some("uniform") => {
			let min = v.get("min").map_or(0, |m| number(m, random));
			let max = v.get("max").map_or(min, |m| number(m, random));
			if max <= min { min } else { min + random.below((max - min + 1) as u32) as i32 }
		}
		Some("binomial") => {
			let n = v.get("n").map_or(0, |m| number(m, random)).max(0);
			let p = v.get("p").and_then(Value::as_f64).unwrap_or(0.5);
			(0..n).filter(|_| random.float() < p).count() as i32
		}
		Some("add") | Some("sum") => v.get("inputs").and_then(Value::as_array).map_or(0, |list| list.iter().map(|x| number(x, random)).sum()),
		Some("constant") => v.get("value").and_then(Value::as_f64).unwrap_or(0.0) as i32,
		_ => 0,
	}
}

// ---------------------------------------------------------------------------------------------
// Offers
// ---------------------------------------------------------------------------------------------

/// A trade of a merchant (vanilla `MerchantOffer`).
#[derive(Debug, Clone, PartialEq)]
pub struct Offer {
	pub cost_a: ItemStack,
	pub cost_b: Option<ItemStack>,
	pub result: ItemStack,
	pub uses: i32,
	pub max_uses: i32,
	pub xp: i32,
	pub price_multiplier: f32,
	pub demand: i32,
	/// The price change for the player that trades now (reputation and Hero of the Village).
	pub special_price: i32,
	/// The structure search of an explorer map trade that has no map yet (not saved).
	pub map: Option<ExplorationMap>,
}

/// The `exploration_map` modifier of a trade (vanilla `ExplorationMapFunction`).
#[derive(Debug, Clone, PartialEq)]
pub struct ExplorationMap {
	/// A structure tag (`#minecraft:on_jungle_pyramid_maps`) or a structure.
	pub destination: String,
	/// The map decoration type of the structure icon (`minecraft:jungle_temple`).
	pub decoration: String,
	/// The scale of the map (vanilla default 2).
	pub zoom: u8,
	/// The search radius in chunks (vanilla default 50).
	pub search_radius: i32,
}

impl ExplorationMap {
	fn from_modifier(m: &Value) -> Self {
		Self {
			destination: m.get("destination").and_then(Value::as_str).unwrap_or("#minecraft:on_treasure_maps").to_string(),
			decoration: m.get("decoration").and_then(Value::as_str).unwrap_or("minecraft:mansion").to_string(),
			zoom: m.get("zoom").and_then(Value::as_u64).unwrap_or(2).min(4) as u8,
			search_radius: m.get("search_radius").and_then(Value::as_i64).unwrap_or(50).clamp(0, 1000) as i32,
		}
	}

	/// The structure IDs of the destination.
	fn structures(&self) -> Vec<&'static str> {
		#[cfg(feature = "world-generation")]
		{
			use crate::worldgen::structure::data::{STRUCTURE_TAGS, STRUCTURES};
			match self.destination.strip_prefix('#') {
				Some(tag) => STRUCTURE_TAGS.iter().find(|(id, _)| *id == tag).map(|(_, names)| names.to_vec()).unwrap_or_default(),
				None => STRUCTURES.iter().map(|d| d.name).filter(|n| *n == self.destination).collect(),
			}
		}
		#[cfg(not(feature = "world-generation"))]
		Vec::new()
	}
}

impl Offer {
	/// The count of the first cost after the demand and the special price (vanilla `getCostA`).
	pub fn price_a(&self) -> i32 {
		let base = self.cost_a.count();
		let demand = ((base * self.demand) as f32 * self.price_multiplier).floor().max(0.0) as i32;
		(base + demand + self.special_price).clamp(1, self.cost_a.max_stack_size())
	}

	pub fn is_out_of_stock(&self) -> bool {
		self.uses >= self.max_uses
	}

	fn to_nbt(&self) -> NbtCompound {
		let mut c = NbtCompound::new_no_name();
		c.add("buy", self.cost_a.to_nbt());
		if let Some(b) = &self.cost_b {
			c.add("buyB", b.to_nbt());
		}
		c.add("sell", self.result.to_nbt());
		c.add("uses", self.uses);
		c.add("maxUses", self.max_uses);
		c.add("xp", self.xp);
		c.add("priceMultiplier", self.price_multiplier);
		c.add("demand", self.demand);
		c
	}

	fn from_nbt(c: &NbtCompound) -> Option<Self> {
		let item = |name: &str| match c.get(name) {
			Some(NbtTag::Compound(i)) => ItemStack::from_nbt(i),
			_ => None,
		};
		let int = |name: &str| match c.get(name) {
			Some(NbtTag::Int(v)) => *v,
			_ => 0,
		};
		Some(Self {
			cost_a: item("buy")?,
			cost_b: item("buyB"),
			result: item("sell")?,
			uses: int("uses"),
			max_uses: int("maxUses"),
			xp: int("xp"),
			price_multiplier: match c.get("priceMultiplier") {
				Some(NbtTag::Float(f)) => *f,
				_ => 0.05,
			},
			demand: int("demand"),
			special_price: 0,
			map: None,
		})
	}

	fn to_trade(&self) -> Trade {
		let trade_item = |i: &ItemStack| TradeItem {
			item_id: VarInt(i.item()),
			item_count: VarInt(i.count()),
			structured_components: PrefixedArray::new(vec![]),
		};
		Trade {
			input_item_1: trade_item(&self.cost_a),
			output_item: self.result.to_slot(),
			input_item_2: PrefixedOptional::new(self.cost_b.as_ref().map(trade_item)),
			trade_disabled: self.is_out_of_stock(),
			number_of_trade_uses: self.uses,
			maximum_trade_uses: self.max_uses,
			xp: self.xp,
			special_price: self.special_price,
			price_multiplier: self.price_multiplier,
			demand: self.demand,
		}
	}
}

/// The trades of a villager or a wandering trader (an attachment), and the highest level whose
/// trades it has.
#[derive(Debug, Clone, Default)]
pub struct Offers {
	pub offers: Vec<Offer>,
	pub level: i32,
	/// The explorer map trades that wait for their structure search (see the module
	/// documentation). They are not saved.
	pub pending: Vec<Offer>,
}

/// Save the offers into the mob NBT.
pub(crate) fn save_offers(entity: &Entity, nbt: &mut NbtCompound) {
	let Some(o) = entity.get::<Offers>() else { return };
	let mut list = NbtList::new();
	for offer in &o.offers {
		let _ = list.add(offer.to_nbt());
	}
	nbt.add("offers", list);
	nbt.add("offers_level", o.level);
}

/// Load the offers.
pub(crate) fn load_offers(entity: &mut Entity, nbt: &NbtCompound) {
	let Some(NbtTag::List(list)) = nbt.get("offers") else { return };
	let offers = list
		.list
		.iter()
		.filter_map(|t| match t {
			NbtTag::Compound(c) => Offer::from_nbt(c),
			_ => None,
		})
		.collect();
	let level = match nbt.get("offers_level") {
		Some(NbtTag::Int(l)) => *l,
		_ => 0,
	};
	entity.attach(Offers {
		offers,
		level,
		pending: Vec::new(),
	});
}

/// The max level of each enchantment (default 1).
fn max_level(name: &str) -> i32 {
	match name.trim_start_matches("minecraft:") {
		"bane_of_arthropods" | "sharpness" | "smite" | "efficiency" | "power" | "impaling" | "density" => 5,
		"blast_protection" | "feather_falling" | "fire_protection" | "projectile_protection" | "protection" | "piercing" | "breach" => 4,
		"depth_strider" | "fortune" | "looting" | "loyalty" | "luck_of_the_sea" | "lure" | "quick_charge" | "respiration" | "riptide" | "soul_speed" | "sweeping_edge" | "swift_sneak"
		| "thorns" | "unbreaking" | "wind_burst" | "lunge" => 3,
		"fire_aspect" | "frost_walker" | "knockback" | "punch" => 2,
		_ => 1,
	}
}

/// True if an enchantment can go on an item (a short form of the vanilla item tags).
fn applies(enchantment: &str, item: &str) -> bool {
	let item = item.trim_start_matches("minecraft:");
	let armor = ["_helmet", "_chestplate", "_leggings", "_boots"].iter().any(|s| item.ends_with(s));
	let tool = ["_pickaxe", "_axe", "_shovel", "_hoe"].iter().any(|s| item.ends_with(s));
	let sword = item.ends_with("_sword");
	match enchantment.trim_start_matches("minecraft:") {
		"protection" | "fire_protection" | "blast_protection" | "projectile_protection" | "thorns" => armor,
		"feather_falling" | "depth_strider" | "frost_walker" | "soul_speed" => item.ends_with("_boots"),
		"respiration" | "aqua_affinity" => item.ends_with("_helmet"),
		"swift_sneak" => item.ends_with("_leggings"),
		"sharpness" | "smite" | "bane_of_arthropods" => sword || item.ends_with("_axe"),
		"knockback" | "fire_aspect" | "looting" | "sweeping_edge" => sword,
		"efficiency" | "fortune" | "silk_touch" => tool,
		"power" | "punch" | "flame" | "infinity" => item == "bow",
		"quick_charge" | "multishot" | "piercing" => item == "crossbow",
		"lure" | "luck_of_the_sea" => item == "fishing_rod",
		"loyalty" | "riptide" | "channeling" | "impaling" => item == "trident",
		"unbreaking" | "mending" => armor || tool || sword || matches!(item, "bow" | "crossbow" | "fishing_rod" | "trident" | "shield"),
		_ => false,
	}
}

/// The names of the enchantments of a vanilla enchantment tag (`#minecraft:tradeable`).
fn enchantment_tag(tag: &str) -> Vec<&'static str> {
	use scaffolding_core::sandstone::protocol::game::info::registry::vanilla_registries::{SYNCED_REGISTRIES, VANILLA_TAGS};
	let tag = format!("minecraft:{}", tag.trim_start_matches('#').trim_start_matches("minecraft:"));
	let Some(names) = SYNCED_REGISTRIES.iter().find(|(r, _)| *r == "minecraft:enchantment").map(|(_, n)| *n) else { return Vec::new() };
	VANILLA_TAGS
		.iter()
		.filter(|(r, _)| *r == "minecraft:enchantment")
		.flat_map(|(_, tags)| tags.iter())
		.find(|(name, _)| *name == tag)
		.map(|(_, ids)| ids.iter().filter_map(|i| names.get(*i as usize).copied()).collect())
		.unwrap_or_default()
}

fn set_enchantments(item: &mut ItemStack, enchantments: &[(&str, i32)], stored: bool) -> bool {
	let mut map = NbtCompound::new_no_name();
	for (name, level) in enchantments {
		map.add(*name, *level);
	}
	let mut components = NbtCompound::new_no_name();
	components.add(if stored { "stored_enchantments" } else { "enchantments" }, map);
	item.apply_components_nbt(&components).is_ok()
}

/// Apply the modifiers of a trade to its result. Returns the extra cost in emeralds, or `None`
/// if the trade is dropped (a modifier that this server does not have, such as an exploration
/// map, or no enchantment that fits).
fn apply_modifiers(def: &TradeDef, result: &mut ItemStack, random: &mut Random) -> Option<i32> {
	let mut extra = 0;
	for m in &def.modifiers {
		let ty = m.get("type").and_then(Value::as_str).unwrap_or("").trim_start_matches("minecraft:");
		let cost = m.get("include_additional_cost_component").and_then(Value::as_bool).unwrap_or(false);
		match ty {
			"enchant_with_levels" => {
				let levels = m.get("levels").map_or(5, |l| number(l, random)).max(1);
				let options = m.get("options").and_then(Value::as_str).map(enchantment_tag).unwrap_or_default();
				let mut fitting: Vec<&str> = options.into_iter().filter(|e| applies(e, result.name())).collect();
				if fitting.is_empty() {
					return None;
				}
				let mut chosen = Vec::new();
				let mut budget = levels;
				while !fitting.is_empty() && (chosen.is_empty() || random.below(50) < (budget as u32 + 1)) {
					let i = random.below(fitting.len() as u32) as usize;
					let name = fitting.remove(i);
					let level = (1 + budget / 8).clamp(1, max_level(name));
					chosen.push((name, level));
					budget /= 2;
				}
				if !set_enchantments(result, &chosen, false) {
					return None;
				}
				if cost {
					extra += levels;
				}
			}
			"enchant_randomly" => {
				let options = m.get("options").and_then(Value::as_str).map(enchantment_tag).unwrap_or_default();
				if options.is_empty() {
					return None;
				}
				let name = options[random.below(options.len() as u32) as usize];
				let level = 1 + random.below(max_level(name) as u32) as i32;
				let book = result.name() == "minecraft:enchanted_book" || result.name() == "minecraft:book";
				if result.name() == "minecraft:book" {
					*result = ItemStack::of("enchanted_book")?;
				}
				if !set_enchantments(result, &[(name, level)], book) {
					return None;
				}
				if cost {
					let mut c = 2 + random.below(5 + level as u32 * 10) as i32 + 3 * level;
					if def.double_price.as_deref().is_some_and(|tag| enchantment_tag(tag).contains(&name)) {
						c *= 2;
					}
					extra += c;
				}
			}
			"set_random_dyes" => {
				const DYES: [u32; 16] = [
					0xF9FFFE, 0xF9801D, 0xC74EBD, 0x3AB3DA, 0xFED83D, 0x80C71F, 0xF38BAA, 0x474F52, 0x9D9D97, 0x169C9C, 0x8932B8, 0x3C44AA, 0x835432, 0x5E7C16, 0xB02E26, 0x1D1D21,
				];
				let n = m.get("number_of_dyes").map_or(1, |v| number(v, random)).max(1);
				let (mut r, mut g, mut b) = (0u32, 0u32, 0u32);
				for _ in 0..n {
					let c = DYES[random.below(16) as usize];
					r += c >> 16 & 0xFF;
					g += c >> 8 & 0xFF;
					b += c & 0xFF;
				}
				let n = n as u32;
				let color = ((r / n) << 16 | (g / n) << 8 | (b / n)) as i32;
				let mut components = NbtCompound::new_no_name();
				components.add("dyed_color", color);
				let _ = result.apply_components_nbt(&components);
			}
			"set_potion" => {
				let id = m.get("id").and_then(Value::as_str).unwrap_or("minecraft:water");
				*result = crate::potion::potion_item(result.name(), id)?.with_count(result.count());
			}
			"set_random_potion" => {
				const POTIONS: [&str; 10] = ["swiftness", "slowness", "strength", "healing", "harming", "leaping", "regeneration", "fire_resistance", "water_breathing", "invisibility"];
				let id = POTIONS[random.below(POTIONS.len() as u32) as usize];
				*result = crate::potion::potion_item(result.name(), id)?.with_count(result.count());
			}
			// The checks of the vanilla data; the modifiers above give what they check. An
			// explorer map gets its map later (`Offer::map`).
			"filtered" | "set_stew_effect" | "exploration_map" => {}
			_ => return None,
		}
	}
	Some(extra)
}

/// Make an offer from a trade of the data, or `None` if the trade is dropped.
pub fn make_offer(def: &TradeDef, random: &mut Random) -> Option<Offer> {
	let mut result = ItemStack::of(&def.gives.0)?.with_count(number(&def.gives.1, random).max(1));
	let extra = apply_modifiers(def, &mut result, random)?;
	let cost = (number(&def.wants.1, random) + extra).max(1);
	let cost_a = ItemStack::of(&def.wants.0)?;
	let cost_a = cost_a.clone().with_count(cost.min(cost_a.max_stack_size()));
	let cost_b = match &def.additional_wants {
		Some((id, count)) => Some(ItemStack::of(id)?.with_count(number(count, random).max(1))),
		None => None,
	};
	let map = def
		.modifiers
		.iter()
		.find(|m| m.get("type").and_then(Value::as_str).is_some_and(|t| t.trim_start_matches("minecraft:") == "exploration_map"))
		.map(ExplorationMap::from_modifier);
	Some(Offer {
		cost_a,
		cost_b,
		result,
		uses: 0,
		max_uses: def.max_uses,
		xp: def.xp,
		price_multiplier: def.reputation_discount,
		demand: 0,
		special_price: 0,
		map,
	})
}

/// Pick `amount` different trades of a set for a villager type, and make their offers.
fn pick(set: &str, villager_type: Option<&str>, random: &mut Random) -> Vec<Offer> {
	let Some((amount, defs)) = trade_set(set) else { return Vec::new() };
	let mut defs: Vec<TradeDef> = defs.into_iter().filter(|d| d.types.as_ref().is_none_or(|t| villager_type.is_some_and(|v| t.iter().any(|x| x == v)))).collect();
	let mut offers = Vec::new();
	while offers.len() < amount && !defs.is_empty() {
		let def = defs.remove(random.below(defs.len() as u32) as usize);
		offers.extend(make_offer(&def, random));
	}
	offers
}

/// The trades of a wandering trader: 5 common, 1 uncommon and the buying trades.
pub fn trader_offers(random: &mut Random) -> Vec<Offer> {
	let mut offers = pick("wandering_trader/buying", None, random);
	offers.extend(pick("wandering_trader/common", None, random));
	offers.extend(pick("wandering_trader/uncommon", None, random));
	offers
}

/// The villager level of a state (1 to 5).
pub fn level(s: &MobState) -> i32 {
	s.villager_level.clamp(1, 5)
}

/// Give a villager the trades of each level up to its level that it does not have yet. Returns
/// false if it has no trades (no profession).
pub fn ensure_offers(entity: &mut Entity, random: &mut Random) -> bool {
	let Some(s) = entity.get::<MobState>().cloned() else { return false };
	if s.kind == MobKind::WanderingTrader {
		if entity.get::<Offers>().is_none() {
			let (pending, offers) = trader_offers(random).into_iter().partition(|o| o.map.is_some());
			entity.attach(Offers {
				offers,
				level: 1,
				pending,
			});
		}
		return entity.get::<Offers>().is_some_and(|o| !o.offers.is_empty());
	}
	let profession = super::villager::PROFESSIONS.get(s.profession as usize).map_or("none", |(n, _)| *n);
	if matches!(profession, "none" | "nitwit") {
		return false;
	}
	let mut o = entity.get::<Offers>().cloned().unwrap_or_default();
	let ty = VILLAGER_TYPES.get(s.variant as usize).copied();
	while o.level < level(&s) {
		o.level += 1;
		for offer in pick(&format!("{profession}/level_{}", o.level), ty, random) {
			if offer.map.is_some() {
				o.pending.push(offer);
			} else {
				o.offers.push(offer);
			}
		}
	}
	let has = !o.offers.is_empty() || !o.pending.is_empty();
	entity.attach(o);
	has
}

// ---------------------------------------------------------------------------------------------
// The merchant window
// ---------------------------------------------------------------------------------------------

fn satisfies(item: Option<&ItemStack>, cost: &ItemStack, count: i32) -> bool {
	item.is_some_and(|i| i.item() == cost.item() && i.count() >= count)
}

/// The rules of the merchant window.
struct MerchantLogic {
	offers: Vec<Offer>,
	selected: Option<usize>,
	/// The offer of the result now, and true if the payment slots are swapped.
	current: Option<(usize, bool)>,
	/// The offers that the player took, for the take handler.
	taken: Arc<Mutex<Vec<usize>>>,
}

impl MerchantLogic {
	fn matches(&self, i: usize, items: &[Option<ItemStack>]) -> Option<bool> {
		let o = self.offers.get(i)?;
		if o.is_out_of_stock() {
			return None;
		}
		let (a, b) = (items.first().and_then(Option::as_ref), items.get(1).and_then(Option::as_ref));
		let ok = |x: Option<&ItemStack>, y: Option<&ItemStack>| satisfies(x, &o.cost_a, o.price_a()) && o.cost_b.as_ref().is_none_or(|c| satisfies(y, c, c.count()));
		if ok(a, b) {
			Some(false)
		} else if ok(b, a) {
			Some(true)
		} else {
			None
		}
	}
}

impl MenuLogic for MerchantLogic {
	fn may_place(&self, slot: usize, _item: &ItemStack) -> bool {
		slot < 2
	}

	fn is_result(&self, slot: usize) -> bool {
		slot == 2
	}

	fn quick_move_targets(&self, _item: &ItemStack, _size: usize) -> Vec<std::ops::Range<usize>> {
		vec![0..2]
	}

	fn update(&mut self, items: &mut [Option<ItemStack>]) {
		let order = self.selected.into_iter().chain(0..self.offers.len());
		self.current = order.into_iter().find_map(|i| self.matches(i, items).map(|swapped| (i, swapped)));
		if let Some(slot) = items.get_mut(2) {
			*slot = self.current.and_then(|(i, _)| self.offers.get(i)).map(|o| o.result.clone());
		}
	}

	fn take_result(&mut self, items: &mut [Option<ItemStack>], _slot: usize, _taken: &ItemStack) -> Vec<ItemStack> {
		let Some((i, swapped)) = self.current else { return Vec::new() };
		let Some(o) = self.offers.get_mut(i) else { return Vec::new() };
		let (sa, sb) = if swapped { (1, 0) } else { (0, 1) };
		let price = o.price_a();
		let take = |slot: &mut Option<ItemStack>, n: i32| {
			if let Some(item) = slot {
				let left = item.count() - n;
				if left > 0 {
					item.set_count(left);
				} else {
					*slot = None;
				}
			}
		};
		take(&mut items[sa], price);
		if let Some(b) = &o.cost_b {
			take(&mut items[sb], b.count());
		}
		o.uses += 1;
		if let Ok(mut t) = self.taken.lock() {
			t.push(i);
		}
		Vec::new()
	}

	fn button(&mut self, _items: &mut [Option<ItemStack>], button: u32) -> bool {
		if (button as usize) < self.offers.len() {
			self.selected = Some(button as usize);
			true
		} else {
			false
		}
	}
}

/// The players that trade with each merchant (a resource).
#[derive(Default)]
pub struct Trading {
	pub with: Vec<(EntityId, PlayerId)>,
}

/// The player that trades with a merchant now.
pub fn trading_player(ctx: &GameContext, merchant: EntityId) -> Option<PlayerId> {
	ctx.resources.get::<Trading>()?.with.iter().find(|(m, _)| *m == merchant).map(|(_, p)| *p)
}

fn send_offers(ctx: &GameContext, player: PlayerId, merchant: EntityId) {
	let Some(window) = ctx.menu_window_id(player) else { return };
	let Some(e) = ctx.entities.get(merchant) else { return };
	let Some(s) = e.get::<MobState>() else { return };
	let Some(o) = e.get::<Offers>() else { return };
	let villager = s.kind == MobKind::Villager;
	let packet = MerchantOffersPacket::new(
		VarInt(window),
		PrefixedArray::new(o.offers.iter().map(Offer::to_trade).collect()),
		VarInt(if villager { level(s) } else { 0 }),
		VarInt(if villager { s.villager_xp } else { 0 }),
		villager,
		villager,
	);
	if let Some(p) = ctx.players.get(player) {
		p.connection.send(Packet::MerchantOffers(packet));
	}
}

/// The special price of each offer for a player (vanilla `updateSpecialPrices`).
fn special_prices(ctx: &GameContext, merchant: EntityId, player: PlayerId, offers: &mut [Offer]) {
	let reputation = ctx.players.get(player).and_then(|p| mob_state(ctx, merchant).map(|s| reputation(s, p.uuid))).unwrap_or(0);
	let hero = crate::effects::effect(ctx, player, crate::effects::EffectType::HERO_OF_THE_VILLAGE).map(|e| e.amplifier as i32);
	for o in offers.iter_mut() {
		o.special_price = 0;
		if reputation != 0 {
			o.special_price -= (reputation as f32 * o.price_multiplier).floor() as i32;
		}
		if let Some(amp) = hero {
			let d = 0.3 + 0.0625 * amp as f64;
			o.special_price -= ((d * o.cost_a.count() as f64).floor() as i32).max(1);
		}
	}
}

/// A player clicks a villager or a wandering trader: open the merchant window. Returns true if
/// the click did something (a villager with no profession shakes its head).
pub(crate) fn interact(ctx: &mut GameContext, merchant: EntityId, player: PlayerId) -> bool {
	let Some(s) = mob_state(ctx, merchant).cloned() else { return false };
	if !matches!(s.kind, MobKind::Villager | MobKind::WanderingTrader) || s.is_baby() || s.sleeping {
		return false;
	}
	if ctx.players.get(player).and_then(|p| p.item_in_hand(scaffolding_core::Hand::Main)).is_some_and(|i| i.name() == "minecraft:villager_spawn_egg" || i.name() == "minecraft:name_tag") {
		return false;
	}
	if trading_player(ctx, merchant).is_some_and(|p| p != player) {
		return true;
	}
	let mut random = Random::new(ctx.tick ^ merchant_seed(ctx, merchant));
	let has = ctx.entities.get_mut(merchant).is_some_and(|e| ensure_offers(e, &mut random));
	search_maps(ctx, merchant);
	if !has {
		if let Some(e) = ctx.entities.get_mut(merchant) {
			e.metadata_mut().set(super::villager::UNHAPPY, scaffolding_core::entity::meta::MetadataValue::VarInt(VarInt(40)));
		}
		ctx.play_sound_from(merchant, &Sound::new("minecraft:entity.villager.no"));
		return true;
	}
	let mut offers = ctx.entities.get(merchant).and_then(|e| e.get::<Offers>()).map(|o| o.offers.clone()).unwrap_or_default();
	special_prices(ctx, merchant, player, &mut offers);
	if let Some(o) = ctx.entities.get_mut(merchant).and_then(|e| e.get_mut::<Offers>()) {
		for (a, b) in o.offers.iter_mut().zip(&offers) {
			a.special_price = b.special_price;
		}
	}
	let title = match s.kind {
		MobKind::WanderingTrader => scaffolding_core::text::TextComponent::translatable("entity.minecraft.wandering_trader"),
		_ => {
			let profession = super::villager::PROFESSIONS.get(s.profession as usize).map_or("none", |(n, _)| *n);
			scaffolding_core::text::TextComponent::translatable(format!("entity.minecraft.villager.{profession}"))
		}
	};
	let taken = Arc::new(Mutex::new(Vec::new()));
	let logic = MerchantLogic {
		offers,
		selected: None,
		current: None,
		taken: taken.clone(),
	};
	let menu = Menu::new(MenuKind::Merchant, title)
		.with_logic(logic)
		.on_take(move |ctx, player, _slot, _item| {
			let done: Vec<usize> = taken.lock().map(|mut t| std::mem::take(&mut *t)).unwrap_or_default();
			for i in done {
				traded(ctx, merchant, player, i);
			}
			send_offers(ctx, player, merchant);
		})
		.on_button(move |ctx, player, button, menu| fill_payment(ctx, merchant, player, button as usize, menu))
		.on_close(move |ctx, player, _| close(ctx, merchant, player));
	ctx.resources.get_or_insert_with(Trading::default).with.push((merchant, player));
	ctx.open_menu(player, menu);
	send_offers(ctx, player, merchant);
	ctx.play_sound_from(merchant, &Sound::new(if s.kind == MobKind::Villager { "minecraft:entity.villager.trade" } else { "minecraft:entity.wandering_trader.trade" }));
	true
}

/// The player selected a trade (vanilla `MerchantMenu.tryMoveItems`): the payment slots go back
/// into the player inventory, then the items of the costs of the trade come from the inventory
/// into the empty payment slots, up to a full stack each. If an item does not fit back, the slots
/// stay as they are.
fn fill_payment(ctx: &mut GameContext, merchant: EntityId, player: PlayerId, index: usize, menu: &mut Menu) {
	use scaffolding_core::inventory::slot;
	let Some(offer) = ctx.entities.get(merchant).and_then(|e| e.get::<Offers>()).and_then(|o| o.offers.get(index)).cloned() else { return };
	let Some(p) = ctx.players.get_mut(player) else { return };
	let inventory = p.inventory_mut();
	// The main slots and the hotbar, in the order of the vanilla merchant menu.
	let storage: Vec<usize> = slot::MAIN.chain(slot::HOTBAR).collect();
	for payment in 0..2 {
		let Some(item) = menu.get(payment).cloned() else { continue };
		let max = item.max_stack_size();
		let mut left = item.count();
		// Onto similar stacks first, then into empty slots, from the end (vanilla `moveItemStackTo`).
		for i in storage.iter().rev().copied() {
			if left <= 0 {
				break;
			}
			if let Some(existing) = inventory.get(i).filter(|e| e.is_similar(&item) && e.count() < max) {
				let n = (max - existing.count()).min(left);
				inventory.set(i, existing.copy_with_count(existing.count() + n));
				left -= n;
			}
		}
		if left > 0
			&& let Some(i) = storage.iter().rev().copied().find(|i| inventory.get(*i).is_none())
		{
			inventory.set(i, item.copy_with_count(left));
			left = 0;
		}
		if left > 0 {
			menu.set(payment, item.copy_with_count(left));
			return;
		}
		menu.set(payment, None);
	}
	let costs = [Some(&offer.cost_a), offer.cost_b.as_ref()];
	for (payment, cost) in costs.into_iter().enumerate() {
		let Some(cost) = cost else { continue };
		for i in storage.iter().copied() {
			let Some(stack) = inventory.get(i).filter(|s| s.item() == cost.item()).cloned() else { continue };
			let current = menu.get(payment).cloned();
			if current.as_ref().is_some_and(|c| !c.is_similar(&stack)) {
				continue;
			}
			let have = current.as_ref().map_or(0, ItemStack::count);
			let max = stack.max_stack_size();
			let n = (max - have).min(stack.count());
			if n <= 0 {
				break;
			}
			menu.set(payment, stack.copy_with_count(have + n));
			if stack.count() > n {
				inventory.set(i, stack.copy_with_count(stack.count() - n));
			} else {
				inventory.set(i, None);
			}
			if have + n >= max {
				break;
			}
		}
	}
}

/// Start the structure searches of the explorer map trades of a merchant that wait for one.
fn search_maps(ctx: &mut GameContext, merchant: EntityId) {
	let Some(jobs) = ctx.entities.get_mut(merchant).and_then(|e| e.get_mut::<Offers>()).map(|o| std::mem::take(&mut o.pending)) else { return };
	let Some(e) = ctx.entities.get(merchant) else { return };
	let (instance, p) = (e.instance(), e.position());
	let Some((generator, loader)) = ctx.instances.get(instance).map(|w| (w.generator(), w.loader())) else { return };
	let origin = [p.x.floor() as i32, p.y.floor() as i32, p.z.floor() as i32];
	for offer in jobs {
		let Some(map) = offer.map.clone() else { continue };
		let (generator, loader) = (generator.clone(), loader.clone());
		let names = map.structures();
		let radius = map.search_radius;
		let zoom = map.zoom;
		let search = move || -> Option<([i32; 3], Vec<bool>)> {
			if names.is_empty() {
				return None;
			}
			let hit = match generator.locate_structure(&names, origin, loader.as_deref()) {
				Ok(hit) => hit?,
				Err(e) => {
					log::warn!("The structure search of an explorer map failed: {e:#}");
					return None;
				}
			};
			let [x, y, z] = hit.position;
			// The search radius is in chunks (vanilla `findNearestMapStructure`).
			let limit = (radius as i64 + 1) * 16;
			if (x as i64 - origin[0] as i64).abs() > limit || (z as i64 - origin[2] as i64).abs() > limit {
				return None;
			}
			let (cx, cz) = crate::maps::WorldMap::center(x, z, zoom);
			Some(([x, y, z], crate::maps::biome_water(generator.as_ref(), cx, cz, zoom)))
		};
		match tokio::runtime::Handle::try_current() {
			Ok(runtime) => {
				let task = runtime.spawn_blocking(search);
				ctx.scheduler.spawn_async_then(task, move |ctx, result| finish_map(ctx, merchant, instance, offer, result.ok().flatten()));
			}
			Err(_) => {
				let result = search();
				finish_map(ctx, merchant, instance, offer, result);
			}
		}
	}
}

/// A structure search of an explorer map trade ended: the trade gets its map, or is dropped.
fn finish_map(ctx: &mut GameContext, merchant: EntityId, instance: scaffolding_core::InstanceId, mut offer: Offer, found: Option<([i32; 3], Vec<bool>)>) {
	let Some(map) = offer.map.take() else { return };
	let Some(([x, _, z], water)) = found else { return };
	if ctx.entities.get(merchant).is_none_or(|e| e.instance() != instance) {
		return;
	}
	let icon = crate::maps::decoration_icon(&map.decoration).unwrap_or(scaffolding_core::ui::MapIconType::Mansion);
	let Some(id) = crate::maps::VanillaMaps::create_explorer(ctx, instance, x, z, map.zoom, icon, &water) else { return };
	use scaffolding_core::sandstone::protocol::game::player::inventory::components::StructuredComponent;
	offer.result = offer.result.with_component(StructuredComponent::MapId(VarInt(id.0)));
	if let Some(o) = ctx.entities.get_mut(merchant).and_then(|e| e.get_mut::<Offers>()) {
		o.offers.push(offer);
	}
}

fn merchant_seed(ctx: &GameContext, merchant: EntityId) -> u64 {
	ctx.entities.get(merchant).map_or(0, |e| e.position().x.to_bits() ^ e.position().z.to_bits().rotate_left(17))
}

/// A player made a trade: the uses, the villager experience, the gossip and the orbs.
fn traded(ctx: &mut GameContext, merchant: EntityId, player: PlayerId, index: usize) {
	let uuid = ctx.players.get(player).map(|p| p.uuid);
	let Some(e) = ctx.entities.get_mut(merchant) else { return };
	let Some(o) = e.get_mut::<Offers>() else { return };
	let Some(offer) = o.offers.get_mut(index) else { return };
	offer.uses += 1;
	let xp = offer.xp;
	let mut orbs = 3 + (ctx.tick % 4) as i32;
	if let Some(s) = e.get_mut::<MobState>()
		&& s.kind == MobKind::Villager
	{
		s.villager_xp += xp;
		let before = level(s);
		if before < 5 && s.villager_xp >= LEVEL_XP[before as usize] {
			s.level_up_pending = true;
			orbs += 5;
		}
		if let Some(uuid) = uuid {
			add_gossip(s, uuid, Gossip::TRADING, 2);
		}
	}
	let position = e.position();
	let instance = e.instance();
	crate::experience::spawn_orbs(ctx, instance, scaffolding_core::Vec3::new(position.x, position.y + 0.5, position.z), orbs);
	ctx.play_sound_from(merchant, &Sound::new("minecraft:entity.villager.yes"));
}

/// The window closes: the special prices go, and a villager that reached a new level gets it.
fn close(ctx: &mut GameContext, merchant: EntityId, player: PlayerId) {
	if let Some(t) = ctx.resources.get_mut::<Trading>() {
		t.with.retain(|(m, p)| *m != merchant || *p != player);
	}
	let Some(e) = ctx.entities.get_mut(merchant) else { return };
	if let Some(o) = e.get_mut::<Offers>() {
		o.offers.iter_mut().for_each(|o| o.special_price = 0);
	}
	let up = e.get_mut::<MobState>().is_some_and(|s| {
		let up = s.level_up_pending;
		if up {
			s.level_up_pending = false;
			s.villager_level = (level(s) + 1).min(5);
		}
		up
	});
	if up {
		let mut random = Random::new(ctx.tick ^ merchant_seed(ctx, merchant));
		if let Some(e) = ctx.entities.get_mut(merchant) {
			ensure_offers(e, &mut random);
			super::villager::apply_data(e);
		}
		crate::effects::add_effect(ctx, merchant, crate::effects::Effect::new(crate::effects::EffectType::REGENERATION, 200, 0));
		ctx.play_sound_from(merchant, &Sound::new("minecraft:entity.villager.celebrate"));
	}
}

/// Restock the trades of a villager at its job site (vanilla `restock`): at most two times each
/// day, and at least 2400 ticks apart. The demand of each trade changes first. Returns true if
/// it restocked.
pub fn restock(ctx: &mut GameContext, villager: EntityId) -> bool {
	if trading_player(ctx, villager).is_some() {
		return false;
	}
	let Some(e) = ctx.entities.get(villager) else { return false };
	let day = ctx.instances.get(e.instance()).map_or(0, |w| w.time().day());
	let tick = ctx.tick;
	let Some(e) = ctx.entities.get_mut(villager) else { return false };
	let Some(s) = e.get::<MobState>().cloned() else { return false };
	let used = e.get::<Offers>().is_some_and(|o| o.offers.iter().any(|o| o.uses > 0));
	let restocks = if s.restock_day == day { s.restocks } else { 0 };
	if !used || restocks >= 2 || (s.last_restock != 0 && tick.saturating_sub(s.last_restock) < 2400) {
		return false;
	}
	if let Some(o) = e.get_mut::<Offers>() {
		for offer in &mut o.offers {
			offer.demand = (offer.demand + offer.uses - (offer.max_uses - offer.uses)).max(0);
			offer.uses = 0;
		}
	}
	if let Some(st) = e.get_mut::<MobState>() {
		st.restock_day = day;
		st.restocks = restocks + 1;
		st.last_restock = tick;
	}
	ctx.play_sound_from(villager, &Sound::new("minecraft:entity.villager.work_farmer"));
	true
}

// ---------------------------------------------------------------------------------------------
// Gossip
// ---------------------------------------------------------------------------------------------

/// One gossip of a villager about a player.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Gossip {
	pub target: Uuid,
	pub kind: u8,
	pub value: i32,
}

impl Gossip {
	pub const MAJOR_NEGATIVE: u8 = 0;
	pub const MINOR_NEGATIVE: u8 = 1;
	pub const MINOR_POSITIVE: u8 = 2;
	pub const MAJOR_POSITIVE: u8 = 3;
	pub const TRADING: u8 = 4;

	/// The weight, the max value, the loss each day and the loss when it is shared (vanilla
	/// `GossipType`).
	pub fn rules(kind: u8) -> (i32, i32, i32, i32) {
		match kind {
			Self::MAJOR_NEGATIVE => (-5, 100, 10, 10),
			Self::MINOR_NEGATIVE => (-1, 200, 20, 20),
			Self::MINOR_POSITIVE => (1, 25, 1, 5),
			Self::MAJOR_POSITIVE => (5, 20, 0, 100),
			_ => (1, 25, 2, 20),
		}
	}
}

/// Add gossip (up to the max of its kind).
pub fn add_gossip(s: &mut MobState, target: Uuid, kind: u8, value: i32) {
	let (_, max, _, _) = Gossip::rules(kind);
	match s.gossips.iter_mut().find(|g| g.target == target && g.kind == kind) {
		Some(g) => g.value = (g.value + value).min(max),
		None => s.gossips.push(Gossip {
			target,
			kind,
			value: value.min(max),
		}),
	}
	s.gossips.retain(|g| g.value > 0);
}

/// The reputation of a player with a villager.
pub fn reputation(s: &MobState, player: Uuid) -> i32 {
	s.gossips.iter().filter(|g| g.target == player).map(|g| g.value * Gossip::rules(g.kind).0).sum()
}

/// One day of gossip: each value goes down by the loss of its kind.
pub fn decay_gossip(s: &mut MobState) {
	for g in &mut s.gossips {
		g.value -= Gossip::rules(g.kind).2;
	}
	s.gossips.retain(|g| g.value > 0);
}

/// A villager tells another villager its gossip (vanilla `GossipContainer.transferFrom`): the
/// other villager gets each gossip with its value less the share loss, if that is more than it
/// has.
pub fn share_gossip(from: &MobState, to: &mut MobState) {
	for g in &from.gossips {
		let (_, max, _, loss) = Gossip::rules(g.kind);
		let value = (g.value - loss).min(max);
		if value <= 0 {
			continue;
		}
		match to.gossips.iter_mut().find(|x| x.target == g.target && x.kind == g.kind) {
			Some(x) => x.value = x.value.max(value),
			None => to.gossips.push(Gossip {
				value,
				..*g
			}),
		}
	}
}

/// Gossip from an event to the villagers within 16 blocks of a position that see it (the
/// target villager too, if it is alive).
pub fn witness(ctx: &mut GameContext, instance: scaffolding_core::InstanceId, at: scaffolding_core::Vec3, player: Uuid, kind: u8, value: i32) {
	let near: Vec<EntityId> = ctx
		.entities
		.in_instance(instance)
		.filter(|(_, e)| {
			let p = e.position();
			!e.is_dead() && e.get::<MobState>().is_some_and(|s| s.kind == MobKind::Villager) && (p.x - at.x).powi(2) + (p.y - at.y).powi(2) + (p.z - at.z).powi(2) <= 256.0
		})
		.map(|(id, _)| id)
		.collect();
	for id in near {
		if let Some(s) = ctx.entities.get_mut(id).and_then(|e| e.get_mut::<MobState>()) {
			add_gossip(s, player, kind, value);
		}
	}
}

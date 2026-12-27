//! The data of the vanilla registry entries, for the clients without the vanilla `minecraft:core`
//! pack of the target version (for example a client of another release with the same protocol,
//! or a modded client). A vanilla client of the target version has the pack, and takes the data
//! from its own copy. A client without the pack needs the data of each entry in the login.
//!
//! Add `RegistryDataPlugin` to the server. It gives the data to `ctx.registries`
//! (`Registries::set_vanilla_data`), and the login sends it to the clients that need it. Without
//! it, the server refuses these clients with a message.
//!
//! The data comes from the JSON files of the server jar (`data`). The vanilla server sends each
//! entry in a network form, and this module makes the same form from the JSON:
//!
//! - It removes the parts that only the server uses: the spawn conditions of the mob variants,
//!   the carvers and features of the biomes, and the gameplay attributes that the client does not
//!   get (for example `minecraft:gameplay/bed_rule`).
//! - JSON has no number types, so the numbers get the NBT types of the vanilla codecs: an integer
//!   is an Int, a decimal number is a Float, and the fields of the codecs that use doubles are
//!   Doubles. A list of integers for a block offset is an Int Array.
//!
//! Sandstone reads each converted entry with the type of its registry, so an entry with wrong
//! data stops `install` with an error.

use crate::data;
use log::{error, info};
use sandstone::protocol::game::info::registry::RegistryType;
use sandstone::protocol::game::info::registry::vanilla_registries::SYNCED_REGISTRIES;
use sandstone::protocol::serialization::{McDeserializer, McSerialize, McSerializer};
use sandstone::protocol_types::datatypes::nbt::{NbtCompound, NbtIntArray, NbtList, NbtTag};
use scaffolding_core::registry::Registries;
use scaffolding_core::{GameContext, Plugin};
use serde_json::Value;

/// Gives the vanilla registry data to `ctx.registries` in `on_enable`, so that the clients without
/// the `minecraft:core` pack can join.
#[derive(Debug, Default, Clone, Copy)]
pub struct RegistryDataPlugin;

impl Plugin for RegistryDataPlugin {
	fn name(&self) -> &str {
		"registry_data"
	}

	fn on_enable(&mut self, ctx: &mut GameContext) {
		match install(&ctx.registries) {
			Ok(()) => info!("The vanilla registry data is ready for clients without the minecraft:core pack"),
			Err(e) => error!("No vanilla registry data, so clients without the minecraft:core pack cannot join: {e}"),
		}
	}
}

/// Give the data of each synced registry to `registries`. Call it before the server accepts
/// players (in `Plugin::on_enable`).
pub fn install(registries: &Registries) -> Result<(), String> {
	if !data::is_available() {
		return Err("the build has no vanilla data (SCAFFOLDING_SKIP_TEMPLATES=1)".to_string());
	}
	for (registry, names) in SYNCED_REGISTRIES {
		let entries = registry_entries(registry, names)?;
		registries.set_vanilla_data(registry, entries).map_err(|e| format!("{registry}: {e}"))?;
	}
	Ok(())
}

/// The vanilla entries of `registry` with their data, in the order of `names`.
pub fn registry_entries(registry: &str, names: &[&str]) -> Result<Vec<(String, RegistryType)>, String> {
	names
		.iter()
		.map(|name| {
			let tag = entry_nbt(registry, name)?;
			let data = read_entry(registry, &tag).map_err(|e| format!("{registry} {name}: {e}"))?;
			Ok((name.to_string(), data))
		})
		.collect()
}

/// The network NBT of one vanilla entry, from its JSON file.
pub fn entry_nbt(registry: &str, name: &str) -> Result<NbtTag, String> {
	let path = format!("{}/{}", strip_namespace(registry), strip_namespace(name));
	let json = data::get(&path).ok_or_else(|| format!("the vanilla data has no file {path}"))?;
	let value: Value = serde_json::from_str(json).map_err(|e| format!("{path}: {e}"))?;
	to_network_nbt(registry, &value).ok_or_else(|| format!("{path} has no data"))
}

fn strip_namespace(name: &str) -> &str {
	name.strip_prefix("minecraft:").unwrap_or(name)
}

/// Read a network NBT entry with the type of its registry.
fn read_entry(registry: &str, tag: &NbtTag) -> Result<RegistryType, String> {
	let mut serializer = McSerializer::new();
	match tag {
		NbtTag::Compound(compound) => compound.mc_serialize(&mut serializer),
		other => other.mc_serialize(&mut serializer),
	}
	.map_err(|e| e.to_string())?;
	let mut deserializer = McDeserializer::new(&serializer.output);
	let data = RegistryType::deserialize(&mut deserializer, registry.to_string()).map_err(|e| e.to_string())?;
	if !deserializer.is_at_end() {
		return Err("the data has more fields than the registry type".to_string());
	}
	Ok(data)
}

/// The gameplay attributes that the client gets. The client does not get the other gameplay
/// attributes, and the vanilla server leaves them out.
const SYNCED_GAMEPLAY_ATTRIBUTES: [&str; 5] = [
	"minecraft:gameplay/creaking_active",
	"minecraft:gameplay/fast_lava",
	"minecraft:gameplay/piglins_zombify",
	"minecraft:gameplay/sky_light_level",
	"minecraft:gameplay/water_evaporates",
];

/// The parts of the biome files that only the server uses.
const SERVER_BIOME_FIELDS: [&str; 4] = ["carvers", "features", "spawners", "spawn_costs"];

/// Convert the JSON of an entry of `registry` to the network NBT of the vanilla server.
pub fn to_network_nbt(registry: &str, value: &Value) -> Option<NbtTag> {
	convert(registry, &mut Vec::new(), value)
}

/// `path` holds the keys from the root to `value`. The items of a list have the key of the list.
fn convert(registry: &str, path: &mut Vec<String>, value: &Value) -> Option<NbtTag> {
	match value {
		Value::Null => None,
		Value::Bool(b) => Some(NbtTag::Byte(*b as i8)),
		Value::Number(n) => {
			if is_double(registry, path) {
				return n.as_f64().map(NbtTag::Double);
			}
			if let Some(i) = n.as_i64() {
				return Some(i32::try_from(i).map(NbtTag::Int).unwrap_or(NbtTag::Long(i)));
			}
			n.as_f64().map(|f| NbtTag::Float(f as f32))
		}
		Value::String(s) => Some(NbtTag::String(s.clone())),
		Value::Array(items) => {
			let is_offset = path.last().is_some_and(|k| k == "offset");
			if is_offset && !items.is_empty() && items.iter().all(|i| i.as_i64().is_some_and(|v| i32::try_from(v).is_ok())) {
				let ints = items.iter().filter_map(|i| i.as_i64().and_then(|v| i32::try_from(v).ok())).collect();
				return Some(NbtTag::IntArray(NbtIntArray::new(ints)));
			}
			let tags: Vec<NbtTag> = items.iter().filter_map(|item| convert(registry, path, item)).collect();
			NbtList::from_vec_wrapping(tags).ok().map(NbtTag::List)
		}
		Value::Object(map) => {
			let attributes = is_attribute_map(registry, path);
			let mut compound = NbtCompound::new_no_name();
			for (key, item) in map {
				if is_server_only(registry, path, key) || (attributes && is_unsynced_attribute(key)) {
					continue;
				}
				path.push(key.clone());
				let tag = convert(registry, path, item);
				path.pop();
				// The vanilla timeline codec leaves out a track map with no synced tracks. The biome
				// codec keeps an empty attribute map.
				match tag {
					Some(NbtTag::Compound(c)) if c.is_empty() && registry == "minecraft:timeline" && path.is_empty() && key == "tracks" => {}
					Some(tag) => compound.add(key.clone(), tag),
					None => {}
				}
			}
			Some(NbtTag::Compound(compound))
		}
	}
}

/// The maps of environment attributes: the attributes of biomes and dimension types, and the
/// tracks of timelines.
fn is_attribute_map(registry: &str, path: &[String]) -> bool {
	match path {
		[key] => match registry {
			"minecraft:worldgen/biome" | "minecraft:dimension_type" => key == "attributes",
			"minecraft:timeline" => key == "tracks",
			_ => false,
		},
		_ => false,
	}
}

fn is_unsynced_attribute(key: &str) -> bool {
	key.starts_with("minecraft:gameplay/") && !SYNCED_GAMEPLAY_ATTRIBUTES.contains(&key)
}

/// The top-level fields that only the server uses.
fn is_server_only(registry: &str, path: &[String], key: &str) -> bool {
	if !path.is_empty() {
		return false;
	}
	match registry {
		"minecraft:worldgen/biome" => SERVER_BIOME_FIELDS.contains(&key),
		r if r.ends_with("_variant") => key == "spawn_conditions",
		_ => false,
	}
}

/// The number fields that the vanilla codecs write as doubles.
fn is_double(registry: &str, path: &[String]) -> bool {
	let Some(last) = path.last().map(String::as_str) else { return false };
	let parent = path.len().checked_sub(2).and_then(|i| path.get(i)).map(String::as_str);
	match last {
		// The coordinate scale of dimension types, and of the knockback of enchantment effects.
		"coordinate_scale" => return true,
		"direction" if registry == "minecraft:enchantment" => return true,
		"amount" if registry == "minecraft:sulfur_cube_archetype" => return parent == Some("attribute_modifiers"),
		// The ambient sounds of biomes and dimension types.
		"offset" if parent == Some("mood") => return true,
		"tick_chance" if parent == Some("additions") => return true,
		_ => {}
	}
	// The bounds of the movement and distance predicates (`MinMaxBounds.Doubles`): a number, or
	// `min` and `max`.
	let Some(at) = path.iter().rposition(|k| matches!(k.as_str(), "minecraft:movement" | "movement" | "distance")) else { return false };
	let rest = &path[at + 1..];
	let bound = |k: &str| matches!(k, "x" | "y" | "z" | "speed" | "horizontal_speed" | "vertical_speed" | "fall_distance" | "horizontal" | "absolute");
	match rest {
		[field] => bound(field),
		[field, limit] => bound(field) && matches!(limit.as_str(), "min" | "max"),
		_ => false,
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use sandstone::protocol::game::info::registry::vanilla_registries::SYNCED_REGISTRIES;
	use serde_json::json;

	#[test]
	fn numbers_get_the_vanilla_types() {
		let dimension = to_network_nbt("minecraft:dimension_type", &json!({"coordinate_scale": 8.0, "height": 256, "ambient_light": 0.1, "has_ceiling": true})).unwrap();
		let NbtTag::Compound(dimension) = dimension else { panic!("not a compound") };
		assert_eq!(dimension.get("coordinate_scale"), Some(&NbtTag::Double(8.0)));
		assert_eq!(dimension.get("height"), Some(&NbtTag::Int(256)));
		assert_eq!(dimension.get("ambient_light"), Some(&NbtTag::Float(0.1)));
		assert_eq!(dimension.get("has_ceiling"), Some(&NbtTag::Byte(1)));

		let effect = to_network_nbt("minecraft:enchantment", &json!({"predicate": {"minecraft:movement": {"fall_distance": {"min": 1.5}}}, "offset": [0, 1, 0]})).unwrap();
		let NbtTag::Compound(effect) = effect else { panic!("not a compound") };
		assert_eq!(effect.get("offset"), Some(&NbtTag::IntArray(NbtIntArray::new(vec![0, 1, 0]))));
		let Some(NbtTag::Compound(predicate)) = effect.get("predicate") else { panic!("no predicate") };
		let Some(NbtTag::Compound(movement)) = predicate.get("minecraft:movement") else { panic!("no movement") };
		let Some(NbtTag::Compound(fall)) = movement.get("fall_distance") else { panic!("no fall distance") };
		assert_eq!(fall.get("min"), Some(&NbtTag::Double(1.5)));
	}

	#[test]
	fn server_parts_are_left_out() {
		let biome = json!({
			"temperature": 0.8,
			"features": [["minecraft:lake_lava_underground"]],
			"attributes": {"minecraft:visual/sky_color": "#78a7ff", "minecraft:gameplay/snow_golem_melts": true, "minecraft:gameplay/fast_lava": true}
		});
		let NbtTag::Compound(biome) = to_network_nbt("minecraft:worldgen/biome", &biome).unwrap() else { panic!("not a compound") };
		assert!(biome.get("features").is_none());
		let Some(NbtTag::Compound(attributes)) = biome.get("attributes") else { panic!("no attributes") };
		assert!(attributes.get("minecraft:gameplay/snow_golem_melts").is_none());
		assert_eq!(attributes.get("minecraft:gameplay/fast_lava"), Some(&NbtTag::Byte(1)));

		let timeline = json!({"clock": "minecraft:overworld", "tracks": {"minecraft:gameplay/monsters_burn": {}}});
		let NbtTag::Compound(timeline) = to_network_nbt("minecraft:timeline", &timeline).unwrap() else { panic!("not a compound") };
		assert!(timeline.get("tracks").is_none(), "an empty track map is left out");

		let cat = json!({"asset_id": "minecraft:entity/cat/cat_black", "spawn_conditions": []});
		let NbtTag::Compound(cat) = to_network_nbt("minecraft:cat_variant", &cat).unwrap() else { panic!("not a compound") };
		assert!(cat.get("spawn_conditions").is_none());
	}

	/// Each vanilla entry of each synced registry converts and reads as its registry type, and
	/// the core accepts it. Without the vanilla data (SCAFFOLDING_SKIP_TEMPLATES=1), there is
	/// nothing to check.
	#[test]
	fn every_vanilla_entry_converts() {
		if !data::is_available() {
			return;
		}
		let registries = Registries::default();
		assert!(!registries.has_vanilla_data());
		install(&registries).unwrap();
		assert!(registries.has_vanilla_data());
		let count: usize = SYNCED_REGISTRIES.iter().map(|(_, names)| names.len()).sum();
		assert!(count > 400, "{count} entries");
	}

	/// Compare the converted entries with the entries that a vanilla server sent, from the
	/// `registry_data` collector of sandstone (`data_collectors/registry_data`, which writes one JSON
	/// file for each registry). The files are Mojang data, so the repository does not have them.
	/// Run it with `SCAFFOLDING_REGISTRY_DUMP=<folder of the files> cargo test -p
	/// scaffolding-vanilla registry_data -- --ignored`.
	#[test]
	#[ignore = "needs the registry data of a vanilla server (SCAFFOLDING_REGISTRY_DUMP)"]
	fn entries_match_a_vanilla_server() {
		let dir = std::env::var("SCAFFOLDING_REGISTRY_DUMP").expect("SCAFFOLDING_REGISTRY_DUMP is the folder of the dump");
		let mut checked = 0;
		let mut different = Vec::new();
		for (registry, names) in SYNCED_REGISTRIES {
			let file = format!("{dir}/{}.json", strip_namespace(registry).replace('/', "_"));
			let dump: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap_or_else(|e| panic!("{file}: {e}"))).unwrap();
			let entries = dump["entries"].as_array().unwrap();
			assert_eq!(entries.len(), names.len(), "{registry}");
			for (entry, name) in entries.iter().zip(names.iter()) {
				assert_eq!(entry["identifier"].as_str(), Some(*name), "{registry}");
				let data = &entry["data"];
				// The collector writes a compound root without its tag type.
				let expected: NbtTag = if data.get("map").is_some() {
					NbtTag::Compound(serde_json::from_value(data.clone()).unwrap())
				} else {
					serde_json::from_value(data.clone()).unwrap()
				};
				let ours = entry_nbt(registry, name).unwrap();
				checked += 1;
				if ours != expected {
					different.push(format!("{registry} {name}"));
				}
			}
		}
		assert!(different.is_empty(), "{} of {checked} entries are different: {different:?}", different.len());
	}
}

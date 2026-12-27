//! Custom entries of the synced registries: biomes, dimension types, chat types, enchantments,
//! painting variants, wolf and cat variants, trim materials and trim patterns.
//!
//! The client gets the registries once, in the configuration state of the login. So add the
//! custom entries in `Plugin::enable`. After that, the server accepts players and
//! `Registries` refuses new entries (`RegistryError::Frozen`).
//!
//! A custom entry comes after the vanilla entries of its registry, so its protocol ID is the
//! number of vanilla entries plus its place among the custom entries.
//!
//! A client with the vanilla `minecraft:core` pack of the target version (every vanilla client of
//! that version) gets only the names of the vanilla entries, and takes their data from its own
//! copy. A client without that pack (for example a client of another release with the same
//! protocol, or a modded client) must get the data of each entry. The core does not have the
//! vanilla data: `scaffolding-vanilla` gives it from the server jar (`RegistryDataPlugin`, which
//! calls `set_vanilla_data`). Without the data, the server refuses such a client with a message.
//!
//! ```ignore
//! fn enable(&mut self, ctx: &mut GameContext) {
//!     let glow = ctx.registries.register_biome(CustomBiome::new("myplugin:glow").with_sky_color(0xff66cc))?;
//!     let tall = ctx.registries.register_dimension_type(CustomDimensionType::new("myplugin:tall").with_height(-128, 512))?;
//!     let mut template = InstanceTemplate::new(tall, ...);
//!     // chunk.fill_biome(glow);
//! }
//! ```
//!
//! For the damage types, use `ctx.damage_types` (it also makes the death messages).

use crate::instance::dimension::DimensionType;
use crate::text::TextComponent;
use sandstone::protocol::game::info::registry::registry_components::{MonsterSpawnLightLevel, NbtTranslateColor};
use sandstone::protocol::game::info::registry::vanilla_registries::{SYNCED_REGISTRIES, VANILLA_TAGS};
use sandstone::protocol::game::info::registry::{RegistryDataPacketInternal, RegistryEntry};
use sandstone::protocol::packets::packet_parts::Tag;
use sandstone::protocol::packets::{Packet, RegistryDataPacket, UpdateTagsPacket};
use sandstone::protocol::serialization::serializer_types::PrefixedArray;
use sandstone::protocol::serialization::{McDeserializer, McSerialize, McSerializer};
use sandstone::protocol_types::datatypes::internal_types::{Identifier, Mapping};
use sandstone::protocol_types::datatypes::nbt::{NbtCompound, NbtTag};
use sandstone::protocol_types::datatypes::var_types::VarInt;
use std::collections::HashMap;
use std::fmt::{Debug, Display, Formatter};
use std::sync::{Arc, RwLock};

/// The data types of the registry entries, for `Registries::register`.
pub use sandstone::protocol::game::info::registry::{
	Biome as BiomeData, CatVariant, ChatType as ChatTypeData, DimensionType as DimensionTypeData, Enchantment, PaintingVariant as PaintingVariantData, RegistryType, TrimMaterial, TrimPattern,
	WolfVariant,
};
/// The parts of the registry entry data.
pub use sandstone::protocol::game::info::registry::registry_components::{EnchantmentCost, WolfVariantAssets};

/// The names of the registries that `Registries` can add to.
pub mod names {
	pub const BIOME: &str = "minecraft:worldgen/biome";
	pub const DIMENSION_TYPE: &str = "minecraft:dimension_type";
	pub const CHAT_TYPE: &str = "minecraft:chat_type";
	pub const ENCHANTMENT: &str = "minecraft:enchantment";
	pub const PAINTING_VARIANT: &str = "minecraft:painting_variant";
	pub const WOLF_VARIANT: &str = "minecraft:wolf_variant";
	pub const CAT_VARIANT: &str = "minecraft:cat_variant";
	pub const TRIM_MATERIAL: &str = "minecraft:trim_material";
	pub const TRIM_PATTERN: &str = "minecraft:trim_pattern";
	pub const DAMAGE_TYPE: &str = "minecraft:damage_type";
}

/// The most biomes: the direct biome palette of the chunk packets has 7 bits
/// (`sandstone::protocol::game::world::chunk::direct_bits_per_entry`).
const MAX_BIOMES: usize = 1 << 7;

/// Why a custom entry was not added.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RegistryError {
	/// The server accepts players now. The clients that joined do not have a new entry, so add
	/// entries in `Plugin::enable`.
	Frozen,
	/// The registry is not a synced registry, or `Registries` does not add to it (the damage
	/// types: use `ctx.damage_types`).
	UnknownRegistry(String),
	/// An entry with this name exists (vanilla or custom).
	Duplicate(String),
	/// The name is not a valid identifier with a namespace (`namespace:path`).
	InvalidName(String),
	/// The data is not of the type of the registry, or a value is not valid.
	InvalidData(String),
}

impl Display for RegistryError {
	fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
		match self {
			RegistryError::Frozen => write!(f, "registry entries can only be added before the server accepts players (in Plugin::enable)"),
			RegistryError::UnknownRegistry(registry) => write!(f, "custom entries cannot be added to the registry {registry}"),
			RegistryError::Duplicate(name) => write!(f, "the registry entry {name} exists"),
			RegistryError::InvalidName(name) => write!(f, "{name} is not a valid registry entry name (use namespace:path)"),
			RegistryError::InvalidData(reason) => write!(f, "the registry entry data is not valid: {reason}"),
		}
	}
}

impl std::error::Error for RegistryError {}

/// One custom entry.
#[derive(Debug, Clone)]
struct CustomEntry {
	registry: &'static str,
	name: String,
	data: RegistryType,
}

#[derive(Debug, Default)]
struct Inner {
	custom: Vec<CustomEntry>,
	/// The data of the vanilla entries of each registry, in protocol ID order
	/// (`set_vanilla_data`).
	vanilla: HashMap<&'static str, Vec<RegistryType>>,
	frozen: bool,
}

/// The custom entries of the synced registries (`ctx.registries`). The game loop and the
/// connection tasks share one copy: the configuration state sends the entries to each client.
#[derive(Clone, Default)]
pub struct Registries {
	inner: Arc<RwLock<Inner>>,
}

impl Debug for Registries {
	fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
		let inner = self.read();
		f.debug_struct("Registries")
			.field("custom", &inner.custom.len())
			.field("vanilla_data", &inner.vanilla.len())
			.field("frozen", &inner.frozen)
			.finish()
	}
}

/// The vanilla entry names of a synced registry, in protocol ID order.
pub fn vanilla_entries(registry: &str) -> Option<&'static [&'static str]> {
	SYNCED_REGISTRIES.iter().find(|(r, _)| *r == registry).map(|(_, entries)| *entries)
}

impl Registries {
	fn read(&self) -> std::sync::RwLockReadGuard<'_, Inner> {
		self.inner.read().unwrap_or_else(|e| e.into_inner())
	}

	fn write(&self) -> std::sync::RwLockWriteGuard<'_, Inner> {
		self.inner.write().unwrap_or_else(|e| e.into_inner())
	}

	/// Add an entry to a synced registry (see `names`) and give its protocol ID. The data must be
	/// the type of the registry, for example `RegistryType::Enchantment` for
	/// `minecraft:enchantment`. The typed methods (`register_biome` and the others) are easier for
	/// the common registries.
	pub fn register(&self, registry: &str, name: &str, data: RegistryType) -> Result<i32, RegistryError> {
		let (registry, vanilla) = SYNCED_REGISTRIES
			.iter()
			.find(|(r, _)| *r == registry && *r != names::DAMAGE_TYPE)
			.copied()
			.ok_or_else(|| RegistryError::UnknownRegistry(registry.to_string()))?;
		if !name.contains(':') || name.parse::<Identifier>().is_err() {
			return Err(RegistryError::InvalidName(name.to_string()));
		}
		check_data(registry, &data)?;
		let mut inner = self.write();
		if inner.frozen {
			return Err(RegistryError::Frozen);
		}
		if vanilla.contains(&name) || inner.custom.iter().any(|e| e.registry == registry && e.name == name) {
			return Err(RegistryError::Duplicate(name.to_string()));
		}
		let index = inner.custom.iter().filter(|e| e.registry == registry).count();
		inner.custom.push(CustomEntry {
			registry,
			name: name.to_string(),
			data,
		});
		i32::try_from(vanilla.len() + index).map_err(|_| RegistryError::InvalidData("too many entries".to_string()))
	}

	/// The protocol ID of a vanilla or custom entry. A name with no namespace is a vanilla name.
	pub fn id(&self, registry: &str, name: &str) -> Option<i32> {
		let vanilla = vanilla_entries(registry)?;
		let name = if name.contains(':') {
			name.to_string()
		} else {
			format!("minecraft:{name}")
		};
		if let Some(i) = vanilla.iter().position(|e| *e == name) {
			return i32::try_from(i).ok();
		}
		let inner = self.read();
		let i = inner.custom.iter().filter(|e| e.registry == registry).position(|e| e.name == name)?;
		i32::try_from(vanilla.len() + i).ok()
	}

	/// The name of the entry with this protocol ID, vanilla or custom.
	pub fn name(&self, registry: &str, id: i32) -> Option<String> {
		let vanilla = vanilla_entries(registry)?;
		let id = usize::try_from(id).ok()?;
		if let Some(name) = vanilla.get(id) {
			return Some(name.to_string());
		}
		let inner = self.read();
		inner.custom.iter().filter(|e| e.registry == registry).nth(id - vanilla.len()).map(|e| e.name.clone())
	}

	/// The number of entries (vanilla and custom) of a registry, or 0 for an unknown registry.
	pub fn len(&self, registry: &str) -> usize {
		let Some(vanilla) = vanilla_entries(registry) else { return 0 };
		vanilla.len() + self.read().custom.iter().filter(|e| e.registry == registry).count()
	}

	/// The number of custom entries in all registries.
	pub fn custom_len(&self) -> usize {
		self.read().custom.len()
	}

	/// True if no plugin added an entry.
	pub fn is_empty(&self) -> bool {
		self.custom_len() == 0
	}

	/// The protocol ID of a biome (vanilla or custom), for `Chunk::fill_biome` and
	/// `Chunk::set_biome`.
	pub fn biome_id(&self, name: &str) -> Option<i32> {
		self.id(names::BIOME, name)
	}

	/// The name of a biome (vanilla or custom) from its protocol ID.
	pub fn biome_name(&self, id: i32) -> Option<String> {
		self.name(names::BIOME, id)
	}

	/// The names of all biomes, vanilla and custom, in protocol ID order: the index of a name is
	/// its biome ID. Map files and Anvil region files keep the biomes by these names, so a custom
	/// biome keeps its name when the order of the custom biomes changes.
	pub fn biome_names(&self) -> Vec<String> {
		let mut biomes: Vec<String> = vanilla_entries(names::BIOME).unwrap_or_default().iter().map(|n| n.to_string()).collect();
		biomes.extend(self.read().custom.iter().filter(|e| e.registry == names::BIOME).map(|e| e.name.clone()));
		biomes
	}

	/// Add a biome and give its protocol ID.
	///
	/// The chunk packets write biome IDs with 7 bits (the vanilla size), so the registry can have
	/// at most 128 biomes: 63 custom biomes.
	pub fn register_biome(&self, biome: CustomBiome) -> Result<i32, RegistryError> {
		if self.len(names::BIOME) >= MAX_BIOMES {
			return Err(RegistryError::InvalidData(format!("the biome registry can have at most {MAX_BIOMES} biomes")));
		}
		let name = biome.name.clone();
		self.register(names::BIOME, &name, RegistryType::Biome(biome.into_data()))
	}

	/// Add a dimension type and give the `DimensionType` for `InstanceTemplate::new` and
	/// `Instance::new`.
	pub fn register_dimension_type(&self, dimension: CustomDimensionType) -> Result<DimensionType, RegistryError> {
		dimension.check()?;
		let data = dimension.data();
		let id = self.register(names::DIMENSION_TYPE, &dimension.name, RegistryType::DimensionType(data))?;
		// The name lives as long as the server. A plugin adds a few types in `enable`, and
		// `register` refuses more after that, so the memory is small and does not grow.
		let name: &'static str = Box::leak(dimension.name.into_boxed_str());
		let clock: Option<&'static str> = dimension.clock.map(|c| &*Box::leak(c.into_boxed_str()));
		Ok(DimensionType::custom(name, id, dimension.min_y, dimension.height, dimension.sea_level, dimension.has_skylight, clock))
	}

	/// Add a chat type and give its protocol ID.
	pub fn register_chat_type(&self, chat_type: CustomChatType) -> Result<i32, RegistryError> {
		let name = chat_type.name.clone();
		self.register(names::CHAT_TYPE, &name, RegistryType::ChatType(chat_type.into_data()))
	}

	/// Add a painting variant and give its protocol ID. The resource pack of the server must
	/// have the texture (`assets/<namespace>/textures/painting/<path>.png` for the asset ID
	/// `<namespace>:<path>`).
	pub fn register_painting_variant(&self, painting: CustomPaintingVariant) -> Result<i32, RegistryError> {
		if painting.width < 1 || painting.height < 1 || painting.width > 16 || painting.height > 16 {
			return Err(RegistryError::InvalidData(format!("a painting is 1 to 16 blocks wide and high, not {} x {}", painting.width, painting.height)));
		}
		let name = painting.name.clone();
		self.register(names::PAINTING_VARIANT, &name, RegistryType::PaintingVariant(painting.into_data()))
	}

	/// Add an enchantment and give its protocol ID. The server does not apply its effects: a plugin
	/// does that.
	pub fn register_enchantment(&self, name: &str, data: Enchantment) -> Result<i32, RegistryError> {
		self.register(names::ENCHANTMENT, name, RegistryType::Enchantment(data))
	}

	/// Add a wolf variant and give its protocol ID.
	pub fn register_wolf_variant(&self, name: &str, data: WolfVariant) -> Result<i32, RegistryError> {
		self.register(names::WOLF_VARIANT, name, RegistryType::WolfVariant(data))
	}

	/// Add a cat variant and give its protocol ID.
	pub fn register_cat_variant(&self, name: &str, data: CatVariant) -> Result<i32, RegistryError> {
		self.register(names::CAT_VARIANT, name, RegistryType::CatVariant(data))
	}

	/// Add an armor trim material and give its protocol ID.
	pub fn register_trim_material(&self, name: &str, data: TrimMaterial) -> Result<i32, RegistryError> {
		self.register(names::TRIM_MATERIAL, name, RegistryType::TrimMaterial(data))
	}

	/// Add an armor trim pattern and give its protocol ID.
	pub fn register_trim_pattern(&self, name: &str, data: TrimPattern) -> Result<i32, RegistryError> {
		self.register(names::TRIM_PATTERN, name, RegistryType::TrimPattern(data))
	}

	/// Give the data of the vanilla entries of a synced registry (see `names` and
	/// `vanilla_entries`), for the clients without the vanilla `minecraft:core` pack. `entries`
	/// must be all vanilla entries of the registry in protocol ID order, with their names.
	/// `scaffolding-vanilla` gives the data of each registry from the server jar
	/// (`RegistryDataPlugin`).
	pub fn set_vanilla_data(&self, registry: &str, entries: Vec<(String, RegistryType)>) -> Result<(), RegistryError> {
		let (registry, vanilla) = SYNCED_REGISTRIES
			.iter()
			.find(|(r, _)| *r == registry)
			.copied()
			.ok_or_else(|| RegistryError::UnknownRegistry(registry.to_string()))?;
		if entries.len() != vanilla.len() || entries.iter().zip(vanilla).any(|((name, _), v)| name != v) {
			return Err(RegistryError::InvalidData(format!("the entries are not the {} vanilla entries of {registry} in protocol ID order", vanilla.len())));
		}
		for (name, data) in &entries {
			check_data(registry, data).map_err(|_| RegistryError::InvalidData(format!("the data of {name} is not a {registry} entry")))?;
		}
		let mut inner = self.write();
		if inner.frozen {
			return Err(RegistryError::Frozen);
		}
		inner.vanilla.insert(registry, entries.into_iter().map(|(_, data)| data).collect());
		Ok(())
	}

	/// True if each synced registry has the data of its vanilla entries (`set_vanilla_data`), so
	/// the server can send the registries to a client without the `minecraft:core` pack.
	pub fn has_vanilla_data(&self) -> bool {
		let inner = self.read();
		SYNCED_REGISTRIES.iter().all(|(registry, _)| inner.vanilla.contains_key(registry))
	}

	/// The Registry Data packets with the data of each entry, for a client without the
	/// `minecraft:core` pack: the vanilla entries, then the `custom` entries (`(registry, entry)`)
	/// of each registry. `None` if a registry has no vanilla data.
	pub(crate) fn full_registry_packets(&self, custom: &[(String, RegistryEntry)]) -> Option<Vec<Packet>> {
		let inner = self.read();
		SYNCED_REGISTRIES
			.iter()
			.map(|(registry, names)| {
				let data = inner.vanilla.get(registry)?;
				let mut entries = names
					.iter()
					.zip(data)
					.map(|(name, data)| Some(RegistryEntry::new(name.parse().ok()?, Some(data.clone()))))
					.collect::<Option<Vec<_>>>()?;
				entries.extend(custom.iter().filter(|(r, _)| r == registry).map(|(_, entry)| entry.clone()));
				Some(Packet::RegistryData(RegistryDataPacket::new(RegistryDataPacketInternal {
					registry_id: registry.parse().ok()?,
					num_entries: VarInt(i32::try_from(entries.len()).ok()?),
					entries,
				})))
			})
			.collect()
	}

	/// True after the server started to accept players.
	pub fn is_frozen(&self) -> bool {
		self.read().frozen
	}

	/// Stop new entries. The server does this when it starts to accept players.
	pub(crate) fn freeze(&self) {
		self.write().frozen = true;
	}

	/// The custom entries, for the configuration state: `(registry, entry)`.
	pub(crate) fn registry_entries(&self) -> Vec<(String, RegistryEntry)> {
		self.read()
			.custom
			.iter()
			.filter_map(|e| Some((e.registry.to_string(), RegistryEntry::new(e.name.parse().ok()?, Some(e.data.clone())))))
			.collect()
	}
}

/// The Update Tags packet with all vanilla tags. The tags of the synced registries hold protocol
/// IDs, and the vanilla entries have the same IDs with and without the `minecraft:core` pack.
pub(crate) fn vanilla_tags_packet() -> Packet {
	let registries = VANILLA_TAGS
		.iter()
		.map(|(registry, tags)| Mapping {
			key: registry.to_string(),
			value: PrefixedArray::new(
				tags.iter()
					.filter_map(|(tag, ids)| {
						Some(Tag {
							identifier: tag.parse().ok()?,
							entries: PrefixedArray::new(ids.iter().map(|id| VarInt(*id)).collect()),
						})
					})
					.collect(),
			),
		})
		.collect();
	Packet::UpdateTags(UpdateTagsPacket::new(PrefixedArray::new(registries)))
}

/// Check that `data` is the type of `registry`: the client reads the data with the type of the
/// registry, so other data breaks the login of every player. The check writes the data and reads
/// it back as the type of the registry.
fn check_data(registry: &str, data: &RegistryType) -> Result<(), RegistryError> {
	let mut serializer = McSerializer::new();
	data.mc_serialize(&mut serializer).map_err(|e| RegistryError::InvalidData(e.to_string()))?;
	let mut deserializer = McDeserializer::new(&serializer.output);
	match RegistryType::deserialize(&mut deserializer, registry.to_string()) {
		Ok(back) if back == *data && deserializer.is_at_end() => Ok(()),
		Ok(_) | Err(_) => Err(RegistryError::InvalidData(format!("the data is not a {registry} entry"))),
	}
}

/// A color as the registries write it: `#rrggbb`.
fn hex_color(rgb: u32) -> String {
	format!("#{:06x}", rgb & 0xff_ffff)
}

/// A custom biome. The colors are `0xRRGGBB`. The defaults are the colors of the plains.
#[derive(Debug, Clone, PartialEq)]
pub struct CustomBiome {
	/// The name with a namespace, for example `myplugin:glow`.
	pub name: String,
	pub temperature: f32,
	pub downfall: f32,
	pub has_precipitation: bool,
	pub sky_color: u32,
	/// The fog color. `None` uses the fog of the dimension.
	pub fog_color: Option<u32>,
	pub water_color: u32,
	/// The fog color under water. `None` uses the default.
	pub water_fog_color: Option<u32>,
	/// The grass color. `None` uses the color map of the temperature and the downfall.
	pub grass_color: Option<u32>,
	/// The leaf color. `None` uses the color map of the temperature and the downfall.
	pub foliage_color: Option<u32>,
	/// More environment attributes, for example `minecraft:visual/cloud_color`. These replace the
	/// attributes of the fields above.
	pub attributes: NbtCompound,
}

impl CustomBiome {
	pub fn new(name: impl Into<String>) -> Self {
		Self {
			name: name.into(),
			temperature: 0.8,
			downfall: 0.4,
			has_precipitation: true,
			sky_color: 0x78a7ff,
			fog_color: None,
			water_color: 0x3f76e4,
			water_fog_color: None,
			grass_color: None,
			foliage_color: None,
			attributes: NbtCompound::new_no_name(),
		}
	}

	pub fn with_sky_color(mut self, rgb: u32) -> Self {
		self.sky_color = rgb;
		self
	}

	pub fn with_fog_color(mut self, rgb: u32) -> Self {
		self.fog_color = Some(rgb);
		self
	}

	pub fn with_water_color(mut self, rgb: u32) -> Self {
		self.water_color = rgb;
		self
	}

	pub fn with_water_fog_color(mut self, rgb: u32) -> Self {
		self.water_fog_color = Some(rgb);
		self
	}

	pub fn with_grass_color(mut self, rgb: u32) -> Self {
		self.grass_color = Some(rgb);
		self
	}

	pub fn with_foliage_color(mut self, rgb: u32) -> Self {
		self.foliage_color = Some(rgb);
		self
	}

	/// The temperature and the downfall (rain). They select the grass and leaf colors that are not
	/// set, and a temperature below 0.15 gives snow.
	pub fn with_climate(mut self, temperature: f32, downfall: f32) -> Self {
		self.temperature = temperature;
		self.downfall = downfall;
		self
	}

	pub fn with_precipitation(mut self, has_precipitation: bool) -> Self {
		self.has_precipitation = has_precipitation;
		self
	}

	/// Set one environment attribute, for example `minecraft:visual/cloud_color`.
	pub fn with_attribute(mut self, name: impl Into<String>, value: impl Into<NbtTag>) -> Self {
		self.attributes.add(name, value);
		self
	}

	fn into_data(self) -> BiomeData {
		let mut attributes = NbtCompound::new_no_name();
		attributes.add("minecraft:visual/sky_color", hex_color(self.sky_color));
		if let Some(fog) = self.fog_color {
			attributes.add("minecraft:visual/fog_color", hex_color(fog));
		}
		if let Some(fog) = self.water_fog_color {
			attributes.add("minecraft:visual/water_fog_color", hex_color(fog));
		}
		for (name, value) in self.attributes.iter() {
			attributes.add(name.clone(), value.clone());
		}
		let mut effects = NbtCompound::new_no_name();
		effects.add("water_color", hex_color(self.water_color));
		if let Some(grass) = self.grass_color {
			effects.add("grass_color", hex_color(grass));
		}
		if let Some(foliage) = self.foliage_color {
			effects.add("foliage_color", hex_color(foliage));
		}
		BiomeData {
			attributes: Some(attributes),
			downfall: self.downfall,
			effects,
			has_precipitation: self.has_precipitation,
			temperature: self.temperature,
			temperature_modifier: None,
		}
	}
}

/// A custom dimension type. The defaults are the values of the overworld.
#[derive(Debug, Clone, PartialEq)]
pub struct CustomDimensionType {
	/// The name with a namespace, for example `myplugin:tall`.
	pub name: String,
	/// The lowest block Y. It is a multiple of 16, from -2032 to 2016.
	pub min_y: i32,
	/// The number of blocks from `min_y` to the top. It is a multiple of 16, from 16 to 4064.
	pub height: i32,
	/// The water level of the generators. The client does not use it.
	pub sea_level: i32,
	pub has_skylight: bool,
	/// True for a roof of bedrock (the nether): the client draws no sky and no weather.
	pub has_ceiling: bool,
	/// The light level that the client adds everywhere, from 0 to 1 (the nether: 0.1).
	pub ambient_light: f32,
	/// The coordinate scale for portals (the nether: 8).
	pub coordinate_scale: f64,
	/// The world clock of the dimension (`minecraft:overworld` or `minecraft:the_end`). `None`
	/// gives a fixed time with no day cycle, as in the nether.
	pub clock: Option<String>,
	/// The environment attributes, for example `minecraft:visual/fog_color` or
	/// `minecraft:visual/sky_color`.
	pub attributes: NbtCompound,
}

impl CustomDimensionType {
	pub fn new(name: impl Into<String>) -> Self {
		let overworld = DimensionType::OVERWORLD;
		Self {
			name: name.into(),
			min_y: overworld.min_y,
			height: overworld.height,
			sea_level: overworld.sea_level,
			has_skylight: true,
			has_ceiling: false,
			ambient_light: 0.0,
			coordinate_scale: 1.0,
			clock: Some("minecraft:overworld".to_string()),
			attributes: NbtCompound::new_no_name(),
		}
	}

	/// The lowest block Y and the number of blocks. Both are multiples of 16.
	pub fn with_height(mut self, min_y: i32, height: i32) -> Self {
		self.min_y = min_y;
		self.height = height;
		self
	}

	pub fn with_sea_level(mut self, sea_level: i32) -> Self {
		self.sea_level = sea_level;
		self
	}

	pub fn with_skylight(mut self, has_skylight: bool) -> Self {
		self.has_skylight = has_skylight;
		self
	}

	pub fn with_ceiling(mut self, has_ceiling: bool) -> Self {
		self.has_ceiling = has_ceiling;
		self
	}

	pub fn with_ambient_light(mut self, ambient_light: f32) -> Self {
		self.ambient_light = ambient_light;
		self
	}

	pub fn with_coordinate_scale(mut self, scale: f64) -> Self {
		self.coordinate_scale = scale;
		self
	}

	/// The world clock, or `None` for a fixed time.
	pub fn with_clock(mut self, clock: Option<&str>) -> Self {
		self.clock = clock.map(str::to_string);
		self
	}

	/// Set one environment attribute, for example `minecraft:visual/fog_color` with `"#ff0000"`.
	pub fn with_attribute(mut self, name: impl Into<String>, value: impl Into<NbtTag>) -> Self {
		self.attributes.add(name, value);
		self
	}

	/// The vanilla limits of the height.
	fn check(&self) -> Result<(), RegistryError> {
		if self.min_y % 16 != 0 || self.height % 16 != 0 {
			return Err(RegistryError::InvalidData(format!("min_y ({}) and height ({}) must be multiples of 16", self.min_y, self.height)));
		}
		if !(-2032..=2016).contains(&self.min_y) || !(16..=4064).contains(&self.height) || self.min_y + self.height > 2032 {
			return Err(RegistryError::InvalidData(format!("min_y {} and height {} are out of the vanilla limits", self.min_y, self.height)));
		}
		if !(0.0..=1.0).contains(&self.ambient_light) {
			return Err(RegistryError::InvalidData(format!("ambient_light must be from 0 to 1, not {}", self.ambient_light)));
		}
		if let Some(clock) = &self.clock
			&& vanilla_entries("minecraft:world_clock").is_none_or(|clocks| !clocks.contains(&clock.as_str()))
		{
			return Err(RegistryError::InvalidData(format!("{clock} is not a world clock")));
		}
		Ok(())
	}

	fn data(&self) -> DimensionTypeData {
		let fixed = self.clock.is_none();
		DimensionTypeData {
			ambient_light: self.ambient_light,
			attributes: self.attributes.clone(),
			cardinal_light: None,
			coordinate_scale: self.coordinate_scale,
			default_clock: self.clock.clone(),
			has_ceiling: self.has_ceiling as i8,
			has_ender_dragon_fight: 0,
			has_fixed_time: fixed.then_some(1),
			has_skylight: self.has_skylight as i8,
			height: self.height,
			infiniburn: "#minecraft:infiniburn_overworld".to_string(),
			logical_height: self.height,
			min_y: self.min_y,
			monster_spawn_block_light_limit: 0,
			monster_spawn_light_level: MonsterSpawnLightLevel::Level(0),
			skybox: None,
			timelines: if fixed { "#minecraft:in_nether" } else { "#minecraft:in_overworld" }.to_string(),
		}
	}
}

/// A custom chat type: the translation keys (or plain text with `%s`) and the parameters of the
/// chat line and of its narration.
#[derive(Debug, Clone, PartialEq)]
pub struct CustomChatType {
	pub name: String,
	/// The translation key or format of the chat line, for example `chat.type.text` or
	/// `[%s] %s`.
	pub chat: String,
	/// The parameters: `sender`, `target` and `content`, in the order of the `%s` values.
	pub parameters: Vec<String>,
	/// The translation key or format of the narration.
	pub narration: String,
	/// The style of the chat line, for example a color.
	pub style: Option<TextComponent>,
}

impl CustomChatType {
	/// A chat type with the vanilla parameters `sender` and `content`.
	pub fn new(name: impl Into<String>, chat: impl Into<String>) -> Self {
		Self {
			name: name.into(),
			chat: chat.into(),
			parameters: vec!["sender".to_string(), "content".to_string()],
			narration: "chat.type.text.narrate".to_string(),
			style: None,
		}
	}

	pub fn with_parameters<S: Into<String>>(mut self, parameters: impl IntoIterator<Item = S>) -> Self {
		self.parameters = parameters.into_iter().map(Into::into).collect();
		self
	}

	pub fn with_narration(mut self, narration: impl Into<String>) -> Self {
		self.narration = narration.into();
		self
	}

	/// The style (color, bold, italic) of the chat line. Only the style of the component is
	/// used, not its text.
	pub fn with_style(mut self, style: TextComponent) -> Self {
		self.style = Some(style);
		self
	}

	fn into_data(self) -> ChatTypeData {
		let part = |key: String, style: Option<TextComponent>| {
			let mut c = NbtCompound::new_no_name();
			c.add("translation_key", key);
			c.add("parameters", self.parameters.iter().cloned().map(NbtTag::String).collect::<Vec<_>>());
			if let Some(NbtTag::Compound(mut style)) = style.map(NbtTag::from) {
				style.remove("text");
				style.remove("type");
				if !style.is_empty() {
					style.root_name = None;
					c.add("style", style);
				}
			}
			c
		};
		ChatTypeData {
			chat: part(self.chat.clone(), self.style.clone()),
			narration: part(self.narration.clone(), None),
		}
	}
}

/// A custom painting variant.
#[derive(Debug, Clone, PartialEq)]
pub struct CustomPaintingVariant {
	pub name: String,
	/// The texture: `<namespace>:<path>` is `assets/<namespace>/textures/painting/<path>.png` in a
	/// resource pack.
	pub asset_id: String,
	/// The size in blocks, from 1 to 16.
	pub width: i32,
	pub height: i32,
	/// The title: a translation key. A client with no text for the key shows the key itself.
	pub title: String,
	/// The author: a translation key.
	pub author: Option<String>,
}

impl CustomPaintingVariant {
	pub fn new(name: impl Into<String>, asset_id: impl Into<String>, width: i32, height: i32) -> Self {
		let name = name.into();
		Self {
			title: name.clone(),
			name,
			asset_id: asset_id.into(),
			width,
			height,
			author: None,
		}
	}

	pub fn with_title(mut self, title: impl Into<String>) -> Self {
		self.title = title.into();
		self
	}

	pub fn with_author(mut self, author: impl Into<String>) -> Self {
		self.author = Some(author.into());
		self
	}

	fn into_data(self) -> PaintingVariantData {
		PaintingVariantData {
			asset_id: self.asset_id,
			author: self.author.map(|translate| NbtTranslateColor {
				translate,
				color: Some("gray".to_string()),
			}),
			height: self.height,
			title: NbtTranslateColor {
				translate: self.title,
				color: Some("yellow".to_string()),
			},
			width: self.width,
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn custom_ids_follow_the_vanilla_entries() {
		let registries = Registries::default();
		let vanilla = vanilla_entries(names::BIOME).unwrap().len() as i32;
		let glow = registries.register_biome(CustomBiome::new("test:glow").with_sky_color(0xff00ff)).unwrap();
		let dark = registries.register_biome(CustomBiome::new("test:dark")).unwrap();
		assert_eq!(glow, vanilla);
		assert_eq!(dark, vanilla + 1);
		assert_eq!(registries.biome_id("test:dark"), Some(dark));
		assert_eq!(registries.biome_id("plains"), registries.id(names::BIOME, "minecraft:plains"));
		assert_eq!(registries.name(names::BIOME, glow).as_deref(), Some("test:glow"));
		assert_eq!(registries.len(names::BIOME), vanilla as usize + 2);
		// Another registry has its own numbers.
		let chat = registries.register_chat_type(CustomChatType::new("test:shout", "%s shouts %s")).unwrap();
		assert_eq!(chat, vanilla_entries(names::CHAT_TYPE).unwrap().len() as i32);
		assert_eq!(registries.registry_entries().len(), 3);
	}

	#[test]
	fn refuses_bad_names_duplicates_wrong_data_and_late_entries() {
		let registries = Registries::default();
		assert_eq!(registries.register_biome(CustomBiome::new("glow")), Err(RegistryError::InvalidName("glow".into())));
		assert_eq!(registries.register_biome(CustomBiome::new("minecraft:plains")), Err(RegistryError::Duplicate("minecraft:plains".into())));
		registries.register_biome(CustomBiome::new("test:a")).unwrap();
		assert_eq!(registries.register_biome(CustomBiome::new("test:a")), Err(RegistryError::Duplicate("test:a".into())));
		assert!(matches!(registries.register(names::BIOME, "test:b", RegistryType::TrimPattern(TrimPattern::new("a".into(), 0, NbtTranslateColor { color: None, translate: "x".into() }))), Err(RegistryError::InvalidData(_))));
		assert!(matches!(registries.register(names::DAMAGE_TYPE, "test:c", RegistryType::Biome(BiomeData::default())), Err(RegistryError::UnknownRegistry(_))));
		assert!(matches!(registries.register("minecraft:nothing", "test:c", RegistryType::Biome(BiomeData::default())), Err(RegistryError::UnknownRegistry(_))));
		registries.freeze();
		assert_eq!(registries.register_biome(CustomBiome::new("test:late")), Err(RegistryError::Frozen));

		let many = Registries::default();
		let free = MAX_BIOMES - vanilla_entries(names::BIOME).unwrap().len();
		for i in 0..free {
			many.register_biome(CustomBiome::new(format!("test:b{i}"))).unwrap();
		}
		assert!(matches!(many.register_biome(CustomBiome::new("test:over")), Err(RegistryError::InvalidData(_))));
	}

	#[test]
	fn biome_data_has_the_colors() {
		let data = CustomBiome::new("test:glow").with_sky_color(0xff66cc).with_fog_color(0x102030).with_grass_color(0x00ff00).into_data();
		let attributes = data.attributes.unwrap();
		assert_eq!(attributes.get("minecraft:visual/sky_color"), Some(&NbtTag::String("#ff66cc".into())));
		assert_eq!(attributes.get("minecraft:visual/fog_color"), Some(&NbtTag::String("#102030".into())));
		assert_eq!(data.effects.get("grass_color"), Some(&NbtTag::String("#00ff00".into())));
		assert_eq!(data.effects.get("water_color"), Some(&NbtTag::String("#3f76e4".into())));
	}

	#[test]
	fn custom_dimension_types_have_their_own_id_and_height() {
		let registries = Registries::default();
		let tall = registries.register_dimension_type(CustomDimensionType::new("test:tall").with_height(-128, 512)).unwrap();
		assert_eq!(tall.registry_id(), vanilla_entries(names::DIMENSION_TYPE).unwrap().len() as i32);
		assert_eq!((tall.min_y, tall.height), (-128, 512));
		assert_eq!(tall.clock_id(), DimensionType::OVERWORLD.clock_id());
		let fixed = registries.register_dimension_type(CustomDimensionType::new("test:void").with_clock(None)).unwrap();
		assert_eq!(fixed.clock_id(), None);
		assert!(matches!(registries.register_dimension_type(CustomDimensionType::new("test:bad").with_height(-60, 384)), Err(RegistryError::InvalidData(_))));
		assert!(matches!(registries.register_dimension_type(CustomDimensionType::new("test:bad").with_clock(Some("minecraft:nope"))), Err(RegistryError::InvalidData(_))));
	}

	#[test]
	fn vanilla_data_must_be_the_vanilla_entries_in_order() {
		use sandstone::protocol::game::info::registry::WorldClock;
		let registries = Registries::default();
		let clocks = |names: &[&str]| names.iter().map(|n| (n.to_string(), RegistryType::WorldClock(WorldClock::new()))).collect::<Vec<_>>();
		let vanilla = vanilla_entries("minecraft:world_clock").unwrap();
		assert_eq!(vanilla, ["minecraft:overworld", "minecraft:the_end"]);
		// The wrong order, a missing entry, and data of another registry are refused.
		assert!(matches!(registries.set_vanilla_data("minecraft:world_clock", clocks(&["minecraft:the_end", "minecraft:overworld"])), Err(RegistryError::InvalidData(_))));
		assert!(matches!(registries.set_vanilla_data("minecraft:world_clock", clocks(&["minecraft:overworld"])), Err(RegistryError::InvalidData(_))));
		let wrong = vec![("minecraft:overworld".to_string(), RegistryType::Biome(BiomeData::default())), ("minecraft:the_end".to_string(), RegistryType::Biome(BiomeData::default()))];
		assert!(matches!(registries.set_vanilla_data("minecraft:world_clock", wrong), Err(RegistryError::InvalidData(_))));
		assert!(matches!(registries.set_vanilla_data("minecraft:nothing", vec![]), Err(RegistryError::UnknownRegistry(_))));

		registries.set_vanilla_data("minecraft:world_clock", clocks(vanilla)).unwrap();
		// One registry is not enough: a client without the core pack needs all of them.
		assert!(!registries.has_vanilla_data());
		assert!(registries.full_registry_packets(&[]).is_none());
		registries.freeze();
		assert_eq!(registries.set_vanilla_data("minecraft:world_clock", clocks(vanilla)), Err(RegistryError::Frozen));
	}

	#[test]
	fn vanilla_tags_packet_has_every_vanilla_tag() {
		let Packet::UpdateTags(packet) = vanilla_tags_packet() else { panic!("not Update Tags") };
		let sent: usize = packet.tags.slice().iter().map(|m| m.value.slice().len()).sum();
		let vanilla: usize = VANILLA_TAGS.iter().map(|(_, tags)| tags.len()).sum();
		assert_eq!(sent, vanilla);
	}

	#[test]
	fn biome_names_follow_the_protocol_ids() {
		let registries = Registries::default();
		let glow = registries.register_biome(CustomBiome::new("test:glow")).unwrap();
		let names = registries.biome_names();
		assert_eq!(names.len(), registries.len(names::BIOME));
		assert_eq!(names[glow as usize], "test:glow");
		assert_eq!(registries.biome_name(glow).as_deref(), Some("test:glow"));
		assert_eq!(names[registries.biome_id("plains").unwrap() as usize], "minecraft:plains");
	}

	#[test]
	fn painting_size_is_checked() {
		let registries = Registries::default();
		assert!(registries.register_painting_variant(CustomPaintingVariant::new("test:big", "test:big", 2, 3)).is_ok());
		assert!(matches!(registries.register_painting_variant(CustomPaintingVariant::new("test:huge", "test:huge", 17, 1)), Err(RegistryError::InvalidData(_))));
	}
}

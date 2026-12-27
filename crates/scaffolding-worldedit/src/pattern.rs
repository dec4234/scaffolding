//! Patterns (the blocks that an edit puts) and masks (the blocks that an edit changes).

use scaffolding_core::instance::block::{block_by_name, block_info, is_air, parse_state, property};
use scaffolding_core::sandstone::protocol::game::world::block_physics::collision_shape;
use scaffolding_core::sandstone::protocol::game::world::block_state_table::BLOCKS;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// The names of all blocks, with no `minecraft:` namespace, for the suggestions.
pub fn block_names() -> impl Iterator<Item = &'static str> {
	static NAMES: LazyLock<Vec<&'static str>> = LazyLock::new(|| BLOCKS.iter().map(|b| b.name.strip_prefix("minecraft:").unwrap_or(b.name)).collect());
	NAMES.iter().copied()
}

/// A small random number generator (xorshift64*). Patterns and the generation commands do not
/// need a strong generator.
#[derive(Debug, Clone)]
pub struct Rng(u64);

impl Rng {
	/// A generator with a new seed from the clock.
	pub fn new() -> Self {
		static COUNTER: AtomicU64 = AtomicU64::new(0x9E37_79B9_7F4A_7C15);
		let time = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos() as u64);
		Self::with_seed(time ^ COUNTER.fetch_add(0x9E37_79B9_7F4A_7C15, Ordering::Relaxed))
	}

	pub fn with_seed(seed: u64) -> Self {
		Self(seed | 1)
	}

	pub fn next_u64(&mut self) -> u64 {
		self.0 ^= self.0 >> 12;
		self.0 ^= self.0 << 25;
		self.0 ^= self.0 >> 27;
		self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
	}

	/// A number from 0 (included) to 1 (not included).
	pub fn next_f64(&mut self) -> f64 {
		(self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
	}

	/// A number from 0 to `n - 1`. Returns 0 if `n` is 0.
	pub fn below(&mut self, n: u32) -> u32 {
		if n == 0 {
			0
		} else {
			(self.next_u64() % n as u64) as u32
		}
	}
}

impl Default for Rng {
	fn default() -> Self {
		Self::new()
	}
}

/// Split a comma list, but not at the commas in the `[...]` of a block state.
fn split_list(text: &str) -> Vec<&str> {
	let mut parts = Vec::new();
	let (mut depth, mut start) = (0i32, 0);
	for (i, c) in text.char_indices() {
		match c {
			'[' => depth += 1,
			']' => depth -= 1,
			',' if depth == 0 => {
				parts.push(&text[start..i]);
				start = i + 1;
			}
			_ => {}
		}
	}
	parts.push(&text[start..]);
	parts.into_iter().map(str::trim).filter(|p| !p.is_empty()).collect()
}

/// The blocks that an edit puts: one block state, or a random choice with weights, for example
/// `stone`, `oak_stairs[facing=east]` or `50%stone,30%dirt,20%gravel`. The word `hand` is the
/// block of the item in the main hand.
#[derive(Debug, Clone, PartialEq)]
pub enum Pattern {
	Single(i32),
	/// The states with their cumulative weights. The last weight is the total.
	Random(Vec<(f64, i32)>),
}

impl Pattern {
	/// Read a pattern. `hand` is the block of the item in the main hand, for the word `hand`.
	pub fn parse(text: &str, hand: Option<i32>) -> Result<Self, String> {
		let entries = split_list(text);
		if entries.is_empty() {
			return Err("Specify a pattern, for example stone or 50%stone,50%dirt".into());
		}
		let mut choices = Vec::new();
		let mut total = 0.0;
		for entry in &entries {
			let (weight, block) = match entry.split_once('%') {
				Some((weight, block)) => (
					weight
						.trim()
						.parse::<f64>()
						.ok()
						.filter(|w| w.is_finite() && *w > 0.0)
						.ok_or_else(|| format!("Invalid weight in {entry}"))?,
					block.trim(),
				),
				None => (1.0, *entry),
			};
			total += weight;
			choices.push((total, parse_block(block, hand)?));
		}
		Ok(match choices[..] {
			[(_, state)] => Pattern::Single(state),
			_ => Pattern::Random(choices),
		})
	}

	/// One state of the pattern.
	pub fn next(&self, rng: &mut Rng) -> i32 {
		match self {
			Pattern::Single(state) => *state,
			Pattern::Random(choices) => {
				let total = choices.last().map_or(0.0, |c| c.0);
				let pick = rng.next_f64() * total;
				choices.iter().find(|(weight, _)| pick < *weight).or(choices.last()).map_or(0, |c| c.1)
			}
		}
	}
}

impl From<i32> for Pattern {
	fn from(state: i32) -> Self {
		Pattern::Single(state)
	}
}

/// One block of a pattern: a state string or `hand`.
fn parse_block(text: &str, hand: Option<i32>) -> Result<i32, String> {
	if text.eq_ignore_ascii_case("hand") {
		return hand.ok_or_else(|| "You do not hold a block in your main hand".to_string());
	}
	parse_state(text).ok_or_else(|| format!("Unknown block: {text}"))
}

/// True if the block stops a player (it has a collision box).
pub fn is_solid(state: i32) -> bool {
	collision_shape(state).is_some_and(|shape| !shape.is_empty())
}

#[derive(Debug, Clone, PartialEq)]
enum MaskEntry {
	/// A block, with the properties that must match. Other properties can have any value.
	Block { first_id: i32, properties: Vec<(String, String)> },
	/// All blocks that are not air.
	Existing,
	/// All blocks with a collision box.
	Solid,
}

impl MaskEntry {
	fn test(&self, state: i32) -> bool {
		match self {
			MaskEntry::Block {
				first_id,
				properties,
			} => block_info(state).is_some_and(|b| b.first_id == *first_id) && properties.iter().all(|(k, v)| property(state, k) == Some(v.as_str())),
			MaskEntry::Existing => !is_air(state),
			MaskEntry::Solid => is_solid(state),
		}
	}
}

/// The blocks that an edit can change, for example `stone,dirt`, `oak_stairs[half=top]`,
/// `#existing`, `#solid`, or `!air`. A block with no properties matches all of its states. An
/// entry with `!` matches the blocks that the rest of the entry does not match. A block matches
/// the mask if it matches one entry.
#[derive(Debug, Clone, PartialEq)]
pub struct Mask {
	entries: Vec<(bool, MaskEntry)>,
}

impl Mask {
	/// Read a mask. `hand` is the block of the item in the main hand, for the word `hand`.
	pub fn parse(text: &str, hand: Option<i32>) -> Result<Self, String> {
		let mut entries = Vec::new();
		for entry in split_list(text) {
			let (negated, rest) = match entry.strip_prefix('!') {
				Some(rest) => (true, rest.trim()),
				None => (false, entry),
			};
			let parsed = match rest.to_ascii_lowercase().as_str() {
				"#existing" => MaskEntry::Existing,
				"#solid" => MaskEntry::Solid,
				"hand" => {
					let state = hand.ok_or("You do not hold a block in your main hand")?;
					let first_id = block_info(state).map_or(state, |b| b.first_id);
					MaskEntry::Block {
						first_id,
						properties: Vec::new(),
					}
				}
				_ => parse_mask_block(rest)?,
			};
			entries.push((negated, parsed));
		}
		if entries.is_empty() {
			return Err("Specify a mask, for example stone,dirt or #existing".into());
		}
		Ok(Self {
			entries,
		})
	}

	/// A mask that matches one block, with all of its states.
	pub fn block(state: i32) -> Self {
		let first_id = block_info(state).map_or(state, |b| b.first_id);
		Self {
			entries: vec![(
				false,
				MaskEntry::Block {
					first_id,
					properties: Vec::new(),
				},
			)],
		}
	}

	pub fn test(&self, state: i32) -> bool {
		self.entries.iter().any(|(negated, entry)| entry.test(state) != *negated)
	}
}

fn parse_mask_block(text: &str) -> Result<MaskEntry, String> {
	let (name, props) = match text.split_once('[') {
		Some((name, rest)) => (name.trim(), Some(rest.strip_suffix(']').ok_or_else(|| format!("Invalid block: {text}"))?)),
		None => (text, None),
	};
	let block = block_by_name(name).ok_or_else(|| format!("Unknown block: {name}"))?;
	let mut properties = Vec::new();
	for pair in props.into_iter().flat_map(|p| p.split(',')).filter(|p| !p.trim().is_empty()) {
		let (key, value) = pair.split_once('=').ok_or_else(|| format!("Invalid property: {pair}"))?;
		let (key, value) = (key.trim(), value.trim());
		let known = block.properties.iter().any(|(k, values)| *k == key && values.contains(&value));
		if !known {
			return Err(format!("{name} has no property {key}={value}"));
		}
		properties.push((key.to_string(), value.to_string()));
	}
	Ok(MaskEntry::Block {
		first_id: block.first_id,
		properties,
	})
}

#[cfg(test)]
mod tests {
	use super::*;
	use scaffolding_core::instance::block::default_state;

	#[test]
	fn patterns() {
		let stone = default_state("stone").unwrap();
		assert_eq!(Pattern::parse("stone", None).unwrap(), Pattern::Single(stone));
		assert_eq!(Pattern::parse("minecraft:stone", None).unwrap(), Pattern::Single(stone));
		assert_eq!(Pattern::parse("hand", Some(stone)).unwrap(), Pattern::Single(stone));
		assert!(Pattern::parse("hand", None).is_err());
		assert!(Pattern::parse("nonsense_block", None).is_err());
		let stairs = Pattern::parse("oak_stairs[facing=east,half=top]", None).unwrap();
		let Pattern::Single(state) = stairs else { panic!("one block") };
		assert_eq!(property(state, "facing"), Some("east"));

		let random = Pattern::parse("50%stone,50%dirt", None).unwrap();
		let dirt = default_state("dirt").unwrap();
		let mut rng = Rng::with_seed(7);
		let picks: Vec<i32> = (0..200).map(|_| random.next(&mut rng)).collect();
		assert!(picks.contains(&stone) && picks.contains(&dirt));
		assert!(picks.iter().all(|s| *s == stone || *s == dirt));
		assert!(Pattern::parse("0%stone", None).is_err());
	}

	#[test]
	fn masks() {
		let stone = default_state("stone").unwrap();
		let air = default_state("air").unwrap();
		let top = parse_state("oak_slab[type=top]").unwrap();
		let bottom = parse_state("oak_slab[type=bottom]").unwrap();
		assert!(Mask::parse("stone,dirt", None).unwrap().test(stone));
		assert!(!Mask::parse("dirt", None).unwrap().test(stone));
		assert!(Mask::parse("!air", None).unwrap().test(stone));
		assert!(!Mask::parse("!air", None).unwrap().test(air));
		assert!(Mask::parse("#existing", None).unwrap().test(stone));
		assert!(!Mask::parse("#solid", None).unwrap().test(air));
		let slab = Mask::parse("oak_slab[type=top]", None).unwrap();
		assert!(slab.test(top) && !slab.test(bottom));
		assert!(Mask::parse("oak_slab", None).unwrap().test(bottom));
		assert!(Mask::parse("oak_slab[type=sideways]", None).is_err());
	}
}

//! The vanilla recipes of the server jar (see `data`): crafting (shaped, shapeless and
//! transmute), cooking (smelting, blasting, smoking and campfire cooking), stonecutting and
//! smithing (the netherite upgrade).
//!
//! `recipes()` reads them once. `VanillaCrafter` is the `Crafter` of the crafting grids.
//!
//! Not known: the special crafting recipes (armor dye, banner and book copies, fireworks, map
//! extension, item repair, shield and pot decoration), the recipes whose result has components
//! (suspicious stew), the brewing recipes and the armor trims.

use scaffolding_core::inventory::{Craft, Crafter};
use scaffolding_core::item::item_id;
use scaffolding_core::tags::item_tag;
use scaffolding_core::ItemStack;
use serde_json::Value;
use std::sync::OnceLock;

/// The items that one slot of a recipe takes (an item, a tag, or a list of these), as item IDs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ingredient(pub Vec<i32>);

impl Ingredient {
	/// Read `"minecraft:stick"`, `"#minecraft:planks"` or a list of these.
	pub fn parse(value: &Value) -> Option<Self> {
		let mut items = Vec::new();
		let mut add = |s: &str| -> Option<()> {
			if s.starts_with('#') {
				let mut tag: Vec<i32> = item_tag(s)?.iter().copied().collect();
				tag.sort_unstable();
				items.extend(tag);
			} else {
				items.push(item_id(s)?);
			}
			Some(())
		};
		match value {
			Value::String(s) => add(s)?,
			Value::Array(list) => {
				for v in list {
					add(v.as_str()?)?;
				}
			}
			_ => return None,
		}
		(!items.is_empty()).then_some(Self(items))
	}

	pub fn test(&self, stack: &ItemStack) -> bool {
		self.0.contains(&stack.item())
	}
}

/// A result: an item and a count.
fn result(value: &Value) -> Option<ItemStack> {
	if value.get("components").is_some() {
		return None;
	}
	let id = value.get("id").and_then(Value::as_str)?;
	let count = value.get("count").and_then(Value::as_i64).unwrap_or(1) as i32;
	ItemStack::of(id).map(|s| s.with_count(count.max(1)))
}

#[derive(Debug, Clone)]
pub struct Shaped {
	pub id: String,
	pub width: usize,
	pub height: usize,
	/// Row by row; `None` is an empty slot.
	pub cells: Vec<Option<Ingredient>>,
	pub result: ItemStack,
}

#[derive(Debug, Clone)]
pub struct Shapeless {
	pub id: String,
	pub ingredients: Vec<Ingredient>,
	pub result: ItemStack,
}

/// An item that becomes another item and keeps its components (a dyed shulker box or bundle).
#[derive(Debug, Clone)]
pub struct Transmute {
	pub id: String,
	pub input: Ingredient,
	pub material: Ingredient,
	pub material_count: (usize, usize),
	pub result: ItemStack,
	pub add_material_count: bool,
}

/// The kind of a cooking recipe: the block that uses it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CookingKind {
	Smelting,
	Blasting,
	Smoking,
	Campfire,
}

#[derive(Debug, Clone)]
pub struct Cooking {
	pub id: String,
	pub kind: CookingKind,
	pub ingredient: Ingredient,
	pub result: ItemStack,
	/// The cook time in ticks, at the normal speed (blast furnaces and smokers cook two times
	/// faster).
	pub time: i32,
	pub experience: f32,
}

#[derive(Debug, Clone)]
pub struct Stonecutting {
	pub id: String,
	pub ingredient: Ingredient,
	pub result: ItemStack,
}

#[derive(Debug, Clone)]
pub struct SmithingTransform {
	pub id: String,
	pub template: Ingredient,
	pub base: Ingredient,
	pub addition: Ingredient,
	pub result: ItemStack,
}

/// All known recipes, sorted by ID.
#[derive(Debug, Default)]
pub struct Recipes {
	pub shaped: Vec<Shaped>,
	pub shapeless: Vec<Shapeless>,
	pub transmute: Vec<Transmute>,
	pub cooking: Vec<Cooking>,
	/// In the order of the list that the clients get (by result name, then ID).
	pub stonecutting: Vec<Stonecutting>,
	pub smithing: Vec<SmithingTransform>,
}

impl Recipes {
	/// Read the recipes from JSON files: (ID, JSON). A recipe that cannot be read is skipped.
	pub fn parse<'a>(files: impl Iterator<Item = (&'a str, &'a str)>) -> Self {
		let mut files: Vec<(&str, &str)> = files.collect();
		files.sort_unstable();
		let mut out = Self::default();
		for (id, json) in files {
			let Ok(value) = serde_json::from_str::<Value>(json) else { continue };
			let id = format!("minecraft:{}", id.trim_start_matches("recipe/"));
			out.add(id, &value);
		}
		out.stonecutting.sort_by(|a, b| a.result.name().cmp(b.result.name()).then_with(|| a.id.cmp(&b.id)));
		out
	}

	fn add(&mut self, id: String, v: &Value) -> Option<()> {
		let kind = v.get("type")?.as_str()?.trim_start_matches("minecraft:");
		let ingredient = |key: &str| v.get(key).and_then(Ingredient::parse);
		match kind {
			"crafting_shaped" => {
				let rows: Vec<&str> = v.get("pattern")?.as_array()?.iter().filter_map(Value::as_str).collect();
				let key = v.get("key")?.as_object()?;
				let (width, height, cells) = shrink_pattern(&rows, |c| key.get(&c.to_string()).and_then(Ingredient::parse))?;
				self.shaped.push(Shaped {
					id,
					width,
					height,
					cells,
					result: result(v.get("result")?)?,
				});
			}
			"crafting_shapeless" => {
				let ingredients = v.get("ingredients")?.as_array()?.iter().map(Ingredient::parse).collect::<Option<Vec<_>>>()?;
				self.shapeless.push(Shapeless {
					id,
					ingredients,
					result: result(v.get("result")?)?,
				});
			}
			"crafting_transmute" => {
				let count = match v.get("material_count") {
					Some(Value::Number(n)) => {
						let n = n.as_u64().unwrap_or(1) as usize;
						(n, n)
					}
					Some(Value::Object(range)) => (
						range.get("min").and_then(Value::as_u64).unwrap_or(1) as usize,
						range.get("max").and_then(Value::as_u64).unwrap_or(8) as usize,
					),
					_ => (1, 1),
				};
				self.transmute.push(Transmute {
					id,
					input: ingredient("input")?,
					material: ingredient("material")?,
					material_count: count,
					result: result(v.get("result")?)?,
					add_material_count: v.get("add_material_count").and_then(Value::as_bool).unwrap_or(false),
				});
			}
			"smelting" | "blasting" | "smoking" | "campfire_cooking" => {
				let kind = match kind {
					"smelting" => CookingKind::Smelting,
					"blasting" => CookingKind::Blasting,
					"smoking" => CookingKind::Smoking,
					_ => CookingKind::Campfire,
				};
				self.cooking.push(Cooking {
					id,
					kind,
					ingredient: ingredient("ingredient")?,
					result: result(v.get("result")?)?,
					time: v.get("cookingtime").and_then(Value::as_i64).unwrap_or(200) as i32,
					experience: v.get("experience").and_then(Value::as_f64).unwrap_or(0.0) as f32,
				});
			}
			"stonecutting" => self.stonecutting.push(Stonecutting {
				id,
				ingredient: ingredient("ingredient")?,
				result: result(v.get("result")?)?,
			}),
			"smithing_transform" => self.smithing.push(SmithingTransform {
				id,
				template: ingredient("template")?,
				base: ingredient("base")?,
				addition: ingredient("addition")?,
				result: result(v.get("result")?)?,
			}),
			_ => return None,
		}
		Some(())
	}

	/// The craft of a grid of `width` x `width` slots.
	pub fn craft(&self, grid: &[Option<ItemStack>], width: usize) -> Option<Craft> {
		let result = self.match_grid(grid, width)?;
		let remainders = grid.iter().map(|s| s.as_ref().and_then(remainder)).collect::<Vec<_>>();
		let remainders = if remainders.iter().any(Option::is_some) {
			remainders
		} else {
			Vec::new()
		};
		Some(Craft {
			result,
			remainders,
		})
	}

	fn match_grid(&self, grid: &[Option<ItemStack>], width: usize) -> Option<ItemStack> {
		let height = grid.len() / width.max(1);
		// The smallest box with all items.
		let filled: Vec<(usize, usize)> = (0..grid.len()).filter(|i| grid[*i].is_some()).map(|i| (i % width, i / width)).collect();
		let (min_x, max_x) = (filled.iter().map(|p| p.0).min()?, filled.iter().map(|p| p.0).max()?);
		let (min_y, max_y) = (filled.iter().map(|p| p.1).min()?, filled.iter().map(|p| p.1).max()?);
		let (w, h) = (max_x - min_x + 1, max_y - min_y + 1);
		let at = |x: usize, y: usize| grid.get((min_y + y) * width + min_x + x).and_then(Option::as_ref);
		for recipe in &self.shaped {
			if recipe.width != w || recipe.height != h || recipe.width > width || recipe.height > height {
				continue;
			}
			let fits = |mirror: bool| {
				(0..h).all(|y| {
					(0..w).all(|x| {
						let cell = &recipe.cells[y * w + if mirror { w - 1 - x } else { x }];
						match (cell, at(x, y)) {
							(None, None) => true,
							(Some(i), Some(s)) => i.test(s),
							_ => false,
						}
					})
				})
			};
			if fits(false) || fits(true) {
				return Some(recipe.result.clone());
			}
		}
		let items: Vec<&ItemStack> = grid.iter().flatten().collect();
		for recipe in &self.shapeless {
			if recipe.ingredients.len() == items.len() && assign(&recipe.ingredients, &items) {
				return Some(recipe.result.clone());
			}
		}
		for recipe in &self.transmute {
			let inputs: Vec<&&ItemStack> = items.iter().filter(|s| recipe.input.test(s)).collect();
			let materials = items.iter().filter(|s| recipe.material.test(s) && !recipe.input.test(s)).count();
			if inputs.len() != 1 || inputs.len() + materials != items.len() || materials < recipe.material_count.0 || materials > recipe.material_count.1 {
				continue;
			}
			let input = inputs[0];
			if input.item() == recipe.result.item() {
				continue;
			}
			let mut out = recipe.result.clone();
			for component in input.components() {
				out.set_component(component.clone());
			}
			if recipe.add_material_count {
				out.set_count(out.count() + materials as i32);
			}
			return Some(out);
		}
		None
	}

	/// The cooking recipe of an input for a kind of block.
	pub fn cooking_for(&self, kind: CookingKind, input: &ItemStack) -> Option<&Cooking> {
		self.cooking.iter().find(|r| r.kind == kind && r.ingredient.test(input))
	}

	/// The stonecutter recipes of an input, in the order of the client list.
	pub fn stonecutting_for<'a>(&'a self, input: &'a ItemStack) -> impl Iterator<Item = &'a Stonecutting> + 'a {
		self.stonecutting.iter().filter(move |r| r.ingredient.test(input))
	}

	/// The smithing recipe of a template, a base and an addition.
	pub fn smithing_for(&self, template: &ItemStack, base: &ItemStack, addition: &ItemStack) -> Option<&SmithingTransform> {
		self.smithing.iter().find(|r| r.template.test(template) && r.base.test(base) && r.addition.test(addition))
	}
}

/// The pattern without its empty rows and columns (vanilla `ShapedRecipePattern.shrink`), as
/// (width, height, cells).
fn shrink_pattern(rows: &[&str], cell: impl Fn(char) -> Option<Ingredient>) -> Option<(usize, usize, Vec<Option<Ingredient>>)> {
	let chars: Vec<Vec<char>> = rows.iter().map(|r| r.chars().collect()).collect();
	let full_width = chars.iter().map(Vec::len).max()?;
	let empty_col = |x: usize| chars.iter().all(|r| r.get(x).is_none_or(|c| *c == ' '));
	let empty_row = |y: usize| chars[y].iter().all(|c| *c == ' ');
	let x0 = (0..full_width).find(|x| !empty_col(*x))?;
	let x1 = (0..full_width).rev().find(|x| !empty_col(*x))?;
	let y0 = (0..chars.len()).find(|y| !empty_row(*y))?;
	let y1 = (0..chars.len()).rev().find(|y| !empty_row(*y))?;
	let mut cells = Vec::new();
	for row in &chars[y0..=y1] {
		for x in x0..=x1 {
			match row.get(x).copied().unwrap_or(' ') {
				' ' => cells.push(None),
				c => cells.push(Some(cell(c)?)),
			}
		}
	}
	Some((x1 - x0 + 1, y1 - y0 + 1, cells))
}

/// True if each ingredient gets a different item (a small backtracking search, like vanilla
/// `StackedContents`).
fn assign(ingredients: &[Ingredient], items: &[&ItemStack]) -> bool {
	fn go(ingredients: &[Ingredient], items: &[&ItemStack], used: &mut [bool]) -> bool {
		let Some((first, rest)) = ingredients.split_first() else { return true };
		for (i, item) in items.iter().enumerate() {
			if !used[i] && first.test(item) {
				used[i] = true;
				if go(rest, items, used) {
					return true;
				}
				used[i] = false;
			}
		}
		false
	}
	go(ingredients, items, &mut vec![false; items.len()])
}

/// The item that stays in the grid after a craft (vanilla `craftingRemainder`).
pub fn remainder(stack: &ItemStack) -> Option<ItemStack> {
	match stack.name().trim_start_matches("minecraft:") {
		"milk_bucket" | "water_bucket" | "lava_bucket" | "powder_snow_bucket" => ItemStack::of("bucket"),
		"honey_bottle" | "dragon_breath" => ItemStack::of("glass_bottle"),
		_ => None,
	}
}

/// The vanilla recipes, read once from the data of the jar. Empty without the vanilla data.
pub fn recipes() -> &'static Recipes {
	static RECIPES: OnceLock<Recipes> = OnceLock::new();
	RECIPES.get_or_init(|| Recipes::parse(crate::data::in_folder("recipe/")))
}

/// The `Crafter` with the vanilla recipes.
pub struct VanillaCrafter;

impl Crafter for VanillaCrafter {
	fn craft(&self, grid: &[Option<ItemStack>], width: usize) -> Option<Craft> {
		recipes().craft(grid, width)
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn item(name: &str) -> Option<ItemStack> {
		ItemStack::of(name)
	}

	fn craft(grid: Vec<Option<ItemStack>>, width: usize) -> Option<(String, i32)> {
		recipes().craft(&grid, width).map(|c| (c.result.name().trim_start_matches("minecraft:").to_string(), c.result.count()))
	}

	#[test]
	fn vanilla_crafting_recipes_match() {
		if !crate::data::is_available() {
			return;
		}
		// Shapeless: a log in any slot gives 4 planks.
		assert_eq!(craft(vec![None, None, None, item("oak_log")], 2), Some(("oak_planks".into(), 4)));
		// Shaped: two planks in a column, in any column of a 3x3 grid.
		assert_eq!(craft(vec![None, None, item("birch_planks"), None, None, item("oak_planks"), None, None, None], 3), Some(("stick".into(), 4)));
		assert_eq!(craft(vec![item("oak_planks"), item("oak_planks"), None, None], 2), Some(("oak_pressure_plate".into(), 1)), "a row is a pressure plate");
		assert_eq!(craft(vec![item("oak_planks"), None, None, item("stick")], 2), None);
		// Mirrored: an axe faces both ways.
		let c = || item("cobblestone");
		let s = || item("stick");
		assert_eq!(craft(vec![c(), c(), None, c(), s(), None, None, s(), None], 3), Some(("stone_axe".into(), 1)));
		assert_eq!(craft(vec![None, c(), c(), None, s(), c(), None, s(), None], 3), Some(("stone_axe".into(), 1)));
		// A furnace needs the 3x3 grid.
		assert_eq!(craft(vec![c(), c(), c(), c(), None, c(), c(), c(), c()], 3), Some(("furnace".into(), 1)));
		// A cake leaves three buckets.
		let cake = vec![item("milk_bucket"), item("milk_bucket"), item("milk_bucket"), item("sugar"), item("egg"), item("sugar"), item("wheat"), item("wheat"), item("wheat")];
		let craft = recipes().craft(&cake, 3).unwrap();
		assert_eq!(craft.result.name(), "minecraft:cake");
		assert_eq!(craft.remainders.iter().flatten().filter(|s| s.name() == "minecraft:bucket").count(), 3);
	}

	#[test]
	fn transmute_keeps_the_components() {
		if !crate::data::is_available() {
			return;
		}
		let named = ItemStack::of("shulker_box").unwrap().with_name("Tools");
		let craft = recipes().craft(&[Some(named), ItemStack::of("blue_dye"), None, None], 2).unwrap();
		assert_eq!(craft.result.name(), "minecraft:blue_shulker_box");
		assert!(craft.result.custom_name().is_some());
	}

	#[test]
	fn cooking_stonecutting_and_smithing_recipes() {
		if !crate::data::is_available() {
			return;
		}
		let r = recipes();
		let iron = r.cooking_for(CookingKind::Smelting, &ItemStack::of("raw_iron").unwrap()).unwrap();
		assert_eq!((iron.result.name(), iron.time), ("minecraft:iron_ingot", 200));
		assert!((iron.experience - 0.7).abs() < 1e-6);
		assert!(r.cooking_for(CookingKind::Smoking, &ItemStack::of("raw_iron").unwrap()).is_none());
		assert!(r.cooking_for(CookingKind::Smoking, &ItemStack::of("beef").unwrap()).is_some());
		let stone = ItemStack::of("stone").unwrap();
		let cuts: Vec<&str> = r.stonecutting_for(&stone).map(|s| s.result.name()).collect();
		assert!(cuts.contains(&"minecraft:stone_slab") && cuts.contains(&"minecraft:stone_bricks"));
		let netherite = r
			.smithing_for(&ItemStack::of("netherite_upgrade_smithing_template").unwrap(), &ItemStack::of("diamond_sword").unwrap(), &ItemStack::of("netherite_ingot").unwrap())
			.unwrap();
		assert_eq!(netherite.result.name(), "minecraft:netherite_sword");
	}
}

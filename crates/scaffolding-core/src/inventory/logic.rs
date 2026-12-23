//! The rules of the slots of a menu (vanilla `AbstractContainerMenu` subclasses): which items a
//! slot takes, result slots, shift-click targets, and the result that follows the inputs.
//!
//! The core knows no recipes. A plugin gives the rules: a `MenuLogic` for a menu
//! (`Menu::with_logic`), and a `Crafter` for the crafting grids (`GameContext::set_crafter`).
//! `CraftingLogic` is the logic of a crafting table and of the 2x2 grid of the player inventory,
//! made from a `Crafter`.

use crate::item::ItemStack;
use std::ops::Range;
use std::sync::Arc;

/// The rules of the slots of a menu. All methods have a default: a slot with no rules.
///
/// The slot numbers are the menu slots (0 is the first menu slot), not the player slots under
/// the menu.
pub trait MenuLogic: Send {
	/// True if a player may put `item` into `slot`.
	fn may_place(&self, _slot: usize, _item: &ItemStack) -> bool {
		true
	}

	/// True for a result slot (vanilla `ResultSlot`): a player cannot put items into it, takes the
	/// whole stack at once, and a take calls `take_result`. A drag and a double click skip it.
	fn is_result(&self, _slot: usize) -> bool {
		false
	}

	/// True for a slot whose takes go to the take handler of the menu (`Menu::on_take`), for
	/// example the output of a furnace. Result slots always do.
	fn reports_takes(&self, slot: usize) -> bool {
		self.is_result(slot)
	}

	/// The menu slots that a shift click of `item` from the player inventory tries, in order.
	/// The default is all slots of the menu that are not result slots, in one range.
	fn quick_move_targets(&self, _item: &ItemStack, size: usize) -> Vec<Range<usize>> {
		vec![0..size]
	}

	/// The menu items changed (a click, a button or a plugin): set the result again.
	fn update(&mut self, _items: &mut [Option<ItemStack>]) {}

	/// A player took `taken` from result slot `slot`: use the inputs. Returns the items that do
	/// not fit back into the menu (a remainder next to other items); they go into the player
	/// inventory. `update` runs after this.
	fn take_result(&mut self, _items: &mut [Option<ItemStack>], _slot: usize, _taken: &ItemStack) -> Vec<ItemStack> {
		Vec::new()
	}

	/// The value of a menu property that the logic keeps (for example the selected recipe of a
	/// stonecutter), or `None` to keep the property of the menu. The core copies these into the
	/// menu after each change.
	fn property(&self, _index: usize) -> Option<i16> {
		None
	}

	/// A player clicked a button of the menu (Click Container Button: a stonecutter recipe, an
	/// enchantment). Returns true if the click is valid; `update` runs after it.
	fn button(&mut self, _items: &mut [Option<ItemStack>], _button: u32) -> bool {
		false
	}
}

/// One craft: the result, and the item that stays in each grid slot after the craft (for
/// example the empty bucket of a milk bucket). `remainders` has one entry for each grid slot, or
/// is empty for no remainders.
#[derive(Debug, Clone, PartialEq)]
pub struct Craft {
	pub result: ItemStack,
	pub remainders: Vec<Option<ItemStack>>,
}

/// The recipes of the crafting grids. `scaffolding-vanilla` has one with the vanilla recipes.
pub trait Crafter: Send + Sync {
	/// The craft of a grid of `width` x `width` slots (row by row), or `None` if no recipe
	/// matches.
	fn craft(&self, grid: &[Option<ItemStack>], width: usize) -> Option<Craft>;
}

/// The logic of a crafting grid: slot 0 is the result, and the next `width * width` slots are
/// the grid. A crafting table has a width of 3, and the player inventory a width of 2.
pub struct CraftingLogic {
	crafter: Arc<dyn Crafter>,
	width: usize,
}

impl CraftingLogic {
	pub fn new(crafter: Arc<dyn Crafter>, width: usize) -> Self {
		Self {
			crafter,
			width,
		}
	}

	fn grid(&self) -> Range<usize> {
		1..1 + self.width * self.width
	}

	fn craft(&self, items: &[Option<ItemStack>]) -> Option<Craft> {
		let grid = items.get(self.grid())?;
		if grid.iter().all(Option::is_none) {
			return None;
		}
		self.crafter.craft(grid, self.width)
	}
}

impl MenuLogic for CraftingLogic {
	fn may_place(&self, slot: usize, _item: &ItemStack) -> bool {
		slot != 0
	}

	fn is_result(&self, slot: usize) -> bool {
		slot == 0
	}

	fn quick_move_targets(&self, _item: &ItemStack, _size: usize) -> Vec<Range<usize>> {
		vec![self.grid()]
	}

	fn update(&mut self, items: &mut [Option<ItemStack>]) {
		let result = self.craft(items).map(|c| c.result);
		if let Some(slot) = items.first_mut() {
			*slot = result;
		}
	}

	fn take_result(&mut self, items: &mut [Option<ItemStack>], _slot: usize, _taken: &ItemStack) -> Vec<ItemStack> {
		let remainders = self.craft(items).map(|c| c.remainders).unwrap_or_default();
		let mut rest = Vec::new();
		for (n, i) in self.grid().enumerate() {
			let Some(slot) = items.get_mut(i) else { continue };
			if let Some(stack) = slot.take() {
				*slot = crate::inventory::shrink(stack, 1);
			}
			let Some(remainder) = remainders.get(n).cloned().flatten() else { continue };
			match slot {
				None => *slot = Some(remainder),
				Some(existing) if existing.is_similar(&remainder) && existing.count() + remainder.count() <= existing.max_stack_size() => {
					existing.set_count(existing.count() + remainder.count());
				}
				Some(_) => rest.push(remainder),
			}
		}
		rest
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	/// Two planks in a column make four sticks; a milk bucket makes cake and leaves a bucket.
	struct Sticks;

	impl Crafter for Sticks {
		fn craft(&self, grid: &[Option<ItemStack>], width: usize) -> Option<Craft> {
			let names: Vec<Option<&str>> = grid.iter().map(|s| s.as_ref().map(|s| s.name())).collect();
			if names.iter().flatten().count() == 1 && names.contains(&Some("minecraft:milk_bucket")) {
				let mut remainders = vec![None; grid.len()];
				let i = names.iter().position(|n| n.is_some())?;
				remainders[i] = ItemStack::of("bucket");
				return Some(Craft {
					result: ItemStack::of("cake")?,
					remainders,
				});
			}
			let filled: Vec<usize> = (0..grid.len()).filter(|i| names[*i] == Some("minecraft:oak_planks")).collect();
			(filled.len() == 2 && names.iter().flatten().count() == 2 && filled[1] == filled[0] + width).then(|| Craft {
				result: ItemStack::of("stick").unwrap().with_count(4),
				remainders: Vec::new(),
			})
		}
	}

	#[test]
	fn crafting_logic_sets_and_takes_the_result() {
		let mut logic = CraftingLogic::new(Arc::new(Sticks), 2);
		let mut items = vec![None; 5];
		items[1] = ItemStack::of("oak_planks").map(|s| s.with_count(3));
		items[3] = ItemStack::of("oak_planks");
		logic.update(&mut items);
		assert_eq!(items[0].as_ref().map(|s| (s.name(), s.count())), Some(("minecraft:stick", 4)));
		let taken = items[0].take().unwrap();
		assert!(logic.take_result(&mut items, 0, &taken).is_empty());
		logic.update(&mut items);
		assert_eq!(items[1].as_ref().map(ItemStack::count), Some(2));
		assert_eq!(items[3], None);
		assert_eq!(items[0], None, "no recipe for one plank");

		let mut items = vec![None, None, ItemStack::of("milk_bucket"), None, None];
		logic.update(&mut items);
		let taken = items[0].take().unwrap();
		logic.take_result(&mut items, 0, &taken);
		assert_eq!(items[2].as_ref().map(ItemStack::name), Some("minecraft:bucket"), "the bucket stays");
	}
}

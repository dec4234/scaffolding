//! The menu rules of the stonecutter and the smithing table (vanilla `StonecutterMenu` and
//! `SmithingMenu`).

use super::recipes::recipes;
use scaffolding_core::ItemStack;
use scaffolding_core::inventory::MenuLogic;
use std::ops::Range;

/// The stonecutter: slot 0 is the input and slot 1 the result. A button selects one of the
/// recipes of the input, in the order of the list that the clients get (see `recipes`).
/// Property 0 is the selected recipe, or -1.
#[derive(Default)]
pub struct StonecutterLogic {
	selected: Option<usize>,
	/// The item of the input at the last update, so a new input item clears the selection.
	input: Option<i32>,
}

impl MenuLogic for StonecutterLogic {
	fn may_place(&self, slot: usize, _item: &ItemStack) -> bool {
		slot == 0
	}

	fn is_result(&self, slot: usize) -> bool {
		slot == 1
	}

	fn quick_move_targets(&self, item: &ItemStack, _size: usize) -> Vec<Range<usize>> {
		if recipes().stonecutting_for(item).next().is_some() {
			vec![0..1]
		} else {
			Vec::new()
		}
	}

	fn update(&mut self, items: &mut [Option<ItemStack>]) {
		let input = items.first().cloned().flatten();
		let item = input.as_ref().map(ItemStack::item);
		if item != self.input {
			self.input = item;
			self.selected = None;
		}
		let result = input.as_ref().zip(self.selected).and_then(|(i, n)| recipes().stonecutting_for(i).nth(n)).map(|r| r.result.clone());
		if let Some(slot) = items.get_mut(1) {
			*slot = result;
		}
	}

	fn take_result(&mut self, items: &mut [Option<ItemStack>], _slot: usize, _taken: &ItemStack) -> Vec<ItemStack> {
		if let Some(slot) = items.get_mut(0)
			&& let Some(input) = slot.take()
		{
			let left = input.count() - 1;
			*slot = (left > 0).then(|| input.copy_with_count(left));
		}
		Vec::new()
	}

	fn property(&self, index: usize) -> Option<i16> {
		(index == 0).then(|| self.selected.and_then(|s| i16::try_from(s).ok()).unwrap_or(-1))
	}

	fn button(&mut self, items: &mut [Option<ItemStack>], button: u32) -> bool {
		let Some(input) = items.first().cloned().flatten() else { return false };
		let index = button as usize;
		if recipes().stonecutting_for(&input).nth(index).is_none() {
			return false;
		}
		self.input = Some(input.item());
		self.selected = Some(index);
		true
	}
}

/// The smithing table: slot 0 is the template, 1 the base, 2 the addition and 3 the result. The
/// result of the netherite upgrade keeps the components of the base (enchantments, name,
/// damage).
pub struct SmithingLogic;

/// The input slot of an item: 0 for templates, 1 for bases, 2 for additions.
fn smithing_slot(item: &ItemStack) -> Option<usize> {
	let all = &recipes().smithing;
	if all.iter().any(|r| r.template.test(item)) {
		Some(0)
	} else if all.iter().any(|r| r.base.test(item)) {
		Some(1)
	} else if all.iter().any(|r| r.addition.test(item)) {
		Some(2)
	} else {
		None
	}
}

impl MenuLogic for SmithingLogic {
	fn may_place(&self, slot: usize, item: &ItemStack) -> bool {
		let all = &recipes().smithing;
		match slot {
			0 => all.iter().any(|r| r.template.test(item)),
			1 => all.iter().any(|r| r.base.test(item)),
			2 => all.iter().any(|r| r.addition.test(item)),
			_ => false,
		}
	}

	fn is_result(&self, slot: usize) -> bool {
		slot == 3
	}

	fn quick_move_targets(&self, item: &ItemStack, _size: usize) -> Vec<Range<usize>> {
		smithing_slot(item).map(|s| vec![s..s + 1]).unwrap_or_default()
	}

	fn update(&mut self, items: &mut [Option<ItemStack>]) {
		let get = |i: usize| items.get(i).cloned().flatten();
		let result = match (get(0), get(1), get(2)) {
			(Some(t), Some(b), Some(a)) => recipes().smithing_for(&t, &b, &a).map(|r| {
				let mut out = r.result.clone();
				for component in b.components() {
					out.set_component(component.clone());
				}
				out
			}),
			_ => None,
		};
		if let Some(slot) = items.get_mut(3) {
			*slot = result;
		}
	}

	fn take_result(&mut self, items: &mut [Option<ItemStack>], _slot: usize, _taken: &ItemStack) -> Vec<ItemStack> {
		for slot in items.iter_mut().take(3) {
			if let Some(stack) = slot.take() {
				let left = stack.count() - 1;
				*slot = (left > 0).then(|| stack.copy_with_count(left));
			}
		}
		Vec::new()
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_stonecutter_selects_and_cuts() {
		if !crate::data::is_available() {
			return;
		}
		let mut logic = StonecutterLogic::default();
		let mut items = vec![ItemStack::of("stone").map(|s| s.with_count(2)), None];
		logic.update(&mut items);
		assert_eq!(items[1], None);
		assert_eq!(logic.property(0), Some(-1));
		let slab = recipes().stonecutting_for(items[0].as_ref().unwrap()).position(|r| r.result.name() == "minecraft:stone_slab").unwrap();
		assert!(logic.button(&mut items, slab as u32));
		logic.update(&mut items);
		assert_eq!(items[1].as_ref().map(|s| (s.name(), s.count())), Some(("minecraft:stone_slab", 2)));
		assert_eq!(logic.property(0), Some(slab as i16));
		let taken = items[1].take().unwrap();
		logic.take_result(&mut items, 1, &taken);
		logic.update(&mut items);
		assert_eq!(items[0].as_ref().map(ItemStack::count), Some(1));
		assert!(items[1].is_some(), "the same input keeps the selection");
		// A new input item clears it.
		items[0] = ItemStack::of("andesite");
		logic.update(&mut items);
		assert_eq!(items[1], None);
		assert!(!logic.button(&mut items, 999));
	}

	#[test]
	fn the_netherite_upgrade_keeps_the_components() {
		if !crate::data::is_available() {
			return;
		}
		let mut logic = SmithingLogic;
		let sword = ItemStack::of("diamond_sword").unwrap().with_name("Edge");
		assert!(logic.may_place(1, &sword));
		assert!(!logic.may_place(0, &sword));
		let mut items = vec![ItemStack::of("netherite_upgrade_smithing_template"), Some(sword), ItemStack::of("netherite_ingot"), None];
		logic.update(&mut items);
		let result = items[3].clone().unwrap();
		assert_eq!(result.name(), "minecraft:netherite_sword");
		assert!(result.custom_name().is_some());
		logic.take_result(&mut items, 3, &result);
		assert!(items[..3].iter().all(Option::is_none));
	}
}

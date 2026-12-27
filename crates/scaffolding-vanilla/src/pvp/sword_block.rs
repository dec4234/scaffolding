//! 1.8 sword blocking (`PvpPlugin::sword_blocking`). A player who holds a sword in the main hand
//! and right clicks blocks with the sword until the click stops. While the player blocks, most
//! damage is about half (`(1 + damage) / 2`, as in 1.8), from all directions and with no delay.
//! Damage in the `minecraft:bypasses_armor` or `minecraft:bypasses_shield` tags (fall, fire,
//! magic, the void) is not blocked.
//!
//! A shield in the off hand keeps the vanilla shield behavior: the sword does not block, and the
//! right click raises the shield.
//!
//! The client starts an item use only for an item that has a use. Thus the sword in the main hand
//! gets a `blocks_attacks` component. The client then shows the block pose, and slows the player
//! as in 1.8. The server does the damage reduction, not the component. The sword keeps the
//! component when it leaves the main hand.

use scaffolding_core::event::EntityDamage;
use scaffolding_core::sandstone::protocol::game::player::inventory::components::{BlocksAttacksComponent, DamageReduction, StructuredComponent};
use scaffolding_core::{EntityRef, GameContext, Hand, ItemStack, Player};

/// The type ID of the `blocks_attacks` component.
const BLOCKS_ATTACKS: i32 = 37;

/// The component that lets the client block with a sword. The values tell the 1.8 rule (no
/// delay, axes do not disable it, `(1 + damage) / 2` from all directions, no durability cost),
/// but the server does not read them.
pub(super) fn component() -> StructuredComponent {
	StructuredComponent::BlocksAttacks(BlocksAttacksComponent {
		block_delay: 0.0,
		disable_cooldown_scale: 0.0,
		damage_reductions: vec![DamageReduction {
			horizontal_angle: 180.0,
			typ: None.into(),
			base: -0.5,
			factor: 0.5,
		}]
		.into(),
		item_damage_threshold: f32::MAX,
		item_damage_base: 0.0,
		item_damage_factor: 0.0,
		bypassed_by: None.into(),
		block_sound: None.into(),
		disable_sound: None.into(),
	})
}

fn is_sword(item: &ItemStack) -> bool {
	item.name().ends_with("_sword")
}

fn has_block_component(item: &ItemStack) -> bool {
	item.component(BLOCKS_ATTACKS).is_some_and(|c| *c == component())
}

/// True if the player can block with the item in the main hand: a sword, with no shield in the
/// off hand.
pub(super) fn can_block(player: &Player) -> bool {
	player.item_in_hand(Hand::Main).is_some_and(is_sword) && !player.item_in_hand(Hand::Off).is_some_and(|item| item.name() == "minecraft:shield")
}

/// Add the block component to the sword in the main hand, or remove it while a shield is in the
/// off hand. A `blocks_attacks` component that another plugin set stays.
pub(super) fn sync_held_sword(player: &mut Player) {
	let Some(item) = player.item_in_hand(Hand::Main).filter(|item| is_sword(item)) else { return };
	let want = can_block(player);
	let has = has_block_component(item);
	if want == has || (want && item.component(BLOCKS_ATTACKS).is_some()) {
		return;
	}
	let mut item = item.clone();
	if want {
		item.set_component(component());
	} else {
		item.reset_component(BLOCKS_ATTACKS);
	}
	let slot = player.hand_slot(Hand::Main);
	player.inventory_mut().set(slot, item);
}

/// The weapon for the attack cooldown: one item of the stack, with no block component. When the
/// component comes or goes, the cooldown does not start again.
pub(super) fn weapon_key(item: Option<&ItemStack>) -> Option<ItemStack> {
	let mut weapon = item?.copy_with_count(1);
	if has_block_component(&weapon) {
		weapon.reset_component(BLOCKS_ATTACKS);
	}
	Some(weapon)
}

/// Reduce the damage to a player who blocks with a sword: `(1 + damage) / 2`, as in 1.8, but
/// never more than the damage.
pub(super) fn reduce_damage(ctx: &GameContext, e: &mut EntityDamage) {
	let EntityRef::Player(id) = e.target else { return };
	let ty = e.source.damage_type;
	if e.amount <= 0.0 || ty.is_in_tag("minecraft:bypasses_armor") || ty.is_in_tag("minecraft:bypasses_shield") {
		return;
	}
	let Some(p) = ctx.players.get(id) else { return };
	if p.active_hand() != Some(Hand::Main) || !can_block(p) {
		return;
	}
	e.amount = ((1.0 + e.amount) * 0.5).min(e.amount);
}

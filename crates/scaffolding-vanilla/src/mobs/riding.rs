//! Saddled pigs and striders (milestone 27): vanilla `ItemSteerable` and `ItemBasedSteering`.
//!
//! - A right click with a saddle on an adult pig or strider puts the saddle on it.
//! - A right click on a saddled adult with no rider (not sneaking, and not with its food) gets on
//!   it. The sneak key takes the rider off.
//! - A rider that holds a carrot on a stick (pig) or a warped fungus on a stick (strider)
//!   steers: its client moves the mob (Move Vehicle), and the AI of the mob waits. With no such
//!   item, the mob walks where its AI takes it, with the rider on it.
//! - A right click with the stick while it steers boosts the mob: the clients get the boost time
//!   (140 to 980 ticks) and speed it up. The stick takes 7 damage (pig) or 1 damage (strider),
//!   and becomes a fishing rod when it breaks.
//! - A saddled pig or strider drops its saddle when it dies.

use super::{MobKind, mob_state, use_hand_item};
use scaffolding_core::entity::EquipmentSlot;
use scaffolding_core::entity::ai::{Ai, Goal, GoalFlags, Random};
use scaffolding_core::entity::meta::MetadataValue;
use scaffolding_core::event::ItemUse;
use scaffolding_core::sandstone::protocol_types::datatypes::var_types::VarInt;
use scaffolding_core::ui::Sound;
use scaffolding_core::{Entity, EntityId, EntityRef, GameContext, Hand, ItemStack, PlayerId, Priority, Vec3};

/// Metadata index (VarInt) of the boost time of a pig or a strider.
pub const BOOST_TIME: u8 = 18;

/// True if the mob takes a saddle and a rider that steers with an item.
pub fn is_steerable(kind: MobKind) -> bool {
	matches!(kind, MobKind::Pig | MobKind::Strider)
}

/// The item on a stick that steers the mob.
pub fn steering_item(kind: MobKind) -> Option<&'static str> {
	match kind {
		MobKind::Pig => Some("minecraft:carrot_on_a_stick"),
		MobKind::Strider => Some("minecraft:warped_fungus_on_a_stick"),
		_ => None,
	}
}

/// The damage that a boost does to the stick.
fn boost_cost(kind: MobKind) -> i32 {
	if kind == MobKind::Strider {
		1
	} else {
		7
	}
}

/// True if the mob has a saddle.
pub fn is_saddled(entity: &Entity) -> bool {
	entity.equipment().get(EquipmentSlot::Saddle).is_some()
}

fn rider(ctx: &GameContext, entity: EntityId) -> Option<PlayerId> {
	match ctx.entities.get(entity)?.passengers().first()? {
		EntityRef::Player(p) => Some(*p),
		EntityRef::Entity(_) => None,
	}
}

/// The rider that steers the mob: a saddled pig or strider with a player on it that holds the
/// stick of the mob in a hand.
pub fn steering_rider(ctx: &GameContext, entity: EntityId) -> Option<PlayerId> {
	let e = ctx.entities.get(entity)?;
	let item = steering_item(mob_state(ctx, entity)?.kind)?;
	if !is_saddled(e) {
		return None;
	}
	let player = rider(ctx, entity)?;
	let p = ctx.players.get(player)?;
	[Hand::Main, Hand::Off].into_iter().any(|h| p.item_in_hand(h).is_some_and(|i| i.name() == item)).then_some(player)
}

/// A right click on a pig or a strider. Returns true if the click did something.
pub(crate) fn interact(ctx: &mut GameContext, entity: EntityId, player: PlayerId, hand: Hand) -> bool {
	let Some(s) = mob_state(ctx, entity).cloned() else { return false };
	if !is_steerable(s.kind) || s.is_baby() {
		return false;
	}
	let Some(e) = ctx.entities.get(entity).filter(|e| !e.is_dead()) else { return false };
	let saddled = is_saddled(e);
	let free = e.passengers().is_empty();
	let Some(p) = ctx.players.get(player) else { return false };
	let item = p.item_in_hand(hand).map(|i| i.name().to_string());
	let sneaking = p.is_sneaking();
	if item.as_deref().is_some_and(|i| s.kind.food().contains(&i)) {
		// Food: feeding and breeding come first.
		return false;
	}
	if saddled && free && !sneaking {
		if ctx.mount(entity, player) {
			if let Some(p) = ctx.players.get_mut(player) {
				p.swing(hand);
			}
			return true;
		}
		return false;
	}
	if !saddled && item.as_deref() == Some("minecraft:saddle") {
		let Some(saddle) = ctx.players.get(player).and_then(|p| p.item_in_hand(hand)).map(|i| i.clone().with_count(1)) else {
			return false;
		};
		if let Some(e) = ctx.entities.get_mut(entity) {
			e.set_equipment(EquipmentSlot::Saddle, Some(saddle));
		}
		use_hand_item(ctx, player, hand, None);
		let sound = if s.kind == MobKind::Strider {
			"minecraft:entity.strider.saddle"
		} else {
			"minecraft:entity.pig.saddle"
		};
		ctx.play_sound_from(entity, &Sound::new(sound));
		if let Some(p) = ctx.players.get_mut(player) {
			p.swing(hand);
		}
		return true;
	}
	false
}

/// A right click with the stick while the player steers: boost the mob (vanilla
/// `FoodOnAStickItem.use`).
fn boost(ctx: &mut GameContext, e: &mut ItemUse) {
	let Some(EntityRef::Entity(mount)) = ctx.players.get(e.player).and_then(|p| p.vehicle()) else {
		return;
	};
	let Some(kind) = mob_state(ctx, mount).map(|s| s.kind) else { return };
	if steering_item(kind) != Some(e.item.name()) || steering_rider(ctx, mount) != Some(e.player) {
		return;
	}
	let time = 140 + Random::from_counter().below(841) as i32;
	if let Some(m) = ctx.entities.get_mut(mount) {
		m.metadata_mut().set(BOOST_TIME, MetadataValue::VarInt(VarInt(time)));
	}
	let Some(slot) = ctx.players.get(e.player).map(|p| p.hand_slot(e.hand)) else { return };
	if crate::durability::hurt_player_item(ctx, e.player, slot, boost_cost(kind))
		&& let Some(p) = ctx.players.get_mut(e.player)
	{
		p.inventory_mut().set(slot, ItemStack::of("fishing_rod"));
	}
}

/// The saddle that a dead pig or strider drops.
pub(crate) fn death_drops(entity: &Entity) -> Vec<ItemStack> {
	entity.equipment().get(EquipmentSlot::Saddle).cloned().into_iter().collect()
}

pub(crate) fn configure(kind: MobKind, ai: &mut scaffolding_core::entity::ai::AiBehavior) {
	if is_steerable(kind) {
		ai.add_goal(-1, Steered);
	}
}

pub(crate) fn enable(ctx: &mut GameContext) {
	ctx.events.listen::<ItemUse>().priority(Priority::MONITOR).ignore_cancelled().handle(boost);
}

/// A pig or a strider that a rider steers does not move by itself: the client of the rider
/// moves it.
#[derive(Debug, Default)]
pub struct Steered;

impl Goal for Steered {
	fn flags(&self) -> GoalFlags {
		GoalFlags::MOVE | GoalFlags::LOOK | GoalFlags::JUMP
	}

	fn can_start(&mut self, ai: &mut Ai) -> bool {
		steering_rider(ai.ctx, ai.entity).is_some()
	}

	fn can_continue(&mut self, ai: &mut Ai) -> bool {
		steering_rider(ai.ctx, ai.entity).is_some()
	}

	fn start(&mut self, ai: &mut Ai) {
		ai.stop_walking();
	}

	fn tick(&mut self, ai: &mut Ai) {
		ai.stop_walking();
		if let Some(e) = ai.ctx.entities.get_mut(ai.entity) {
			let v = e.velocity();
			e.set_velocity_silent(Vec3::new(0.0, v.y, 0.0));
		}
	}

	fn is_interruptible(&self) -> bool {
		false
	}
}

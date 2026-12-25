//! Horses, donkeys, mules, llamas, trader llamas and camels: taming, saddles, riding, chests,
//! breeding and the random stats (vanilla `AbstractHorse`, `AbstractChestedHorse`, `Llama` and
//! `Camel`).
//!
//! - A new horse, donkey, mule or llama gets random stats: 15 to 30 health, a jump strength
//!   from 0.4 to 1.0 and a speed from 0.1125 to 0.3375 for a horse (donkeys and mules: 0.5 and
//!   0.175, llamas: 0.5 and 0.175). The client of the rider gets the speed and the jump strength
//!   (`Entity::set_attribute`). A camel has 32 health, 0.09 speed and 0.42 jump strength. A
//!   llama has a strength from 1 to 5 (the columns of its chest).
//! - Food heals, makes babies grow and adds temper (vanilla `handleEating`): wheat, sugar,
//!   apples, hay bales, golden carrots and golden apples (llamas: wheat and hay bales). A golden
//!   carrot or a golden apple (a hay bale for a llama) puts a tame adult in love.
//! - A player with an empty hand rides the mob. An untame mob throws the player off, or becomes
//!   tame: with a chance of 1 in 50 in each tick, it is tame if a random number below the max
//!   temper (100, llamas 30) is below its temper; if not, its temper goes up by 5, it throws the
//!   player off and rears. An untame horse that gets an item it does not eat rears.
//! - A saddle on a tame horse, donkey, mule or camel lets its rider control it: the client moves
//!   it (`VehicleMove`) and the server stops its AI. Horse armor goes on a tame horse, a carpet
//!   on a tame llama, and a chest on a tame donkey, mule or llama.
//! - The sneak key with a click, or the inventory key on the mob, opens the inventory (Open
//!   Horse Screen): the saddle, the body armor and the chest.
//! - Two tame horses (or a horse and a donkey, which make a mule) breed; the baby gets the mean
//!   of the stats of its parents with a random part (vanilla `createOffspringAttribute`), and a
//!   horse baby gets the color of a parent (4 in 9 each) and the markings of a parent (2 in 5
//!   each), else random ones. A llama baby gets a strength from 1 to the higher strength of its
//!   parents.
//! - A dead mob drops its saddle, armor, chest and the chest items.

use super::{MobKind, MobState, mob_state, mob_state_mut, use_hand_item};
use scaffolding_core::entity::EquipmentSlot;
use scaffolding_core::entity::ai::{Ai, Goal, GoalFlags, Random};
use scaffolding_core::entity::attribute;
use scaffolding_core::entity::meta::MetadataValue;
use scaffolding_core::event::VehicleInventoryOpen;
use scaffolding_core::inventory::{Menu, MenuKind, MenuLogic};
use scaffolding_core::sandstone::protocol::packets::packet_parts::entity::EntityStatusEnum;
use scaffolding_core::sandstone::protocol_types::datatypes::nbt::{NbtCompound, NbtList, NbtTag};
use scaffolding_core::ui::Sound;
use scaffolding_core::{Entity, EntityId, EntityRef, GameContext, Hand, ItemStack, PlayerId};

/// Byte (`AbstractHorse`): 0x02 tame, 0x08 bred, 0x10 eating, 0x20 rearing, 0x40 open mouth.
pub const HORSE_FLAGS: u8 = 18;
pub const FLAG_TAME: u8 = 0x02;
pub const FLAG_STANDING: u8 = 0x20;
/// Boolean (`AbstractChestedHorse`): the mob has a chest.
pub const CHEST: u8 = 19;
/// VarInt (`Llama`).
pub const LLAMA_STRENGTH: u8 = 20;

/// The chest items of a donkey, mule or llama (an attachment).
#[derive(Debug, Clone, Default)]
pub struct HorseChest(pub Vec<Option<ItemStack>>);

/// True for the kinds of this module.
pub fn is_horse_like(kind: MobKind) -> bool {
	matches!(kind, MobKind::Horse | MobKind::Donkey | MobKind::Mule | MobKind::Llama | MobKind::TraderLlama | MobKind::Camel)
}

fn is_llama(kind: MobKind) -> bool {
	matches!(kind, MobKind::Llama | MobKind::TraderLlama)
}

fn has_chest_slot(kind: MobKind) -> bool {
	matches!(kind, MobKind::Donkey | MobKind::Mule | MobKind::Llama | MobKind::TraderLlama)
}

fn saddleable(kind: MobKind) -> bool {
	matches!(kind, MobKind::Horse | MobKind::Donkey | MobKind::Mule | MobKind::Camel)
}

/// The max temper (vanilla `getMaxTemper`).
pub fn max_temper(kind: MobKind) -> i32 {
	if is_llama(kind) { 30 } else { 100 }
}

/// The columns of chest slots of a mob with a chest: 5 for a donkey or a mule, the strength for
/// a llama.
pub fn chest_columns(s: &MobState) -> u8 {
	if !s.chest {
		return 0;
	}
	match s.kind {
		MobKind::Donkey | MobKind::Mule => 5,
		MobKind::Llama | MobKind::TraderLlama => s.strength.clamp(1, 5),
		_ => 0,
	}
}

fn random_health(random: &mut Random) -> f32 {
	(15 + random.below(8) + random.below(9)) as f32
}

/// Give a new mob its random stats (vanilla `randomizeAttributes`).
pub(crate) fn init(kind: MobKind, entity: &mut Entity, random: &mut Random) {
	if !is_horse_like(kind) {
		return;
	}
	let (health, jump, speed) = match kind {
		MobKind::Horse => (
			random_health(random),
			0.4 + random.float() * 0.2 + random.float() * 0.2 + random.float() * 0.2,
			(0.45 + random.float() * 0.3 + random.float() * 0.3 + random.float() * 0.3) * 0.25,
		),
		MobKind::Camel => (32.0, 0.42, 0.09),
		_ => (random_health(random), 0.5, 0.175),
	};
	let strength = if is_llama(kind) {
		let max = if random.float() < 0.04 { 5 } else { 3 };
		1 + random.below(max) as u8
	} else {
		0
	};
	if let Some(s) = entity.get_mut::<MobState>() {
		s.speed = speed as f32;
		s.jump = jump as f32;
		s.strength = strength;
	}
	if let Some(h) = entity.health_mut() {
		h.set_max(health);
		h.set(health);
	}
	apply_metadata(entity);
}

/// Put the state in the metadata and the attributes.
pub fn apply_metadata(entity: &mut Entity) {
	let Some(s) = entity.get::<MobState>().cloned() else { return };
	if !is_horse_like(s.kind) {
		return;
	}
	let mut flags = 0;
	if s.owner.is_some() {
		flags |= FLAG_TAME;
	}
	if s.timer > 0 {
		flags |= FLAG_STANDING;
	}
	if s.kind != MobKind::Camel {
		entity.metadata_mut().set(HORSE_FLAGS, MetadataValue::Byte(flags));
	}
	if has_chest_slot(s.kind) {
		entity.metadata_mut().set(CHEST, MetadataValue::Boolean(s.chest));
	}
	if is_llama(s.kind) {
		entity.metadata_mut().set(LLAMA_STRENGTH, MetadataValue::VarInt(scaffolding_core::sandstone::protocol_types::datatypes::var_types::VarInt(s.strength as i32)));
	}
	if s.speed > 0.0 {
		entity.set_attribute(attribute::MOVEMENT_SPEED, s.speed as f64);
	}
	if s.jump > 0.0 {
		entity.set_attribute(attribute::JUMP_STRENGTH, s.jump as f64);
	}
}

/// The speed of the AI (vanilla uses the movement speed attribute).
pub(crate) fn configure(s: &MobState, ai: &mut scaffolding_core::entity::ai::AiBehavior) {
	if !is_horse_like(s.kind) {
		return;
	}
	if s.speed > 0.0 {
		ai.mob.movement_speed = s.speed as f64;
	}
	ai.add_goal(-1, Ridden);
}

// ---------------------------------------------------------------------------------------------
// Food and taming
// ---------------------------------------------------------------------------------------------

/// The heal, the age in ticks and the temper of a food (vanilla `handleEating`), and true if it
/// can put a tame adult in love.
pub fn food_value(kind: MobKind, item: &str) -> Option<(f32, i32, i32, bool)> {
	let item = item.trim_start_matches("minecraft:");
	if is_llama(kind) {
		return match item {
			"wheat" => Some((2.0, 10, 3, false)),
			"hay_block" => Some((10.0, 90, 6, true)),
			_ => None,
		};
	}
	if kind == MobKind::Camel {
		return None;
	}
	match item {
		"wheat" => Some((2.0, 20, 3, false)),
		"sugar" => Some((1.0, 30, 3, false)),
		"hay_block" => Some((20.0, 180, 0, false)),
		"apple" => Some((3.0, 60, 3, false)),
		"golden_carrot" => Some((4.0, 60, 5, true)),
		"golden_apple" | "enchanted_golden_apple" => Some((10.0, 240, 10, true)),
		_ => None,
	}
}

/// Feed a mob: returns true if it ate.
fn feed(ctx: &mut GameContext, entity: EntityId, player: PlayerId, hand: Hand, item: &str) -> bool {
	let Some(s) = mob_state(ctx, entity).cloned() else { return false };
	let Some((heal, age, temper, love)) = food_value(s.kind, item) else { return false };
	let mut ate = false;
	if ctx.health(entity).is_some_and(|h| h.current() < h.max()) {
		ctx.heal(entity, heal);
		ate = true;
	}
	if s.is_baby() && age > 0 {
		if let Some(st) = mob_state_mut(ctx, entity) {
			st.age = (st.age + age).min(0);
		}
		ate = true;
	}
	let tame = s.owner.is_some();
	if temper > 0 && !tame && s.temper < max_temper(s.kind) {
		if let Some(st) = mob_state_mut(ctx, entity) {
			st.temper = (st.temper + temper).min(max_temper(s.kind));
		}
		ate = true;
	}
	if love && tame && !s.is_baby() && s.age == 0 && s.love == 0 {
		if let Some(st) = mob_state_mut(ctx, entity) {
			st.love = super::LOVE_TICKS;
			st.love_cause = Some(player);
		}
		if let Some(e) = ctx.entities.get_mut(entity) {
			e.send_status(EntityStatusEnum::AllayAnimal18);
		}
		ate = true;
	}
	if ate {
		use_hand_item(ctx, player, hand, None);
		let sound = match s.kind {
			MobKind::Llama | MobKind::TraderLlama => "minecraft:entity.llama.eat",
			MobKind::Donkey => "minecraft:entity.donkey.eat",
			MobKind::Mule => "minecraft:entity.mule.eat",
			_ => "minecraft:entity.horse.eat",
		};
		ctx.play_sound_from(entity, &Sound::new(sound));
	}
	ate
}

/// Make a mob tame for a player.
pub fn tame(ctx: &mut GameContext, entity: EntityId, player: PlayerId) {
	let Some(uuid) = ctx.players.get(player).map(|p| p.uuid) else { return };
	if let Some(e) = ctx.entities.get_mut(entity) {
		if let Some(s) = e.get_mut::<MobState>() {
			s.owner = Some(uuid);
			s.persistent = true;
		}
		apply_metadata(e);
		e.send_status(EntityStatusEnum::AbstractHorseTameableAnimal7);
	}
}

/// The mob rears (vanilla `makeMad`): the standing flag for 20 ticks and the angry sound.
pub fn make_mad(ctx: &mut GameContext, entity: EntityId) {
	let Some(e) = ctx.entities.get_mut(entity) else { return };
	let Some(s) = e.get_mut::<MobState>() else { return };
	let kind = s.kind;
	s.timer = 20;
	apply_metadata(e);
	let sound = match kind {
		MobKind::Llama | MobKind::TraderLlama => "minecraft:entity.llama.angry",
		MobKind::Donkey => "minecraft:entity.donkey.angry",
		MobKind::Mule => "minecraft:entity.mule.angry",
		MobKind::Camel => return,
		_ => "minecraft:entity.horse.angry",
	};
	ctx.play_sound_from(entity, &Sound::new(sound));
}

fn rider(ctx: &GameContext, entity: EntityId) -> Option<PlayerId> {
	match ctx.entities.get(entity)?.passengers().first()? {
		EntityRef::Player(p) => Some(*p),
		EntityRef::Entity(_) => None,
	}
}

/// True if the rider controls the mob (a saddle on a horse, donkey, mule or camel).
pub fn is_controlled(ctx: &GameContext, entity: EntityId) -> bool {
	let Some(e) = ctx.entities.get(entity) else { return false };
	let Some(s) = e.get::<MobState>() else { return false };
	saddleable(s.kind) && e.equipment().get(EquipmentSlot::Saddle).is_some() && rider(ctx, entity).is_some()
}

/// One tick of a mob of this module: the rearing ends, and an untame mob with a rider tames or
/// throws the rider off (vanilla `RunAroundLikeCrazyGoal`).
pub(crate) fn tick(ai: &mut Ai, s: &MobState) {
	if s.timer > 0 {
		let left = s.timer - 1;
		if let Some(e) = ai.ctx.entities.get_mut(ai.entity) {
			if let Some(st) = e.get_mut::<MobState>() {
				st.timer = left;
			}
			if left == 0 {
				apply_metadata(e);
			}
		}
	}
	if s.owner.is_some() || s.is_baby() {
		return;
	}
	let Some(player) = rider(ai.ctx, ai.entity) else { return };
	if ai.random().below(50) != 0 {
		return;
	}
	let max = max_temper(s.kind);
	if max > 0 && (ai.random().below(max as u32) as i32) < s.temper {
		tame(ai.ctx, ai.entity, player);
		return;
	}
	if let Some(st) = ai.ctx.entities.get_mut(ai.entity).and_then(|e| e.get_mut::<MobState>()) {
		st.temper = (st.temper + 5).min(max);
	}
	ai.ctx.dismount_beside(player);
	make_mad(ai.ctx, ai.entity);
	if let Some(e) = ai.ctx.entities.get_mut(ai.entity) {
		e.send_status(EntityStatusEnum::AbstractHorseTameableAnimal6);
	}
}

/// A mob with a rider that controls it does not move by itself: the client of the rider moves it.
#[derive(Debug, Default)]
pub struct Ridden;

impl Goal for Ridden {
	fn flags(&self) -> GoalFlags {
		GoalFlags::MOVE | GoalFlags::LOOK | GoalFlags::JUMP
	}

	fn can_start(&mut self, ai: &mut Ai) -> bool {
		is_controlled(ai.ctx, ai.entity)
	}

	fn can_continue(&mut self, ai: &mut Ai) -> bool {
		is_controlled(ai.ctx, ai.entity)
	}

	fn start(&mut self, ai: &mut Ai) {
		ai.stop_walking();
	}

	fn tick(&mut self, ai: &mut Ai) {
		ai.stop_walking();
		// The client of the rider moves it; the server keeps no speed of its own. Do not send
		// the velocity: a Set Entity Velocity packet to the rider each tick stops the horse on
		// its client (it moves very slowly and cannot jump).
		if let Some(e) = ai.ctx.entities.get_mut(ai.entity) {
			let v = e.velocity();
			e.set_velocity_silent(scaffolding_core::Vec3::new(0.0, v.y, 0.0));
		}
	}

	fn is_interruptible(&self) -> bool {
		false
	}
}

// ---------------------------------------------------------------------------------------------
// Interaction
// ---------------------------------------------------------------------------------------------

/// A player right-clicks a mob of this module. Returns true if the click did something.
pub(crate) fn interact(ctx: &mut GameContext, entity: EntityId, player: PlayerId, hand: Hand) -> bool {
	let Some(s) = mob_state(ctx, entity).cloned() else { return false };
	if !is_horse_like(s.kind) || ctx.entities.get(entity).is_none_or(|e| e.is_dead() || !e.passengers().is_empty()) {
		return false;
	}
	let tame = s.owner.is_some();
	let sneaking = ctx.players.get(player).is_some_and(|p| p.is_sneaking());
	if tame && !s.is_baby() && sneaking {
		open_inventory(ctx, player, entity);
		return true;
	}
	let item = ctx.players.get(player).and_then(|p| p.item_in_hand(hand)).map(|i| i.name().to_string());
	if let Some(item) = item.as_deref() {
		if feed(ctx, entity, player, hand, item) {
			return true;
		}
		if s.is_baby() {
			return false;
		}
		let short = item.trim_start_matches("minecraft:");
		let equipment = |slot| ctx.entities.get(entity).and_then(|e| e.equipment().get(slot).cloned());
		if tame && short == "saddle" && saddleable(s.kind) && equipment(EquipmentSlot::Saddle).is_none() {
			equip(ctx, entity, player, hand, EquipmentSlot::Saddle, "minecraft:entity.horse.saddle");
			return true;
		}
		if tame && s.kind == MobKind::Horse && short.ends_with("_horse_armor") && equipment(EquipmentSlot::Body).is_none() {
			equip(ctx, entity, player, hand, EquipmentSlot::Body, "minecraft:entity.horse.armor");
			return true;
		}
		if tame && is_llama(s.kind) && short.ends_with("_carpet") && equipment(EquipmentSlot::Body).is_none() {
			equip(ctx, entity, player, hand, EquipmentSlot::Body, "minecraft:entity.llama.swag");
			return true;
		}
		if tame && short == "chest" && has_chest_slot(s.kind) && !s.chest {
			if let Some(e) = ctx.entities.get_mut(entity) {
				if let Some(st) = e.get_mut::<MobState>() {
					st.chest = true;
				}
				let columns = e.get::<MobState>().map_or(0, chest_columns);
				e.attach(HorseChest(vec![None; columns as usize * 3]));
				apply_metadata(e);
			}
			use_hand_item(ctx, player, hand, None);
			ctx.play_sound_from(entity, &Sound::new("minecraft:entity.donkey.chest"));
			return true;
		}
		if !tame && s.kind != MobKind::Camel {
			make_mad(ctx, entity);
			return true;
		}
	}
	if s.is_baby() {
		return false;
	}
	if ctx.mount(entity, player) {
		if let Some(p) = ctx.players.get_mut(player) {
			p.swing(hand);
		}
		return true;
	}
	false
}

fn equip(ctx: &mut GameContext, entity: EntityId, player: PlayerId, hand: Hand, slot: EquipmentSlot, sound: &str) {
	let Some(item) = ctx.players.get(player).and_then(|p| p.item_in_hand(hand)).map(|i| i.clone().with_count(1)) else { return };
	if let Some(e) = ctx.entities.get_mut(entity) {
		e.set_equipment(slot, Some(item));
	}
	use_hand_item(ctx, player, hand, None);
	ctx.play_sound_from(entity, &Sound::new(sound));
}

// ---------------------------------------------------------------------------------------------
// Inventory
// ---------------------------------------------------------------------------------------------

/// The rules of the slots of the horse inventory.
struct HorseLogic {
	kind: MobKind,
	slots: usize,
}

impl MenuLogic for HorseLogic {
	fn may_place(&self, slot: usize, item: &ItemStack) -> bool {
		let name = item.name().trim_start_matches("minecraft:");
		match slot {
			0 => saddleable(self.kind) && name == "saddle",
			1 => (self.kind == MobKind::Horse && name.ends_with("_horse_armor")) || (is_llama(self.kind) && name.ends_with("_carpet")),
			_ => slot < self.slots,
		}
	}

	fn quick_move_targets(&self, item: &ItemStack, size: usize) -> Vec<std::ops::Range<usize>> {
		let mut targets = Vec::new();
		if self.may_place(0, item) {
			targets.push(0..1);
		}
		if self.may_place(1, item) {
			targets.push(1..2);
		}
		if size > 2 {
			targets.push(2..size);
		}
		targets
	}
}

/// Open the inventory of a tame mob for a player.
pub fn open_inventory(ctx: &mut GameContext, player: PlayerId, entity: EntityId) {
	let Some(e) = ctx.entities.get(entity) else { return };
	let Some(s) = e.get::<MobState>().cloned() else { return };
	if s.owner.is_none() {
		return;
	}
	let columns = chest_columns(&s);
	let kind = MenuKind::Horse {
		columns,
		entity,
	};
	let title = scaffolding_core::text::TextComponent::translatable(format!("entity.minecraft.{}", s.kind.name()));
	let mut menu = Menu::new(kind, title);
	let slots = menu.size();
	menu = menu
		.with_item(0, e.equipment().get(EquipmentSlot::Saddle).cloned())
		.with_item(1, e.equipment().get(EquipmentSlot::Body).cloned());
	if let Some(chest) = e.get::<HorseChest>() {
		for (i, item) in chest.0.iter().enumerate().take(slots.saturating_sub(2)) {
			menu = menu.with_item(2 + i, item.clone());
		}
	}
	let menu = menu
		.with_logic(HorseLogic {
			kind: s.kind,
			slots,
		})
		.on_change(move |ctx, _, menu| {
			let Some(e) = ctx.entities.get_mut(entity) else { return };
			e.set_equipment(EquipmentSlot::Saddle, menu.get(0).cloned());
			e.set_equipment(EquipmentSlot::Body, menu.get(1).cloned());
			let chest: Vec<Option<ItemStack>> = (2..menu.size()).map(|i| menu.get(i).cloned()).collect();
			if !chest.is_empty() {
				e.attach(HorseChest(chest));
			}
		});
	ctx.open_menu(player, menu);
}

fn open_from_vehicle(ctx: &mut GameContext, e: &mut VehicleInventoryOpen) {
	if mob_state(ctx, e.vehicle).is_some_and(|s| is_horse_like(s.kind) && s.owner.is_some()) {
		open_inventory(ctx, e.player, e.vehicle);
	}
}

/// Enable the vehicle inventory key (from `MobsPlugin`).
pub(crate) fn enable(ctx: &mut GameContext) {
	ctx.events.on(open_from_vehicle);
}

/// The items that a dead mob drops: its saddle, armor, chest and chest items.
pub(crate) fn death_drops(entity: &Entity) -> Vec<ItemStack> {
	let Some(s) = entity.get::<MobState>() else { return Vec::new() };
	if !is_horse_like(s.kind) {
		return Vec::new();
	}
	let mut items: Vec<ItemStack> = [EquipmentSlot::Saddle, EquipmentSlot::Body].iter().filter_map(|slot| entity.equipment().get(*slot).cloned()).collect();
	if s.chest {
		items.extend(ItemStack::of("chest"));
	}
	if let Some(chest) = entity.get::<HorseChest>() {
		items.extend(chest.0.iter().flatten().cloned());
	}
	items
}

/// Save the chest items (into the mob NBT).
pub(crate) fn save_chest(entity: &Entity, nbt: &mut NbtCompound) {
	let Some(chest) = entity.get::<HorseChest>() else { return };
	let mut list = NbtList::new();
	for item in &chest.0 {
		let tag = item.as_ref().map_or_else(NbtCompound::new_no_name, |i| i.to_nbt());
		let _ = list.add(tag);
	}
	nbt.add("chest", list);
}

/// Load the chest items.
pub(crate) fn load_chest(entity: &mut Entity, nbt: &NbtCompound) {
	let Some(NbtTag::List(list)) = nbt.get("chest") else { return };
	let items = list
		.list
		.iter()
		.map(|tag| match tag {
			NbtTag::Compound(c) if !c.is_empty() => ItemStack::from_nbt(c),
			_ => None,
		})
		.collect();
	entity.attach(HorseChest(items));
}

// ---------------------------------------------------------------------------------------------
// Breeding
// ---------------------------------------------------------------------------------------------

/// True if two kinds can breed together: the same kind, or a horse and a donkey.
pub fn can_mate(a: MobKind, b: MobKind) -> bool {
	a == b || matches!((a, b), (MobKind::Horse, MobKind::Donkey) | (MobKind::Donkey, MobKind::Horse))
}

/// The kind of the baby of two parents: a horse and a donkey make a mule.
pub fn offspring_kind(a: MobKind, b: MobKind) -> MobKind {
	if a != b && can_mate(a, b) { MobKind::Mule } else { a }
}

/// Vanilla `AbstractHorse.createOffspringAttribute`.
pub fn offspring_attribute(a: f64, b: f64, min: f64, max: f64, random: &mut Random) -> f64 {
	let (a, b) = (a.clamp(min, max), b.clamp(min, max));
	let margin = 0.15 * (max - min);
	let spread = (a - b).abs() + margin * 2.0;
	let mean = (a + b) / 2.0;
	let r = (random.float() + random.float() + random.float()) / 3.0 - 0.5;
	let mut v = mean + spread * r;
	if v > max {
		v = max - (v - max);
	} else if v < min {
		v = min + (min - v);
	}
	v.clamp(min, max)
}

/// Give a baby the stats of its parents.
pub(crate) fn inherit(baby: &mut Entity, a: &MobState, b: &MobState, a_health: f32, b_health: f32, random: &mut Random) {
	let Some(kind) = baby.get::<MobState>().map(|s| s.kind) else { return };
	if !is_horse_like(kind) || kind == MobKind::Camel {
		return;
	}
	let health = offspring_attribute(a_health as f64, b_health as f64, 15.0, 30.0, random) as f32;
	let jump = offspring_attribute(a.jump as f64, b.jump as f64, 0.4, 1.0, random) as f32;
	let speed = offspring_attribute(a.speed as f64, b.speed as f64, 0.1125, 0.3375, random) as f32;
	let strength = if is_llama(kind) {
		let mut max = a.strength.max(b.strength).max(1) as u32;
		if random.float() < 0.03 {
			max += 1;
		}
		(1 + random.below(max)).min(5) as u8
	} else {
		0
	};
	let variant = if kind == MobKind::Horse {
		let color = match random.below(9) {
			0..4 => a.variant & 0xFF,
			4..8 => b.variant & 0xFF,
			_ => random.below(7) as i32,
		};
		let markings = match random.below(5) {
			0..2 => a.variant >> 8,
			2..4 => b.variant >> 8,
			_ => random.below(5) as i32,
		};
		Some(color | (markings << 8))
	} else if is_llama(kind) {
		Some(if random.below(2) == 0 { a.variant } else { b.variant })
	} else {
		None
	};
	if let Some(s) = baby.get_mut::<MobState>() {
		s.speed = speed;
		s.jump = jump;
		s.strength = strength;
		if let Some(v) = variant {
			s.variant = v;
		}
	}
	if let Some(h) = baby.health_mut() {
		h.set_max(health);
		h.set(health);
	}
	apply_metadata(baby);
	super::variants::apply_metadata(baby);
}

//! The body of a bot: its client. It reads the packets of the server from its local connection
//! and does what a vanilla client does with them (it confirms teleports, takes knockback,
//! answers keep-alives, asks for chunks and respawns), and it turns the controls of each tick
//! into the packets of a vanilla client, in the vanilla order: the view, the hotbar, the item
//! use, the attack, then the movement.
//!
//! The server sees a normal client: the position comes from movement packets, the sprint from
//! Player Command, the keys from Player Input, and a hit is an Attack packet and a swing. So the
//! server rules (reach checks, attack cooldowns, critical hits, fall damage, events) work for
//! bots as for players.

use crate::controls::{Aim, Controls, ItemAction, Movement, keys_for};
use crate::gear::{self, CombatStyle};
use crate::movement::{Motion, MoveInput, box_distance};
use crate::skill::Skill;
use scaffolding_core::entity::ai::{Random, bounding_box};
use scaffolding_core::network::Outbound;
use scaffolding_core::network::local::LocalConnection;
use scaffolding_core::player::gamemode::GameMode;
use scaffolding_core::sandstone::protocol::game::player::ClientStatusAction;
use scaffolding_core::sandstone::protocol::packets::packet_parts::block::BlockFace;
use scaffolding_core::sandstone::protocol::packets::packet_parts::player::{PlayerActionStatus, UseItemHand};
use scaffolding_core::sandstone::protocol::packets::packet_parts::{PlayerCommandAction, PlayerInputFlags, PlayerPositionFlags};
use scaffolding_core::sandstone::protocol::packets::{
	AttackPacket, ChatCommandPacket, ChatMessagePacket, ChunkBatchReceivedPacket, ClientCommandPacket, CloseContainerServerPacket, ConfirmTeleportPacket, Packet, PlayerActionPacket,
	PlayerCommandPacket, PlayerInputPacket, PunchPacket, ServerboundKeepAlivePacket, SetHeldItemServerPacket, SetPlayerMovementFlagsPacket, SetPlayerPositionPacket, SetPlayerPositionRotationPacket,
	SetPlayerRotationPacket, UseItemPacket,
};
use scaffolding_core::sandstone::protocol::serialization::serializer_types::PrefixedOptional;
use scaffolding_core::sandstone::protocol_types::datatypes::game_types::Position;
use scaffolding_core::sandstone::protocol_types::datatypes::var_types::VarInt;
use scaffolding_core::sandstone::util::java::bitset::BitSet;
use scaffolding_core::{EntityRef, GameContext, Hand, PlayerId, Vec3};
use std::collections::VecDeque;

/// The chunks for each tick that the client asks for (vanilla clients ask for 7 to 100).
const CHUNK_RATE: f32 = 64.0;
/// A position packet goes out at least every 20 ticks, as in vanilla.
const POSITION_REMINDER_TICKS: u32 = 20;
/// The vanilla limit for chat messages.
const MAX_CHAT_LENGTH: usize = 256;

/// What the client sent last, for the vanilla rules of the movement packets.
#[derive(Debug, Clone, Default)]
struct Sent {
	position: Vec3,
	yaw: f32,
	pitch: f32,
	on_ground: bool,
	collision: bool,
	ticks_since_position: u32,
	input: Option<PlayerInputFlags>,
	sprinting: bool,
	/// The Y of the last two position packets, to know whether the server sees a fall.
	previous_y: f64,
}

/// The client of a bot. See the module documentation.
pub(crate) struct Body {
	pub conn: LocalConnection,
	/// The player of the bot, after the join.
	pub player: Option<PlayerId>,
	/// The protocol entity ID of the player (from Login).
	pub entity_id: i32,
	pub motion: Motion,
	pub yaw: f32,
	pub pitch: f32,
	pub aim: Aim,
	/// True after the first teleport of the server: the client knows its position.
	pub ready: bool,
	sent: Sent,
	/// The sprint state of the client.
	pub sprinting: bool,
	pub sneaking: bool,
	/// The keep-alive answers that wait for the ping of the bot: (tick, ID).
	keep_alives: VecDeque<(u64, i64)>,
	sequence: i32,
	/// The ticks since the last attack packet or the last change of the held item (the server
	/// counts the attack strength from this).
	pub ticks_since_attack: u64,
	/// The ticks since the last swing (a hit or a miss).
	pub ticks_since_swing: u64,
	/// The hand that uses an item, and the tick when the use started.
	pub using: Option<(Hand, u64)>,
	/// The tick of the death, while the bot is dead.
	died_at: Option<u64>,
	respawn_asked: Option<u64>,
	/// The tick when the server opened a menu for the bot.
	menu_since: Option<u64>,
	/// Behaviors that use menus keep them open.
	pub keep_menu: bool,
	/// The tick of the last knockback (a velocity from the server).
	pub last_knockback: Option<u64>,
	/// Ticks until the bot sprints again after a sprint hit (a late W-tap).
	sprint_block: u32,
	/// The tick of the last attack packet that the bot sent, and its target.
	pub last_attack: Option<(EntityRef, u64)>,
	/// The tick of the respawn (or the join), for the home of the bot.
	pub spawned_at: Option<u64>,
	/// The game mode that the server gave.
	pub game_mode: GameMode,
	/// The server said that the player may fly (Player Abilities).
	pub may_fly: bool,
	/// The number of times the client respawned or joined, so that the brain sees a new life.
	pub lives: u32,
}

impl Body {
	pub fn new(conn: LocalConnection) -> Self {
		Self {
			conn,
			player: None,
			entity_id: 0,
			motion: Motion::new(Vec3::default()),
			yaw: 0.0,
			pitch: 0.0,
			aim: Aim::default(),
			ready: false,
			sent: Sent::default(),
			sprinting: false,
			sneaking: false,
			keep_alives: VecDeque::new(),
			sequence: 0,
			ticks_since_attack: 1_000,
			ticks_since_swing: 1_000,
			using: None,
			died_at: None,
			respawn_asked: None,
			menu_since: None,
			keep_menu: false,
			last_knockback: None,
			sprint_block: 0,
			last_attack: None,
			spawned_at: None,
			game_mode: GameMode::Survival,
			may_fly: false,
			lives: 0,
		}
	}

	pub fn eye(&self) -> Vec3 {
		self.motion.eye()
	}

	/// Read the packets of the server. `ping_ticks` delays the keep-alive answers.
	pub fn receive(&mut self, ctx: &GameContext, ping_ticks: u64) {
		if self.player.is_none() {
			self.player = self.conn.player(ctx);
		}
		let now = ctx.tick;
		while let Some(message) = self.conn.receive() {
			let Outbound::Packet(packet) = message else { continue };
			self.handle(packet, now, ping_ticks);
		}
		while self.keep_alives.front().is_some_and(|(due, _)| *due <= now) {
			if let Some((_, id)) = self.keep_alives.pop_front() {
				self.conn.send(ServerboundKeepAlivePacket::new(id));
			}
		}
	}

	fn handle(&mut self, packet: Packet, now: u64, ping_ticks: u64) {
		match packet {
			Packet::LoginInfo(p) => {
				self.entity_id = p.entity_id;
				self.ready = false;
				self.lives += 1;
			}
			Packet::Respawn(_) => {
				// The client makes a new player: no velocity, no sprint, and the position comes
				// with the next teleport.
				self.motion.velocity = Vec3::default();
				self.sprinting = false;
				self.sent.sprinting = false;
				self.sent.input = None;
				self.using = None;
				self.died_at = None;
				self.respawn_asked = None;
				self.ready = false;
				self.lives += 1;
			}
			Packet::SyncPlayerPosition(p) => {
				let f = &p.flags;
				let old = self.motion.position;
				let position = Vec3::new(
					if f.relative_x() {
						old.x + p.x
					} else {
						p.x
					},
					if f.relative_y() {
						old.y + p.y
					} else {
						p.y
					},
					if f.relative_z() {
						old.z + p.z
					} else {
						p.z
					},
				);
				let yaw = if f.relative_yaw() {
					self.yaw + p.yaw
				} else {
					p.yaw
				};
				let pitch = if f.relative_pitch() {
					self.pitch + p.pitch
				} else {
					p.pitch
				};
				let v = self.motion.velocity;
				let velocity = Vec3::new(
					if f.relative_velocity_x() {
						v.x + p.velocity_x
					} else {
						p.velocity_x
					},
					if f.relative_velocity_y() {
						v.y + p.velocity_y
					} else {
						p.velocity_y
					},
					if f.relative_velocity_z() {
						v.z + p.velocity_z
					} else {
						p.velocity_z
					},
				);
				self.motion.teleport(position, velocity);
				self.yaw = scaffolding_core::entity::ai::wrap_degrees(yaw);
				self.pitch = pitch.clamp(-90.0, 90.0);
				// The vanilla client confirms, then sends the position and the look.
				self.conn.send(ConfirmTeleportPacket::new(p.teleport_id, position.x, position.y, position.z, self.yaw, self.pitch));
				self.conn.send(SetPlayerPositionRotationPacket::new(
					position.x,
					position.y,
					position.z,
					self.yaw,
					self.pitch,
					PlayerPositionFlags::new(false, false),
				));
				self.motion.on_ground = false;
				self.sent.position = position;
				self.sent.previous_y = position.y;
				self.sent.yaw = self.yaw;
				self.sent.pitch = self.pitch;
				self.sent.on_ground = false;
				self.sent.ticks_since_position = 0;
				if !self.ready {
					self.spawned_at = Some(now);
				}
				self.ready = true;
			}
			Packet::SetEntityVelocity(p) if p.entity_id.0 == self.entity_id => {
				self.motion.velocity = Vec3::new(p.velocity.x, p.velocity.y, p.velocity.z);
				self.last_knockback = Some(now);
			}
			Packet::ClientboundKeepAlive(p) => self.keep_alives.push_back((now + ping_ticks, p.keep_alive_id)),
			Packet::ChunkBatchFinished(_) => {
				self.conn.send(ChunkBatchReceivedPacket::new(CHUNK_RATE));
			}
			Packet::CombatDeath(p) if p.id.0 == self.entity_id => {
				self.died_at.get_or_insert(now);
			}
			Packet::PlayerAbilities(p) => {
				self.may_fly = p.flags.allow_flying();
				self.motion.flying = p.flags.flying();
			}
			_ => {}
		}
	}

	/// Run the controls of one tick: the view, the hotbar, the item use, the attack, the
	/// movement and the packets.
	pub fn act(&mut self, ctx: &GameContext, controls: &mut Controls, skill: &Skill, style: CombatStyle, rng: &mut Random) {
		let now = ctx.tick;
		self.ticks_since_attack = self.ticks_since_attack.saturating_add(1);
		self.ticks_since_swing = self.ticks_since_swing.saturating_add(1);
		self.sprint_block = self.sprint_block.saturating_sub(1);
		let Some(player_id) = self.player else { return };
		let Some(player) = ctx.players.get(player_id) else { return };
		if !self.ready {
			return;
		}
		self.game_mode = player.game_mode;

		// The death screen: wait a moment like a player, then press "Respawn".
		if player.is_dead() {
			let died = *self.died_at.get_or_insert(now);
			let wait = 15 + (self.entity_id.unsigned_abs() as u64 % 30);
			if now.saturating_sub(died) >= wait && self.respawn_asked.is_none_or(|t| now.saturating_sub(t) >= 40) {
				self.conn.send(ClientCommandPacket::new(ClientStatusAction::PerformRespawn));
				self.respawn_asked = Some(now);
			}
			return;
		}
		self.died_at = None;

		// A menu of the server: a bot closes it after a short look, unless a behavior uses it.
		let window = player.window_id();
		if window != 0 && !self.keep_menu {
			let since = *self.menu_since.get_or_insert(now);
			if now.saturating_sub(since) >= 10 + (self.entity_id.unsigned_abs() as u64 % 20) {
				self.conn.send(CloseContainerServerPacket::new(VarInt(window as i32)));
				self.menu_since = None;
			}
		} else if window == 0 {
			self.menu_since = None;
		}

		match player.game_mode {
			GameMode::Spectator => {
				self.motion.flying = true;
				self.motion.no_clip = true;
			}
			_ => {
				self.motion.no_clip = false;
				if !player.can_fly() {
					self.motion.flying = false;
				}
			}
		}

		// 1. The view.
		let (yaw, pitch) = self.aim.turn(controls.look, controls.precise, self.eye(), (self.yaw, self.pitch), skill, rng);
		self.yaw = yaw;
		self.pitch = pitch;

		// 2. The hotbar. A new item resets the attack charge and stops the item use.
		if let Some(slot) = controls.hotbar.filter(|s| *s < 9)
			&& slot != player.held_slot()
		{
			self.conn.send(SetHeldItemServerPacket::new(slot as i16));
			self.ticks_since_attack = 0;
			self.using = None;
		}

		// 3. The item use. The server ends some uses itself (food after its use time).
		if let Some((_, start)) = self.using
			&& now.saturating_sub(start) > 3
			&& !player.is_using_item()
		{
			self.using = None;
		}
		match controls.item {
			ItemAction::Use(hand) if self.using.is_none() => {
				self.sequence = self.sequence.wrapping_add(1);
				let hand_id = match hand {
					Hand::Main => UseItemHand::MainHand,
					Hand::Off => UseItemHand::OffHand,
				};
				self.conn.send(UseItemPacket::new(hand_id, VarInt(self.sequence), self.yaw, self.pitch));
				self.using = Some((hand, now));
			}
			ItemAction::Release => {
				if self.using.take().is_some() {
					self.conn.send(PlayerActionPacket::new(
						PlayerActionStatus::ShootArrowOrFinishEating,
						Position::new(0, 0, 0),
						BlockFace::Bottom,
						VarInt(0),
					));
				}
				controls.item = ItemAction::Keep;
			}
			_ => {}
		}

		// 4. The attack, or a swing at nothing. A player cannot attack while it uses an item.
		if self.using.is_none() {
			if let Some(target) = controls.attack {
				let held = player.item_in_hand(Hand::Main);
				let reach = skill.reach.min(crate::skill::VANILLA_REACH + 0.5);
				let in_reach = bounding_box(ctx, target).is_some_and(|b| box_distance(self.eye(), &b) <= reach);
				let network_id = match target {
					EntityRef::Player(id) => ctx.players.get(id).map(|p| p.entity_id()),
					EntityRef::Entity(id) => ctx.entities.get(id).map(|e| e.network_id()),
				};
				match network_id {
					Some(id) if in_reach && player.can_see(target) => {
						let strength = gear::attack_strength(self.ticks_since_attack, held, style);
						self.conn.send(AttackPacket::new(VarInt(id)));
						self.conn.send(PunchPacket::new());
						self.ticks_since_attack = 0;
						self.ticks_since_swing = 0;
						self.last_attack = Some((target, now));
						// The vanilla client: a sprint hit with knockback slows the attacker and
						// stops its sprint.
						if self.sent.sprinting && strength > 0.9 {
							self.motion.velocity.x *= 0.6;
							self.motion.velocity.z *= 0.6;
							self.sprinting = false;
							if !rng.chance(skill.sprint_resets as f64) {
								self.sprint_block = 4 + rng.below(10);
							}
						}
					}
					_ => {
						self.conn.send(PunchPacket::new());
						self.ticks_since_swing = 0;
					}
				}
			} else if controls.swing {
				self.conn.send(PunchPacket::new());
				self.ticks_since_swing = 0;
			}
		}

		// 5. The movement.
		let (forward, strafe) = match controls.movement {
			Movement::Stop => (0, 0),
			Movement::Direction(direction) => keys_for(direction, self.yaw),
			Movement::Keys {
				forward,
				strafe,
			} => (forward.signum(), strafe.signum()),
		};
		let hungry = player.food() <= 6 && !player.can_fly();
		let using = self.using.is_some();
		let may_sprint = controls.sprint && forward > 0 && !controls.sneak && !using && !hungry && self.sprint_block == 0;
		if may_sprint && !self.motion.horizontal_collision {
			self.sprinting = true;
		} else if !may_sprint || self.motion.horizontal_collision {
			self.sprinting = false;
		}
		self.sneaking = controls.sneak && !self.motion.flying;
		let input = MoveInput {
			forward: forward as f32,
			strafe: strafe as f32,
			jump: controls.jump,
			sprint: self.sprinting,
			sneak: self.sneaking,
			using_item: using,
		};
		let moved = ctx.instances.get(player.instance()).is_some_and(|instance| self.motion.tick(instance, &input, self.yaw));

		// 6. The packets: the keys, the sprint, then the position, as the vanilla client.
		let flags = PlayerInputFlags::new(forward > 0, forward < 0, strafe > 0, strafe < 0, controls.jump, self.sneaking, self.sprinting);
		if self.sent.input != Some(flags) {
			self.conn.send(PlayerInputPacket::new(flags));
			self.sent.input = Some(flags);
		}
		if self.sprinting != self.sent.sprinting {
			let action = if self.sprinting {
				PlayerCommandAction::StartSprinting
			} else {
				PlayerCommandAction::StopSprinting
			};
			self.conn.send(PlayerCommandPacket::new(VarInt(self.entity_id), action, VarInt(0)));
			self.sent.sprinting = self.sprinting;
		}
		if moved {
			self.send_movement();
		}

		// 7. Chat and commands.
		for message in controls.chat.drain(..) {
			self.say(&message);
		}
	}

	/// The vanilla `LocalPlayer.sendPosition`: the position when it moved (or every 20 ticks),
	/// the look when it turned, else the flags when they changed.
	fn send_movement(&mut self) {
		let m = &self.motion;
		let p = m.position;
		let d = (p.x - self.sent.position.x).powi(2) + (p.y - self.sent.position.y).powi(2) + (p.z - self.sent.position.z).powi(2);
		self.sent.ticks_since_position += 1;
		let moved = d > 2.0e-4 * 2.0e-4 || self.sent.ticks_since_position >= POSITION_REMINDER_TICKS;
		let turned = self.yaw != self.sent.yaw || self.pitch != self.sent.pitch;
		let flags = PlayerPositionFlags::new(m.on_ground, m.horizontal_collision);
		if moved && turned {
			self.conn.send(SetPlayerPositionRotationPacket::new(p.x, p.y, p.z, self.yaw, self.pitch, flags));
		} else if moved {
			self.conn.send(SetPlayerPositionPacket::new(p.x, p.y, p.z, flags));
		} else if turned {
			self.conn.send(SetPlayerRotationPacket::new(self.yaw, self.pitch, flags));
		} else if m.on_ground != self.sent.on_ground || m.horizontal_collision != self.sent.collision {
			self.conn.send(SetPlayerMovementFlagsPacket::new(flags));
		}
		if moved {
			self.sent.previous_y = self.sent.position.y;
			self.sent.position = p;
			self.sent.ticks_since_position = 0;
		}
		if turned {
			self.sent.yaw = self.yaw;
			self.sent.pitch = self.pitch;
		}
		self.sent.on_ground = m.on_ground;
		self.sent.collision = m.horizontal_collision;
	}

	/// True if the server sees the bot fall now (the last position packets went down, off the
	/// ground): an attack now is a critical hit.
	pub fn server_sees_fall(&self) -> bool {
		!self.sent.on_ground && self.sent.position.y < self.sent.previous_y && !self.motion.flying
	}

	/// True if the server thinks that the bot sprints.
	pub fn server_sees_sprint(&self) -> bool {
		self.sent.sprinting
	}

	/// Send a chat message, or a command if it starts with `/`. Text that vanilla would refuse
	/// (too long, or with section signs or control characters) is cut or cleaned.
	pub fn say(&mut self, message: &str) {
		let clean: String = message.chars().filter(|c| *c != '\u{a7}' && *c >= ' ' && *c != '\u{7f}').take(MAX_CHAT_LENGTH).collect();
		if clean.trim().is_empty() {
			return;
		}
		if let Some(command) = clean.strip_prefix('/') {
			self.conn.send(ChatCommandPacket::new(command.to_string()));
		} else {
			self.conn.send(ChatMessagePacket::new(clean, 0, 0, PrefixedOptional::new(None), VarInt(0), scaffolding_core::sandstone::util::java::bitset::FixedBitSet(BitSet::new(20)), 0));
		}
	}
}

//! Bots that look and act like players: they fill minigame matches when not enough players
//! wait, fight in PvP, kill mobs, and do any activity that a plugin programs.
//!
//! # A bot is a player
//!
//! Each bot is a real player on a local connection in the server process
//! (`GameContext::connect_local`). Its client (the body) sends the packets of a vanilla client:
//! movement, sprint, Player Input, attacks and swings, item use, hotbar changes and chat. So all
//! plugins see a bot as a player: it is in the tab list, it fires `PlayerJoin`, `PlayerMove`,
//! `PlayerAttackEntity` and the other events, it takes damage and knockback from the PvP rules,
//! it joins queues, and it obeys the reach and attack cooldown checks. Use `is_bot` to tell a
//! bot from a player.
//!
//! The body simulates the movement of a vanilla client (walk, sprint, jump, swim, climb) with
//! the collision of the core, and confirms the teleports and the knockback of the server.
//!
//! # The mind
//!
//! A bot sees only what its client shows, late by its reaction time (`perception`). It chooses a
//! behavior in each tick by utility (`brain`): `spectate`, `eat`, `flee`, `fight`, `order`,
//! `collect` and `wander`. The fight (`combat`) uses the techniques of players: strafes, critical
//! hits, sprint resets, spacing while the attack charges, shields and bows. Its aim turns at a
//! limited speed with errors (`controls::Aim`). The `Skill` sets how well it plays (from
//! `Skill::novice` to `Skill::expert`) and the `Personality` how it acts (aggression, when it
//! runs, chat, idle fidgets).
//!
//! # Use
//!
//! ```ignore
//! Server::builder(config).plugin(BotsPlugin::new())
//!
//! // In a plugin:
//! let bot = bots::spawn(ctx, BotSpec::new().skill(Skill::level(0.7)).targets(Targets::everyone()))?;
//! bots::set_order(ctx, bot, Order::Follow(player.into()));
//! ```
//!
//! A plugin programs a new activity with a `Behavior` (`add_behavior` for one bot, or
//! `add_default_behavior` for all new bots), changes who the bots fight with `add_relation`,
//! and gives orders with `set_order`. The `/bot` command (permission `scaffolding.command.bot`,
//! level 2) adds, removes and commands bots in game.
//!
//! With the `minigame` feature, `minigame::MinigameBots` fills the matches of
//! `scaffolding-minigame` with bots.
//!
//! The `scaffolding` crate has it as `scaffolding::bots` with the `bots` feature.

pub mod behaviors;
mod body;
pub mod brain;
pub mod chatter;
pub mod combat;
mod commands;
pub mod controls;
pub mod events;
pub mod gear;
#[cfg(feature = "minigame")]
pub mod minigame;
pub mod movement;
pub mod names;
pub mod navigation;
pub mod perception;
pub mod skill;

pub use brain::{Behavior, BotContext};
pub use chatter::Moment;
pub use events::{BotJoin, BotLeave, BotTargetChange};
pub use gear::CombatStyle;
pub use navigation::Steer;
pub use perception::{Relation, RelationFn, Senses, Targets};
pub use skill::{Personality, Skill};

use crate::body::Body;
use crate::brain::Brain;
use crate::chatter::Chatter;
use crate::controls::Controls;
use crate::navigation::Pathing;
use crate::perception::Memory;
use log::{debug, warn};
use scaffolding_core::entity::ai::Random;
use scaffolding_core::event::{EntityDamage, EntityDeath, PlayerJoin, PlayerLeave, PlayerPreJoin, Priority, ServerTick};
use scaffolding_core::network::local::{LocalConnectError, is_valid_name};
use scaffolding_core::network::login::GameProfile;
use scaffolding_core::player::gamemode::GameMode;
use scaffolding_core::plugin::Plugin;
use scaffolding_core::{EntityRef, GameContext, InstanceId, PlayerId, Skin, Vec3};
use slotmap::{SlotMap, new_key_type};
use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;

new_key_type! {
	/// The ID of a bot. It stays valid while the bot exists, also over its deaths.
	pub struct BotId;
}

/// What a plugin tells a bot to do. The fight and the other urgent behaviors (eat, flee) still
/// run when they matter more, except as the order says.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum Order {
	/// No order: the bot fights, collects items and wanders by itself.
	#[default]
	None,
	/// Stand at the place and look around.
	Idle,
	/// Walk to a point and stay there.
	GoTo(Vec3),
	/// Stay near a player or an entity.
	Follow(EntityRef),
	/// Stay near a point, and fight only the enemies near it.
	Guard { center: Vec3, radius: f64 },
	/// Walk between points, in a loop.
	Patrol(Vec<Vec3>),
	/// Fight this player or entity (also a friend or a neutral one) until it dies or leaves.
	Attack(EntityRef),
}

/// A function that tells whether a player is a spectator for the bots: a bot that is a
/// spectator only watches, and bots do not fight spectators.
pub type SpectatorFn = Arc<dyn Fn(&GameContext, PlayerId) -> bool + Send + Sync>;

/// A function that makes a behavior for each new bot.
pub type BehaviorFactory = Arc<dyn Fn() -> Box<dyn Behavior> + Send + Sync>;

/// How to make a bot. All fields have defaults: a random name, a casual skill with small random
/// changes, a random personality, and the default spawn point of the server.
pub struct BotSpec {
	/// The name. `None` gives a random name that no player has.
	pub name: Option<String>,
	pub skin: Option<Skin>,
	/// The skill. `None` gives `Skill::casual` with random changes.
	pub skill: Option<Skill>,
	/// The personality. `None` gives a random personality.
	pub personality: Option<Personality>,
	pub targets: Targets,
	pub order: Order,
	/// The instance and the position of the join. `None` lets the `PlayerPreJoin` listeners
	/// choose, as for players.
	pub spawn: Option<(InstanceId, Vec3)>,
	/// The game mode of the join. `None` lets the `PlayerPreJoin` listeners choose.
	pub game_mode: Option<GameMode>,
	/// A free tag, for example the name of the plugin that owns the bot.
	pub tag: Option<String>,
	/// Extra behaviors of this bot.
	pub behaviors: Vec<Box<dyn Behavior>>,
	/// The seed of the random numbers of the bot. `None` gives a new seed.
	pub seed: Option<u64>,
}

impl Default for BotSpec {
	fn default() -> Self {
		Self {
			name: None,
			skin: None,
			skill: None,
			personality: None,
			targets: Targets::default(),
			order: Order::None,
			spawn: None,
			game_mode: None,
			tag: None,
			behaviors: Vec::new(),
			seed: None,
		}
	}
}

impl BotSpec {
	pub fn new() -> Self {
		Self::default()
	}

	pub fn name(mut self, name: impl Into<String>) -> Self {
		self.name = Some(name.into());
		self
	}

	pub fn skin(mut self, skin: Skin) -> Self {
		self.skin = Some(skin);
		self
	}

	pub fn skill(mut self, skill: Skill) -> Self {
		self.skill = Some(skill);
		self
	}

	pub fn personality(mut self, personality: Personality) -> Self {
		self.personality = Some(personality);
		self
	}

	pub fn targets(mut self, targets: Targets) -> Self {
		self.targets = targets;
		self
	}

	pub fn order(mut self, order: Order) -> Self {
		self.order = order;
		self
	}

	pub fn spawn(mut self, instance: InstanceId, position: Vec3) -> Self {
		self.spawn = Some((instance, position));
		self
	}

	pub fn game_mode(mut self, game_mode: GameMode) -> Self {
		self.game_mode = Some(game_mode);
		self
	}

	pub fn tag(mut self, tag: impl Into<String>) -> Self {
		self.tag = Some(tag.into());
		self
	}

	pub fn behavior(mut self, behavior: impl Behavior) -> Self {
		self.behaviors.push(Box::new(behavior));
		self
	}

	pub fn seed(mut self, seed: u64) -> Self {
		self.seed = Some(seed);
		self
	}
}

/// Why `spawn` did not make a bot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SpawnError {
	/// `BotsPlugin` is not on the server.
	NotEnabled,
	/// The server has `BotsPlugin::max_bots` bots.
	TooManyBots,
	/// The local connection failed (a bad name, a name that is online, no game loop).
	Connect(LocalConnectError),
}

impl fmt::Display for SpawnError {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		match self {
			SpawnError::NotEnabled => write!(f, "BotsPlugin is not enabled"),
			SpawnError::TooManyBots => write!(f, "the server has the most bots that it allows"),
			SpawnError::Connect(e) => write!(f, "{e}"),
		}
	}
}

impl std::error::Error for SpawnError {}

impl From<LocalConnectError> for SpawnError {
	fn from(e: LocalConnectError) -> Self {
		SpawnError::Connect(e)
	}
}

/// What other plugins can read about a bot.
#[derive(Debug, Clone)]
pub struct BotInfo {
	pub name: String,
	/// The player of the bot, after the join (the tick after `spawn`).
	pub player: Option<PlayerId>,
	pub skill: Skill,
	pub personality: Personality,
	pub targets: Targets,
	pub order: Order,
	pub tag: Option<String>,
	/// The behavior that runs now.
	pub behavior: Option<String>,
	/// The tick of `spawn`.
	pub created: u64,
}

/// The state of a bot that the game loop changes in each tick.
struct Mind {
	body: Body,
	brain: Brain,
	memory: Memory,
	senses: Senses,
	pathing: Pathing,
	controls: Controls,
	rng: Random,
	chatter: Chatter,
	spawn: Option<(InstanceId, Vec3)>,
	game_mode: Option<GameMode>,
	/// The value of `Body::lives` that the mind saw last.
	lives: u32,
	joined: bool,
	/// A number from 0 to 3 that spreads the scans of the bots over the ticks.
	phase: u64,
}

struct Slot {
	info: BotInfo,
	/// `None` while the bot runs its tick (the mind is out of the registry).
	mind: Option<Box<Mind>>,
}

/// The settings of `BotsPlugin`.
#[derive(Clone)]
struct Config {
	style: CombatStyle,
	max_bots: usize,
}

/// The bots of the server: a resource.
struct Registry {
	bots: SlotMap<BotId, Slot>,
	by_player: HashMap<PlayerId, BotId>,
	/// The bots that wait for their join, by name (lower case).
	joining: HashMap<String, BotId>,
	config: Config,
	relations: Vec<RelationFn>,
	spectators: Vec<SpectatorFn>,
	factories: Vec<BehaviorFactory>,
}

/// The plugin of the bots. See the crate documentation.
pub struct BotsPlugin {
	config: Config,
	commands: bool,
	relations: Vec<RelationFn>,
}

impl Default for BotsPlugin {
	fn default() -> Self {
		Self {
			config: Config {
				style: CombatStyle::Modern,
				max_bots: 200,
			},
			commands: true,
			relations: Vec::new(),
		}
	}
}

impl BotsPlugin {
	pub fn new() -> Self {
		Self::default()
	}

	/// The combat rules of the server, so that the bots time their hits right. Use
	/// `CombatStyle::Legacy` with the legacy combat of `scaffolding-vanilla`. The default is
	/// `CombatStyle::Modern`.
	pub fn combat_style(mut self, style: CombatStyle) -> Self {
		self.config.style = style;
		self
	}

	/// The most bots at one time. The default is 200.
	pub fn max_bots(mut self, max: usize) -> Self {
		self.config.max_bots = max;
		self
	}

	/// Register the `/bot` command. The default is true.
	pub fn commands(mut self, commands: bool) -> Self {
		self.commands = commands;
		self
	}

	/// Add a function that decides the relation of a bot to a player or a mob (see
	/// `add_relation`).
	pub fn relation(mut self, relation: impl Fn(&GameContext, PlayerId, EntityRef) -> Option<Relation> + Send + Sync + 'static) -> Self {
		self.relations.push(Arc::new(relation));
		self
	}
}

impl Plugin for BotsPlugin {
	fn name(&self) -> &str {
		"bots"
	}

	fn on_enable(&mut self, ctx: &mut GameContext) {
		ctx.resources.insert(Registry {
			bots: SlotMap::with_key(),
			by_player: HashMap::new(),
			joining: HashMap::new(),
			config: self.config.clone(),
			relations: std::mem::take(&mut self.relations),
			spectators: Vec::new(),
			factories: Vec::new(),
		});
		ctx.events.listen::<PlayerPreJoin>().priority(Priority::HIGHEST).handle(pre_join);
		ctx.events.listen::<PlayerJoin>().priority(Priority::LOWEST).handle(|ctx, e| on_join(ctx, e.player));
		ctx.events.listen::<PlayerLeave>().priority(Priority::MONITOR).handle(|ctx, e| on_leave(ctx, e.player.id));
		ctx.events.listen::<EntityDamage>().priority(Priority::MONITOR).ignore_cancelled().handle(|ctx, e| on_damage(ctx, e));
		ctx.events.listen::<EntityDeath>().priority(Priority::MONITOR).ignore_cancelled().handle(|ctx, e| on_death(ctx, e));
		// NORMAL: the plugins that change the world in LOW or HIGH see the bots act in the same
		// tick as the players.
		ctx.events.listen::<ServerTick>().priority(Priority::NORMAL).handle(|ctx, _| tick(ctx));
		if self.commands {
			commands::register(ctx);
		}
	}

	fn on_disable(&mut self, ctx: &mut GameContext) {
		remove_all(ctx);
	}
}

/// The built-in behaviors of a new bot.
fn default_behaviors() -> Vec<Box<dyn Behavior>> {
	vec![
		Box::new(behaviors::Spectate::default()),
		Box::new(behaviors::Eat::default()),
		Box::new(behaviors::Flee::default()),
		Box::new(combat::Fight::default()),
		Box::new(behaviors::FollowOrder::default()),
		Box::new(behaviors::Collect::default()),
		Box::new(behaviors::Wander::default()),
	]
}

/// Make a bot. It joins in the next tick (`BotJoin` fires then).
pub fn spawn(ctx: &mut GameContext, spec: BotSpec) -> Result<BotId, SpawnError> {
	let (count, max, factories) = match ctx.resources.get::<Registry>() {
		Some(r) => (r.bots.len(), r.config.max_bots, r.factories.clone()),
		None => return Err(SpawnError::NotEnabled),
	};
	if count >= max {
		return Err(SpawnError::TooManyBots);
	}
	let seed = spec.seed.unwrap_or_else(|| Random::from_counter().next_u64());
	let mut rng = Random::new(seed);
	let reserved: Vec<String> = ctx.resources.get::<Registry>().map(|r| r.bots.values().map(|s| s.info.name.clone()).collect()).unwrap_or_default();
	let name = match spec.name {
		Some(name) => name,
		None => names::unused_name(ctx, &mut rng, &reserved),
	};
	if !is_valid_name(&name) {
		return Err(SpawnError::Connect(LocalConnectError::InvalidName(name)));
	}
	if reserved.iter().any(|n| n.eq_ignore_ascii_case(&name)) {
		return Err(SpawnError::Connect(LocalConnectError::AlreadyOnline(name)));
	}
	let mut profile = GameProfile::offline(name.clone());
	if let Some(skin) = &spec.skin {
		profile.properties.push(skin.to_property());
	}
	let conn = ctx.connect_local(profile)?;
	let skill = spec.skill.unwrap_or_else(|| Skill::casual().vary(&mut rng)).sanitized();
	let personality = spec.personality.unwrap_or_else(|| Personality::random(&mut rng)).sanitized();
	let mut behaviors = default_behaviors();
	behaviors.extend(factories.iter().map(|f| f()));
	behaviors.extend(spec.behaviors);
	let phase = rng.below(4) as u64;
	let memory = Memory {
		forced_target: match &spec.order {
			Order::Attack(target) => Some(*target),
			_ => None,
		},
		..Memory::default()
	};
	let mind = Mind {
		body: Body::new(conn),
		brain: Brain::new(behaviors),
		memory,
		senses: Senses::default(),
		pathing: Pathing::default(),
		controls: Controls::default(),
		rng,
		chatter: Chatter::default(),
		spawn: spec.spawn,
		game_mode: spec.game_mode,
		lives: 0,
		joined: false,
		phase,
	};
	let info = BotInfo {
		name: name.clone(),
		player: None,
		skill,
		personality,
		targets: spec.targets,
		order: spec.order,
		tag: spec.tag,
		behavior: None,
		created: ctx.tick,
	};
	let Some(registry) = ctx.resources.get_mut::<Registry>() else {
		return Err(SpawnError::NotEnabled);
	};
	let id = registry.bots.insert(Slot {
		info,
		mind: Some(Box::new(mind)),
	});
	registry.joining.insert(name.to_ascii_lowercase(), id);
	debug!("Bot {name} connects");
	Ok(id)
}

/// Remove a bot: its player leaves. Returns false if the bot does not exist.
pub fn remove(ctx: &mut GameContext, bot: BotId) -> bool {
	let Some(registry) = ctx.resources.get_mut::<Registry>() else { return false };
	let Some(slot) = registry.bots.remove(bot) else { return false };
	if let Some(player) = slot.info.player {
		registry.by_player.remove(&player);
	}
	registry.joining.retain(|_, id| *id != bot);
	// Dropping the mind closes the connection: the player leaves in the next tick.
	drop(slot.mind);
	ctx.fire(&mut BotLeave {
		bot,
		name: slot.info.name,
		player: slot.info.player,
		tag: slot.info.tag,
	});
	true
}

/// Remove all bots.
pub fn remove_all(ctx: &mut GameContext) -> usize {
	let ids = bots(ctx);
	ids.into_iter().filter(|id| remove(ctx, *id)).count()
}

/// Remove the bots with a tag.
pub fn remove_tagged(ctx: &mut GameContext, tag: &str) -> usize {
	let ids: Vec<BotId> = bots(ctx).into_iter().filter(|id| info(ctx, *id).is_some_and(|i| i.tag.as_deref() == Some(tag))).collect();
	ids.into_iter().filter(|id| remove(ctx, *id)).count()
}

/// All bots.
pub fn bots(ctx: &GameContext) -> Vec<BotId> {
	ctx.resources.get::<Registry>().map(|r| r.bots.keys().collect()).unwrap_or_default()
}

/// The number of bots.
pub fn count(ctx: &GameContext) -> usize {
	ctx.resources.get::<Registry>().map_or(0, |r| r.bots.len())
}

pub fn info(ctx: &GameContext, bot: BotId) -> Option<&BotInfo> {
	ctx.resources.get::<Registry>()?.bots.get(bot).map(|s| &s.info)
}

/// The bot with a name (any case).
pub fn find(ctx: &GameContext, name: &str) -> Option<BotId> {
	ctx.resources.get::<Registry>()?.bots.iter().find(|(_, s)| s.info.name.eq_ignore_ascii_case(name)).map(|(id, _)| id)
}

/// The bot of a player.
pub fn bot_of(ctx: &GameContext, player: PlayerId) -> Option<BotId> {
	ctx.resources.get::<Registry>()?.by_player.get(&player).copied()
}

/// True if the player is a bot.
pub fn is_bot(ctx: &GameContext, player: PlayerId) -> bool {
	bot_of(ctx, player).is_some()
}

/// The player of a bot, after its join.
pub fn player_of(ctx: &GameContext, bot: BotId) -> Option<PlayerId> {
	info(ctx, bot)?.player
}

fn slot_mut(ctx: &mut GameContext, bot: BotId) -> Option<&mut Slot> {
	ctx.resources.get_mut::<Registry>()?.bots.get_mut(bot)
}

/// Give an order to a bot. Returns false if the bot does not exist.
pub fn set_order(ctx: &mut GameContext, bot: BotId, order: Order) -> bool {
	let Some(slot) = slot_mut(ctx, bot) else { return false };
	if let Some(mind) = slot.mind.as_mut() {
		mind.memory.forced_target = match &order {
			Order::Attack(target) => Some(*target),
			_ => None,
		};
		mind.pathing.stop();
	}
	slot.info.order = order;
	true
}

pub fn set_skill(ctx: &mut GameContext, bot: BotId, skill: Skill) -> bool {
	slot_mut(ctx, bot).map(|s| s.info.skill = skill.sanitized()).is_some()
}

pub fn set_personality(ctx: &mut GameContext, bot: BotId, personality: Personality) -> bool {
	slot_mut(ctx, bot).map(|s| s.info.personality = personality.sanitized()).is_some()
}

pub fn set_targets(ctx: &mut GameContext, bot: BotId, targets: Targets) -> bool {
	slot_mut(ctx, bot).map(|s| s.info.targets = targets).is_some()
}

/// Set the tag of a bot.
pub fn set_tag(ctx: &mut GameContext, bot: BotId, tag: Option<String>) -> bool {
	slot_mut(ctx, bot).map(|s| s.info.tag = tag).is_some()
}

/// Add a behavior to a bot.
pub fn add_behavior(ctx: &mut GameContext, bot: BotId, behavior: impl Behavior) -> bool {
	let Some(mind) = slot_mut(ctx, bot).and_then(|s| s.mind.as_mut()) else { return false };
	mind.brain.behaviors.push(Box::new(behavior));
	true
}

/// Remove the behaviors with a name from a bot. Returns the number of removed behaviors. The
/// built-in behaviors can be removed too.
pub fn remove_behavior(ctx: &mut GameContext, bot: BotId, name: &str) -> usize {
	let Some(mind) = slot_mut(ctx, bot).and_then(|s| s.mind.as_mut()) else { return 0 };
	let before = mind.brain.behaviors.len();
	// The running behavior stops without its `stop` call; its index is no longer valid.
	if mind.brain.current_name().as_deref() == Some(name) {
		mind.brain.current = None;
	}
	let current = mind.brain.current.and_then(|i| mind.brain.behaviors.get(i)).map(|b| b.name().to_string());
	mind.brain.behaviors.retain(|b| b.name() != name);
	mind.brain.current = current.and_then(|n| mind.brain.behaviors.iter().position(|b| b.name() == n));
	before - mind.brain.behaviors.len()
}

/// Add a behavior to all bots that are made after this call.
pub fn add_default_behavior(ctx: &mut GameContext, factory: impl Fn() -> Box<dyn Behavior> + Send + Sync + 'static) -> bool {
	let Some(registry) = ctx.resources.get_mut::<Registry>() else { return false };
	registry.factories.push(Arc::new(factory));
	true
}

/// Add a function that decides the relation of each bot to a player or a mob. The functions run
/// in the order of their addition, and the first that gives `Some` decides. With no answer, the
/// default rules decide: players on the scoreboard team of the bot are friends, other players
/// are enemies if `Targets::players`, and monsters are enemies if `Targets::monsters`.
pub fn add_relation(ctx: &mut GameContext, relation: impl Fn(&GameContext, PlayerId, EntityRef) -> Option<Relation> + Send + Sync + 'static) -> bool {
	let Some(registry) = ctx.resources.get_mut::<Registry>() else { return false };
	registry.relations.push(Arc::new(relation));
	true
}

/// Add a function that tells whether a player is a spectator (see `SpectatorFn`). Players in
/// the spectator game mode always are.
pub fn add_spectator_check(ctx: &mut GameContext, check: impl Fn(&GameContext, PlayerId) -> bool + Send + Sync + 'static) -> bool {
	let Some(registry) = ctx.resources.get_mut::<Registry>() else { return false };
	registry.spectators.push(Arc::new(check));
	true
}

/// True if a player is a spectator for the bots.
pub fn is_spectator(ctx: &GameContext, player: PlayerId) -> bool {
	if ctx.players.get(player).is_some_and(|p| p.game_mode == GameMode::Spectator) {
		return true;
	}
	ctx.resources.get::<Registry>().is_some_and(|r| r.spectators.iter().any(|check| check(ctx, player)))
}

/// Make a bot say something in the chat (or run a command, with `/`) after the time that a
/// player needs to type it.
pub fn say(ctx: &mut GameContext, bot: BotId, message: impl Into<String>) -> bool {
	let now = ctx.tick;
	let Some(mind) = slot_mut(ctx, bot).and_then(|s| s.mind.as_mut()) else { return false };
	mind.chatter.say_later(message.into(), now, &mut mind.rng);
	true
}

/// Let a bot react to a moment in the chat, with the chance of its chattiness.
pub fn react(ctx: &mut GameContext, bot: BotId, moment: Moment) -> bool {
	let now = ctx.tick;
	let Some(slot) = slot_mut(ctx, bot) else { return false };
	let chattiness = slot.info.personality.chattiness;
	let Some(mind) = slot.mind.as_mut() else { return false };
	mind.chatter.react(moment, chattiness, now, &mut mind.rng);
	true
}

/// The target that a bot fights now.
pub fn target_of(ctx: &GameContext, bot: BotId) -> Option<EntityRef> {
	ctx.resources.get::<Registry>()?.bots.get(bot)?.mind.as_ref()?.memory.target
}

/// The relation of a bot to a player or a mob. See `add_relation`.
pub fn relation(ctx: &GameContext, bot: BotId, target: EntityRef) -> Relation {
	let Some(registry) = ctx.resources.get::<Registry>() else { return Relation::Neutral };
	let Some(slot) = registry.bots.get(bot) else { return Relation::Neutral };
	let Some(player) = slot.info.player else { return Relation::Neutral };
	relation_of(ctx, &registry.relations, player, &slot.info.targets, target)
}

fn relation_of(ctx: &GameContext, relations: &[RelationFn], player: PlayerId, targets: &Targets, target: EntityRef) -> Relation {
	for f in relations {
		if let Some(relation) = f(ctx, player, target) {
			return relation;
		}
	}
	match target {
		EntityRef::Player(other) => {
			if is_spectator(ctx, other) {
				return Relation::Neutral;
			}
			let (Some(me), Some(them)) = (ctx.players.get(player), ctx.players.get(other)) else {
				return Relation::Neutral;
			};
			if ctx.teams.same_team(&me.name, &them.name) {
				Relation::Friend
			} else if targets.players {
				Relation::Enemy
			} else {
				Relation::Neutral
			}
		}
		EntityRef::Entity(id) => match ctx.entities.get(id) {
			Some(e) if targets.monsters && perception::is_hostile(e.entity_type()) => Relation::Enemy,
			_ => Relation::Neutral,
		},
	}
}

/// Put a bot at its spawn point and in its game mode, if its spec has them.
fn pre_join(ctx: &mut GameContext, e: &mut PlayerPreJoin) {
	let Some(registry) = ctx.resources.get::<Registry>() else { return };
	let Some(&bot) = registry.joining.get(&e.profile.name.to_ascii_lowercase()) else { return };
	let Some(mind) = registry.bots.get(bot).and_then(|s| s.mind.as_ref()) else { return };
	if let Some((instance, position)) = mind.spawn
		&& ctx.instances.get(instance).is_some()
	{
		e.instance = Some(instance);
		e.position = Some(position);
	}
	if let Some(mode) = mind.game_mode {
		e.game_mode = mode;
	}
}

/// The player of a bot exists: link it.
fn on_join(ctx: &mut GameContext, player: PlayerId) {
	let Some(name) = ctx.players.get(player).filter(|p| p.is_local()).map(|p| p.name.to_ascii_lowercase()) else {
		greet(ctx, player);
		return;
	};
	let Some(registry) = ctx.resources.get_mut::<Registry>() else { return };
	let Some(bot) = registry.joining.remove(&name) else { return };
	let Some(slot) = registry.bots.get_mut(bot) else { return };
	slot.info.player = Some(player);
	if let Some(mind) = slot.mind.as_mut() {
		mind.body.player = Some(player);
	}
	registry.by_player.insert(player, bot);
	debug!("Bot {name} joined");
	ctx.fire(&mut BotJoin {
		bot,
		player,
	});
}

/// A player joined: the bots near it may greet it.
fn greet(ctx: &mut GameContext, player: PlayerId) {
	let Some(p) = ctx.players.get(player) else { return };
	let (instance, position) = (p.instance(), p.position);
	let near: Vec<BotId> = bots(ctx)
		.into_iter()
		.filter(|id| {
			player_of(ctx, *id)
				.and_then(|b| ctx.players.get(b))
				.is_some_and(|b| b.instance() == instance && navigation::horizontal_distance(b.position, position) < 48.0)
		})
		.collect();
	for bot in near {
		react(ctx, bot, Moment::Greeting);
	}
}

fn on_leave(ctx: &mut GameContext, player: PlayerId) {
	if let Some(bot) = bot_of(ctx, player) {
		remove(ctx, bot);
	}
}

fn on_damage(ctx: &mut GameContext, e: &EntityDamage) {
	let EntityRef::Player(target) = e.target else { return };
	let tick = ctx.tick;
	let Some(registry) = ctx.resources.get_mut::<Registry>() else { return };
	let Some(&bot) = registry.by_player.get(&target) else { return };
	let Some(mind) = registry.bots.get_mut(bot).and_then(|s| s.mind.as_mut()) else { return };
	mind.memory.hurt_by(e.source.attacker, e.amount, tick);
}

fn on_death(ctx: &mut GameContext, e: &EntityDeath) {
	if let EntityRef::Player(dead) = e.target
		&& let Some(bot) = bot_of(ctx, dead)
	{
		react(ctx, bot, Moment::Died);
	}
	if let Some(EntityRef::Player(killer)) = e.source.attacker
		&& matches!(e.target, EntityRef::Player(_))
		&& let Some(bot) = bot_of(ctx, killer)
	{
		react(ctx, bot, Moment::Killed);
	}
}

/// One tick of all bots.
fn tick(ctx: &mut GameContext) {
	let ids = bots(ctx);
	for id in ids {
		tick_bot(ctx, id);
	}
	events::flush(ctx);
}

fn tick_bot(ctx: &mut GameContext, id: BotId) {
	let Some(registry) = ctx.resources.get_mut::<Registry>() else { return };
	let style = registry.config.style;
	let relations = registry.relations.clone();
	let Some(slot) = registry.bots.get_mut(id) else { return };
	let Some(mut mind) = slot.mind.take() else { return };
	let info = slot.info.clone();

	let now = ctx.tick;
	let ping_ticks = (info.personality.ping_ms as u64).div_ceil(50);
	mind.body.receive(ctx, ping_ticks);
	if mind.body.conn.is_closed() {
		// Kicked, or the server stops. `PlayerLeave` removes the bot too; this is for a
		// connection that closed before the join.
		put_back(ctx, id, mind);
		if info.player.is_none_or(|p| ctx.players.get(p).is_none()) {
			warn!("The connection of bot {} closed", info.name);
			remove(ctx, id);
		}
		return;
	}
	let Some(player) = mind.body.player.filter(|p| ctx.players.get(*p).is_some()) else {
		put_back(ctx, id, mind);
		return;
	};
	if !mind.body.ready {
		put_back(ctx, id, mind);
		return;
	}
	let Some(instance) = ctx.players.get(player).map(|p| p.instance()) else {
		put_back(ctx, id, mind);
		return;
	};

	// A new life (the join or a respawn): a new home, and the old fight is over.
	if mind.lives != mind.body.lives {
		mind.lives = mind.body.lives;
		mind.memory.home = Some((instance, mind.body.motion.position));
		mind.memory.target = None;
		mind.memory.track.clear();
		mind.memory.attackers.clear();
		mind.pathing.stop();
		mind.body.aim.release();
		mind.joined = true;
	}

	// The order decides the forced target, so the two always agree.
	mind.memory.forced_target = match info.order {
		Order::Attack(target) => Some(target),
		_ => None,
	};

	// The senses: each 2 ticks (players do not see each tick either).
	if (now + mind.phase).is_multiple_of(2) || mind.senses.scanned == 0 {
		let range = if info.targets.hunt {
			info.targets.range.max(64.0)
		} else {
			info.targets.range.max(16.0)
		};
		let targets = &info.targets;
		let relation = |target: EntityRef| relation_of(ctx, &relations, player, targets, target);
		mind.senses = perception::scan(ctx, player, range, &relation);
	}
	if (now + mind.phase).is_multiple_of(20) {
		mind.memory.decay(now);
	}
	// Armor and shields: one item each second or so, like a player that shift-clicks.
	if (now + mind.phase * 7).is_multiple_of(25) && ctx.players.get(player).is_some_and(|p| matches!(p.game_mode, GameMode::Survival | GameMode::Adventure)) {
		behaviors::manage_gear(ctx, player);
	}

	let alive = ctx.players.get(player).is_some_and(|p| !p.is_dead());
	let Mind {
		body,
		brain,
		memory,
		senses,
		pathing,
		controls,
		rng,
		chatter,
		..
	} = &mut *mind;
	controls.clear();
	if alive {
		let mut bot = BotContext {
			id,
			player,
			instance,
			body,
			pathing,
			style,
			senses,
			memory,
			controls,
			skill: &info.skill,
			personality: &info.personality,
			targets: &info.targets,
			order: &info.order,
			rng,
			tick: now,
		};
		brain.tick(&mut bot, ctx);
	} else if brain.current.is_some() {
		let mut bot = BotContext {
			id,
			player,
			instance,
			body,
			pathing,
			style,
			senses,
			memory,
			controls,
			skill: &info.skill,
			personality: &info.personality,
			targets: &info.targets,
			order: &info.order,
			rng,
			tick: now,
		};
		brain.stop(&mut bot, ctx);
		controls.clear();
	}
	if let Some(message) = chatter.due(now) {
		controls.chat.push(message);
	}
	body.act(ctx, controls, &info.skill, style, rng);
	let behavior = brain.current_name();
	put_back(ctx, id, mind);
	if let Some(slot) = slot_mut(ctx, id) {
		slot.info.behavior = behavior;
	}
}

/// Put the mind of a bot back in the registry. If a listener removed the bot in its tick, the
/// mind drops and the connection closes.
fn put_back(ctx: &mut GameContext, id: BotId, mind: Box<Mind>) {
	if let Some(slot) = slot_mut(ctx, id) {
		slot.mind = Some(mind);
	}
}

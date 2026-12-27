//! Bots on a test server: they join as players, walk, fight with the vanilla PvP rules, die and
//! respawn.

use scaffolding_bots::{BotSpec, BotsPlugin, Moment, Order, Personality, Skill, SkillLevel, Targets};
use scaffolding_core::entity::damage::DamageSource;
use scaffolding_core::event::{EntityDamage, EntityDeath, PlayerAttackEntity, PlayerChat, PlayerPreJoin};
use scaffolding_core::instance::dimension::DimensionType;
use scaffolding_core::instance::generator::{FlatGenerator, FlatLayer};
use scaffolding_core::inventory::slot;
use scaffolding_core::item::ItemStack;
use scaffolding_core::player::gamemode::GameMode;
use scaffolding_core::plugin::Plugin;
use scaffolding_core::sandstone::protocol::game::world::block_states::STONE;
use scaffolding_core::testing;
use scaffolding_core::ui::Team;
use scaffolding_core::{ChunkPos, EntityRef, GameContext, Instance, InstanceId, PlayerId, Vec3};
use scaffolding_vanilla::PvpPlugin;
use std::sync::{Arc, Mutex};

/// The floor of the test world is at y = -60.
const FLOOR: f64 = -60.0;

fn server() -> (GameContext, InstanceId) {
	server_with(BotsPlugin::new())
}

fn server_with(mut plugin: BotsPlugin) -> (GameContext, InstanceId) {
	let mut ctx = testing::context();
	let dim = DimensionType::OVERWORLD;
	let mut instance = Instance::new(dim, FlatGenerator::new(&dim, &[FlatLayer::new(STONE, 4)], "minecraft:plains"));
	for x in -4..4 {
		for z in -4..4 {
			instance.load_chunk(ChunkPos::new(x, z));
		}
	}
	let instance = ctx.instances.add(instance);
	ctx.events.on(move |_, e: &mut PlayerPreJoin| {
		e.instance = Some(instance);
		e.position = Some(Vec3::new(0.5, FLOOR, 0.5));
		e.game_mode = GameMode::Survival;
	});
	plugin.on_enable(&mut ctx);
	(ctx, instance)
}

fn run(ctx: &mut GameContext, ticks: u32) {
	for _ in 0..ticks {
		testing::tick(ctx);
	}
}

fn position(ctx: &GameContext, player: PlayerId) -> Vec3 {
	ctx.players.get(player).map(|p| p.position).unwrap_or_default()
}

fn distance(a: Vec3, b: Vec3) -> f64 {
	(a.x - b.x).hypot(a.z - b.z)
}

#[test]
fn a_bot_joins_as_a_player_and_walks_to_a_point() {
	let (mut ctx, instance) = server();
	let bot = scaffolding_bots::spawn(
		&mut ctx,
		BotSpec::new()
			.name("Walker")
			.spawn(instance, Vec3::new(0.5, FLOOR, 0.5))
			.order(Order::GoTo(Vec3::new(12.5, FLOOR, 4.5))),
	)
	.unwrap();
	run(&mut ctx, 2);
	let player = scaffolding_bots::player_of(&ctx, bot).expect("the bot joined");
	assert!(scaffolding_bots::is_bot(&ctx, player));
	let p = ctx.players.get(player).unwrap();
	assert!(p.is_local());
	assert_eq!(p.name, "Walker");

	run(&mut ctx, 200);
	let at = position(&ctx, player);
	assert!(distance(at, Vec3::new(12.5, FLOOR, 4.5)) < 1.2, "the bot is at {at:?}");
	assert!((at.y - FLOOR).abs() < 0.01, "the bot stands on the floor: {at:?}");
	assert_eq!(scaffolding_bots::info(&ctx, bot).unwrap().behavior.as_deref(), Some("order"));
}

#[test]
fn a_bot_walks_around_a_wall_and_jumps_up_a_step() {
	let (mut ctx, instance) = server();
	{
		let world = ctx.instances.get_mut(instance).unwrap();
		// A wall from z = -5 to z = 5 at x = 5, three blocks high.
		for z in -5..=5 {
			for y in -60..-57 {
				world.set_block(scaffolding_core::BlockPos::new(5, y, z), STONE);
			}
		}
		// A step at the goal.
		world.set_block(scaffolding_core::BlockPos::new(10, -60, 0), STONE);
	}
	let goal = Vec3::new(10.5, FLOOR + 1.0, 0.5);
	let bot = scaffolding_bots::spawn(&mut ctx, BotSpec::new().order(Order::GoTo(goal))).unwrap();
	run(&mut ctx, 400);
	let player = scaffolding_bots::player_of(&ctx, bot).unwrap();
	let at = position(&ctx, player);
	assert!(distance(at, goal) < 1.2 && (at.y - goal.y).abs() < 0.1, "the bot is at {at:?}");
}

#[test]
fn bots_fight_each_other_with_the_vanilla_pvp_rules() {
	let (mut ctx, instance) = server();
	PvpPlugin::default().on_enable(&mut ctx);
	let hits = Arc::new(Mutex::new(Vec::new()));
	let h = hits.clone();
	ctx.events.on(move |_, e: &mut EntityDamage| {
		if let (EntityRef::Player(target), Some(EntityRef::Player(attacker))) = (e.target, e.source.attacker) {
			h.lock().unwrap().push((attacker, target, e.amount));
		}
	});
	let deaths = Arc::new(Mutex::new(Vec::new()));
	let d = deaths.clone();
	ctx.events.on(move |_, e: &mut EntityDeath| d.lock().unwrap().push(e.target));
	let attacks = Arc::new(Mutex::new(0u32));
	let a = attacks.clone();
	ctx.events.on(move |_, _: &mut PlayerAttackEntity| *a.lock().unwrap() += 1);

	let spec = |name: &str, x: f64| {
		BotSpec::new()
			.name(name)
			.skill(Skill::expert())
			.targets(Targets::everyone())
			.spawn(instance, Vec3::new(x, FLOOR, 0.5))
			.seed(x.to_bits())
	};
	let red = scaffolding_bots::spawn(&mut ctx, spec("Red", -4.5)).unwrap();
	let blue = scaffolding_bots::spawn(&mut ctx, spec("Blue", 4.5)).unwrap();
	run(&mut ctx, 2);
	let (red_player, blue_player) = (scaffolding_bots::player_of(&ctx, red).unwrap(), scaffolding_bots::player_of(&ctx, blue).unwrap());
	for player in [red_player, blue_player] {
		ctx.players.get_mut(player).unwrap().inventory_mut().set(slot::hotbar(0), ItemStack::of("minecraft:iron_sword"));
	}

	let mut first_death = None;
	for t in 0..20 * 60 {
		testing::tick(&mut ctx);
		if first_death.is_none() && !deaths.lock().unwrap().is_empty() {
			first_death = Some(t);
		}
	}
	let hits = hits.lock().unwrap();
	if std::env::var("BOT_STATS").is_ok() {
		eprintln!(
			"hits {} attacks {} deaths {} first death at tick {first_death:?}",
			hits.len(),
			attacks.lock().unwrap(),
			deaths.lock().unwrap().len()
		);
		eprintln!("damages {:?}", hits.iter().map(|h| h.2).collect::<Vec<_>>());
	}
	assert!(hits.iter().any(|h| h.0 == red_player && h.1 == blue_player), "Red hit Blue");
	assert!(hits.iter().any(|h| h.0 == blue_player && h.1 == red_player), "Blue hit Red");
	// An iron sword does 6 damage at full charge: the bots wait for the charge.
	let strong = hits.iter().filter(|h| h.2 >= 5.0).count();
	assert!(strong * 2 >= hits.len(), "most hits are charged: {:?}", hits);
	assert!(!deaths.lock().unwrap().is_empty(), "a bot died in a minute of fight");
	assert!(*attacks.lock().unwrap() as usize >= hits.len());
}

#[test]
fn a_bot_fights_back_and_respawns_after_death() {
	let (mut ctx, instance) = server();
	PvpPlugin::default().on_enable(&mut ctx);
	let bot = scaffolding_bots::spawn(&mut ctx, BotSpec::new().name("Peaceful").targets(Targets::peaceful()).spawn(instance, Vec3::new(0.5, FLOOR, 0.5))).unwrap();
	let (human, _client) = testing::add_player(&mut ctx, "Human", instance, Vec3::new(2.5, FLOOR, 0.5), GameMode::Survival);
	run(&mut ctx, 40);
	let player = scaffolding_bots::player_of(&ctx, bot).unwrap();
	assert!(scaffolding_bots::target_of(&ctx, bot).is_none(), "a peaceful bot does not fight players by itself");

	// The human hits the bot: the bot fights back.
	ctx.damage(player, 1.0, DamageSource::player_attack(human));
	run(&mut ctx, 20);
	assert_eq!(scaffolding_bots::target_of(&ctx, bot), Some(EntityRef::Player(human)));

	// The bot dies, and presses "Respawn" after a moment.
	ctx.kill(player, DamageSource::generic_kill());
	run(&mut ctx, 2);
	assert!(ctx.players.get(player).unwrap().is_dead());
	run(&mut ctx, 120);
	let p = ctx.players.get(player).expect("the same player");
	assert!(!p.is_dead(), "the bot respawned");
	assert_eq!(scaffolding_bots::bot_of(&ctx, player), Some(bot));
}

#[test]
fn a_bot_with_an_attack_order_hunts_its_target() {
	let (mut ctx, instance) = server();
	PvpPlugin::default().on_enable(&mut ctx);
	let (human, _client) = testing::add_player(&mut ctx, "Target", instance, Vec3::new(0.5, FLOOR, 0.5), GameMode::Survival);
	let hits = Arc::new(Mutex::new(0u32));
	let h = hits.clone();
	ctx.events.on(move |_, e: &mut EntityDamage| {
		if e.target == EntityRef::Player(human) {
			*h.lock().unwrap() += 1;
		}
	});
	// A peaceful bot fights only on the order.
	let spec = BotSpec::new()
		.targets(Targets::peaceful())
		.spawn(instance, Vec3::new(12.5, FLOOR, 0.5))
		.order(Order::Attack(EntityRef::Player(human)));
	let bot = scaffolding_bots::spawn(&mut ctx, spec).unwrap();
	run(&mut ctx, 20);
	assert_eq!(scaffolding_bots::target_of(&ctx, bot), Some(EntityRef::Player(human)));
	run(&mut ctx, 180);
	assert!(*hits.lock().unwrap() > 0, "the bot came and hit its target");
}

#[test]
fn removed_and_kicked_bots_leave() {
	let (mut ctx, instance) = server();
	let a = scaffolding_bots::spawn(&mut ctx, BotSpec::new().spawn(instance, Vec3::new(0.5, FLOOR, 0.5))).unwrap();
	let b = scaffolding_bots::spawn(&mut ctx, BotSpec::new().spawn(instance, Vec3::new(2.5, FLOOR, 0.5))).unwrap();
	run(&mut ctx, 3);
	let (pa, pb) = (scaffolding_bots::player_of(&ctx, a).unwrap(), scaffolding_bots::player_of(&ctx, b).unwrap());
	assert!(scaffolding_bots::remove(&mut ctx, a));
	run(&mut ctx, 2);
	assert!(ctx.players.get(pa).is_none());
	ctx.players.get(pb).unwrap().kick("bye");
	run(&mut ctx, 3);
	assert!(ctx.players.get(pb).is_none());
	assert_eq!(scaffolding_bots::count(&ctx), 0);
	// Names are unique.
	scaffolding_bots::spawn(&mut ctx, BotSpec::new().name("Twin")).unwrap();
	assert!(scaffolding_bots::spawn(&mut ctx, BotSpec::new().name("twin")).is_err());
}

/// The block display that rides a player and hides its name tag, if there is one.
fn tag_cover(ctx: &GameContext, player: PlayerId) -> Option<EntityRef> {
	ctx.players.get(player)?.passengers().iter().copied().find(|p| match p {
		EntityRef::Entity(id) => ctx.entities.get(*id).is_some_and(|e| e.entity_type().name() == "minecraft:block_display"),
		EntityRef::Player(_) => false,
	})
}

#[test]
fn a_hidden_bot_is_not_in_the_tab_list_does_not_chat_and_has_no_name_tag() {
	let (mut ctx, instance) = server();
	let chats = Arc::new(Mutex::new(Vec::new()));
	let c = chats.clone();
	ctx.events.on(move |_, e: &mut PlayerChat| c.lock().unwrap().push(e.player));
	let chatty = Personality {
		chattiness: 1.0,
		..Personality::default()
	};
	let spawn = |name: &str, x: f64| {
		BotSpec::new()
			.name(name)
			.personality(chatty.clone())
			.targets(Targets::peaceful())
			.spawn(instance, Vec3::new(x, FLOOR, 0.5))
	};
	let ghost = scaffolding_bots::spawn(&mut ctx, spawn("Ghost", 0.5).listed(false).chat(false).name_tag(false)).unwrap();
	let normal = scaffolding_bots::spawn(&mut ctx, spawn("Normal", 4.5)).unwrap();
	run(&mut ctx, 3);
	let (gp, np) = (scaffolding_bots::player_of(&ctx, ghost).unwrap(), scaffolding_bots::player_of(&ctx, normal).unwrap());
	let info = scaffolding_bots::info(&ctx, ghost).unwrap();
	assert!(!info.listed && !info.chat && !info.name_tag);

	// The tab list.
	assert!(!ctx.players.get(gp).unwrap().is_listed());
	assert!(ctx.players.get(np).unwrap().is_listed());

	// The name tag: a passenger, and a team with hidden name tags.
	assert!(tag_cover(&ctx, gp).is_some(), "a block display rides the hidden bot");
	assert!(tag_cover(&ctx, np).is_none());
	assert_eq!(ctx.teams.team_of("Ghost"), Some("bot:Ghost"));
	assert_eq!(ctx.teams.team_of("Normal"), None);

	// The chat: no messages, but commands still run.
	assert!(!scaffolding_bots::say(&mut ctx, ghost, "hello"));
	assert!(scaffolding_bots::say(&mut ctx, ghost, "/help"));
	assert!(scaffolding_bots::say(&mut ctx, normal, "hello"));
	for _ in 0..3 {
		scaffolding_bots::react(&mut ctx, ghost, Moment::Won);
		run(&mut ctx, 250);
	}
	let chats = chats.lock().unwrap().clone();
	assert!(chats.contains(&np), "the normal bot talks");
	assert!(!chats.contains(&gp), "the hidden bot does not talk");

	// A respawn takes the passenger off: a new one comes.
	ctx.kill(gp, DamageSource::generic_kill());
	run(&mut ctx, 140);
	assert!(!ctx.players.get(gp).unwrap().is_dead(), "the bot respawned");
	assert!(tag_cover(&ctx, gp).is_some(), "the passenger is back after the respawn");

	// A plugin puts the bot in its team: the passenger still hides the name.
	ctx.teams.add("red", Team::new());
	ctx.teams.add_member("red", "Ghost");
	run(&mut ctx, 2);
	assert_eq!(ctx.teams.team_of("Ghost"), Some("red"));
	assert!(tag_cover(&ctx, gp).is_some());
	ctx.teams.remove_member("Ghost");

	// Show it all again.
	scaffolding_bots::set_listed(&mut ctx, ghost, true);
	scaffolding_bots::set_name_tag(&mut ctx, ghost, true);
	run(&mut ctx, 2);
	assert!(ctx.players.get(gp).unwrap().is_listed());
	assert!(tag_cover(&ctx, gp).is_none());
	assert!(ctx.teams.get("bot:Ghost").is_none());
	assert!(!ctx.entities.iter().any(|(_, e)| e.entity_type().name() == "minecraft:block_display"), "the passenger is gone");

	// A removed bot leaves nothing behind.
	scaffolding_bots::set_name_tag(&mut ctx, ghost, false);
	run(&mut ctx, 1);
	assert!(tag_cover(&ctx, gp).is_some());
	scaffolding_bots::remove(&mut ctx, ghost);
	run(&mut ctx, 2);
	assert!(ctx.teams.get("bot:Ghost").is_none());
	assert!(!ctx.entities.iter().any(|(_, e)| e.entity_type().name() == "minecraft:block_display"));
}

#[test]
fn the_plugin_sets_the_defaults_of_the_bots() {
	let (mut ctx, _) = server_with(BotsPlugin::new().skill_level(SkillLevel::EXPERT).listed(false).chat(false).name_tags(false));
	let bot = scaffolding_bots::spawn(&mut ctx, BotSpec::new()).unwrap();
	let shown = scaffolding_bots::spawn(&mut ctx, BotSpec::new().listed(true).chat(true).name_tag(true).skill_level(0.0)).unwrap();
	run(&mut ctx, 3);
	let info = scaffolding_bots::info(&ctx, bot).unwrap();
	assert_eq!(info.skill_level, Some(SkillLevel::EXPERT));
	assert!(info.skill.reaction_ticks <= Skill::expert().reaction_ticks + 1);
	assert!(!info.listed && !info.chat && !info.name_tag);
	let info = scaffolding_bots::info(&ctx, shown).unwrap();
	assert_eq!(info.skill_level, Some(SkillLevel::NOVICE));
	assert!(info.listed && info.chat && info.name_tag);
	let player = scaffolding_bots::player_of(&ctx, bot).unwrap();
	assert!(!ctx.players.get(player).unwrap().is_listed());
}

#[test]
fn the_skill_level_of_a_bot_changes() {
	let (mut ctx, _) = server();
	let bot = scaffolding_bots::spawn(&mut ctx, BotSpec::new()).unwrap();
	// The default level is casual.
	assert_eq!(scaffolding_bots::skill_level(&ctx, bot), Some(SkillLevel::CASUAL));
	assert!(scaffolding_bots::set_skill_level(&mut ctx, bot, SkillLevel::NOVICE));
	assert_eq!(scaffolding_bots::skill_level(&ctx, bot), Some(SkillLevel::NOVICE));
	let novice = scaffolding_bots::info(&ctx, bot).unwrap().skill.clone();
	assert!(novice.aim_error > Skill::casual().aim_error, "a novice aims worse than a casual player");
	// An exact skill has no level.
	scaffolding_bots::set_skill(&mut ctx, bot, Skill::expert());
	assert_eq!(scaffolding_bots::skill_level(&ctx, bot), None);
	assert_eq!(scaffolding_bots::info(&ctx, bot).unwrap().skill, Skill::expert());
}

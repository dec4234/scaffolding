//! Bots that look and act like players (`scaffolding-bots`).
//!
//! Each bot is a real player on an in-process connection: it is in the tab list, it walks,
//! sprints and jumps like a vanilla client, and it fights with the vanilla PvP rules (attack
//! cooldowns, critical hits, sprint knockback, shields). Its aim and its reactions have human
//! limits that its skill sets.
//!
//! Run: `cargo run --example bots`, then in the game:
//! - `/duel [skill]`: a bot with an iron sword, a shield and iron armor fights you. The skill
//!   goes from 0 (a new player) to 1 (an expert); the default is 0.5.
//! - `/guards`: three bots with swords follow you and fight monsters (the mobs spawn at night).
//! - `/ffa [count]`: bots with swords and bows fight each other and you (free for all).
//! - `/bot add [count] [skill]`, `/bot remove <bot|all>`, `/bot list`, `/bot info <bot>`: add,
//!   remove and look at bots.
//! - `/bot follow|come|stay|free <bot|all>`, `/bot attack <bot|all> <player>`: give orders.
//! - `/bot targets <bot|all> everyone|monsters|players|peaceful`, `/bot skill <bot|all> <skill>`
//!   (`novice`, `casual`, `skilled`, `expert` or a level from 0 to 1).
//! - `/bot hide|show <bot|all> [tab|chat|nametag]`: hide or show the bot in the tab list, its chat
//!   messages, or the name above its head (all three with no part).
//! - `/bot say <bot> <message>`: the bot types the message.

use scaffolding::bots::{self, BotJoin, BotSpec, BotsPlugin, Order, Skill, Targets};
use scaffolding::command::{ArgumentType, CommandContext, CommandResult, argument, literal};
use scaffolding::daylight::DaylightCyclePlugin;
use scaffolding::event::{PlayerJoin, PlayerPreJoin};
use scaffolding::instance::dimension::DimensionType;
use scaffolding::instance::generator::{FlatGenerator, FlatLayer};
use scaffolding::inventory::slot;
use scaffolding::player::gamemode::GameMode;
use scaffolding::sandstone::protocol::game::world::block_states::{BEDROCK, DIRT, GRASS_BLOCK};
use scaffolding::vanilla::{MobsPlugin, PvpPlugin, SurvivalPlugin};
use scaffolding::{EntityRef, GameContext, Instance, ItemStack, Plugin, Server, ServerConfig, TextColor, TextComponent};
use scaffolding_example_tools::ExampleTools;

const DUEL: &str = "duel";
const GUARD: &str = "guard";
const FFA: &str = "ffa";

fn item(name: &str) -> Option<ItemStack> {
	ItemStack::of(name)
}

/// Give a bot the items of its tag, like a kit.
fn equip(ctx: &mut GameContext, e: &BotJoin) {
	let Some(tag) = bots::info(ctx, e.bot).and_then(|i| i.tag.clone()) else { return };
	let Some(p) = ctx.players.get_mut(e.player) else { return };
	let inventory = p.inventory_mut();
	match tag.as_str() {
		DUEL => {
			inventory.set(slot::hotbar(0), item("iron_sword"));
			inventory.set(slot::hotbar(1), item("golden_apple").map(|i| i.with_count(2)));
			inventory.set(slot::hotbar(2), item("cooked_beef").map(|i| i.with_count(16)));
			// The bot puts on the armor and the shield itself, one piece at a time.
			for (i, name) in ["iron_helmet", "iron_chestplate", "iron_leggings", "iron_boots", "shield"].into_iter().enumerate() {
				inventory.set(slot::MAIN.start + i, item(name));
			}
		}
		GUARD => {
			inventory.set(slot::hotbar(0), item("stone_sword"));
			inventory.set(slot::hotbar(1), item("bread").map(|i| i.with_count(16)));
			inventory.set(slot::MAIN.start, item("chainmail_chestplate"));
		}
		FFA => {
			inventory.set(slot::hotbar(0), item("stone_sword"));
			inventory.set(slot::hotbar(1), item("bow"));
			inventory.set(slot::hotbar(2), item("cooked_porkchop").map(|i| i.with_count(8)));
			inventory.set(slot::MAIN.start, item("arrow").map(|i| i.with_count(32)));
			inventory.set(slot::MAIN.start + 1, item("leather_chestplate"));
		}
		_ => {}
	}
}

/// A bot spec near the sender of a command.
fn near_sender(ctx: &GameContext, cmd: &CommandContext, dx: f64) -> Result<BotSpec, scaffolding::CommandError> {
	let player = cmd.player()?;
	let p = ctx.players.get(player).ok_or("You are not online")?;
	let mut position = p.position;
	position.x += dx;
	Ok(BotSpec::new().spawn(p.instance(), position))
}

fn duel(ctx: &mut GameContext, cmd: &CommandContext) -> CommandResult {
	let player = cmd.player()?;
	let level = cmd.args.float("skill").unwrap_or(0.5) as f32;
	let spec = near_sender(ctx, cmd, 8.0)?.skill(Skill::level(level)).tag(DUEL).order(Order::Attack(EntityRef::Player(player)));
	let bot = bots::spawn(ctx, spec).map_err(|e| e.to_string())?;
	let name = bots::info(ctx, bot).map(|i| i.name.clone()).unwrap_or_default();
	cmd.reply(ctx, TextComponent::new(format!("{name} wants to fight you (skill {level:.1})")).color(TextColor::Gold));
	Ok(())
}

fn guards(ctx: &mut GameContext, cmd: &CommandContext) -> CommandResult {
	let player = cmd.player()?;
	for i in 0..3 {
		let spec = near_sender(ctx, cmd, 2.0 + i as f64)?
			.skill(Skill::skilled())
			.targets(Targets::monsters())
			.tag(GUARD)
			.order(Order::Follow(EntityRef::Player(player)));
		bots::spawn(ctx, spec).map_err(|e| e.to_string())?;
	}
	cmd.reply(ctx, TextComponent::new("Three guards follow you and fight monsters").color(TextColor::Gold));
	Ok(())
}

fn ffa(ctx: &mut GameContext, cmd: &CommandContext) -> CommandResult {
	let count = cmd.args.integer("count").unwrap_or(4);
	for i in 0..count {
		let level = 0.2 + 0.6 * (i as f32 / count.max(1) as f32);
		let spec = near_sender(ctx, cmd, 6.0 + 2.0 * i as f64)?.skill(Skill::level(level)).targets(Targets::everyone()).tag(FFA);
		bots::spawn(ctx, spec).map_err(|e| e.to_string())?;
	}
	cmd.reply(ctx, TextComponent::new(format!("{count} bots fight everyone")).color(TextColor::Gold));
	Ok(())
}

struct Arena;

impl Plugin for Arena {
	fn name(&self) -> &str {
		"bot_arena"
	}

	fn on_enable(&mut self, ctx: &mut GameContext) {
		let dim = DimensionType::OVERWORLD;
		let layers = [FlatLayer::new(BEDROCK, 1), FlatLayer::new(DIRT, 2), FlatLayer::new(GRASS_BLOCK, 1)];
		let world = ctx.instances.add(Instance::new(dim, FlatGenerator::new(&dim, &layers, "minecraft:plains")).with_name("arena"));
		ctx.events.on(move |_, e: &mut PlayerPreJoin| {
			e.set_instance(world);
			e.game_mode = GameMode::Survival;
		});
		ctx.events.on(|ctx, e: &mut PlayerJoin| {
			if bots::is_bot(ctx, e.player) {
				return;
			}
			if let Some(p) = ctx.players.get(e.player) {
				p.send_message(TextComponent::new("Try /duel 0.7, /guards, /ffa 4 or /bot add 3").color(TextColor::Gold));
			}
		});
		ctx.events.on(|ctx, e: &mut BotJoin| equip(ctx, e));
		ctx.commands.register(
			literal("duel").executes(duel).then(
				argument(
					"skill",
					ArgumentType::Float {
						min: Some(0.0),
						max: Some(1.0),
					},
				)
				.executes(duel),
			),
		);
		ctx.commands.register(literal("guards").executes(guards));
		ctx.commands
			.register(literal("ffa").executes(ffa).then(argument("count", ArgumentType::integer_range(1, 20)).executes(ffa)));
	}
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
	let config = ServerConfig::load_or_create("scaffolding.toml")?;
	simple_logger::SimpleLogger::new().with_level(config.log_level()).init()?;
	Server::builder(config)
		.plugin(Arena)
		.plugin(SurvivalPlugin::new())
		.plugin(PvpPlugin::default())
		.plugin(MobsPlugin::new())
		.plugin(DaylightCyclePlugin::new())
		.plugin(BotsPlugin::new())
		.plugin(ExampleTools::new().operator_by_default())
		.build()
		.run()
		.await
}

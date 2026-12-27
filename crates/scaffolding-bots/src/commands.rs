//! The `/bot` command (permission `scaffolding.command.bot`, level 2):
//!
//! - `/bot add [count]`, `/bot add <count> <skill>`: add bots at the position of the sender, with
//!   random names (skill: `novice`, `casual`, `skilled`, `expert` or a level from 0 to 1).
//! - `/bot spawn <name>`: add a bot with a name.
//! - `/bot remove <bot|all>`
//! - `/bot list`, `/bot info <bot>`
//! - `/bot follow <bot|all>`, `/bot come <bot|all>`, `/bot stay <bot|all>`, `/bot free <bot|all>`
//! - `/bot attack <bot|all> <player>`
//! - `/bot targets <bot|all> everyone|monsters|players|peaceful`
//! - `/bot skill <bot|all> <skill>`
//! - `/bot hide <bot|all> [tab|chat|nametag]`, `/bot show <bot|all> [tab|chat|nametag]`: hide or
//!   show the bot in the tab list, its chat messages, or its name tag (all three with no part).
//! - `/bot say <bot> <message>`

use crate::perception::Targets;
use crate::skill::SkillLevel;
use crate::{BotId, BotSpec, Order};
use scaffolding_core::command::{ArgumentType, CommandContext, CommandResult, argument, literal};
use scaffolding_core::{EntityRef, GameContext, TextColor, TextComponent};

const PERMISSION: &str = "scaffolding.command.bot";
/// The most bots that one `/bot add` adds.
const MAX_ADD: i32 = 50;

/// The names of all bots, and `all`, for suggestions.
fn bot_names(ctx: &GameContext) -> Vec<String> {
	let mut names: Vec<String> = crate::bots(ctx).into_iter().filter_map(|id| crate::info(ctx, id).map(|i| i.name.clone())).collect();
	names.push("all".to_string());
	names
}

/// The bots that the `bot` argument names.
fn selected(ctx: &GameContext, cmd: &CommandContext) -> Result<Vec<BotId>, String> {
	let name = cmd.args.string("bot").ok_or("Specify a bot")?;
	if name.eq_ignore_ascii_case("all") {
		let all = crate::bots(ctx);
		if all.is_empty() {
			return Err("There are no bots".to_string());
		}
		return Ok(all);
	}
	crate::find(ctx, name).map(|id| vec![id]).ok_or_else(|| format!("No bot is named {name}"))
}

fn bot_argument() -> scaffolding_core::command::CommandNode {
	argument("bot", ArgumentType::Word).suggests(|ctx, _, _| bot_names(ctx))
}

/// A skill level argument: a preset name or a number from 0 to 1.
fn skill_argument(name: &str) -> scaffolding_core::command::CommandNode {
	argument(name, ArgumentType::Word).suggests(|_, _, _| ["novice", "casual", "skilled", "expert", "0.5"].map(String::from).to_vec())
}

/// The skill level of an argument, if the command has it.
fn skill_level(cmd: &CommandContext, name: &str) -> Result<Option<SkillLevel>, String> {
	match cmd.args.string(name) {
		Some(text) => SkillLevel::parse(text)
			.map(Some)
			.ok_or_else(|| format!("{text} is not a skill: use novice, casual, skilled, expert or a level from 0 to 1")),
		None => Ok(None),
	}
}

/// The parts of a bot that `/bot hide` and `/bot show` change.
#[derive(Clone, Copy)]
enum Part {
	Tab,
	Chat,
	NameTag,
}

fn visibility_command(name: &str, show: bool) -> scaffolding_core::command::CommandNode {
	literal(name).then(
		bot_argument().executes(move |ctx, cmd| visibility(ctx, cmd, show, &[Part::Tab, Part::Chat, Part::NameTag])).then(
			argument("part", ArgumentType::Word)
				.suggests(|_, _, _| ["tab", "chat", "nametag"].map(String::from).to_vec())
				.executes(move |ctx, cmd| {
					let part = match cmd.args.string("part").unwrap_or_default() {
						"tab" => Part::Tab,
						"chat" => Part::Chat,
						"nametag" => Part::NameTag,
						_ => return Err("Use tab, chat or nametag".into()),
					};
					visibility(ctx, cmd, show, &[part])
				}),
		),
	)
}

pub(crate) fn register(ctx: &mut GameContext) {
	ctx.commands.register(
		literal("bot")
			.requires_permission_or_level(PERMISSION, 2)
			.then(
				literal("add").executes(|ctx, cmd| add(ctx, cmd, 1)).then(
					argument(
						"count",
						ArgumentType::Integer {
							min: Some(1),
							max: Some(MAX_ADD),
						},
					)
					.executes(|ctx, cmd| add(ctx, cmd, cmd.args.integer("count").unwrap_or(1)))
					.then(skill_argument("skill").executes(|ctx, cmd| add(ctx, cmd, cmd.args.integer("count").unwrap_or(1)))),
				),
			)
			.then(literal("spawn").then(argument("name", ArgumentType::Word).executes(spawn_named)))
			.then(literal("remove").then(bot_argument().executes(remove)))
			.then(literal("list").executes(list))
			.then(literal("info").then(bot_argument().executes(info)))
			.then(literal("follow").then(bot_argument().executes(|ctx, cmd| {
				let sender = cmd.player()?;
				order(ctx, cmd, Order::Follow(EntityRef::Player(sender)))
			})))
			.then(literal("come").then(bot_argument().executes(|ctx, cmd| {
				let sender = cmd.player()?;
				let position = ctx.players.get(sender).map(|p| p.position).ok_or("You are not online")?;
				order(ctx, cmd, Order::GoTo(position))
			})))
			.then(literal("stay").then(bot_argument().executes(|ctx, cmd| order(ctx, cmd, Order::Idle))))
			.then(literal("free").then(bot_argument().executes(|ctx, cmd| order(ctx, cmd, Order::None))))
			.then(literal("attack").then(bot_argument().then(argument("target", ArgumentType::Player).executes(|ctx, cmd| {
				let target = cmd.args.player("target").ok_or("Specify a player")?;
				order(ctx, cmd, Order::Attack(EntityRef::Player(target)))
			}))))
			.then(
				literal("targets").then(
					bot_argument().then(
						argument("mode", ArgumentType::Word)
							.suggests(|_, _, _| ["everyone", "monsters", "players", "peaceful"].map(String::from).to_vec())
							.executes(targets),
					),
				),
			)
			.then(literal("skill").then(bot_argument().then(skill_argument("level").executes(skill))))
			.then(visibility_command("hide", false))
			.then(visibility_command("show", true))
			.then(literal("say").then(bot_argument().then(argument("message", ArgumentType::Greedy).executes(say)))),
	);
}

fn add(ctx: &mut GameContext, cmd: &CommandContext, count: i32) -> CommandResult {
	let spawn = cmd.sender.player().and_then(|p| ctx.players.get(p)).map(|p| (p.instance(), p.position));
	let level = skill_level(cmd, "skill")?;
	let mut names = Vec::new();
	for _ in 0..count.clamp(1, MAX_ADD) {
		let mut spec = BotSpec::new();
		if let Some((instance, position)) = spawn {
			spec = spec.spawn(instance, position);
		}
		if let Some(level) = level {
			spec = spec.skill_level(level);
		}
		match crate::spawn(ctx, spec) {
			Ok(id) => names.extend(crate::info(ctx, id).map(|i| i.name.clone())),
			Err(e) => {
				if names.is_empty() {
					return Err(e.to_string().into());
				}
				break;
			}
		}
	}
	cmd.reply(ctx, TextComponent::new(format!("Added {} bot(s): {}", names.len(), names.join(", "))).color(TextColor::Green));
	Ok(())
}

fn spawn_named(ctx: &mut GameContext, cmd: &CommandContext) -> CommandResult {
	let name = cmd.args.string("name").ok_or("Specify a name")?.to_string();
	let mut spec = BotSpec::new().name(name.clone());
	if let Some((instance, position)) = cmd.sender.player().and_then(|p| ctx.players.get(p)).map(|p| (p.instance(), p.position)) {
		spec = spec.spawn(instance, position);
	}
	crate::spawn(ctx, spec).map_err(|e| e.to_string())?;
	cmd.reply(ctx, TextComponent::new(format!("Added bot {name}")).color(TextColor::Green));
	Ok(())
}

fn remove(ctx: &mut GameContext, cmd: &CommandContext) -> CommandResult {
	let ids = selected(ctx, cmd)?;
	let removed = ids.into_iter().filter(|id| crate::remove(ctx, *id)).count();
	cmd.reply(ctx, TextComponent::new(format!("Removed {removed} bot(s)")).color(TextColor::Green));
	Ok(())
}

fn list(ctx: &mut GameContext, cmd: &CommandContext) -> CommandResult {
	let ids = crate::bots(ctx);
	if ids.is_empty() {
		cmd.reply(ctx, "There are no bots");
		return Ok(());
	}
	let names: Vec<String> = ids
		.iter()
		.filter_map(|id| crate::info(ctx, *id))
		.map(|i| format!("{} ({})", i.name, i.behavior.as_deref().unwrap_or("joining")))
		.collect();
	cmd.reply(ctx, format!("{} bot(s): {}", names.len(), names.join(", ")));
	Ok(())
}

fn info(ctx: &mut GameContext, cmd: &CommandContext) -> CommandResult {
	for id in selected(ctx, cmd)?.into_iter().take(5) {
		let Some(info) = crate::info(ctx, id) else { continue };
		let health = info
			.player
			.and_then(|p| ctx.players.get(p))
			.map_or("offline".to_string(), |p| format!("{:.1}/{:.1}", p.health().current(), p.health().max()));
		let target = crate::target_of(ctx, id).map_or("none".to_string(), |t| match t {
			EntityRef::Player(p) => ctx.players.get(p).map_or("a player".to_string(), |p| p.name.clone()),
			EntityRef::Entity(e) => ctx
				.entities
				.get(e)
				.map_or("an entity".to_string(), |e| e.entity_type().name().trim_start_matches("minecraft:").to_string()),
		});
		let level = info.skill_level.map_or("custom".to_string(), |l| l.to_string());
		let hidden: Vec<&str> = [(!info.listed, "tab"), (!info.chat, "chat"), (!info.name_tag, "name tag")]
			.into_iter()
			.filter_map(|(hidden, part)| hidden.then_some(part))
			.collect();
		let hidden = if hidden.is_empty() {
			"nothing".to_string()
		} else {
			hidden.join(", ")
		};
		let text = format!(
			"{}: doing {}, health {health}, target {target}, order {:?}, skill {level}, reaction {} ticks, aim error {:.1}, ping {} ms, hidden: {hidden}",
			info.name,
			info.behavior.as_deref().unwrap_or("nothing"),
			info.order,
			info.skill.reaction_ticks,
			info.skill.aim_error,
			info.personality.ping_ms
		);
		cmd.reply(ctx, text);
	}
	Ok(())
}

fn order(ctx: &mut GameContext, cmd: &CommandContext, order: Order) -> CommandResult {
	let ids = selected(ctx, cmd)?;
	let count = ids.len();
	for id in ids {
		crate::set_order(ctx, id, order.clone());
	}
	cmd.reply(ctx, TextComponent::new(format!("Gave the order to {count} bot(s)")).color(TextColor::Green));
	Ok(())
}

fn targets(ctx: &mut GameContext, cmd: &CommandContext) -> CommandResult {
	let mode = cmd.args.string("mode").ok_or("Specify a mode")?;
	let targets = match mode {
		"everyone" => Targets::everyone(),
		"monsters" => Targets::monsters(),
		"players" => Targets {
			players: true,
			..Targets::default()
		},
		"peaceful" => Targets::peaceful(),
		_ => return Err("Use everyone, monsters, players or peaceful".into()),
	};
	let ids = selected(ctx, cmd)?;
	for id in &ids {
		crate::set_targets(ctx, *id, targets.clone());
	}
	cmd.reply(ctx, TextComponent::new(format!("Changed the targets of {} bot(s)", ids.len())).color(TextColor::Green));
	Ok(())
}

fn skill(ctx: &mut GameContext, cmd: &CommandContext) -> CommandResult {
	let level = skill_level(cmd, "level")?.ok_or("Specify a skill")?;
	let ids = selected(ctx, cmd)?;
	for id in &ids {
		crate::set_skill_level(ctx, *id, level);
	}
	cmd.reply(ctx, TextComponent::new(format!("Changed the skill of {} bot(s) to {level}", ids.len())).color(TextColor::Green));
	Ok(())
}

fn visibility(ctx: &mut GameContext, cmd: &CommandContext, show: bool, parts: &[Part]) -> CommandResult {
	let ids = selected(ctx, cmd)?;
	for id in &ids {
		for part in parts {
			match part {
				Part::Tab => crate::set_listed(ctx, *id, show),
				Part::Chat => crate::set_chat(ctx, *id, show),
				Part::NameTag => crate::set_name_tag(ctx, *id, show),
			};
		}
	}
	let verb = if show {
		"Showed"
	} else {
		"Hid"
	};
	cmd.reply(ctx, TextComponent::new(format!("{verb} {} bot(s)", ids.len())).color(TextColor::Green));
	Ok(())
}

fn say(ctx: &mut GameContext, cmd: &CommandContext) -> CommandResult {
	let message = cmd.args.string("message").ok_or("Specify a message")?.to_string();
	for id in selected(ctx, cmd)? {
		crate::say(ctx, id, message.clone());
	}
	Ok(())
}

use scaffolding_core::instance::dimension::DimensionType;
use scaffolding_core::instance::generator::{FlatGenerator, FlatLayer};
use scaffolding_core::inventory::slot;
use scaffolding_core::item::ItemPredicate;
use scaffolding_core::player::gamemode::GameMode;
use scaffolding_core::testing::{self, TestClient};
use scaffolding_core::{CommandSender, GameContext, Instance, ItemStack, PlayerId, Vec3};

fn setup(names: &[&str]) -> (GameContext, Vec<(PlayerId, TestClient)>) {
	let mut ctx = testing::context();
	super::register(&mut ctx.commands);
	let stone = scaffolding_core::instance::block::default_state("minecraft:stone").unwrap();
	let generator = FlatGenerator::new(&DimensionType::OVERWORLD, &[FlatLayer::new(stone, 4)], "minecraft:plains");
	let instance = ctx.instances.add(Instance::new(DimensionType::OVERWORLD, generator));
	let players = names
		.iter()
		.map(|name| testing::add_player(&mut ctx, name, instance, Vec3::new(0.5, -60.0, 0.5), GameMode::Survival))
		.collect();
	(ctx, players)
}

fn count(ctx: &GameContext, player: PlayerId, name: &str) -> i32 {
	let item = ItemStack::of(name).unwrap().item();
	let inventory = ctx.players.get(player).unwrap().inventory();
	inventory.count_items(|s| s.item() == item) + inventory.cursor().filter(|s| s.item() == item).map_or(0, |s| s.count())
}

fn dropped(ctx: &GameContext) -> Vec<(i32, i32)> {
	ctx.entities.iter().filter_map(|(_, e)| e.dropped_item()).map(|d| (d.stack().item(), d.stack().count())).collect()
}

#[test]
fn give_splits_stacks_and_checks_the_limit() {
	let (mut ctx, players) = setup(&["Alex"]);
	let alex = players[0].0;
	assert_eq!(ctx.execute_remote_command("give Alex minecraft:diamond 70"), ["Gave 70 [diamond] to Alex"]);
	assert_eq!(count(&ctx, alex, "diamond"), 70);
	let inventory = ctx.players.get(alex).unwrap().inventory();
	assert_eq!(inventory.get(slot::hotbar(0)).map(ItemStack::count), Some(64));
	assert_eq!(inventory.get(slot::hotbar(1)).map(ItemStack::count), Some(6));

	// One item with no count, and a stack size of 1 for tools.
	ctx.execute_remote_command("give Alex diamond_sword");
	assert_eq!(count(&ctx, alex, "diamond_sword"), 1);
	assert_eq!(ctx.execute_remote_command("give Alex diamond_sword 101"), ["Can't give more than 100 of diamond_sword"]);
	assert_eq!(ctx.execute_remote_command("give Alex ender_pearl 1601"), ["Can't give more than 1600 of ender_pearl"]);
	assert_eq!(count(&ctx, alex, "diamond_sword"), 1);
	assert_eq!(count(&ctx, alex, "ender_pearl"), 0);
}

#[test]
fn give_with_components() {
	let (mut ctx, players) = setup(&["Alex"]);
	let alex = players[0].0;
	let reply = ctx.execute_remote_command(r#"give Alex diamond[max_stack_size=1,custom_name={text:"Gem",color:"aqua"},enchantment_glint_override=true] 3"#);
	assert_eq!(reply, ["Gave 3 [diamond] to Alex"]);
	let inventory = ctx.players.get(alex).unwrap().inventory();
	for i in 0..3 {
		let stack = inventory.get(slot::hotbar(i)).unwrap();
		assert_eq!((stack.count(), stack.max_stack_size(), stack.glint()), (1, 1, Some(true)));
		assert!(stack.custom_name().is_some());
	}
	// The limit uses the stack size from the components.
	assert_eq!(ctx.execute_remote_command("give Alex diamond[max_stack_size=1] 101"), ["Can't give more than 100 of diamond"]);
	// Stacks with the same components stack together, and other stacks do not.
	ctx.execute_remote_command("give Alex apple[custom_name=Red] 2");
	ctx.execute_remote_command("give Alex apple[custom_name=Red] 2");
	ctx.execute_remote_command("give Alex apple");
	let inventory = ctx.players.get(alex).unwrap().inventory();
	assert_eq!(inventory.get(slot::hotbar(3)).map(|s| (s.count(), s.custom_name().is_some())), Some((4, true)));
	assert_eq!(inventory.get(slot::hotbar(4)).map(|s| (s.count(), s.custom_name().is_some())), Some((1, false)));
}

#[test]
fn give_drops_what_does_not_fit() {
	let (mut ctx, players) = setup(&["Alex"]);
	let alex = players[0].0;
	let inventory = ctx.players.get_mut(alex).unwrap().inventory_mut();
	for i in slot::MAIN.chain(slot::HOTBAR) {
		inventory.set(i, ItemStack::of("stone").unwrap().with_count(64));
	}
	inventory.set(slot::hotbar(0), ItemStack::of("diamond").unwrap().with_count(60));
	ctx.execute_remote_command("give Alex diamond 10");
	assert_eq!(count(&ctx, alex, "diamond"), 64);
	let diamond = ItemStack::of("diamond").unwrap().item();
	assert_eq!(dropped(&ctx), [(diamond, 6)]);
	let item = ctx.entities.iter().find_map(|(_, e)| e.dropped_item()).unwrap();
	assert_eq!(item.thrower(), Some(alex));
}

#[test]
fn give_to_many_players_and_errors() {
	let (mut ctx, players) = setup(&["Alex", "Bob"]);
	assert_eq!(ctx.execute_remote_command("give @a minecraft:apple 3"), ["Gave 3 [apple] to 2 players"]);
	for (player, _) in &players {
		assert_eq!(count(&ctx, *player, "apple"), 3);
	}
	assert_eq!(ctx.execute_remote_command("give Nobody apple")[0], "No player was found");
	assert_eq!(ctx.execute_remote_command("give Alex not_an_item")[0], "Unknown item 'not_an_item'");
	assert_eq!(ctx.execute_remote_command("give Alex air")[0], "Unknown item 'air'");
	assert_eq!(ctx.execute_remote_command("give Alex diamond[nothing=1]")[0], "Unknown component 'minecraft:nothing'");
	assert_eq!(ctx.execute_remote_command("give Alex diamond[max_stack_size=100]")[0], "Malformed 'minecraft:max_stack_size' component");
	assert!(ctx.execute_remote_command("give Alex apple 0")[0].contains("must not be less than 1"));
	assert!(ctx.execute_remote_command("give @e[type=zombie] apple")[0].starts_with("Only players may be affected"));
	assert_eq!(count(&ctx, players[0].0, "apple"), 3);
}

#[test]
fn clear_counts_removes_and_reports() {
	let (mut ctx, players) = setup(&["Alex", "Bob"]);
	let (alex, bob) = (players[0].0, players[1].0);
	ctx.execute_remote_command("give @a diamond 10");
	ctx.execute_remote_command("give Alex stone 5");
	ctx.players.get_mut(alex).unwrap().inventory_mut().set(slot::HEAD, ItemStack::of("diamond_helmet"));
	ctx.players.get_mut(alex).unwrap().inventory_mut().set_cursor(ItemStack::of("diamond").unwrap().with_count(4));

	assert_eq!(ctx.execute_remote_command("clear Alex diamond 0"), ["Found 14 matching item(s) on player Alex"]);
	assert_eq!(count(&ctx, alex, "diamond"), 14);
	assert_eq!(ctx.execute_remote_command("clear Alex minecraft:diamond 12"), ["Removed 12 item(s) from player Alex"]);
	assert_eq!(count(&ctx, alex, "diamond"), 2);
	assert_eq!(ctx.execute_remote_command("clear @a diamond"), ["Removed 12 item(s) from 2 players"]);
	assert_eq!((count(&ctx, alex, "diamond"), count(&ctx, bob, "diamond")), (0, 0));
	assert_eq!(ctx.execute_remote_command("clear Alex diamond"), ["No items were found on player Alex"]);
	assert_eq!(ctx.execute_remote_command("clear Alex * 0"), ["Found 6 matching item(s) on player Alex"]);
	assert_eq!(ctx.execute_remote_command("clear Alex"), ["Removed 6 item(s) from player Alex"]);
	assert_eq!(ctx.players.get(alex).unwrap().inventory().iter().count(), 0);
	assert_eq!(ctx.execute_remote_command("clear Alex #minecraft:logs")[0], "Item tags are not supported yet");
}

#[test]
fn clear_with_no_target_clears_the_sender() {
	let (mut ctx, players) = setup(&["Alex"]);
	let alex = players[0].0;
	ctx.set_permission_level(alex, 2);
	ctx.execute_remote_command("give Alex diamond 3");
	ctx.execute_command(CommandSender::Player(alex), "clear");
	assert_eq!(count(&ctx, alex, "diamond"), 0);
	// The console has no inventory.
	assert_eq!(ctx.execute_remote_command("clear"), ["Only a player can use this command"]);
}

#[test]
fn clear_items_limits_and_uses_the_cursor() {
	let mut inventory = scaffolding_core::PlayerInventory::new();
	inventory.set(slot::hotbar(0), ItemStack::of("apple").unwrap().with_count(2));
	inventory.set_cursor(ItemStack::of("apple").unwrap().with_count(5));
	let apple = ItemPredicate::Item(ItemStack::of("apple").unwrap().item());
	assert_eq!(super::clear_items(&mut inventory, apple, Some(4)), 4);
	assert_eq!(inventory.cursor().map(ItemStack::count), Some(3));
	assert_eq!(super::clear_items(&mut inventory, ItemPredicate::Any, None), 3);
	assert!(inventory.cursor().is_none());
}

/// A context with `VanillaCommandsPlugin` and its list files in a new temporary folder.
fn setup_with_lists(test: &str, names: &[&str]) -> (GameContext, Vec<(PlayerId, TestClient)>, std::path::PathBuf) {
	use scaffolding_core::Plugin;
	let dir = std::env::temp_dir().join(format!("scaffolding-vanilla-{test}-{}", std::process::id()));
	let _ = std::fs::remove_dir_all(&dir);
	let mut ctx = testing::context();
	super::VanillaCommandsPlugin::new().data_dir(&dir).on_enable(&mut ctx);
	let generator = FlatGenerator::new(&DimensionType::OVERWORLD, &[], "minecraft:plains");
	let instance = ctx.instances.add(Instance::new(DimensionType::OVERWORLD, generator));
	let players = names
		.iter()
		.map(|name| testing::add_player(&mut ctx, name, instance, Vec3::new(0.5, -60.0, 0.5), GameMode::Survival))
		.collect();
	(ctx, players, dir)
}

#[test]
fn gamemode_uses_vanilla_targets_and_messages() {
	let (mut ctx, players) = setup(&["Alex", "Bob"]);
	let (alex, bob) = (players[0].0, players[1].0);
	ctx.set_permission_level(alex, 2);
	ctx.execute_command(CommandSender::Player(alex), "gamemode creative");
	assert_eq!(ctx.players.get(alex).unwrap().game_mode, GameMode::Creative);
	assert_eq!(ctx.execute_remote_command("gamemode adventure Bob"), ["Set Bob's game mode to Adventure Mode"]);
	assert_eq!(
		ctx.execute_remote_command("gamemode spectator @a"),
		["Set Alex's game mode to Spectator Mode", "Set Bob's game mode to Spectator Mode"]
	);
	// A player who already has the game mode gets no message.
	assert!(ctx.execute_remote_command("gamemode spectator @a").is_empty());
	assert_eq!(ctx.players.get(bob).unwrap().game_mode, GameMode::Spectator);
	assert_eq!(ctx.execute_remote_command("gamemode creative"), ["Only a player can use this command"]);
}

#[test]
fn ban_pardon_and_banlist() {
	let (mut ctx, _players, dir) = setup_with_lists("bans", &["Alex"]);
	assert_eq!(ctx.execute_remote_command("ban Griefer Griefing"), ["Banned Griefer: Griefing"]);
	assert_eq!(ctx.execute_remote_command("ban griefer"), ["Nothing changed. The player is already banned"]);
	assert_eq!(ctx.execute_remote_command("ban Alex"), ["Banned Alex: Banned by an operator."]);
	assert!(dir.join("banned-players.json").exists());
	let lists = crate::lists::ServerLists::get(&ctx).unwrap().read();
	assert_eq!(lists.bans.len(), 2);
	assert!(lists.bans.iter().any(|b| b.name == "Alex" && b.uuid.is_some()));
	drop(lists);
	assert_eq!(ctx.execute_remote_command("banlist players")[0], "There are 2 ban(s):");
	assert_eq!(ctx.execute_remote_command("pardon Griefer"), ["Unbanned Griefer"]);
	assert_eq!(ctx.execute_remote_command("pardon Griefer"), ["Nothing changed. The player isn't banned"]);

	assert_eq!(ctx.execute_remote_command("ban-ip 10.0.0.1 Spam"), ["Banned IP 10.0.0.1: Spam"]);
	assert_eq!(ctx.execute_remote_command("ban-ip 10.0.0.1"), ["Nothing changed. That IP is already banned"]);
	assert_eq!(ctx.execute_remote_command("ban-ip nobody"), ["Invalid IP address or unknown player"]);
	assert_eq!(ctx.execute_remote_command("banlist ips"), ["There are 1 ban(s):", "10.0.0.1 was banned by Rcon: Spam"]);
	assert_eq!(ctx.execute_remote_command("pardon-ip 10.0.0.1"), ["Unbanned IP 10.0.0.1"]);
	assert_eq!(ctx.execute_remote_command("pardon-ip 10.0.0.1"), ["Nothing changed. That IP isn't banned"]);
	let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn op_deop_and_whitelist() {
	let (mut ctx, players, dir) = setup_with_lists("ops", &["Alex"]);
	let alex = players[0].0;
	assert_eq!(ctx.execute_remote_command("op Alex"), ["Made Alex a server operator"]);
	assert!(ctx.players.get(alex).unwrap().permission_level() >= 3);
	assert_eq!(ctx.execute_remote_command("op Alex"), ["Nothing changed. The player already is an operator"]);
	assert_eq!(ctx.execute_remote_command("deop Alex"), ["Made Alex no longer a server operator"]);
	assert_eq!(ctx.execute_remote_command("deop Alex"), ["Nothing changed. The player is not an operator"]);

	assert_eq!(ctx.execute_remote_command("whitelist on"), ["Whitelist is now turned on"]);
	assert_eq!(ctx.execute_remote_command("whitelist on"), ["Whitelist is already turned on"]);
	assert_eq!(ctx.execute_remote_command("whitelist list"), ["There are no whitelisted players"]);
	assert_eq!(ctx.execute_remote_command("whitelist add @a"), ["Added Alex to the whitelist"]);
	assert_eq!(ctx.execute_remote_command("whitelist add Friend"), ["Added Friend to the whitelist"]);
	assert_eq!(ctx.execute_remote_command("whitelist add friend"), ["Player is already whitelisted"]);
	assert_eq!(ctx.execute_remote_command("whitelist list"), ["There are 2 whitelisted player(s): Alex, Friend"]);
	assert_eq!(ctx.execute_remote_command("whitelist remove Friend"), ["Removed Friend from the whitelist"]);
	assert_eq!(ctx.execute_remote_command("whitelist remove Friend"), ["Player is not whitelisted"]);
	assert_eq!(ctx.execute_remote_command("whitelist reload"), ["Reloaded the whitelist"]);
	assert_eq!(ctx.execute_remote_command("whitelist list"), ["There are 1 whitelisted player(s): Alex"]);
	assert!(crate::lists::ServerLists::get(&ctx).unwrap().read().settings.whitelist_enabled);
	let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn enforce_whitelist_kicks_unlisted_players() {
	let (mut ctx, mut players, dir) = setup_with_lists("enforce", &["Alex", "Bob", "Admin", "Carol"]);
	ctx.execute_remote_command("op Admin");
	ctx.execute_remote_command("whitelist add Alex");
	ctx.execute_remote_command("whitelist add Carol");

	// Without enforce_whitelist, the online players stay.
	ctx.execute_remote_command("whitelist on");
	assert!(players.iter_mut().all(|(_, client)| !client.is_disconnected()));
	ctx.execute_remote_command("whitelist off");

	crate::lists::ServerLists::get(&ctx).unwrap().write().settings.enforce_whitelist = true;
	ctx.execute_remote_command("whitelist on");
	let kicked: Vec<bool> = players.iter_mut().map(|(_, client)| client.is_disconnected()).collect();
	assert_eq!(kicked, [false, true, false, false], "only Bob is not on the whitelist and is not an operator");

	ctx.execute_remote_command("whitelist remove Carol");
	assert!(players[3].1.is_disconnected());
	assert!(!players[0].1.is_disconnected());
	let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn teleport_uses_java_coordinate_target_and_facing_forms() {
	let mut ctx = testing::context();
	super::register(&mut ctx.commands);
	let world = ctx.instances.add(Instance::new(DimensionType::OVERWORLD, scaffolding_core::instance::generator::VoidGenerator));
	let nether = ctx.instances.add(Instance::new(DimensionType::THE_NETHER, scaffolding_core::instance::generator::VoidGenerator));
	let spawn = Vec3::new(0.5, 64.0, 0.5);
	let (alex, _) = testing::add_player(&mut ctx, "Alex", world, spawn, GameMode::Creative);
	let (steve, _) = testing::add_player(&mut ctx, "Steve", nether, spawn, GameMode::Creative);
	let sender = CommandSender::Player(alex);
	ctx.execute_command(sender, "/tp 8 70 8");
	testing::tick(&mut ctx);
	assert_eq!(ctx.players.get(alex).unwrap().position, spawn);
	ctx.set_permission_level(alex, 2);
	let mob = scaffolding_core::Entity::new(scaffolding_core::EntityType::from_name("minecraft:pig").unwrap(), spawn);
	let mob = ctx.spawn_entity(world, mob).unwrap();

	ctx.execute_command(sender, "/tp ^ ^1 ^2");
	testing::tick(&mut ctx);
	let position = ctx.players.get(alex).unwrap().position;
	assert!((position.x - 0.5).abs() < 1e-6 && (position.y - 65.0).abs() < 1e-6 && (position.z - 2.5).abs() < 1e-6);

	ctx.execute_command(sender, "/tp @s 8 70 8 -45 20");
	testing::tick(&mut ctx);
	let player = ctx.players.get(alex).unwrap();
	assert_eq!(player.position, Vec3::new(8.5, 70.0, 8.5));
	assert_eq!((player.yaw, player.pitch), (-45.0, 20.0));

	ctx.execute_command(sender, "/tp @s ~ ~ ~ ~15 ~-5");
	testing::tick(&mut ctx);
	let player = ctx.players.get(alex).unwrap();
	assert_eq!((player.yaw, player.pitch), (-30.0, 15.0));

	ctx.execute_command(sender, "/teleport Alex Steve");
	testing::tick(&mut ctx);
	assert_eq!(ctx.players.get(alex).unwrap().instance(), nether);

	ctx.execute_command(CommandSender::Console, "/tp @a 0 80 0 facing 10 80 0");
	testing::tick(&mut ctx);
	for id in [alex, steve] {
		let player = ctx.players.get(id).unwrap();
		assert_eq!(player.instance(), world);
		assert_eq!(player.position, Vec3::new(0.5, 80.0, 0.5));
		assert_eq!((player.yaw, player.pitch), (-90.0, 0.0));
	}

	ctx.execute_command(sender, "/tp @s 0 80 1 facing entity Steve eyes");
	testing::tick(&mut ctx);
	let player = ctx.players.get(alex).unwrap();
	assert_eq!(player.position, Vec3::new(0.5, 80.0, 1.5));
	assert!(player.pitch < 0.0);

	ctx.execute_command(sender, "/tp @e[type=minecraft:pig] Steve");
	testing::tick(&mut ctx);
	let entity = ctx.entities.get(mob).unwrap();
	assert_eq!(entity.position().x, 0.5);
	assert_eq!(entity.position().z, 0.5);
	assert!(entity.position().y > 79.0);

	ctx.execute_command(sender, "/tp @s 9 90 9 NaN 0");
	testing::tick(&mut ctx);
	assert_eq!(ctx.players.get(alex).unwrap().position, Vec3::new(0.5, 80.0, 1.5));
}

#[test]
fn time_set_add_and_query() {
	let (mut ctx, players) = setup(&["Alex"]);
	let instance = ctx.players.get(players[0].0).unwrap().instance();
	let time = |ctx: &GameContext| ctx.instances.get(instance).unwrap().time().time();

	assert_eq!(ctx.execute_remote_command("time set night"), ["Set the time to 13000"]);
	assert_eq!(time(&ctx), 13000);
	assert_eq!(ctx.execute_remote_command("time set 1d"), ["Set the time to 24000"]);
	assert_eq!(ctx.execute_remote_command("time query day"), ["The time is 1"]);
	assert_eq!(ctx.execute_remote_command("time add 0.5s"), ["Set the time to 10"]);
	assert_eq!(time(&ctx), 24010);
	assert_eq!(ctx.execute_remote_command("time query daytime"), ["The time is 10"]);
	assert_eq!(ctx.execute_remote_command("time set 6000t"), ["Set the time to 6000"]);
	assert_eq!(ctx.execute_remote_command("time query gametime"), ["The time is 0"]);

	assert_eq!(ctx.execute_remote_command("time set 5x")[0], "Invalid unit");
	assert!(ctx.execute_remote_command("time set -1")[0].contains("must not be less than 0"));
	assert_eq!(time(&ctx), 6000);
}

#[test]
fn worldborder_changes_the_border_of_the_instance() {
	let (mut ctx, players) = setup(&["Alex"]);
	let alex = players[0].0;
	let instance = ctx.players.get(alex).unwrap().instance();
	let border = |ctx: &GameContext| ctx.instances.get(instance).unwrap().world_border().clone();
	let run = |ctx: &mut GameContext, command: &str| ctx.execute_remote_command(command);

	assert_eq!(run(&mut ctx, "worldborder get"), ["The world border is currently 59999968 block(s) wide"]);
	assert_eq!(run(&mut ctx, "worldborder set 100"), ["Set the world border to 100.0 block(s) wide"]);
	assert_eq!(run(&mut ctx, "worldborder set 100"), ["Nothing changed. The world border is already that size"]);
	assert_eq!(run(&mut ctx, "worldborder set 0.5"), ["World border cannot be smaller than 1 block wide"]);
	assert!(run(&mut ctx, "worldborder set 60000000")[0].contains("must not be more than"));
	assert_eq!(run(&mut ctx, "worldborder add -50 10s"), ["Shrinking the world border to 50.0 block(s) wide over 10.00 second(s)"]);
	assert_eq!((border(&ctx).target_size(), border(&ctx).remaining_ticks()), (50.0, 200));
	// `add` with a time adds the time to the ticks that are left.
	assert_eq!(run(&mut ctx, "worldborder add 10 100"), ["Growing the world border to 110.0 block(s) wide over 15.00 second(s)"]);
	assert_eq!((border(&ctx).target_size(), border(&ctx).remaining_ticks()), (110.0, 300));
	assert_eq!(run(&mut ctx, "worldborder add 5"), ["Set the world border to 105.0 block(s) wide"]);
	assert!(!border(&ctx).is_moving());

	// A whole number is the center of the block.
	assert_eq!(run(&mut ctx, "worldborder center 10 -20"), ["Set the center of the world border to 10.50, -19.50"]);
	assert_eq!(run(&mut ctx, "worldborder center 10.5 -19.5"), ["Nothing changed. The world border is already centered there"]);
	assert_eq!(run(&mut ctx, "worldborder center 30000000 0"), ["World border cannot be further out than 2.9999984E7 blocks"]);
	assert_eq!(run(&mut ctx, "worldborder center ~ ~")[0], "Relative coordinates (~) need a player as the sender");
	assert_eq!(run(&mut ctx, "worldborder center 1")[0], "Incomplete (expected 2 coordinates)");
	assert_eq!((border(&ctx).center_x(), border(&ctx).center_z()), (10.5, -19.5));

	assert_eq!(run(&mut ctx, "worldborder damage amount 1"), ["Set the world border damage to 1.00 per block each second"]);
	assert_eq!(run(&mut ctx, "worldborder damage amount 1"), ["Nothing changed. The world border damage is already that amount"]);
	assert_eq!(run(&mut ctx, "worldborder damage buffer 2.5"), ["Set the world border damage buffer to 2.50 block(s)"]);
	assert!(run(&mut ctx, "worldborder damage buffer -1")[0].contains("must not be less than"));
	assert_eq!(run(&mut ctx, "worldborder warning distance 8"), ["Set the world border warning distance to 8 block(s)"]);
	assert_eq!(run(&mut ctx, "worldborder warning time 10s"), ["Set the world border warning time to 10.00 second(s)"]);
	assert_eq!(
		run(&mut ctx, "worldborder warning time 200"),
		["Nothing changed. The world border warning is already that amount of time"]
	);
	let b = border(&ctx);
	assert_eq!((b.damage_per_block(), b.safe_zone(), b.warning_blocks(), b.warning_time()), (1.0, 2.5, 8, 200));
}

#[test]
fn worldborder_center_is_relative_to_the_player() {
	let (mut ctx, players) = setup(&["Alex"]);
	let alex = players[0].0;
	let instance = ctx.players.get(alex).unwrap().instance();
	ctx.execute_command(CommandSender::Player(alex), "worldborder center 3 3");
	assert_eq!(ctx.instances.get(instance).unwrap().world_border().center_x(), 0.0, "level 0 cannot use it");
	ctx.set_permission_level(alex, 2);
	ctx.execute_command(CommandSender::Player(alex), "worldborder center ~ ~5");
	let border = ctx.instances.get(instance).unwrap().world_border();
	assert_eq!((border.center_x(), border.center_z()), (0.5, 5.5));
}

#[test]
fn time_needs_level_2() {
	let (mut ctx, players) = setup(&["Alex"]);
	let alex = players[0].0;
	ctx.execute_command(CommandSender::Player(alex), "time set night");
	let instance = ctx.players.get(alex).unwrap().instance();
	assert_eq!(ctx.instances.get(instance).unwrap().time().time_of_day(), scaffolding_core::instance::time::NOON);
}

#[test]
fn setworldspawn_moves_the_spawn_of_the_instance() {
	let (mut ctx, players) = setup(&["Alex"]);
	let alex = players[0].0;
	let instance = ctx.players.get(alex).unwrap().instance();
	let spawn = |ctx: &GameContext| ctx.instances.get(instance).unwrap().spawn;

	assert_eq!(
		ctx.execute_remote_command("setworldspawn 10 -61 -3.5 90 0"),
		["Set the world spawn point to 10, -61, -4 [90] in minecraft:overworld"]
	);
	let s = spawn(&ctx);
	assert_eq!((s.x, s.y, s.z, s.yaw), (10, -61, -4, 90.0));
	assert_eq!(ctx.execute_remote_command("setworldspawn 0 -65 0")[0], "That position is out of this world!");
	assert_eq!(ctx.execute_remote_command("setworldspawn ~ ~ ~")[0], "Relative coordinates (~ and ^) need a player as the sender");

	// Without a position, the block of the player.
	ctx.set_permission_level(alex, 2);
	ctx.execute_command(CommandSender::Player(alex), "setworldspawn");
	let s = spawn(&ctx);
	assert_eq!((s.x, s.y, s.z), (0, -60, 0));
	assert!(ctx.execute_remote_command("seed")[0].starts_with("There is no vanilla level"));
}

#[test]
fn spawnpoint_sets_a_forced_respawn_point() {
	let (mut ctx, players) = setup(&["Alex", "Bob"]);
	let (alex, bob) = (players[0].0, players[1].0);
	ctx.commands.register(super::spawnpoint_command());

	assert_eq!(
		ctx.execute_remote_command("spawnpoint @a 5 -60 5 ~ ~"),
		["Set spawn point to 5, -60, 5 [0] in minecraft:overworld for 2 players"]
	);
	for player in [alex, bob] {
		let point = crate::respawn::respawn_point(&ctx, player).unwrap();
		assert_eq!((point.position, point.forced), (scaffolding_core::BlockPos::new(5, -60, 5), true));
	}
	ctx.set_permission_level(alex, 2);
	ctx.execute_command(CommandSender::Player(alex), "spawnpoint");
	assert_eq!(crate::respawn::respawn_point(&ctx, alex).unwrap().position, scaffolding_core::BlockPos::new(0, -60, 0));
	assert_eq!(ctx.execute_remote_command("spawnpoint")[0], "Only a player can use this command");
}

#[cfg(feature = "mobs")]
#[test]
fn summon_makes_vanilla_mobs() {
	use crate::mobs::{MobKind, MobState};
	let (mut ctx, _) = setup(&["Alex"]);
	assert_eq!(ctx.execute_remote_command("summon minecraft:zombie 3 -60 4"), ["Summoned new zombie"]);
	let (_, zombie) = ctx.entities.iter().find(|(_, e)| e.get::<MobState>().is_some()).unwrap();
	assert_eq!(zombie.get::<MobState>().unwrap().kind, MobKind::Zombie);
	// As in vanilla, a whole number is the center of the block.
	assert_eq!(zombie.position(), Vec3::new(3.5, -60.0, 4.5));
	assert!(!zombie.get::<MobState>().unwrap().persistent);

	// Without a position, the console uses the spawn of the overworld. Animals stay.
	assert_eq!(ctx.execute_remote_command("summon cow"), ["Summoned new cow"]);
	let cow = ctx.entities.iter().filter_map(|(_, e)| e.get::<MobState>()).find(|s| s.kind == MobKind::Cow).unwrap();
	assert!(cow.persistent);
	assert_eq!(ctx.execute_remote_command("summon lightning_bolt 0 -60 0"), ["Summoned new lightning_bolt"]);

	assert_eq!(ctx.execute_remote_command("summon player 0 -60 0"), ["Summoning player is not supported yet"]);
	assert_eq!(ctx.execute_remote_command("summon zombie 0 30000000 0"), ["Invalid position for summon"]);
	assert!(!ctx.execute_remote_command("summon #minecraft:zombies")[0].starts_with("Summoned"));
}

#[test]
fn kill_uses_the_death_pipeline_and_removes_nonliving_entities() {
	let (mut ctx, players) = setup(&["Alex", "Bob"]);
	let (alex, bob) = (players[0].0, players[1].0);
	ctx.players.get_mut(bob).unwrap().game_mode = GameMode::Creative;
	let instance = ctx.players.get(alex).unwrap().instance();
	let item = ctx.spawn_item(instance, Vec3::new(1.0, -60.0, 1.0), ItemStack::of("diamond").unwrap(), Vec3::default()).unwrap();

	assert_eq!(ctx.execute_remote_command("kill Alex"), ["Killed Alex"]);
	assert!(ctx.health(alex).unwrap().is_dead());
	// The game mode does not protect a player, and a dead player does not count.
	assert_eq!(ctx.execute_remote_command("kill @a"), ["Killed Bob"]);
	assert!(ctx.health(bob).unwrap().is_dead());
	// The client translates the name of the entity type.
	assert_eq!(ctx.execute_remote_command("kill @e[type=item]"), ["Killed entity.minecraft.item"]);
	assert!(!ctx.entities.contains(item));
	assert_eq!(ctx.execute_remote_command("kill @e[type=item]"), ["No entities matched"]);
	assert_eq!(ctx.execute_remote_command("kill"), ["Only a player can use this command"]);
}

#[test]
fn entity_arguments_let_the_client_suggest_selectors() {
	let (ctx, players) = setup(&["Alex", "Bob"]);
	let sender = CommandSender::Player(players[0].0);
	// The server gives no suggestions, so the client makes its own, with `@a`, `@e` and the others.
	for text in ["/kill ", "/effect give ", "/effect clear ", "/tp ", "/tp Alex ", "/teleport Alex 0 0 0 facing entity "] {
		assert!(ctx.commands.suggest(&ctx, sender, text).matches.is_empty(), "{text}");
	}
}

#[test]
fn effect_gives_and_clears_effects() {
	use crate::effects::{self, EffectType, INFINITE};
	let (mut ctx, players) = setup(&["Alex", "Bob"]);
	let (alex, bob) = (players[0].0, players[1].0);

	assert_eq!(ctx.execute_remote_command("effect give Alex minecraft:speed"), ["Applied effect Speed to Alex"]);
	let speed = effects::effect(&ctx, alex, EffectType::SPEED).unwrap();
	assert_eq!((speed.duration, speed.amplifier, speed.show_particles), (600, 0, true));

	assert_eq!(ctx.execute_remote_command("effect give @a jump_boost 5 2 true"), ["Applied effect Jump Boost to 2 targets"]);
	let jump = effects::effect(&ctx, bob, EffectType::JUMP_BOOST).unwrap();
	assert_eq!((jump.duration, jump.amplifier, jump.show_particles), (100, 2, false));

	ctx.execute_remote_command("effect give Bob night_vision infinite 1");
	assert_eq!(effects::effect(&ctx, bob, EffectType::NIGHT_VISION).unwrap().duration, INFINITE);
	// A weaker effect does not replace a stronger one.
	assert!(ctx.execute_remote_command("effect give Bob jump_boost 30 0")[0].starts_with("Unable to apply this effect"));
	assert_eq!(ctx.execute_remote_command("effect give Alex not_an_effect")[0], "Unknown effect: minecraft:not_an_effect");

	assert_eq!(ctx.execute_remote_command("effect clear Alex speed"), ["Removed effect Speed from Alex"]);
	assert!(!effects::has_effect(&ctx, alex, EffectType::SPEED));
	assert_eq!(ctx.execute_remote_command("effect clear Alex speed"), ["Target doesn't have the requested effect"]);
	assert_eq!(ctx.execute_remote_command("effect clear @a"), ["Removed every effect from 2 targets"]);
	assert!(effects::effects(&ctx, bob).is_empty());
	assert_eq!(ctx.execute_remote_command("effect clear Bob"), ["Target has no effects to remove"]);
}

#[test]
fn weather_sets_all_sky_instances_and_ends_after_the_duration() {
	let (mut ctx, players) = setup(&["Alex"]);
	let overworld = ctx.players.get(players[0].0).unwrap().instance();
	let nether = ctx.instances.add(Instance::new(
		DimensionType::THE_NETHER,
		FlatGenerator::new(&DimensionType::THE_NETHER, &[], "minecraft:nether_wastes"),
	));
	let targets = |ctx: &GameContext, id| {
		let weather = ctx.instances.get(id).unwrap().weather();
		(weather.rain_target(), weather.thunder_target())
	};

	assert_eq!(ctx.execute_remote_command("weather thunder"), ["Set the weather to rain & thunder"]);
	assert_eq!(targets(&ctx, overworld), (true, true));
	assert_eq!(targets(&ctx, nether), (false, false), "the nether has no weather");
	assert_eq!(ctx.execute_remote_command("weather clear"), ["Set the weather to clear"]);
	assert_eq!(targets(&ctx, overworld), (false, false));

	assert_eq!(ctx.execute_remote_command("weather rain 3t"), ["Set the weather to rain"]);
	for _ in 0..2 {
		testing::tick(&mut ctx);
	}
	assert_eq!(targets(&ctx, overworld), (true, false));
	testing::tick(&mut ctx);
	assert_eq!(targets(&ctx, overworld), (false, false), "the rain stops after 3 ticks");

	// A new command replaces the old duration.
	ctx.execute_remote_command("weather rain 2");
	ctx.execute_remote_command("weather thunder");
	for _ in 0..5 {
		testing::tick(&mut ctx);
	}
	assert_eq!(targets(&ctx, overworld), (true, true));
	assert!(ctx.execute_remote_command("weather rain 0")[0].contains("must not be less than 1"));
}

#[test]
fn experience_adds_sets_and_queries() {
	use crate::experience::experience;
	let (mut ctx, players) = setup(&["Alex", "Bob"]);
	let (alex, bob) = (players[0].0, players[1].0);
	let values = |ctx: &GameContext, p| {
		let xp = experience(ctx, p);
		(xp.level, xp.points, xp.total)
	};

	assert_eq!(ctx.execute_remote_command("xp add Alex 10"), ["Gave 10 experience points to Alex"]);
	assert_eq!(values(&ctx, alex), (1, 3, 10));
	assert_eq!(ctx.execute_remote_command("experience add @a 5 levels"), ["Gave 5 experience levels to 2 players"]);
	assert_eq!(values(&ctx, bob), (5, 0, 0));
	// Level 6 costs 19 points, and the bar keeps 3/9 of it.
	assert_eq!(values(&ctx, alex), (6, 6, 10));
	assert_eq!(ctx.execute_remote_command("xp query Alex levels"), ["Alex has 6 experience levels"]);
	assert_eq!(ctx.execute_remote_command("xp query Alex points"), ["Alex has 6 experience points"]);

	// Negative points go down through the levels: level 5 costs 17.
	ctx.execute_remote_command("xp add Alex -10 points");
	assert_eq!(values(&ctx, alex), (5, 13, 0));
	ctx.execute_remote_command("xp add Alex -100 levels");
	assert_eq!(values(&ctx, alex), (0, 0, 0));

	assert_eq!(ctx.execute_remote_command("xp set Bob 30 levels"), ["Set 30 experience levels on Bob"]);
	assert_eq!(values(&ctx, bob), (30, 0, 0));
	assert_eq!(ctx.execute_remote_command("xp set Bob 111"), ["Set 111 experience points on Bob"]);
	assert_eq!(
		ctx.execute_remote_command("xp set Bob 112 points"),
		["Unable to set experience points above the maximum points for the player's current level"]
	);
	// One player can take the points, so the command works for that player.
	assert_eq!(ctx.execute_remote_command("xp set @a 8 points"), ["Set 8 experience points on Bob"]);
	assert!(ctx.execute_remote_command("xp set Bob -1")[0].contains("must not be less than 0"));
	assert_eq!(ctx.execute_remote_command("xp query Nobody points"), ["No player was found"]);
}

#[test]
fn save_all_replies_now_when_nothing_can_save() {
	let (mut ctx, _) = setup(&["Alex"]);
	assert_eq!(ctx.execute_remote_command("save-all"), ["Saving the game (this may take a moment!)", "Saved the game"]);
	assert_eq!(ctx.execute_remote_command("save-all flush").len(), 2);
}

#[tokio::test]
async fn save_all_replies_again_when_the_writes_are_complete() {
	use scaffolding_core::instance::SavePolicy;
	use scaffolding_core::instance::block::BlockPos;
	use scaffolding_core::instance::loader::MemoryChunkLoader;
	use std::sync::Arc;
	let (mut ctx, mut players) = setup(&["Alex"]);
	let (alex, client) = &mut players[0];
	let alex = *alex;
	let loader = Arc::new(MemoryChunkLoader::new());
	let stone = scaffolding_core::instance::block::default_state("minecraft:stone").unwrap();
	let generator = FlatGenerator::new(&DimensionType::OVERWORLD, &[FlatLayer::new(stone, 4)], "minecraft:plains");
	let saved = ctx.instances.add(
		Instance::new(DimensionType::OVERWORLD, generator)
			.with_shared_loader(loader.clone())
			.with_save_policy(SavePolicy::OnUnload),
	);
	ctx.instances.get_mut(saved).unwrap().set_block(BlockPos::new(1, -60, 1), stone);
	ctx.set_permission_level(alex, 4);
	client.packets();

	let chat = |client: &mut TestClient| -> Vec<String> {
		client
			.packets()
			.into_iter()
			.filter_map(|p| match p {
				scaffolding_core::sandstone::protocol::packets::Packet::SystemChatMessage(m) => Some(format!("{:?}", m.content)),
				_ => None,
			})
			.collect()
	};
	ctx.execute_command(CommandSender::Player(alex), "save-all");
	let queued = chat(client);
	assert_eq!(queued.len(), 1);
	assert!(queued[0].contains("Saving the game"));
	assert_eq!(loader.len(), 0, "the write is not complete yet");

	testing::wait_for_saves(&mut ctx).await;
	assert_eq!(loader.len(), 1);
	let done = chat(client);
	assert_eq!(done.len(), 1);
	assert!(done[0].contains("Saved the game"));
}

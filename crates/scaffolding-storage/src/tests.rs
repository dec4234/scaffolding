use super::*;
use scaffolding_core::instance::dimension::DimensionType;
use scaffolding_core::instance::generator::VoidGenerator;
use scaffolding_core::player::gamemode::GameMode;
use scaffolding_core::{Instance, InstanceId, PlayerId, Vec3, testing};
use serde::Deserialize;
use std::time::Duration;
use uuid::Uuid;

#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
struct Coins(u64);

impl StoredAttachment for Coins {
	const KEY: &'static str = "test:coins";

	fn merge(&mut self, stored: Self) {
		self.0 += stored.0;
	}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Title(String);

impl StoredAttachment for Title {
	const KEY: &'static str = "test:title";
}

#[derive(Default)]
struct Loaded(Vec<(PlayerId, Option<String>)>);

const UUID: Uuid = Uuid::from_u128(0xC0FFEE);

fn server(store: impl KeyValueStore) -> (GameContext, InstanceId, StoragePlugin) {
	let mut ctx = testing::context();
	let mut plugin = StoragePlugin::new().store(store);
	plugin.on_enable(&mut ctx);
	register::<Coins>(&mut ctx);
	register::<Title>(&mut ctx);
	assert!(!register::<Coins>(&mut ctx), "one type for each key");
	ctx.events.on(|ctx, e: &mut PlayerDataLoaded| ctx.resources.get_or_insert_with(Loaded::default).0.push((e.player, e.error.clone())));
	let instance = ctx.instances.add(Instance::new(DimensionType::OVERWORLD, VoidGenerator));
	(ctx, instance, plugin)
}

/// A player with the fixed UUID joins (with the `PlayerJoin` event).
fn join(ctx: &mut GameContext, instance: InstanceId) -> PlayerId {
	let (player, _) = testing::add_player(ctx, "Steve", instance, Vec3::new(0.5, 64.0, 0.5), GameMode::Survival);
	ctx.players.get_mut(player).unwrap().uuid = UUID;
	ctx.fire(&mut PlayerJoin {
		player,
		instance,
	});
	player
}

fn quit(ctx: &mut GameContext, player: PlayerId) {
	assert!(testing::leave(ctx, player));
}

/// Run ticks until `done` is true (at most two seconds).
async fn until(ctx: &mut GameContext, done: impl Fn(&GameContext) -> bool) {
	for _ in 0..2000 {
		if done(ctx) {
			return;
		}
		tokio::time::sleep(Duration::from_millis(1)).await;
		testing::tick(ctx);
	}
	panic!("the condition did not become true");
}

fn coins(ctx: &GameContext, player: PlayerId) -> Option<u64> {
	ctx.players.get(player).and_then(|p| p.get::<Coins>()).map(|c| c.0)
}

#[tokio::test]
async fn stored_attachments_stay_after_a_restart() {
	let memory = MemoryStore::new();
	let (mut ctx, instance, mut plugin) = server(memory.clone());
	let player = join(&mut ctx, instance);
	assert!(!is_loaded(&ctx, player));
	until(&mut ctx, |ctx| is_loaded(ctx, player)).await;
	assert_eq!(ctx.resources.get::<Loaded>().unwrap().0, [(player, None)]);
	assert_eq!(coins(&ctx, player), None, "a new player has no stored values");
	let p = ctx.players.get_mut(player).unwrap();
	p.attach(Coins(5));
	p.attach(Title("Builder".into()));
	quit(&mut ctx, player);
	until(&mut ctx, |_| memory.value(Coins::KEY, &UUID.to_string()).is_some()).await;
	assert_eq!(memory.value(Coins::KEY, &UUID.to_string()), Some(b"5".to_vec()));

	// The player joins again, earns a coin, and the server stops while it is online.
	let player = join(&mut ctx, instance);
	until(&mut ctx, |ctx| is_loaded(ctx, player)).await;
	assert_eq!(coins(&ctx, player), Some(5));
	ctx.players.get_mut(player).unwrap().get_mut::<Coins>().unwrap().0 += 1;
	plugin.on_disable(&mut ctx);
	assert!(!is_enabled(&ctx));
	assert_eq!(memory.value(Coins::KEY, &UUID.to_string()), Some(b"6".to_vec()), "the shutdown waits for the writes");

	// A new server with the same store.
	let (mut ctx, instance, _plugin) = server(memory.clone());
	let player = join(&mut ctx, instance);
	until(&mut ctx, |ctx| is_loaded(ctx, player)).await;
	assert_eq!(coins(&ctx, player), Some(6));
	assert_eq!(ctx.players.get(player).unwrap().get::<Title>(), Some(&Title("Builder".into())));
}

#[tokio::test]
async fn a_value_from_before_the_load_merges() {
	let memory = MemoryStore::new();
	let mut seed = memory.clone();
	seed.set(Coins::KEY, &UUID.to_string(), b"10").unwrap();
	seed.set(Title::KEY, &UUID.to_string(), br#""Old""#).unwrap();
	let (mut ctx, instance, _plugin) = server(memory.clone());
	let player = join(&mut ctx, instance);
	let p = ctx.players.get_mut(player).unwrap();
	p.attach(Coins(2));
	p.attach(Title("New".into()));
	assert!(!save_player(&mut ctx, player), "no save before the load");
	until(&mut ctx, |ctx| is_loaded(ctx, player)).await;
	assert_eq!(coins(&ctx, player), Some(12), "Coins adds the values");
	assert_eq!(ctx.players.get(player).unwrap().get::<Title>(), Some(&Title("Old".into())), "the default merge keeps the stored value");
}

#[tokio::test]
async fn a_player_that_leaves_before_the_load_is_not_saved() {
	let memory = MemoryStore::new();
	let mut seed = memory.clone();
	seed.set(Coins::KEY, &UUID.to_string(), b"7").unwrap();
	let (mut ctx, instance, mut plugin) = server(memory.clone());
	let player = join(&mut ctx, instance);
	ctx.players.get_mut(player).unwrap().attach(Coins(0));
	quit(&mut ctx, player);
	// The load completes after the leave, and finds no player.
	keys_then(&mut ctx, "x", |ctx, _| push(ctx, "done".into()));
	until(&mut ctx, |ctx| ctx.resources.get::<Results>().is_some()).await;
	plugin.on_disable(&mut ctx);
	assert_eq!(memory.value(Coins::KEY, &UUID.to_string()), Some(b"7".to_vec()));
}

/// A store that cannot read.
struct Broken(MemoryStore);

impl KeyValueStore for Broken {
	fn get(&mut self, _: &str, _: &str) -> anyhow::Result<Option<Vec<u8>>> {
		anyhow::bail!("the disk is gone")
	}

	fn set(&mut self, namespace: &str, key: &str, value: &[u8]) -> anyhow::Result<()> {
		self.0.set(namespace, key, value)
	}

	fn delete(&mut self, namespace: &str, key: &str) -> anyhow::Result<bool> {
		self.0.delete(namespace, key)
	}

	fn keys(&mut self, namespace: &str) -> anyhow::Result<Vec<String>> {
		self.0.keys(namespace)
	}
}

#[tokio::test]
async fn a_failed_load_is_not_saved_over() {
	let memory = MemoryStore::new();
	let (mut ctx, instance, mut plugin) = server(Broken(memory.clone()));
	let player = join(&mut ctx, instance);
	until(&mut ctx, |ctx| ctx.resources.get::<Loaded>().is_some()).await;
	let loaded = &ctx.resources.get::<Loaded>().unwrap().0;
	assert!(loaded[0].1.as_deref().is_some_and(|e| e.contains("the disk is gone")));
	assert!(!is_loaded(&ctx, player));
	ctx.players.get_mut(player).unwrap().attach(Coins(1));
	quit(&mut ctx, player);
	plugin.on_disable(&mut ctx);
	assert_eq!(memory.len(Coins::KEY), 0);
}

#[derive(Default)]
struct Results(Vec<String>);

fn push(ctx: &mut GameContext, line: String) {
	ctx.resources.get_or_insert_with(Results::default).0.push(line);
}

#[tokio::test]
async fn key_values_and_offline_players() {
	#[derive(Debug, Serialize, Deserialize, PartialEq)]
	struct Warp {
		x: f64,
		z: f64,
	}
	let memory = MemoryStore::new();
	let (mut ctx, _, _plugin) = server(memory.clone());
	save(&mut ctx, "test:warps", "spawn", &Warp {
		x: 1.0,
		z: 2.0,
	});
	set(&mut ctx, "test:warps", "raw", b"{".to_vec());
	load_then(&mut ctx, "test:warps", "spawn", |ctx, r: anyhow::Result<Option<Warp>>| push(ctx, format!("{:?}", r.unwrap())));
	load_then(&mut ctx, "test:warps", "none", |ctx, r: anyhow::Result<Option<Warp>>| push(ctx, format!("{:?}", r.unwrap())));
	load_then(&mut ctx, "test:warps", "raw", |ctx, r: anyhow::Result<Option<Warp>>| push(ctx, format!("bad json: {}", r.is_err())));
	delete(&mut ctx, "test:warps", "raw");
	keys_then(&mut ctx, "test:warps", |ctx, r| push(ctx, format!("{:?}", r.unwrap())));
	let other = Uuid::from_u128(2);
	save_offline(&mut ctx, UUID, &Coins(3));
	save_offline(&mut ctx, other, &Coins(9));
	load_offline::<Coins>(&mut ctx, other, |ctx, r| push(ctx, format!("{:?}", r.unwrap())));
	load_all::<Coins>(&mut ctx, |ctx, r| {
		let mut all = r.unwrap();
		all.sort_by_key(|(_, c)| c.0);
		push(ctx, format!("{all:?}"));
	});
	forget::<Coins>(&mut ctx, other);
	load_offline::<Coins>(&mut ctx, other, |ctx, r| push(ctx, format!("{:?}", r.unwrap())));
	until(&mut ctx, |ctx| ctx.resources.get::<Results>().is_some_and(|r| r.0.len() == 7)).await;
	assert_eq!(
		ctx.resources.get::<Results>().unwrap().0,
		[
			"Some(Warp { x: 1.0, z: 2.0 })".to_string(),
			"None".into(),
			"bad json: true".into(),
			r#"["spawn"]"#.into(),
			"Some(Coins(9))".into(),
			format!("[({UUID}, Coins(3)), ({other}, Coins(9))]"),
			"None".into(),
		]
	);
}

#[tokio::test]
async fn requests_without_the_plugin_fail_at_the_next_tick() {
	let mut ctx = testing::context();
	register::<Coins>(&mut ctx);
	keys_then(&mut ctx, "x", |ctx, r| push(ctx, format!("{}", r.unwrap_err())));
	assert!(ctx.resources.get::<Results>().is_none());
	testing::tick(&mut ctx);
	assert_eq!(ctx.resources.get::<Results>().unwrap().0, ["there is no storage (add StoragePlugin)"]);
}

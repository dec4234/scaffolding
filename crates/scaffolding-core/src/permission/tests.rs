use super::*;

fn subject(name: &str, op_level: u8) -> PermissionSubject<'_> {
	PermissionSubject::new(Uuid::from_u128(name.len() as u128 + 1), name, op_level)
}

#[test]
fn patterns_are_checked() {
	assert_eq!(normalize_pattern("My.Plugin.*").as_deref(), Ok("my.plugin.*"));
	assert_eq!(normalize_pattern("*").as_deref(), Ok("*"));
	assert!(normalize_pattern("").is_err());
	assert!(normalize_pattern("a..b").is_err());
	assert!(normalize_pattern("a.*.b").is_err());
	assert!(normalize_pattern("a b").is_err());
	assert_eq!(parse_entry("-a.b"), Ok(("a.b".to_string(), false)));
}

#[test]
fn most_specific_pattern_wins() {
	let set = PermissionSet::from_entries(["*", "-myplugin.*", "myplugin.kit.*", "-myplugin.kit.diamond"]).unwrap();
	assert_eq!(set.check("other.node"), PermissionValue::Allow);
	assert_eq!(set.check("myplugin.admin"), PermissionValue::Deny);
	assert_eq!(set.check("myplugin.kit.iron"), PermissionValue::Allow);
	assert_eq!(set.check("MyPlugin.Kit.Diamond"), PermissionValue::Deny);
	// `myplugin.*` does not match `myplugin`, so `*` does.
	assert_eq!(set.check("myplugin"), PermissionValue::Allow);
	assert_eq!(PermissionSet::new().check("a"), PermissionValue::Unset);
}

#[test]
fn set_round_trips_entries() {
	let mut set = PermissionSet::new();
	set.set("b.c", true).unwrap();
	set.set("A.*", false).unwrap();
	assert_eq!(set.to_entries(), vec!["-a.*".to_string(), "b.c".to_string()]);
	assert_eq!(set.get("a.*"), Some(false));
	assert!(set.unset("B.C"));
	assert_eq!(set.check("b.c"), PermissionValue::Unset);
}

const FILE: &str = r#"
[groups.default]
permissions = ["server.help"]

[groups.moderator]
inherits = ["default"]
op_level = 2
permissions = ["minecraft.command.gamemode", "minecraft.command.kick"]

[groups.admin]
inherits = ["moderator"]
permissions = ["*", "-scaffolding.command.stop"]

[groups.loop_a]
inherits = ["loop_b"]

[groups.loop_b]
inherits = ["loop_a"]

[players.Steve]
groups = ["Admin"]
permissions = ["-minecraft.command.kick"]

[players.Alex]
groups = ["loop_a"]
"#;

#[test]
fn toml_provider_resolves_groups() {
	let toml = TomlPermissions::from_toml_str(FILE).unwrap();
	let steve = subject("steve", 0);
	assert!(toml.check(&steve, "anything.else").is_allowed());
	assert_eq!(toml.check(&steve, "scaffolding.command.stop"), PermissionValue::Deny);
	assert_eq!(toml.check(&steve, "minecraft.command.kick"), PermissionValue::Deny);

	let guest = subject("guest", 0);
	assert!(toml.check(&guest, "server.help").is_allowed());
	assert_eq!(toml.check(&guest, "minecraft.command.gamemode"), PermissionValue::Unset);

	let op = subject("operator", 2);
	assert!(toml.check(&op, "minecraft.command.gamemode").is_allowed());
	assert!(toml.check(&op, "server.help").is_allowed());

	// A loop in `inherits` stops.
	let alex = subject("alex", 0);
	assert!(toml.check(&alex, "server.help").is_allowed());
	assert_eq!(toml.check(&alex, "x"), PermissionValue::Unset);
}

#[test]
fn toml_provider_finds_players_by_uuid() {
	let uuid = Uuid::from_u128(42);
	let mut toml = TomlPermissions::new();
	toml.group_or_create("builder").permissions.set("build.*", true).unwrap();
	assert!(toml.add_player_group(&uuid.to_string(), "builder"));
	assert!(!toml.add_player_group(&uuid.to_string().to_uppercase(), "BUILDER"));
	let player = PermissionSubject::new(uuid, "renamed", 0);
	assert!(toml.check(&player, "build.place").is_allowed());
	assert!(toml.remove_player_group(&uuid.to_string(), "builder"));
	assert_eq!(toml.check(&player, "build.place"), PermissionValue::Unset);
}

#[test]
fn toml_provider_round_trips() {
	let toml = TomlPermissions::from_toml_str(FILE).unwrap();
	let again = TomlPermissions::from_toml_str(&toml.to_toml_string().unwrap()).unwrap();
	assert_eq!(again.group("admin"), toml.group("admin"));
	assert_eq!(again.player_groups("STEVE"), ["admin".to_string()]);
	assert!(TomlPermissions::from_toml_str("[groups.bad]\npermissions = [\"a..b\"]").is_err());
	assert!(TomlPermissions::from_toml_str("[groups.bad]\nop_level = 5").is_err());
}

struct AllowAll;

impl PermissionProvider for AllowAll {
	fn check(&self, _: &PermissionSubject<'_>, _: &str) -> PermissionValue {
		PermissionValue::Allow
	}
}

#[test]
fn provider_can_be_replaced() {
	let mut permissions = Permissions::default();
	assert!(permissions.get::<TomlPermissions>().is_some());
	assert!(!permissions.check(&subject("a", 0), "x").is_allowed());
	assert!(!permissions.take_changed());

	permissions.set_provider(AllowAll);
	assert!(permissions.take_changed());
	assert!(permissions.check(&subject("a", 0), "x").is_allowed());
	assert!(permissions.get_mut::<TomlPermissions>().is_none());
	assert!(!permissions.take_changed());
	assert!(permissions.get_mut::<AllowAll>().is_some());
	assert!(permissions.take_changed());
}

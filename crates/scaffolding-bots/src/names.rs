//! Player names for bots. The names look like the names that players choose: words, a
//! nickname with digits, an underscore, or a lowercase name. Each name is a valid player name
//! (1 to 16 letters, digits and `_`).

use scaffolding_core::GameContext;
use scaffolding_core::entity::ai::Random;
use scaffolding_core::network::local::is_valid_name;

const ADJECTIVES: &[&str] = &[
	"Swift", "Silent", "Dark", "Lucky", "Crazy", "Happy", "Frosty", "Golden", "Shadow", "Iron", "Mighty", "Sneaky", "Cosmic", "Fuzzy", "Brave", "Lazy", "Epic", "Red", "Blue", "Toxic", "Wild",
	"Salty", "Sleepy", "Rapid", "Mystic", "Hyper", "Tiny", "Big", "Cool", "Neon", "Pixel", "Lone", "Grumpy", "Stormy", "Rusty", "Clever", "Spicy", "Quiet", "Bouncy",
];

const NOUNS: &[&str] = &[
	"Fox", "Wolf", "Creeper", "Miner", "Dragon", "Knight", "Ninja", "Pickle", "Tiger", "Panda", "Gamer", "Raven", "Phoenix", "Golem", "Sniper", "Builder", "Potato", "Taco", "Blaze", "Bunny",
	"Pirate", "Wizard", "Hunter", "Falcon", "Cookie", "Muffin", "Steve", "Penguin", "Shark", "Comet", "Llama", "Otter", "Viking", "Ghost", "Bear", "Noodle", "Badger", "Moose", "Waffle",
];

const FIRST_NAMES: &[&str] = &[
	"jake", "emma", "liam", "noah", "olivia", "mason", "ava", "lucas", "mia", "ethan", "zoe", "leo", "max", "sam", "alex", "ryan", "kai", "lily", "finn", "ella", "owen", "jack", "luna", "tyler",
	"nate", "chloe", "dylan", "ben", "maya", "theo", "jonas", "nora", "felix", "milo", "ruby", "adam", "eli", "ivy",
];

const GAMER_WORDS: &[&str] = &["Pro", "YT", "TTV", "HD", "MC", "PvP", "Gaming", "Plays", "Craft", "XD", "Official", "Live"];

fn pick<'a>(rng: &mut Random, list: &[&'a str]) -> &'a str {
	list[rng.below(list.len() as u32) as usize]
}

/// One random player name. It is valid, but it can be in use: see `unused_name`.
pub fn random_name(rng: &mut Random) -> String {
	let name = match rng.below(9) {
		0 => format!("{}{}", pick(rng, ADJECTIVES), pick(rng, NOUNS)),
		1 => format!("{}_{}", pick(rng, ADJECTIVES), pick(rng, NOUNS)),
		2 => format!("{}{}{}", pick(rng, ADJECTIVES), pick(rng, NOUNS), rng.below(100)),
		3 => format!("{}{}", pick(rng, FIRST_NAMES), 1990 + rng.below(25)),
		4 => format!("{}_{}", pick(rng, FIRST_NAMES), pick(rng, NOUNS).to_lowercase()),
		5 => format!("x{}{}x", pick(rng, NOUNS), pick(rng, NOUNS)),
		6 => format!("{}{}", pick(rng, NOUNS), pick(rng, GAMER_WORDS)),
		7 => format!("{}{}", pick(rng, FIRST_NAMES), rng.below(1000)),
		_ => format!("The{}{}", pick(rng, NOUNS), pick(rng, NOUNS)),
	};
	// Keep the name valid: at most 16 characters, with no part cut in a strange place.
	let mut name: String = name.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_').collect();
	name.truncate(16);
	if is_valid_name(&name) {
		name
	} else {
		format!("Player{}", rng.below(10_000))
	}
}

/// A random name that no online player has (the case is ignored, as in vanilla), and that is
/// not in `reserved`. After many tries the name gets digits at its end.
pub fn unused_name(ctx: &GameContext, rng: &mut Random, reserved: &[String]) -> String {
	let taken = |name: &str| ctx.players.values().any(|p| p.name.eq_ignore_ascii_case(name)) || reserved.iter().any(|r| r.eq_ignore_ascii_case(name));
	for _ in 0..32 {
		let name = random_name(rng);
		if !taken(&name) {
			return name;
		}
	}
	loop {
		let name = format!("Player{}", rng.below(1_000_000));
		if !taken(&name) {
			return name;
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn names_are_valid_and_varied() {
		let mut rng = Random::new(3);
		let names: Vec<String> = (0..500).map(|_| random_name(&mut rng)).collect();
		assert!(names.iter().all(|n| is_valid_name(n)), "{names:?}");
		let unique: std::collections::HashSet<_> = names.iter().collect();
		assert!(unique.len() > 400, "the names repeat too often");
	}
}

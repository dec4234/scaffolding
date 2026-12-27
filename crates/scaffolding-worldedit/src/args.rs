//! The arguments of the commands. Like WorldEdit, each command reads its own arguments: a
//! pattern such as `oak_stairs[facing=east]` or `50%stone,50%dirt` is not one Brigadier word.
//! So each command has one greedy argument, and this file splits it into words and flags.

use crate::pattern::block_names;
use scaffolding_core::CommandError;

/// The words and the flags of one command. A flag is a word such as `-a` or `-ao` (each letter
/// is one flag). A negative number such as `-5` is a word.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Args {
	pub words: Vec<String>,
	pub flags: Vec<char>,
}

impl Args {
	pub fn parse(text: Option<&str>) -> Self {
		let mut args = Args::default();
		for word in text.unwrap_or_default().split_whitespace() {
			if is_flag(word) {
				args.flags.extend(word.chars().skip(1));
			} else {
				args.words.push(word.to_string());
			}
		}
		args
	}

	pub fn flag(&self, flag: char) -> bool {
		self.flags.contains(&flag)
	}

	pub fn get(&self, index: usize) -> Option<&str> {
		self.words.get(index).map(String::as_str)
	}

	pub fn len(&self) -> usize {
		self.words.len()
	}

	pub fn is_empty(&self) -> bool {
		self.words.is_empty()
	}

	/// The word at `index`, or an error with the usage of the command.
	pub fn required(&self, index: usize, usage: &str) -> Result<&str, CommandError> {
		self.get(index).ok_or_else(|| CommandError::new(format!("Usage: {usage}")))
	}

	/// The whole number at `index`, or `default` if there is no word there.
	pub fn int_or(&self, index: usize, default: i32) -> Result<i32, CommandError> {
		self.get(index).map_or(Ok(default), parse_int)
	}

	/// The number at `index`, or `default` if there is no word there.
	pub fn float_or(&self, index: usize, default: f64) -> Result<f64, CommandError> {
		self.get(index).map_or(Ok(default), parse_float)
	}
}

fn is_flag(word: &str) -> bool {
	let mut chars = word.chars();
	chars.next() == Some('-') && word.len() > 1 && chars.all(|c| c.is_ascii_alphabetic())
}

pub fn parse_int(text: &str) -> Result<i32, CommandError> {
	text.parse().map_err(|_| CommandError::new(format!("Not a whole number: {text}")))
}

pub fn parse_float(text: &str) -> Result<f64, CommandError> {
	match text.parse::<f64>() {
		Ok(value) if value.is_finite() => Ok(value),
		_ => Err(CommandError::new(format!("Not a number: {text}"))),
	}
}

/// What the player types at one position of the arguments, for the suggestions.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Slot {
	/// A pattern: blocks with optional weights, for example `50%stone,50%dirt`.
	Pattern,
	/// A mask: blocks, `#existing`, `#solid`, with an optional `!` to negate.
	Mask,
	/// A direction: `me`, `up`, `north` and the others.
	Direction,
	/// One of these words (for example example numbers or sub-commands).
	Words(&'static [&'static str]),
}

pub const DIRECTIONS: &[&str] = &["me", "back", "left", "right", "up", "down", "north", "south", "east", "west"];

/// The suggestions for the text of the argument. Each suggestion is the whole argument text
/// with the last word completed, because the server keeps the suggestions that start with the
/// text that the player typed.
pub fn suggest(partial: &str, slots: &[Slot], flags: &[&str]) -> Vec<String> {
	let (prefix, current) = match partial.rfind(' ') {
		Some(i) => partial.split_at(i + 1),
		None => ("", partial),
	};
	let index = prefix.split_whitespace().filter(|w| !is_flag(w)).count();
	let mut out: Vec<String> = Vec::new();
	if current.starts_with('-') {
		out.extend(flags.iter().map(|f| format!("{prefix}{f}")));
		return out;
	}
	let Some(slot) = slots.get(index) else { return out };
	match slot {
		Slot::Pattern | Slot::Mask => {
			// Complete the last entry of a comma list, after a weight or a `!`.
			let split = current.rfind(',').map_or(0, |i| i + 1);
			let (head, entry) = current.split_at(split);
			let mut lead = entry.len() - entry.trim_start_matches(|c: char| c.is_ascii_digit() || c == '.' || c == '%' || c == '!').len();
			if !entry[..lead].contains('%') && !entry[..lead].contains('!') {
				lead = 0;
			}
			let (weight, name) = entry.split_at(lead);
			let base = format!("{prefix}{head}{weight}");
			let name = name.strip_prefix("minecraft:").unwrap_or(name);
			let mut extra: Vec<&str> = vec!["hand"];
			if *slot == Slot::Mask {
				extra.extend(["#existing", "#solid"]);
			}
			for word in extra.into_iter().chain(block_names()) {
				if word.starts_with(name) {
					out.push(format!("{base}{word}"));
					if out.len() >= 100 {
						break;
					}
				}
			}
		}
		Slot::Direction => out.extend(DIRECTIONS.iter().map(|d| format!("{prefix}{d}"))),
		Slot::Words(words) => out.extend(words.iter().map(|w| format!("{prefix}{w}"))),
	}
	out
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn words_and_flags() {
		let args = Args::parse(Some("stone -ao 5 -3"));
		assert_eq!(args.words, ["stone", "5", "-3"]);
		assert!(args.flag('a') && args.flag('o') && !args.flag('s'));
		assert_eq!(args.int_or(2, 0).unwrap(), -3);
		assert_eq!(args.int_or(7, 9).unwrap(), 9);
		assert!(args.int_or(0, 0).is_err());
	}

	#[test]
	fn suggestions_complete_the_last_word() {
		let found = suggest("50%sto", &[Slot::Pattern], &[]);
		assert!(found.contains(&"50%stone".to_string()), "{found:?}");
		let found = suggest("stone,dia", &[Slot::Pattern], &[]);
		assert!(found.contains(&"stone,diamond_block".to_string()));
		let found = suggest("stone ", &[Slot::Mask, Slot::Pattern], &[]);
		assert!(found.iter().all(|s| s.starts_with("stone ")));
		assert_eq!(suggest("5 -", &[Slot::Words(&["5"])], &["-a"]), ["5 -a"]);
		assert!(suggest("5 u", &[Slot::Words(&["5"]), Slot::Direction], &[]).contains(&"5 up".to_string()));
	}
}

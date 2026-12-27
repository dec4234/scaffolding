//! The chat of bots: short, friendly messages at some moments (a greeting, "gl" at the start of
//! a match, "gg" at its end), with the chance of `Personality::chattiness`. A message waits for
//! the time that a player needs to type it.

use scaffolding_core::entity::ai::Random;
use std::collections::VecDeque;

/// The moments when a bot may talk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Moment {
	/// A player joined near the bot.
	Greeting,
	/// A match starts.
	MatchStart,
	/// A match ended and the team of the bot won.
	Won,
	/// A match ended and the team of the bot lost.
	Lost,
	/// The bot died.
	Died,
	/// The bot killed a player.
	Killed,
}

fn lines(moment: Moment) -> &'static [&'static str] {
	match moment {
		Moment::Greeting => &["hi", "hello", "hey", "yo", "hii", "o/", "hey all"],
		Moment::MatchStart => &["gl", "glhf", "good luck", "gl all", "gl hf", "lets go"],
		Moment::Won => &["gg", "gg wp", "ggs", "gg!", "gg everyone", "wp"],
		Moment::Lost => &["gg", "ggs", "gg wp", "close one", "gg next time", "unlucky"],
		Moment::Died => &["oof", "rip", "ugh", "nooo", "dang", "wow"],
		Moment::Killed => &["gg", "nice try", "close", "gf"],
	}
}

/// The chance factor of each moment (some moments are rare even for chatty bots).
fn weight(moment: Moment) -> f64 {
	match moment {
		Moment::Greeting => 0.6,
		Moment::MatchStart => 1.0,
		Moment::Won | Moment::Lost => 2.0,
		Moment::Died => 0.25,
		Moment::Killed => 0.2,
	}
}

/// The messages that wait to be sent.
#[derive(Debug, Clone, Default)]
pub(crate) struct Chatter {
	queue: VecDeque<(u64, String)>,
	last: u64,
}

impl Chatter {
	/// Maybe say something at a moment.
	pub fn react(&mut self, moment: Moment, chattiness: f32, now: u64, rng: &mut Random) {
		// No more than one message each 10 seconds, and never two in the queue.
		if !self.queue.is_empty() || now.saturating_sub(self.last) < 200 && self.last != 0 {
			return;
		}
		if !rng.chance((chattiness.clamp(0.0, 1.0) as f64 * weight(moment)).min(1.0)) {
			return;
		}
		let options = lines(moment);
		let mut line = options[rng.below(options.len() as u32) as usize].to_string();
		// Some players type in capitals, some without.
		if rng.chance(0.15) {
			line = line.to_uppercase();
		}
		self.say_later(line, now, rng);
	}

	/// Send a message after the time that a player needs to read and type it.
	pub fn say_later(&mut self, message: String, now: u64, rng: &mut Random) {
		let delay = 15 + message.len() as u64 * 3 + rng.below(40) as u64;
		self.queue.push_back((now + delay, message));
	}

	/// The message to send now, if one is due.
	pub fn due(&mut self, now: u64) -> Option<String> {
		if self.queue.front().is_some_and(|(due, _)| *due <= now) {
			self.last = now;
			return self.queue.pop_front().map(|(_, m)| m);
		}
		None
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn messages_wait_for_the_typing_time() {
		let mut chatter = Chatter::default();
		let mut rng = Random::new(3);
		chatter.react(Moment::Won, 1.0, 100, &mut rng);
		assert!(chatter.due(100).is_none());
		let message = (100..400).find_map(|t| chatter.due(t)).expect("a message");
		assert!(!message.is_empty());
		// A quiet bot says nothing.
		let mut quiet = Chatter::default();
		quiet.react(Moment::Won, 0.0, 100, &mut rng);
		assert!((100..400).all(|t| quiet.due(t).is_none()));
	}
}

//! A reader for SNBT (string NBT), the text form of NBT that commands use, for example the item
//! components in `/give @s diamond_sword[custom_name="Blade",enchantments={sharpness:5}]`.
//!
//! The reader follows the vanilla rules:
//! - A compound is `{key: value, ...}`. A key is a quoted string or an unquoted word.
//! - A list is `[value, ...]`. A list with mixed types is stored as vanilla stores it, with each
//!   item that is not a compound in a `{"": item}` wrapper.
//! - A typed array is `[B; 1b, 2b]`, `[I; 1, 2]` or `[L; 1l, 2l]`.
//! - A number has an optional suffix: `b` (byte), `s` (short), `l` (long), `f` (float) or `d`
//!   (double). A whole number with no suffix is an int, and a decimal number is a double.
//! - `true` and `false` are bytes (1 and 0).
//! - A string is in `"` or `'` quotes, with `\` escapes, or is one unquoted word of the letters,
//!   digits and `_ - . +`.
//!
//! <https://minecraft.wiki/w/NBT_format#SNBT_format>

use sandstone::protocol_types::datatypes::nbt::{NbtByteArray, NbtCompound, NbtIntArray, NbtList, NbtLongArray, NbtTag};
use std::fmt;

/// The deepest that compounds and lists can go (vanilla: 512).
const MAX_DEPTH: usize = 512;

/// An SNBT syntax error, and the byte offset in the input where it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SnbtError {
	pub message: String,
	pub offset: usize,
}

impl fmt::Display for SnbtError {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		write!(f, "{} at position {}", self.message, self.offset)
	}
}

impl std::error::Error for SnbtError {}

/// Read all of `input` as one SNBT value. Spaces at the start and the end are ignored.
pub fn parse(input: &str) -> Result<NbtTag, SnbtError> {
	let mut reader = Reader::new(input);
	reader.skip_whitespace();
	let tag = reader.value(0)?;
	reader.skip_whitespace();
	if reader.pos < input.len() {
		return Err(reader.error("Unexpected text after the value"));
	}
	Ok(tag)
}

/// Read one SNBT value from the start of `input`. Returns the value and the number of bytes that
/// it uses. The text after the value is not read.
pub fn read(input: &str) -> Result<(NbtTag, usize), SnbtError> {
	let mut reader = Reader::new(input);
	let tag = reader.value(0)?;
	Ok((tag, reader.pos))
}

/// True for a character of an unquoted SNBT word.
pub fn is_unquoted_char(c: char) -> bool {
	c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '+')
}

struct Reader<'a> {
	input: &'a str,
	pos: usize,
}

impl<'a> Reader<'a> {
	fn new(input: &'a str) -> Self {
		Self {
			input,
			pos: 0,
		}
	}

	fn error(&self, message: impl Into<String>) -> SnbtError {
		SnbtError {
			message: message.into(),
			offset: self.pos,
		}
	}

	fn peek(&self) -> Option<char> {
		self.input[self.pos..].chars().next()
	}

	fn skip_whitespace(&mut self) {
		let rest = &self.input[self.pos..];
		self.pos += rest.len() - rest.trim_start().len();
	}

	fn expect(&mut self, c: char) -> Result<(), SnbtError> {
		self.skip_whitespace();
		if self.peek() == Some(c) {
			self.pos += c.len_utf8();
			Ok(())
		} else {
			Err(self.error(format!("Expected '{c}'")))
		}
	}

	/// Skip spaces, then read a `,` (true) or stop before `end` (false).
	fn separator(&mut self, end: char) -> Result<bool, SnbtError> {
		self.skip_whitespace();
		match self.peek() {
			Some(',') => {
				self.pos += 1;
				self.skip_whitespace();
				Ok(true)
			}
			Some(c) if c == end => Ok(false),
			_ => Err(self.error(format!("Expected ',' or '{end}'"))),
		}
	}

	fn value(&mut self, depth: usize) -> Result<NbtTag, SnbtError> {
		if depth > MAX_DEPTH {
			return Err(self.error(format!("NBT goes deeper than {MAX_DEPTH} levels")));
		}
		match self.peek() {
			Some('{') => self.compound(depth).map(NbtTag::Compound),
			Some('[') => self.list(depth),
			Some('"' | '\'') => self.quoted().map(NbtTag::String),
			Some(_) => {
				let start = self.pos;
				let word = self.unquoted();
				if word.is_empty() {
					return Err(self.error("Expected a value"));
				}
				word_value(word).map_err(|message| SnbtError {
					message,
					offset: start,
				})
			}
			None => Err(self.error("Expected a value")),
		}
	}

	fn compound(&mut self, depth: usize) -> Result<NbtCompound, SnbtError> {
		self.expect('{')?;
		self.skip_whitespace();
		let mut compound = NbtCompound::new_no_name();
		while self.peek() != Some('}') {
			let key = self.key()?;
			self.expect(':')?;
			self.skip_whitespace();
			let value = self.value(depth + 1)?;
			compound.add(key, value);
			if !self.separator('}')? {
				break;
			}
		}
		self.expect('}')?;
		Ok(compound)
	}

	fn key(&mut self) -> Result<String, SnbtError> {
		match self.peek() {
			Some('"' | '\'') => self.quoted(),
			_ => {
				let key = self.unquoted();
				if key.is_empty() {
					Err(self.error("Expected a key"))
				} else {
					Ok(key.to_string())
				}
			}
		}
	}

	fn list(&mut self, depth: usize) -> Result<NbtTag, SnbtError> {
		self.expect('[')?;
		let rest = &self.input[self.pos..];
		let array_type = match rest.as_bytes() {
			[t @ (b'B' | b'I' | b'L'), b';', ..] => Some(*t),
			_ => None,
		};
		if let Some(array_type) = array_type {
			self.pos += 2;
			return self.array(array_type);
		}
		self.skip_whitespace();
		let mut items = Vec::new();
		while self.peek() != Some(']') {
			items.push(self.value(depth + 1)?);
			if !self.separator(']')? {
				break;
			}
		}
		self.expect(']')?;
		NbtList::from_vec_wrapping(items).map(NbtTag::List).map_err(|e| self.error(format!("Invalid list: {e:?}")))
	}

	/// The values of a typed array, after `[B;`, `[I;` or `[L;`.
	fn array(&mut self, array_type: u8) -> Result<NbtTag, SnbtError> {
		self.skip_whitespace();
		let mut values: Vec<i64> = Vec::new();
		while self.peek() != Some(']') {
			let start = self.pos;
			let value = match self.value(MAX_DEPTH)? {
				NbtTag::Byte(v) => v as i64,
				NbtTag::Short(v) if array_type != b'B' => v as i64,
				NbtTag::Int(v) if array_type != b'B' => v as i64,
				NbtTag::Long(v) if array_type == b'L' => v,
				_ => {
					return Err(SnbtError {
						message: "Wrong type of value in the array".into(),
						offset: start,
					});
				}
			};
			values.push(value);
			if !self.separator(']')? {
				break;
			}
		}
		self.expect(']')?;
		// The match above keeps each value in the range of the array type.
		Ok(match array_type {
			b'B' => NbtTag::ByteArray(NbtByteArray::new(values.into_iter().map(|v| v as i8).collect())),
			b'I' => NbtTag::IntArray(NbtIntArray::new(values.into_iter().map(|v| v as i32).collect())),
			_ => NbtTag::LongArray(NbtLongArray::new(values)),
		})
	}

	fn unquoted(&mut self) -> &'a str {
		let rest = &self.input[self.pos..];
		let end = rest.find(|c: char| !is_unquoted_char(c)).unwrap_or(rest.len());
		self.pos += end;
		&rest[..end]
	}

	fn quoted(&mut self) -> Result<String, SnbtError> {
		let Some(quote) = self.peek() else { return Err(self.error("Expected a quote")) };
		self.pos += 1;
		let mut out = String::new();
		loop {
			let Some(c) = self.peek() else { return Err(self.error("The string has no closing quote")) };
			self.pos += c.len_utf8();
			match c {
				'\\' => {
					let Some(escaped) = self.peek() else { return Err(self.error("The string has no closing quote")) };
					self.pos += escaped.len_utf8();
					match escaped {
						'\\' | '"' | '\'' => out.push(escaped),
						'n' => out.push('\n'),
						't' => out.push('\t'),
						'r' => out.push('\r'),
						'b' => out.push('\u{8}'),
						'f' => out.push('\u{c}'),
						's' => out.push(' '),
						'x' => out.push(self.hex_escape(2)?),
						'u' => out.push(self.hex_escape(4)?),
						'U' => out.push(self.hex_escape(8)?),
						other => return Err(self.error(format!("Invalid escape '\\{other}'"))),
					}
				}
				c if c == quote => return Ok(out),
				c => out.push(c),
			}
		}
	}

	fn hex_escape(&mut self, digits: usize) -> Result<char, SnbtError> {
		let hex = self.input.get(self.pos..self.pos + digits).filter(|h| h.chars().all(|c| c.is_ascii_hexdigit()));
		let code = hex.and_then(|h| u32::from_str_radix(h, 16).ok()).and_then(char::from_u32);
		let Some(c) = code else { return Err(self.error("Invalid unicode escape")) };
		self.pos += digits;
		Ok(c)
	}
}

/// The value of an unquoted word: a number, a boolean or a string.
fn word_value(word: &str) -> Result<NbtTag, String> {
	match word {
		"true" => return Ok(NbtTag::Byte(1)),
		"false" => return Ok(NbtTag::Byte(0)),
		_ => {}
	}
	let Some(number) = number_value(word) else { return Ok(NbtTag::String(word.to_string())) };
	number.ok_or_else(|| format!("The number '{word}' is out of range"))
}

/// `None` if the word is not a number. `Some(None)` if it is a number that is out of range.
fn number_value(word: &str) -> Option<Option<NbtTag>> {
	let last = word.chars().last()?;
	let (digits, suffix) = match last.to_ascii_lowercase() {
		s @ ('b' | 's' | 'l' | 'f' | 'd') => (&word[..word.len() - 1], Some(s)),
		_ => (word, None),
	};
	let unsigned = digits.strip_prefix(['+', '-']).unwrap_or(digits);
	let whole = !unsigned.is_empty() && unsigned.chars().all(|c| c.is_ascii_digit());
	let decimal = is_decimal(unsigned);
	match suffix {
		Some('b') if whole => Some(digits.parse::<i8>().ok().map(NbtTag::Byte)),
		Some('s') if whole => Some(digits.parse::<i16>().ok().map(NbtTag::Short)),
		Some('l') if whole => Some(digits.parse::<i64>().ok().map(NbtTag::Long)),
		Some('f') if decimal => Some(digits.parse::<f32>().ok().filter(|v| v.is_finite()).map(NbtTag::Float)),
		Some('d') if decimal => Some(digits.parse::<f64>().ok().filter(|v| v.is_finite()).map(NbtTag::Double)),
		None if whole => Some(digits.parse::<i32>().ok().map(NbtTag::Int)),
		None if decimal => Some(digits.parse::<f64>().ok().filter(|v| v.is_finite()).map(NbtTag::Double)),
		_ => None,
	}
}

/// True for `1`, `1.5`, `.5`, `1.` and these with an exponent (`1e3`, `1.5E-2`), with no sign.
fn is_decimal(text: &str) -> bool {
	let (mantissa, exponent) = match text.find(['e', 'E']) {
		Some(i) => (&text[..i], Some(&text[i + 1..])),
		None => (text, None),
	};
	let (int, frac) = mantissa.split_once('.').unwrap_or((mantissa, ""));
	let digits = |s: &str| s.chars().all(|c| c.is_ascii_digit());
	let mantissa_ok = (!int.is_empty() || !frac.is_empty()) && digits(int) && digits(frac);
	let exponent_ok = exponent.is_none_or(|e| {
		let e = e.strip_prefix(['+', '-']).unwrap_or(e);
		!e.is_empty() && digits(e)
	});
	mantissa_ok && exponent_ok
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn numbers_and_words() {
		assert_eq!(parse("5"), Ok(NbtTag::Int(5)));
		assert_eq!(parse("-5b"), Ok(NbtTag::Byte(-5)));
		assert_eq!(parse("7S"), Ok(NbtTag::Short(7)));
		assert_eq!(parse("9000000000l"), Ok(NbtTag::Long(9_000_000_000)));
		assert_eq!(parse("1.5f"), Ok(NbtTag::Float(1.5)));
		assert_eq!(parse("2d"), Ok(NbtTag::Double(2.0)));
		assert_eq!(parse("2.5"), Ok(NbtTag::Double(2.5)));
		assert_eq!(parse("1e3"), Ok(NbtTag::Double(1000.0)));
		assert_eq!(parse("true"), Ok(NbtTag::Byte(1)));
		assert_eq!(parse("false"), Ok(NbtTag::Byte(0)));
		assert_eq!(parse("stone"), Ok(NbtTag::String("stone".into())));
		assert_eq!(parse("1.2.3"), Ok(NbtTag::String("1.2.3".into())));
		assert!(parse("300b").is_err());
		assert!(parse("3000000000").is_err());
	}

	#[test]
	fn strings() {
		assert_eq!(parse(r#""a \"b\" c""#), Ok(NbtTag::String("a \"b\" c".into())));
		assert_eq!(parse(r"'it\'s'"), Ok(NbtTag::String("it's".into())));
		assert_eq!(parse(r#""é\n""#), Ok(NbtTag::String("\u{e9}\n".into())));
		assert!(parse("\"open").is_err());
		assert!(parse(r#""\q""#).is_err());
	}

	#[test]
	fn compounds_lists_and_arrays() {
		let NbtTag::Compound(c) = parse(r#"{ a: 1, "b c": [1, 2], d: {}, e: [B; 1b, 2b], f: [I;], g: [L; 1, 2l], }"#).unwrap() else { panic!("not a compound") };
		assert_eq!(c.get("a"), Some(&NbtTag::Int(1)));
		let Some(NbtTag::List(list)) = c.get("b c") else { panic!("not a list") };
		assert_eq!(list.list, vec![NbtTag::Int(1), NbtTag::Int(2)]);
		assert_eq!(c.get("d"), Some(&NbtTag::Compound(NbtCompound::new_no_name())));
		assert_eq!(c.get("e"), Some(&NbtTag::ByteArray(NbtByteArray::new(vec![1, 2]))));
		assert_eq!(c.get("f"), Some(&NbtTag::IntArray(NbtIntArray::new(vec![]))));
		assert_eq!(c.get("g"), Some(&NbtTag::LongArray(NbtLongArray::new(vec![1, 2]))));

		// A list with mixed types has the vanilla wrappers.
		let NbtTag::List(mixed) = parse("[1, a]").unwrap() else { panic!("not a list") };
		assert_eq!(mixed.list.into_iter().map(NbtTag::unwrap_list_item).collect::<Vec<_>>(), vec![NbtTag::Int(1), NbtTag::String("a".into())]);

		for bad in ["{a 1}", "{a: 1", "[1 2]", "[B; 1l]", "{: 1}", "", "{a: 1} x"] {
			assert!(parse(bad).is_err(), "{bad}");
		}
	}

	#[test]
	fn read_stops_after_the_value() {
		assert_eq!(read("{a: 1}] rest"), Ok((NbtTag::Compound(parse("{a: 1}").unwrap().try_into().unwrap()), 6)));
		assert_eq!(read("5,b"), Ok((NbtTag::Int(5), 1)));
	}

	#[test]
	fn depth_is_limited() {
		let deep = "[".repeat(MAX_DEPTH + 2) + &"]".repeat(MAX_DEPTH + 2);
		assert!(parse(&deep).is_err());
	}
}

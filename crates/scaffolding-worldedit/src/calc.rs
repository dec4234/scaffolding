//! The expression calculator of `//calc`: numbers, `+ - * / % ^`, brackets, the constants `pi`
//! and `e`, and the functions `sqrt`, `abs`, `sin`, `cos`, `tan`, `asin`, `acos`, `atan`, `ln`,
//! `log`, `floor`, `ceil`, `round`, `min` and `max`.

/// Calculate an expression.
pub fn evaluate(text: &str) -> Result<f64, String> {
	let tokens = tokenize(text)?;
	let mut parser = Parser {
		tokens,
		position: 0,
		depth: 0,
	};
	let value = parser.expression()?;
	if parser.position != parser.tokens.len() {
		return Err("Unexpected input after the expression".into());
	}
	if !value.is_finite() {
		return Err("The result is not a finite number".into());
	}
	Ok(value)
}

#[derive(Debug, Clone, PartialEq)]
enum Token {
	Number(f64),
	Name(String),
	Op(char),
}

fn tokenize(text: &str) -> Result<Vec<Token>, String> {
	let mut tokens = Vec::new();
	let chars: Vec<char> = text.chars().collect();
	let mut i = 0;
	while i < chars.len() {
		let c = chars[i];
		if c.is_whitespace() {
			i += 1;
		} else if c.is_ascii_digit() || c == '.' {
			let start = i;
			while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '.') {
				i += 1;
			}
			let number: String = chars[start..i].iter().collect();
			tokens.push(Token::Number(number.parse().map_err(|_| format!("Invalid number: {number}"))?));
		} else if c.is_ascii_alphabetic() {
			let start = i;
			while i < chars.len() && chars[i].is_ascii_alphanumeric() {
				i += 1;
			}
			tokens.push(Token::Name(chars[start..i].iter().collect::<String>().to_ascii_lowercase()));
		} else if "+-*/%^(),".contains(c) {
			tokens.push(Token::Op(c));
			i += 1;
		} else {
			return Err(format!("Unexpected character: {c}"));
		}
	}
	Ok(tokens)
}

struct Parser {
	tokens: Vec<Token>,
	position: usize,
	depth: u32,
}

impl Parser {
	fn peek(&self) -> Option<&Token> {
		self.tokens.get(self.position)
	}

	fn eat(&mut self, op: char) -> bool {
		if self.peek() == Some(&Token::Op(op)) {
			self.position += 1;
			true
		} else {
			false
		}
	}

	fn expression(&mut self) -> Result<f64, String> {
		self.depth += 1;
		if self.depth > 64 {
			return Err("The expression is too deep".into());
		}
		let mut value = self.term()?;
		loop {
			if self.eat('+') {
				value += self.term()?;
			} else if self.eat('-') {
				value -= self.term()?;
			} else {
				break;
			}
		}
		self.depth -= 1;
		Ok(value)
	}

	fn term(&mut self) -> Result<f64, String> {
		let mut value = self.power()?;
		loop {
			if self.eat('*') {
				value *= self.power()?;
			} else if self.eat('/') {
				value /= self.power()?;
			} else if self.eat('%') {
				value %= self.power()?;
			} else {
				break;
			}
		}
		Ok(value)
	}

	fn power(&mut self) -> Result<f64, String> {
		let base = self.unary()?;
		if self.eat('^') {
			// `^` is right associative.
			let exponent = self.power()?;
			return Ok(base.powf(exponent));
		}
		Ok(base)
	}

	fn unary(&mut self) -> Result<f64, String> {
		if self.eat('-') {
			return Ok(-self.unary()?);
		}
		if self.eat('+') {
			return self.unary();
		}
		self.atom()
	}

	fn atom(&mut self) -> Result<f64, String> {
		match self.tokens.get(self.position).cloned() {
			Some(Token::Number(n)) => {
				self.position += 1;
				Ok(n)
			}
			Some(Token::Op('(')) => {
				self.position += 1;
				let value = self.expression()?;
				if !self.eat(')') {
					return Err("Missing )".into());
				}
				Ok(value)
			}
			Some(Token::Name(name)) => {
				self.position += 1;
				match name.as_str() {
					"pi" => return Ok(std::f64::consts::PI),
					"e" => return Ok(std::f64::consts::E),
					_ => {}
				}
				if !self.eat('(') {
					return Err(format!("Unknown name: {name}"));
				}
				let mut args = vec![self.expression()?];
				while self.eat(',') {
					args.push(self.expression()?);
				}
				if !self.eat(')') {
					return Err("Missing )".into());
				}
				call(&name, &args)
			}
			_ => Err("Expected a number".into()),
		}
	}
}

fn call(name: &str, args: &[f64]) -> Result<f64, String> {
	let one = |f: fn(f64) -> f64| match args {
		[x] => Ok(f(*x)),
		_ => Err(format!("{name} takes one argument")),
	};
	match name {
		"sqrt" => one(f64::sqrt),
		"abs" => one(f64::abs),
		"sin" => one(f64::sin),
		"cos" => one(f64::cos),
		"tan" => one(f64::tan),
		"asin" => one(f64::asin),
		"acos" => one(f64::acos),
		"atan" => one(f64::atan),
		"ln" => one(f64::ln),
		"log" => one(f64::log10),
		"floor" => one(f64::floor),
		"ceil" => one(f64::ceil),
		"round" => one(f64::round),
		"min" if !args.is_empty() => Ok(args.iter().copied().fold(f64::INFINITY, f64::min)),
		"max" if !args.is_empty() => Ok(args.iter().copied().fold(f64::NEG_INFINITY, f64::max)),
		_ => Err(format!("Unknown function: {name}")),
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn expressions() {
		assert_eq!(evaluate("1 + 2 * 3").unwrap(), 7.0);
		assert_eq!(evaluate("(1 + 2) * 3").unwrap(), 9.0);
		assert_eq!(evaluate("2 ^ 3 ^ 2").unwrap(), 512.0);
		assert_eq!(evaluate("-2 ^ 2").unwrap(), 4.0);
		assert_eq!(evaluate("sqrt(16) + max(1, 5, 3)").unwrap(), 9.0);
		assert_eq!(evaluate("10 % 4").unwrap(), 2.0);
		assert!((evaluate("cos(pi)").unwrap() + 1.0).abs() < 1e-9);
		assert!(evaluate("1 / 0").is_err());
		assert!(evaluate("2 +").is_err());
		assert!(evaluate("foo(1)").is_err());
		assert!(evaluate(&"(".repeat(100)).is_err());
	}
}

//! Turn and mirror block states, for `//rotate` and `//flip`: the `facing`, `axis`, `rotation`,
//! side connection, rail `shape`, `half`, `hinge` and other properties change with the blocks.

use scaffolding_core::instance::block::{property, with_property};

/// An axis of a flip.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Axis {
	X,
	Y,
	Z,
}

fn set(state: i32, name: &str, value: &str) -> i32 {
	with_property(state, name, value).unwrap_or(state)
}

/// A horizontal direction name after a quarter turn clockwise (seen from above).
fn turn_name(name: &str) -> &str {
	match name {
		"north" => "east",
		"east" => "south",
		"south" => "west",
		"west" => "north",
		other => other,
	}
}

fn mirror_name(name: &str, axis: Axis) -> &str {
	match (axis, name) {
		(Axis::X, "east") => "west",
		(Axis::X, "west") => "east",
		(Axis::Z, "north") => "south",
		(Axis::Z, "south") => "north",
		(Axis::Y, "up") => "down",
		(Axis::Y, "down") => "up",
		(_, other) => other,
	}
}

/// The vanilla name of a rail shape with these two directions.
fn rail_shape(a: &str, b: &str) -> String {
	let order = |d: &str| match d {
		"north" => 0,
		"south" => 1,
		"east" => 2,
		_ => 3,
	};
	let (first, second) = if order(a) <= order(b) {
		(a, b)
	} else {
		(b, a)
	};
	format!("{first}_{second}")
}

fn map_rail_shape(shape: &str, f: impl Fn(&str) -> String) -> String {
	if let Some(direction) = shape.strip_prefix("ascending_") {
		return format!("ascending_{}", f(direction));
	}
	match shape.split_once('_') {
		Some((a, b)) => rail_shape(&f(a), &f(b)),
		None => shape.to_string(),
	}
}

/// Change the four side properties (`north`, `east`, `south`, `west`) of fences, walls, panes,
/// vines and redstone. `to` gives the new side of each old side.
fn move_sides(state: i32, to: impl Fn(&str) -> String) -> i32 {
	let sides = ["north", "east", "south", "west"];
	let Some(values) = sides.iter().map(|s| property(state, s)).collect::<Option<Vec<_>>>() else {
		return state;
	};
	let mut out = state;
	for (side, value) in sides.iter().zip(values) {
		out = set(out, &to(side), value);
	}
	out
}

/// The state after `turns` quarter turns clockwise (seen from above).
pub fn rotate_state(state: i32, turns: i32) -> i32 {
	let turns = turns.rem_euclid(4);
	let mut out = state;
	for _ in 0..turns {
		out = rotate_once(out);
	}
	out
}

fn rotate_once(state: i32) -> i32 {
	let mut out = state;
	if let Some(facing) = property(out, "facing") {
		out = set(out, "facing", turn_name(facing));
	}
	if let Some(axis) = property(out, "axis") {
		out = set(
			out,
			"axis",
			match axis {
				"x" => "z",
				"z" => "x",
				other => other,
			},
		);
	}
	if let Some(rotation) = property(out, "rotation").and_then(|r| r.parse::<i32>().ok()) {
		out = set(out, "rotation", &((rotation + 4) % 16).to_string());
	}
	if let Some(shape) = property(out, "shape")
		&& (shape.contains("north") || shape.contains("east") || shape.contains("south") || shape.contains("west"))
	{
		out = set(out, "shape", &map_rail_shape(shape, |d| turn_name(d).to_string()));
	}
	move_sides(out, |side| turn_name(side).to_string())
}

/// The state after a mirror across an axis: `X` swaps east and west, `Z` swaps north and south,
/// and `Y` swaps up and down.
pub fn flip_state(state: i32, axis: Axis) -> i32 {
	let mut out = state;
	if let Some(facing) = property(out, "facing") {
		out = set(out, "facing", mirror_name(facing, axis));
	}
	match axis {
		Axis::X | Axis::Z => {
			if let Some(rotation) = property(out, "rotation").and_then(|r| r.parse::<i32>().ok()) {
				let mirrored = if axis == Axis::X {
					(16 - rotation) % 16
				} else {
					(24 - rotation) % 16
				};
				out = set(out, "rotation", &mirrored.to_string());
			}
			if let Some(shape) = property(out, "shape") {
				let swapped = match shape {
					"inner_left" => "inner_right".to_string(),
					"inner_right" => "inner_left".to_string(),
					"outer_left" => "outer_right".to_string(),
					"outer_right" => "outer_left".to_string(),
					s if s.contains("north") || s.contains("east") || s.contains("south") || s.contains("west") => map_rail_shape(s, |d| mirror_name(d, axis).to_string()),
					s => s.to_string(),
				};
				out = set(out, "shape", &swapped);
			}
			for name in ["hinge", "type"] {
				if let Some(value) = property(out, name) {
					let swapped = match value {
						"left" => "right",
						"right" => "left",
						other => other,
					};
					out = set(out, name, swapped);
				}
			}
			out = move_sides(out, |side| mirror_name(side, axis).to_string());
		}
		Axis::Y => {
			let pairs: [(&str, &str, &str); 6] = [
				("half", "top", "bottom"),
				("half", "upper", "lower"),
				("type", "top", "bottom"),
				("attachment", "floor", "ceiling"),
				("face", "floor", "ceiling"),
				("vertical_direction", "up", "down"),
			];
			for (name, a, b) in pairs {
				match property(out, name) {
					Some(v) if v == a => out = set(out, name, b),
					Some(v) if v == b => out = set(out, name, a),
					_ => {}
				}
			}
		}
	}
	out
}

#[cfg(test)]
mod tests {
	use super::*;
	use scaffolding_core::instance::block::parse_state;

	fn state(text: &str) -> i32 {
		parse_state(text).unwrap()
	}

	#[test]
	fn rotations() {
		assert_eq!(rotate_state(state("oak_stairs[facing=north]"), 1), state("oak_stairs[facing=east]"));
		assert_eq!(rotate_state(state("oak_stairs[facing=north]"), -1), state("oak_stairs[facing=west]"));
		assert_eq!(rotate_state(state("oak_log[axis=x]"), 1), state("oak_log[axis=z]"));
		assert_eq!(rotate_state(state("oak_sign[rotation=14]"), 1), state("oak_sign[rotation=2]"));
		assert_eq!(rotate_state(state("rail[shape=north_south]"), 1), state("rail[shape=east_west]"));
		assert_eq!(rotate_state(state("rail[shape=south_east]"), 1), state("rail[shape=south_west]"));
		assert_eq!(rotate_state(state("rail[shape=ascending_north]"), 1), state("rail[shape=ascending_east]"));
		assert_eq!(rotate_state(state("oak_fence[north=true]"), 1), state("oak_fence[east=true]"));
		assert_eq!(rotate_state(state("stone"), 3), state("stone"));
	}

	#[test]
	fn flips() {
		assert_eq!(
			flip_state(state("oak_stairs[facing=east,shape=inner_left]"), Axis::X),
			state("oak_stairs[facing=west,shape=inner_right]")
		);
		assert_eq!(flip_state(state("oak_stairs[facing=east]"), Axis::Z), state("oak_stairs[facing=east]"));
		assert_eq!(flip_state(state("oak_stairs[half=bottom]"), Axis::Y), state("oak_stairs[half=top]"));
		assert_eq!(flip_state(state("oak_slab[type=top]"), Axis::Y), state("oak_slab[type=bottom]"));
		assert_eq!(flip_state(state("oak_door[facing=east,hinge=left]"), Axis::Z), state("oak_door[facing=east,hinge=right]"));
		assert_eq!(flip_state(state("oak_sign[rotation=4]"), Axis::X), state("oak_sign[rotation=12]"));
		assert_eq!(flip_state(state("oak_sign[rotation=0]"), Axis::Z), state("oak_sign[rotation=8]"));
	}
}

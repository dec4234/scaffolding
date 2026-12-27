//! The vanilla JSON data that the build script takes from the server jar: the recipes
//! (`recipe/...`), the block loot tables (`loot_table/blocks/...`), the predicates that they
//! use (`predicate/...`), the villager trades, and the entries of the synced registries (for
//! example `worldgen/biome/plains`, for `registry_data`).
//!
//! The build with `SCAFFOLDING_SKIP_TEMPLATES=1` has no data: `get` returns `None` for all paths,
//! there are no recipes, and blocks drop the items of `block_drops`.

use std::collections::HashMap;
use std::sync::OnceLock;

static BUNDLE: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/vanilla_data.bin"));

/// The files of the bundle by path (for example `recipe/furnace`), parsed once.
fn files() -> &'static HashMap<&'static str, &'static str> {
	static FILES: OnceLock<HashMap<&'static str, &'static str>> = OnceLock::new();
	FILES.get_or_init(|| parse(BUNDLE))
}

/// Read the bundle form of the build script: `path<TAB>length<LF>` then `length` bytes of JSON.
/// A bad entry stops the parse, and the entries before it stay.
fn parse(bytes: &'static [u8]) -> HashMap<&'static str, &'static str> {
	let mut files = HashMap::new();
	let mut rest = bytes;
	while !rest.is_empty() {
		let Some(end) = rest.iter().position(|b| *b == b'\n') else { break };
		let Ok(header) = std::str::from_utf8(&rest[..end]) else { break };
		let Some((path, len)) = header.split_once('\t') else { break };
		let Ok(len) = len.parse::<usize>() else { break };
		let body = &rest[end + 1..];
		if body.len() < len {
			break;
		}
		let Ok(json) = std::str::from_utf8(&body[..len]) else { break };
		files.insert(path, json);
		rest = &body[len..];
	}
	if files.is_empty() && !bytes.is_empty() {
		log::warn!("the vanilla data bundle cannot be read");
	}
	files
}

/// The JSON text of a data file, for example `get("loot_table/blocks/stone")`.
pub fn get(path: &str) -> Option<&'static str> {
	files().get(path).copied()
}

/// All files whose path starts with `folder` (for example `recipe/`), as (path, JSON).
pub fn in_folder(folder: &str) -> impl Iterator<Item = (&'static str, &'static str)> + '_ {
	files().iter().filter(move |(path, _)| path.starts_with(folder)).map(|(p, j)| (*p, *j))
}

/// True if the build has the vanilla data.
pub fn is_available() -> bool {
	!files().is_empty()
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_bundle_form_is_read() {
		let bytes: &'static [u8] = b"recipe/a\t2\n{}loot_table/blocks/b\t4\n[1,2]";
		let files = parse(bytes);
		assert_eq!(files.get("recipe/a"), Some(&"{}"));
		assert_eq!(files.get("loot_table/blocks/b"), Some(&"[1,2"));
		assert_eq!(parse(b"bad").len(), 0);
	}

	#[test]
	fn the_build_has_the_vanilla_data() {
		if !is_available() {
			return;
		}
		assert!(get("recipe/furnace").is_some_and(|j| j.contains("crafting_shaped")));
		assert!(get("loot_table/blocks/diamond_ore").is_some());
		assert!(get("predicate/tool/can_silk_touch").is_some());
	}
}

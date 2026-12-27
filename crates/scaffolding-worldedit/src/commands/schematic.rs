//! `//schematic`: save the clipboard to a Sponge schematic file, and load one.

use super::{actor, add, args, info, require, with_session};
use crate::args::Slot;
use crate::clipboard::Clipboard;
use crate::session::config;
use scaffolding_core::{CommandContext, CommandError, CommandResult, GameContext, Schematic};
use std::path::PathBuf;
use std::sync::Arc;

pub(super) fn register(ctx: &mut GameContext) {
	add(
		ctx,
		&["/schematic", "/schem", "schematic", "schem"],
		"schematic",
		&[Slot::Words(&["save", "load", "list", "delete", "formats"])],
		&["-f"],
		schematic,
	);
}

/// The file of a schematic name. A name has only letters, digits, `_` and `-`, so it cannot
/// point to a file outside the folder.
fn schematic_path(ctx: &GameContext, name: &str) -> Result<PathBuf, CommandError> {
	let name = name.strip_suffix(".schem").unwrap_or(name);
	let valid = !name.is_empty() && name.len() <= 64 && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
	if !valid {
		return Err("A schematic name can only have letters, digits, _ and - (64 characters at most)".into());
	}
	Ok(config(ctx).schematic_dir.join(format!("{name}.schem")))
}

fn schematic(ctx: &mut GameContext, cmd: &CommandContext) -> CommandResult {
	let args = args(cmd);
	let usage = "//schematic <save|load|list|delete|formats> [name]";
	let sub = args.required(0, usage)?.to_ascii_lowercase();
	if matches!(sub.as_str(), "save" | "load" | "delete" | "list" | "formats") {
		require(ctx, cmd, &format!("schematic.{sub}"))?;
	}
	match sub.as_str() {
		"save" => {
			let actor = actor(ctx, cmd)?;
			let path = schematic_path(ctx, args.required(1, "//schematic save <name> [-f]")?)?;
			if path.exists() && !args.flag('f') {
				return Err("That schematic exists. Use -f to replace it".into());
			}
			let clipboard = with_session(ctx, actor.id, |s| s.clipboard.clone())?.ok_or("Your clipboard is empty. Use //copy first")?;
			clipboard.save_schematic(&path).map_err(|e| CommandError::new(format!("Cannot save the schematic: {e}")))?;
			info(ctx, cmd, format!("Schematic saved as {}.", path.file_name().and_then(|n| n.to_str()).unwrap_or_default()));
		}
		"load" => {
			let actor = actor(ctx, cmd)?;
			let path = schematic_path(ctx, args.required(1, "//schematic load <name>")?)?;
			if !path.exists() {
				return Err("That schematic does not exist. Use //schematic list".into());
			}
			let schematic = Schematic::read(&path).map_err(|e| CommandError::new(format!("Cannot load the schematic: {e}")))?;
			let clipboard = Clipboard::from_schematic(&schematic);
			with_session(ctx, actor.id, |s| {
				s.clipboard = Some(Arc::new(clipboard));
				s.clipboard_origin = None;
			})?;
			let unknown = schematic.unknown_blocks().len();
			if unknown > 0 {
				info(ctx, cmd, format!("{unknown} block types of the schematic do not exist in this version and are air."));
			}
			info(ctx, cmd, "Schematic loaded. Use //paste to paste it.");
		}
		"delete" => {
			let path = schematic_path(ctx, args.required(1, "//schematic delete <name>")?)?;
			std::fs::remove_file(&path).map_err(|_| CommandError::new("That schematic does not exist"))?;
			info(ctx, cmd, "Schematic deleted.");
		}
		"list" => {
			let dir = config(ctx).schematic_dir;
			let mut names: Vec<String> = std::fs::read_dir(&dir)
				.map(|entries| {
					entries
						.filter_map(Result::ok)
						.filter_map(|e| e.file_name().to_str().and_then(|n| n.strip_suffix(".schem")).map(str::to_string))
						.collect()
				})
				.unwrap_or_default();
			names.sort();
			if names.is_empty() {
				info(ctx, cmd, "No schematics.");
			} else {
				info(ctx, cmd, format!("Schematics ({}): {}", names.len(), names.join(", ")));
			}
		}
		"formats" => info(ctx, cmd, "Formats: sponge (.schem, versions 1 to 3 to load, version 2 to save)"),
		_ => return Err(CommandError::new(format!("Usage: {usage}"))),
	}
	Ok(())
}

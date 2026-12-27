//! Get the vanilla structure templates for `StructureTemplates::vanilla`, and the vanilla
//! recipes and block loot tables for `data`.
//!
//! The templates and the data are Mojang data, so the repository does not include them. This
//! script gets the vanilla server jar of the target version, checks its SHA-1, and writes the
//! `.nbt` files of `data/minecraft/structure/` (unchanged, at their paths in the jar) to
//! `$OUT_DIR/structure_templates.zip`, and the JSON files of `data/minecraft/recipe/`,
//! `data/minecraft/loot_table/blocks/` and `data/minecraft/predicate/`, and of the synced
//! registries (`REGISTRY_FOLDERS`, for `registry_data`), without the spaces, to
//! `$OUT_DIR/vanilla_data.bin`. The crate includes these files in the binary.
//!
//! The jar comes from the first of these that exists:
//! 1. `SCAFFOLDING_SERVER_JAR`: the path of a server jar (for builds with no network).
//! 2. `target/worldgen-reference/<version>/server.jar` of the workspace (`worldgen_reference fetch`).
//! 3. A download from Mojang with `curl`. The script keeps only the templates, not the jar.
//!
//! `SCAFFOLDING_SKIP_TEMPLATES=1` writes empty bundles: the build needs no jar, but the
//! structures with templates (villages, mansions, and others) do not generate, there are no
//! recipes, and blocks drop the items of the small built-in table (`block_drops`). A build
//! without the `world-generation` feature writes an empty template bundle.

use sha1::Digest;
use std::io::{Cursor, Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

/// Keep these the same as `worldgen::TARGET_VERSION`, `SERVER_JAR_SHA1`, and `SERVER_JAR_URL`. A
/// test checks this.
const TARGET_VERSION: &str = "26.3";
const SERVER_JAR_SHA1: &str = "33680f5f2ac32864d6d7cf5e56a705fdb3e05f4c";
const SERVER_JAR_URL: &str = "https://piston-data.mojang.com/v1/objects/33680f5f2ac32864d6d7cf5e56a705fdb3e05f4c/server.jar";
const TEMPLATE_FOLDER: &str = "data/minecraft/structure/";
/// The folders of the JSON data in `vanilla_data.bin`.
const DATA_FOLDERS: [&str; 6] = [
	"data/minecraft/recipe/",
	"data/minecraft/loot_table/blocks/",
	"data/minecraft/predicate/",
	"data/minecraft/villager_trade/",
	"data/minecraft/trade_set/",
	"data/minecraft/tags/villager_trade/",
];

/// The folders of the synced registries (`SYNCED_REGISTRIES` of sandstone) in `vanilla_data.bin`,
/// for the clients without the `minecraft:core` pack (`registry_data`). A test of `registry_data`
/// checks that each synced registry has its files.
const REGISTRY_FOLDERS: [&str; 31] = [
	"data/minecraft/banner_pattern/",
	"data/minecraft/block_transformer/",
	"data/minecraft/cat_sound_variant/",
	"data/minecraft/cat_variant/",
	"data/minecraft/chat_type/",
	"data/minecraft/chicken_sound_variant/",
	"data/minecraft/chicken_variant/",
	"data/minecraft/cow_sound_variant/",
	"data/minecraft/cow_variant/",
	"data/minecraft/damage_type/",
	"data/minecraft/decorated_pot_pattern/",
	"data/minecraft/dialog/",
	"data/minecraft/dimension_type/",
	"data/minecraft/enchantment/",
	"data/minecraft/frog_variant/",
	"data/minecraft/instrument/",
	"data/minecraft/jukebox_song/",
	"data/minecraft/painting_variant/",
	"data/minecraft/pig_sound_variant/",
	"data/minecraft/pig_variant/",
	"data/minecraft/sulfur_cube_archetype/",
	"data/minecraft/test_environment/",
	"data/minecraft/test_instance/",
	"data/minecraft/timeline/",
	"data/minecraft/trim_material/",
	"data/minecraft/trim_pattern/",
	"data/minecraft/wolf_sound_variant/",
	"data/minecraft/wolf_variant/",
	"data/minecraft/world_clock/",
	"data/minecraft/worldgen/biome/",
	"data/minecraft/zombie_nautilus_variant/",
];

type Result<T> = std::result::Result<T, String>;

fn main() -> Result<()> {
	println!("cargo:rerun-if-changed=build.rs");
	println!("cargo:rerun-if-env-changed=SCAFFOLDING_SERVER_JAR");
	println!("cargo:rerun-if-env-changed=SCAFFOLDING_SKIP_TEMPLATES");
	println!("cargo:rustc-env=SCAFFOLDING_TEMPLATE_JAR_SHA1={SERVER_JAR_SHA1}");
	println!("cargo:rustc-env=SCAFFOLDING_TEMPLATE_JAR_URL={SERVER_JAR_URL}");
	println!("cargo:rustc-env=SCAFFOLDING_TEMPLATE_VERSION={TARGET_VERSION}");

	let out_dir = PathBuf::from(std::env::var("OUT_DIR").map_err(|e| format!("no OUT_DIR: {e}"))?);
	let bundle = out_dir.join("structure_templates.zip");
	let data = out_dir.join("vanilla_data.bin");
	if std::env::var("SCAFFOLDING_SKIP_TEMPLATES").is_ok_and(|v| v == "1") {
		println!("cargo:warning=SCAFFOLDING_SKIP_TEMPLATES=1: the build has no structure templates, recipes or loot tables");
		write_data(&data, &[])?;
		return write_bundle(&bundle, &[]);
	}
	let jar = server_jar(&out_dir)?;
	let mut inner = game_jar(&jar)?;
	let folders: Vec<&str> = DATA_FOLDERS.iter().chain(REGISTRY_FOLDERS.iter()).copied().collect();
	write_data(&data, &jar_files(&mut inner, &folders, ".json")?)?;
	// Without the `world-generation` feature, the crate does not use the templates.
	if std::env::var_os("CARGO_FEATURE_WORLD_GENERATION").is_none() {
		return write_bundle(&bundle, &[]);
	}
	let templates = jar_files(&mut inner, &[TEMPLATE_FOLDER], ".nbt")?;
	if templates.is_empty() {
		return Err("the server jar has no structure templates".into());
	}
	write_bundle(&bundle, &templates)
}

fn sha1_hex(bytes: &[u8]) -> String {
	sha1::Sha1::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

/// The bytes of a verified server jar.
fn server_jar(out_dir: &Path) -> Result<Vec<u8>> {
	if let Ok(path) = std::env::var("SCAFFOLDING_SERVER_JAR") {
		let bytes = std::fs::read(&path).map_err(|e| format!("cannot read SCAFFOLDING_SERVER_JAR {path}: {e}"))?;
		let hash = sha1_hex(&bytes);
		if hash != SERVER_JAR_SHA1 {
			return Err(format!("SCAFFOLDING_SERVER_JAR {path} has SHA-1 {hash}, not {SERVER_JAR_SHA1} (the {TARGET_VERSION} server jar)"));
		}
		return Ok(bytes);
	}
	let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").map_err(|e| format!("no CARGO_MANIFEST_DIR: {e}"))?);
	let reference = manifest.join("..").join("..").join("target").join("worldgen-reference").join(TARGET_VERSION).join("server.jar");
	if let Ok(bytes) = std::fs::read(&reference)
		&& sha1_hex(&bytes) == SERVER_JAR_SHA1
	{
		return Ok(bytes);
	}
	let download = out_dir.join("server.jar.download");
	let status = Command::new("curl")
		.args(["--fail", "--location", "--silent", "--show-error", "--output"])
		.arg(&download)
		.arg(SERVER_JAR_URL)
		.status()
		.map_err(|e| format!("cannot run curl to download the {TARGET_VERSION} server jar ({e}). Set SCAFFOLDING_SERVER_JAR to a server jar, or SCAFFOLDING_SKIP_TEMPLATES=1"))?;
	if !status.success() {
		return Err(format!(
			"curl could not download {SERVER_JAR_URL} ({status}). Set SCAFFOLDING_SERVER_JAR to the {TARGET_VERSION} server jar, or SCAFFOLDING_SKIP_TEMPLATES=1"
		));
	}
	let bytes = std::fs::read(&download).map_err(|e| format!("cannot read the download: {e}"))?;
	let _ = std::fs::remove_file(&download);
	let hash = sha1_hex(&bytes);
	if hash != SERVER_JAR_SHA1 {
		return Err(format!("the downloaded server jar has SHA-1 {hash}, not {SERVER_JAR_SHA1}"));
	}
	Ok(bytes)
}

type Inner = zip::ZipArchive<Cursor<Vec<u8>>>;

/// The game jar inside the bundler jar.
fn game_jar(jar: &[u8]) -> Result<Inner> {
	let zip_error = |e: zip::result::ZipError| format!("cannot read the server jar: {e}");
	let mut outer = zip::ZipArchive::new(Cursor::new(jar)).map_err(zip_error)?;
	let mut list = String::new();
	outer.by_name("META-INF/versions.list").map_err(zip_error)?.read_to_string(&mut list).map_err(|e| e.to_string())?;
	let inner_path = list.lines().find_map(|l| l.split('\t').nth(2)).ok_or("META-INF/versions.list is empty")?;
	let mut inner_bytes = Vec::new();
	outer
		.by_name(&format!("META-INF/versions/{inner_path}"))
		.map_err(zip_error)?
		.read_to_end(&mut inner_bytes)
		.map_err(|e| e.to_string())?;
	zip::ZipArchive::new(Cursor::new(inner_bytes)).map_err(zip_error)
}

/// The files of the game jar in `folders` with the extension `ext`, sorted by path.
fn jar_files(inner: &mut Inner, folders: &[&str], ext: &str) -> Result<Vec<(String, Vec<u8>)>> {
	let zip_error = |e: zip::result::ZipError| format!("cannot read the server jar: {e}");
	let mut files = Vec::new();
	for i in 0..inner.len() {
		let mut entry = inner.by_index(i).map_err(zip_error)?;
		let name = entry.name().map_err(zip_error)?.to_string();
		if entry.is_dir() || !folders.iter().any(|f| name.starts_with(f)) || !name.ends_with(ext) {
			continue;
		}
		let mut bytes = Vec::new();
		entry.read_to_end(&mut bytes).map_err(|e| e.to_string())?;
		files.push((name, bytes));
	}
	files.sort();
	Ok(files)
}

/// JSON without the spaces and line breaks outside strings.
fn compact_json(bytes: &[u8]) -> Vec<u8> {
	let mut out = Vec::with_capacity(bytes.len());
	let (mut in_string, mut escaped) = (false, false);
	for &b in bytes {
		if in_string {
			out.push(b);
			if escaped {
				escaped = false;
			} else if b == b'\\' {
				escaped = true;
			} else if b == b'"' {
				in_string = false;
			}
		} else if b == b'"' {
			in_string = true;
			out.push(b);
		} else if !b.is_ascii_whitespace() {
			out.push(b);
		}
	}
	out
}

/// Write the data files in the form of `data::bundle`: for each file, its path (without
/// `data/minecraft/` and `.json`) and its length in bytes on one line (`path<TAB>length`), then
/// the compact JSON.
fn write_data(path: &Path, files: &[(String, Vec<u8>)]) -> Result<()> {
	let mut bytes = Vec::new();
	for (name, json) in files {
		let short = name.trim_start_matches("data/minecraft/").trim_end_matches(".json");
		let json = compact_json(json);
		bytes.extend_from_slice(format!("{short}\t{}\n", json.len()).as_bytes());
		bytes.extend_from_slice(&json);
	}
	if std::fs::read(path).is_ok_and(|old| old == bytes) {
		return Ok(());
	}
	std::fs::write(path, bytes).map_err(|e| format!("cannot write {}: {e}", path.display()))
}

/// Write the templates as a zip file. The `.nbt` files are already compressed, so they are stored.
fn write_bundle(path: &Path, templates: &[(String, Vec<u8>)]) -> Result<()> {
	let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
	let options = zip::write::SimpleFileOptions::default()
		.compression_method(zip::CompressionMethod::Stored)
		.last_modified_time(zip::DateTime::default());
	for (name, bytes) in templates {
		writer.start_file(name.as_str(), options).map_err(|e| e.to_string())?;
		writer.write_all(bytes).map_err(|e| e.to_string())?;
	}
	let bytes = writer.finish().map_err(|e| e.to_string())?.into_inner();
	// Write only a changed bundle, so that the crate does not compile again for nothing.
	if std::fs::read(path).is_ok_and(|old| old == bytes) {
		return Ok(());
	}
	std::fs::write(path, bytes).map_err(|e| format!("cannot write {}: {e}", path.display()))
}

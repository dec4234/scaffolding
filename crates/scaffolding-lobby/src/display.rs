//! Holograms and NPCs with live text, for example the player count of a backend server.
//!
//! The plugin computes the text again when the state of a server changes and once each second
//! (`TEXT_PERIOD`), so a text that counts the players of the lobby is also current.

use crate::servers::{ServerState, server};
use scaffolding_core::entity::display::{TextDisplay, set_text};
use scaffolding_core::entity::npc::set_name_tag;
use scaffolding_core::{EntityId, GameContext, InstanceId, NpcNameTag, PlayerNpc, TextColor, TextComponent, Vec3};
use uuid::Uuid;

/// The ticks between two updates of the live texts.
pub const TEXT_PERIOD: u64 = 20;

/// A function that gives the text of a live hologram or NPC.
pub type TextProvider = Box<dyn Fn(&GameContext) -> TextComponent + Send>;

enum Target {
	/// A text display entity.
	Hologram,
	/// The name tag of an NPC.
	NpcTag,
}

/// The refreshes (`TEXT_PERIOD`) that an entity can be gone before the plugin forgets its live
/// text: 5 minutes.
const MISSING_LIMIT: u32 = 300;

struct LiveText {
	/// The entity now. The core can unload an entity with its chunk and spawn it again with a
	/// new ID, so the plugin finds it again by its UUID.
	entity: EntityId,
	uuid: Uuid,
	instance: InstanceId,
	target: Target,
	text: TextProvider,
	last: Option<TextComponent>,
	/// The refreshes since the entity was last found.
	missing: u32,
}

impl LiveText {
	/// Find the entity again if its ID changed. Returns false if it is not loaded.
	fn resolve(&mut self, ctx: &GameContext) -> bool {
		if ctx.entities.get(self.entity).is_some_and(|e| e.uuid() == self.uuid) {
			return true;
		}
		let Some((id, _)) = ctx.entities.in_instance(self.instance).find(|(_, e)| e.uuid() == self.uuid) else {
			return false;
		};
		self.entity = id;
		// The new entity has the text of the spawn (or no name tag), so send the text again.
		self.last = None;
		true
	}
}

/// The resource with the live texts.
#[derive(Default)]
struct LiveTexts(Vec<LiveText>);

fn register(ctx: &mut GameContext, entity: EntityId, target: Target, text: TextProvider) {
	let Some((uuid, instance)) = ctx.entities.get(entity).map(|e| (e.uuid(), e.instance())) else {
		return;
	};
	if ctx.resources.get::<LiveTexts>().is_none() {
		ctx.resources.insert(LiveTexts::default());
	}
	if let Some(texts) = ctx.resources.get_mut::<LiveTexts>() {
		texts.0.retain(|t| t.uuid != uuid);
		texts.0.push(LiveText {
			entity,
			uuid,
			instance,
			target,
			text,
			last: None,
			missing: 0,
		});
	}
	refresh_all(ctx);
}

/// The text of a backend server: its name, and its player count or "Offline" under it.
pub fn server_text(ctx: &GameContext, id: &str) -> TextComponent {
	let Some(entry) = server(ctx, id) else {
		return TextComponent::new(format!("Unknown server {id}")).color(TextColor::Red);
	};
	let status = match &entry.state {
		ServerState::Online(s) => TextComponent::new(format!("{} playing", s.online)).color(TextColor::Yellow),
		ServerState::Offline => TextComponent::new("Offline").color(TextColor::Red),
		ServerState::Unknown => TextComponent::new("Pinging...").color(TextColor::Gray),
	};
	TextComponent::new(entry.server.name.as_str())
		.color(TextColor::Aqua)
		.bold(true)
		.append(TextComponent::new("\n").bold(false))
		.append(status.bold(false))
}

/// Spawn a hologram (a text display) with a text that the plugin computes again each second.
pub fn spawn_hologram(ctx: &mut GameContext, instance: InstanceId, position: Vec3, text: impl Fn(&GameContext) -> TextComponent + Send + 'static) -> Option<EntityId> {
	let first = text(ctx);
	let entity = TextDisplay::new(first).entity(position);
	let id = ctx.spawn_entity(instance, entity)?;
	register(ctx, id, Target::Hologram, Box::new(text));
	Some(id)
}

/// Spawn a hologram with the name and the live player count of a backend server.
pub fn spawn_server_hologram(ctx: &mut GameContext, instance: InstanceId, position: Vec3, server: impl Into<String>) -> Option<EntityId> {
	let server = server.into();
	spawn_hologram(ctx, instance, position, move |ctx| server_text(ctx, &server))
}

/// Spawn an NPC that sends the player to a backend server on a click (right or left), with the
/// name and the live player count of the server above its head. The NPC keeps its skin, look and
/// goals; its click handler and name tag are replaced.
pub fn spawn_server_npc(ctx: &mut GameContext, instance: InstanceId, npc: PlayerNpc, server: impl Into<String>) -> Option<EntityId> {
	let server = server.into();
	let target = server.clone();
	let id = npc
		.on_click(move |ctx, click| {
			crate::connect(ctx, click.player, &target);
		})
		.spawn(ctx, instance)?;
	set_live_name(ctx, id, move |ctx| server_text(ctx, &server));
	Some(id)
}

/// Give an NPC a name tag (a text display above the head) with a text that the plugin computes
/// again each second.
pub fn set_live_name(ctx: &mut GameContext, npc: EntityId, text: impl Fn(&GameContext) -> TextComponent + Send + 'static) {
	register(ctx, npc, Target::NpcTag, Box::new(text));
}

/// Stop the updates of a live hologram or NPC name. The entity stays.
pub fn remove_live_text(ctx: &mut GameContext, entity: EntityId) {
	if let Some(texts) = ctx.resources.get_mut::<LiveTexts>() {
		texts.0.retain(|t| t.entity != entity);
	}
}

/// Compute each live text again, and send the texts that changed. Forget the entities that are
/// gone for 5 minutes.
pub fn refresh_all(ctx: &mut GameContext) {
	let Some(mut texts) = ctx.resources.remove::<LiveTexts>() else { return };
	for live in &mut texts.0 {
		if !live.resolve(ctx) {
			live.missing += 1;
			continue;
		}
		live.missing = 0;
		let text = (live.text)(ctx);
		if live.last.as_ref() == Some(&text) {
			continue;
		}
		live.last = Some(text.clone());
		match live.target {
			Target::Hologram => {
				if let Some(e) = ctx.entities.get_mut(live.entity) {
					set_text(e, text);
				}
			}
			Target::NpcTag => {
				set_name_tag(ctx, live.entity, NpcNameTag::text(text));
			}
		}
	}
	texts.0.retain(|t| t.missing <= MISSING_LIMIT && ctx.instances.contains(t.instance));
	// A provider cannot add live texts, but keep any that were added while the list was out.
	if let Some(added) = ctx.resources.remove::<LiveTexts>() {
		texts.0.extend(added.0);
	}
	ctx.resources.insert(texts);
}

/// The current text of a live hologram or NPC name, if the plugin updates it.
pub fn live_text(ctx: &GameContext, entity: EntityId) -> Option<TextComponent> {
	ctx.resources.get::<LiveTexts>()?.0.iter().find(|t| t.entity == entity)?.last.clone()
}

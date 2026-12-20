//! Server links: the links in the pause menu (and in the disconnect screen for the bug report
//! link).
//!
//! The links of `[[server_links]]` in the config go to each player in the login. Use
//! `GameContext::set_server_links` to change the links of all players, and
//! `Player::send_server_links` for one player.

use crate::config::ServerLinkConfig;
use crate::player::Player;
use crate::text::TextComponent;
use sandstone::protocol::packets::ServerLinksPacket;
use sandstone::protocol::packets::packet_parts::{ServerLink as ProtocolLink, ServerLinkStandardLabel};
use sandstone::protocol::serialization::serializer_types::PrefixedArray;
use std::sync::{Arc, RwLock};

/// The label of a link.
#[derive(Debug, Clone, PartialEq)]
pub enum LinkLabel {
	/// The client shows this link on the disconnect screen too.
	BugReport,
	CommunityGuidelines,
	Support,
	Status,
	Feedback,
	Community,
	Website,
	Forums,
	News,
	Announcements,
	/// A label with any text.
	Custom(TextComponent),
}

impl LinkLabel {
	/// The label of a config entry: a vanilla label name (`website`, `bug_report`) or any text.
	pub fn parse(label: &str) -> Self {
		match label.trim().to_ascii_lowercase().replace([' ', '-'], "_").as_str() {
			"bug_report" => LinkLabel::BugReport,
			"community_guidelines" => LinkLabel::CommunityGuidelines,
			"support" => LinkLabel::Support,
			"status" => LinkLabel::Status,
			"feedback" => LinkLabel::Feedback,
			"community" => LinkLabel::Community,
			"website" => LinkLabel::Website,
			"forums" => LinkLabel::Forums,
			"news" => LinkLabel::News,
			"announcements" => LinkLabel::Announcements,
			_ => LinkLabel::Custom(TextComponent::new(label)),
		}
	}

	fn standard(&self) -> Option<ServerLinkStandardLabel> {
		Some(match self {
			LinkLabel::BugReport => ServerLinkStandardLabel::BugReport,
			LinkLabel::CommunityGuidelines => ServerLinkStandardLabel::CommunityGuidelines,
			LinkLabel::Support => ServerLinkStandardLabel::Support,
			LinkLabel::Status => ServerLinkStandardLabel::Status,
			LinkLabel::Feedback => ServerLinkStandardLabel::Feedback,
			LinkLabel::Community => ServerLinkStandardLabel::Community,
			LinkLabel::Website => ServerLinkStandardLabel::Website,
			LinkLabel::Forums => ServerLinkStandardLabel::Forums,
			LinkLabel::News => ServerLinkStandardLabel::News,
			LinkLabel::Announcements => ServerLinkStandardLabel::Announcements,
			LinkLabel::Custom(_) => return None,
		})
	}
}

/// One link in the pause menu.
#[derive(Debug, Clone, PartialEq)]
pub struct ServerLink {
	pub label: LinkLabel,
	/// The URL. The client opens only `http` and `https` URLs.
	pub url: String,
}

impl ServerLink {
	pub fn new(label: LinkLabel, url: impl Into<String>) -> Self {
		Self {
			label,
			url: url.into(),
		}
	}

	/// A link with a label of any text.
	pub fn custom(label: impl Into<TextComponent>, url: impl Into<String>) -> Self {
		Self::new(LinkLabel::Custom(label.into()), url)
	}

	fn from_config(config: &ServerLinkConfig) -> Self {
		Self::new(LinkLabel::parse(&config.label), config.url.clone())
	}

	pub(crate) fn to_protocol(&self) -> ProtocolLink {
		match self.label.standard() {
			Some(label) => ProtocolLink {
				is_built_in: true,
				built_in_label: Some(label),
				custom_label: None,
				url: self.url.clone(),
			},
			None => ProtocolLink {
				is_built_in: false,
				built_in_label: None,
				custom_label: Some(match &self.label {
					LinkLabel::Custom(text) => text.clone(),
					_ => TextComponent::new(""),
				}),
				url: self.url.clone(),
			},
		}
	}
}

/// The protocol form of a list of links.
pub(crate) fn to_protocol(links: &[ServerLink]) -> PrefixedArray<ProtocolLink> {
	PrefixedArray::new(links.iter().map(ServerLink::to_protocol).collect())
}

/// The links of the server. The game loop and the connection tasks share one copy, so a change
/// applies to the next login too.
#[derive(Debug, Clone, Default)]
pub(crate) struct ServerLinks {
	inner: Arc<RwLock<Vec<ServerLink>>>,
}

impl ServerLinks {
	pub(crate) fn new(config: &[ServerLinkConfig]) -> Self {
		Self {
			inner: Arc::new(RwLock::new(config.iter().filter(|l| !l.url.trim().is_empty()).map(ServerLink::from_config).collect())),
		}
	}

	pub(crate) fn list(&self) -> Vec<ServerLink> {
		self.inner.read().unwrap_or_else(|e| e.into_inner()).clone()
	}

	pub(crate) fn set(&self, links: Vec<ServerLink>) {
		*self.inner.write().unwrap_or_else(|e| e.into_inner()) = links;
	}
}

impl Player {
	/// Replace the links in the pause menu of this player.
	pub fn send_server_links(&self, links: &[ServerLink]) {
		self.connection.send(ServerLinksPacket::new(to_protocol(links)));
	}
}

impl crate::game::GameContext {
	/// The links in the pause menu of the server.
	pub fn server_links(&self) -> Vec<ServerLink> {
		self.server_links.list()
	}

	/// Replace the links in the pause menu of all players and of the next logins.
	pub fn set_server_links(&mut self, links: Vec<ServerLink>) {
		for player in self.players.values() {
			player.send_server_links(&links);
		}
		self.server_links.set(links);
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn labels() {
		assert_eq!(LinkLabel::parse("Website"), LinkLabel::Website);
		assert_eq!(LinkLabel::parse("bug report"), LinkLabel::BugReport);
		assert_eq!(LinkLabel::parse("Our Wiki"), LinkLabel::Custom(TextComponent::new("Our Wiki")));
		let built_in = ServerLink::new(LinkLabel::Support, "https://a").to_protocol();
		assert!(built_in.is_built_in && built_in.built_in_label == Some(ServerLinkStandardLabel::Support) && built_in.custom_label.is_none());
		let custom = ServerLink::custom("Wiki", "https://b").to_protocol();
		assert!(!custom.is_built_in && custom.built_in_label.is_none() && custom.custom_label == Some(TextComponent::new("Wiki")));
	}

	#[test]
	fn set_sends_to_the_players() {
		let (mut ctx, _player, _, mut rx) = crate::game::tests::setup(2);
		crate::game::tests::packets(&mut rx);
		ctx.set_server_links(vec![ServerLink::new(LinkLabel::Website, "https://example.com")]);
		assert_eq!(ctx.server_links().len(), 1);
		let sent = crate::game::tests::packets(&mut rx);
		assert!(matches!(&sent[..], [sandstone::protocol::packets::Packet::ServerLinks(p)] if p.links.slice()[0].url == "https://example.com"));
	}
}

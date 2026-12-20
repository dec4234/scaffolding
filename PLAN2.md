# Scaffolding extended plan

See [PLAN.md](PLAN.md) for shipped features and completed milestones.
Milestone numbers stay the same for reference.

Rules for all milestones:

- Keep game state on the game loop. Give plugins Rust types, typed events, IDs, and attachments.
- Keep the core small. Put vanilla mechanics in `scaffolding-vanilla` and optional gameplay in
  its own crate with a feature in the root `Cargo.toml`.
- Each milestone has an example or testbed that shows the "done when" condition.

Order: 24 (tests and CI) and 25 (persistence) first. Then 21 (minigames) and 29 (lobbies), which
show the purpose of Scaffolding. The other milestones can go in any order.

## 16: World generation follow-ups

- Make feature output the same for all request orders and worker counts.
- Close the Nether gaps that PLAN.md lists.

## 17: HTTP admin API (optional)

- A JSON API for web panels, through `GameContext::execute_remote_command`. Do this only if a
  user asks for it.

## 19: Custom content follow-ups

- Support clients without the `minecraft:core` pack.
- Save custom biomes by ID in map files and Anvil (now saved as plains).
- Document the limit of 63 custom biomes.

## 21: Minigame toolkit (`scaffolding-minigame`)

1. Arenas from instance templates. Reset or remove at the end.
2. Queues and matchmaking with a countdown.
3. Game states (waiting, starting, running, ending) with events.
4. Teams: colors, spawn points, team chat.
5. Kits from menus.
6. Spectator mode for dead players.
7. An example game that uses all of these.

Done when: three matches run at the same time on one server, and each arena resets after its
match.

## 23: Special block follow-ups

- Connect buttons, levers, and plates to redstone (28).
- Save scheduled block ticks with the chunk (25).
- Arrows press wooden buttons. Big dripleaf tilts.

## 24: Integration tests and CI

- A reusable headless client harness: login, movement, packet checks, many clients. Start from
  the `bot_swarm` testbed.
- Scenarios: chat, transfers, death and respawn, digging, items, chunk delivery, Velocity, and a
  WorldEdit schematic.
- CI on a clean checkout with a pinned Sandstone revision. Check kick messages under packet floods.

Done when: CI runs from a clean checkout and reports the scenario that failed.

## 25: World persistence

- Save block entities, item components, heightmaps, light, and scheduled block ticks.
- Keep block entity and entity data in schematics.
- Make resets of saved chunks safe from old background work.
- Save effects, exhaustion, abilities, and ender chests for players.

Done when: an Anvil world with full containers, dropped items, and mobs survives a restart, and an
arena reset restores the template for connected players.

## 15. Follow-up passive entity AI
- Fish do not suffocate on land.
- Tropical fish, pufferfish, dolphins and glow squid are not in this milestone.
- The drowned does not go to the beach at night.
- Squid seem to not swim normally like in vanilla minecraft. They are also way too active.

## 26: Survival progression

- Break timing from hardness, tools, and effects. Adventure-mode predicates, durability, loot.
- Recipes, crafting, furnaces, and more menus.
- Experience pickup.

Done when: a player mines, crafts a tool, smelts an item, stores it, and gets the same items back
after a reconnect.

## 27: Vehicles and passengers

- Send rider input to the vehicle. Sync vehicle and passengers to viewers.
- Boats, minecarts, and rideable mobs. Dismount, removal, and instance changes.

Done when: two clients agree on vehicle and passenger positions during travel, dismount, and
removal.

## 28: World simulation and redstone

- World borders in the core. Weather cycle in the vanilla plugin.
- Connect time and weather to mob spawning and light rules.
- Fluid flow and bounded redstone: wires, torches, repeaters, pistons, and the controls of 23.

Done when: a circuit and a water flow work across chunk borders, and a day/night cycle changes
spawning.

## 29: Lobby toolkit (`scaffolding-lobby`)

- Server selector menus and NPCs that send players to other servers (transfers or the proxy).
- Hotbar items that open menus, with no drop, move, or damage.
- Lobby protection: no block changes, no hunger, void teleport to spawn.
- Holograms (text displays) with live data, for example player counts.
- Parkour and other small idle activities as optional modules.

Done when: an example lobby sends players to two backend servers from an NPC and a menu, and
shows the live player count of each.

## 30: Network of servers

- Shared player data between servers through cookies and transfers.
- A message channel between servers (plugin messages through the proxy, or a direct socket).
- Party system: a party leader moves the full party into a game.
- Server status for lobbies: player count, state, and free arenas.

Done when: a party of three goes from a lobby server to a minigame server and back as one group.

## 31: Plugin data storage

- A key-value store for player and plugin data (SQLite by default, behind a trait).
- Async reads and writes off the game loop, with results through channels.
- Attachments that load on join and save on quit.

Done when: a minigame keeps player stats across restarts with no storage code of its own.

## 32: Anti-cheat module (`scaffolding-anticheat`)

- Use the reach, attack-rate, and movement samples that exist now.
- Checks for speed, fly, no-fall, and fast break, with violation levels and events.
- Plugins set the action: log, cancel, kick.

Done when: the headless harness (24) triggers each check, and normal play triggers none.

## 33: Documentation and release

- An mdBook guide: first plugin, first minigame, first lobby.
- API docs on all public items. Examples for each crate.
- Publish to crates.io when Sandstone is on crates.io.

Done when: a new user follows the guide and runs a minigame from a clean project.

## Ideas (no milestone yet)

- **Books and signs**: open a book, read sign edits as text input.
- **Chat**: MiniMessage-style tags, channels, secure chat option.
- **Bedrock players**: test with Geyser behind the proxy. Record what breaks.
- **Hot reload**: reload script plugins with no restart.
- **Replays**: record the packets of an instance and play them to a spectator.

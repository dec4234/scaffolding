# Scaffolding extended plan

See [PLAN.md](PLAN.md) for shipped features and completed milestones.
Milestone numbers stay the same for reference.

Rules for all milestones:

- Keep game state on the game loop. Give plugins Rust types, typed events, IDs, and attachments.
- Keep the core small. Put vanilla mechanics in `scaffolding-vanilla` and optional gameplay in
  its own crate with a feature in the root `Cargo.toml`.
- Each milestone has an example or testbed that shows the "done when" condition.

Order: 24 (tests and CI) first. Then 21 (minigames) and 29 (lobbies), which
show the purpose of Scaffolding. The other milestones can go in any order.

## 16: World generation follow-ups

- Make feature output the same for all request orders and worker counts.
- Done: the Nether gaps are closed. The Nether comparison replays the decoration order of the
  frozen reference server, and all its rows are exact in the three seeds (see PLAN.md).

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
- Arrows press wooden buttons. Big dripleaf tilts.

## 34: Block animations

Vanilla shows block animations in four ways. Sandstone has the packet for each one:

- Block Action (`Level.blockEvent`): an action ID and a parameter. Vanilla puts block events in
  a queue and sends them at the end of the tick to the players within 64 blocks. It drops an
  event if the block changed before the send.
- Block states, for example `open` on a barrel.
- World Event (`Level.levelEvent`): sounds and particles, for example 1030 (anvil used).
- Set Block Destroy Stage: the crack on a block that an entity digs.

Done (testbed `block_animations`):

- Core: `GameContext::block_action` queues an action and sends it at the end of the tick, after
  the block changes, to the players within 64 blocks. It drops an action whose block changed.
  `GameContext::world_event` sends a world event to the players within 64 blocks.
- Core: dig cracks. The players within 32 blocks see the crack of a block that another player
  digs. `game::dig::destroy_progress` gives the stage from the hardness, the tool rules (block
  tags), the ground check and the water check. The `BlockAttack` event fires when a survival or
  adventure player hits a block.
- Vanilla: a viewer count for each container block, with a check every 5 ticks. Lids (block
  action 1) for chests, large chests, ender chests (for each block), shulker boxes and copper
  chests. Barrels set `open`. The sounds play on the first open and the last close only. A
  shulker box does not open when a block is in the way of its lid. Copper chests are containers
  with their own sounds, and two copper chests join into a large chest.
- Vanilla: note blocks (the instrument from the blocks around it, use to change the note, hit
  to play it, mob heads), bells (a player rings a correct side), decorated pots (items go in,
  the wobble, the item drops when the pot breaks).

Done when: a testbed with two clients shows that each client sees the lid of a chest, a large
chest, an ender chest, a shulker box and a copper chest open and close when the other client
uses it. A barrel shows its open texture, a bell swings, a note block shows its note, a
decorated pot wobbles, and each client sees the crack of the block that the other client digs.

## 35: Block animation follow-ups

The parts of 34 that are not done. The items marked (28) need the redstone of 28, and the items
marked (26) need the menus of 26.

1. Containers:
   - While a shulker box lid opens, it pushes entities out of its path.
   - Trapped chests send a redstone signal equal to the number of viewers, at most 15 (28).
2. Block actions:
   - Bell: rings when a projectile hits it, and on a rising redstone signal (28). Raiders near
     it glow when raids exist.
   - Note block: a rising redstone signal plays the note (28). A player head on top plays the
     `note_block_sound` of the head.
   - Decorated pot: breaks when a projectile hits it.
   - Mob spawner (action 1): the spawner resets its delay and the client spins the mob. Send
     World Event 2004 (smoke and flames) on each spawn.
   - End gateway (action 1): the beam when an entity goes through it.
3. Block states that animate:
   - Lectern: `has_book`. The page turn plays World Event 1043 and sends a redstone pulse (28).
   - Campfires, candles and candle cakes: `lit`. Flint and steel lights them, and water and
     splash potions put them out. Campfires show their items through block entity data.
   - Composter: `level`, with World Event 1500. Jukebox: `has_record`, with World Events 1010
     and 1011. Respawn anchor: `charges`. Chiseled bookshelf: the six `slot_N_occupied` states.
   - Furnaces, smokers and blast furnaces (`lit`), brewing stands (`has_bottle_N`) and the
     crafter (`crafting`) (26).
4. World events (`GameContext::world_event`):
   - Copper: wax on (3003), wax off (3004) and scrape (3005) with honeycomb and axes.
   - Fire that a player punches out (1009). Bone meal (1505). Sponge that dries in the Nether
     (2009).
   - End portal frames: an eye of ender goes in (1503), and the portal opens (1038).
   - Dispensers and droppers: dispense (1000), fail (1001), shoot (1002) and smoke (2000, the
     parameter is the direction).
   - Anvil use (1030), anvil landing (1031) and anvil break (1029), grindstone (1042), smithing
     table (1044), brewing stand (1035), crafter (1049, 1050 and 2010) (26).
   - Redstone torch burnout (1502), lava that makes stone (1501), dripstone drips (1504, 1045,
     1046, 1047) (28).
   - Trial spawners (3011 to 3014, 3019, 3020) and vaults (3015 to 3017) when they exist.

Done when: a testbed with two clients shows that each client sees the lids, states and world
events of the list when the other client uses the blocks, and the items marked (26) and (28)
work when those milestones are done.

## 24: Integration tests and CI

- A reusable headless client harness: login, movement, packet checks, many clients. Start from
  the `bot_swarm` testbed.
- Scenarios: chat, transfers, death and respawn, digging, items, chunk delivery, Velocity, and a
  WorldEdit schematic.
- CI on a clean checkout with a pinned Sandstone revision. Check kick messages under packet floods.

Done when: CI runs from a clean checkout and reports the scenario that failed.

## 15: Mob follow-ups that remain

- Tropical fish, pufferfish, dolphins and glow squid.
- Villager trades, gossip, reputation, breeding and the full brain (villages, raids, panic
  memory). Villagers now sleep, work, meet and claim beds and job sites in an approximate form.
- Riding, taming and breeding of horses, donkeys, mules, llamas and camels (milestone 27).
- Bee hives and nests, pollination and crop growth. Bees now wander and sting only.
- Random block ticks, so turtle eggs and frog spawn hatch at once in place of a block.
- Panda genes, cat variants, sniffer seeds and the other variants that need a protocol check.
- Check the new entity metadata indexes (pets, fox, polar bear, armadillo, axolotl, golems,
  villager data) with a vanilla client in the `mobs` testbed.

## 26: Survival progression

- Break timing from hardness, tools, and effects. Adventure-mode predicates, durability, loot.
  Use it for the dig cracks of 34 in place of `game::dig::destroy_progress` (Efficiency, Haste,
  Mining Fatigue, Aqua Affinity, and the vanilla "needs a tool for drops" property).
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

- Weather cycle in the vanilla plugin. (World borders are done.)
- Connect time and weather to mob spawning and light rules.
- Fluid flow and bounded redstone: wires, torches, repeaters, pistons, and the controls of 23.
  Pistons send their block actions (0, 1 and 2: push, pull, and a sticky piston that drops its
  block).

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

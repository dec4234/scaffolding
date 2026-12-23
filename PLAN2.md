# Scaffolding backlog

See [PLAN.md](PLAN.md) for completed work. Start with tests and CI (24), then minigames (21) and lobbies (29).

Keep game state on the game loop and use typed events, IDs, and attachments. Put vanilla mechanics in
`scaffolding-vanilla` and optional gameplay in feature-gated crates. Show each milestone in an example or testbed.

## 15: Mobs

- Add tropical fish, pufferfish, dolphins, and glow squid.
- Finish villager AI, trading, gossip, reputation, breeding, villages, raids, and panic.
- Add riding, taming, and breeding for horses, donkeys, mules, llamas, and camels (27).
- Add bee nests, hives, pollination, and crop growth. Hatch turtle eggs and frogspawn with random ticks.
- Finish panda genes, cat variants, and sniffer seeds. Check variants and entity metadata with a vanilla client in `mobs`.

## 16: World generation

- Make feature placement independent of chunk request order and worker count.

## 17: HTTP admin API (optional)

- If requested, expose `GameContext::execute_remote_command` through a JSON API for web panels.

## 19: Custom content

- Support clients without the `minecraft:core` pack.
- Save custom biomes by ID in map files and Anvil.

## 21: Minigames (`scaffolding-minigame`)

- Add arena templates, queues, matchmaking, countdowns, and match state events.
- Add teams with colors, spawns, and chat, plus kit menus and spectator mode after death.
- Run three matches at once in an example game and reset each arena afterward.

## 23: Special blocks

- Connect buttons, levers, and pressure plates to redstone (28).
- Let arrows press wooden buttons. Add big dripleaf tilting.

## 24: Integration tests and CI

- Build a reusable headless client harness from `bot_swarm` for login, movement, and packet checks with multiple clients.
- Test chat, transfers, death and respawn, digging, items, chunk delivery, Velocity, WorldEdit schematics, and kicks during packet floods.
- Pin Sandstone and run CI from a clean checkout. Report which scenario failed.

## 27: Vehicles and passengers

- Handle rider input, travel, dismounts, removal, and instance changes for boats, minecarts, and rideable mobs.
- Verify that two clients see the same vehicle and passenger positions.

## 28: World simulation and redstone

- Add a weather cycle and apply time and weather to spawning and light rules.
- Add bubble columns, lava fires, fluid game rules, powder snow and mob buckets, cauldrons, and dispensers that use buckets.
- Add redstone wires, torches, repeaters, and pistons with a per-tick work limit.
- Verify circuits and water flow across chunk borders and spawning changes between day and night.

## 29: Lobbies (`scaffolding-lobby`)

- Add server menus, NPC transfers, protected hotbar items, and live player counts on holograms.
- Prevent block changes and hunger, return falling players to spawn, and offer optional parkour.
- Show two backend servers with live counts and let players join either through a menu or NPC.

## 30: Server network

- Share player data through cookies and transfers. Add server messaging, parties, and status updates for lobbies.
- Move a party of three from a lobby to a game and back together.

## 31: Plugin storage

- Add a key-value storage trait with SQLite by default. Run I/O off the game loop and return results through channels.
- Load attachments on join and save on quit. Keep minigame stats across restarts without custom storage code.

## 32: Anti-cheat (`scaffolding-anticheat`)

- Use reach, attack rate, and movement data to check speed, flight, fall damage avoidance, and fast breaking.
- Add violation levels and events. Let plugins log, cancel, or kick.
- Test each check with the headless harness (24) and verify that normal play passes.

## 33: Documentation and release

- Write an mdBook guide for plugins, minigames, and lobbies. Document public APIs and add examples for each crate.
- Verify that a new user can run a minigame from a clean project. Publish to crates.io once Sandstone is available there.

## 35: Block animation follow-ups

- Make shulker lids push entities. Let projectiles ring bells and break pots.
- Add raider outlines from bells, player head sounds on note blocks, spawner effects, and End gateway beams.
- Animate lecterns, campfires, candles, candle cakes, composters, jukeboxes, respawn anchors, and chiseled bookshelves.
- Add effects for copper waxing and scraping, extinguishing fire, bone meal, drying sponges, End portals, dispensers, droppers, trial spawners, and vaults.
- With menus (26), add states and effects for furnaces, blast furnaces, smokers, brewing stands, crafters, anvils, grindstones, and smithing tables.
- With redstone (28), add trapped chest signals, bell and note block triggers, lectern pulses, torch burnout, and dripstone effects.
- Verify with two clients that each sees the other's block interactions.

## Ideas

- Book opening and sign input
- Chat tags, channels, and secure chat
- Geyser compatibility through a proxy
- Script plugin hot reload
- Instance replays for spectators

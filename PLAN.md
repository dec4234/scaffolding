# Done

- Server startup, login, transfers, Velocity and BungeeCord forwarding, packet limits, and tick metrics.
- Instances, attachments, plugins, events, scheduling, chat, and commands.
- Command permission levels and filtered command trees.
- Chunk streaming, block editing, lighting, and world and player saves.
- Spawn-first chunk delivery with shared encoding, worker threads, and per-tick budgets.
- Map files, instance templates and resets, and Sponge schematic support.
- Entity tracking, physics, ground pathfinding, AI goals, and player NPCs.
- Inventories, item components, and custom menus.
- Item drops and pickups with cancellable events and configurable lifetimes. Nearby item entities merge into one stack, as vanilla does.
- A cancellable swap-hands event (`PlayerSwapHands`).
- Health, damage, custom damage types, death, and respawn.
- Optional vanilla survival, modern and legacy PvP, projectiles, and basic mobs.
- Status effects for viewers and movement, all vanilla potions (drink, splash, lingering clouds), chorus fruit, Respiration, Frost Walker, rain, powder snow, and instance weather.
- Bed and respawn-anchor spawn points, and the last death location for recovery compasses.
- A repeatable two-client duel test for modern and legacy combat, checked with a vanilla client for melee damage, attack cooldown, critical hits, and arrows.
- Optional reach and attack-rate checks, and movement samples for validation plugins.
- Scoreboards, teams, boss bars, titles, tab lists, sounds, particles, dialogs, and display entities.
- Multi-block placement and vanilla rules for directional, connected, and attached blocks.
- Admin commands, online authentication, and skin support.
- The vanilla operator commands (`/say`, `/ban`, `/ban-ip`, `/pardon`, `/pardon-ip`, `/banlist`, `/op`, `/deop`, `/whitelist`) are in `VanillaCommandsPlugin`, with the vanilla list files. `AdminPlugin` keeps only `/broadcast` and `/tempban`.
- Vanilla `/give` and `/clear` (`VanillaCommandsPlugin`) with item IDs, counts, `*`, and player selectors. `/give` reads item components in SNBT (`diamond_sword[damage=5,custom_name="Blade",!lore]`), splits stacks, keeps the vanilla limit of 100 stacks, and drops the items that do not fit. `/clear` also clears the cursor, and a max count of 0 only counts the items.
- RCON and query servers (the `rcon` crate feature, off in the config by default). RCON commands run as `CommandSender::Remote` with level 4, and the output goes back to the client. RCON needs a password, binds to localhost by default, blocks an IP address after five wrong passwords, and logs each command. Query (GameSpy 4) shows the MOTD, the players, and the plugins.
- Swim, fly, float, and climb navigation (ladders, vines, and spider walls) with fluid and climbing physics, the core `Float` and `CloseDoors` goals, and a cancellable `MobTargetChange` event.
- NPC name tags through teams (prefix, suffix, hidden) and text displays, checked with a vanilla client in the AI testbed.
- Scale (milestone 22): 300 headless bots in 10 instances keep 20 TPS with a mean tick of 7 to 9 ms. `/timings` (the `timings` feature) shows the time of each system, listener, task, command, packet type, and entity type, and writes a Paper-style HTML report with the network numbers, with an optional web server (`[timings] port`) that has the report viewer and an HTTP API (`/api`). Packet batching, and the compression level (`[network]`). The chunk worker queues follow the job time, so cheap chunks arrive about six times faster. See [PERFORMANCE.md](PERFORMANCE.md).
- World borders (`instance::border`): one border for each instance, with the vanilla 26.3 rules. The size moves in game ticks, entities with physics collide with the border, and players cannot change blocks or click entities outside it. `scaffolding-vanilla` adds `/worldborder`, the border damage (`SurvivalPlugin::border_damage`), mob spawning only inside the border, and the vanilla `world_border.dat` file of each dimension.
- World persistence (milestone 25): Anvil chunks keep their block entities, the four vanilla heightmaps, the calculated light (`isLightOn`), the scheduled block ticks (`block_ticks`) and the entities. Items keep the vanilla form of more components (enchantments, containers, bundles, dyed color, rarity, repair cost), and the other components in a protocol form. Schematics keep block entities and entities. A reset of a saving instance replaces its saved chunks and ignores loads and saves that started before it (`GameContext::reset_instance` also removes the entities and the block ticks). Players keep their effects, exhaustion, abilities (flight) and ender chest items. Chests, barrels, shulker boxes, dispensers, droppers, hoppers and ender chests open and keep their items (`blocks::container`). The `persistence` testbed and `persistence_tests` show a restart and an arena reset.
- Water and lava flow, waterlogging, buckets, and block formation with sound and smoke. Fluid ticks persist with chunks (`FluidPlugin`).
- Survival progression (milestone 26): vanilla dig timing, adventure rules, durability, block loot, recipes, crafting, smelting, and stonecutter and smithing menus.
- Husks, strays, villagers, and zombie villagers; random mob equipment; zombie door breaking in hard difficulty; villager infection; lightning and charged creepers with head drops; experience orb pickup and player levels; and explosion block drops.

## Completed milestones

### WorldEdit
- `scaffolding-worldedit` (the `worldedit` feature): `WorldEditPlugin` with the WorldEdit commands in the same groups and with the same names (`//set`, `//replace`, `//copy`, `//paste`, `//schem` and the others; see the crate docs). Each player has a session (selection, clipboard, history, limit, global mask, brushes) that stays for 10 minutes after the player leaves.
- Patterns with weights (`50%stone,50%dirt`, block states, `hand`) and masks (`#existing`, `#solid`, `!`, properties). The arguments are one greedy argument per command with suggestions for blocks, directions and flags.
- An edit session records each change (with block entities) for `//undo` and `//redo`, and stops at the block change limit. `//rotate` and `//flip` change `facing`, `axis`, `rotation`, side connections, rail shapes, `half`, `hinge` and slab types. `//schem save` writes Sponge version 2 files that `Schematic::read` and WorldEdit read.
- Tests cover the commands, the wand clicks (dig and use packets), a brush, the limit, the global mask, and a schematic round trip. Not yet checked with a vanilla client. Only cuboid selections; no `//deform`, `//curve` or expression masks. Large edits run in one tick.

### Bots
- Local connections in the core (`GameContext::connect_local`, `network::local`): an in-process client that goes through the same `Inbound` channel as a network client. The server sees a normal player (`PlayerPreJoin`, `PlayerJoin`, movement, attacks, chat, `PlayerLeave`); `Player::is_local` tells them apart. `physics::step` and its parts, and `Navigator::tick_at`, are public for clients that simulate a player.
- `scaffolding-bots` (the `bots` feature): bots are players on local connections. The body is a vanilla-like client: it confirms teleports, takes knockback, answers keep-alives after its ping, acknowledges chunk batches, respawns after a moment, closes menus, and sends the vanilla movement, sprint, Player Input, attack, swing, item use and hotbar packets. The movement simulation matches the vanilla walk (0.216 blocks for each tick), sprint (0.281) and jump (1.252 blocks) speeds.
- The mind: perception from the client view only (`can_see`, line of sight), late by the reaction time, with prediction; memory of attackers and last sightings; utility behaviors with hysteresis (`spectate`, `eat`, `flee`, `fight`, `order`, `collect`, `wander`) and a public `Behavior` trait for new activities; human aim (limited turn speed, smoothing, an error that changes, overshoot); 8-direction keys relative to the view; path following with stuck recovery; edge, void and lava safety.
- PvP: target choice (orders, enemies, attackers, weak and near targets), charge timing for modern combat and clicks per second for legacy combat, crosshair checks (a bad aim swings at the air), critical hits from jumps, sprint resets, spacing and strafes, shields, bows with a ballistic aim and lead, and armor and shields that the bot puts on itself. `Skill` (novice to expert, with random changes), `SkillLevel` (one number from 0 to 1 through the four presets, in `BotSpec::skill_level`, `set_skill_level`, `BotsPlugin::skill_level` and `/bot skill`) and `Personality` (aggression, flee health, chat, wander, fidgets, ping).
- Hidden bots: `listed(false)` keeps a bot out of the tab list, `chat(false)` drops its chat messages (commands still run), and `name_tag(false)` hides its name tag. The name tag hides with an invisible block display that rides the bot (the client draws no name over a player with a passenger), and with an own team with hidden name tags while the bot is in no other team. The options are on `BotSpec`, `BotsPlugin` (defaults), `MinigameBots` and `/bot hide|show`. Not yet checked with a client.
- API: `spawn` with `BotSpec`, `remove`, orders (`Order::GoTo`, `Follow`, `Guard`, `Patrol`, `Attack`, `Idle`), `add_behavior`, `add_relation`, `add_spectator_check`, `say`, and the events `BotJoin`, `BotLeave`, `BotTargetChange`. The `/bot` command adds, removes and commands bots.
- `minigame::MinigameBots` (the `minigame` feature of the crate): bots join a waiting match one by one after the players waited, give their places to players that queue, never play alone, choose random kits, fight only the other teams while the match runs, say "gl" and "gg" now and then, and leave after the match. `/botfill <game> [count]`.
- The `bots` example (`/duel`, `/guards`, `/ffa`) and the `minigame` example (bots fill the matches). Tests: two expert bots fight with `PvpPlugin` (most hits at full charge, critical hits, deaths), a bot walks around a wall and up a step, a bot with an attack order hunts its target, a bot fights back and respawns, and the minigame filler fills, gives places and leaves. With a 26.3 client in the `bots` example: a `/duel` bot put on its iron armor and shield, came to the player, hit with jump critical hits and knockback, and killed the player two times; four `/ffa` bots sprinted and fought each other. The `minigame` filler is not yet checked with a client.

### Plugin storage (31)
- `scaffolding-storage` (the `storage` feature): the `KeyValueStore` trait (get, set, delete, keys, entries, batches of writes, flush) with `SqliteStore` (one SQLite file with write-ahead logging, the default of `StoragePlugin`) and `MemoryStore` (for tests and servers with no `sqlite` feature).
- The store runs on its own worker thread, one request at a time in order. Each request gives its result through a channel, and the game loop gets it in a callback with `&mut GameContext` (`run_then`, `load_then`, `save`, `keys_then`). The game loop never waits for the disk. A store that panics loses only that request.
- `StoredAttachment` (serde, JSON values): a plugin registers a type (`register`), and the storage loads it when a player joins (`PlayerDataLoaded`), and saves it when the player leaves, at each autosave and at shutdown. A value that a plugin makes before the load merges with the stored value (`StoredAttachment::merge`). A player whose load failed, or who left before the load completed, is not saved, so the stored values stay. `load_offline`, `save_offline`, `forget` and `load_all` (for leaderboards) read and write the values of offline players.
- At shutdown, the storage plugin (registered first, so it stops last) writes the values of the online players in one batch and waits until the worker flushes them.
- `scaffolding-minigame` keeps `MinigameStats` for each player and game (played, wins, losses, draws, kills, deaths, and the player name) with no storage code: it only registers the type. With `StoragePlugin`, the stats stay after a restart. A test plays a match, restarts the server with the same store, and finds the same stats.
- The `minigame` example uses `StoragePlugin` (`minigame_storage.db`) and has `/stats [player]` and a `/top` leaderboard. The server made the SQLite file and stopped cleanly with the console `stop`.
- `testing::leave` removes a test player as a disconnect does (with `PlayerLeave`).

### Minigames (21)
- `scaffolding-minigame` (the `minigame` feature): a `Minigame` has arena templates (`ArenaTemplate`, with team spawns, a waiting spawn, a void level, and at most `max_instances` copy-on-write instances), kits and rules (countdown, full countdown, time limit, lives, respawn delay, end delay).
- Queues and matchmaking: a queued player goes to the match that waits and has the most players, or to a new match in a free arena. When all arenas are in use, the player waits and sees its place in the queue.
- Countdowns that stop when players leave and get shorter when the match is full, with a boss bar, titles and sounds. `force_start` and `end_match` for operators and games.
- Typed events: `QueueJoin` (cancellable), `MatchCreate`, `MatchStateChange`, `PlayerJoinMatch`, `PlayerLeaveMatch`, `PlayerEliminate`, `MatchEnd` and `ArenaReset`. Generational `MatchId`s.
- Balanced teams with colors, prefixes and no friendly fire (`ctx.teams`), team spawns, and free-for-all arenas. Team chat (`!` sends to the whole match), spectator chat, and a lobby chat that is apart from the matches.
- A kit menu and a "Leave" item for the players that wait. The players that wait cannot change the world or take damage.
- A death in a match is cancelled: the player loses a life and spectates (`scaffolding-spectator`), then respawns or stays eliminated. The teleporter shows the players that are alive. `spectate` lets lobby players watch a match.
- After a match, the players go back to the lobby (`set_lobby`) and the arena resets for the next match.
- The `minigame` example ("Team Brawl", two arenas, three kits) runs up to six matches at once. With `--auto-queue` and 12 `bot_swarm` bots, three 2v2 matches ran at the same time, ended at the time limit, and reset their arenas. `bot_swarm` bots now follow absolute teleports.

### Lobbies (29)
- `scaffolding-lobby` (the `lobby` feature): `add_lobby` makes an instance a lobby (`Lobby`: spawn, void level, block protection, no damage, no hunger, a locked inventory, the game mode and hotbar items). The plugin has no gameplay of its own: games in a lobby use its events and their own attachments. The players that come in (a join or a transfer) get the hotbar items, and the items go away when they leave (`LobbyEnter`, `LobbyExit`).
- Backend servers (`BackendServer`) with live status: the plugin pings each server with the server list ping on the tokio runtime (each 5 seconds by default) and fires `ServerStatusUpdate`. `set_server_state` lets a plugin set the states from another source.
- A server menu with the icon, description and player count of each server (`open_server_menu`), NPCs that send the player to a server with the live count above the head (`spawn_server_npc`), and holograms with live text (`spawn_server_hologram`, `spawn_hologram`). `connect` fires the cancellable `ServerConnect`, then sends the Transfer packet; offline servers are refused with a message.
- Protected hotbar items (`HotbarItem`: the server menu, a server, the spawn, or `LobbyItemUse`) that players cannot drop, move or swap. A fall below the void level fires the cancellable `LobbyFall`, then returns the player to the spawn.
- Live texts follow their entities by UUID, because the core unloads entities with their chunks and spawns them again with new IDs.
- The `lobby` example runs a lobby and two backends ("Arena" and "Creative") in one process. Its parkour course (`examples/lobby/parkour.rs`: a start, checkpoints in order, a finish, a timer and records) uses only the public API of the plugin: it cancels `LobbyFall` to return a runner to its last checkpoint. With a 26.3 client: the NPC name tags and the menu showed the live counts (3 bots on Creative showed "3 playing"), the menu and an NPC click transferred to Arena, `/hub` transferred back, the server put a moved compass back, and the parkour started on the plate and a fall returned to the start.

### Mob follow-ups (15)
- Wall climbing for mobs wider than one block (spiders climb from the column before the wall).
- Horizontal collisions ignore very small moves (the vanilla `Mth.equal`), so a mob in water does not jump out for no reason.
- Door breaking for a part of the zombies only, from the vanilla regional difficulty (`door_breaker_chance`).
- Zombie villager cures with a golden apple; zombies become drowned in water, and husks become zombies.
- Witches (potion attacks, drinking, magic resistance, loot), drowned (water-only attacks in the day, tridents, `GoToWater`), squid, cod, and salmon.
- Spawning in water with the water mob caps, and despawning of water mobs.
- Player experience in the player data (also the vanilla `XpLevel`, `XpP`, and `XpTotal` tags), sent again on join and after a respawn.
- Fish and squid suffocate on land (300 ticks of air) and fish flop. Squid swim with the vanilla tentacle pulses, stay still when no player is near, and flee from an attacker.
- The drowned swims up and walks to a beach at night (`DrownedSwimUp`, `DrownedGoToBeach`).
- Iron golems (attack monsters, defend villagers, offer flowers, heal with iron ingots, summoned by villagers that see a monster) and snow golems (snowballs, snow trails, melting, shears).
- Villagers with the vanilla schedule: beds, job sites (the profession comes from the job site block), meeting at bells, farmers that harvest crops. Wandering traders that despawn.
- The AI of the other passive and neutral mobs: mooshroom, rabbit, horse, donkey, mule, llama, trader llama, goat, wolf, cat, ocelot, fox, polar bear, panda, turtle, bat, parrot, bee, armadillo, camel, frog, tadpole, axolotl, sniffer and strider. Taming of wolves, cats and parrots, sit and follow, owner defense, and natural spawning in the vanilla biomes (with the ambient and axolotl caps).

- Milestone 15: tropical fish, pufferfish, dolphins and glow squid (`ocean`); cat, wolf, rabbit, frog, fox, parrot, axolotl, goat and other variants with the vanilla biome rules, panda genes (lazy, worried, playful, aggressive, weak, brown) and collar dyes (`variants`); bee nests and hives with block entity storage, pollination, crop growth, honey and angry bees (`bees`); turtle eggs, frogspawn and sniffer eggs that hatch with random ticks (`random_ticks`, `eggs`); vehicle movement, jumps, inventories and dismounts in the core (`game/vehicle.rs`), with horse, donkey, mule, llama and camel taming, saddles, armor, chests and breeding (`horses`); villager trades from the vanilla 26.3 trade data, levels, restocks, gossip, reputation prices, Hero of the Village, golem anger and villager breeding (`trading`, `villager`); pillagers, vindicators, evokers (fangs and vexes), vexes and ravagers (`illagers`); patrols, ominous bottles, Bad Omen, Raid Omen, raid waves with a boss bar and Hero of the Village (`raids`). Ravagers of the late raid waves carry a pillager, an evoker or a vindicator that attacks from its seat (mob riders keep their attack goals in the core), and raid witches heal hurt raiders; explorer map trades search for their structure on a worker thread and give a map with the structure icon and the vanilla biome preview; Select Trade moves the payment from the inventory (`Menu::on_button` in the core); villagers pick up food and farmers wheat (`GameContext::collect_item` in the core). The `mobs` testbed has `/variants`, `/hive`, `/eggs`, `/patrol`, `/raid [wave]`, `/jockey` and `/food`; a vanilla 26.3 client shows the variants, the genes, the banners and the raid bar.

### World generation (16)
- Java seed handling and random sources, checked against vanilla 26.3 vectors.
- `worldgen_reference` testbed: vanilla reference worlds and stage-by-stage reports.
- Seed in `world_gen_settings.dat`, so vanilla opens Scaffolding worlds.
- Overworld, Nether, and End terrain, biomes, caves, carvers, and aquifers.
- All features and structures, with block entities and entities.
- [Nether generation](#nether-generation) matches vanilla across three reference seeds with the same decoration order.
- Worker-thread generation and `/pregen <radius>`.
- A fixed decoration order (`DecorationOrder::Fixed`, the default): each chunk has a phase from 0 to 8 from its X and Z modulo 3, and of two chunks whose areas overlap, the chunk with the lower phase is decorated first. The finished chunks do not depend on the request order, the worker count, or the cache. A chunk is finished when the 5 x 5 chunks around it are decorated, so its postprocessing reads final neighbors. The reference comparison keeps the vanilla request order (`DecorationOrder::Requests`) to replay the recorded order.
- No holes and no tick spikes in sprint flight at view distance 12.

### Custom content (19)
- Custom registries: up to 63 custom biomes, dimension types, chat types, enchantments, variants, trims.
- Resource packs: send, require, status event, optional pack web server.
- Custom items (`CustomItem`) with use events.
- Server brand and server links.
- Clients without the vanilla `minecraft:core` pack get the data of each registry entry. `scaffolding-vanilla` makes the network NBT of the vanilla server from the JSON of the server jar (`RegistryDataPlugin`, `Registries::set_vanilla_data`). The 424 entries are the same as the entries of a vanilla 26.3 server, with the NBT types (`entries_match_a_vanilla_server`, with `SCAFFOLDING_REGISTRY_DUMP`). Without the data, the server refuses these clients with a message. `[network] send_registry_data` sends the data to all clients, to test it with a vanilla client. The [registry_data_client](tools/testbeds/registry_data_client.rs) testbed is a client with no packs.
- Map files and Anvil region files keep custom biomes by name (`Registries::biome_names`), so a biome stays correct when the custom biomes get other IDs. An unknown biome loads as plains with a warning. `InstanceTemplate` map functions take `&Registries`, and `AnvilChunkLoader` gets them with `with_registries` or `set_registries` (`LevelPlugin` does this).

### Permissions (20)
- `has_permission` with wildcards, `TomlPermissions`, `PermissionProvider` trait.
- `scaffolding.*` nodes on all commands; command tree updates with no rejoin.

### Special blocks (23)
- Scheduled block ticks; buttons and pressure plates.
- Door, trapdoor, gate, button, lever, and plate sounds.
- Slabs, hanging signs, cocoa, dripleaf, mushrooms, waterlogging rules.
- `BlockBreakByUpdate` with drops; no ghost blocks.

### Survival progression (26)
- Mining uses the vanilla dig speed for the break and the crack animation: tool speed, Efficiency, Haste, Conduit Power, Mining Fatigue, Aqua Affinity, water and air (`DigSpeed`). A finish packet before 70% of the dig is refused, and one after 70% breaks the block when the dig is done.
- Adventure mode follows `can_break` and `can_place_on` (block IDs, tags, states and block entity data).
- Durability: tools, weapons, armor, bows and crossbows wear out and break, with Unbreaking (`durability`).
- Block loot from the 26.3 loot tables of the jar, with Fortune, Silk Touch, explosion decay and the correct-tool rule (`loot`, `mining`). Mined blocks drop experience.
- The 26.3 recipes of the jar (shaped, shapeless, transmute, cooking, stonecutting and the netherite upgrade). The inventory grid and crafting tables craft. Furnaces, blast furnaces and smokers smelt in saved block ticks with the vanilla fuel, cook times and experience. Stonecutter and smithing table menus (`CraftingPlugin`).
- `persistence_tests` shows that mined, crafted and smelted items survive the player data file and the Anvil chunks, and that a furnace goes on with its smelt after a restart.

### Vehicles and passengers (27)
- The core keeps the movement keys of each client and the boat paddles (`Player::input`), and turns the keys of a rider into a direction (`GameContext::rider_intent`). A vehicle that the client of its rider drives gets no physics step on the server (`GameContext::is_driven`). `GameContext::transfer_vehicle` moves a vehicle with all its passengers to another instance, and they stay on it (`game/vehicle.rs`).
- `VehiclesPlugin` (`vehicles`): boats and rafts (placement on water or blocks, two seats or one in a chest boat, the paddles of the driver, the vanilla float physics with no driver); minecarts on rails (placement, the vanilla rail movement on straight rails, curves and slopes, powered rails, rider push with the movement keys, the fall off the rails); vehicle damage, shake, break and drops; saving with the chunks.
- Saddled pigs and striders that a rider steers with a carrot or warped fungus on a stick, with boosts and the saddle drop (`mobs::riding`).
- A core test shows that two clients get the same vehicle position and passengers while the rider drives and while the server moves the vehicle. See the [vehicles testbed](tools/testbeds/vehicles.rs) for the manual two-client check.

### Block animations (34)
- Container lids, barrels, bells, note blocks, decorated pots, and mining cracks. See the two-client [block_animations testbed](tools/testbeds/block_animations.rs).

### Packet recording and replay (36)
- `network::recording`: the connection task records the PLAY packets of both directions with their times, and a writer thread writes them to a gzip file (`Player::start_recording`). `Recording::read` reads a file again, also a file that a crash cut. The `recording` crate feature (on by default) turns the module on.
- Automatic recordings (`[recording] mode`, `GameContext::recording`): `world` records each player from the join to the quit, `players` records only the listed players, and `chunks` records the players while they are in chunk areas (one file for each visit, only the chunks and block changes of the areas, and the view is sent again at the start).
- `ReplayView` lets only the world of a recording through to another player and shows the recorded player as a player entity. `Player::set_chunk_streaming` turns off the chunk sends of the server, so a plugin can send its own world. See the [replays example](examples/replays.rs).
- The [recording testbed](tools/testbeds/recording.rs) records each session, and the headless [replay_client](tools/testbeds/replay_client.rs) runs a recording again and compares the result (`dump` prints a recording).

### Other
- Entity saving and unloading.
- Daylight cycle and `/time` (`scaffolding-daylight`).
- Map pictures (`scaffolding-pictures`).

# TODO

- Add a reusable headless test client, integration tests, and CI.
- Verify two-client chat, survival breaking, and WorldEdit schematic pasting.
- Finish survival break timing, vanilla block rules, and remaining gameplay modules.
- Improve chunk unloading and light updates.
- Check player knockback and legacy combat with two vanilla clients. Send a new projectile to viewers before it can hit in its first tick.
- Use the biome for rain (no rain in deserts) and the light level for frosted ice melt.
- Give the remaining item components a vanilla NBT form. Add recipes and more menu types.
- Add item tags and component predicates to `/clear`. Let the item argument read the components that have no vanilla NBT form yet.
- Improve kick message delivery during packet floods.
- See [PLAN2.md](PLAN2.md) and [TODO.md](TODO.md) for the extended backlog.

# Nether generation

The Nether generator for 26.3 matches vanilla exactly. `worldgen_reference compare --generator vanilla --dimension the_nether` checks 236 chunks in each of the three reference seeds, and each row is exact: the biome, noise, surface, and carver stages, all block states of the finished chunks, the four heightmaps, the structure tries, starts, boxes, references, and piece blocks, the block entities with their loot tables and spawners, and the structure mobs with their block positions. Any difference fails the comparison. See [FEATURES.md](FEATURES.md) for the stages.

## How the comparison is exact

- **No ticks.** The reference server runs `/tick freeze` before it loads the reference chunks. Lava does not flow, nylium and vines do not change, and the mobs stay where the generation put them. The chunks still generate, and the postprocessing of each chunk still runs.
- **The vanilla decoration order.** The features of neighbor chunks overlap, so the order of the decorations changes the blocks. The reference server runs with one background thread (`-Dmax.bg.threads=1`) and records a JFR event for each generation step of each chunk. `ChunkOrder.java` writes these steps to `chunk_order.txt`, and the comparison checks that no two decorations of near chunks ran at the same time. The candidate decorates the 820 Nether chunks in the same order, with a feature cache that keeps all chunks (a removed chunk is restored with its neighbors decorated again in a fixed order).

## Problems that were difficult to find (fixed)

- **Scheduled fluid ticks.** Springs, the geode cracks, and structure pieces schedule a fluid tick in vanilla. The tick runs only when the level ticks the chunk, so a generated spring is a source that does not flow yet. Scaffolding ran these ticks in the postprocessing, so its springs flowed one block. Only the marked blocks of the terrain and the features get a postprocessing fluid tick.
- **Fast lava.** In the Nether, lava looks 4 blocks for a hole and loses 1 level for each block (`LavaFluid.isFastLava`). The postprocessing used the Overworld lava.
- **Mushroom light.** The postprocessing breaks a mushroom with a block light of 13 or more, unless it stands on a block of `overrides_mushroom_light_requirement`. Only a light source within 2 blocks can give 13, so the check looks only there.
- **Soul sand and mud.** Their collision shape is lower than a full block, but they support other blocks as a full block (`getBlockSupportShape`). Fortress fences connect to soul sand, and mushrooms stand on it. With this fix and the mushroom light, the red mushroom at `-294, 53, 261` of the seed `Scaffolding` (the last unexplained block of the structure pieces) is correct.
- **Biome ties in structure checks.** Vanilla's `RTree` keeps the last biome result of each thread, and that result decides an exact tie between two biomes. One fossil start in the seed `12345` had such a tie. The structure biome check now also keeps the last result of the thread.
- **Fossil terrain adaptation.** Vanilla expands the fossil piece bounds by 24 blocks for `beard_thin`. Without this expansion, the noise near fossils was different.
- **Plant survival.** In vanilla, a full cube block survives on any block, and a mushroom in a dimension with no skylight survives on any solid block. Scaffolding needed these rules to place the same plants as vanilla.
- **Carver mask.** In 26.3, `nether_cave` is a `minecraft:cave` carver with its own configuration. The mask covers Y 1 to 120, skips only the `uncarvable` tag (bedrock), and uses the disabled aquifer: lava below Y 32 and air above it. Only surface rule lava gets marked for postprocessing.
- **Level layout.** The 26.3 level layout keeps the Nether regions in `dimensions/minecraft/the_nether/region`, not in `DIM-1`.

## What remains

- Mobs: villager trades with exploration maps are left out (no structure search for maps), Select Trade does not fill the trade slots, villagers do not pick up items, raiders can hit each other with arrows, raiders do not ride ravagers, and witches in raids do not heal other raiders.

- Crafting has no recipe book, no special recipes (armor dye, banner and book copies, fireworks, map extension, repair, shield and pot decoration), no armor trims and no campfire cooking. Anvils, grindstones, enchanting tables, looms, cartography tables and brewing stands have no menus yet.

- Vanilla decorates in the order of its requests, so a vanilla world is not the same block for block as another vanilla world of the same seed. A Scaffolding server decorates in a fixed order, so all Scaffolding worlds of a seed are the same, but they are not the same block for block as a vanilla world where the features of neighbor chunks overlap.
- The generation does not schedule fluid ticks, so a generated spring flows only after a block next to it changes (`FluidPlugin`).
- The postprocessing has no sky light, so in the Overworld a mushroom does not break in bright light.

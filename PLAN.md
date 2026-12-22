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
- Vanilla `/give` and `/clear` (`VanillaCommandsPlugin`) with item IDs, counts, `*`, and player selectors. `/give` splits stacks, keeps the vanilla limit of 100 stacks, and drops the items that do not fit. `/clear` also clears the cursor, and a max count of 0 only counts the items.
- RCON and query servers (the `rcon` crate feature, off in the config by default). RCON commands run as `CommandSender::Remote` with level 4, and the output goes back to the client. RCON needs a password, binds to localhost by default, blocks an IP address after five wrong passwords, and logs each command. Query (GameSpy 4) shows the MOTD, the players, and the plugins.
- Swim, fly, float, and climb navigation (ladders, vines, and spider walls) with fluid and climbing physics, the core `Float` and `CloseDoors` goals, and a cancellable `MobTargetChange` event.
- NPC name tags through teams (prefix, suffix, hidden) and text displays, checked with a vanilla client in the AI testbed.
- Scale (milestone 22): 300 headless bots in 10 instances keep 20 TPS with a mean tick of 7 to 9 ms. `/timings` (the `timings` feature) shows the time of each system, listener, task, command, packet type, and entity type, and writes a Paper-style HTML report with the network numbers, with an optional web server (`[timings] port`) that has the report viewer and an HTTP API (`/api`). Packet batching, and the compression level (`[network]`). The chunk worker queues follow the job time, so cheap chunks arrive about six times faster. See [PERFORMANCE.md](PERFORMANCE.md).
- World borders (`instance::border`): one border for each instance, with the vanilla 26.3 rules. The size moves in game ticks, entities with physics collide with the border, and players cannot change blocks or click entities outside it. `scaffolding-vanilla` adds `/worldborder`, the border damage (`SurvivalPlugin::border_damage`), mob spawning only inside the border, and the vanilla `world_border.dat` file of each dimension.
- World persistence (milestone 25): Anvil chunks keep their block entities, the four vanilla heightmaps, the calculated light (`isLightOn`), the scheduled block ticks (`block_ticks`) and the entities. Items keep the vanilla form of more components (enchantments, containers, bundles, dyed color, rarity, repair cost), and the other components in a protocol form. Schematics keep block entities and entities. A reset of a saving instance replaces its saved chunks and ignores loads and saves that started before it (`GameContext::reset_instance` also removes the entities and the block ticks). Players keep their effects, exhaustion, abilities (flight) and ender chest items. Chests, barrels, shulker boxes, dispensers, droppers, hoppers and ender chests open and keep their items (`blocks::container`). The `persistence` testbed and `persistence_tests` show a restart and an arena reset.
- Husks, strays, villagers, and zombie villagers; random mob equipment; zombie door breaking in hard difficulty; villager infection; lightning and charged creepers with head drops; experience orbs and player levels; and explosion block drops.

## Completed milestones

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

### World generation (16)
- Java seed handling and random sources, checked against vanilla 26.3 vectors.
- `worldgen_reference` testbed: vanilla reference worlds and stage-by-stage reports.
- Seed in `world_gen_settings.dat`, so vanilla opens Scaffolding worlds.
- Overworld, Nether, and End terrain, biomes, caves, carvers, and aquifers.
- All features and structures, with block entities and entities.
- Worker-thread generation and `/pregen <radius>`.
- No holes and no tick spikes in sprint flight at view distance 12.

### Custom content (19)
- Custom registries: biomes, dimension types, chat types, enchantments, variants, trims.
- Resource packs: send, require, status event, optional pack web server.
- Custom items (`CustomItem`) with use events.
- Server brand and server links.

### Permissions (20)
- `has_permission` with wildcards, `TomlPermissions`, `PermissionProvider` trait.
- `scaffolding.*` nodes on all commands; command tree updates with no rejoin.

### Special blocks (23)
- Scheduled block ticks; buttons and pressure plates.
- Door, trapdoor, gate, button, lever, and plate sounds.
- Slabs, hanging signs, cocoa, dripleaf, mushrooms, waterlogging rules.
- `BlockBreakByUpdate` with drops; no ghost blocks.

### Other
- Entity saving and unloading.
- Daylight cycle and `/time` (`scaffolding-daylight`).
- Map pictures (`scaffolding-pictures`).

# TODO

- Add a reusable headless test client, integration tests, and CI.
- Verify two-client chat, survival breaking, and WorldEdit schematic pasting.
- Finish survival break timing, vanilla block rules, and remaining gameplay modules.
- Improve chunk unloading and light updates.
- Add vehicle controls and passenger movement.
- Check player knockback and legacy combat with two vanilla clients. Send a new projectile to viewers before it can hit in its first tick.
- Use the biome for rain (no rain in deserts) and the light level for frosted ice melt.
- Give the remaining item components a vanilla NBT form. Add recipes and more menu types.
- Add item components (`diamond[...]`) to `/give`, and item tags and component predicates to `/clear`.
- Improve kick message delivery during packet floods.
- See [PLAN2.md](PLAN2.md) and [TODO.md](TODO.md) for the extended backlog.

# Nether generation differences

The Nether generator for 26.3 matches vanilla exactly in the biome, noise, surface, and carver stages, the four heightmaps, the structure tries, starts, boxes, and references, and the block entity types, loot tables, and spawners. The finished chunks are not identical to the saved vanilla chunks. `worldgen_reference compare --generator vanilla --dimension the_nether` explains 99.7% (`12345`), 97.7% (`-8712331004995642117`), and 99.6% (`1808671882`) of the different blocks, and it fails below 97%. See [FEATURES.md](FEATURES.md) steps 4 to 6 for the full data.

## Differences that remain

- **Decoration order.** Most differences come from this cause. The features of a chunk can extend into its neighbors, and each feature reads the blocks that the features before it placed. `count_on_every_layer` counts floors from the top, so the hat of a huge fungus from a neighbor chunk moves the fungi below it. The result thus depends on the order in which chunks are decorated.
  - Why it is difficult: the reference server decorates on many threads, and it also decorates three rings of chunks around each area for light. Thus its order is not known and is not repeatable. The testbed tries other orders (shuffles, sweeps, and request orders) and accepts a block if one order gives the vanilla block. These orders cannot cover all the orders that vanilla can use, so some fungi stay in other positions. The generator is not incorrect here. With the reverse order, the Scaffolding generator itself changes 133 blocks in 28 of 64 chunks.
- **Vanilla ticks after generation.** The reference server ticks the chunks before they are saved. Lava from springs and lakes flows, covered nylium turns into netherrack, and vines grow. The comparison explains these blocks. It does not simulate the ticks.
- **Mob positions.** The structure mobs (piglins, brutes, hoglins) move during the ticks on the reference server, so their positions do not match. The counts match over each bastion box, but the bridge bastion has one more piglin than vanilla.
- **One red mushroom.** At `-294, 53, 261` in the seed `Scaffolding`, Scaffolding places a red mushroom in a structure piece and vanilla does not. This is the only unexplained block in the structure pieces (1 of 72). The cause is not known. It can be a decoration order effect that the tested orders do not reproduce, or a survival check difference.

## Problems that were difficult to find (fixed)

- **Biome ties in structure checks.** Vanilla's `RTree` keeps the last biome result of each thread, and that result decides an exact tie between two biomes. One fossil start in the seed `12345` had such a tie. The structure biome check now also keeps the last result of the thread.
- **Fossil terrain adaptation.** Vanilla expands the fossil piece bounds by 24 blocks for `beard_thin`. Without this expansion, the noise near fossils was different.
- **Plant survival.** In vanilla, a full cube block survives on any block, and a mushroom in a dimension with no skylight survives on any solid block. Scaffolding needed these rules to place the same plants as vanilla.
- **Carver mask.** In 26.3, `nether_cave` is a `minecraft:cave` carver with its own configuration. The mask covers Y 1 to 120, skips only the `uncarvable` tag (bedrock), and uses the disabled aquifer: lava below Y 32 and air above it. Only surface rule lava gets marked for postprocessing.
- **Level layout.** The 26.3 level layout keeps the Nether regions in `dimensions/minecraft/the_nether/region`, not in `DIM-1`.

## Ideas to close the gaps

- Run the reference server without ticks (for example, with `randomTickSpeed 0` and no mob AI) to remove the tick differences.
- Record the chunk decoration order on the reference server and use it in the testbed.
- Trace the red mushroom with `FeatureDump.java` on the chunks around `-294, 53, 261`.

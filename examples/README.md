# Scaffolding examples

These small servers introduce Scaffolding's public API. Start with [hello_world.rs](hello_world.rs) for the server and plugin setup.

Run from the workspace root and connect with a supported Minecraft Java Edition client to the address in `scaffolding.toml` (localhost port 25565 by default).

```sh
cargo run --example hello_world
```

The `vanilla`, `world_generation`, `server_plugins` and `wild` examples use optional crate features. Run them with `--features full`:

```sh
cargo run --release --features full --example vanilla
```

| Example | What it demonstrates |
| --- | --- |
| [hello_world](hello_world.rs) | Start a server with a flat world and welcome players. |
| [events](events.rs) | Filter and cancel events, set listener priorities, store player data, and schedule a welcome message. |
| [commands](commands.rs) | Register commands with typed arguments, suggestions, errors, and clickable chat text. |
| [instances](instances.rs) | Move between a lobby, an arena, and the End, and inspect the current world with `/where`. |
| [blocks](blocks.rs) | Set blocks, protect an area, orient placed logs, and inspect chunk streaming with `/chunks`. |
| [vanilla](vanilla.rs) | Open a vanilla-style world with persistent data and vanilla commands. Operators can use `/pregen <radius>` to persist a square of chunks. |
| [server_plugins](server_plugins.rs) | Add administration commands and player and NPC skins. |
| [world_generation](world_generation.rs) | Explore the vanilla Overworld (terrain, caves, ores, snow and ice, and the world spawn), a flat Nether, and the End with its features from one world seed. |
| [worldedit](worldedit.rs) | Build in a flat creative world with the WorldEdit commands: wand selections, `//set`, `//undo`, clipboards, schematics, shapes and brushes. |
| [wild](wild.rs) | Try features that vanilla does not have in a superflat world, such as `/picture` for maps with custom images and images from URLs. |
| [player_ui](player_ui.rs) | Show a sidebar, a boss bar countdown, titles, the tab list, teams, sounds, particles, holograms and a dialog form. |
| [replays](replays.rs) | Record a player's packets in an arena with `/record`, then watch the recording again in spectator mode with `/replay <name> [speed]`. |
| [minigame](minigame.rs) | Play "Team Brawl" with `/play`: queues, matchmaking, countdowns, Red and Blue teams with team chat, kit menus, spectators after death, and arenas that reset. Up to six matches run at once. Player stats stay after a restart in a SQLite file (`/stats`, `/top`). |
| [lobby](lobby/main.rs) | Run a lobby and two backend servers in one process: a server menu and NPCs with live player counts, Transfer packets to the backends and back, protected hotbar items, holograms, and a parkour course with a timer that the example makes with the events of the lobby plugin. |
| [custom_content](custom_content.rs) | Add a custom biome with a pink sky, save it in a map file by its name, a custom item with its own model from a required resource pack that the server hosts, server links and a server brand. `RegistryDataPlugin` lets clients without the vanilla `minecraft:core` pack join. |

See the [testbeds](../tools/testbeds/README.md) for manual scenarios and headless clients.

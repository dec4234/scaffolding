# Scaffolding

Scaffolding is a Rust library for building custom Minecraft Java Edition servers, such as minigames and lobbies. Sandstone handles the protocol, packets, encryption, and login. Scaffolding targets one Minecraft version at a time.

## Workspace

- The root package `scaffolding` is the facade crate. It re-exports `scaffolding-core` and each bundled plugin crate as a module behind a crate feature (`debug`, `admin`, `online`, `skins`, `daylight`, `pictures`, `spectator`, `minigame`, `lobby`, `storage`, `bots`, `worldedit`, `vanilla`). The `full` feature turns on all features.
- `crates/scaffolding-core` is the server engine. Keep it free of optional gameplay. Put engine options (`velocity`, `timings`, `rcon`, `recording`, `multiversion`, `images`, `pack-server`, `testing`) behind its features. `multiversion` lets clients of older versions (26.2, 26.1, 1.21.11) join: sandstone translates their packets in the connection task, so the game loop uses only the latest version.
- `crates/` also holds the bundled plugin crates. Each one uses only the public API of `scaffolding-core`:
  - `scaffolding-vanilla`: vanilla mechanics, Anvil storage, and the vanilla commands (with bans, operators and the whitelist), with the features `world-generation`, `mobs`, `blocks`, `pvp` and `vehicles`.
  - `scaffolding-admin`, `scaffolding-online`, `scaffolding-skins`: operator commands that vanilla does not have, online authentication, and skin support.
  - `scaffolding-daylight`: the daylight cycle, with a day length and a night length that you set.
  - `scaffolding-pictures`: `/picture`, maps with custom images, walls of maps, live maps and images from URLs.
  - `scaffolding-debug`: the debug scoreboard.
  - `scaffolding-spectator`: minigame spectators that fly in adventure mode, that players do not see, and that use hotbar control items (teleporter, settings, return to lobby).
  - `scaffolding-minigame`: arena templates, queues, matchmaking, countdowns, match state events, teams, kits, spectators after death, and player stats. It uses `scaffolding-spectator` and `scaffolding-storage`.
  - `scaffolding-storage`: plugin storage. A key-value store (SQLite by default, with the `sqlite` feature) on a worker thread that returns results to the game loop, and player attachments (`StoredAttachment`) that load on join and save on quit.
  - `scaffolding-bots`: bots that are real players on in-process local connections (`GameContext::connect_local`). A vanilla-like client body, perception with reaction time, utility behaviors (fight, eat, flee, orders, wander), human-like PvP, orders and the `/bot` command. With its `minigame` feature, `MinigameBots` fills waiting matches.
  - `scaffolding-worldedit`: in-game world editing with the commands of the WorldEdit plugin: cuboid selections and wands, patterns and masks, undo and redo, clipboards with turns and flips, Sponge schematic files, brushes, and the generation, utility and navigation commands.
  - `scaffolding-lobby`: lobbies with server menus, NPC transfers, protected hotbar items, live player counts of backend servers on holograms and NPCs, block and damage protection, and void returns. It has no gameplay of its own; the `lobby` example adds a parkour course with its events.
- `examples/` are the examples of the root package and demonstrate the public API. Examples that need optional features list them in `required-features`.
- `tools/example-tools` has `ExampleTools`. `tools/testbeds/` contains manual test servers and clients.
- Add a new optional part as a crate feature, or as a new crate in `crates/` with a matching feature in the root `Cargo.toml`.

## Development

- Always register `ExampleTools` on every server built by an example or testbed. It includes `DebugScoreboardPlugin`. Headless client testbeds connect to a separate server.
- All commands and featues should have an attached permission. Use `Permission::new("scaffolding.example")` for example commands and features.
- Keep game state on the game loop. Connection tasks exchange packets with it through channels.
- Keep the public API centered on Rust types, typed events, and attachments. Use generational IDs to refer to players, entities, and instances across ticks.
- Use the public API for normal plugin work and reserve raw packet hooks for protocol-level work.
- The workspace currently patches Sandstone to `../ironcraft/sandstone`. Run `cargo test --workspace` with that checkout available.
- To measure the performance of a running server, set `[timings] port` and use the timings HTTP API: `curl -X POST http://127.0.0.1:<port>/api/reset`, then `curl http://127.0.0.1:<port>/api/summary` or `/api/report` (JSON). See [PERFORMANCE.md](PERFORMANCE.md).
- See [PLAN.md](PLAN.md) for progress and remaining work.

## Coding Guidelines
- Only use LF line endings
- New functions must handle errors without panicking. Tests and example file main functions may panic.

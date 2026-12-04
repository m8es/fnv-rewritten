# Content sets

Each `.cset` file names a mod the engine loads as part of the game, without a mod list
(format: `crates/fnv-install/src/content.rs`; design: `docs/mods.md`, "Built-in content").
The mods themselves are never in this repository: the engine finds the player's own downloads
in the Data folder, in a Mod Organizer 2 instance (enabled or not), or in `content/<id>/`.

# Workshop mode (settlement building)

Status: goal stated by the owner on 2026-12-03; design sketch. Built after the base game plays end to
end.

The owner's goal: **a workshop mode like Fallout 4's, at some locations**: stand in a settlement, open
a build menu, and place, move, rotate, scrap and store objects in the world, with the result saved.

## What it is in this engine

A new, optional engine feature. The original game has nothing like it, so unlike everything else in
the project there is no behaviour to match; the reference is how Fallout 4's mode *plays*. It is an
original implementation: nothing from Fallout 4 (code, assets, data) is used or needed.

Rules it has to respect, given the other goals:

- **Vanilla stays vanilla.** With no workshop location defined, or the feature off, the game behaves
  exactly as the original. Quests and scripts never see a difference they did not ask for.
- **Mods define it; the engine provides it.** Workshop locations and build catalogues are data in
  ordinary plugins, so they are made and edited with the tools the community has (docs/mods.md):
  - a *workshop location* is a workbench reference plus a build area (a marker with bounds, or
    linked cells), and optionally an owner faction and a quest stage that unlocks it;
  - a *build catalogue* is a set of form lists (categories) of placeable base objects, each with a
    recipe (the game's own `RCPE` records: components in, object out) and placement rules
    (snap points, needs ground / wall / floor, allowed indoors or outdoors);
  - everything else comes from records that already exist (statics, furniture, containers, lights,
    activators, doors, turrets as creatures or NPCs).
- **Scripts can drive it.** FNVSE64 commands and events (enter/leave build mode, object placed,
  moved, scrapped, stored; query what a settlement contains), so mods build settlers, defence,
  happiness or anything else on top without the engine hard-coding Fallout 4's simulation.
- **Saved like any other change.** Placed, moved and scrapped references are run-time references and
  changes to placed ones, stored in the save, valid across load order changes the way the original's
  changes are.

## What it needs from the engine

| Need | Comes from |
|---|---|
| Creating, moving and deleting references at run time | `fnv-game` (PlaceAtMe, MoveTo, Disable/MarkForDelete: partly done) |
| Dynamic objects in the renderer without rebuilding a cell | the GPU-driven path's scene-wide buffers (render track) |
| Collision and placement tests (ray casts, overlap, snapping) | the physics work (P5) |
| Navmesh updated around placed objects so NPCs path correctly | AI/pathfinding work: dynamic obstacles first, local navmesh rebuild later |
| Build menu, placement preview (ghost object, valid/invalid tint) | the menu system (P6) plus a preview material |
| Recipes, component counts, scrapping yields | inventories and `RCPE` records |
| Save format for run-time references | the save system |

## Open questions for the owner

- Which locations? (For example Goodsprings, Novac, the Lucky 38 suite, player homes; or any place a
  mod marks.)
- How much of Fallout 4's settlement simulation is wanted beyond building: settlers and assignments,
  resources (food, water, power, defence, beds, happiness), supply lines, attacks? The plan above
  makes building the engine feature and leaves simulation to plugins and scripts.
- The build catalogue: New Vegas assets only at first, or should it be ready for asset packs made
  for this?

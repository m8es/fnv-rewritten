# Physics

How things move by physics in the engine. The game's own physics (Havok: `bhk*` blocks in meshes,
ragdolls, thrown objects, collision with the world) is matched later and has its own section when
that work starts. This document starts with skinned-mesh physics, which the owner asked for first.

## Skinned mesh physics (SMP): cloth, hair and dangling parts

The owner uses **New Vegas Skinned Mesh Physics** (Nexus 100482), an xNVSE plugin that brings
Skyrim's HDT-SMP / FSMP framework to New Vegas: outfits, hair and accessories whose bones swing,
sway in the wind and collide with the body. Its DLL is 32-bit code for the original executable and
cannot run in this engine, so the engine implements the framework itself (see "The honest limits"
in `mods.md`). The rule is the same as for every mod: **the files mod authors make for it work
unchanged** and stay editable with their tools (the framework's own SMP tool, NifSkope, the FSMP
validator).

### What mods ship, and how the engine reads it

- **A mesh opts in** with an `NiStringExtraData` named `HDT Skinned Mesh Physics Object` on its root
  node; its string is the path of the physics XML. The path is looked up through the virtual file
  system (loose files and archives, mod manager layering), relative to the Data folder, and, as the
  original resolves it, relative to the game folder.
- **Without that note**, a fallback list (`defaultBBPs.xml`: `<map shape="…" file="…"/>`, with
  `<remap>`) maps shape names to XML files.
- **The physics XML** has one `<system>` root. It is read top to bottom: `*-default` blocks
  (`bone-default`, `per-vertex-shape-default`, `per-triangle-shape-default`,
  `generic-constraint-default`, `stiffspring-constraint-default`, `conetwist-constraint-default`) set
  the values for what follows; named defaults are chosen with `template` and chained with
  `extends`; `pattern` / `repeat` macros expand to more elements. Then:
  - `<bone name>`: a rigid body on the skeleton node of that name (case-sensitive): mass (0 or unset
    means it only follows the animation), inertia, damping, friction, restitution, gravity and wind
    factors, centre of mass, collision margin.
  - `<per-vertex-shape name>` / `<per-triangle-shape name>`: collision shapes built from the named
    skinned shape of the mesh (a sphere per vertex, or a prism per triangle, moving with the bones
    that skin it), with margin, penetration, tags and who they may collide with
    (`can-collide-with-tag`, `no-collide-with-tag`, `…-bone`).
  - Constraints between two bodies (`bodyA`, `bodyB`): generic 6-degree-of-freedom springs with
    limits, stiffness, damping, equilibrium and motors; stiff springs; cone-twist joints; their
    frames (`frameInA`, `frameInB`, `frameInLerp`); `constraint-group`s.
  - Numbers accept a comma as the decimal mark; vectors are written as `x`, `y`, `z` attributes.
- **Bones a mesh brings that the skeleton lacks** (a cape's own bones) are added to that
  character's skeleton for as long as the item is worn, as the original merges them.
- **Settings** come from the plugin's own `nvse\Plugins\NVSMPPhysics.ini` when it is installed, so a
  player's tuning carries over: on/off, collision distance and most actors with collision, physics
  steps per second (minimum 100), most sub-steps per frame, solver iterations, gravity scale, reset on
  fast turns, wind on/off and strength (from the weather, as grass and trees get it), wind in
  interiors, ground collision, jitter filtering. The engine's settings panel shows the same values.

### Where it applies

Everything the plugin covers: characters' worn items, hair and face parts; placed objects whose
mesh opts in (they react to actors); the first-person view model (weapon charms); colliders that
can strike each other and play sounds. And, where the original game has none of this, nothing
changes: a mesh without SMP data is drawn exactly as before.

### How it runs in the engine

Each frame, after a character's animation is sampled (`fnv_world::actor::pose_at`) and before it is
skinned on the GPU, its physics bodies are stepped at a fixed rate (the plugin's minimum 100 steps a
second, at most the set number of sub-steps per frame, the rest dropped as the plugin does), with
kinematic bodies following the animated bones; the dynamic bones' results replace their animated
transforms in the palette. A character that teleports, or turns faster than the reset angle, starts
its physics again from the animated pose. Simulation runs on worker threads, one island per
character, with collision between characters only for the nearest few (the plugin's limits), and is
budgeted like every other per-frame system (a benchmark and a regression gate).

The solver is the engine's own (`fnv_physics::sim`): extended position-based dynamics for rigid
bodies (Müller et al., 2020), stable at any of the plugin's step rates, with the constraint types
the format names expressed in its units (Bullet's: kilograms, metres, newtons per metre), and
checked against the original plugin's behaviour on the same assets. Game units convert to metres
with the framework's scale (to be confirmed against the plugin: FSMP uses about 1/70). No code is taken from the plugin or from FSMP (GPL); the
format is followed from its published schema and guide.

### Steps

1. Read the format: a small XML reader (no panics, fuzzed) and the `<system>` model with defaults,
   templates, `extends` and macros; the NIF note; the INI. Tested against synthetic files, and, on the
   owner's PC, against every SMP XML in the load order.
2. Bodies and constraints from a character's skeleton and worn meshes; skeleton merging.
3. The solver: integration, generic 6DOF springs and limits, stiff springs, cone-twist; fixed steps.
4. Collisions: per-vertex and per-triangle shapes, tags and filters, the ground.
5. Wind from the weather; resets; distance limits; worker threads; benchmark.
6. Placed objects, first person, colliders with sounds; settings panel.

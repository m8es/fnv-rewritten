# Status

Current phase: **P1, data layer**. 🏁 marks milestones the owner tests on their PC.

## Owner's targets

4K textures, realistic lighting and shadows, hundreds of NPCs in one area, no LOD pop-in, no loading
screens (seamless interiors; only DLC travel may load) with quests intact, stable 60 fps minimum; optimised, stable, quality, organised (stated 2026-12-03; acceptance scenes in docs/rendering.md).
Target machine: the owner's PC (RTX 5090, 32 GB VRAM); other hardware later.
Mods: any Nexus mod installs and works unmodified and stays editable with community tools (docs/mods.md).
Tale of Two Wastelands integrated; The Frontier, Fallout: New California and similar overhauls on top
without issue (docs/mods.md).
Workshop mode: Fallout 4-style building at some locations, as an optional engine feature (docs/workshop.md).
DLSS 5 with an in-game tuning panel (docs/rendering.md).
Where the engine stands against them: the renderer draws cells with per-material pipelines and has no
streaming, shadows, skinning or LOD yet, so none of the targets is met; the render track below is ordered
to reach them.

### Render track (towards the targets)

- [x] Benchmark flight: `meshview --bench FRAMES [--to X Y Z]` times offscreen frames along a camera path
      (each waited for on the GPU) and reports mean/p50/p95/p99/max and whether 60 fps is met.
- [x] First numbers from the owner's GPU (RTX 5090, Vulkan, `Benchmark.bat` next to the tools): Goodsprings
      flight at 1920x1080, 2.46 M triangles in the scene, 0.80 M in view: mean 0.86 ms, p99 1.21, max 1.68
      per frame (CPU share 0.49 ms); 49 cells streamed in 336 ms; doors crossed with the other side loaded,
      first frame after 3-4 ms.
- [x] In-window timing overlay (CPU and GPU time per pass); on-screen text for prompts (the door prompt is
      only in the window title, which the owner did not notice). Done: on-screen text
      (`fnv_render::text`, the engine's own 5x7 font, whole-number scale by window height, shadowed),
      the viewer shows the prompt (door, loading, streaming, scripts) and frame times top left; F1
      hides it. GPU time per pass (`fnv_render::timing`: timestamp queries between marks, read
      three frames late without waiting; scene, resolve, text) is shown under the frame times where
      the device has timestamp queries; CPU time per system (stream, scripts, world: doors and
      visibility, actors: animation and physics, draw), medians over the last 240 frames, on the
      line above. The frame time now runs from the start of the world's update, not just drawing.
- [x] Put the MO2 entries back (MO2 rewrote its settings on exit and dropped them; edit with MO2 closed):
      "FNV Rewritten - Goodsprings / Prospector Saloon / Benchmark" run `meshview.exe` from
      `tools\fnv-rewritten` inside MO2's virtual Data folder (nightly c46ae97 installed there).
- [x] Frustum culling per instance on the CPU: each mesh's instances in view are packed to the front of
      its instance buffer every frame (no per-frame allocation); meshes with nothing in view cost no draw.
- [x] GPU-driven drawing, step 1: one vertex, index, material and instance buffer per model, textures in
      one binding array, one indirect command per batch, one multi-draw per run of batches sharing a
      pipeline. Picture identical to the per-draw path (kept as fallback and tested against it).
      Goodsprings flight on lavapipe: CPU time per frame 13.1 ms -> 0.87 ms.
- [x] Loading split in two: `fnv_render::prepare` (packing meshes, reading texture files; no GPU, runs on
      any thread) and `Renderer::upload`. The viewer prepares on its loader thread, so the window's thread
      no longer reads texture files.
- [x] `Renderer::draw_scene`: several models drawn in one pass as one scene (all opaque, then all
      blended), identical to drawing them as a single model. This is what lets each cell be its own model.
- [x] `fnv-stream`: a `Streamer` keeps the cells within a radius of the camera loaded. Loads run on the
      job system (nearer cells first), finished cells upload nearest-first under a per-frame byte budget,
      far cells are dropped and their loads cancelled, with a one-cell margin against border flapping.
      A frame never waits. Tested on a synthetic world.
- [x] Real cell loader (`fnv_stream::exterior::ExteriorWorld`: records, terrain, meshes shared through a
      thread-safe cache, texture files) and the viewer on it: `meshview --exterior` streams around the fly
      camera; `--bench --streaming` loads cells during the flight and reports cells, MB and the busiest
      frame. Draw order is now opaque -> terrain layers -> other blended over all models, so a cell's
      terrain layers never cover a neighbour's see-through objects.
- [x] Shared textures: a renderer-wide pool keeps each texture file on the GPU once (by path,
      reference-counted, freed with its last model) with a fixed place in one scene texture array bound
      once per frame; a cell model binds only its material buffer. Goodsprings flight, 49 cell models,
      lavapipe: CPU per frame 30.8 ms -> 1.9 ms (per-draw path 6.5 ms); picture unchanged.
- [x] Loading threads skip texture files the renderer already holds (`prepare_sharing` +
      `Renderer::texture_index`); a skipped texture is pinned in the pool until the upload, so it cannot
      be freed in between. Goodsprings flight: 883.6 MB -> 327.7 MB streamed, settle 0.89 s -> 0.64 s.
- [ ] Texture loading, next: cells loading at the same moment still each read a file none has uploaded
      yet (share in-flight reads); mip streaming for 4K sets.
- [x] Cell cache with a memory budget: loaded cells left behind stay on the GPU (not drawn) while all
      loaded cells fit `Streamer::set_memory_budget`; over it the farthest are freed first, never a drawn
      one. Turning back to a cached cell loads nothing. The viewer uses 4 GB.
- [x] Doors for the no-loading-screens goal, step 1: `Placed::teleport` (`XTEL`), and `CellIndex` lists
      teleport doors by space (worldspace or interior) with `destinations_near(space, position, radius)`.
- [x] Doors, step 2: `fnv_stream::portals::Portals` keeps the interiors behind doors within reach of
      the traveller loaded (on the GPU, not drawn), with the streamer's rules (now one generic set in
      `fnv_stream::set`: job priorities, upload byte budget, cache with memory budget).
      `fnv_stream::world::GameWorld` (was `ExteriorWorld`) loads interiors as well as exterior cells.
- [x] Doors, step 3a: `fnv_stream::travel::Travel` holds one traveller's space, cells, interiors and the
      cells behind a door into another worldspace; `crossing` finds a usable door and says whether its
      other side is loaded, `cross` switches the drawn space without loading. Tested both ways on a
      synthetic world. (Doors within one worldspace are not loaded ahead yet.)
- [x] Doors, step 3b: the viewer travels. In fly mode, near a door the title shows it and Enter goes
      through with no load (camera to the arrival point, interior lit by its `XCLL`); the log records the
      first frame after the door. `--enter-door` does the same for `--png`. On the cloud machine's partial
      data: the Goodsprings door's interior was ready before the crossing.
- [x] Interior lighting templates: `LightingTemplate` (`LGTM`), a cell's inherit flags (`LNAM`) and
      `fnv_world::sky::interior_lighting`, used by the viewer for interiors. Real data: every interior
      has lighting of its own; 348 take parts of it from a template, which changes the result for 318.
- [ ] Doors, next: needs the owner's eyes on the PC (full data) for the look inside; doors within one worldspace loaded ahead; the cells of the
      worldspace left behind are freed only by the memory budget while inside; activation by the game's
      own door logic once activation scripts run (locks, `OnActivate` blocks).
- [ ] Streaming, later: interiors behind nearby
      teleport doors pre-loaded (the no-loading-screens goal); split uploads of one large cell across
      frames; reuse per-frame lists in the streamer; blended objects sorted back to front across cells
      (the 90 pixels in which the streamed Goodsprings picture differs from the single-model one are
      Joshua tree leaves whose order between cells changed; neither order is sorted).
- [x] HDR scene target: the scene is drawn in a 16-bit float target and a resolve pass
      (`fnv_render::resolve`) writes it to the picture; `Target` carries its size. Goodsprings picture:
      colours within 3/255 of before (rounding between blended layers), alpha now always opaque; frame
      time unchanged on lavapipe (442 ms vs 439 ms at 1280x720).
- [x] Motion vectors: the frame uniforms carry the previous view-projection and a jitter slot; solid
      surfaces write screen-space motion to an `Rg16Float` target beside the colour
      (`Renderer::read_motion`, `reset_history` for scene changes). Tested against projected camera
      movement on both drawing paths.
- [x] G-buffer: solid surfaces also write their world normal and their unlit colour
      (`fnv_render::Extra`, `Renderer::extra_to_rgba`); `meshview --show motion|normals|albedo` saves a
      target as a picture. Looked at for Goodsprings: normals follow the terrain and buildings, motion
      grows towards the camera as parallax should.
- [x] Background motion: pixels nothing solid covers get the motion of something infinitely far away
      (a last full-screen draw at the far depth), so every pixel has motion.
- [x] Camera jitter (`Renderer::set_jitter`, off by default; Halton 2/3 over 16 frames): frames are
      shifted by fractions of a pixel, motion vectors leave the shift out.
- [x] Lights, step 1: `fnv_records::Light` (`LIGH`: radius, colour, flags, falloff exponent, FOV, fade).
      Real data: 731 light records in the game and DLC, none of them a spot light.
- [x] Lights, step 2: `fnv_world::scene::cell_lights` (the lights of a cell that are on, in linear
      colour). Real data: 24 in the Prospector Saloon, 10,014 over all interiors.
- [x] Lights, step 3: point lights in the renderer (`PointLight`, the 64 nearest the camera per frame in
      a uniform buffer, added to lit surfaces) and each cell's lights carried by its model, so streamed
      cells and interiors behind doors bring their lamps. Tested on both paths. Cost on lavapipe at
      1280x720: frame 422 ms -> 581 ms, because every pixel loops over every light: clustering is next.
- [x] Lights, step 4: screen tiles (`fnv_render::lights`, 16 x 9): each tile has a bit mask of the
      lights whose reach can touch it, worked out on the CPU, and a pixel only evaluates those. Same
      picture; lavapipe frame 581 ms -> 477 ms (422 ms without any lights).
- [x] Light attenuation settled from the game's own compiled shaders (one shader package staged from the
      owner's PC and disassembled outside the repository): per point light, `1 - saturate(|L / radius|^2)`
      times `saturate(N . L)` times the light's colour, which is what the renderer already did. The
      lighting shaders of that package take one directional light and up to three point lights per
      surface, and do not read the record's falloff exponent.
- [ ] Lights, next: flicker and pulse; how the original picks the few lights each object gets (it is
      limited to three point lights per surface in the shaders read; we light with every light in
      reach, which can be brighter where many overlap: an optional faithful cap); depth slices for the
      tiles (clusters) and more than 64 lights a frame; whether exterior lamps follow the time of day;
      specular from point lights; then shadows.
- [ ] **Check the whole lit path against the game's shaders.** The compiled shader packages
      (`Data\Shaders\*.sdp` on the owner's PC; one is staged in the cloud at
      `/mnt/user-data/uploads/Data/Shaders/`, never to be committed) name every input and can be read
      with a small DirectX 9 bytecode reader (kept outside the repository). Settled: how ambient, sun and
      vertex colour combine (same as ours), fog (power curve, done), sun specular (done). Next: the
      HDR/tone-map and bloom shaders for the resolve pass; point-light specular (the attenuation-map
      passes have it, the per-pixel point-light passes do not); hair, skin and parallax variants later.
- [ ] Render groundwork for DLSS and effects, next: actually jittering the projection;
      the game's image-space settings (`IMGS`/`IMAD`) in the resolve pass; per-object motion once
      things move (animation, physics); a debug view of the extra targets in the viewer.
- [ ] GPU-driven drawing, next: culling in a compute pass (frustum + Hi-Z occlusion) writing the commands
      on the GPU; one scene-wide set of buffers so cells stream in and out without rebuilding. (Terrain
      batches are no longer a CPU cost on this path: a batch is a 20-byte command. A splat shader would
      cut GPU overdraw of blended layers and waits for a measurement on the owner's GPU.)
- [ ] Content sets (owner asked; docs/mods.md "Built-in content"): New California, The Frontier, Dry
      Wells and Long 15 load as part of the game without a mod list, from the player's own
      downloads (never shipped). Done: the content-set format and loader
      (`fnv_install::content`, `.cset` files in `content/`: plugins in order, archives, optional
      files, expected sizes, `requires`/`after`), found in the Data folder, MO2 mods (enabled or
      not) or `content/<id>/`; active sets join the load order and the Data folder's layers;
      `fnvtool sets`, `--content`, `--no-set`; sets shipped for the four mods, all four found
      complete on the owner's install; each set plugin's masters are read from its header alone
      (`Plugin::read_header`) and a set whose masters would not load stays off. Sets name the extender DLLs
      their mods bring (`extender =`; The Frontier: `TheFrontier.dll`, Long 15:
      `BookMenuRestored.dll`), reported as work the engine does not do yet. Next: learn what
      those two DLLs add (commands, menus) and do it in the engine; xNVSE's script runner
      (`nvse\plugins\scripts\gr_*.txt`, which Long 15 uses) as an engine feature; the menu screen; saves
      recording sets; per-set integration rules for clashes between sets; hashes beside sizes.
- [ ] Skinned mesh physics (owner asked: New Vegas Skinned Mesh Physics, the SMP/FSMP framework;
      design in docs/physics.md). Steps: 1. read the format (started: `fnv-physics::xml`, a small
      fuzzed XML reader, and `fnv-physics::smp`, the `<system>` with defaults, `template`,
      `extends`, bones, per-vertex/per-triangle shapes, generic/stiff-spring/cone-twist constraints
      and groups; `Nif::root_string` reads the NIF note `HDT Skinned Mesh Physics Object` (all
      20,746 game meshes still parse with `NiStringExtraData` decoded); `pattern`/`repeat`
      macros expanded first (`fnv-physics::macros`: `${name}`, `${i+N}`, limits); next: `<shape>`
      reference shapes, the `defaultBBPs.xml` fallback (done: map/remap, looked up under nvse\ and skse\
      `plugins\hdtSkinnedMeshConfigs`), the plugin's INI (done)); 2.
      bodies from skeleton + worn meshes (started: `fnv-physics::rig` builds a system's bones
      and generic constraints on a skeleton's posed bones, rest frames when none are given, game
      units to metres at 1/70 (to confirm), fixed-rate stepping with the plugin's min-fps,
      max-substeps, iterations and gravity scale, read from the plugin's own
      `nvse\plugins\NVSMPPhysics.ini` when installed; hooked into `fnv_stream::actors`: a worn
      mesh whose root links a physics file gets its rig built on the character and stepped
      between animation and skinning, moved bones carrying their children; an item's own bones
      join the character's skeleton while worn (`Skeleton::merged`; in the game data this binds
      2 more of the 33 unbound shapes: the rest are bodies on the wrong skeleton); next:
      simulate in world space so moving characters swing); 3. the
      solver (started: `fnv-physics::sim`, position-based rigid bodies with kinematic bodies,
      generic 6DOF joints: locked/limited/free axes, springs, damping; tested on falling,
      pendulum, spring and limit cases; benchmark `physics/100_capes_one_frame` (100 characters ×
      a 24-bone cape, one 60 fps frame at the plugin's defaults): 12.5 ms on one cloud core (24 before
      caching world inverse inertia per sub-step), so
      characters' animation and physics now run spread over all cores each frame; next: cut the
      per-joint cost further; stiff-spring (distance range and spring) and cone-twist (ball joint,
      elliptical swing and twist limits) joints done; next:
      motors, frameInLerp); 4. collisions (started: `fnv-physics::collide`: shapes as spheres on
      the bodies of their vertices' heaviest bones (per-vertex: each vertex; per-triangle: each
      vertex and triangle centre, an approximation of the original's prisms), margins as radii,
      tag filters, weight thresholds, kinematic bodies made for bones that have none, a grid
      broadphase; the ground under the character (`bGround`); bone and shape no-collide lists;
      next: other characters within the plugin's distance and count); 5. wind (done: the
      weather's wind speed, `WTHR` `DATA` byte 0 / 255 blended through transitions as the game's
      `Sky::UpdateWind` does, none indoors unless `bWindInInteriors`, strength `fWindStrength`
      against gravity; its direction is the game's fixed (0, 1), north, read from FalloutNV.exe at 0x011A9B50), resets, limits; 6. placed objects,
      first person, colliders, settings panel. Owner's install has the plugin but no SMP assets
      yet (the "Vanilla Outfits for SMP" mod would give real files to test).
- [ ] More than 255 plugins (owner asked). The cap is not 32-bit memory: plugins store each form
      ID as 32 bits whose top byte is an index into their own master list, and scripts, the console,
      NVSE (`GetModIndex`, `BuildRef`, form IDs as numbers) and saves all see that layout. Plan: inside
      the engine, a wider form ID (plugin index u16 + 24-bit object) everywhere `GlobalFormId` is
      used now (one type, so it is one change plus storage); plugins 00–FD keep their exact
      original IDs, so every script and save behaves as in the game; plugins past that get
      script-visible IDs from the runtime range through a mapping table kept in the engine's own
      save data (a mod that does arithmetic on mod indices past 255 is the only thing that cannot
      be exact). Each plugin's own master list stays at most 255 (its file format). Do it before
      saves exist, since it changes what they store.
- [ ] Large-mods track (docs/mods.md): `fnvtool commands` over any load order including extender opcodes
      (names for NVSE/JIP LN/JohnnyGuitar/ShowOff opcodes from their public documentation), so the missing
      commands of TTW, The Frontier and New California are measured; NVSE language features (`while`,
      `foreach`, arrays, strings, user-defined functions, event handlers) in fnv-script; lift fixed limits
      (archives, open files, loaded cells); TTW start-up checks. The owner's MO2 profile now has The
      Frontier, New California, Long 15 Reloaded and Dry Wells Reloaded (20 plugins, 34 archives):
      the whole order loads in 3.5 s (1,716,474 forms). Quest mods need no per-mod code: the engine
      runs whatever the profile's load order holds, so every quest mod rides on the general
      systems (records, scripts + NVSE commands, dialogue, AI packages, quest stages, worldspaces
      and travel). Done: `--mo2 DIR [--profile NAME]` (fnvtool, meshview) layers the profile's
      enabled mods over Data by `modlist.txt` priority, then `overwrite`, with its `plugins.txt` as
      the load order (`Vfs::for_layers`); on the owner's PC: 26 plugins, 34 archives, 116,134 loose
      files from mods. `fnvtool commands` over that order: 36,644 scripts, 379 commands in 149,569
      calls, 70 implemented covering 66.5%. Script extender calls now decode as whole, unparsed
      calls (`Arg::Unparsed`, a statement's payload or a nested call's size), and user-defined
      function blocks (`Begin Function {...}`, block 0x0D) decode their parameter list
      (`Arg::FunctionParams`): 3 of 36,644 scripts still fail (2 in The Frontier with a bad number
      in an expression; 1 in Unofficial Patch NVSE Plus whose vanilla command argument starts with
      0xFF: xNVSE's own expression format, which also embeds lambdas as whole scripts inside
      calls; both next). Measured: 784 commands in 184,033 calls, 392 of them extender commands (The
      Frontier ~5,000 calls, Long 15 ~800, Unofficial Patch NVSE Plus ~240, d20 fixes ~120, Dry
      Wells ~50, New California ~40). Next: their names from public documentation, then implement
      by use.
- [ ] Workshop mode (docs/workshop.md), after the base game plays: run-time references (PlaceAtMe,
      MarkForDelete, saved changes) are its first building block and are needed by the base game anyway.
      Needs from the owner: which locations, and how much settlement simulation beyond building.
- [ ] Mod compatibility track (docs/mods.md): engine cache folder for derived data; start-up report of
      plugins/NVSE plugin requirements a load order needs; a compatibility list over the owner's MO2
      mods; tolerance tests with real mod files.
- [ ] Async streaming: cells, meshes and textures loaded on the job system with distance/view priority;
      uploads split across frames with a per-frame byte budget.
- [ ] Texture streaming: mip residency by screen coverage under a VRAM budget; verified with 4096² textures.
- [ ] Clustered lights from placed `LIGH` references; HDR target and tone mapping.
- [ ] Cascaded sun/moon shadows; shadow atlas for point and spot lights with a per-frame budget; AO.
- [ ] Skinned meshes: NIF skin data, GPU skinning, KF animation sampled on worker threads; instanced
      crowds with update rates by distance; the 300-NPC scene.
- [ ] LOD without pop-in: dithered cross-fades, terrain geomorphing, HLOD for distant cells.
- [ ] No loading screens (docs/rendering.md): teleport-door destinations pre-streamed on worker threads
      within the memory budget; cell attach/detach modelled in fnv-game with the original's order and
      events so quests and scripts see no difference; door activation swaps the active cell; fast travel
      on the same path. Acceptance: in and out of the Goodsprings interiors with no frame over 33 ms.
- [ ] Towards DLSS 5 (docs/rendering.md): HDR scene target, depth, motion vectors, camera jitter and a
      G-buffer (albedo, normals) in the render graph, used first by the engine's own TAA; an in-engine
      overlay panel (settings applied live); `fnv-dlss` crate wrapping NVIDIA Streamline (Windows, the only
      crate with `unsafe`; SDK supplied by the owner, never committed): Super Resolution and Frame
      Generation first, DLSS 5 when NVIDIA's SDK for it is available to the project. Needs from the owner:
      NVIDIA developer account / SDK access.
- [ ] Soak test (8 h scripted wander) with memory and frame-time gates.

## Next up

Seamless doors (owner's request, 2026-12-04; design in docs/rendering.md, "No loading screens"):

- [x] Door animation, step 1: read and sample the meshes' keyframe clips (`fnv_nif::anim`:
      `NiControllerSequence`, `NiTransformInterpolator`, `NiTransformData`, text keys). All 2,424 clips in
      the game's meshes sample to proper rotations; 94 door meshes have an `Open` clip.
- [x] Door animation, step 2: `fnv_nif::split` divides a mesh into still geometry and the nodes a clip
      moves (`MovingPart`: geometry in the node's space, the fixed chain above it, its rest transform);
      `MovingPart::place` gives its transform for a pose. 166 of 173 `Open` clips in the game move
      drawable geometry (the rest move only collision or nothing visible).
- [x] Door animation, step 3: `Model::move_instance` moves one placement of a mesh between frames
      (matrix and culling sphere; both drawing paths send it with the frame's visible instances).
- [ ] Per-object motion vectors for moving placements (the previous frame's matrix per instance);
      until then a swinging door's motion is taken as the camera's.
- [x] Door animation, step 4: cells draw doors with an `Open` clip as still part + moving leaf
      (`fnv_world::scene::assemble_cell`, `fnv_stream::doors::DoorMotion`); in the viewer Enter swings
      the door open and goes through once it is open, and it closes behind (`--open-door SECONDS` for
      pictures). The Goodsprings house door swings inward (checked by where its leaf goes).
- [ ] Doorways: there is no opening behind an exterior door. The building's wall continues about 8
      units behind it, with the doorway painted black in its texture (found by casting a ray through the
      Goodsprings house door: it hits the door, then `nv_prospectorsaloon.nif`'s main wall). So the
      portal must replace that patch of wall, not look through it: mark the opening from the door
      leaf's rest bounds, clear depth there, draw the interior through it, then the door and frame.
- [x] Door-to-door transform: `fnv_world::portal::Link` (`CellIndex::link`) turns and shifts the far
      side so its door plane meets the near one: planes from the door positions along the facing,
      across-the-doorway from the arrival points. 1,138 of 1,138 doors (Mojave and interiors) link; 2
      lead one way; for the rest the far door's link is exactly the way back. To check by eye once
      interiors are drawn through the doorway.
- [ ] Portal: draw the interior through the open doorway with its own lighting and fog, clipped to
      the opening; and the street through the door when looking out from inside. Plan:
      1. Done: depth format with stencil (`Gpu::depth_format`: `Depth32FloatStencil8` where the
         adapter has it, else `Depth24PlusStencil8`); every scene pipeline tests stencil `Equal`
         against the pass's reference (0 in the main pass: picture unchanged).
      2. Done: frame uniforms and point-light tiles per doorway (`MAX_PORTALS` slots).
      3. Done in the renderer (`fnv_render::portal`, `Renderer::draw_scene_through`): portal k's
         opening is marked in the stencil where visible, its depth cleared to far, then its far side
         drawn with the camera carried through (`view * link^-1`) and the near plane on the doorway
         (`camera::oblique_near`), lit by its own lighting. The opening is the door leaf at rest
         (`fnv_stream::doors::opening`), the plane pushed `DOORWAY_DEPTH` (16) in so the far side's
         own wall and painted doorway are clipped. The viewer shows the interior while the door opens
         (and `--open-door` pictures); the far door opens with it. To check with real interiors.
      4. While a portal shows, open the far door too (`DoorMotion` on the interior model; it is
         usually the same mesh) so the leaf seen in the doorway is the far side's.
      5. `draw_scene` gains a list of portals; meshview passes the open doors within reach.
- [x] Walk through (viewer): Enter opens a swinging door (and its far door) and leaves it open; walking
      through the doorway carries the camera into the far side by the door's link with no cut, and
      the door behind shows where it came from (the street from inside, with its sky: `Travel::
      world_models`, sky drawn per doorway pass). Enter again closes; walking away closes it. Doors
      that do not swing still go through at once. `--enter-door --look-back --open-door S` pictures
      the street through the door from inside.
- [x] References scripts enable or disable show or hide (owner: "without any npcs missing"): cells
      now draw references that start disabled too, hidden (`fnv_world::scene::Placements`,
      `fnv_stream::visibility`, `Model::set_instance_hidden`); each frame the viewer asks the game
      state (`Game::is_disabled`, which follows enable parents) or, without it, the record's flag,
      and shows or hides what changed; hidden characters are not animated. The saloon shows Sunny
      and the settler and keeps Trudy, Joe Cobb and the Powder Gangers hidden until a quest
      enables them. Without the game running, enable parents are not followed yet.
- [ ] The game's side of walking through: run the door's activation (OnActivate, locks, keys,
      `sim.use_door`) when it is opened rather than when crossed, and change the player's cell with
      the original's events when the doorway is crossed; locked and scripted doors keep their rules.
- [ ] People: actors drawn (skinned bodies, heads, equipment) and placed as the original places them
      when their cell is about to be entered; followers and AI going through doors. Steps:
      1. Done: `fnv_nif::skin` reads `NiSkinInstance`/`BSDismemberSkinInstance` (5,378 in the game),
         `NiSkinData` and `NiSkinPartition`; every skinned mesh in the game parses with exact sizes.
      2. Half done: skinned batches carry a `SkinBinding` (bones by name, offsets from the batch's
         space into each bone's, the four heaviest weights per vertex) and `skin::node_rest` gives
         every node's rest transform; 5,102 of 5,396 skinned shapes in the game land where their own
         bone nodes put them at rest (the rest within ~10 units). `skin::Skeleton` gives bones by
         name from a skeleton file (`characters/_male/skeleton.nif`: 66 bones); the male and female
         upper bodies rest on it within 0.3 units. Next: creature skeletons from `CREA` models.
      3. Done: GPU skinning as a compute pass (`fnv_render::skinning`, `skin.wgsl`):
         `Renderer::skinned(model, mesh, batch, source)` readies a skinned batch (rest vertices and
         bone indices/weights in storage buffers), `Renderer::pose(skinned, palette)` writes the
         posed vertices over the batch's in the model's vertex buffer; draw pipelines unchanged;
         tested on both paths. Later: per-object motion for posed vertices; batching many actors'
         poses into one dispatch.
      4. Records done: `Race` head parts (head, ears, mouth, teeth, tongue, eyes) and body parts
         (upper body, hands) for men and women, hair and eyes lists; `Npc` skeleton, hair (+ length,
         colour), eyes, head parts, `is_female`; `Armor` worn models for men (`MODL`) and women
         (`MOD3`) and ground models (`MOD2`/`MOD4`). Game data: 4,214 NPCs name a skeleton, 2,969
         hair, 1,098 are women; 474 armours have a worn model.
         Assembly done: `fnv_world::actor::appearance` resolves a character (templates followed per
         flag, levelled-list templates by their first entry) to skeleton, sex, height and part
         meshes (race body and head unless armour covers the slot, `HDPT` head parts, `HAIR`,
         worn armour: first per slot in inventory order); cells place `ACHR`s as those parts posed
         at rest on the skeleton (`fnv_nif::skin::posed`, shared by every character on the same
         skeleton). Game data: all 4,220 characters resolve, no part mesh missing, 1,797 of 1,864
         skinned shapes bind (the rest name bones the human skeleton lacks: DLC bodies, a few
         heads); the saloon shows its 2 enabled characters. Pictured in the cloud (Sunny Smiles
         and a settler in the Prospector Saloon, in bind pose): dismemberment caps are not drawn
         (shapes whose partitions are all body parts 100–299), unskinned head parts and hair hang
         from the head bone in the model's axes, hair picks its `Hat`/`NoHat` version. Next: hair
         colour (`HCLR` tints the hair shader; hair shows its raw green now), eye textures
         (`EYES` `ICON`), FaceGen head morphs and skin tint, the best armour equipped and
         levelled items, creatures (`CREA` model lists).
      5. Started: compressed B-spline tracks (`fnv_nif::spline`, how the game's `.kf` files store
         bone motion) sample; `Skeleton::pose` poses a skeleton from a clip; characters stand in
         the first moment of `mtidle.kf` (the accumulation root `Bip01` left out, its `NonAccum`
         child carrying the body), head parts turning with the head. Game data: all 5,014 `.kf`
         files parse except 5 idles in file version 20.0.0.4 (string palettes; to add), 105,269
         B-spline tracks, every track samples finite. Playing over time: each character draws
         its own skinned shapes, posed on the GPU every frame (`fnv_stream::actors`), each from
         its own point in the loop; head-bone shapes (and hats, glasses...) move with the head.
         `meshview --cell` loads interiors like the game world (characters and doors live).
         Clips are bound to each character's skeleton once (`actor::BoundClip`: an interpolator
         per node, no name lookups when posing), poses written into reused storage; benchmark
         `anim/300_characters_pose` (300 characters × 70 bones): 1.6 ms on one cloud core, and
         characters are posed spread over all cores. Next: keep each character's pose buffer
         and palettes between frames (one allocation each per frame remains), batch every
         actor's skinning into one dispatch, which idle each actor plays (AI packages, `IDLE` records), then
         movement. Head parts and hair carry a root `Prn` string naming their bone (`Bip01
         Head`); hats have none (placed by their slot): attach unskinned parts by `Prn` first.
         What an NPC wears and looks like: race body parts (`RACE` male/female body models), head
         (`headhuman.nif` + FaceGen morphs later), hair, eyes, and equipped `ARMO` biped models
         replacing body parts by biped slot flags; creatures from their `CREA` model list.

- [x] CI: GitHub Actions workflow running `cargo test`, `cargo clippy --all-targets -D warnings`,
      `cargo build --release` on `ubuntu-latest` and `windows-latest`.
- [x] `fnv-esm`: typed subrecord readers (little-endian structs, lstring/zstring, form-ID arrays) and
      a `RecordType` enum covering all 107 record types found in FalloutNV.esm.
- [x] Script command name table: map each vanilla opcode (0x1000–0x127B, console 0x0100–0x01CD) to its
      name, short name and parameter list, so the disassembler prints `Disable` instead of `0x1022`.
      Read it at runtime from the owner's own FalloutNV.exe command tables (nothing committed);
      GECK wiki (geckwiki.com, Category:Functions, per-extender subcategories) for cross-checks.
- [x] `fnv-esm`: load order + form-ID resolution (`LoadOrder` maps each plugin's local master index to
      a global index; overrides resolve last-loaded-wins).
- [x] Parameter decoding: map the game's parameter type numbers to a `ParamType` enum and decode
      command arguments in bytecode (literals, locals, globals, refs, quest vars), so the disassembler
      prints full calls like `Disable` / `SetStage VMS01 10`.
- [x] Expression decoding for `set`/`if`/`elseif`/`while` payloads (postfix token stream).
- [x] Source-like disassembler (`fnv_script::disasm`, `fnvtool script`): statements as source-like text with
      EditorIDs, local names and other scripts' variable names; checked against SCTX line for line.
- [ ] Split the GPU upload across frames so large scenes do not hitch when they arrive.
- [x] Script VM, first slice (`fnv_script::vm`): typed expression evaluation, `set`, `if`/`elseif`/`else`/`endif`
      by line counts with the ten-level flag stack, `return`, commands through a `Host` trait.
- [x] Script VM: compiled `Program`s with block dispatch, and the opcode `Registry`/`Dispatcher` (duplicate
      opcodes are an error naming both providers; unregistered commands return 0 and are counted).
- [x] `fnv-game`: game state (globals, quests with stages/entries/flags, quest script instances) as the VM's
      world; commands GetStage, GetStageDone, SetStage, GetQuestRunning, GetQuestCompleted, StartQuest,
      StopQuest, GetGlobalValue (+ condition forms); conditions with or-groups.
- [x] Objectives (state + SetObjectiveDisplayed/Completed, GetObjectiveDisplayed/Completed,
      CompleteAllObjectives), GetQuestVariable condition, IsWin32/IsXBox/IsPS3.
- [x] Reference state (`fnv_game::references`): Enable/Disable/GetDisabled with enable parents,
      SetDestroyed/GetDestroyed, Lock/UnLock/GetLocked/GetLockLevel; `XLOC` and the destroyed flag on `Placed`.
- [x] CompleteQuest, SetQuestDelay; failing a quest (stage entry flag) follows the original's rules.
- [x] Reputation state (`fnv_game::reputation`, `REPU` records, numeric GMSTs in `Game`): AddReputation,
      RemoveReputation, AddReputationExact, RemoveReputationExact.
- [ ] **Needs the owner (ask with the next milestone message):** executable defaults of game settings that
      FalloutNV.esm does not override. The executable's code is Steam-encrypted on disk, so they cannot be read
      from the file. First needed: `fReputationBumpMinor`, `fReputationBumpAverage`, `fReputationBumpMajor`,
      `fReputationBumpVeryMajor` (in the original game's console: `GetGS fReputationBumpMinor` ...). Until then
      AddReputation/RemoveReputation of sizes 2-5 change nothing and count as unimplemented (65 stage calls).
      Longer term: a way to dump every setting default once on the owner's PC.
- [ ] RewardXP: the experience routine (multipliers, level-up) is not identified in the reference yet.
- [x] Inventories (`fnv_game::inventory`; `CNTO` contents and `FLST` in fnv-records): AddItem, RemoveItem,
      GetItemCount, with form lists.
- [ ] Inventory follow-ups: leveled items (AddItem argument and base-record entries), actors that use a
      template's inventory, negative AddItem counts (behaviour to verify), AddItemHealthPercent, equipping.
- [x] Quest script scheduling (`fnv_game::schedule`): `Game::tick`, countdown per quest, the original's
      staggered starting countdowns, GetSecondsPassed.
- [ ] Scheduling follow-ups: MenuMode blocks, quest list order (form ID order used now), confirm
      `fQuestScriptDelayTime` = 5 on the owner's PC (`GetGS fQuestScriptDelayTime`), a synthetic
      `Game::tick` benchmark so CI (which has no game data) can gate it.
- [ ] Also: GetReputation/SetReputation (rules to verify), ShowMap (map marker state), RemoveSpell/AddSpell;
      NVSE `while`/arrays/strings per
      docs/fnvse64.md.
- [x] Conditions run on their subject or on the reference they name; GetDisabled, GetDestroyed, GetLocked,
      GetLockLevel and GetItemCount as condition functions.
- [x] `fnvtool commands`: command use across all scripts, marking what fnv-game lacks (priority list).
- [x] Factions per actor (`fnv_game::actors`): AddToFaction, RemoveFromFaction, GetInFaction, GetFactionRank.
- [x] GetRandomPercent (seedable generator in `Game`), GetSelf, GetLinkedRef (`XLKR`), run-time form lists
      (AddFormToFormList, IsInList), GetSecondsPassed. Coverage of all script calls: 46.0%.
- [x] Presentation events (`fnv_game::events`): ShowMessage, PlaySound, ApplyImageSpaceModifier and
      RemoveImageSpaceModifier are recorded for the interface/audio/render layers to drain. Coverage: 49.9%.
- [ ] More presentation requests as events: PlayGroup, PlaySound3D, Say/SayTo (they return a duration scripts
      wait on: needs the voice file length), ShowMap, AddAchievement; then layers that consume them.
- [x] Reference locations (`fnv_game::location`): cell, worldspace and position per reference; GetDistance,
      GetInSameCell, GetInWorldspace, GetInCell. Coverage: 51.3%.
- [x] Moving references: MoveTo (MoveToMarker), SetPos, GetPos, GetAngle. Coverage: 53.8%.
- [ ] Movement follow-ups: SetAngle (rules to verify), references that cannot be moved, PlaceAtMe (run-time
      references), MarkForDelete.
- [x] Perk ranks per actor: AddPerk, HasPerk (own and alternate lists). Coverage: 54.3%.
- [ ] RemovePerk (one rank or all: to verify), perk effects.
- [ ] Next by use across all scripts: actor life state (GetDead/KillActor/ResurrectActor: essential actors,
      "starts dead"), actor values, SetFactionRank/ModFactionRank (rules to verify), GetSecondsPassed + script scheduling, form lists (AddFormToFormList),
      GetLinkedRef, MarkForDelete, GetSelf/GetActionRef/IsActionRef (needs activation events), messages
      (ShowMessage as an event for the UI layer), GetRandomPercent.
- [x] Variables of reference scripts (`Ref.variable`, from the base object's script) and GetScriptVariable.
      Every FalloutNV.esm stage result now runs to its end, and every condition function they use exists.
- [x] Activation (`fnv_game::activation`): `Game::activate(target, by)`; a script with an `OnActivate`
      block decides, otherwise the default activation is emitted as `Event::Activated`; locks (`Locked`
      event for the player, key holders pass); commands Activate (default or full), IsActionRef,
      GetActionRef; reference scripts run on their own variables (`run_reference_blocks`). Real data: the
      player activating all 307,710 placed objects of FalloutNV.esm halts no script (2,383 are left to
      their script). Coverage: 57.6% of script-command calls.
- [ ] Activation follow-ups: what each kind does by default (doors open/teleport via `Travel`, containers,
      picking items up, dialogue); whether a key holder also unlocks; the player-situation checks; marker
      objects that forward to their linked reference; OnActivate for actors whose script comes from a
      template.
- [x] Reference scripts run every frame: `Game::set_loaded_cells` (told by the streaming layer) and
      `tick` runs, after the quests, the `GameMode` blocks of the references in those cells (disabled
      ones too, as in the original), then the player's script. Real data: with all 4,372 cells loaded at
      once, 1,160 scripted references run ten frames at 2.5 ms a frame without a halt.
- [x] Script events (`fnv_game::script_events`): the whole family of event blocks (OnDeath, OnLoad,
      OnHit, OnAdd, OnTrigger... 27 kinds with the original's event bits), optional form filter, cleared
      after the script's run. Sent so far: Death and Load.
- [x] Actor life: GetDead, GetDeadCount, KillActor, ResurrectActor; essential actors do not die; deaths
      counted per base; `Event::Died`. Real data: of 6,385 placed actors the player's kills take 6,311
      (74 essential), and the OnDeath scripts run without a halt. Coverage: 61.5%.
- [x] MarkForDelete (a flag for the world layer), AddScriptPackage/RemoveScriptPackage (the actor's
      scripted package, with PackageStart/PackageChange events), RewardXP (the player's experience and
      `Event::ExperienceGained`). Coverage: 66.4%.
- [ ] Follow-ups: perks that change XP gains and levelling up; the package an actor's own list picks.
- [x] Actor values, step 1: `fnv_game::actor_values`, the table of the 77 values (index, script name,
      kind, flags, ranges). Verified on the game: in all 1,124 actor value calls that have source text,
      the table's name for the compiled code is the name written in the source (50 values in use).
- [x] Actor values, step 2a: base values from the NPC/creature record (S.P.E.C.I.A.L., health, fatigue,
      speed, karma, AI attributes; a character's skills as value + offset, the offset left out when
      auto-calculated), GetActorValue (command and condition) and SetActorValue per actor (lists kept in
      range, karma/XP refused). Real data: the player starts at 5 in every attribute; 5,984 of 6,385
      placed actors have base health; as written, 28 attributes exceed 10 and 22 skills exceed 100, so
      the ranges are applied by the original on use, not in the data. Coverage: 68.2%.
- [ ] **Actor values, remaining.** The auto-calc flag (ACBS 0x10) is taken from the community's format
      notes and is not yet checked against the game's behaviour.
      (1) done, see above (the original registers the values in code, not in a data table);
      (2) storage per actor: base from the NPC/creature record (S.P.E.C.I.A.L., skills, health...),
      plus the modifier layers the original keeps (to establish: which layer each command writes);
      (3) commands, rules read so far: all refuse a 0x4000 value; ForceActorValue changes by
      (new - current); DamageActorValue applies -|amount| (health goes through a separate path while
      the actor is in combat); RestoreActorValue applies +|amount|; SetActorValue writes the value
      itself; (4) derived values and their game-setting formulas.
- [ ] Life follow-ups: how a corpse is placed dead (no placed actor in FalloutNV.esm carries a record
      flag for it, so nobody starts dead yet); unconsciousness of essentials; XP for the player's kills;
      KillActor's limb arguments; OnMurder; whether resurrection changes the death count.
- [x] The game runs beside the viewer (`meshview/src/sim.rs`): with the executable found, the cells
      `Travel` has loaded are the cells whose scripts run each frame, and Enter on a door goes through
      `Game::activate` (locked doors stay shut, scripted doors follow their script). Around Goodsprings
      on the cloud data: 25 cells, 64 scripted objects, 1,247 script runs in 60 frames, none halted.
- [ ] Reference script follow-ups:
      persistent references of a worldspace by position; references moved between cells; a script that
      ends the frame's script pass (cell change); other block types (OnLoad, OnDeath, OnAdd, OnHit...).
- [ ] Conditions on a target, combat target or linked reference (run-on 1, 3, 4); terminals as lockable;
      leveled lock levels (fLeveledLockMult); broken locks (GetLocked 2).
- [ ] Disassembler polish: words for enumerated arguments (actor values, axes, sexes...), a stricter SCTX
      comparison of whole lines (normalised), script name from the SCPT EditorID.
- [x] `fnv-records` (render set): `BaseObject` (STAT/MSTT/ACTI/DOOR/FURN/TREE/LIGH/CONT/items), `Placed`
      (REFR/ACHR/ACRE/PGRE), `Cell` (+XCLL lighting), `Worldspace`, `Land` (heights/normals/colours/layers),
      `LandTexture`, `TextureSet`.
- [x] `fnv-records` (gameplay set; `GMST`, `GLOB`, `WEAP`, `AMMO`, `ARMO`, `ALCH`, `NPC_`, `CREA`, `CLAS`, `FACT`, `RACE`, `QUST`, `DIAL`, `INFO`, `PERK`, `AVIF` done).
- [ ] `fnv-records`: remaining gameplay forms as systems need them (`SPEL`, `ENCH`, `MGEF`, `PACK`, `LVLI`/`LVLC`/`LVLN`,
      `CONT`, `DOOR`, `LIGH`, `FLST`, `PROJ`, `EXPL`, `IMOD`, `NOTE`, `TERM`, `MESG`, `CSTY`).
- [x] Design doc `docs/fnvse64.md`: FNVSE64 architecture: opcode table (vanilla 0x1000+, NVSE
      0x1400+, plugin ranges), command-info/param-type model mirroring NVSE, the C ABI for plugins
      (versioned interface queries, `extern "C"` load/query entry points), event dispatch, co-save
      format. Study the xNVSE sources (github.com/xNVSE/NVSE) and the decomp's script runner
      for behaviour; write original code.
- [x] `fnv-esm`: `SCPT` + `SCTX`/`SCDA` parsing and a bytecode disassembler that names vanilla and
      NVSE opcodes; run it over every script in FalloutNV.esm + DLC without unknown opcodes.
- [x] `fnv-bsa`: BSA v104 reader (folder/file hash tables, compressed files, embedded names flag),
      with an `esmdump`-style `bsadump` CLI.
- [x] `fnv-vfs`: virtual file system: BSAs in load order, loose files override, archive invalidation.
- [x] 🏁 **Milestone 1 (data layer)** (ready for owner testing 2026-12-03): `fnvtool` CLI that loads FalloutNV.esm + all DLC + BSAs and
      prints any record by EditorID or FormID with resolved overrides, and extracts any asset path.
- [x] `fnv-nif`: NIF 20.2.0.7 reader: header, block table, nodes (14 node types), NiTriShape/Strips +
      data, BSShaderPPLightingProperty, BSShaderTextureSet, NiAlphaProperty, NiMaterialProperty.
- [x] `fnv-nif` mesh flattening: walk the scene graph from the roots, apply transforms, and emit
      render batches (positions, normals, tangents, UVs, colours, indices) per material with texture
      paths, alpha mode and shader flags. Skip hidden nodes, collision and editor markers.
- [ ] `fnv-nif`: skinning blocks, collision (bhk*) for physics later.
- [x] DDS loader (`fnv-dds`): header, BC1–BC5, uncompressed via masks, mip chains, cube maps, CPU decoder.
- [x] `fnv-render`: wgpu 30 renderer: device selection (GPU, else Mesa llvmpipe over GL), orbit camera,
      DDS upload (BC direct or CPU-decoded), lit static-mesh pipeline with alpha test/blend, offscreen
      capture to PNG.
- [x] `meshview`: Milestone 2 viewer window (winit 0.30): open a NIF by VFS path or file, orbit/zoom,
      R resets, median/p95 frame time in the title; `--png` headless mode.
- [x] Viewer polish: corner-fitting camera framing; BSShaderNoLightingProperty, NiTexturingProperty and
      NiSourceTexture decoded (strict sizes) and used for materials; unlit effect shading.
- [x] Normal maps and specular in the static-mesh shader (tangent space from NIF tangents/bitangents).
- [x] Terrain normal maps (LTEX -> TXST normal slot).
- [ ] 🏁 **Milestone 2 (first pixels)** (ready for owner testing 2026-12-03): mesh viewer: open any NIF from the BSAs and orbit it.
- [x] Engine core: `fnv-jobs` prioritised job system (5 priorities, typed handles, cancel, poll,
      panic isolation).
- [x] Engine core: `fnv-profile` frame timing (scoped timers, ring buffer, mean/p50/p95/p99/max) and the
      regression check (`regressed`, 5% with a noise floor).
- [x] Benchmark harness: `fnvbench` (synthetic + real-data workloads, `--save`/`--compare` baselines,
      noise-aware 5% gate). CI runs it report-only.
- [x] Parallel EditorID index (scoped threads, deterministic merge): 2.74 s -> 1.61 s on 2 cores.
- [ ] Tracy hooks behind a feature flag. (Parallel CellIndex build dropped for now: measured ~100 ms for
  FalloutNV.esm, 1.57M refs scanned, so not a startup bottleneck; `real/cell_index_falloutnv_esm` tracks it.)
- [x] Cell loading (`fnv-world`): cell index (refs per cell with overrides, exterior grid, LAND),
      reference transforms (engine Euler convention), scene assembly with a mesh cache.
- [x] Terrain: LAND to four quadrant batches (heights, normals or slope fallback, vertex colours, base
      texture via LTEX→TXST).
- [x] Terrain texture layers (ATXT/VTXT opacity blending).
- [x] Terrain UV tiling: from `[Landscape] fLandTextureTilingMult` like the game (0.5 per vertex by default).
- [x] `meshview --cell EDID` and `--exterior X Y [--radius R] [--world EDID]`: assembled cells with
      terrain (Goodsprings is `--exterior -18 0`).
- [x] GPU instancing: each unique mesh uploaded once with a per-instance matrix buffer; textures
      uploaded once per path; `assemble_instanced` groups references by mesh.
- [x] Free-fly camera: `Camera` trait, `FlyCamera`; meshview F toggles fly mode (WASD, Q/E, Shift,
      drag to look, wheel sets speed).
- [x] Weather/climate records: `Weather` (10 colour types × 6 times, fog), `Climate` (weather list,
      sunrise/sunset hours).
- [x] Sky state (`fnv-world::sky`): weather colours blended across the climate's sunrise/sunset
      windows, sun arc east→south→west, fog distances; interiors use cell lighting. Renderer: distance
      fog, sky colour as background. meshview `--hour`, `--weather`.
- [x] Sky dome: horizon -> sky lower -> sky upper gradient by view elevation, sun disc and glow.
- [x] Sky clouds: Clouds.nif geometry with the weather's four cloud textures and PNAM colours.
- [ ] Cloud scrolling: the game's ONAM speed to UV formula (Weather::GetCloudLayerSpeed is not in the decomp yet).
- [ ] 🏁 **Milestone 3 (Goodsprings)** (ready for owner testing 2026-12-03; Windows build from the CI artifact
  `fnv-rewritten-windows`): free-camera walk through Goodsprings with terrain, statics, sky.

## Verified against real data

- 2026-12-03: `esmdump --verify` parses every record in FalloutNV.esm (465,016 records,
  2,321,456 subrecords, 33,179 compressed, 3.75 s release build) and all 9 DLC/pack masters.

## Log

- 2026-12-03: Workspace, `fnv-esm` (TES4 header, masters, nested groups, `XXXX`, std-only zlib) and
  `esmdump`. Found that LAND 0x00150FC0 in FalloutNV.esm has a wrong Adler-32 trailer; the game's
  patched zlib skips the check, so the reader does too.
- 2026-12-03: CI workflow (fmt, clippy -D warnings, test, release build on Linux + Windows); code run
  through rustfmt. Network access for crate downloads is now on.
- 2026-12-03: `SubReader` (LE cursor: ints, floats, form IDs, cp1252 zstrings, vec3) and
  `RecordType` (all 107 vanilla types). Real-data test `tests/real_data.rs` (`FNV_DATA`, `--ignored`):
  all 10 masters parse with zero unknown types (629,788 records).
- 2026-12-03: `docs/fnvse64.md`: extender design (opcode space, registry, value model, C plugin ABI with
  typed hook points instead of memory patches, built-in command sets, co-save import). xNVSE has no
  license file, so it is used only to learn interfaces and behaviour; no code from it.
- 2026-12-03: `fnv_esm::script`: SCHR/SCDA/SCTX/SLSD/SCVR/SCRO/SCRV grouping, statement splitter,
  opcode ranges, disassembler; `esmdump --scripts`. All 6 masters with scripts split cleanly (14,509
  scripts, 142,164 statements, 0 framing errors, 0 SCHR size mismatches). Found 0x127B (`SystemSave`)
  in 5 shipped scripts, one past the game's own end-of-functions marker, so vanilla ends at 0x127B.
  Statement opcodes: only 9 of 16 appear in compiled data.
- 2026-12-03: `LoadOrder` + `GlobalFormId`: master remapping (case-insensitive names, out-of-range
  local index = the plugin itself), last-wins overrides, `versions()`, EditorID index. Real data: 10
  masters → 628,464 forms, 90,308 EditorIDs, 780 overridden by DLC, 5.4 s for both tests. Note: the
  player reference 0x14 is not in any plugin (engine-created); the player base NPC is 0x07.
- 2026-12-03: `docs/rendering.md`: performance-first rendering plan, frame budgets, and the optional
  visual feature set and presets. Hourly scheduled runs replaced by continuous work in one session.
- 2026-12-03: `fnv-script` crate + `ExeTables`: reads block (38), console (206) and script (636) command
  tables from the owner's FalloutNV.exe at runtime (PE parse, 1.4.0.525 timestamp check, opcode-per-
  slot validation). Steam wrapper only encrypts .text. 375 commands take params, 250 work as
  conditions. `esmdump --scripts` names commands when FNV_EXE is set. Nothing from the exe committed.
- 2026-12-03: Argument decoder (`fnv_script::decode_call`) + param-kind table (70 kinds) read from the exe.
  All 51,586 command calls in the 6 masters decode exactly. ShowMessage/ShowWarning use custom
  parsers (0x5B3C70/0x5B3CA0) that append `u16` count + format-variable tokens (+ `i32` duration for
  ShowMessage) after the declared args.
- 2026-12-03: Expression + statement decoder (`fnv_script::decode_stmt`, `to_infix`). Expressions are
  postfix, space-separated: ASCII number literals and operators, binary value tokens. All 142,164
  statements in the 6 masters decode. Corrections: vanilla commands run to 0x127F (640; table end
  marker at 0x1280; OWB calls 0x127C/0x127F), not 0x127B as the decomp's enum says. 3 INFO result
  scripts in FalloutNV.esm have a stray extra argument in an `if` (leaves 2 values); the original
  evaluator flags a syntax error, warns and halts that script run, so `Expr::stack_error` marks them.
- 2026-12-03: `fnv-bsa` + `bsadump`: BSA v104 index, per-file compression toggle (bit 30), embedded
  names (0x100), positioned reads (no shared cursor; safe across threads; constant memory for 1.6 GB
  archives). Empty files in compressed archives are a bare zero size with no zlib stream
  (menus\do_not_delete.txt). Verified Fallout - Misc, Update, GunRunnersArsenal - Main (641 files).
  Follow-up: benchmark std-only inflate against miniz_oxide for texture streaming.
- 2026-12-03: `fnv-vfs`: INI `SArchiveList` archives, then plugin-owned archives (`Name.bsa`,
  `Name - *.bsa`) in load order, then loose files (bInvalidateOlderFiles=1 behaviour). Shipped
  Fallout_default.ini lists 6 archives; Update.bsa and Fallout - Invalidation.bsa come from the user's
  My Games\FalloutNV\Fallout.ini, so tools must read that file when present.
- 2026-12-03: `fnvtool` (info / record / asset / find / script): reads plugins.txt from %LOCALAPPDATA%,
  SArchiveList from My Games Fallout.ini (fallback Fallout_default.ini), exe next to Data.
  Milestone 1 ready for testing on the owner's PC.
- 2026-12-03: `fnv-records` render set. Real data (10 masters): 420,066 REFR, 44,592 CELL (44,076
  exterior), 42,474 LAND (41,990 with heights, range -7,224..31,024 units), 9,688 STAT, 41 WRLD, all
  parsed with strict sizes. XCLC is 8 bytes in 11 old cells. VHGT: f32 offset + 33×33 i8 deltas
  accumulated down column 0 then along rows, ×8.
- 2026-12-03: `fnv-nif`: 207 real meshes (Update.bsa + GunRunnersArsenal - Main.bsa) parse with every
  decoded block exactly matching its declared size; 660,211 triangles. NiAVObject flags are u32 at
  BS version 34; NiMaterialProperty has no ambient/diffuse; BSShaderPPLighting has refraction and
  parallax fields but no emissive colour at version 34. Most common undecoded blocks:
  NiStringExtraData, transform animation blocks, bhk collision, BSXFlags, NoLighting shader.
- 2026-12-03: `fnv_nif::flatten`: scene graph to mesh-space batches with materials. The game replaces
  the root node's transform with the reference's placement, so the root transform is ignored
  (verified exactly on McCarran wallDmg02.NIF against its STAT OBND). Rotations are row-major applied
  to column vectors (scores 38 vs 31 against the transposed convention). Many Update.bsa meshes no
  longer match their records' OBND because the bounds were computed for the unpatched meshes.
- 2026-12-03: Hardening pass for the owner's quality bar: bounded allocations from untrusted sizes
  (BSA index and file extents checked against file length; zlib capacity hint capped), shared
  `fnv-testkit` (deterministic PRNG + mutation), fuzz tests for plugins, zlib, BSA, NIF and script
  statements/expressions (~140k corrupted inputs per run, no panics), `#![forbid(unsafe_code)]`
  in every crate, quality bar written into CLAUDE.md.
- 2026-12-03: `fnv-dds`: 233 real textures parse and decode (BC1 103, BC2 6, BC3 124; full mip chains).
  Mutation fuzzing found a real bug on its first run: a corrupt 32-bit channel mask overflowed the
  uncompressed channel scaling; fixed with 64-bit math. Files that declare more mips than they store
  keep the mips that fit.
- 2026-12-03: `fnv-jobs`: fixed worker pool, oldest job of highest priority first, cancellation before
  or after start, panics captured into the handle (workers survive), non-blocking polling, drop drains
  the queue. 7 tests incl. a 4×2000-job stress test; 30/30 repeated runs clean.
- 2026-12-03: `fnv-profile`: fixed-size per-scope rings (no per-frame allocation after first use),
  percentile summaries and a regression gate function for benchmarks.
- 2026-12-03: CI broke from the hardening commit on: GitHub's newer stable clippy added
  `chunks_exact_to_as_chunks`. Fixed the code and pinned the toolchain (`rust-toolchain.toml`,
  1.97.0) so CI, cloud sessions and the owner's PC use the same compiler and lints. Cloud sessions
  can't reach rust-lang.org, so run cargo with `RUSTUP_TOOLCHAIN=stable` there (same 1.97.0).
- 2026-12-03: `fnv-render`: renders offscreen through Mesa llvmpipe (GL backend) in this workspace, so
  rendering is tested here and in CI without a GPU. Synthetic cube: lit faces, alpha test verified.
  Real data: four GRA weapon meshes render with their own textures from the archive (checked
  visually). glam 0.34 reorganised its camera API, so look-at/perspective are implemented locally.
- 2026-12-03: `meshview` + `fnv_render::Gpu::for_window`. Headless `--png` verified here; the window
  path needs a real display (owner's PC). `fnv-install` now shared by fnvtool and meshview.
- 2026-12-03: Prepared for public release at the owner's request: MIT OR Apache-2.0 license files,
  README disclaimer/build/contributing/license sections, CONTRIBUTING.md (no game content, clean-room
  rule, quality bar), CLAUDE.md switched from "keep private" to clean-room rules. Audit: no game data
  in history; decomp-derived items are compatibility facts (table addresses, opcode ranges, quirks).
- 2026-12-03: NoLighting (123), NiTexturingProperty (43) and NiSourceTexture (41) blocks decode at
  exactly their declared sizes across the 207 real meshes. Camera framing now fits all eight box
  corners from the viewing angle (weapon meshes cover ~20-25% more of the frame).
- 2026-12-03: `fnvbench` found the startup hotspot: 98% of FalloutNV.esm parse time was inflate
  (bit-at-a-time Huffman). Rewrote it with 10-bit lookup tables, a 64-bit bit buffer and bulk
  back-reference copies: 3.89 s -> 1.73 s inflate, 3.8 s -> 2.0 s whole-file parse; output is
  byte-identical to Python zlib on all 33,179 compressed records (252,878,912 bytes). An 8-byte refill
  showed no gain and was dropped. Benchmark gate flags only medians >5% slower and above the
  baseline's p95; this cloud VM still shows up to ~70% run-to-run noise, so gate on stable hardware.
- 2026-12-03: `fnv-world`. Learned from the engine: references build rotation as X·Y·Z with the
  engine's transposed (clockwise) single-axis matrices; actors use only Z. Index over the 10 masters:
  492 interiors, 43,995 exterior cells, 427,387 references, 170 ms. Full cell assembly needs
  Fallout - Meshes.bsa (only on the owner's PC).
- 2026-12-03: Terrain meshes. Goodsprings is exterior grid (-18, 0) in WastelandNV; its 3×3
  neighbourhood has terrain in all 9 cells, all 6 shared edges match exactly, all 36 quadrant base
  textures resolve.
- 2026-12-03: meshview cell modes. Goodsprings 3×3 exterior: 9 cells load (index + assembly + terrain)
  in 3.2 s on this VM and render as one continuous heightfield with baked vertex colours.
- 2026-12-03: GPU instancing in fnv-render (instance matrices at vertex locations 4-7) and per-load
  texture cache; fnv-world groups references by mesh; meshview cell modes use it.
- 2026-12-03: Fly camera; renderer draws with any `Camera`.
- 2026-12-03: WTHR NAM0 is 10 colour types × 6 times (4 in 8 older records) × RGBA; order checked on
  real data (50/63 blue day skies, 56/63 darker nights). CLMT TNAM sun times are 10-minute units
  (e.g. sunrise 6-8, sunset 18-20).
- 2026-12-03: Sky and fog. WastelandNV's climate picks NVWastelandClear; noon sky renders (50,71,135),
  22:00 renders near black, scene brightness drops accordingly.
- 2026-12-03: CI caught a real race in fnv-jobs on Windows: results were published before the worker
  counted the job, so `stats().completed` could lag behind finished handles. Workers now count, then
  publish (SeqCst counters); 60/60 stress runs clean.
- 2026-12-03: EditorID index now parallel and deterministic (forms in ID order; on duplicate EditorIDs
  the higher form ID wins). 6 masters: 90,270 IDs, 2.74 s -> 1.61 s on this 2-core VM.
- 2026-12-03: Terrain texture layers: one alpha-blended batch per ATXT layer over its quadrant, opacity in
  vertex alpha, ascending layer order, only touched grid squares. FalloutNV.esm: 29,363 LAND, 63,240 layers,
  5.95M opacity entries, positions 0..288 (17x17), layer indices up to 5, opacities all within 0..1.
- 2026-12-03: Sky dome as a full-screen pass behind the scene (ray from the inverse view-projection),
  coloured from WTHR Horizon / Sky-Lower / Sky-Upper and the Sun colour (faded out at night). Frame
  uniforms now written from a fixed array (no per-frame allocation).
- 2026-12-03: First full Goodsprings render (owner's PC linked: assets for 7x7 cells pulled from the BSAs
  there, 592 files / 125 MB, rendered here; nothing committed). Found and fixed: `EditorMarker*` nodes
  (wireframe guides in effect meshes) are editor-only and now skipped. meshview gained `--eye X Y Z
  --look YAW PITCH` for fly-camera starts and screenshots. WastelandNV ground at Goodsprings is z~8300.
  Next visual gaps: sky too saturated vs the game's haze, effect meshes (light beams, dust) need their
  blend/shader flags, a few textures not found (4).
- 2026-12-03: Effect materials: NiAlphaProperty source/destination factors (flag bits 1-4 / 5-8, Gamebryo
  numbering) now pick a blend pipeline per mode (built on first use); additive glows (0x100D: src-alpha/one)
  fog towards black. BSShaderNoLighting falloff (cosines of start/stop angle, opacities) fades effects by
  view angle; unlit colour scales by the material emissive; material alpha scales opacity; untextured
  materials sample white (missing files keep the grey stand-in). Terrain layers had used flags 1 (= one/one,
  additive) by mistake; now 0xED. Unlit materials are fogged too.
- 2026-12-03: Clouds. meshes\sky\clouds.nif has four geometry children (CloudDome, HorizonLayerClear,
  HorizonLayerOvercast, LowerLayer) matched in order to WTHR DNAM/CNAM/ANAM/BNAM; drawn after the sky
  dome around the eye, depth off, unfogged, colour = texture x PNAM colour for the time of day x vertex
  alpha. The mesh's vertex RGB is red and unused (the sky shader takes only alpha). Unused layers in
  NVWastelandClear point at sky\alpha.dds (transparent) with junk colours. Material uniform gained a
  uv offset + no-fog vector, visible to the vertex stage.
- 2026-12-03: Tests no longer leave folders in the temp dir: fnv-testkit::ScratchDir (unique, removed on drop
  even after a panic) used by the fnv-bsa, fnv-vfs and fnv-install tests.
- 2026-12-03: Terrain tiling from the game's rule: UV per vertex = fLandTextureTilingMult / 4 (shipped INI: 2,
  so 8 repeats per quadrant; 0 falls back to 16 with a warning in the game), restarting at each quadrant's
  south-west corner. INI reading moved into fnv-install::Ini (first occurrence of a key wins, like the
  profile-string lookup); Install keeps the parsed settings.
- 2026-12-03: fnvbench real/cell_index_falloutnv_esm: CellIndex over FalloutNV.esm p50 ~100 ms here.
- 2026-12-03: Normal maps + specular. Measured over 474k triangles of shipped meshes: the NIF array named
  "tangents" follows +V (dP/dv, mean cos 0.94) and "bitangents" follows +U, so they pack swapped (vertex
  locations 8 = along U, 9 = along V). Maps read DirectX-style (red +U, green +V), linear (non-sRGB) upload;
  normal-map alpha masks a Blinn-Phong highlight (material specular colour, glossiness exponent) for shader
  flag bit 0. Textures cache per (path, colour space).
- 2026-12-03: Milestones 2 and 3 sent to the owner for testing with the CI Windows artifact.
- 2026-12-03: fnv-records: GMST (type from the EditorID's first letter; DATA zstring or 4 bytes) and GLOB
  (FNAM s/l/f, FLTV always a float). FalloutNV.esm overrides 648 settings (458 f, 60 i, 130 s; no b/u),
  218 globals, TimeScale 30. Records crate gained its fuzz test.
- 2026-12-03: WEAP: DATA 15 bytes, DNAM 204 (shorter older layouts zero-filled with 0.1/0.5 s semi-auto
  delays, like the game; skill outside 32..=45 -> 45, non-resistance -> none, limb mult <= 0 -> 1), CRDT 16.
  502 weapons in the 6 big masters; 9mm Pistol 16 dmg / 13 rounds / 17 AP / min spread 0.7, Varmint Rifle
  18 dmg / 5 rounds. The field at DNAM+20 is 0 on these; min spread (+16) is the one in use.
- 2026-12-03: AMMO (DATA 13; DAT2 20, or 12 in 11 records: read what is there), ARMO (BMDT 8, DATA 12, DNAM 12
  or 4 in 21 older records), ALCH (DATA 4, ENIT 20, EFID/EFIT 20 pairs). 145 ammo, 485 armour, 251
  consumables in the large masters; Stimpak value 75, Leather Armor DT 6 / 15 lb.
- 2026-12-03: NPC_ (ACBS 24, DATA 11, DNAM 28, AIDT 20, SNAM/CNTO 8), CLAS (DATA 28, ATTR 7), FACT (DATA 4 or
  1, XNAM 12, RNAM + MNAM/FNAM rank titles), RACE (DATA 36, unused skill boost slots are -1). 4222 NPCs, 101
  classes, 772 factions, 31 races in the large masters. Doc Mitchell: level 1, 50 HP, SPECIAL 4/6/4/6/7/5/4,
  karma 500. Quirk: ~8% of untemplated NPCs carry a stray Charisma byte (43, 169, ...); kept as read.
- 2026-12-03: CREA (DATA 17: kind, combat/magic/stealth skill, health i16, damage i16, SPECIAL; NIFZ body parts)
  shares ACBS/AIDT/SNAM/CNTO/PKID parsing with NPC_ via ActorCommon. 2238 creatures; untemplated ones without
  a body are AudioTemplate* sound templates (by design) and 41 dead/disabled stand-ins.
- 2026-12-03: QUST: order-dependent subrecords (INDX stage > QSDT log entry > CNAM/SCDA/SCTX/SCRO; QOBJ
  objective > NNAM/QSTA). 637 quests, 1423 stages, 1359 log entries (1058 with result scripts), 1479
  objectives; stage indices unique per quest. DATA is 8 bytes (2 in two old records).
- 2026-12-03: CTDA as a shared Condition type (28 bytes; 20 in one old record: no run-on/reference; type byte
  bit 0 or-next, bit 2 global operand, top 3 bits comparison). DIAL, INFO (response lines TRDT+NAM1, begin/end
  result scripts split by NEXT), PERK (header DATA 5 or 4; effects PRKE..PRKF with DATA by type 0 quest / 1
  ability / 2 entry point), AVIF. 21,560 topics, 28,933 responses, 37,447 lines, 69,332 conditions, 8,651
  result scripts, 259 perks. Quirk: a few perks have an empty ability effect (PRKE then PRKF).
- 2026-12-03: Script listings. Statement heads (keyword or command) match the shipped SCTX line for line in
  11,207 of 11,213 FalloutNV.esm scripts (94,969 statements); the other 6 have stray junk lines (rows of = or
  -, ``) that the original compiler tolerated. Source quirks handled: `Ref. Command` and `.Command`. Form
  0x14 (the player reference) has no EditorID. fnv-records now reuses fnv-esm's EmbeddedScript.
- 2026-12-03: Sky dome from the game's own mesh: meshes\sky\atmosphere.nif (one AtmosphereDome shape) drawn
  around the eye; its vertex colours are weights (read as R horizon, G sky-lower, B sky-upper, inferred from
  how they run with elevation: R only below ~15 deg, B from ~7 deg up, and they sum to under 1 at the zenith, so
  the dome darkens overhead) and alpha fades it out below the horizon over the fog colour. The analytic
  gradient stays as the fallback when the mesh is missing. Sun is now an additive pass over the dome.
  To confirm against the game on the owner's PC: the R/G/B -> colour mapping.
- 2026-12-03: meshview loads the scene on a worker thread: the window opens at once (title shows
  "loading..."), then the GPU upload happens on the main thread when the data arrives. Fly mode's mouse
  look was turning the orbit camera instead of the fly camera; fixed. CI publishes a rolling `nightly`
  pre-release (owner-approved) that gets installed into the owner's MO2 tools folder. The windowed path
  cannot be exercised in the cloud workspace (no window surface under Xvfb); it is tested on the owner's PC.
- 2026-12-03: Script VM first slice. Facts from the original runner: digit-only literals are 32-bit integer
  operands, everything else doubles (so `7 / 2` = 3 but `var / 2` is a double division); int-int arithmetic
  stays integer, comparisons/logic give integer 0/1, `%` truncates both sides, no short-circuit; divide or
  mod by zero, operand underflow and leftover values stop the script run; operand stack 32; `if` keeps ten
  nested flags (active, branch-taken), skipped statements are not interpreted, once a branch ran later
  elseif conditions are not evaluated; `set` to short/long truncates, to a global stores a float. In real
  data an if/elseif/else jump of N lands on the next else/elseif/endif at index+N+1. Smoke test: all 66,203
  blocks/result scripts of FalloutNV.esm run in an empty world; only the 3 known broken `if`s halt.
- 2026-12-03: Programs + registry. FalloutNV.esm: 64,732 scripts compile (62,332 have no blocks: result
  scripts, most of them empty INFO begin/end pairs); block types by count: OnTriggerEnter 706, GameMode 663,
  OnActivate 526, OnDeath 415, OnLoad 333, OnAdd 201, OnHit 154, ScriptEffectStart 142.
- 2026-12-03: fnv-game. Original rules implemented: stage numbers are one byte; SetStage on an undefined
  stage does nothing; it starts the quest unless completed without repeat-stages (QUST flag 0x04), raises the
  current stage (never lowers; GetStage returns that), marks the stage done, then per log entry: skip if
  already logged (unless repeat-stages), check its conditions, log it, QSDT bit 0 completes / bit 1 fails the
  quest, run its result script on the player. VM change: the host owns script locals, so a stage result can
  write the calling quest script's variables mid-run. Real data (FalloutNV.esm): 436 quests; setting all 1,028
  stages runs every result script; 91 unimplemented commands called 1,889 times, led by SetObjectiveDisplayed
  411, SetObjectiveCompleted 233, Enable 117, RewardXP 111, Disable 107, UnLock 95, AddReputation 68.
  VCG01 stage 0's result stops VCG00 and sets fTimer 0.2 / bRunTimer 1 as its source says.
- 2026-12-03: Objectives. Original rules: states dormant/displayed/completed/completed+displayed; the Set
  commands do nothing on a completed quest; SetObjectiveDisplayed 1 on a not-displayed objective sets plain
  "displayed" (dropping a hidden completion) and starts the quest if it is not completed; SetObjectiveCompleted
  1 keeps the displayed bit; either command with 0 makes the objective dormant; CompleteAllObjectives has no
  completed-quest check; Get* give 0 for a missing objective. Unimplemented calls in the all-stages run fell
  from 1,889 to 1,139 (86 commands); conditions left: GetItemCount, GetScriptVariable.
- 2026-12-03: Reference state. Facts: Enable/Disable are ignored (warning) on a reference with an enable
  parent; they are queued until after the frame's scripts but GetDisabled already reports the queued state;
  Disable does nothing to an already disabled reference; destroyed is form flag 0x800000; XLOC is 20 bytes
  (level u8, key at 4, flags at 8 with bit 2 = leveled, 8 run-time bytes), 6 references in FalloutNV.esm have
  a 12-byte form; the locked bit is never set in files, loading an XLOC locks; Lock creates lock data, sets
  the level only if non-zero; UnLock needs existing lock data; both fail without a reference; GetLocked is 2
  for a broken lock. FalloutNV.esm: 662 locked references, 161 keyed, 26 leveled. All-stages run: 188
  references touched, unimplemented calls 1,139 -> 762 (81 commands).
- 2026-12-03: CompleteQuest and SetQuestDelay. There is no FailQuest command in the executable; quests fail
  only through a log entry's flag. Failing sets both the failed and completed flags and is ignored on a
  completed quest (so an entry flagged complete+fail completes). All-stages run: 80 commands / 741 calls left.
- 2026-12-03: Reputation. REPU DATA is one float (maximum; 13 in FalloutNV.esm, all with a name). Fame is
  type 1, infamy type 0, any other type fails the command. Adding clamps only to the maximum, removing only
  to 0. Sized bumps (1-5) read fReputationBumpVeryMinor/Minor/Average/Major/VeryMajor; none of these are GMST
  records in FalloutNV.esm, and only VeryMinor's executable default (1.0) is known. FalloutNV.exe's .text is
  encrypted on disk (Steam), so setting defaults cannot be extracted from code.
- 2026-12-03: Inventories. GetItemCount is 0 for a reference without a container and sums a form list's
  entries; AddItem with a form list adds the count of each entry, count 0 adds nothing, a leveled item is
  rolled at the holder's level (not done yet); RemoveItem takes at most what is held, per list entry.
  All-stages run: 77 commands / 684 calls left.
- 2026-12-03: Conditions with a subject. CTDA run-on 0 is the subject, 2 the reference named in the
  condition; quest log entry conditions are checked on the player (no target). Only GetScriptVariable is
  left unimplemented among the condition functions quest stages use.
- 2026-12-03: Reference script variables. A reference's variables are those of its base object's script
  (SCRI on the base record); GetScriptVariable/GetQuestVariable take a reference or a quest and a variable
  index, 0 when there is no script. All-stages run: no halted results, 0 missing condition functions,
  78 commands / 694 calls left (more calls than before because 7 results now run past the old stop).
- 2026-12-03: `fnvtool commands` counts every command call in every script of the load order.
  FalloutNV.esm: 14,476 scripts (all decode), 355 distinct commands, 67,753 calls; the 33 implemented ones
  used there cover 39.7% of calls. Most-used missing: EvaluatePackage 2,285, ShowMessage 1,713, GetDead 1,512,
  MoveToMarker 1,464, Activate 1,308, RewardXP 1,300, AddScriptPackage 1,192, SayTo 994, StartCombat 938,
  PlayGroup 864, GetSecondsPassed 821, ResetAI 711, SetActorValue 710, RemoveFromFaction 684,
  AddFormToFormList 651, Say 623, IsActionRef 614, MarkForDelete 601, KillActor 597, AddToFaction 543.
- 2026-12-03: Factions. Membership changes belong to the reference (the base record's SNAM list is the
  start). GetFactionRank is -1 for a non-member or non-actor. The original keeps a one-entry cache of the
  last GetInFaction (reference, faction) answer; not reproduced. Coverage of all script calls: 41.8%.
- 2026-12-03: Quest script scheduling. Each frame every running quest's script is offered a run; a countdown
  above zero is reduced by the frame time (which also accumulates as the script's seconds-passed) and blocks
  the run while above zero; after a run the quest delay, or fQuestScriptDelayTime when that is zero, is
  added and seconds-passed resets. Starting countdowns are staggered by a counter of loaded quest-type
  scripts (low 8 bits select halvings of the default). fQuestScriptDelayTime is not in FalloutNV.esm (5 s
  per the GECK documentation). A simulated minute at 60 fps over FalloutNV.esm: 6,984 script runs, at most 5
  in a frame, 6.8 microseconds per frame, no halts.
- 2026-12-03: fnvbench `real/game_new_falloutnv_esm` (33 ms here) and `real/game_tick_600_frames`
  (6.6 ms for 600 frames, 11 microseconds a frame); both need FNV_EXE as well as FNV_DATA.
- 2026-12-03: GetSelf returns 0 for a non-persistent reference whose base is an inventory type (ARMO, BOOK,
  INGR, LIGH, MISC, WEAP, AMMO, KEYM, ALCH, NOTE, LVLI, IMOD, CHIP, CCRD, CMNY; also CLOT/COBJ, unused in the
  masters). AddFormToFormList adds at the head and skips a form already listed. IsInList tests the
  reference's base object. GetRandomPercent is a uniform integer 0-99. Reference values travel through
  script doubles as the form ID's bits in the original; here they are the ID as a number.
- 2026-12-03: Presentation commands become events. PlaySound's second argument above 0 selects the
  interface-sound flag; ApplyImageSpaceModifier's strength defaults to 1; RemoveImageSpaceModifier ignores
  its strength argument. The all-stages run leaves 22 messages among 41 events.
- 2026-12-03: Locations. GetDistance answers the largest float when the references are not in the same
  interior cell or the same worldspace (and for a deleted target), measures disabled targets, and leaves the
  result untouched without a target. GetInCell compares EditorIDs: true when the reference's cell EditorID
  starts with the given cell's, ignoring case. Noting every reference's cell while loading takes
  Game::new on FalloutNV.esm from 33 ms to 61 ms.
- 2026-12-03: Moving references. The command table has one move command, named MoveToMarker with MoveTo as
  its short name (opcode 0x109E). It copies the target's position plus offsets, its cell and worldspace, its
  Z rotation, and clears X rotation; it does nothing for a dead player and refuses references that "cannot
  be moved" (rule not identified yet). GetPos/SetPos/GetAngle take the axis as the letter's character code;
  GetAngle converts radians to degrees.
- 2026-12-03: The owner stated the engine's targets (4K textures, realistic lighting and shadows, hundreds
  of NPCs in one area, no LOD pop-in, stable 60 fps minimum). Recorded in CLAUDE.md, docs/rendering.md
  (acceptance scenes) and a render track in this file.
- 2026-12-03: `meshview --bench`. Baseline on this cloud machine (llvmpipe, a CPU rasteriser, so only
  useful for comparing against itself): Goodsprings radius 3 at 1280x720 is 1,711 draw calls, 5,747
  instances and 2.46 M triangles a frame with nothing culled; mean 407 ms. The owner said to target their
  GPU; the benchmark log names the adapter when they run it.
- 2026-12-03: The owner's GPU is an RTX 5090. Frustum culling: the Goodsprings benchmark flight goes from
  2.46 M triangles and 1,711 draws a frame to 1.02 M and 1,406 in view on average. Draw calls barely fall
  because the 1,099 terrain batches are one per cell layer and most cells are in view: merging them is next.
- 2026-12-03: The benchmark also reports the CPU share of each frame (preparing and submitting), so the
  owner's run shows whether the CPU side or the GPU is the limit. Installed on the PC: build 73dcd6b with
  the "FNV Rewritten - Benchmark" MO2 entry.
- 2026-12-03: Perks. An actor keeps a rank per perk in two lists (its own and an alternate one selected by
  the commands' optional flag). AddPerk adds one rank while below the perk's rank count and returns the
  resulting rank; HasPerk is rank > 0.
- 2026-12-03: Cloud sessions can test Vulkan features: `apt-get update && apt-get install -y
  --no-install-recommends mesa-vulkan-drivers` adds lavapipe, and wgpu then picks "llvmpipe (Vulkan, Cpu)"
  instead of the GL backend. On it the Goodsprings flight spends 8.5 ms of CPU a frame preparing and
  submitting 1,406 draws (about 6 microseconds a draw): half the 60 fps budget on the CPU side alone, which
  is what the GPU-driven path removes.
- 2026-12-03: The owner added a goal: no loading screens except travel to DLC areas, with quests intact.
  Design recorded in docs/rendering.md: game logic keeps interiors as separate cells behind teleport doors;
  the engine pre-streams door destinations and swaps the active cell, so only the loading changes.
  Also: the renderer's shader is split into shared shading plus a "material source", and the device now
  reports whether the GPU-driven path's features are present (yes on lavapipe; `FNV_RENDER_PATH=classic`
  forces the per-draw path).
- 2026-12-03: GPU-driven drawing path (`fnv-render::driven`, `material_bindless.wgsl`). wgpu needs
  `enable wgpu_binding_array;` at the top of the shader, a full texture array in the bind group (unused
  places hold the white texture), and the INDIRECT_FIRST_INSTANCE feature for per-batch instance ranges.
  Both paths render Goodsprings bit-for-bit the same. CPU cost per frame on lavapipe falls from 13.1 ms to
  0.87 ms for the same 1,406 batches. The owner added a goal: any Nexus mod works unmodified and stays
  editable with community tools (docs/mods.md).
- 2026-12-03: The owner added a goal: Tale of Two Wastelands integrated, and massive overhauls (The
  Frontier, Fallout: New California) addable on top without issue. Recorded in docs/mods.md with what it
  demands: the script extender natively (TTW will not start without NVSE and JIP LN), scale without fixed
  limits, and exact behaviour. The engine never bundles TTW or Fallout 3 content.
- 2026-12-03: The owner added a goal: Fallout 4's workshop mode at some locations. Sketched in
  docs/workshop.md as an optional, original engine feature: locations and build catalogues are plugin
  data, scripts drive it through extender commands and events, vanilla is untouched when it is unused.
- 2026-12-03: Installed on the owner's PC: build b874580 (GPU-driven path). Their MO2 instance has 59 mods:
  a stability and fixes setup built on xNVSE-era plugins (JIP LN, JohnnyGuitar, ShowOff, kNVSE, lStewieAl's
  Tweaks, hNVSE, Unofficial Patch NVSE Plus and a set of NVSE fix plugins). Tale of Two Wastelands, The
  Frontier and New California are not installed there.
- 2026-12-03: Statement opcodes 0x1A/0x1B (`while`/`endwhile`) are in the original's statement table and
  its script runner keeps nesting counters for them, but the runner's statement handler does not act on
  them and shipped scripts never use them. The extender's loops are separate commands with their own
  expression encoding, so loop support belongs to the FNVSE64 work, from the extender's public
  documentation.
- 2026-12-03: Model loading split into `prepare` (CPU, any thread) and `upload` (GPU), the first piece of
  streaming. Goodsprings renders bit-for-bit as before.
- 2026-12-03: The owner added a goal: DLSS 5 with an in-game GUI to tune it. DLSS 5 (released September
  2026) is "3D-guided neural rendering" for RTX 50 series GPUs, integrated through NVIDIA Streamline, with
  model choice and Structure/Tone Intensity controls. Recorded in docs/rendering.md, including the risk
  that the public Streamline release did not yet document it in October 2026.
- 2026-12-03: `draw_scene` draws many models in one pass with opaque-then-blended ordering across models,
  tested against the same scene loaded as one model on both drawing paths.
- 2026-12-03: New crate `fnv-stream` (no new external dependencies). Streamer rules: request by ring around
  the camera's cell with job priority by ring; upload prepared cells nearest-first until the frame's byte
  budget is used (at least one); drop beyond radius + 1.
- 2026-12-03: Streaming a real exterior. `MeshCache` is now shared between threads; `fnv_nif::Batch` gained
  `surface_layer` (set for terrain texture layers) and the renderer a middle draw phase for it. Learned:
  with one model per cell the GPU-driven path gets slower than per-draw, because every model binds a full
  texture array; textures must be scene-wide before this goes to the owner's PC.
- 2026-12-03: `fnv_render::pool`: scene-wide texture pool and array (shader groups: 0 frame, 1 scene
  textures, 2 model materials). Learned: binding a 4096-texture array per model costs ~0.6 ms of CPU each
  in wgpu's tracking, so the array must be per scene, not per model.
- 2026-12-03: Texture index shared with loading threads; pins keep a texture alive between a worker's
  check and the upload (held by the pool if its last model is dropped meanwhile, swept once unpinned).
- 2026-12-03: Streamer cell cache and memory budget (`Update::cached`, `loaded_bytes`).
- 2026-12-03: Teleport doors. `XTEL` is always 32 bytes in the game and DLC (door, arrival position and
  rotation, flags; only flag bit 0 is used, on 5 doors). 1,378 doors; exterior doors are persistent, so
  they sit in the worldspace's persistent cell, not a grid cell: nearby doors must be found by position.
- 2026-12-03: Interiors behind nearby doors are loaded ahead (`Portals`); streaming rules made generic.
  Six interiors can be entered within one cell of Goodsprings' centre.
- 2026-12-03: `Travel` (space + streamer + portals + arrival cells) with door crossing.
- 2026-12-03: meshview uses `Travel`; doors are crossed with Enter in fly mode. Heading on arrival: the
  game's Z rotation is clockwise from north, the camera's yaw anticlockwise from east (yaw = 90 deg - Z).
- 2026-12-03: Activation. Rules learned: an `OnActivate` block replaces the default activation unless the
  script calls `Activate`; `Activate` without its flag skips the script, with it runs the block; the
  action reference stays until the next activation; nesting stops after 5 levels; the block takes no
  argument. Scripts now know what they run on through the frame, not a plugin-local form ID, so a script
  from one plugin can run on a reference from any other.
- 2026-12-03: Per-frame order learned: quests, then the interior or each loaded exterior cell's
  references, then the player; a disabled reference's script still runs.
- 2026-12-03: Script events and actor life. Learned: an event is stored under the form it is about and
  under "anything", and every bit is cleared once the script has run; event blocks therefore run on the
  script's next turn, not at once. A guess that placed actors use record flag 0x200 for "starts dead"
  was wrong: the real-data test found no such flag on any of the 6,385 placed actors, and it was removed.
- 2026-12-03: MarkForDelete, script packages, RewardXP. A scripted package tells the actor's script
  PackageChange about the package it replaces and PackageStart about itself.
- 2026-12-03: The owner pointed to the Fallout 3 decompilation (momusdigital/f3_decomp, PC 1.7.0.3); noted
  in CLAUDE.md as a second, clean-room reference for TTW's Fallout 3 content and for cross-checking.
- 2026-12-03: CI on Windows failed once (026d289, a commit that did not touch rendering) with an access
  violation inside the `fnv-render` test process; the next run passed. No `unsafe` of ours is involved,
  so it is in the graphics stack; the likely trigger is many devices created at once by parallel tests
  on the runner's software adapter. GPU tests now take turns. Watch for a repeat: if it recurs with one
  device at a time, it needs a minimal reproduction and a report upstream.
- 2026-12-03: Actor value table. `Program::for_each_call` now passes each call's arguments.
- 2026-12-03: Actor base values, GetActorValue, SetActorValue. Records can hold attributes above 10 and
  skills above 100; the range belongs to reading the value, not to the data.
- 2026-12-03: Lighting templates. `LGTM` `DATA` is 40 bytes like `XCLL`; `LNAM` bits pick per part
  (ambient 1, directional 2, fog colour 4, fog near 8, fog far 0x10, light rotation 0x20, clip distance
  0x80, fog power 0x100; 0x40 taken as the directional fade by its place in the list, not yet seen read).
- 2026-12-03: Scene drawn in HDR and resolved. Reference picture for later comparisons is now made with
  the resolve pass (old pictures differ by up to 3/255 and in alpha).
- 2026-12-03: Motion vectors. Convention: a pixel at `uv` was at `uv - motion` the frame before (x right,
  y down, in screen sizes), jitter excluded.
- 2026-12-03: Normal and albedo targets; `--show` in the viewer.
- 2026-12-03: Viewer and game state joined: `Travel::loaded_cells` feeds `Game::set_loaded_cells`.
- 2026-12-03: 4641e39 was pushed with a failing `fnv-stream` test (its new assertion needed a grid
  position the test world lacked): the local check printed the failure count but the commit was chained
  after it regardless. Fixed in the next commit; from now on the commit command only runs if the count is 0.
- 2026-12-03: Background motion vectors (the sky turns with the camera and ignores its movement).
- 2026-12-03: Jitter support. With HDR colour, depth, motion, normals, albedo and jitter the renderer now
  produces every input docs/rendering.md lists for DLSS; what remains is the SDK side (`fnv-dlss`) and
  the in-game panel, which need the owner's NVIDIA SDK access.
- 2026-12-03: `LIGH` parser. `DATA` is always 32 bytes; flags in use: dynamic, flicker, flicker slow,
  pulse, pulse slow. Windows CI gives 6e-8 where a still background's motion is 0: tests compare with a
  tolerance now.
- 2026-12-03: Cell light lists.
- 2026-12-03: Point lights. New reference picture (Goodsprings by day changes in 2,691 bytes: lamps near
  the camera).
- 2026-12-03: Tiled point lights; `PointLight` moved to `fnv_render::lights`.
- 2026-12-03: `meshview --cell` carries the cell's lights too. Looked at Goodsprings at 22:00 on the cloud
  data: the saloon front and the houses are lit warmly by their lamps against the dark terrain, nothing
  blown out. Interiors cannot be judged here (most interior meshes are not in the cloud copy).
- 2026-12-04: Point-light attenuation confirmed from the game's shaders (`.sdp`: a list of named compiled
  DirectX 9 shaders, each with a constant table naming its inputs, e.g. PSLightPosition, PSLightColor).
- 2026-12-04: First run on the owner's PC (numbers in the render track). Their report: doors were black
  holes. Cause: references of a worldspace's persistent cell (every door that leads somewhere, and more)
  were never drawn. That cell is the CELL directly among the worldspace's children, outside the blocks of
  grid cells, and it stores a grid position of (0, 0) that is not its place (it was wrongly entered as the
  cell at 0,0 until the real one replaced it). Its references are now listed with the grid cell under
  them: 376 of 376 Mojave doors.
- 2026-12-04: Fog follows the game's curve: share of fog = clamp((d - near) / (far - near), 0, 1) ^ power,
  with the power from the weather (FNAM: day and night) or the cell (XCLL / template); the shaders get
  (far, far - near, power) and mix the lit colour towards the fog colour. Powers in the data: cells mostly
  1.0 (0.5 to 2.0), weathers mostly below 1 (0.35 to 0.6), which thickens the haze early. The original
  measures the distance per vertex; here per pixel. A stored power of zero is taken as 1 (unverified).
- 2026-12-04: Editor markers are not drawn, by the game's own test on the base object: its built-in marker
  statics (form IDs 0x01-0x06, 0x10, 0x12, 0x15, 0x23, 0x24, 0x32-0x34, 0x3B: X, heading, map, audio,
  travel... markers), the prison marker door (0x04), activators whose model is `EditorMarker.nif`, lights
  without a model and idle markers. Their meshes (`markerx.nif` and others) ship in the archives with no
  `EditorMarker` node, so they would show once the persistent cell's references were drawn (9 in
  Goodsprings' cell, 91 in the busiest interior).
- 2026-12-04: Sun specular as the game's lit shaders draw it: Blinn-Phong, half vector from the eye and
  light directions, exponent = the material's glossiness (the "Toggles" constant's third value),
  masked by the normal map's alpha, in the light's colour times the light's fourth value (the
  material's specular colour is never used: no shader takes one), saturated, and faded by
  saturate(N.L + 0.5) where N.L is at most 0.2 (so a dim highlight remains to N.L = -0.5). Toggles also
  holds: vertex colours on (x), fog on (y), alpha-test reference (w). Picture: more surfaces carry a
  highlight (their meshes had a dark specular colour), most visible on poles and the windmill.
- 2026-12-04: Animation clips in meshes are read and sampled (`fnv_nif::anim`). Facts: a clip's
  controlled block is interpolator, controller, priority (u8), then node name, property type, controller
  type, controller ID and interpolator ID as string indices; after the stop time come the manager, the
  accumulation root name and (streams 29+) a u16 count of note links. Interpolator fields hold +-FLT_MAX
  when unset (both signs occur). Quadratic float keys are (time, value, in tangent, out tangent) and
  play as Hermite curves from key 0's out tangent to key 1's in tangent. XYZ rotation keys combine as
  a quaternion turning about X first, then Y, then Z (taken from a low-confidence part of the reference:
  check that doors swing the right way). Key use in the game: XYZ quadratic 15,614, scale quadratic
  11,112, linear moves 8,865, XYZ linear 1,816, quaternion linear 1,327, TBC under 200 of each kind
  (sampled with Kochanek-Bartels tangents, an approximation), no quadratic quaternions. Also: 27
  meshes (trigger boxes, interface tests) use older streams 14 and 21: node flags are u16, materials
  carry ambient and diffuse first and no emissive multiplier, lighting shaders lack refraction
  (stream 14) and parallax (before 25), unlit shaders lack falloff (before 27). One collision box is
  file version 20.0.0.4 and is still not read. Every other mesh parses: 20,745 of 20,746.
- 2026-12-04: Meshes split into still and moving parts by the nodes their clips drive. The Goodsprings
  house door's `Open` clip turns its leaf node -105 degrees about Z over one second (`Close`: back over
  0.97 s).
- 2026-12-04: Doors swing. Cells list their doors with an `Open` clip; the viewer opens them with Enter
  and crosses when open. Seen on the Goodsprings house door: the leaf turns inward and vanishes behind
  black geometry the building has just inside the doorway (the original never shows it open: its
  exterior doors load a new cell instead), which the portal step has to deal with.
- 2026-12-04: Exterior doors sit on solid walls: behind the Goodsprings house door (a door of the
  Prospector Saloon building) the saloon mesh's wall continues 8 units back with a black-painted
  doorway in its texture; there is no hole to look through.
- 2026-12-04: Interiors show through the doorway. Checked in the cloud with the Goodsprings house door
  and its interior's 165 meshes and 214 textures fetched from the owner's PC for the test (not kept in
  the repository): the hallway lines up with the doorway from the side and from in front, lit by its
  own lights; the far door swings open with the near one.
- 2026-12-04: Skinning blocks read (instance with body parts, skin data with per-bone rest transforms,
  spheres and weights, partitions with vertex map, weights, strips and bone indices). Once, the
  real-data run on the owner's PC decoded one mesh wrongly and the next run of the same binary did
  not: a read through the PC's shared folder returned bad bytes (zlib checksums are not verified, as
  in the game, so such corruption shows as a size mismatch); watch for it.
- 2026-12-04: Skinning formula checked on the game's meshes: a vertex is stored in the skin's space and
  goes to the world as the weighted sum of bone_world * bone_transform * v; the skin data's own
  transform (skeleton root's parent to skin) is not applied to vertices (applying it put armour
  ~112 units off). 95% of skinned shapes rest exactly where their own bone nodes put them.
- 2026-12-04: Owner: the door opened and the room showed, but walking in did nothing. Cause: the doorway's
  sides were set from the camera, so the side test flipped with the camera and never saw a crossing.
  Its sides now come from where the game puts a traveller coming back out (the far door's arrival
  point).
- 2026-12-04: Characters assembled from their records (`fnv_world::actor`) and placed in cells posed
  at rest. Characters made from levelled lists name `marker_creature.nif` as their own skeleton:
  their appearance comes from the list's characters. Biped slot numbering confirmed (0 head, 1 hair,
  2 upper body, 3/4 hands ... 19). Many placed characters start disabled (the saloon: 2 of 8 shown).
- 2026-12-04: Measured the owner's full MO2 order with The Frontier, New California, Long 15 and Dry
  Wells: every plugin and archive opens, 1.7 M forms indexed in 3.5 s on their PC.
- 2026-12-04: Mod Organizer 2 profiles without MO2's VFS (`--mo2`): mods layered by `modlist.txt`
  (first line highest priority; `+` enabled, `-` disabled, `*` not MO2's), `overwrite` on top.
- 2026-12-04: A nested call's size field (after its opcode) is the length of its argument bytes,
  count included: skipping by it decodes 993 more of the quest mods' scripts with no new errors.
- 2026-12-04: NVSE user-defined functions: `Begin Function` (block 0x0D) carries a version byte (1),
  a parameter count, per parameter a local index (u16) and variable type (u8: 0 float, 1 int,
  2 string, 3 array, 4 ref), then a count and that many local indices (u16; meaning not yet
  known). Undecoded mod scripts 88 -> 3.
- 2026-12-04: Characters in the saloon. Dismemberment caps are whole shapes whose partitions are all
  body parts 100–199 (limb caps) or 200–299 (body caps); the game shows them only once a limb is cut.
  Head parts: eyes, mouth, teeth and tongue have a root rotation undoing the head bone's rest rotation;
  hair, brows and beards are in the model's axes (one hair has a root turn its shapes undo); at rest
  both sit at the head bone in the model's axes. The FaceGen node goes under the head bone with no
  offset and an identity rotation.
- 2026-12-04: Character animation tracks are `NiBSplineCompTransformInterpolator`s (52 of 60 tracks
  in `mtidle.kf`): clamped uniform cubic B-splines over the basis data's control point count, i16
  control values scaled by per-part offset and half range. The clip's accumulation root (`Bip01`)
  is left at identity; the `Bip01 NonAccum` track holds the body's full offset from the ground.
- 2026-12-04: B-spline handles mark an unanimated part with 0xFFFF in the game's files. Sequences in
  Bethesda stream 24–28 (Dead Money's hologram idles) end with a single animation-notes link, not a
  list.
- 2026-12-04: SMP physics format (owner's request): a mesh links its physics XML with the root's
  `NiStringExtraData` "HDT Skinned Mesh Physics Object"; `<system>` is read top to bottom with
  scoped defaults; numbers may use a comma; vectors are x/y/z attributes. New crate `fnv-physics`
  (std only).
- 2026-12-04: Wind: the game takes the weather's wind speed (DATA byte 0, as a fraction of 255),
  blends it with the next weather's by the transition, and passes it with a fixed direction to the
  shaders and to Havok's wind listener; indoors it is zero.
- 2026-12-04: Content sets: `.cset` files name a mod's plugins and archives; the engine finds the
  player's own copies (Data, MO2 mods even when disabled, `content/<id>`) and loads complete sets
  as part of the game. The Frontier and Dry Wells ship loose files beside their plugins (no BSA),
  so a set's folder joins the Data folder, not just its archives.
- 2026-12-04: Script commands `GetIsID`, `GetIsReference` (and their conditions), `SetAngle`,
  `SetRestrained`, `SetUnconscious` (+ `GetRestrained`, `GetUnconscious`), `AddNote`, `GetHasNote`,
  `SetEssential` (on the base: every actor placing it follows, as in the original). Over the
  owner's load order with the quest mods, 70 of 791 used commands were implemented (63.6% of
  184,154 calls); the largest missing ones are AI and dialogue (`EvaluatePackage`, `SayTo`,
  `Say`, `PlaceAtMe`, `StartCombat`).
- 2026-12-04: Characters pose without per-frame allocation once warmed up: pose, palette and
  physics buffers live with each character, the visible list reuses its storage, bone lookups by
  name no longer build a lower-case copy, a bone's binding is resolved to skeleton indices once,
  and physics placing a bone no longer allocates a marker per node. Characters are posed by
  `fnv_jobs::frame::FramePool`: threads kept between frames claim chunks of the frame's items
  from a counter (benchmark `jobs/frame_pool_300_items`: 0.017 ms of overhead for 300 items).
- 2026-12-04: MO2 entries restored with MO2 closed (its INI keeps `customExecutables` as `N\\key=`
  lines with `size=`; a backup sits beside it); latest nightly unpacked into the tools folder.
- 2026-12-04: `GetOpenState`/`SetOpenState`: references start open from `REFR` `XACT` (flags 1 use
  default, 2 activate, 4 open, 8 open by default; the game keeps the low byte). The shipped
  masters have 427,869 references with no flags and 255 with 13 (placed open).
- 2026-12-04: `ResetQuest`, `ForceActiveQuest`, `RewardKarma`. Karma's limits are the game
  settings `iKarmaMin`/`iKarmaMax` (-1000/1000; named in the executable at 0x01050F7C/0x01050F88;
  `iKarmaChangeThreshold` 250 picks the big or small karma message); the message and sound come
  even when karma is already at its limit.
- 2026-12-04: Doors scripts open or close (`SetOpenState`) swing in the viewer: the game reports
  `Event::OpenStateChanged` only on a real change and the viewer plays the door's clip. Found
  that the tests for restrained/unconscious, notes, open state and karma had not been added
  (an edit's anchor no longer matched after formatting); added them now. Doors placed open (or
  that the game has open) are shown fully open when their cell arrives. Activating a door that leads
  nowhere swings it in the game's state (open if closed, closed if open, as the original's door
  activation does); doors that lead somewhere stay as they are.
- 2026-12-04: `SetGhost`, `SetAlly`, `SetEnemy`. Faction combat reactions are 0 neutral, 1 enemy,
  2 ally, 3 friend; changing one keeps a record relation's disposition modifier, and a neutral
  reaction is never added as a new relation (as the original's `SetFightReaction`).
- 2026-12-04: Expression numbers read as far as their number text goes (C conversion rules): the
  GECK compiles a comma typed between conditions into tokens like `1,`, and The Frontier ships
  two such scripts, which now decode. Over the owner's load order with the quest mods: 1 of
  36,644 scripts left undecoded (an xNVSE-only form in Unofficial Patch NVSE Plus); 88 of 791
  used commands implemented, covering 69.3% of calls.
- 2026-12-04: xNVSE expression arguments (a vanilla command's argument written in parentheses,
  compiled as `FF FF`, a length counting itself, the extender's expression) are kept as
  `Arg::Extended`. Every one of the 36,644 scripts in the owner's load order with the quest mods
  now decodes. Next on this track: evaluate the extender's expression format.
- 2026-12-04: Actor value damage: `DamageActorValue`, `RestoreActorValue`, `GetBaseActorValue`,
  `GetHealthPercentage` (health now / base, 1 with no base). Damage is kept apart from the base;
  sizes are used except for values flagged 0x200 (radiation, hunger, thirst, sleep), values
  flagged 0x100 (AI attributes) are never damaged, restoring stops at the base, health at zero
  kills. Not yet: the original's difficulty scaling of health damage, the per-call limit for
  values flagged 0x20, and death being decided in the actor's own update rather than at once.
- 2026-12-04: On-screen text: prompts and frame times drawn over the picture with the engine's own
  bitmap font (no font files or crates); nothing allocated per frame once the glyph buffer has grown.

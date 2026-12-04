# Rendering, performance and visual options

Status: design, 2026-12-03.

## Priorities, in order

1. **Performance and stability.** No stutter, no crashes, no memory creep over long sessions.
2. **Faithful by default.** The default preset looks like New Vegas at its best: same art direction,
   palette, sepia-and-dust grading, sky colours and weather moods, only cleaner.
3. **Modern options on top.** Every enhancement below is an independent setting with an off switch,
   grouped into presets. Nothing changes gameplay.

## The owner's targets (2026-12-03)

**Target machine: the owner's PC with an NVIDIA GeForce RTX 5090 (32 GB of video memory).** The engine is built for the owner first; tuning for
other hardware waits until the owner is satisfied with it on theirs.

Stated by the owner; every design decision is checked against them. Each has a test scene that must
hold a **stable 60 fps minimum** (99th-percentile frame time under 16.6 ms, no hitch over 33 ms) on
the owner's PC before the feature counts as done.

| Target | What it requires | How it is checked |
|---|---|---|
| **4K textures** | Texture streaming with a VRAM budget, mip-level residency by screen coverage, BC-compressed uploads off the main thread, no upload spikes. Works with 4K texture mods. | A cell re-textured at 4096² streams in while the camera flies through; frame time stays flat and VRAM stays inside the budget. |
| **Realistic lighting and shadows** | Clustered lighting for every placed light; cascaded sun/moon shadows; shadow-casting point and spot lights from an atlas with a per-frame budget; ambient occlusion; HDR. | Freeside and the Strip at night with all placed lights casting; a full day-night cycle in Goodsprings. |
| **Hundreds of NPCs in one area** | GPU skinning with instanced draws, animation sampling on worker threads with update rates by distance and visibility, AI/package and script work on a time budget, data-oriented actor storage. | 300 animated, AI-driven NPCs on screen in one exterior cell. |
| **No LOD pop-in** | One streaming system from full detail to distant terrain: cross-faded (dithered) LOD transitions, geomorphing terrain, HLOD for far cells, loads finished before an object can be seen at that detail. | A fast flight across the Mojave recorded and compared frame to frame: no object or terrain patch changes abruptly. |
| **No loading screens** (except travel to DLC areas) | See "No loading screens" below. | Walk from the Goodsprings street into the saloon, Doc Mitchell's house and the store and back out, repeatedly: the door opens and the player is inside with no loading screen and no frame over 33 ms. The same through the Strip gates and into a casino. |
| **Stable 60 fps minimum** | Everything in the rules below; frame pacing; no shader or asset hitches. | Every scene above, plus an 8-hour soak. |
| **Optimised, stable, organised** | The quality bar in `CLAUDE.md`. | CI benchmark gates, fuzzing, soak tests. |

### No loading screens (stated 2026-12-03)

The owner's goal: entering an interior from an exterior, or going back out, never shows a loading
screen; the only loading screens left are for travel to the DLC areas. **Quests must keep working
exactly as they do in the original.**

How, without breaking quests:

- **The game's logic does not change.** An interior stays its own cell, reached through its teleport
  door (`XTEL`), exactly as scripts, quest targets, map markers, AI packages and `GetInCell` /
  `GetInSameCell` / `GetDistance` expect. Cell attach and detach still happen, in the original
  order, with the same events (`OnLoad`, cell resets, `OnCellLoad`-style blocks, actors following
  the player through doors). Interiors are *not* stitched into the exterior world: that would move
  references and break scripts and mods.
- **What changes is when the data is loaded.** The destination of every teleport door near the
  player is loaded ahead of time on worker threads (records, meshes, textures at the right mip
  levels, collision, navmesh), prioritised by distance and by where the player is heading, and kept
  inside a memory budget. Activating the door then only swaps which cell is active: the door-opening
  animation and a short camera transition cover a swap that is already prepared.
- **Interiors look like part of the world** (owner, 2026-12-04: "doors swing open to the
  interiors... a part of the world while not breaking any quests and without any npcs missing").
  The door swings open with the game's own animation (the door mesh's `Open`/`Close` keyframe
  sequences), and through the open doorway the interior is already there: it is drawn as a
  *portal*, placed by the transform that maps its door onto the outside door, with its own
  lighting and fog, and visible only through the opening. The player walks through without a cut;
  looking back from inside shows the street the same way. Because the interior is seen through a
  portal and not built into the exterior, an interior larger than its building (most of them)
  never pokes through the walls, and no reference moves. Logically nothing changes: the player
  changes cell when crossing the door, with the same activation, `OnActivate` script blocks, locks,
  keys and events as the original, so a scripted or locked door behaves exactly as before (it does
  not open, or its script decides). People inside are drawn and simulated as the original does
  for a cell the player is about to enter, so nobody is missing when the door opens.
- **Exterior worldspaces linked by doors** (the Strip, Freeside, and the other walled-off
  worldspaces) are handled the same way: the far side of the gate is pre-streamed.
- **If a destination is not ready** (teleported by a script to somewhere far away, or a fast
  move through several doors), the transition holds on the door animation or a fade rather than a
  loading screen, and the benchmark counts it as a miss to fix.
- **Fast travel** uses the same streaming: the destination loads while the map closes and time
  passes; target: a fade, no loading screen.
- **Still a loading screen:** travel to the DLC areas (as the owner specified) and starting or
  loading a saved game.

This depends on the async streaming and memory-budget work in the render track, and on cell
attach/detach being modelled in `fnv-game` so the simulation side of a transition is exact.

### NVIDIA DLSS 5, with an in-game panel to tune it (stated 2026-12-03)

The owner's goal: DLSS 5 in the engine, and an in-game GUI to fine-tune it.

What DLSS 5 is (NVIDIA's announcement and developer notes, September-October 2026): "3D-guided neural
rendering", an AI pass that re-lights and re-materials the finished frame, for GeForce RTX 50 series
GPUs. It is an optional feature separate from the rest of the DLSS suite (Super Resolution, Multi Frame
Generation, Ray Reconstruction) and can be combined with them. Games integrate it through NVIDIA's
Streamline framework; developers choose among several models and adjust **Structure Intensity**
(high-frequency detail) and **Tone Intensity** (broader lighting and colour response).

What the engine has to provide:

- **The inputs.** Per frame: scene colour before tone mapping (HDR), depth, per-pixel motion vectors
  (camera and object motion, skinned characters included), sub-pixel camera jitter, exposure, and the
  G-buffer data the model is guided by (albedo, normals). The render graph is laid out to produce
  these from the start; the same buffers serve Super Resolution, frame generation and the engine's own
  TAA.
- **Streamline behind a small boundary.** Streamline is a C++ SDK that needs the native Direct3D 12
  or Vulkan device, queue and textures; wgpu can hand those over. This is the one place the engine
  needs `unsafe` and foreign code: a separate crate (`fnv-dlss`), loaded only on Windows when the
  libraries are present, with everything else free of it. Without the libraries, or on other GPUs,
  the engine runs unchanged and offers its own TAA and other upscalers.
- **Nothing of NVIDIA's in the repository.** The SDK and its DLLs are NVIDIA's, under their licence.
  They are not committed or redistributed here; the owner obtains them from NVIDIA and the engine
  loads them from a folder next to the executable.
- **The in-game panel.** Opened with a key at any time, changes apply live:
  DLSS 5 on/off; model (per NVIDIA's list, with separate choices for gameplay, dialogue and
  cinematics); Structure Intensity; Tone Intensity; Super Resolution mode and sharpness; Multi Frame
  Generation multiplier (or dynamic); Reflex; a split-screen or hold-to-compare view against the
  frame without DLSS 5; frame-time and latency read-outs; named presets saved to the engine's
  settings file.
- **Off in the faithful presets.** DLSS 5 changes lighting and materials, so it belongs to the
  enhanced presets and to the panel, not to "Vanilla".

Open risk, stated plainly: as of October 2026 the public Streamline release documented Super
Resolution, Frame Generation and Reflex but not yet a DLSS 5 programming guide, and independent
developers were asking NVIDIA how to get access. Until NVIDIA's SDK for it is available to this
project (the owner may need to apply through NVIDIA's developer programme), the engine builds
everything on its side (inputs, the `fnv-dlss` boundary with Super Resolution and Frame Generation,
the panel) so that DLSS 5 itself is a small last step.

The panel is the engine's own overlay (drawn by the renderer, not the game's XML menus), and is the
start of a general graphics settings panel.

These are capabilities of the engine. The **default look stays faithful** to the original; realistic
lighting and shadows are on in the "Vanilla+" and "Enhanced" presets and can be switched per feature.

## Frame-time budget and performance rules

- Target: a stable 60 fps minimum on the owner's GPU at the owner's resolution with everything in
  the targets above switched on. Other hardware classes come later. Every preset has a measured
  frame budget per pass, and CI fails a benchmark scene that regresses by more than 5%.
- Measured with `meshview --bench` (a timed camera flight, each frame waited for on the GPU), which
  reports p50/p95/p99/max frame time and whether the 60 fps budget is met.
- **Nothing blocks the main thread on I/O.** Cell, mesh, texture and sound loading are async on a
  job system with priorities based on distance and view direction. Missing data shows a lower LOD,
  never a hitch.
- **Data-oriented hot paths.** Records are decoded once into compact structs; per-frame work runs on
  flat arrays across worker threads (culling, animation, AI updates, particle simulation).
- **GPU-driven rendering.** GPU culling (frustum + Hi-Z occlusion), multi-draw indirect, bindless
  textures where supported, persistent instance buffers. Draw-call count stays flat as view
  distance grows.
- **Bounded memory.** Texture and mesh residency budgets with LRU eviction; streaming adjusts to
  VRAM size. Long-session soak tests (8 h scripted wander) gate releases.
- **Shader stutter is a bug.** All pipelines are known from the asset set, compiled ahead of time
  and cached on disk at first launch with a progress bar.
- **Always measurable.** Built-in overlay with CPU/GPU timings per pass, plus Tracy profiler support.

## Architecture

wgpu (Vulkan / D3D12 / Metal) with a render graph. Clustered forward+ for opaque geometry, which
keeps FNV's many small lights cheap and handles transparency and MSAA cleanly. HDR throughout,
then tone mapping and the game's own image-space grading (`IMGS`/`IMAD`) applied faithfully on top.

**Materials.** FNV's shader properties (diffuse, normal, glow, environment map, parallax flag) map
to an extended material model. A "physically based" lighting option reinterprets the same textures
with energy-conserving specular. Vanilla lighting mode reproduces the original specular look.

## Visual feature list (each one optional)

| Feature | Approach |
|---|---|
| **Shadows** | Cascaded shadow maps from sun and moon with stable cascades and PCSS soft edges; shadow-casting point and spot lights with an atlas and per-light budget; contact shadows for small detail. |
| **Ambient occlusion** | GTAO, with a cheaper SSAO fallback. |
| **Global illumination** | Screen-space indirect light first; probe-based diffuse GI later (baked per cell + dynamic sky term). |
| **Volumetric clouds** | Raymarched cloud layer driven by each `WTHR` record's cloud textures and colours, so every vanilla weather keeps its character: dust storms, overcast, clear Mojave sky. |
| **Dynamic weather** | Weather transitions blend continuously (cloud cover, wind, fog density, wetness, sky colour) instead of crossfading. Adds wind-driven dust and sand, rain wetness and puddles, lightning, and haze tied to time of day. All of it is driven by the vanilla weather records, so weather mods still work. |
| **Atmosphere** | Physically based sky scattering tinted to match vanilla sky colours; volumetric fog and god rays from the sun through clouds and dust. |
| **Heat haze** | Screen-space refraction that ramps up with temperature (time of day + weather) over asphalt and sand, fading with distance. |
| **Parallax** | Parallax occlusion mapping for terrain and architecture when height data exists; generated height maps as an optional pre-processing step. |
| **Seamless LOD** | Unified streaming: full-detail cells near the player, merged HLOD meshes and impostors further out, terrain as a continuous geomorphing clipmap. No pop-in boundary, view distance set in km. Works with vanilla LOD data, and generates better LOD from the full meshes when asked. |
| **Vegetation** | GPU-instanced grass and trees, wind animation, distance fading. |
| **Water** | Screen-space reflections and refraction, depth-based colour, shoreline foam. |
| **Anti-aliasing and upscaling** | TAA with a sharpening pass; DLSS / FSR / XeSS where available; MSAA option for forward-pass purists. |
| **Post-processing** | Bloom, physically based depth of field (VATS, dialogue), motion blur (off by default), film grain and chromatic aberration (off by default), lens flare. |
| **Animation** | 120 Hz+ animation sampling decoupled from frame rate, proper interpolation and blending, inverse kinematics for feet on slopes and hands on weapons, smoother first-person transitions. Same animation files, so animation mods work. |
| **Displays** | Ultrawide with correct HUD placement, uncapped and VRR frame rates, HDR10 output, FOV slider. |

## Presets

- **Vanilla**: the original look and draw distances, rendered cleanly at high frame rates.
- **Vanilla+**: vanilla look with modern shadows, AO, AA, seamless LOD and a longer view distance.
- **Enhanced**: everything on: volumetric clouds, dynamic weather, heat haze, parallax, GI.
- **Custom**: every feature on its own toggle, each one showing its measured cost.

## Order of work

1. Static mesh rendering, DDS textures, camera (Milestone 2).
2. Cells, terrain, sky with vanilla weather (Milestone 3) on the GPU-driven pipeline from day one.
3. Job system, async streaming, pipeline cache, timing overlay.
4. Shadows, AO, TAA/upscalers.
5. Seamless LOD and HLOD generation.
6. Volumetric clouds, dynamic weather, atmosphere, heat haze.
7. Parallax, water, vegetation, GI.

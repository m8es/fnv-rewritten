# Rendering, performance and visual options

Status: design, 2026-12-03.

## Priorities, in order

1. **Performance and stability.** No stutter, no crashes, no memory creep over long sessions.
2. **Faithful by default.** The default preset looks like New Vegas at its best: same art direction,
   palette, sepia-and-dust grading, sky colours and weather moods, only cleaner.
3. **Modern options on top.** Every enhancement below is an independent setting with an off switch,
   grouped into presets. Nothing changes gameplay.

## Frame-time budget and performance rules

- Targets: 60 fps at 1440p "High" on a mid-range GPU (RTX 3060 / RX 6700 class); 144 fps+ at
  "Vanilla+"; minimum spec runs "Vanilla" at 60 fps. Every preset has a measured frame budget per
  pass, and CI fails a benchmark scene that regresses by more than 5%.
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

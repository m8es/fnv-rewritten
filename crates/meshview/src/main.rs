//! meshview: view a mesh, a cell, or a block of exterior cells from the
//! game's data. Milestones 2 and 3.
//!
//! ```text
//! meshview [--data DIR] <MESH>                      one mesh
//! meshview [--data DIR] --cell <EDID>               an interior or exterior cell
//! meshview [--data DIR] --exterior X Y [--radius R] [--world EDID]
//!                                                   exterior cells around grid X,Y
//!                                                   (default world WastelandNV, radius 1)
//!          --mo2 DIR [--profile NAME]               layer a Mod Organizer 2 instance's enabled
//!                                                   mods over the Data folder and use its
//!                                                   profile's load order (default profile
//!                                                   Default); not needed when started from MO2
//!          --content DIR [--no-set ID]...           content-set folder (default: $FNV_CONTENT,
//!                                                   or `content` beside meshview); sets left out
//!          --hour H                                 time of day for exteriors (default 12)
//!          --weather EDID                           force a weather (default: the climate's most likely)
//!          --eye X Y Z [--look YAW PITCH]           start in fly mode at a world position,
//!                                                   heading YAW° (0 = east, 90 = north),
//!                                                   PITCH° up (default 0 0)
//!          --png OUT.png [--size WxH]               render once, offscreen
//!          --bench FRAMES [--to X Y Z] [--size WxH] time FRAMES offscreen frames while the
//!                                                   camera flies from --eye to --to (or,
//!                                                   without --eye, circles the scene) and
//!                                                   report frame times against 60 fps
//!          --show motion|normals|albedo             with --png: save that target of the scene
//!                                                   instead of the picture (motion: from
//!                                                   --to to --eye)
//!          --enter-door                             with --eye and --png: first go through
//!                                                   the nearest door within reach
//!          --open-door SECONDS                      with --eye and --png: swing the nearest
//!                                                   door within reach open for SECONDS
//!          --look-back                              with --enter-door: turn round to face
//!                                                   the door gone through, a few steps back
//!          --streaming                              with --bench on an exterior: start with
//!                                                   nothing loaded and stream cells in
//!                                                   during the flight, as the game will
//!
//! Exteriors are streamed: cells within --radius of the camera are loaded
//! on worker threads and follow the camera in fly mode.
//!
//! MESH: a path inside the game's archives, e.g.
//!       meshes\architecture\goodsprings\gsprospectorsaloon.nif
//!       or a .nif file on disk.
//!
//! Orbit mode (default): left-drag orbits, wheel zooms, R resets.
//! F toggles fly mode: W/A/S/D move, Q/E down/up, Shift is faster,
//! left-drag looks around, wheel changes speed. Esc quits.
//! In fly mode, close to a door that leads somewhere, a prompt appears at the
//! top left (and in the title) and Enter swings it open and goes through
//! once it is open: no loading screen, the other side was loaded while you
//! approached. Below the prompt, frame times and the GPU; F1 hides the text.
//! ```
//!
//! Messages also go to `meshview.log` next to the executable, so a run
//! started from a launcher (such as Mod Organizer 2) that closes its
//! console still leaves a record.

#![forbid(unsafe_code)]

mod sim;

use fnv_install::{Install, InstallPaths};
use fnv_jobs::JobSystem;
use fnv_profile::Profiler;
use fnv_render::renderer::COLOR_FORMAT;
use fnv_render::{
    png, Camera, CloudLayer, Extra, FlyCamera, Fog, Gpu, Lighting, MeshInstances, Model,
    OrbitCamera, PreparedModel, Renderer, Sky, Target,
};
use fnv_stream::actors::ActorMotion;
use fnv_stream::doors::DoorMotion;
use fnv_stream::travel::{Limits, Travel};
use fnv_stream::world::GameWorld;
use fnv_stream::{Grid, CELL_SIZE};
use fnv_world::Space;
use std::collections::HashSet;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Instant;
use winit::application::ApplicationHandler;
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{Key, KeyCode, NamedKey, PhysicalKey};
use winit::window::{Window, WindowId};

/// The log file beside the executable, opened (and emptied) on first use.
fn log_file() -> Option<&'static std::sync::Mutex<std::fs::File>> {
    static FILE: std::sync::OnceLock<Option<std::sync::Mutex<std::fs::File>>> =
        std::sync::OnceLock::new();
    FILE.get_or_init(|| {
        let path = std::env::current_exe().ok()?.with_file_name("meshview.log");
        std::fs::File::create(path).ok().map(std::sync::Mutex::new)
    })
    .as_ref()
}

/// Write a line to stderr and to the log file.
macro_rules! log {
    ($($arg:tt)*) => {{
        let line = format!($($arg)*);
        eprintln!("{line}");
        if let Some(f) = log_file() {
            if let Ok(mut f) = f.lock() {
                use std::io::Write;
                let _ = writeln!(f, "{line}");
            }
        }
    }};
}

#[derive(Clone)]
enum View {
    Mesh(String),
    Cell(String),
    Exterior {
        world: String,
        x: i32,
        y: i32,
        radius: i32,
    },
}

#[derive(Clone)]
struct Args {
    data: Option<PathBuf>,
    /// A Mod Organizer 2 instance whose mods layer over the Data folder,
    /// and its profile.
    mo2: Option<PathBuf>,
    profile: Option<String>,
    /// The content-set folder, and sets the player left out.
    content: Option<PathBuf>,
    disabled_sets: Vec<String>,
    view: View,
    hour: f32,
    weather: Option<String>,
    png: Option<PathBuf>,
    /// Benchmark: number of frames, and where the flight ends.
    bench: Option<(u32, Option<[f32; 3]>)>,
    /// `--to`: where a benchmark flight ends, or where the camera was the
    /// frame before for a picture of the motion.
    to: Option<[f32; 3]>,
    /// Benchmark with cells streaming in during the flight.
    streaming: bool,
    /// Go through the nearest door before rendering a picture.
    enter_door: bool,
    /// Swing the nearest door open for this many seconds before rendering
    /// a picture.
    open_door: Option<f32>,
    /// After going through a door, turn round to face it.
    look_back: bool,
    /// Save one of the scene's extra targets instead of the picture.
    show: Option<Extra>,
    size: (u32, u32),
    /// Starting fly camera, if given.
    eye: Option<FlyCamera>,
}

fn parse_args() -> Result<Args, String> {
    let mut it = std::env::args().skip(1);
    let (mut data, mut mesh, mut png, mut size) = (None, None, None, (1280, 720));
    let (mut hour, mut weather) = (12.0f32, None);
    let (mut eye, mut look) = (None, [0.0f32; 2]);
    let (mut bench, mut to, mut streaming, mut enter_door) = (None, None, false, false);
    let (mut show, mut open_door, mut look_back) = (None, None, false);
    let (mut mo2, mut profile) = (None, None);
    let (mut content, mut disabled_sets) = (None, Vec::new());
    let float = |s: Option<String>, what: &str| -> Result<f32, String> {
        s.ok_or(format!("{what} needs a number"))?
            .parse::<f32>()
            .ok()
            .filter(|v| v.is_finite())
            .ok_or(format!("bad number for {what}"))
    };
    let (mut cell, mut exterior, mut radius, mut world) =
        (None, None, 1i32, "WastelandNV".to_string());
    let int = |s: Option<String>, what: &str| -> Result<i32, String> {
        s.ok_or(format!("{what} needs a number"))?
            .parse()
            .map_err(|_| format!("bad number for {what}"))
    };
    while let Some(a) = it.next() {
        match a.as_str() {
            "--data" => data = Some(PathBuf::from(it.next().ok_or("--data needs a folder")?)),
            "--mo2" => mo2 = Some(PathBuf::from(it.next().ok_or("--mo2 needs a folder")?)),
            "--profile" => profile = Some(it.next().ok_or("--profile needs a name")?),
            "--content" => {
                content = Some(PathBuf::from(it.next().ok_or("--content needs a folder")?))
            }
            "--no-set" => disabled_sets.push(it.next().ok_or("--no-set needs a set id")?),
            "--png" => png = Some(PathBuf::from(it.next().ok_or("--png needs a file name")?)),
            "--cell" => cell = Some(it.next().ok_or("--cell needs an EditorID")?),
            "--exterior" => {
                exterior = Some((
                    int(it.next(), "--exterior X")?,
                    int(it.next(), "--exterior Y")?,
                ))
            }
            "--radius" => radius = int(it.next(), "--radius")?.clamp(0, 8),
            "--world" => world = it.next().ok_or("--world needs an EditorID")?,
            "--hour" => {
                hour = it
                    .next()
                    .ok_or("--hour needs a number")?
                    .parse()
                    .map_err(|_| "bad --hour")?;
            }
            "--eye" => {
                eye = Some([
                    float(it.next(), "--eye X")?,
                    float(it.next(), "--eye Y")?,
                    float(it.next(), "--eye Z")?,
                ])
            }
            "--bench" => {
                bench = Some(
                    it.next()
                        .and_then(|v| v.parse::<u32>().ok())
                        .filter(|n| (1..=1_000_000).contains(n))
                        .ok_or("--bench needs a number of frames")?,
                )
            }
            "--streaming" => streaming = true,
            "--enter-door" => enter_door = true,
            "--open-door" => open_door = Some(float(it.next(), "--open-door")?),
            "--look-back" => look_back = true,
            "--show" => {
                show = Some(match it.next().as_deref() {
                    Some("motion") => Extra::Motion,
                    Some("normals") => Extra::Normals,
                    Some("albedo") => Extra::Albedo,
                    _ => return Err("--show takes motion, normals or albedo".into()),
                })
            }
            "--to" => {
                to = Some([
                    float(it.next(), "--to X")?,
                    float(it.next(), "--to Y")?,
                    float(it.next(), "--to Z")?,
                ])
            }
            "--look" => {
                look = [
                    float(it.next(), "--look YAW")?,
                    float(it.next(), "--look PITCH")?,
                ]
            }
            "--weather" => weather = Some(it.next().ok_or("--weather needs an EditorID")?),
            "--size" => {
                let v = it.next().ok_or("--size needs WxH")?;
                let (w, h) = v.split_once('x').ok_or("--size must look like 1280x720")?;
                size = (
                    w.parse().map_err(|_| "bad width")?,
                    h.parse().map_err(|_| "bad height")?,
                );
            }
            _ if mesh.is_none() => mesh = Some(a),
            _ => return Err(format!("unexpected argument {a}")),
        }
    }
    let view =
        match (mesh, cell, exterior) {
            (Some(m), None, None) => View::Mesh(m),
            (None, Some(c), None) => View::Cell(c),
            (None, None, Some((x, y))) => View::Exterior {
                world,
                x,
                y,
                radius,
            },
            _ => return Err(
                "usage: meshview [--data DIR] (<MESH> | --cell EDID | --exterior X Y [--radius R] \
                        [--world EDID]) [--png OUT.png] [--size WxH]"
                    .into(),
            ),
        };
    Ok(Args {
        data,
        mo2,
        profile,
        content,
        disabled_sets,
        view,
        hour,
        weather,
        png,
        bench: bench.map(|frames| (frames, to)),
        to,
        streaming,
        enter_door,
        open_door,
        look_back,
        show,
        size,
        eye: eye.map(|p| FlyCamera {
            position: p.into(),
            yaw: look[0].to_radians(),
            pitch: look[1].to_radians().clamp(-1.5, 1.5),
            fov_y: 50f32.to_radians(),
        }),
    })
}

/// Everything needed to (re)build the model on any device.
struct Source {
    /// Geometry drawn once (a single mesh, or terrain).
    batches: Vec<fnv_nif::Batch>,
    /// Cell references grouped by mesh, drawn with GPU instancing.
    instanced: Vec<fnv_world::scene::Instanced>,
    /// Sky and lighting for cells; `None` uses neutral studio lighting.
    sky: Option<fnv_world::sky::SkyState>,
    /// Draw the sky dome (exteriors only).
    open_sky: bool,
    /// The weather's cloud layer textures.
    cloud_textures: [Option<String>; 4],
    files: Files,
    /// For a streamed scene: where streaming starts and how far it
    /// reaches (exteriors), and the space it starts in.
    stream: Option<(Grid, i32)>,
    space: Option<Space>,
    /// The lights placed in the cells that are loaded as one model.
    lights: Vec<fnv_render::PointLight>,
    /// The game's executable, if it was found: its command tables let
    /// scripts run (see [`sim`]).
    exe: Option<PathBuf>,
}

/// Where a source's files come from.
enum Files {
    Own(fnv_vfs::Vfs),
    /// An exterior world, whose cells are streamed.
    World(Arc<GameWorld>),
}

impl Files {
    fn vfs(&self) -> &fnv_vfs::Vfs {
        match self {
            Files::Own(vfs) => vfs,
            Files::World(world) => world.vfs(),
        }
    }
}

fn load_source(args: &Args) -> Result<Source, String> {
    let install = Install::locate(&InstallPaths {
        data: args.data.clone(),
        mo2: args.mo2.clone(),
        profile: args.profile.clone(),
        content: args.content.clone(),
        disabled_sets: args.disabled_sets.clone(),
        ..Default::default()
    });
    if let View::Mesh(mesh) = &args.view {
        let on_disk = std::path::Path::new(mesh);
        // A loose file needs no install; textures then come from the install if found.
        let vfs = match &install {
            Ok(i) => i.vfs()?,
            Err(_) => fnv_vfs::Vfs::new(),
        };
        let bytes = if on_disk.is_file() {
            std::fs::read(on_disk).map_err(|e| format!("{}: {e}", on_disk.display()))?
        } else {
            if let Err(e) = &install {
                return Err(e.clone());
            }
            vfs.read(mesh)
                .map_err(|e| e.to_string())?
                .ok_or(format!("{mesh}: not found in the game's files"))?
        };
        let nif = fnv_nif::Nif::parse(&bytes).map_err(|e| format!("{mesh}: {e}"))?;
        return Ok(Source {
            batches: fnv_nif::flatten(&nif),
            instanced: Vec::new(),
            sky: None,
            open_sky: false,
            cloud_textures: Default::default(),
            files: Files::Own(vfs),
            stream: None,
            space: None,
            lights: Vec::new(),
            exe: None,
        });
    }

    let install = install?;
    let t = Instant::now();
    let lo = install.load_order()?;
    let vfs = install.vfs()?;
    let index = fnv_world::CellIndex::build(&lo).map_err(|e| e.to_string())?;
    let edids = lo.editor_id_index().map_err(|e| e.to_string())?;
    let find = |e: &str| {
        edids
            .get(&e.to_ascii_lowercase())
            .copied()
            .ok_or(format!("{e}: no such EditorID"))
    };
    let mut cells: Vec<(fnv_esm::GlobalFormId, Option<(i32, i32)>)> = Vec::new();
    let mut interior_light = None;
    let mut world_id = find("WastelandNV").ok();
    match &args.view {
        View::Cell(e) => {
            let id = find(e)?;
            let (o, r) = lo
                .get(id)
                .map_err(|e| e.to_string())?
                .ok_or("cell not defined")?;
            let c = fnv_records::Cell::parse(&r, o).map_err(|e| e.to_string())?;
            if c.is_interior() {
                interior_light = Some(
                    fnv_world::sky::interior_lighting(&lo, id)
                        .map_err(|e| e.to_string())?
                        .unwrap_or_default(),
                );
            }
            cells.push((id, c.grid.filter(|_| !c.is_interior())));
        }
        View::Exterior {
            world,
            x,
            y,
            radius,
        } => {
            let w = find(world)?;
            world_id = Some(w);
            for cy in y - radius..=y + radius {
                for cx in x - radius..=x + radius {
                    if let Some(c) = index.exterior(w, cx, cy) {
                        cells.push((c, Some((cx, cy))));
                    }
                }
            }
        }
        View::Mesh(_) => {}
    }
    if cells.is_empty() {
        return Err("no cells found there".into());
    }
    if let (View::Exterior { x, y, radius, .. }, Some(world)) = (&args.view, world_id) {
        // Cells are loaded by the streamer; only the sky is needed here.
        let (sky, cloud_textures) = exterior_sky(&lo, Some(world), args, &find)?;
        log!("indexed the load order in {:.2?}", t.elapsed());
        let world = GameWorld::new(lo, index, vfs, world, install.ini.land_uv_per_vertex());
        return Ok(Source {
            batches: Vec::new(),
            instanced: Vec::new(),
            sky,
            open_sky: true,
            cloud_textures,
            files: Files::World(Arc::new(world)),
            stream: Some(((*x, *y), *radius)),
            space: None,
            lights: Vec::new(),
            exe: install.exe.clone(),
        });
    }
    // An interior is loaded the way the game world loads it, characters
    // and swinging doors included, and its doors lead on.
    if let ([(cell, None)], Some(light)) = (cells.as_slice(), interior_light) {
        let edids = lo.editor_id_index().map_err(|e| e.to_string())?;
        let outside = edids.get("wastelandnv").copied().unwrap_or(*cell);
        let cell = *cell;
        log!("indexed the load order in {:.2?}", t.elapsed());
        let world = GameWorld::new(lo, index, vfs, outside, install.ini.land_uv_per_vertex());
        return Ok(Source {
            batches: Vec::new(),
            instanced: Vec::new(),
            sky: Some(fnv_world::sky::SkyState::from_cell(&light)),
            open_sky: false,
            cloud_textures: Default::default(),
            files: Files::World(Arc::new(world)),
            stream: Some(((0, 0), 1)),
            space: Some(Space::Interior(cell)),
            lights: Vec::new(),
            exe: install.exe.clone(),
        });
    }
    let cache = fnv_world::scene::MeshCache::default();
    let mut terrain = Vec::new();
    let mut groups: std::collections::BTreeMap<String, fnv_world::scene::Instanced> =
        Default::default();
    let mut lights = Vec::new();
    for (cell, grid) in &cells {
        let (found, stats) = fnv_world::scene::assemble_instanced(&lo, &index, &vfs, &cache, *cell)
            .map_err(|e| e.to_string())?;
        for light in fnv_world::scene::cell_lights(&lo, &index, *cell).map_err(|e| e.to_string())? {
            lights.push(fnv_render::PointLight {
                position: light.position.into(),
                radius: light.radius,
                color: light.color.into(),
            });
        }
        log!(
            "cell {cell}: {} references, {} placed, {} missing meshes",
            stats.references,
            stats.placed,
            stats.missing_meshes.len()
        );
        for g in found {
            match groups.get_mut(&g.path) {
                Some(existing) => existing.placements.extend(g.placements),
                None => {
                    groups.insert(g.path.clone(), g);
                }
            }
        }
        if let (Some((gx, gy)), Some(loc)) = (grid, index.land(*cell)) {
            let (o, r) = lo.record_at(loc).map_err(|e| e.to_string())?;
            let land = fnv_records::Land::parse(&r, o).map_err(|e| e.to_string())?;
            terrain.extend(fnv_world::terrain::land_batches(
                &land,
                *gx,
                *gy,
                0.0,
                install.ini.land_uv_per_vertex(),
                &mut |t| {
                    t.map_or([None, None], |t| {
                        fnv_world::scene::land_texture_paths(&lo, t)
                    })
                },
            ));
        }
    }
    let copies: usize = groups.values().map(|g| g.placements.len()).sum();
    log!(
        "loaded {} cells: {} unique meshes drawn {copies} times, {} terrain batches, in {:.2?}",
        cells.len(),
        groups.len(),
        terrain.len(),
        t.elapsed()
    );
    let open_sky = interior_light.is_none();
    let (sky, cloud_textures) = match interior_light {
        Some(l) => (
            Some(fnv_world::sky::SkyState::from_cell(&l)),
            Default::default(),
        ),
        None => exterior_sky(&lo, world_id, args, &find)?,
    };
    Ok(Source {
        batches: terrain,
        instanced: groups.into_values().collect(),
        open_sky,
        cloud_textures,
        sky,
        files: Files::Own(vfs),
        stream: None,
        space: None,
        lights,
        exe: None,
    })
}

/// The sky for an exterior: the worldspace climate's most likely weather (or
/// `--weather`), at `--hour`, and that weather's cloud textures.
fn exterior_sky(
    lo: &fnv_esm::LoadOrder,
    world: Option<fnv_esm::GlobalFormId>,
    args: &Args,
    find: &dyn Fn(&str) -> Result<fnv_esm::GlobalFormId, String>,
) -> Result<(Option<fnv_world::sky::SkyState>, [Option<String>; 4]), String> {
    let get = |id: fnv_esm::GlobalFormId| lo.get(id).ok().flatten();
    let climate = world
        .and_then(get)
        .and_then(|(o, r)| fnv_records::Worldspace::parse(&r, o).ok())
        .and_then(|w| w.climate)
        .and_then(get)
        .and_then(|(o, r)| fnv_records::Climate::parse(&r, o).ok());
    let weather_id = match &args.weather {
        Some(e) => Some(find(e)?),
        None => climate.as_ref().and_then(|c| {
            c.weathers
                .iter()
                .max_by_key(|w| w.chance)
                .and_then(|w| w.weather)
        }),
    };
    let Some((o, r)) = weather_id.and_then(get) else {
        return Ok((None, Default::default()));
    };
    let weather = fnv_records::Weather::parse(&r, o).map_err(|e| e.to_string())?;
    let sun = climate.map_or([6.0, 8.0, 18.0, 20.0], |c| c.sun_times);
    log!(
        "sky: weather {} at {:.1}h",
        weather.editor_id.as_deref().unwrap_or("?"),
        args.hour
    );
    Ok((
        Some(fnv_world::sky::SkyState::from_weather(
            &weather, sun, args.hour,
        )),
        weather.cloud_textures,
    ))
}

/// Pack the scene's meshes and read its texture files: all the CPU and
/// disk work of loading, done off the window's thread.
fn prepare_model(src: &Source) -> PreparedModel {
    let identity = [fnv_render::camera::Mat4::IDENTITY];
    let transforms: Vec<Vec<fnv_render::camera::Mat4>> = src
        .instanced
        .iter()
        .map(|g| {
            g.placements
                .iter()
                .map(|p| fnv_render::camera::Mat4::from_cols_array(&p.to_cols_array()))
                .collect()
        })
        .collect();
    let mut meshes = vec![MeshInstances {
        batches: &src.batches,
        transforms: &identity,
    }];
    for (g, t) in src.instanced.iter().zip(&transforms) {
        meshes.push(MeshInstances {
            batches: &g.batches,
            transforms: t,
        });
    }
    fnv_render::prepare(&meshes, &mut |tex| read_texture(src, tex)).with_lights(src.lights.clone())
}

/// Bytes of loaded cells kept before cells left behind are freed.
const CELL_MEMORY: u64 = 4 << 30;

/// Bytes of cell data sent to the GPU per frame while streaming.
const UPLOAD_BUDGET: u64 = 16 << 20;

/// A door within this distance of the fly camera can be gone through.
const DOOR_DISTANCE: f32 = 250.0;

/// A door within this distance has its other side loaded.
const DOOR_REACH: f32 = 2500.0;

/// Eye height above the point a door puts the traveller's feet at.
const EYE_HEIGHT: f32 = 110.0;

/// What is drawn: one model, or a streamed world travelled through.
enum Scene {
    Single(Box<Model>),
    Streamed(Box<Travel>),
}

/// The middle of a cell, on the ground plane: where a streamed view that
/// has no fly camera is centred.
fn cell_centre(grid: Grid) -> [f32; 3] {
    [
        (grid.0 as f32 + 0.5) * CELL_SIZE,
        (grid.1 as f32 + 0.5) * CELL_SIZE,
        0.0,
    ]
}

impl Scene {
    fn models(&self) -> Vec<&Model> {
        match self {
            Scene::Single(model) => vec![model.as_ref()],
            Scene::Streamed(travel) => travel.models(),
        }
    }

    /// The box around everything loaded.
    fn bounds(&self) -> (fnv_render::camera::Vec3, fnv_render::camera::Vec3) {
        let models = self.models();
        let mut bounds = models.first().map(|m| (m.bounds_min, m.bounds_max));
        for m in models.iter().skip(1) {
            bounds = bounds.map(|(lo, hi)| (lo.min(m.bounds_min), hi.max(m.bounds_max)));
        }
        bounds.unwrap_or((glam_zero(), glam_zero()))
    }
}

/// A traveller in an exterior source's worldspace, with nothing loaded
/// yet, and the cell the view starts in.
fn streamer(r: &Renderer, src: &Source) -> Option<(Travel, Grid)> {
    let (Files::World(world), Some((centre, radius))) = (&src.files, src.stream) else {
        return None;
    };
    world.share_textures(r.texture_index());
    let travel = Travel::new(
        Box::new(world.clone()),
        Arc::new(JobSystem::with_default_threads()),
        src.space.unwrap_or(Space::World(world.worldspace())),
        Limits {
            radius,
            arrival_radius: radius.min(2),
            reach: DOOR_REACH,
            memory: CELL_MEMORY,
        },
    );
    Some((travel, centre))
}

/// Characters' motion for a source: the physics plugin's settings and the
/// weather's wind.
fn actor_motion(src: &Source) -> ActorMotion {
    let mut motion = ActorMotion::with_settings_from(src.files.vfs());
    motion.wind = fnv_stream::actors::Wind {
        speed: src.sky.as_ref().map_or(0.0, |s| s.wind),
        interior: !src.open_sky,
        ..Default::default()
    };
    motion
}

/// Load the whole scene and wait for it: for pictures and benchmarks.
fn build_scene(r: &Renderer, src: &Source) -> Scene {
    load_clouds(r, src);
    match streamer(r, src) {
        Some((mut travel, centre)) => {
            let t = Instant::now();
            let update = travel.settle(r, cell_centre(centre));
            log!(
                "streamed in {} cells in {:.2?}",
                update.cells.ready,
                t.elapsed()
            );
            for error in travel.errors() {
                log!("{error}");
            }
            Scene::Streamed(Box::new(travel))
        }
        None => Scene::Single(Box::new(r.upload(prepare_model(src)))),
    }
}

/// A texture by its path, with or without the `textures\\` prefix.
fn read_texture(src: &Source, tex: &str) -> Option<Vec<u8>> {
    let lower = tex.to_ascii_lowercase();
    let path = if lower.starts_with("textures\\") {
        lower
    } else {
        format!("textures\\{lower}")
    };
    src.files.vfs().read(&path).ok().flatten()
}

/// The game's sky dome (`meshes\\sky\\atmosphere.nif`) and cloud dome
/// (`meshes\\sky\\clouds.nif`, its geometry in order carrying the weather's
/// four cloud textures). Skipped when a mesh is missing or the scene has
/// no open sky.
fn load_clouds(r: &Renderer, src: &Source) {
    let dome = src
        .open_sky
        .then(|| {
            src.files
                .vfs()
                .read("meshes\\sky\\atmosphere.nif")
                .ok()
                .flatten()
        })
        .flatten()
        .and_then(|bytes| fnv_nif::Nif::parse(&bytes).ok())
        .map(|nif| fnv_nif::flatten(&nif))
        .unwrap_or_default();
    r.set_sky_dome(&dome);
    let nif = src
        .open_sky
        .then(|| {
            src.files
                .vfs()
                .read("meshes\\sky\\clouds.nif")
                .ok()
                .flatten()
        })
        .flatten()
        .and_then(|bytes| fnv_nif::Nif::parse(&bytes).ok());
    let Some(nif) = nif else {
        r.set_clouds(&[], &mut |_| None);
        return;
    };
    let mut layers: Vec<_> = fnv_nif::flatten(&nif).into_iter().take(4).collect();
    for (layer, texture) in layers.iter_mut().zip(&src.cloud_textures) {
        layer.material.textures[0] = texture.clone();
    }
    r.set_clouds(&layers, &mut |tex| read_texture(src, tex));
}

/// Lighting (including the background colour) for a source.
fn lighting(src: &Source) -> Lighting {
    match &src.sky {
        Some(sky) => lighting_of(sky, src.open_sky),
        None => Lighting::default(),
    }
}

/// Lighting inside an interior cell (its own values and its lighting
/// template's), or neutral values if it has none.
fn interior_lighting(world: &GameWorld, cell: fnv_esm::GlobalFormId) -> Lighting {
    let light = fnv_world::sky::interior_lighting(world.load_order(), cell)
        .ok()
        .flatten()
        .unwrap_or_default();
    lighting_of(&fnv_world::sky::SkyState::from_cell(&light), false)
}

/// What is seen through a door while it is open: the far side drawn in
/// the doorway (see `fnv_render::portal`), if the door swings and the far
/// side is loaded.
fn door_portal<'a>(
    travel: &'a Travel,
    door: fnv_esm::GlobalFormId,
    light: Lighting,
) -> Option<fnv_render::Portal<'a>> {
    let index = travel.index();
    let near = index
        .doors(travel.space())
        .iter()
        .find(|d| d.reference == door)?;
    let link = index.link(near)?;
    let models = far_models(travel, link.to);
    if models.is_empty() {
        return None;
    }
    let (opening, plane) =
        fnv_stream::doors::opening(&travel.models(), door, near_side(travel, door)?)?;
    Some(fnv_render::Portal {
        opening,
        plane,
        link: fnv_render::camera::Mat4::from_cols_array(&link.to_cols_array()),
        models,
        light,
    })
}

/// A point on this side of `door`: where the game puts a traveller who
/// comes back through it (the far door's arrival point).
fn near_side(travel: &Travel, door: fnv_esm::GlobalFormId) -> Option<[f32; 3]> {
    let index = travel.index();
    let near = index
        .doors(travel.space())
        .iter()
        .find(|d| d.reference == door)?;
    let link = index.link(near)?;
    index
        .doors(link.to)
        .iter()
        .find(|d| d.reference == near.teleport.door)
        .map(|far| far.teleport.position)
}

/// The loaded models of a space beside the one the traveller is in.
fn far_models(travel: &Travel, space: Space) -> Vec<&Model> {
    match space {
        Space::Interior(cell) => travel.interior(cell).into_iter().collect(),
        Space::World(world) => travel.world_models(world),
    }
}

/// The door on the far side of `door`, and the space it stands in.
fn far_door(
    travel: &Travel,
    door: fnv_esm::GlobalFormId,
) -> Option<(fnv_esm::GlobalFormId, Space)> {
    let index = travel.index();
    let near = index
        .doors(travel.space())
        .iter()
        .find(|d| d.reference == door)?;
    Some((near.teleport.door, index.destination(near)?.space))
}

/// Lighting from a sky state, under an open sky or a ceiling.
fn lighting_of(sky: &fnv_world::sky::SkyState, open_sky: bool) -> Lighting {
    let v = fnv_render::camera::Vec3::from;
    Lighting {
        direction: v(sky.light_direction),
        color: v(sky.sunlight),
        ambient: v(sky.ambient),
        fog: Some(Fog {
            color: v(sky.fog_color),
            near: sky.fog_near,
            far: sky.fog_far,
            power: sky.fog_power,
        }),
        // Below the sky dome's faded lower edge the fog colour shows.
        background: v(if open_sky {
            sky.fog_color
        } else {
            sky.sky_upper
        }),
        sky: open_sky.then(|| Sky {
            upper: v(sky.sky_upper),
            lower: v(sky.sky_lower),
            horizon: v(sky.horizon),
            sun: v(sky.sun),
            to_sun: v(sky.to_sun),
            // Scrolling waits on the game's speed formula; still for now.
            clouds: sky.clouds.map(|c| CloudLayer {
                color: v(c),
                scroll: Default::default(),
            }),
        }),
    }
}

fn render_png(args: &Args, src: &Source, out: &PathBuf) -> Result<(), String> {
    let gpu = Gpu::headless().map_err(|e| e.to_string())?;
    log!("rendering on {}", gpu.adapter_name());
    let r = Renderer::new(gpu, COLOR_FORMAT);
    let mut scene = build_scene(&r, src);
    let (mut eye, mut light) = (args.eye, lighting(src));
    if args.enter_door {
        let (Scene::Streamed(travel), Some(eye), Files::World(world)) =
            (&mut scene, &mut eye, &src.files)
        else {
            return Err("--enter-door needs --exterior and --eye".into());
        };
        // Approach: what is behind the doors within reach gets loaded.
        let t = Instant::now();
        travel.settle(&r, eye.position.to_array());
        let door = travel
            .crossing(eye.position.to_array(), DOOR_REACH)
            .ok_or("no door within reach of --eye")?;
        log!(
            "door {} to {:?}: the other side loaded in {:.2?}",
            door.door,
            door.to,
            t.elapsed()
        );
        // With the game running: a second of its scripts for what is
        // loaded, then the door is used the way the player would.
        if let Some(exe) = &src.exe {
            let mut sim = sim::Sim::start(world, exe)?;
            let cells = travel.loaded_cells();
            let ran: usize = (0..60).map(|_| sim.frame(&cells, 1.0 / 60.0)).sum();
            log!(
                "game: {} cells loaded, {} scripted objects, {ran} script runs in 60 frames, {} halted; using the door: {:?}",
                cells.len(),
                sim.scripted(),
                sim.halts(),
                sim.use_door(door.door)
            );
        }
        let t = Instant::now();
        travel.cross(&door);
        eye.position = fnv_render::camera::Vec3::from(door.position);
        eye.position.z += EYE_HEIGHT;
        eye.yaw = std::f32::consts::FRAC_PI_2 - door.rotation[2];
        eye.pitch = 0.0;
        if args.look_back {
            // Turn round and step back from the door.
            eye.yaw += std::f32::consts::PI;
            eye.translate(-200.0, 0.0, 0.0);
        }
        if let Space::Interior(cell) = door.to {
            light = interior_lighting(world, cell);
        }
        let target = r.offscreen(args.size.0, args.size.1);
        fnv_stream::visibility::apply(&travel.models(), &mut |_, starts| starts);
        actor_motion(src).apply(&r, &travel.models());
        r.render_scene_offscreen(&target, &travel.models(), eye, &light);
        log!(
            "crossed (ready: {}); first frame on the other side after {:.2?}",
            door.ready,
            t.elapsed()
        );
    }
    // With --open-door: the light of the room seen through the doorway.
    let mut far_light = None;
    if let (Some(seconds), Scene::Streamed(travel), Some(eye)) = (args.open_door, &mut scene, &eye)
    {
        travel.settle(&r, eye.position.to_array());
        let door = travel
            .crossing(eye.position.to_array(), DOOR_REACH)
            .ok_or("no door within reach of --eye")?;
        let mut doors = DoorMotion::default();
        let far = far_door(travel, door.door);
        let mut models = travel.models();
        models.extend(
            far.map(|(_, to)| far_models(travel, to))
                .unwrap_or_default(),
        );
        let length = doors.open(&models, door.door);
        if let Some((far_door, to)) = far {
            doors.open(&models, far_door);
            far_light = Some(match (to, &src.files) {
                (Space::Interior(cell), Files::World(world)) => interior_lighting(world, cell),
                _ => lighting(src),
            });
        }
        doors.advance(seconds);
        doors.apply(&models);
        log!(
            "door {}: {} for {seconds} s",
            door.door,
            match length {
                Some(length) => format!("swinging open (takes {length} s)"),
                None => "does not swing".to_string(),
            }
        );
    }
    // References that start disabled are not shown; characters stand as
    // their animation has them at its start.
    fnv_stream::visibility::apply(&scene.models(), &mut |_, starts| starts);
    actor_motion(src).apply(&r, &scene.models());
    let (lo, hi) = scene.bounds();
    let orbit = OrbitCamera::framing(lo, hi);
    let cam: &dyn Camera = match &eye {
        Some(eye) => eye,
        None => &orbit,
    };
    let (w, h) = args.size;
    // For a picture of the motion, a frame from --to comes first, so the
    // picture shows the movement from there to --eye.
    if let (Some(Extra::Motion), Some(eye), Some(from)) = (args.show, &eye, args.to) {
        let before = FlyCamera {
            position: from.into(),
            ..*eye
        };
        r.render_scene_to_rgba(&scene.models(), &before, w, h, &light);
    }
    let portal = match (&scene, &eye, far_light) {
        (Scene::Streamed(travel), Some(eye), Some(far_light)) => travel
            .crossing(eye.position.to_array(), DOOR_REACH)
            .and_then(|door| door_portal(travel, door.door, far_light)),
        _ => None,
    };
    let mut img = r.render_through_to_rgba(&scene.models(), cam, (w, h), &light, portal.as_slice());
    if let Some(which) = args.show {
        // Full red or green for a move of a tenth of the screen.
        img = r.extra_to_rgba(which, 10.0);
    }
    std::fs::write(out, png::encode_rgba(w, h, &img)).map_err(|e| format!("{}: {e}", out.display()))
}

/// Frame time that 60 frames a second allows, in milliseconds.
const FRAME_BUDGET_MS: f64 = 1000.0 / 60.0;

/// Time `frames` offscreen frames along a camera path and report them
/// against the 60 fps budget. Each frame is timed until the GPU has
/// finished it.
fn run_bench(args: &Args, src: &Source, frames: u32, to: Option<[f32; 3]>) -> Result<(), String> {
    let gpu = Gpu::headless().map_err(|e| e.to_string())?;
    log!("benchmark on {}", gpu.adapter_name());
    let r = Renderer::new(gpu, COLOR_FORMAT);
    // Streaming during the flight starts with nothing loaded.
    let live = if args.streaming {
        streamer(&r, src)
    } else {
        None
    };
    let mut scene = match live {
        Some((streamer, _)) => {
            load_clouds(&r, src);
            Scene::Streamed(Box::new(streamer))
        }
        None => build_scene(&r, src),
    };
    let light = lighting(src);
    let (w, h) = args.size;
    let target = r.offscreen(w, h);
    if !args.streaming {
        let mut stats = fnv_render::ModelStats::default();
        for m in scene.models() {
            let s = m.stats();
            stats.draws += s.draws;
            stats.instances += s.instances;
            stats.triangles += s.triangles;
        }
        log!(
            "{w}x{h}; scene: {} draw calls, {} instances, {} triangles",
            stats.draws,
            stats.instances,
            stats.triangles
        );
    }
    let (lo, hi) = scene.bounds();
    let orbit = OrbitCamera::framing(lo, hi);
    let (mut uploads, mut uploaded_bytes, mut busiest) = (0usize, 0u64, 0u64);
    let mut times = Vec::with_capacity(frames as usize);
    let mut cpu_times = Vec::with_capacity(frames as usize);
    let (mut draws, mut triangles) = (0u64, 0u64);
    // A few frames first, so one-time work is not counted.
    for frame in 0..frames + BENCH_WARMUP {
        let t = frame.saturating_sub(BENCH_WARMUP) as f32 / frames.max(2).saturating_sub(1) as f32;
        let start = Instant::now();
        let mut fly = args.eye;
        if let (Some(cam), Some(to)) = (&mut fly, to) {
            cam.position = cam.position.lerp(to.into(), t);
        }
        // The streamer's work is part of the frame it happens in.
        if let (Scene::Streamed(travel), Some(cam), true) = (&mut scene, &fly, args.streaming) {
            let update = travel
                .update(&r, cam.position.to_array(), UPLOAD_BUDGET)
                .cells;
            uploads += update.uploaded;
            uploaded_bytes += update.uploaded_bytes;
            busiest = busiest.max(update.uploaded_bytes);
        }
        let models = scene.models();
        let cpu = match &fly {
            Some(cam) => r.render_scene_offscreen(&target, &models, cam, &light),
            None => {
                let mut cam = OrbitCamera { ..orbit };
                cam.yaw += t * std::f32::consts::TAU;
                r.render_scene_offscreen(&target, &models, &cam, &light)
            }
        };
        if frame >= BENCH_WARMUP {
            times.push(start.elapsed().as_secs_f64() * 1000.0);
            cpu_times.push(cpu.as_secs_f64() * 1000.0);
            for m in &models {
                let drawn = m.drawn();
                draws += drawn.draws as u64;
                triangles += drawn.triangles;
            }
        }
    }
    let summary = fnv_profile::Summary::of(&times, &mut Vec::new());
    let over = times.iter().filter(|t| **t > FRAME_BUDGET_MS).count();
    log!(
        "in view on average: {} draw calls, {} triangles per frame",
        draws / frames as u64,
        triangles / frames as u64
    );
    log!(
        "{} frames: mean {:.2} ms, p50 {:.2}, p95 {:.2}, p99 {:.2}, max {:.2}",
        summary.samples,
        summary.mean,
        summary.p50,
        summary.p95,
        summary.p99,
        summary.max
    );
    if args.streaming {
        log!(
            "streamed during the flight: {uploads} cells, {:.1} MB in all, {:.1} MB in the busiest frame",
            uploaded_bytes as f64 / 1e6,
            busiest as f64 / 1e6
        );
    }
    let cpu = fnv_profile::Summary::of(&cpu_times, &mut Vec::new());
    log!(
        "of which preparing and submitting on the CPU: mean {:.2} ms, p99 {:.2}, max {:.2}",
        cpu.mean,
        cpu.p99,
        cpu.max
    );
    log!(
        "60 fps budget ({FRAME_BUDGET_MS:.1} ms): {} ({over} of {} frames over)",
        if summary.p99 <= FRAME_BUDGET_MS && summary.max <= 2.0 * FRAME_BUDGET_MS {
            "MET"
        } else {
            "NOT MET"
        },
        summary.samples
    );
    Ok(())
}

/// Frames drawn before timing starts.
const BENCH_WARMUP: u32 = 5;

struct Live {
    window: Arc<Window>,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    renderer: Renderer,
    scene: Scene,
    /// The orbit camera has been framed on the loaded scene.
    framed: bool,
    depth: wgpu::TextureView,
    /// Prompts and timings drawn over the picture.
    text: fnv_render::text::TextOverlay,
}

/// An open door near the camera.
#[derive(Debug, Clone, Copy)]
struct OpenDoor {
    door: fnv_esm::GlobalFormId,
    /// The lighting of the space behind it.
    far_light: Lighting,
    /// Which side of the doorway the camera was on last frame (negative:
    /// the near side).
    side: Option<f32>,
}

struct App {
    /// The scene, once loaded.
    src: Option<Source>,
    /// The scene being loaded on a worker thread, so the window opens and
    /// stays responsive meanwhile.
    loading: Option<std::sync::mpsc::Receiver<Result<(Source, PreparedModel), String>>>,
    light: Lighting,
    title: String,
    live: Option<Live>,
    camera: OrbitCamera,
    home: OrbitCamera,
    /// Fly mode when set.
    fly: Option<FlyCamera>,
    /// Units per second in fly mode.
    fly_speed: f32,
    held: HashSet<KeyCode>,
    last_frame: Instant,
    dragging: bool,
    last_cursor: Option<(f64, f64)>,
    profiler: Profiler,
    last_title: Instant,
    /// What the text overlay shows: the prompt (what can be done now) and
    /// the timings, refreshed with the title; and whether it is shown.
    hud: (String, String),
    hud_shown: bool,
    error: Option<String>,
    /// Where a streamed exterior is centred while in orbit mode.
    centre: Grid,
    /// Cells and interiors still on their way.
    streaming: usize,
    /// A door the fly camera is close enough to go through.
    door: Option<fnv_stream::travel::Crossing>,
    /// Enter was pressed: open `door` and go through.
    use_door: bool,
    /// The door that is open (or opening), showing its far side.
    open_door: Option<OpenDoor>,
    /// A door to go through at once (one that does not swing).
    instant: Option<fnv_stream::travel::Crossing>,
    /// Doors swinging open or closed.
    doors: DoorMotion,
    /// Characters playing their animations.
    actors: ActorMotion,
    /// When a door was gone through, until the next frame is shown.
    crossed: Option<Instant>,
    /// The game running beside the picture, when the executable was found.
    sim: Option<sim::Sim>,
    /// Length of the frame being drawn, in seconds.
    frame_seconds: f32,
    /// Scripts run in the last frame.
    scripts_ran: usize,
}

/// The lighting of a space: an interior's own, or the world's sky
/// (`otherwise` without a source).
fn light_of(src: Option<&Source>, otherwise: Lighting, space: Space) -> Lighting {
    match (space, src) {
        (Space::Interior(cell), Some(src)) => match &src.files {
            Files::World(world) => interior_lighting(world, cell),
            _ => otherwise,
        },
        (Space::World(_), Some(src)) => lighting(src),
        (_, None) => otherwise,
    }
}

impl App {
    fn start(&mut self, el: &ActiveEventLoop) -> Result<(), String> {
        let window = Arc::new(
            el.create_window(Window::default_attributes().with_title(&self.title))
                .map_err(|e| e.to_string())?,
        );
        let (gpu, surface) = Gpu::for_window(window.clone()).map_err(|e| e.to_string())?;
        let size = window.inner_size();
        let mut config = surface
            .get_default_config(&gpu.adapter, size.width.max(1), size.height.max(1))
            .ok_or("the window surface is not supported by this adapter")?;
        // Prefer an sRGB format so colours match the offscreen path.
        let caps = surface.get_capabilities(&gpu.adapter);
        if let Some(f) = caps.formats.iter().copied().find(|f| f.is_srgb()) {
            config.format = f;
        }
        config.present_mode = wgpu::PresentMode::AutoVsync;
        surface.configure(&gpu.device, &config);
        let renderer = Renderer::new(gpu, config.format);
        let model = renderer.load_model(&[], &mut |_| None);
        let depth = renderer.depth_target(config.width, config.height);
        let text = fnv_render::text::TextOverlay::new(
            &renderer.gpu.device,
            &renderer.gpu.queue,
            config.format,
        );
        window.set_title(&format!("{} - loading...", self.title));
        self.live = Some(Live {
            text,
            window,
            surface,
            config,
            renderer,
            scene: Scene::Single(Box::new(model)),
            framed: false,
            depth,
        });
        Ok(())
    }

    fn resize(&mut self, w: u32, h: u32) {
        if let Some(l) = &mut self.live {
            l.config.width = w.max(1);
            l.config.height = h.max(1);
            l.surface.configure(&l.renderer.gpu.device, &l.config);
            l.depth = l.renderer.depth_target(l.config.width, l.config.height);
        }
    }

    /// Apply held movement keys in fly mode, scaled by frame time.
    fn update_fly(&mut self) {
        let dt = self.last_frame.elapsed().as_secs_f32().min(0.1);
        self.last_frame = Instant::now();
        self.frame_seconds = dt;
        let Some(fly) = &mut self.fly else { return };
        let held = |k| self.held.contains(&k);
        let axis = |pos: KeyCode, neg: KeyCode| (held(pos) as i32 - held(neg) as i32) as f32;
        let boost = if held(KeyCode::ShiftLeft) || held(KeyCode::ShiftRight) {
            4.0
        } else {
            1.0
        };
        let step = self.fly_speed * boost * dt;
        fly.translate(
            axis(KeyCode::KeyW, KeyCode::KeyS) * step,
            axis(KeyCode::KeyD, KeyCode::KeyA) * step,
            axis(KeyCode::KeyE, KeyCode::KeyQ) * step,
        );
    }

    /// Take the scene from the loader thread when it is ready and upload
    /// it. Returns false when loading failed (the error is kept).
    fn finish_loading(&mut self) -> bool {
        let (Some(rx), Some(l)) = (&self.loading, &mut self.live) else {
            return true;
        };
        let (src, prepared) = match rx.try_recv() {
            Ok(Ok(loaded)) => loaded,
            Ok(Err(e)) => {
                self.error = Some(e);
                return false;
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => return true,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.error = Some("the loader thread stopped without a result".into());
                return false;
            }
        };
        self.loading = None;
        let t = Instant::now();
        load_clouds(&l.renderer, &src);
        self.actors = actor_motion(&src);
        l.scene = match streamer(&l.renderer, &src) {
            // Cells arrive over the coming frames.
            Some((streamer, centre)) => {
                self.centre = centre;
                Scene::Streamed(Box::new(streamer))
            }
            None => Scene::Single(Box::new(l.renderer.upload(prepared))),
        };
        log!("uploaded to the GPU in {:.2?}", t.elapsed());
        // The game itself, if its executable is there to read scripts with.
        if let (Files::World(world), Some(exe)) = (&src.files, &src.exe) {
            let t = Instant::now();
            match sim::Sim::start(world, exe) {
                Ok(sim) => {
                    log!("game state started in {:.2?}; scripts run", t.elapsed());
                    self.sim = Some(sim);
                }
                Err(e) => log!("no scripts: {e}"),
            }
        }
        l.framed = false;
        self.light = lighting(&src);
        self.src = Some(src);
        true
    }

    fn redraw(&mut self) {
        self.update_fly();
        // The frame's time runs from here: the world's update, then drawing.
        self.profiler.begin_frame();
        let Some(l) = &mut self.live else { return };
        // Keep the cells around the camera loaded; frame the orbit camera
        // once something (for a streamed scene, everything) is there.
        let mut settled = self.loading.is_none();
        if let Scene::Streamed(travel) = &mut l.scene {
            let position = match &self.fly {
                Some(fly) => fly.position.to_array(),
                None => cell_centre(self.centre),
            };
            let started = Instant::now();
            let update = travel.update(&l.renderer, position, UPLOAD_BUDGET);
            self.profiler.record("stream", started.elapsed());
            settled = update.cells.pending == 0;
            self.streaming = update.pending();
            // In fly mode a door close by can be gone through with Enter.
            self.door = self
                .fly
                .as_ref()
                .and_then(|_| travel.crossing(position, DOOR_DISTANCE));
            // The game's scripts run for the cells that are loaded.
            if let Some(sim) = &mut self.sim {
                let started = Instant::now();
                self.scripts_ran = sim.frame(&travel.loaded_cells(), self.frame_seconds);
                self.profiler.record("scripts", started.elapsed());
            }
            let wants_door = std::mem::take(&mut self.use_door);
            // With the game running, the door has its say first.
            let door_use = match (&mut self.sim, self.door, wants_door) {
                (Some(sim), Some(door), true) => Some(sim.use_door(door.door)),
                _ => None,
            };
            if let (Some(door), Some(refused)) =
                (self.door, door_use.filter(|u| *u != sim::DoorUse::Through))
            {
                log!("door {}: {refused:?}", door.door);
            }
            let goes = wants_door && door_use.is_none_or(|u| u == sim::DoorUse::Through);
            let eye = self.fly.as_ref().map(|f| f.position.to_array());
            // The models doors can be in: around the traveller, and the far
            // side of the door that is open or about to be.
            let near_door = self.open_door.map(|o| o.door).or(self.door.map(|d| d.door));
            let far = near_door.and_then(|d| far_door(travel, d));
            let mut models = travel.models();
            models.extend(
                far.map(|(_, to)| far_models(travel, to))
                    .unwrap_or_default(),
            );
            if let (Some(door), true) = (self.door, goes) {
                if self.open_door.is_some_and(|o| o.door == door.door) {
                    // Enter on the open door closes it.
                    self.doors.close(&models, door.door);
                    if let Some((far_door, _)) = far {
                        self.doors.close(&models, far_door);
                    }
                    self.open_door = None;
                } else if let Some((far_door, to)) = far.filter(|_| door.ready) {
                    if self.doors.open(&models, door.door).is_some_and(|t| t > 0.0) {
                        // It swings open, the far side's door with it, and
                        // the far side shows through the doorway.
                        self.doors.open(&models, far_door);
                        self.open_door = Some(OpenDoor {
                            door: door.door,
                            far_light: light_of(self.src.as_ref(), self.light, to),
                            side: None,
                        });
                    } else {
                        self.instant = Some(door);
                    }
                } else {
                    self.instant = Some(door);
                }
            }
            // Doors the scripts opened or closed swing.
            let started = Instant::now();
            if let Some(sim) = &mut self.sim {
                for (door, open) in sim.take_swings() {
                    if open {
                        self.doors.open(&models, door);
                    } else {
                        self.doors.close(&models, door);
                    }
                }
            }
            self.doors.advance(self.frame_seconds);
            // Cells that arrived start with their doors closed.
            let sim = &mut self.sim;
            self.doors
                .refresh(&models, &mut |door, placed_open| match sim {
                    Some(sim) => sim.is_open(door).unwrap_or(placed_open),
                    None => placed_open,
                });
            self.doors.apply(&models);
            // References scripts enabled or disabled show or hide.
            fnv_stream::visibility::apply(&models, &mut |reference, starts| match &mut self.sim {
                Some(sim) => sim.is_disabled(reference).unwrap_or(starts),
                None => starts,
            });
            self.profiler.record("world", started.elapsed());
            let started = Instant::now();
            self.actors.advance(self.frame_seconds);
            self.actors.apply(&l.renderer, &models);
            self.profiler.record("actors", started.elapsed());
            // Walking through the open doorway: the camera goes on into the
            // far side, carried by the door's link, with no cut.
            let mut walked = None;
            if let (Some(open), Some(eye)) = (&mut self.open_door, eye) {
                let index = travel.index();
                let near = index
                    .doors(travel.space())
                    .iter()
                    .find(|d| d.reference == open.door)
                    .copied();
                // The doorway's sides are fixed by where the game puts a
                // traveller coming back out, not by the camera (which
                // changes side as it walks through).
                let doorway = near_side(travel, open.door)
                    .and_then(|outside| fnv_stream::doors::opening(&models, open.door, outside));
                if let (Some(near), Some((corners, plane))) = (near, doorway) {
                    let side = plane.dot(fnv_render::camera::Vec3::from(eye).extend(1.0))
                        + fnv_stream::doors::DOORWAY_DEPTH;
                    let was = open.side.replace(side);
                    // Through the doorway's rectangle, not round its edge.
                    let centre = corners.iter().sum::<fnv_render::camera::Vec3>() / 4.0;
                    let half = corners[0].distance(corners[2]) / 2.0;
                    let close_to = centre.distance(eye.into()) < half + 40.0;
                    if was.is_some_and(|w| w < 0.0) && side >= 0.0 && close_to {
                        walked = index.link(&near).map(|link| (near, link));
                    }
                    if centre.distance(eye.into()) > DOOR_REACH {
                        // Walked away: it closes.
                        self.doors.close(&models, open.door);
                        if let Some((far_door, _)) = far {
                            self.doors.close(&models, far_door);
                        }
                        self.open_door = None;
                    }
                }
            }
            drop(models);
            if let (Some((near, link)), Some(open)) = (walked, self.open_door) {
                let to = link.to;
                travel.cross(&fnv_stream::travel::Crossing {
                    door: near.reference,
                    to,
                    position: near.teleport.position,
                    rotation: near.teleport.rotation,
                    ready: true,
                });
                if let Some(fly) = &mut self.fly {
                    fly.position = link.point(fly.position.to_array()).into();
                    fly.yaw += link.turn;
                }
                // On the far side, the door behind is the far door, open,
                // showing where the traveller came from.
                let came_from = std::mem::replace(&mut self.light, open.far_light);
                self.open_door = Some(OpenDoor {
                    door: near.teleport.door,
                    far_light: came_from,
                    side: None,
                });
                log!("walked through door {} into {to:?}", near.reference);
                self.crossed = Some(Instant::now());
                self.door = None;
            }
            if let Some(door) = self.instant.take() {
                travel.cross(&door);
                if let Some(fly) = &mut self.fly {
                    fly.position = fnv_render::camera::Vec3::from(door.position);
                    fly.position.z += EYE_HEIGHT;
                    // The game's heading turns clockwise from north (+Y);
                    // the camera's turns anticlockwise from east (+X).
                    fly.yaw = std::f32::consts::FRAC_PI_2 - door.rotation[2];
                    fly.pitch = 0.0;
                }
                self.light = light_of(self.src.as_ref(), self.light, door.to);
                log!(
                    "through door {} to {:?}; the other side was {}",
                    door.door,
                    door.to,
                    if door.ready {
                        "loaded"
                    } else {
                        "still loading"
                    }
                );
                // A new place: nothing on screen was anywhere the frame before.
                l.renderer.reset_history();
                self.crossed = Some(Instant::now());
                self.door = None;
                self.open_door = None;
            }
        }
        self.use_door = false;
        if settled && !l.framed {
            let (lo, hi) = l.scene.bounds();
            self.home = OrbitCamera::framing(lo, hi);
            self.camera = self.home;
            l.framed = true;
        }
        let Some(l) = &mut self.live else { return };
        let frame = match l.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(f)
            | wgpu::CurrentSurfaceTexture::Suboptimal(f) => f,
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                let (w, h) = (l.config.width, l.config.height);
                self.resize(w, h);
                return;
            }
            _ => return, // timeout or occluded: try next frame
        };
        let view = frame.texture.create_view(&Default::default());
        let mut encoder = l
            .renderer
            .gpu
            .device
            .create_command_encoder(&Default::default());
        let target = Target {
            color: &view,
            depth: &l.depth,
            size: (l.config.width, l.config.height),
            clear: {
                let b = self.light.background;
                wgpu::Color {
                    r: b.x as f64,
                    g: b.y as f64,
                    b: b.z as f64,
                    a: 1.0,
                }
            },
        };
        let camera: &dyn Camera = match &self.fly {
            Some(f) => f,
            None => &self.camera,
        };
        // An open door shows the space behind it.
        let portal = match (&l.scene, self.open_door) {
            (Scene::Streamed(travel), Some(open)) => door_portal(travel, open.door, open.far_light),
            _ => None,
        };
        let (hud, hud_shown) = (&self.hud, self.hud_shown);
        self.profiler.scope("draw", || {
            l.renderer.gpu_begin_frame();
            l.renderer.draw_scene_through(
                &mut encoder,
                &target,
                &l.scene.models(),
                camera,
                &self.light,
                portal.as_slice(),
            );
            if hud_shown {
                // The prompt in amber, the timings in grey, from the top
                // left corner.
                let scale = fnv_render::text::scale_for(l.config.height);
                let margin = (8 * scale) as f32;
                l.text.clear();
                let mut y = margin;
                if !hud.0.is_empty() {
                    y = l.text.line(&hud.0, margin, y, scale, [1.0, 0.75, 0.2, 1.0]);
                }
                for line in hud.1.lines() {
                    y = l.text.line(line, margin, y, scale, [0.8, 0.8, 0.8, 1.0]);
                }
                l.text.draw(
                    &l.renderer.gpu.device,
                    &l.renderer.gpu.queue,
                    &mut encoder,
                    &view,
                    (l.config.width, l.config.height),
                    scale,
                );
                l.renderer.gpu_mark(&mut encoder, "text");
            }
            l.renderer.gpu_end_frame(&mut encoder);
            l.renderer.gpu.queue.submit([encoder.finish()]);
            l.renderer.gpu_submitted();
        });
        l.window.pre_present_notify();
        l.renderer.gpu.queue.present(frame);
        self.profiler.end_frame();
        if let Some(crossed) = self.crossed.take() {
            log!("first frame after the door: {:.2?}", crossed.elapsed());
        }

        if self.last_title.elapsed().as_secs_f32() > 0.5 {
            self.last_title = Instant::now();
            let s = self.profiler.frame_summary();
            // What can be done right now comes first: a long title is cut
            // off at the end.
            let prompt = if self.loading.is_some() {
                "loading...".to_string()
            } else if self.open_door.is_some() {
                "DOOR open: walk through, Enter closes".to_string()
            } else if let Some(door) = &self.door {
                format!(
                    "DOOR ({}): press Enter",
                    if door.ready { "ready" } else { "loading" }
                )
            } else if self.streaming > 0 {
                format!("streaming {} cells", self.streaming)
            } else if let Some(sim) = &self.sim {
                format!(
                    "{} scripted objects, {} scripts/frame, {} halted",
                    sim.scripted(),
                    self.scripts_ran,
                    sim.halts()
                )
            } else {
                String::new()
            };
            let mut stats = format!(
                "{:.2} ms median, {:.2} ms p95 - {}",
                s.p50,
                s.p95,
                l.renderer.gpu.adapter_name()
            );
            // CPU time per system, medians.
            stats.push_str("\nCPU:");
            for (system, summary) in self.profiler.scope_summaries() {
                stats.push_str(&format!(" {system} {:.2}", summary.p50));
            }
            // GPU time per pass, where the device measures it.
            l.renderer.gpu_times(|times| {
                if !times.is_empty() {
                    let total: f32 = times.iter().map(|t| t.1).sum();
                    stats.push_str(&format!("\nGPU {total:.2} ms:"));
                    for (pass, ms) in times {
                        stats.push_str(&format!(" {pass} {ms:.2}"));
                    }
                }
            });
            let flat = stats.replace('\n', " - ");
            l.window.set_title(&if prompt.is_empty() {
                format!("{} - {flat}", self.title)
            } else {
                format!("{prompt} - {} - {flat}", self.title)
            });
            self.hud = (prompt, stats);
        }
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.live.is_none() {
            if let Err(e) = self.start(el) {
                self.error = Some(e);
                el.exit();
            }
        }
    }

    fn window_event(&mut self, el: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => el.exit(),
            WindowEvent::KeyboardInput { event, .. } => {
                if let PhysicalKey::Code(code) = event.physical_key {
                    if event.state == ElementState::Pressed {
                        self.held.insert(code);
                    } else {
                        self.held.remove(&code);
                    }
                }
                if event.state == ElementState::Pressed && !event.repeat {
                    match event.logical_key {
                        Key::Named(NamedKey::Escape) => el.exit(),
                        Key::Named(NamedKey::Enter) => self.use_door = true,
                        Key::Named(NamedKey::F1) => self.hud_shown = !self.hud_shown,
                        Key::Character(c) if c.eq_ignore_ascii_case("r") => {
                            self.camera = self.home;
                            self.fly = None;
                        }
                        Key::Character(c) if c.eq_ignore_ascii_case("f") => {
                            self.fly = match self.fly {
                                Some(_) => None,
                                None => Some(FlyCamera::from_orbit(&self.camera)),
                            };
                        }
                        _ => {}
                    }
                }
            }
            WindowEvent::Resized(s) => self.resize(s.width, s.height),
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } => {
                self.dragging = state == ElementState::Pressed;
            }
            WindowEvent::CursorMoved { position, .. } => {
                let p = (position.x, position.y);
                if let (true, Some(last)) = (self.dragging, self.last_cursor) {
                    let (dx, dy) = ((p.0 - last.0) as f32, (p.1 - last.1) as f32);
                    match &mut self.fly {
                        // Dragging right turns right; dragging down looks down.
                        Some(fly) => fly.look(-dx * 0.004, -dy * 0.004),
                        None => self.camera.rotate(-dx * 0.008, dy * 0.008),
                    }
                }
                self.last_cursor = Some(p);
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let lines = match delta {
                    MouseScrollDelta::LineDelta(_, y) => y,
                    MouseScrollDelta::PixelDelta(p) => p.y as f32 / 40.0,
                };
                match self.fly {
                    Some(_) => {
                        self.fly_speed = (self.fly_speed * 1.2f32.powf(lines)).clamp(50.0, 50_000.0)
                    }
                    None => self.camera.zoom(0.9f32.powf(lines)),
                }
            }
            WindowEvent::RedrawRequested => self.redraw(),
            _ => {}
        }
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        if !self.finish_loading() {
            el.exit();
            return;
        }
        if let Some(l) = &self.live {
            l.window.request_redraw();
        }
    }
}

fn run() -> Result<(), String> {
    let args = parse_args()?;
    if let Some((frames, to)) = args.bench {
        return run_bench(&args, &load_source(&args)?, frames, to);
    }
    if let Some(out) = &args.png {
        return render_png(&args, &load_source(&args)?, out);
    }
    // Load on a worker thread; the window opens straight away.
    let (tx, rx) = std::sync::mpsc::channel();
    let loader_args = args.clone();
    std::thread::Builder::new()
        .name("scene loader".into())
        .spawn(move || {
            // The receiver is gone if the window was closed first.
            let _ = tx.send(load_source(&loader_args).map(|src| {
                let prepared = prepare_model(&src);
                (src, prepared)
            }));
        })
        .map_err(|e| e.to_string())?;
    let event_loop = EventLoop::new().map_err(|e| e.to_string())?;
    event_loop.set_control_flow(ControlFlow::Poll);
    let home = OrbitCamera::framing(glam_zero(), glam_zero());
    let mut app = App {
        light: Lighting::default(),
        src: None,
        loading: Some(rx),
        title: match &args.view {
            View::Mesh(m) => format!("meshview - {m}"),
            View::Cell(c) => format!("meshview - cell {c}"),
            View::Exterior {
                world,
                x,
                y,
                radius,
            } => format!("meshview - {world} {x},{y} r{radius}"),
        },
        live: None,
        camera: home,
        home,
        fly: args.eye,
        fly_speed: 600.0,
        held: HashSet::new(),
        last_frame: Instant::now(),
        dragging: false,
        last_cursor: None,
        profiler: Profiler::new(240),
        last_title: Instant::now(),
        hud: (String::new(), String::new()),
        hud_shown: true,
        error: None,
        centre: (0, 0),
        streaming: 0,
        door: None,
        use_door: false,
        open_door: None,
        instant: None,
        doors: DoorMotion::default(),
        actors: ActorMotion::default(),
        crossed: None,
        sim: None,
        frame_seconds: 0.0,
        scripts_ran: 0,
    };
    event_loop.run_app(&mut app).map_err(|e| e.to_string())?;
    app.error.map_or(Ok(()), Err)
}

/// Placeholder camera target before the model is loaded.
fn glam_zero() -> fnv_render::camera::Vec3 {
    fnv_render::camera::Vec3::ZERO
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            log!("meshview: {e}");
            ExitCode::FAILURE
        }
    }
}

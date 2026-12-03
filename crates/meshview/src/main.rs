//! meshview: open any mesh from the game's archives (or a loose `.nif`) and
//! orbit it. Milestone 2: first pixels from real game data.
//!
//! ```text
//! meshview [--data DIR] <MESH>                 open a window
//! meshview [--data DIR] <MESH> --png OUT.png   render once, offscreen
//!          [--size WxH]                        image size for --png (default 1280x720)
//!
//! MESH: a path inside the game's archives, e.g.
//!       meshes\architecture\goodsprings\gsprospectorsaloon.nif
//!       or a .nif file on disk.
//!
//! Mouse: left-drag orbits, wheel zooms. R resets the view. Esc quits.
//! ```

#![forbid(unsafe_code)]

use fnv_install::{Install, InstallPaths};
use fnv_profile::Profiler;
use fnv_render::renderer::COLOR_FORMAT;
use fnv_render::{png, Gpu, Lighting, Model, OrbitCamera, Renderer, Target};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Instant;
use winit::application::ApplicationHandler;
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{Key, NamedKey};
use winit::window::{Window, WindowId};

struct Args {
    data: Option<PathBuf>,
    mesh: String,
    png: Option<PathBuf>,
    size: (u32, u32),
}

fn parse_args() -> Result<Args, String> {
    let mut it = std::env::args().skip(1);
    let (mut data, mut mesh, mut png, mut size) = (None, None, None, (1280, 720));
    while let Some(a) = it.next() {
        match a.as_str() {
            "--data" => data = Some(PathBuf::from(it.next().ok_or("--data needs a folder")?)),
            "--png" => png = Some(PathBuf::from(it.next().ok_or("--png needs a file name")?)),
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
    let mesh = mesh.ok_or("usage: meshview [--data DIR] <MESH> [--png OUT.png] [--size WxH]")?;
    Ok(Args {
        data,
        mesh,
        png,
        size,
    })
}

/// Everything needed to (re)build the model on any device.
struct Source {
    batches: Vec<fnv_nif::Batch>,
    vfs: fnv_vfs::Vfs,
}

fn load_source(args: &Args) -> Result<Source, String> {
    let on_disk = std::path::Path::new(&args.mesh);
    // A loose file needs no install; textures then come from the install if found.
    let install = Install::locate(&InstallPaths {
        data: args.data.clone(),
        ..Default::default()
    });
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
        vfs.read(&args.mesh)
            .map_err(|e| e.to_string())?
            .ok_or(format!("{}: not found in the game's files", args.mesh))?
    };
    let nif = fnv_nif::Nif::parse(&bytes).map_err(|e| format!("{}: {e}", args.mesh))?;
    let batches = fnv_nif::flatten(&nif);
    if batches.is_empty() {
        return Err(format!("{}: no visible geometry", args.mesh));
    }
    Ok(Source { batches, vfs })
}

fn build_model(r: &Renderer, src: &Source) -> Model {
    r.load_model(&src.batches, &mut |tex| {
        let lower = tex.to_ascii_lowercase();
        let path = if lower.starts_with("textures\\") {
            lower
        } else {
            format!("textures\\{lower}")
        };
        src.vfs.read(&path).ok().flatten()
    })
}

fn render_png(args: &Args, src: &Source, out: &PathBuf) -> Result<(), String> {
    let gpu = Gpu::headless().map_err(|e| e.to_string())?;
    eprintln!("rendering on {}", gpu.adapter_name());
    let r = Renderer::new(gpu, COLOR_FORMAT);
    let model = build_model(&r, src);
    let cam = OrbitCamera::framing(model.bounds_min, model.bounds_max);
    let (w, h) = args.size;
    let img = r.render_to_rgba(&model, &cam, w, h, &Lighting::default());
    std::fs::write(out, png::encode_rgba(w, h, &img)).map_err(|e| format!("{}: {e}", out.display()))
}

struct Live {
    window: Arc<Window>,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    renderer: Renderer,
    model: Model,
    depth: wgpu::TextureView,
}

struct App {
    src: Source,
    title: String,
    live: Option<Live>,
    camera: OrbitCamera,
    home: OrbitCamera,
    dragging: bool,
    last_cursor: Option<(f64, f64)>,
    profiler: Profiler,
    last_title: Instant,
    error: Option<String>,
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
        let model = build_model(&renderer, &self.src);
        self.home = OrbitCamera::framing(model.bounds_min, model.bounds_max);
        self.camera = self.home;
        let depth = renderer.depth_target(config.width, config.height);
        window.set_title(&format!("{} - {}", self.title, renderer.gpu.adapter_name()));
        self.live = Some(Live {
            window,
            surface,
            config,
            renderer,
            model,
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

    fn redraw(&mut self) {
        let Some(l) = &self.live else { return };
        self.profiler.begin_frame();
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
            aspect: l.config.width as f32 / l.config.height as f32,
            clear: wgpu::Color {
                r: 0.05,
                g: 0.05,
                b: 0.06,
                a: 1.0,
            },
        };
        let camera = self.camera;
        self.profiler.scope("draw", || {
            l.renderer.draw(
                &mut encoder,
                &target,
                &l.model,
                &camera,
                &Lighting::default(),
            );
            l.renderer.gpu.queue.submit([encoder.finish()]);
        });
        l.window.pre_present_notify();
        l.renderer.gpu.queue.present(frame);
        self.profiler.end_frame();

        if self.last_title.elapsed().as_secs_f32() > 0.5 {
            self.last_title = Instant::now();
            let s = self.profiler.frame_summary();
            l.window.set_title(&format!(
                "{} - {} - {:.2} ms median, {:.2} ms p95",
                self.title,
                l.renderer.gpu.adapter_name(),
                s.p50,
                s.p95
            ));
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
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                match event.logical_key {
                    Key::Named(NamedKey::Escape) => el.exit(),
                    Key::Character(c) if c.eq_ignore_ascii_case("r") => self.camera = self.home,
                    _ => {}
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
                    self.camera.rotate(
                        -(p.0 - last.0) as f32 * 0.008,
                        (p.1 - last.1) as f32 * 0.008,
                    );
                }
                self.last_cursor = Some(p);
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let lines = match delta {
                    MouseScrollDelta::LineDelta(_, y) => y,
                    MouseScrollDelta::PixelDelta(p) => p.y as f32 / 40.0,
                };
                self.camera.zoom(0.9f32.powf(lines));
            }
            WindowEvent::RedrawRequested => self.redraw(),
            _ => {}
        }
    }

    fn about_to_wait(&mut self, _el: &ActiveEventLoop) {
        if let Some(l) = &self.live {
            l.window.request_redraw();
        }
    }
}

fn run() -> Result<(), String> {
    let args = parse_args()?;
    let src = load_source(&args)?;
    if let Some(out) = &args.png {
        return render_png(&args, &src, out);
    }
    let event_loop = EventLoop::new().map_err(|e| e.to_string())?;
    event_loop.set_control_flow(ControlFlow::Poll);
    let home = OrbitCamera::framing(glam_zero(), glam_zero());
    let mut app = App {
        src,
        title: format!("meshview - {}", args.mesh),
        live: None,
        camera: home,
        home,
        dragging: false,
        last_cursor: None,
        profiler: Profiler::new(240),
        last_title: Instant::now(),
        error: None,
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
            eprintln!("meshview: {e}");
            ExitCode::FAILURE
        }
    }
}

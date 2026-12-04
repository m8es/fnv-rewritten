//! Renders through whatever adapter is available (llvmpipe in CI and cloud
//! sessions). Skips with a message if there is no adapter at all.

use super::*;
use fnv_nif::Batch;

/// A unit cube centred on the origin, 200 units across, with normals.
fn cube() -> Batch {
    let mut b = Batch::default();
    let faces: [([f32; 3], [f32; 3], [f32; 3]); 6] = [
        ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]),
        ([-1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0]),
        ([0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
        ([0.0, -1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]),
        ([0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
        ([0.0, 0.0, -1.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]),
    ];
    for (n, u, v) in faces {
        let base = b.positions.len() as u32;
        for (su, sv) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
            b.positions.push(std::array::from_fn(|k| {
                100.0 * (n[k] + su * u[k] + sv * v[k])
            }));
            b.normals.push(n);
            b.uvs.push([(su + 1.0) / 2.0, (sv + 1.0) / 2.0]);
        }
        b.indices
            .extend([base, base + 1, base + 2, base, base + 2, base + 3]);
    }
    b
}

/// A renderer for one test at a time. Tests run on parallel threads, and
/// several devices at once on a CI machine's software adapter have
/// crashed the process inside the graphics stack (an access violation on
/// Windows); the game itself only ever has one device.
struct OneAtATime {
    renderer: Renderer,
    _turn: std::sync::MutexGuard<'static, ()>,
}

impl std::ops::Deref for OneAtATime {
    type Target = Renderer;

    fn deref(&self) -> &Renderer {
        &self.renderer
    }
}

fn renderer() -> Option<OneAtATime> {
    static TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());
    // A test that failed while holding the turn must not fail the rest.
    let turn = TURN
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    match Gpu::headless() {
        Ok(gpu) => {
            eprintln!("rendering on {}", gpu.adapter_name());
            Some(OneAtATime {
                renderer: Renderer::new(gpu, renderer::COLOR_FORMAT),
                _turn: turn,
            })
        }
        Err(e) => {
            eprintln!("no adapter, skipping: {e}");
            None
        }
    }
}

#[test]
fn renders_a_lit_cube() {
    let Some(r) = renderer() else { return };
    let model = r.load_model(&[cube()], &mut |_| None);
    assert_eq!(model.bounds_max, glam::Vec3::splat(100.0));
    let cam = OrbitCamera::framing(model.bounds_min, model.bounds_max);
    let (w, h) = (128, 96);
    let img = r.render_to_rgba(&model, &cam, w, h, &Lighting::default());
    assert_eq!(img.len(), (w * h * 4) as usize);

    let px = |x: u32, y: u32| &img[((y * w + x) * 4) as usize..((y * w + x) * 4 + 4) as usize];
    let background = px(0, 0).to_vec();
    let centre = px(w / 2, h / 2).to_vec();
    assert_ne!(background, centre, "the cube should cover the centre");
    // The cube covers a solid share of the image, and faces get different
    // shading from the directional light.
    let covered = img
        .chunks(4)
        .filter(|p| *p != background.as_slice())
        .count();
    assert!(
        covered > (w * h / 6) as usize && covered < (w * h) as usize,
        "covered {covered}"
    );
    let mut shades: Vec<u8> = img
        .chunks(4)
        .filter(|p| *p != background.as_slice())
        .map(|p| p[0])
        .collect();
    shades.sort_unstable();
    shades.dedup();
    assert!(
        shades.len() >= 2,
        "expected at least two differently lit faces"
    );

    let png = png::encode_rgba(w, h, &img);
    if let Some(dir) = std::env::var_os("FNV_RENDER_OUT") {
        std::fs::write(std::path::Path::new(&dir).join("cube.png"), png).unwrap();
    }
}

#[test]
fn alpha_tested_pixels_are_discarded() {
    let Some(r) = renderer() else { return };
    let mut b = cube();
    // Vertex colours with zero alpha, alpha test at 50%: nothing drawn.
    b.colors = vec![[1.0, 1.0, 1.0, 0.0]; b.positions.len()];
    b.material.alpha = Some(fnv_nif::Alpha {
        flags: 1 << 9,
        threshold: 128,
    });
    let model = r.load_model(&[b], &mut |_| None);
    let cam = OrbitCamera::framing(model.bounds_min, model.bounds_max);
    let img = r.render_to_rgba(&model, &cam, 64, 64, &Lighting::default());
    let bg = img[..4].to_vec();
    assert!(img.chunks(4).all(|p| p == bg.as_slice()));
}

#[test]
fn one_mesh_drawn_at_two_transforms() {
    let Some(r) = renderer() else { return };
    let cube = [cube()];
    let transforms = [
        glam::Mat4::from_translation(glam::Vec3::new(-400.0, 0.0, 0.0)),
        glam::Mat4::from_translation(glam::Vec3::new(400.0, 0.0, 0.0)),
    ];
    let model = r.load_instanced(
        &[MeshInstances {
            batches: &cube,
            transforms: &transforms,
        }],
        &mut |_| None,
    );
    assert_eq!(model.bounds_min.x, -500.0);
    assert_eq!(model.bounds_max.x, 500.0);
    // Look straight down the Y axis so left/right map to -X/+X.
    let cam = OrbitCamera {
        target: glam::Vec3::ZERO,
        distance: 2000.0,
        yaw: -std::f32::consts::FRAC_PI_2,
        pitch: 0.0,
        fov_y: 0.8,
    };
    let (w, h) = (160, 90);
    let img = r.render_to_rgba(&model, &cam, w, h, &Lighting::default());
    let bg = img[..4].to_vec();
    let covered = |x: u32| (0..h).any(|y| img[((y * w + x) * 4) as usize..][..4] != bg[..]);
    let cols: Vec<u32> = (0..w).filter(|&x| covered(x)).collect();
    assert!(
        cols.iter().any(|&x| x < w / 2) && cols.iter().any(|&x| x > w / 2),
        "both copies drawn: {cols:?}"
    );
    assert!(!covered(w / 2), "nothing between them");
}

#[test]
fn fog_amount_follows_the_power_curve() {
    let fog = |power| Fog {
        color: glam::Vec3::ONE,
        near: 100.0,
        far: 300.0,
        power,
    };
    assert_eq!(fog(0.5).amount(50.0), 0.0);
    assert_eq!(fog(0.5).amount(400.0), 1.0);
    assert!((fog(1.0).amount(150.0) - 0.25).abs() < 1e-6);
    assert!((fog(0.5).amount(150.0) - 0.5).abs() < 1e-6);
    assert!((fog(2.0).amount(150.0) - 0.0625).abs() < 1e-6);
    // Records without an exponent store zero: a straight line.
    assert!((fog(0.0).amount(150.0) - 0.25).abs() < 1e-6);
}

#[test]
fn a_lower_fog_power_thickens_the_fog_in_the_picture() {
    let Some(r) = renderer() else { return };
    let model = r.load_model(&[cube()], &mut |_| None);
    let cam = OrbitCamera::framing(model.bounds_min, model.bounds_max);
    let centre_of = (model.bounds_min + model.bounds_max) * 0.5;
    let far = cam.position().distance(centre_of) * 4.0;
    let color = glam::Vec3::new(0.0, 0.0, 1.0);
    let (w, h) = (64, 64);
    // How far the middle pixel is from pure fog (blue), per power.
    let away = |power: f32| {
        let light = Lighting {
            fog: Some(Fog {
                color,
                near: 0.0,
                far,
                power,
            }),
            ..Lighting::default()
        };
        let img = r.render_to_rgba(&model, &cam, w, h, &light);
        let p = &img[((h / 2 * w + w / 2) * 4) as usize..][..4];
        i32::from(p[0]) + i32::from(p[1]) + (255 - i32::from(p[2]))
    };
    let (thick, straight, thin) = (away(0.5), away(1.0), away(2.0));
    assert!(
        thick + 8 < straight && straight + 8 < thin,
        "{thick} {straight} {thin}"
    );
    // Zero means no exponent stored: the straight line.
    assert!((away(0.0) - straight).abs() <= 1);
}

#[test]
fn distant_geometry_turns_into_fog() {
    let Some(r) = renderer() else { return };
    let model = r.load_model(&[cube()], &mut |_| None);
    let cam = OrbitCamera::framing(model.bounds_min, model.bounds_max);
    let fog = glam::Vec3::new(0.5, 0.25, 0.0); // linear; sRGB output ≈ (188, 137, 0)
    let light = Lighting {
        fog: Some(Fog::linear(fog, 1.0, 2.0)),
        ..Lighting::default()
    };
    let (w, h) = (64, 64);
    let img = r.render_to_rgba(&model, &cam, w, h, &light);
    let centre = &img[((h / 2 * w + w / 2) * 4) as usize..][..4];
    let expect = fog.to_array().map(|c| {
        (if c <= 0.003_130_8 {
            c * 12.92
        } else {
            1.055 * c.powf(1.0 / 2.4) - 0.055
        } * 255.0)
            .round() as i32
    });
    for k in 0..3 {
        assert!(
            (centre[k] as i32 - expect[k]).abs() <= 2,
            "centre {centre:?} vs fog {expect:?}"
        );
    }
}

#[test]
fn sky_runs_from_horizon_to_zenith_with_the_sun_in_front() {
    let Some(r) = renderer() else { return };
    let model = r.load_model(&[], &mut |_| None);
    // Looking east along the horizon, tilted up so the top rows see high sky.
    let cam = FlyCamera {
        position: glam::Vec3::ZERO,
        yaw: 0.0,
        pitch: 0.6,
        fov_y: 1.4,
    };
    let sky = Sky {
        upper: glam::Vec3::new(0.0, 0.0, 1.0),
        lower: glam::Vec3::new(0.0, 1.0, 0.0),
        horizon: glam::Vec3::new(1.0, 0.0, 0.0),
        sun: glam::Vec3::ZERO,
        to_sun: glam::Vec3::X,
        clouds: Default::default(),
    };
    let light = Lighting {
        sky: Some(sky),
        ..Lighting::default()
    };
    let (w, h) = (32, 64);
    let px = |img: &[u8], x: u32, y: u32| img[((y * w + x) * 4) as usize..][..3].to_vec();
    let img = r.render_to_rgba(&model, &cam, w, h, &light);
    let (top, bottom) = (px(&img, w / 2, 0), px(&img, w / 2, h - 1));
    assert!(
        top[2] > 200 && top[0] < 30,
        "zenith is the upper colour: {top:?}"
    );
    assert!(
        bottom[0] > 200 && bottom[2] < 30,
        "horizon colour: {bottom:?}"
    );

    // Now with a white sun straight ahead on the horizon.
    let level = FlyCamera { pitch: 0.0, ..cam };
    let lit = Lighting {
        sky: Some(Sky {
            sun: glam::Vec3::ONE,
            ..sky
        }),
        ..light
    };
    let img = r.render_to_rgba(&model, &level, w, h, &lit);
    let centre = px(&img, w / 2, h / 2);
    assert!(centre.iter().all(|&c| c > 240), "sun disc: {centre:?}");
}

/// A wall at x = 100 facing a camera at the origin looking along +X,
/// unlit, with vertex alpha `a` and the given alpha flags.
fn wall(a: f32, flags: u16) -> Batch {
    let mut b = Batch::default();
    for (y, z) in [
        (-1000.0, -1000.0),
        (1000.0, -1000.0),
        (1000.0, 1000.0),
        (-1000.0, 1000.0),
    ] {
        b.positions.push([100.0, y, z]);
        b.normals.push([-1.0, 0.0, 0.0]);
        b.uvs.push([0.0, 0.0]);
        b.colors.push([1.0, 1.0, 1.0, a]);
    }
    b.indices.extend([0, 1, 2, 0, 2, 3]);
    b.material.unlit = true;
    b.material.alpha = Some(fnv_nif::Alpha {
        flags,
        threshold: 0,
    });
    b
}

#[test]
fn blend_modes_follow_the_alpha_property() {
    let Some(r) = renderer() else { return };
    let cam = FlyCamera {
        position: glam::Vec3::ZERO,
        yaw: 0.0,
        pitch: 0.0,
        fov_y: 1.0,
    };
    let light = Lighting {
        background: glam::Vec3::splat(0.4),
        ..Lighting::default()
    };
    let centre = |flags| {
        let model = r.load_model(&[wall(0.5, flags)], &mut |_| None);
        r.render_to_rgba(&model, &cam, 16, 16, &light)[(8 * 16 + 8) * 4]
    };
    // No texture means white. Additive (source alpha, one): 0.4 + 0.5 =
    // 0.9 -> sRGB ~243. Ordinary blending: 0.4 * 0.5 + 0.5 = 0.7 -> sRGB ~218.
    let additive = centre(0x100D);
    let ordinary = centre(0x12ED & !(1 << 9));
    assert!(additive.abs_diff(243) <= 3, "additive {additive}");
    assert!(ordinary.abs_diff(218) <= 3, "ordinary {ordinary}");
}

#[test]
fn unlit_falloff_fades_surfaces_seen_edge_on() {
    let Some(r) = renderer() else { return };
    let light = Lighting {
        background: glam::Vec3::splat(0.0),
        ..Lighting::default()
    };
    // Additive wall: the brightness that reaches the screen is its opacity.
    let mut b = wall(1.0, 0x100D);
    // Fully opaque face-on (cos 0.9 and up), invisible edge-on (cos 0.2 and down).
    b.material.falloff = Some([0.9, 0.2, 1.0, 0.0]);
    let model = r.load_model(&[b], &mut |_| None);
    let shot = |yaw: f32| {
        let cam = FlyCamera {
            position: glam::Vec3::ZERO,
            yaw,
            pitch: 0.0,
            fov_y: 0.2,
        };
        r.render_to_rgba(&model, &cam, 16, 16, &light)[(8 * 16 + 8) * 4]
    };
    let face_on = shot(0.0);
    // Looking 82° to the side, the wall is hit past the stop angle (cos ~0.14).
    let edge_on = shot(82f32.to_radians());
    assert!(face_on > 180, "face-on {face_on}");
    assert!(edge_on < 10, "edge-on {edge_on}");
}

#[test]
fn cloud_layers_follow_the_camera_and_take_the_layer_colour() {
    let Some(r) = renderer() else { return };
    // One layer: a ceiling 100 units above the eye, opaque white vertices.
    let mut ceiling = Batch::default();
    for (x, y) in [
        (-1000.0, -1000.0),
        (1000.0, -1000.0),
        (1000.0, 1000.0),
        (-1000.0, 1000.0),
    ] {
        ceiling.positions.push([x, y, 100.0]);
        ceiling.uvs.push([0.0, 0.0]);
        // Red vertices, as in the game's mesh: only their alpha counts.
        ceiling.colors.push([1.0, 0.0, 0.0, 1.0]);
    }
    ceiling.indices.extend([0, 1, 2, 0, 2, 3]);
    r.set_clouds(&[ceiling], &mut |_| None);
    let green = CloudLayer {
        color: glam::Vec3::Y,
        scroll: glam::Vec2::ZERO,
    };
    let sky = |clouds| Lighting {
        sky: Some(Sky {
            upper: glam::Vec3::Z,
            lower: glam::Vec3::Z,
            horizon: glam::Vec3::Z,
            sun: glam::Vec3::ZERO,
            to_sun: glam::Vec3::Z,
            clouds,
        }),
        // Fog right at the eye: clouds must ignore it.
        fog: Some(Fog::linear(glam::Vec3::ONE, 0.0, 1.0)),
        ..Lighting::default()
    };
    let model = r.load_model(&[], &mut |_| None);
    // Far from the origin and looking straight up: the layer moved along.
    let cam = FlyCamera {
        position: glam::Vec3::new(50_000.0, -20_000.0, 9_000.0),
        yaw: 0.0,
        pitch: 1.5,
        fov_y: 0.5,
    };
    let centre = |light: &Lighting| {
        r.render_to_rgba(&model, &cam, 16, 16, light)[(8 * 16 + 8) * 4..][..3].to_vec()
    };
    assert_eq!(
        centre(&sky([
            green,
            CloudLayer::default(),
            CloudLayer::default(),
            CloudLayer::default()
        ])),
        [0, 255, 0]
    );
    // A black layer colour hides the layer: the sky shows through.
    assert_eq!(centre(&sky(Default::default())), [0, 0, 255]);
    r.set_clouds(&[], &mut |_| None);
}

/// A 1×1 uncompressed BGRA DDS of one RGBA colour.
fn dds_1x1(rgba: [u8; 4]) -> Vec<u8> {
    let mut hdr = [0u32; 31];
    hdr[0] = 124;
    hdr[2] = 1;
    hdr[3] = 1;
    hdr[6] = 1;
    hdr[18] = 32;
    hdr[19] = 0x41; // RGB with alpha
    hdr[21] = 32;
    hdr[22..26].copy_from_slice(&[0x00FF_0000, 0x0000_FF00, 0x0000_00FF, 0xFF00_0000]);
    let mut f = b"DDS ".to_vec();
    for v in hdr {
        f.extend_from_slice(&v.to_le_bytes());
    }
    f.extend_from_slice(&[rgba[2], rgba[1], rgba[0], rgba[3]]);
    f
}

/// A lit wall at x = 100 facing -X, with U along +Y and V along +Z, using
/// `normals.dds` as its normal map.
fn lit_wall() -> Batch {
    let mut b = wall(1.0, 0);
    b.material.alpha = None;
    b.material.unlit = false;
    b.material.textures[1] = Some("normals.dds".into());
    b.bitangents = vec![[0.0, 1.0, 0.0]; 4];
    b.tangents = vec![[0.0, 0.0, 1.0]; 4];
    b
}

fn centre_red(r: &Renderer, model: &Model, light: &Lighting) -> u8 {
    let cam = FlyCamera {
        position: glam::Vec3::ZERO,
        yaw: 0.0,
        pitch: 0.0,
        fov_y: 0.5,
    };
    r.render_to_rgba(model, &cam, 16, 16, light)[(8 * 16 + 8) * 4]
}

#[test]
fn normal_maps_bend_the_lighting_along_u() {
    let Some(r) = renderer() else { return };
    // Light travelling towards +X and -Y: it comes from the +Y side.
    let light = Lighting {
        direction: glam::Vec3::new(1.0, -1.0, 0.0).normalize(),
        color: glam::Vec3::ONE,
        ambient: glam::Vec3::ZERO,
        ..Lighting::default()
    };
    let shade = |normal: [u8; 4]| {
        let map = dds_1x1(normal);
        let model = r.load_model(&[lit_wall()], &mut |p| {
            (p == "normals.dds").then(|| map.clone())
        });
        centre_red(&r, &model, &light)
    };
    let flat = shade([128, 128, 255, 0]);
    let towards = shade([218, 128, 218, 0]); // tilted 45° towards +U (+Y)
    let away = shade([37, 128, 218, 0]); // tilted 45° towards -U
    assert!(
        towards > flat + 20 && flat > away + 100,
        "{towards} {flat} {away}"
    );
    assert!(away < 10, "facing away from the light: {away}");
}

#[test]
fn specular_needs_the_flag_and_the_mask() {
    let Some(r) = renderer() else { return };
    // Light from the camera: the half vector is the wall normal.
    let light = Lighting {
        direction: glam::Vec3::X,
        color: glam::Vec3::splat(0.4),
        ambient: glam::Vec3::ZERO,
        ..Lighting::default()
    };
    let shade = |flags: u32, mask: u8| {
        let map = dds_1x1([128, 128, 255, mask]);
        let mut b = lit_wall();
        b.material.shader_flags = flags;
        // Ignored, as in the game: the highlight takes the light's colour.
        b.material.specular = [0.0; 3];
        b.material.glossiness = 50.0;
        let model = r.load_model(&[b], &mut |p| (p == "normals.dds").then(|| map.clone()));
        centre_red(&r, &model, &light)
    };
    let plain = shade(0, 255);
    let shiny = shade(1, 255);
    let masked = shade(1, 0);
    // 0.4 -> sRGB ~170; 0.4 + 0.4 -> ~231.
    assert!(plain.abs_diff(170) <= 3, "plain {plain}");
    assert!(shiny.abs_diff(231) <= 3, "shiny {shiny}");
    assert_eq!(masked, plain, "mask 0 removes the highlight");
}

#[test]
fn specular_fades_where_the_surface_turns_from_the_light() {
    let Some(r) = renderer() else { return };
    let map = dds_1x1([128, 128, 255, 255]);
    // Glossiness 1: the highlight is N.H itself, so it is easy to predict.
    let wall = |flags: u32| {
        let mut b = lit_wall();
        b.material.shader_flags = flags;
        b.material.glossiness = 1.0;
        r.load_model(&[b], &mut |p| (p == "normals.dds").then(|| map.clone()))
    };
    let (plain, shiny) = (wall(0), wall(1));
    // The wall faces the camera (-X); light comes from behind it, grazing,
    // so N.L is slightly negative: no diffuse light, but the game still
    // draws a dimmed highlight down to N.L = -0.5.
    let behind = |n_dot_l: f32| Lighting {
        direction: glam::Vec3::new(n_dot_l, 0.0, (1.0 - n_dot_l * n_dot_l).sqrt()),
        color: glam::Vec3::splat(0.5),
        ambient: glam::Vec3::ZERO,
        ..Lighting::default()
    };
    let grazing = behind(-0.2);
    assert!(centre_red(&r, &plain, &grazing) <= 1);
    assert!(centre_red(&r, &shiny, &grazing) > 20, "dimmed highlight");
    assert!(centre_red(&r, &shiny, &behind(-0.7)) <= 1, "gone past -0.5");
}

#[test]
fn sky_dome_mixes_weather_colours_by_vertex_weights() {
    let Some(r) = renderer() else { return };
    // A ceiling whose vertices weigh sky-lower and sky-upper half each,
    // at 50% opacity.
    let mut dome = Batch::default();
    for (x, y) in [
        (-1000.0, -1000.0),
        (1000.0, -1000.0),
        (1000.0, 1000.0),
        (-1000.0, 1000.0),
    ] {
        dome.positions.push([x, y, 100.0]);
        dome.colors.push([0.0, 0.5, 0.5, 0.5]);
    }
    dome.indices.extend([0, 1, 2, 0, 2, 3]);
    r.set_sky_dome(&[dome]);
    let light = |sun: glam::Vec3| Lighting {
        background: glam::Vec3::ZERO,
        sky: Some(Sky {
            upper: glam::Vec3::new(0.0, 0.0, 1.0),
            lower: glam::Vec3::new(0.0, 1.0, 0.0),
            horizon: glam::Vec3::X,
            sun,
            // Straight along the camera's view (pitch 1.5 rad).
            to_sun: glam::Vec3::new(1.5f32.cos(), 0.0, 1.5f32.sin()),
            clouds: Default::default(),
        }),
        ..Lighting::default()
    };
    let model = r.load_model(&[], &mut |_| None);
    let cam = FlyCamera {
        position: glam::Vec3::new(9_000.0, 0.0, 500.0),
        yaw: 0.0,
        pitch: 1.5,
        fov_y: 0.5,
    };
    let centre =
        |l: &Lighting| r.render_to_rgba(&model, &cam, 16, 16, l)[(8 * 16 + 8) * 4..][..3].to_vec();
    // (0, 0.5, 0.5) at half opacity over black: linear 0.25 -> sRGB 137.
    let plain = centre(&light(glam::Vec3::ZERO));
    assert_eq!(plain[0], 0);
    assert!(
        plain[1].abs_diff(137) <= 2 && plain[2].abs_diff(137) <= 2,
        "{plain:?}"
    );
    // The sun is added on top of the dome.
    let sunny = centre(&light(glam::Vec3::new(0.5, 0.0, 0.0)));
    assert!(sunny[0] > 150 && sunny[1] == plain[1], "{sunny:?}");
    r.set_sky_dome(&[]);
}

#[test]
fn offscreen_frames_and_stats() {
    let Some(r) = renderer() else { return };
    let model = r.load_model(&[cube()], &mut |_| None);
    assert_eq!(
        model.stats(),
        ModelStats {
            draws: 1,
            instances: 1,
            triangles: 12
        }
    );
    // Frames drawn into a kept target finish without a readback.
    let target = r.offscreen(64, 64);
    let cam = OrbitCamera::framing(model.bounds_min, model.bounds_max);
    for _ in 0..3 {
        r.render_offscreen(&target, &model, &cam, &Lighting::default());
    }
}

#[test]
fn instances_out_of_view_are_not_drawn() {
    let Some(r) = renderer() else { return };
    // Four cubes in a row along X, 10,000 units apart.
    let transforms: Vec<glam::Mat4> = (0..4)
        .map(|i| glam::Mat4::from_translation(glam::Vec3::new(i as f32 * 10_000.0, 0.0, 0.0)))
        .collect();
    let batches = [cube()];
    let model = r.load_instanced(
        &[MeshInstances {
            batches: &batches,
            transforms: &transforms,
        }],
        &mut |_| None,
    );
    assert_eq!((model.stats().instances, model.drawn().instances), (4, 0));
    let target = r.offscreen(64, 64);
    let light = Lighting::default();
    let look = |position: glam::Vec3, yaw: f32| FlyCamera {
        position,
        yaw,
        pitch: 0.0,
        fov_y: 50f32.to_radians(),
    };

    // From behind the row looking along it: all four.
    let behind = look(glam::Vec3::new(-2_000.0, 0.0, 0.0), 0.0);
    r.render_offscreen(&target, &model, &behind, &light);
    assert_eq!(model.drawn().instances, 4);
    assert_eq!(model.drawn().triangles, 48);

    // Between the second and third, looking on along the row: two.
    let between = look(glam::Vec3::new(15_000.0, 0.0, 0.0), 0.0);
    r.render_offscreen(&target, &model, &between, &light);
    assert_eq!(model.drawn().instances, 2);

    // Looking away from the row: none, and no draw call.
    let away = look(glam::Vec3::new(-2_000.0, 0.0, 0.0), std::f32::consts::PI);
    r.render_offscreen(&target, &model, &away, &light);
    assert_eq!((model.drawn().instances, model.drawn().draws), (0, 0));

    // Back to seeing everything: the picture matches a fresh, unculled
    // model's, so the instance buffer was restored correctly.
    let fresh = r.load_instanced(
        &[MeshInstances {
            batches: &batches,
            transforms: &transforms,
        }],
        &mut |_| None,
    );
    let a = r.render_to_rgba(&model, &behind, 64, 64, &light);
    let b = r.render_to_rgba(&fresh, &behind, 64, 64, &light);
    assert_eq!(a, b);
    // And a partly culled view matches too (the visible two are drawn).
    let a = r.render_to_rgba(&model, &between, 64, 64, &light);
    let b = r.render_to_rgba(&fresh, &between, 64, 64, &light);
    assert_eq!(a, b);
}

/// Placements can move between frames (a door leaf swinging): the
/// picture is the same as a model made with the placement there, on
/// either path, and culling follows the new place.
#[test]
fn placements_move_between_frames() {
    let (Ok(a), Ok(b)) = (Gpu::headless(), Gpu::headless()) else {
        eprintln!("no adapter, skipping");
        return;
    };
    for r in [
        Renderer::with_path(a, renderer::COLOR_FORMAT, false),
        Renderer::with_path(b, renderer::COLOR_FORMAT, true),
    ] {
        let batches = [cube()];
        let at = |x: f32| glam::Mat4::from_translation(glam::Vec3::new(x, 0.0, 0.0));
        let empty: [glam::Mat4; 0] = [];
        let model = r.load_instanced(
            &[
                // A mesh placed nowhere has no placements to move.
                MeshInstances {
                    batches: &batches,
                    transforms: &empty,
                },
                MeshInstances {
                    batches: &batches,
                    transforms: &[at(0.0), at(400.0)],
                },
            ],
            &mut |_| None,
        );
        let cam = FlyCamera {
            position: glam::Vec3::new(-1500.0, 0.0, 0.0),
            yaw: 0.0,
            pitch: 0.0,
            fov_y: 50f32.to_radians(),
        };
        let light = Lighting::default();
        let fresh = |second: f32| {
            r.load_instanced(
                &[MeshInstances {
                    batches: &batches,
                    transforms: &[at(0.0), at(second)],
                }],
                &mut |_| None,
            )
        };
        let shot = |m: &Model| r.render_to_rgba(m, &cam, 64, 48, &light);
        assert_eq!(shot(&model), shot(&fresh(400.0)));
        // Out of view behind the camera: culled.
        assert!(model.move_instance(1, 1, at(-5000.0)));
        assert_eq!(shot(&model), shot(&fresh(-5000.0)));
        assert_eq!(model.drawn().instances, 1);
        // Back into view somewhere else.
        assert!(model.move_instance(1, 1, at(900.0)));
        assert_eq!(shot(&model), shot(&fresh(900.0)));
        assert_eq!(model.drawn().instances, 2);
        // Hidden: not drawn, even when moved; shown again where it is.
        assert!(model.set_instance_hidden(1, 1, true));
        assert_eq!(shot(&model), shot(&fresh(-5000.0)));
        assert_eq!(model.drawn().instances, 1);
        assert!(model.move_instance(1, 1, at(400.0)));
        assert_eq!(model.drawn().instances, 1);
        assert!(model.set_instance_hidden(1, 1, false));
        assert_eq!(shot(&model), shot(&fresh(400.0)));
        assert_eq!(model.drawn().instances, 2);
        assert!(!model.set_instance_hidden(1, 2, true), "no third placement");
        assert!(!model.move_instance(0, 0, at(0.0)), "placed nowhere");
        assert!(!model.move_instance(1, 2, at(0.0)), "no third placement");
        assert!(!model.move_instance(5, 0, at(0.0)), "no such mesh");
    }
}

/// The two drawing paths must produce the same picture.
#[test]
fn both_drawing_paths_draw_the_same_picture() {
    let (Ok(a), Ok(b)) = (Gpu::headless(), Gpu::headless()) else {
        eprintln!("no adapter, skipping");
        return;
    };
    let supported = a.texture_array_size.is_some();
    let per_draw = Renderer::with_path(a, renderer::COLOR_FORMAT, false);
    let best = Renderer::with_path(b, renderer::COLOR_FORMAT, true);

    // Three meshes: a row of opaque cubes, a blended cube among them, and
    // an alpha-tested one, with vertex colours telling them apart.
    let tinted = |rgba: [f32; 4]| {
        let mut b = cube();
        b.colors = vec![rgba; b.positions.len()];
        b
    };
    let opaque = [tinted([1.0, 0.3, 0.2, 1.0]), tinted([0.2, 0.4, 1.0, 1.0])];
    let mut glass = tinted([0.3, 1.0, 0.4, 0.5]);
    glass.material.alpha = Some(fnv_nif::Alpha {
        flags: 0xED,
        threshold: 0,
    });
    let glass = [glass];
    let row: Vec<glam::Mat4> = (0..5)
        .map(|i| glam::Mat4::from_translation(glam::Vec3::new(0.0, i as f32 * 300.0, 0.0)))
        .collect();
    let front = [glam::Mat4::from_translation(glam::Vec3::new(
        -300.0, 600.0, 50.0,
    ))];
    let meshes = [
        MeshInstances {
            batches: &opaque,
            transforms: &row,
        },
        MeshInstances {
            batches: &glass,
            transforms: &front,
        },
    ];
    let cam = FlyCamera {
        position: glam::Vec3::new(-1500.0, 600.0, 200.0),
        yaw: 0.0,
        pitch: -0.1,
        fov_y: 50f32.to_radians(),
    };
    let light = Lighting::default();
    let (ma, mb) = (
        per_draw.load_instanced(&meshes, &mut |_| None),
        best.load_instanced(&meshes, &mut |_| None),
    );
    assert!(!ma.is_gpu_driven());
    assert_eq!(mb.is_gpu_driven(), supported);
    assert_eq!(ma.stats(), mb.stats());
    let (ia, ib) = (
        per_draw.render_to_rgba(&ma, &cam, 160, 120, &light),
        best.render_to_rgba(&mb, &cam, 160, 120, &light),
    );
    assert_eq!(ma.drawn(), mb.drawn());
    assert!(ia == ib, "the paths drew different pictures");
    // And the picture is not empty: the blended cube shows over the row.
    let distinct: std::collections::HashSet<&[u8]> = ia.chunks_exact(4).collect();
    assert!(distinct.len() > 4);
}

/// Preparing needs no GPU and can happen on another thread; uploading the
/// result gives the same model as loading in one step.
#[test]
fn prepare_on_a_worker_then_upload() {
    let Some(r) = renderer() else { return };
    let prepared = std::thread::spawn(|| {
        let batches = [cube()];
        let transforms = [
            glam::Mat4::IDENTITY,
            glam::Mat4::from_translation(glam::Vec3::new(400.0, 0.0, 0.0)),
        ];
        prepare(
            &[MeshInstances {
                batches: &batches,
                transforms: &transforms,
            }],
            &mut |_| None,
        )
        .with_payload(String::from("doors"))
    })
    .join()
    .unwrap();
    let uploaded = r.upload(prepared);
    // What the worker attached comes along, read back by its type.
    assert_eq!(
        uploaded.payload::<String>().map(String::as_str),
        Some("doors")
    );
    assert_eq!(uploaded.payload::<u32>(), None);
    let batches = [cube()];
    let transforms = [
        glam::Mat4::IDENTITY,
        glam::Mat4::from_translation(glam::Vec3::new(400.0, 0.0, 0.0)),
    ];
    let direct = r.load_instanced(
        &[MeshInstances {
            batches: &batches,
            transforms: &transforms,
        }],
        &mut |_| None,
    );
    assert_eq!(uploaded.stats(), direct.stats());
    assert_eq!(
        (uploaded.bounds_min, uploaded.bounds_max),
        (direct.bounds_min, direct.bounds_max)
    );
    let cam = OrbitCamera::framing(direct.bounds_min, direct.bounds_max);
    let light = Lighting::default();
    assert!(
        r.render_to_rgba(&uploaded, &cam, 96, 64, &light)
            == r.render_to_rgba(&direct, &cam, 96, 64, &light)
    );
}

/// A scene split into several models draws like the same scene as one
/// model, including a blended surface of one in front of another's solids.
#[test]
fn a_scene_of_several_models_draws_as_one() {
    let Some(r) = renderer() else { return };
    let tinted = |rgba: [f32; 4]| {
        let mut b = cube();
        b.colors = vec![rgba; b.positions.len()];
        b
    };
    let solid = [tinted([1.0, 0.3, 0.2, 1.0])];
    let mut glass = tinted([0.3, 1.0, 0.4, 0.5]);
    glass.material.alpha = Some(fnv_nif::Alpha {
        flags: 0xED,
        threshold: 0,
    });
    let glass = [glass];
    let at = |x: f32, y: f32| [glam::Mat4::from_translation(glam::Vec3::new(x, y, 0.0))];
    let (near, far, far2) = (at(-300.0, 0.0), at(300.0, 0.0), at(300.0, 400.0));
    // The glass is nearest the camera; the solids are behind it.
    let glass_mesh = MeshInstances {
        batches: &glass,
        transforms: &near,
    };
    let solid_a = MeshInstances {
        batches: &solid,
        transforms: &far,
    };
    let solid_b = MeshInstances {
        batches: &solid,
        transforms: &far2,
    };
    let whole = r.load_instanced(
        &[
            MeshInstances { ..glass_mesh },
            MeshInstances { ..solid_a },
            MeshInstances { ..solid_b },
        ],
        &mut |_| None,
    );
    // Split with the glass first, so drawing model by model would paint
    // it before the solids behind it.
    let parts = [
        r.load_instanced(&[glass_mesh], &mut |_| None),
        r.load_instanced(&[solid_a], &mut |_| None),
        r.load_instanced(&[solid_b], &mut |_| None),
    ];
    let cam = FlyCamera {
        position: glam::Vec3::new(-1500.0, 100.0, 150.0),
        yaw: 0.0,
        pitch: -0.05,
        fov_y: 50f32.to_radians(),
    };
    let light = Lighting::default();
    let one = r.render_to_rgba(&whole, &cam, 160, 120, &light);
    let refs: Vec<&Model> = parts.iter().collect();
    let many = r.render_scene_to_rgba(&refs, &cam, 160, 120, &light);
    assert!(one == many, "split scene drew differently");
    let drawn: u64 = parts.iter().map(|m| m.drawn().instances).sum();
    assert_eq!(drawn, whole.drawn().instances);
}

#[test]
fn surface_layers_are_drawn_before_other_blended_surfaces() {
    let Some(r) = renderer() else { return };
    let blended = Some(fnv_nif::Alpha {
        flags: 0x12ED & !(1 << 9),
        threshold: 0,
    });
    let coloured = |x: f32, rgba: [f32; 4], alpha| {
        let mut b = wall(1.0, 0);
        for p in &mut b.positions {
            p[0] = x;
        }
        b.colors = vec![rgba; 4];
        b.material.alpha = alpha;
        b
    };
    // Red glass in front of a ground whose texture layer is green. The
    // glass's model comes first, as a neighbouring cell's objects do.
    let glass = r.load_model(
        &[coloured(100.0, [1.0, 0.0, 0.0, 0.5], blended)],
        &mut |_| None,
    );
    let mut layer = coloured(200.0, [0.0, 1.0, 0.0, 1.0], blended);
    layer.surface_layer = true;
    let ground = r.load_model(
        &[coloured(200.0, [0.0, 0.0, 0.0, 1.0], None), layer],
        &mut |_| None,
    );
    let cam = FlyCamera {
        position: glam::Vec3::ZERO,
        yaw: 0.0,
        pitch: 0.0,
        fov_y: 1.0,
    };
    let img = r.render_scene_to_rgba(&[&glass, &ground], &cam, 16, 16, &Lighting::default());
    let centre = &img[(8 * 16 + 8) * 4..][..3];
    // Half red over green: both channels 0.5 -> sRGB ~188. Drawn the other
    // way round, the layer would cover the glass and leave no red.
    assert!(centre[0].abs_diff(188) <= 3, "{centre:?}");
    assert!(centre[1].abs_diff(188) <= 3, "{centre:?}");
}

#[test]
fn models_share_textures_and_free_them_with_the_last_user() {
    let Some(r) = renderer() else { return };
    let textured = |name: &str| {
        let mut b = wall(1.0, 0);
        b.material.alpha = None;
        b.material.textures[0] = Some(name.into());
        b
    };
    let red = dds_1x1([255, 0, 0, 255]);
    let green = dds_1x1([0, 255, 0, 255]);
    let mut files = |path: &str| {
        if path.contains("red") {
            Some(red.clone())
        } else if path.contains("green") {
            Some(green.clone())
        } else {
            None
        }
    };
    let before = r.texture_count();
    let a = r.load_model(&[textured("red.dds")], &mut files);
    let b = r.load_model(&[textured("red.dds")], &mut files);
    assert_eq!(r.texture_count(), before + 1, "one copy for two models");
    let light = Lighting::default();
    assert!(centre_red(&r, &a, &light) > 200);
    drop(a);
    assert_eq!(r.texture_count(), before + 1, "still used by the other");
    assert!(centre_red(&r, &b, &light) > 200);
    drop(b);
    assert_eq!(r.texture_count(), before);

    // A new texture takes the freed place, and the picture follows.
    let c = r.load_model(&[textured("green.dds")], &mut files);
    assert_eq!(r.texture_count(), before + 1);
    assert!(centre_red(&r, &c, &light) < 30);
    // A missing file is not pooled.
    let d = r.load_model(&[textured("missing.dds")], &mut files);
    assert_eq!(r.texture_count(), before + 1);
    drop((c, d));
    assert_eq!(r.texture_count(), before);
}

#[test]
fn prepared_models_skip_and_pin_textures_already_on_the_gpu() {
    let Some(r) = renderer() else { return };
    let mut b = wall(1.0, 0);
    b.material.alpha = None;
    b.material.textures[0] = Some("shared.dds".into());
    let batches = [b];
    let at = [glam::Mat4::IDENTITY];
    let mesh = || MeshInstances {
        batches: &batches,
        transforms: &at,
    };
    let red = dds_1x1([255, 0, 0, 255]);
    let reads = std::cell::Cell::new(0);
    let mut files = |_: &str| {
        reads.set(reads.get() + 1);
        Some(red.clone())
    };
    let before = r.texture_count();
    let index = r.texture_index();
    let share = || Some(index.clone());

    // Nothing on the GPU yet: the file is read.
    let first = crate::prepare_sharing(&[mesh()], &mut files, share());
    let with_file = first.byte_size();
    assert_eq!(reads.get(), 1);
    let first = r.upload(first);

    // Now it is: prepared on another thread, the file is not read again
    // and does not count towards the upload.
    let second = std::thread::scope(|s| {
        s.spawn(|| crate::prepare_sharing(&[mesh()], &mut |_| unreachable!(), share()))
            .join()
            .unwrap()
    });
    assert_eq!(second.byte_size() + red.len() as u64, with_file);

    // The only model using the texture goes away before the upload: the
    // pin keeps it, and the new model draws with it.
    drop(first);
    centre_red(
        &r,
        &r.load_model(&[cube()], &mut |_| None),
        &Lighting::default(),
    );
    assert_eq!(r.texture_count(), before + 1, "held for the pinned model");
    let second = r.upload(second);
    assert!(centre_red(&r, &second, &Lighting::default()) > 200);
    drop(second);
    assert_eq!(r.texture_count(), before);

    // A prepared model dropped without an upload ends its pins; the
    // texture goes with the next frame.
    let model = r.upload(crate::prepare_sharing(&[mesh()], &mut files, share()));
    let abandoned = crate::prepare_sharing(&[mesh()], &mut files, share());
    drop(model);
    assert_eq!(r.texture_count(), before + 1);
    drop(abandoned);
    centre_red(
        &r,
        &r.load_model(&[cube()], &mut |_| None),
        &Lighting::default(),
    );
    assert_eq!(r.texture_count(), before);
    assert_eq!(reads.get(), 2);
}

#[test]
fn the_picture_is_opaque_and_bright_layers_keep_their_light() {
    let Some(r) = renderer() else { return };
    let cam = FlyCamera {
        position: glam::Vec3::ZERO,
        yaw: 0.0,
        pitch: 0.0,
        fov_y: 1.0,
    };
    let light = Lighting {
        background: glam::Vec3::splat(0.4),
        ..Lighting::default()
    };
    // Two additive white walls at 0.5 over a 0.4 background add up to
    // 1.4 in the scene target: above white, which an 8-bit target would
    // have cut to 1.0 after the first two terms. A half-transparent black
    // wall in front then halves it: 0.7 (sRGB ~218), where cutting first
    // would have given 0.5 (sRGB ~188).
    let additive = |x: f32| {
        let mut b = wall(0.5, 0x100D);
        for p in &mut b.positions {
            p[0] = x;
        }
        b
    };
    let mut shade = wall(0.5, 0x12ED & !(1 << 9));
    shade.colors = vec![[0.0, 0.0, 0.0, 0.5]; 4];
    for p in &mut shade.positions {
        p[0] = 50.0;
    }
    let model = r.load_model(&[additive(100.0), additive(90.0), shade], &mut |_| None);
    let img = r.render_to_rgba(&model, &cam, 16, 16, &light);
    let centre = &img[(8 * 16 + 8) * 4..][..4];
    assert!(centre[0].abs_diff(218) <= 3, "{centre:?}");
    // Whatever was blended, the finished picture has no transparency.
    assert!(img.chunks_exact(4).all(|p| p[3] == 255));
}

#[test]
fn motion_vectors_follow_the_camera() {
    let Some(r) = renderer() else { return };
    let mut solid = wall(1.0, 0);
    solid.material.alpha = None;
    let model = r.load_model(&[solid], &mut |_| None);
    let light = Lighting::default();
    let at = |y: f32| FlyCamera {
        position: glam::Vec3::new(0.0, y, 0.0),
        yaw: 0.0,
        pitch: 0.0,
        fov_y: 1.0,
    };
    let centre = |r: &Renderer| r.read_motion()[8 * 16 + 8];
    let draw = |cam: &FlyCamera| r.render_to_rgba(&model, cam, 16, 16, &light);
    // No motion, up to the rounding of projecting a point twice (far
    // below a thousandth of a pixel).
    let still = |m: [f32; 2]| m[0].abs() < 1e-5 && m[1].abs() < 1e-5;

    // The first frame has no frame before it: nothing has moved.
    r.reset_history();
    draw(&at(0.0));
    assert_eq!(r.read_motion().len(), 16 * 16);
    assert!(still(centre(&r)), "{:?}", centre(&r));

    // The camera steps sideways: every point of the wall (which is
    // parallel to the picture) moves the same way on screen, by the
    // difference of where its middle is projected now and before.
    let (before, now) = (at(0.0), at(10.0));
    draw(&now);
    let project = |cam: &FlyCamera| {
        let clip = cam.view_projection(1.0) * glam::Vec4::new(100.0, 0.0, 0.0, 1.0);
        glam::Vec2::new(clip.x, clip.y) / clip.w
    };
    let expected = (project(&now) - project(&before)) * glam::Vec2::new(0.5, -0.5);
    assert!(
        expected.x.abs() > 0.01 && expected.y.abs() < 1e-6,
        "{expected}"
    );
    for motion in [centre(&r), r.read_motion()[3 * 16 + 12]] {
        assert!(
            (motion[0] - expected.x).abs() < 1e-3,
            "{motion:?} vs {expected}"
        );
        assert!(motion[1].abs() < 1e-3, "{motion:?}");
    }

    // Standing still again, and after a change of scene: no motion.
    draw(&now);
    assert!(still(centre(&r)), "{:?}", centre(&r));
    r.reset_history();
    draw(&at(500.0));
    assert!(still(centre(&r)), "{:?}", centre(&r));

    // A see-through wall writes no motion of its own.
    let glass = r.load_model(&[wall(0.5, 0x12ED & !(1 << 9))], &mut |_| None);
    r.reset_history();
    r.render_to_rgba(&glass, &at(0.0), 16, 16, &light);
    r.render_to_rgba(&glass, &at(10.0), 16, 16, &light);
    assert!(still(centre(&r)), "{:?}", centre(&r));
}

#[test]
fn solid_surfaces_write_their_normal_and_colour() {
    let Some(r) = renderer() else { return };
    let cam = FlyCamera {
        position: glam::Vec3::ZERO,
        yaw: 0.0,
        pitch: 0.0,
        fov_y: 0.5,
    };
    let centre = |r: &Renderer, which| {
        let picture = r.extra_to_rgba(which, 1.0);
        assert_eq!(picture.len(), 16 * 16 * 4);
        <[u8; 4]>::try_from(&picture[(8 * 16 + 8) * 4..][..4]).unwrap()
    };
    // A lit wall facing the camera (its normal is -X), tinted by its
    // vertex colours.
    let mut lit = lit_wall();
    lit.material.textures[1] = None;
    lit.colors = vec![[1.0, 0.5, 0.0, 1.0]; 4];
    let model = r.load_model(&[lit], &mut |_| None);
    r.render_to_rgba(&model, &cam, 16, 16, &Lighting::default());
    let normal = centre(&r, crate::Extra::Normals);
    assert!(normal[0] <= 1 && normal[1].abs_diff(128) <= 1 && normal[2].abs_diff(128) <= 1);
    assert_eq!(normal[3], 255);
    // The colour is the surface's own, whatever the light does to it
    // (0.5 linear is ~188 in sRGB).
    let albedo = centre(&r, crate::Extra::Albedo);
    assert!(
        albedo[0] >= 254 && albedo[1].abs_diff(188) <= 2 && albedo[2] <= 1,
        "{albedo:?}"
    );

    // Nothing solid: nothing written. A see-through wall leaves it so.
    let glass = r.load_model(&[wall(0.5, 0x12ED & !(1 << 9))], &mut |_| None);
    r.render_to_rgba(&glass, &cam, 16, 16, &Lighting::default());
    assert_eq!(centre(&r, crate::Extra::Normals), [0; 4]);
    assert_eq!(centre(&r, crate::Extra::Albedo), [0; 4]);
    // Motion as a picture: no movement is mid-grey.
    let motion = centre(&r, crate::Extra::Motion);
    assert!(motion[0].abs_diff(128) <= 1 && motion[1].abs_diff(128) <= 1);
}

#[test]
fn the_background_moves_as_the_camera_turns() {
    let Some(r) = renderer() else { return };
    // Nothing solid anywhere: every pixel is background.
    let model = r.load_model(&[], &mut |_| None);
    let light = Lighting::default();
    let looking = |yaw: f32, y: f32| FlyCamera {
        position: glam::Vec3::new(0.0, y, 0.0),
        yaw,
        pitch: 0.0,
        fov_y: 1.0,
    };
    let centre = |r: &Renderer| r.read_motion()[8 * 16 + 8];
    let draw = |cam: &FlyCamera| r.render_to_rgba(&model, cam, 16, 16, &light);

    // Moving sideways does not move what is infinitely far away.
    r.reset_history();
    draw(&looking(0.0, 0.0));
    draw(&looking(0.0, 500.0));
    let still = centre(&r);
    assert!(still[0].abs() < 1e-4 && still[1].abs() < 1e-4, "{still:?}");

    // Turning does: the point now in the middle of the picture was
    // elsewhere the frame before, by where its direction projected then.
    let (before, now) = (looking(0.0, 500.0), looking(0.1, 500.0));
    draw(&now);
    let clip = before.view_projection(1.0) * now.forward().extend(0.0);
    let expected = -glam::Vec2::new(clip.x, clip.y) / clip.w * glam::Vec2::new(0.5, -0.5);
    assert!(expected.x.abs() > 0.05, "{expected}");
    let turned = centre(&r);
    assert!(
        (turned[0] - expected.x).abs() < 5e-3,
        "{turned:?} vs {expected}"
    );
    assert!(turned[1].abs() < 5e-3, "{turned:?}");

    // A solid wall in front keeps its own motion.
    let mut solid = wall(1.0, 0);
    solid.material.alpha = None;
    let walled = r.load_model(&[solid], &mut |_| None);
    r.reset_history();
    r.render_to_rgba(&walled, &looking(0.0, 0.0), 16, 16, &light);
    r.render_to_rgba(&walled, &looking(0.0, 10.0), 16, 16, &light);
    assert!(centre(&r)[0].abs() > 0.01);
}

#[test]
fn jitter_shifts_the_picture_but_is_not_motion() {
    let Some(r) = renderer() else { return };
    // A wall whose edge runs through the picture: left half covered.
    let mut solid = wall(1.0, 0);
    solid.material.alpha = None;
    for p in &mut solid.positions {
        p[1] = p[1].max(0.37);
    }
    let model = r.load_model(&[solid], &mut |_| None);
    let cam = FlyCamera {
        position: glam::Vec3::ZERO,
        yaw: 0.0,
        pitch: 0.0,
        fov_y: 1.0,
    };
    let light = Lighting::default();
    let draw = || r.render_to_rgba(&model, &cam, 64, 64, &light);

    // Without jitter every frame is the same picture.
    r.reset_history();
    let plain = draw();
    assert!(plain == draw());

    // With it, frames differ along the edge (the wall is drawn a fraction
    // of a pixel elsewhere each time)...
    r.set_jitter(true);
    let frames: Vec<Vec<u8>> = (0..4).map(|_| draw()).collect();
    assert!(frames.windows(2).any(|w| w[0] != w[1]));
    // ...yet nothing has moved: the motion vectors of the still wall stay
    // far below a hundredth of a pixel.
    let worst = r
        .read_motion()
        .iter()
        .flatten()
        .fold(0.0f32, |m, v| m.max(v.abs()));
    assert!(worst * 64.0 < 0.01, "{worst}");

    // Off again: the plain picture is back.
    r.set_jitter(false);
    draw();
    assert!(plain == draw());
}

#[test]
fn point_lights_light_what_is_within_their_reach() {
    let Some(r) = renderer() else { return };
    let mut wall = lit_wall();
    wall.material.textures[1] = None;
    let batches = [wall];
    let at = [glam::Mat4::IDENTITY];
    let lit_by = |lights: Vec<crate::PointLight>| {
        let prepared = crate::prepare(
            &[MeshInstances {
                batches: &batches,
                transforms: &at,
            }],
            &mut |_| None,
        );
        r.upload(prepared.with_lights(lights))
    };
    // No sun and no ambient light: only the lamps count.
    let dark = Lighting {
        color: glam::Vec3::ZERO,
        ambient: glam::Vec3::ZERO,
        ..Lighting::default()
    };
    let cam = FlyCamera {
        position: glam::Vec3::ZERO,
        yaw: 0.0,
        pitch: 0.0,
        fov_y: 1.0,
    };
    let lamp = |x: f32, radius: f32| crate::PointLight {
        position: glam::Vec3::new(x, 0.0, 0.0),
        radius,
        color: glam::Vec3::new(1.0, 0.5, 0.0),
    };
    let picture = |model: &Model| r.render_to_rgba(model, &cam, 16, 16, &dark);
    let pixel = |img: &[u8], x: usize, y: usize| [img[(y * 16 + x) * 4], img[(y * 16 + x) * 4 + 1]];

    // Without a lamp the wall is black.
    assert_eq!(pixel(&picture(&lit_by(Vec::new())), 8, 8), [0, 0]);

    // A lamp 50 units in front of the wall, reaching 200: straight ahead
    // of it the wall gets 1 - (50/200)^2 = 0.9375 of its light (sRGB ~248
    // for red, ~182 for the half-strength green), less towards the edges.
    let img = picture(&lit_by(vec![lamp(50.0, 200.0)]));
    let (middle, corner) = (pixel(&img, 8, 8), pixel(&img, 1, 1));
    assert!(
        middle[0].abs_diff(248) <= 3 && middle[1].abs_diff(182) <= 3,
        "{middle:?}"
    );
    assert!(corner[0] < middle[0] && corner[1] < middle[1], "{corner:?}");

    // Out of reach: nothing. Behind the wall: nothing either.
    assert_eq!(
        pixel(&picture(&lit_by(vec![lamp(50.0, 40.0)])), 8, 8),
        [0, 0]
    );
    assert_eq!(
        pixel(&picture(&lit_by(vec![lamp(150.0, 200.0)])), 8, 8),
        [0, 0]
    );

    // More lamps than the shaders take: the nearest ones are used, so the
    // one that lights the middle (nearest the camera) is still there.
    let mut many: Vec<_> = (0..crate::MAX_POINT_LIGHTS + 20)
        .map(|i| lamp(-5000.0 - i as f32, 10.0))
        .collect();
    many.push(lamp(50.0, 200.0));
    let crowded = pixel(&picture(&lit_by(many)), 8, 8);
    assert!(crowded[0].abs_diff(248) <= 3, "{crowded:?}");
}

/// A wall with a doorway-sized portal in it: through the opening the far
/// space's cube shows, around it the wall; from behind the doorway's plane
/// the portal shows nothing.
#[test]
fn portals_show_the_far_side_through_the_opening() {
    let Some(r) = renderer() else { return };
    let mut wall = wall(1.0, 0);
    wall.material.alpha = None;
    let near = r.load_model(&[wall], &mut |_| None);
    let mut red = cube();
    red.colors = vec![[1.0, 0.0, 0.0, 1.0]; red.positions.len()];
    red.material.unlit = true;
    // In the far space the cube is 5000 further along X than it would
    // be behind the wall.
    let far = r.load_instanced(
        &[MeshInstances {
            batches: &[red],
            transforms: &[glam::Mat4::from_translation(glam::Vec3::new(
                5600.0, 0.0, 0.0,
            ))],
        }],
        &mut |_| None,
    );
    let v = glam::Vec3::new;
    let portal = || Portal {
        opening: [
            v(99.0, -200.0, -200.0),
            v(99.0, 200.0, -200.0),
            v(99.0, 200.0, 200.0),
            v(99.0, -200.0, 200.0),
        ],
        plane: glam::Vec4::new(1.0, 0.0, 0.0, -99.0),
        link: glam::Mat4::from_translation(v(5000.0, 0.0, 0.0)),
        models: vec![&far],
        light: Lighting::default(),
    };
    let (w, h) = (64, 64);
    let shoot = |position: glam::Vec3, portals: &[Portal<'_>]| {
        let cam = FlyCamera {
            position,
            yaw: 0.0,
            pitch: 0.0,
            fov_y: 0.5,
        };
        r.render_through_to_rgba(&[&near], &cam, (w, h), &Lighting::default(), portals)
    };
    let pixel = |img: &[u8], x: u32, y: u32| {
        let i = ((y * w + x) * 4) as usize;
        [img[i], img[i + 1], img[i + 2]]
    };
    let eye = v(-1500.0, 0.0, 0.0);
    let plain = shoot(eye, &[]);
    let through = shoot(eye, &[portal()]);
    assert_eq!(pixel(&plain, 32, 32), [255, 255, 255], "the wall");
    let centre = pixel(&through, 32, 32);
    assert!(
        centre[0] > 200 && centre[1] < 30 && centre[2] < 30,
        "{centre:?}"
    );
    assert_eq!(
        pixel(&through, 2, 2),
        pixel(&plain, 2, 2),
        "around the opening"
    );
    // Standing past the doorway's plane: no portal.
    let past = v(150.0, 0.0, 0.0);
    assert_eq!(shoot(past, &[portal()]), shoot(past, &[]));
}

/// A skinned batch posed on the GPU: at rest it draws as the same batch
/// unskinned; with its bones moved out of view it is gone; back at rest
/// it is back. On both drawing paths.
#[test]
fn skinned_batches_follow_their_pose() {
    let (Ok(a), Ok(b)) = (Gpu::headless(), Gpu::headless()) else {
        eprintln!("no adapter, skipping");
        return;
    };
    for r in [
        Renderer::with_path(a, renderer::COLOR_FORMAT, false),
        Renderer::with_path(b, renderer::COLOR_FORMAT, true),
    ] {
        let mut plain = wall(1.0, 0);
        plain.material.alpha = None;
        let mut skinned = plain.clone();
        skinned.skin = Some(fnv_nif::skin::SkinBinding {
            bones: vec!["A".into(), "B".into()],
            offsets: vec![fnv_nif::Xf::IDENTITY; 2],
            indices: vec![[0, 0, 0, 0], [0, 0, 0, 0], [1, 0, 0, 0], [1, 0, 0, 0]],
            weights: vec![[1.0, 0.0, 0.0, 0.0]; 4],
        });
        let cam = FlyCamera {
            position: glam::Vec3::ZERO,
            yaw: 0.0,
            pitch: 0.0,
            fov_y: 0.5,
        };
        let light = Lighting::default();
        let shot = |m: &Model| r.render_to_rgba(m, &cam, 32, 32, &light);
        let reference = shot(&r.load_model(&[plain], &mut |_| None));
        let empty = shot(&r.load_model(&[], &mut |_| None));
        let model = r.load_model(std::slice::from_ref(&skinned), &mut |_| None);
        let pose = r.skinned(&model, 0, 0, &skinned).expect("a skinned batch");
        assert_eq!(pose.bones(), 2);
        r.pose(&pose, &[glam::Mat4::IDENTITY; 2]);
        assert_eq!(shot(&model), reference, "at rest");
        let away = glam::Mat4::from_translation(glam::Vec3::new(0.0, 0.0, 50_000.0));
        r.pose(&pose, &[away, away]);
        assert_eq!(shot(&model), empty, "moved out of view");
        r.pose(&pose, &[]);
        assert_eq!(shot(&model), reference, "back at rest");
        assert!(
            r.skinned(&model, 0, 0, &Batch::default()).is_none(),
            "no skin"
        );
    }
}

#[test]
fn text_is_drawn_where_its_glyphs_are_lit() {
    use crate::text::{TextOverlay, CELL, FONT};
    let Some(r) = renderer() else { return };
    let (device, queue) = (&r.gpu.device, &r.gpu.queue);
    let (w, h) = (64u32, 16u32);
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: renderer::COLOR_FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let view = texture.create_view(&Default::default());
    let mut text = TextOverlay::new(device, queue, renderer::COLOR_FORMAT);
    let mut encoder = device.create_command_encoder(&Default::default());
    encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: None,
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: &view,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Clear(wgpu::Color {
                    r: 0.0,
                    g: 0.0,
                    b: 1.0,
                    a: 1.0,
                }),
                store: wgpu::StoreOp::Store,
            },
        })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    // `T` then `.` in white at scale 1 from (2, 2); a line laid out and
    // cleared away draws nothing.
    text.line("lost", 0.0, 0.0, 1, [1.0, 0.0, 0.0, 1.0]);
    text.clear();
    let below = text.line("T.", 2.0, 2.0, 1, [1.0, 1.0, 1.0, 1.0]);
    assert_eq!(below, 2.0 + CELL.1 as f32 + 1.0);
    text.draw(device, queue, &mut encoder, &view, (w, h), 1);
    let row = (w * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
    let readback = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: (row * h) as u64,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    encoder.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture: &texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &readback,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(row),
                rows_per_image: Some(h),
            },
        },
        wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
    );
    queue.submit([encoder.finish()]);
    let slice = readback.slice(..);
    slice.map_async(wgpu::MapMode::Read, |_| {});
    let _ = device.poll(wgpu::PollType::Wait {
        submission_index: None,
        timeout: None,
    });
    let data = slice.get_mapped_range().unwrap().to_vec();
    let px = |x: u32, y: u32| {
        let at = (y * row + x * 4) as usize;
        [data[at], data[at + 1], data[at + 2]]
    };
    let t = FONT[(b'T' - b' ') as usize];
    for y in 0..7u32 {
        for x in 0..5u32 {
            let lit = t[y as usize] & (0x10 >> x) != 0;
            let p = px(2 + x, 2 + y);
            if lit {
                assert_eq!(p, [255, 255, 255], "T at {x},{y}");
            } else {
                // Off texels show the background or the shadow.
                assert!(p[0] < 64, "T gap at {x},{y}: {p:?}");
            }
        }
    }
    // The shadow (black at 80%): under the top bar's right end, one
    // pixel down and right, darkening the blue.
    let shade = px(7, 3);
    assert!(
        shade[0] == 0 && shade[1] == 0 && shade[2] < 160,
        "{shade:?}"
    );
    // Nothing from the cleared line; the background elsewhere.
    assert_eq!(px(60, 14), [0, 0, 255]);
}

#[test]
fn gpu_time_is_measured_per_pass() {
    let Some(r) = renderer() else { return };
    if !r
        .gpu
        .device
        .features()
        .contains(crate::timing::GpuTimer::FEATURES)
    {
        eprintln!("no timestamp queries, skipping");
        return;
    }
    let model = r.load_model(&[cube()], &mut |_| None);
    let cam = OrbitCamera::framing(model.bounds_min, model.bounds_max);
    let offscreen = r.offscreen(32, 32);
    for _ in 0..6 {
        r.gpu_begin_frame();
        let mut encoder = r.gpu.device.create_command_encoder(&Default::default());
        r.draw(
            &mut encoder,
            &offscreen.target(wgpu::Color::BLACK),
            &model,
            &cam,
            &Lighting::default(),
        );
        r.gpu_mark(&mut encoder, "after");
        r.gpu_end_frame(&mut encoder);
        r.gpu.queue.submit([encoder.finish()]);
        r.gpu_submitted();
        let _ = r.gpu.device.poll(wgpu::PollType::Wait {
            submission_index: None,
            timeout: None,
        });
    }
    let times: Vec<(&str, f32)> = r.gpu_times(|t| t.to_vec());
    let labels: Vec<&str> = times.iter().map(|t| t.0).collect();
    assert_eq!(labels, ["scene", "resolve", "after"]);
    assert!(
        times.iter().all(|t| t.1 >= 0.0 && t.1 < 1000.0),
        "{times:?}"
    );
}

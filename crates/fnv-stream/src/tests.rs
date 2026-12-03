//! Streams a synthetic world: every cell holds one cube at its centre.
//! Needs any graphics adapter (software ones included); skips without.

use super::*;
use fnv_nif::Batch;
use fnv_render::{Gpu, Lighting, MeshInstances, OrbitCamera};
use std::sync::atomic::{AtomicUsize, Ordering};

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
                500.0 * (n[k] + su * u[k] + sv * v[k])
            }));
            b.normals.push(n);
            b.uvs.push([0.0, 0.0]);
        }
        b.indices
            .extend([base, base + 1, base + 2, base, base + 2, base + 3]);
    }
    b
}

/// A loader for the synthetic world, counting how often it runs. Column
/// 50 is empty and column 60 fails to load.
fn world(loads: Arc<AtomicUsize>) -> Arc<Loader> {
    Arc::new(move |(x, y): Grid| {
        loads.fetch_add(1, Ordering::SeqCst);
        match x {
            50 => return Ok(None),
            60 => return Err(format!("cell {x},{y} is broken")),
            _ => {}
        }
        let at = [glam::Mat4::from_translation(glam::Vec3::new(
            (x as f32 + 0.5) * CELL_SIZE,
            (y as f32 + 0.5) * CELL_SIZE,
            0.0,
        ))];
        let batches = [cube()];
        Ok(Some(fnv_render::prepare(
            &[MeshInstances {
                batches: &batches,
                transforms: &at,
            }],
            &mut |_| None,
        )))
    })
}

fn renderer() -> Option<Renderer> {
    match Gpu::headless() {
        Ok(gpu) => Some(Renderer::new(gpu, fnv_render::renderer::COLOR_FORMAT)),
        Err(e) => {
            eprintln!("no adapter, skipping: {e}");
            None
        }
    }
}

#[test]
fn grid_positions() {
    assert_eq!(grid_of(0.0, 0.0), (0, 0));
    assert_eq!(grid_of(4095.9, -0.1), (0, -1));
    assert_eq!(grid_of(-4096.0, 8192.0), (-1, 2));
    assert_eq!(rings((0, 0), (2, -3)), 3);
}

#[test]
fn loads_what_is_near_and_drops_what_is_far() {
    let Some(r) = renderer() else { return };
    let loads = Arc::new(AtomicUsize::new(0));
    let mut s = Streamer::new(JobSystem::new(2), 1, world(loads.clone()));

    // The first frame only asks; nothing is drawn yet and nothing blocks.
    let first = s.update(&r, (0, 0), u64::MAX);
    assert_eq!(first.requested, 9);
    assert_eq!(first.ready + first.pending, 9);

    let settled = s.settle(&r, (0, 0));
    assert_eq!((settled.ready, settled.pending), (9, 0));
    assert_eq!((s.models().len(), loads.load(Ordering::SeqCst)), (9, 9));

    // One cell east: three new cells; the column left behind is within the
    // margin and stays.
    let moved = s.settle(&r, (1, 0));
    assert_eq!((moved.ready, loads.load(Ordering::SeqCst)), (12, 12));
    // Back again: nothing is loaded twice.
    let back = s.settle(&r, (0, 0));
    assert_eq!((back.ready, back.requested), (12, 0));
    assert_eq!(loads.load(Ordering::SeqCst), 12);

    // Far away: everything from before is dropped.
    let far = s.update(&r, (10, 10), u64::MAX);
    assert_eq!((far.dropped, far.requested), (12, 9));
    let far = s.settle(&r, (10, 10));
    assert_eq!(far.ready, 9);
    assert!(s.errors().is_empty());

    // The loaded cells draw as one scene.
    let models = s.models();
    let cam = OrbitCamera::framing(
        glam::Vec3::new(9.0 * CELL_SIZE, 9.0 * CELL_SIZE, -500.0),
        glam::Vec3::new(12.0 * CELL_SIZE, 12.0 * CELL_SIZE, 500.0),
    );
    let image = r.render_scene_to_rgba(&models, &cam, 96, 96, &Lighting::default());
    let distinct: std::collections::HashSet<&[u8]> = image.chunks_exact(4).collect();
    assert!(distinct.len() > 2, "the cubes should show");
    let drawn: u64 = models.iter().map(|m| m.drawn().instances).sum();
    assert_eq!(drawn, 9);
}

#[test]
fn uploads_stay_within_the_frame_budget() {
    let Some(r) = renderer() else { return };
    let mut s = Streamer::new(JobSystem::new(2), 2, world(Arc::new(AtomicUsize::new(0))));
    // A budget smaller than any cell: exactly one cell a frame.
    let mut frames_with_uploads = 0;
    loop {
        let u = s.update(&r, (0, 0), 1);
        assert!(u.uploaded <= 1, "more than the budget allows");
        frames_with_uploads += u.uploaded;
        if u.pending == 0 {
            assert_eq!(u.ready, 25);
            break;
        }
        std::thread::yield_now();
    }
    assert_eq!(frames_with_uploads, 25);
}

#[test]
fn empty_and_broken_cells_are_remembered() {
    let Some(r) = renderer() else { return };
    let loads = Arc::new(AtomicUsize::new(0));
    let mut s = Streamer::new(JobSystem::new(2), 0, world(loads.clone()));
    assert_eq!(s.settle(&r, (50, 0)).ready, 0);
    assert_eq!(s.settle(&r, (60, 3)).ready, 0);
    assert_eq!(s.errors(), [((60, 3), "cell 60,3 is broken".to_string())]);
    // Asking again does not load them again.
    s.settle(&r, (60, 3));
    assert_eq!(loads.load(Ordering::SeqCst), 2);
}

#[test]
fn far_cells_stay_cached_within_the_memory_budget() {
    let Some(r) = renderer() else { return };
    let loads = Arc::new(AtomicUsize::new(0));
    let mut s = Streamer::new(JobSystem::new(2), 0, world(loads.clone()));
    let here = s.settle(&r, (0, 0));
    let cell = here.loaded_bytes;
    assert!(cell > 0 && here.ready == 1);

    // Room for three cells. Walking away keeps the cells behind in memory
    // but out of the picture.
    s.set_memory_budget(cell * 3);
    s.settle(&r, (5, 0));
    let third = s.settle(&r, (10, 0));
    assert_eq!((third.ready, third.cached, third.dropped), (1, 2, 0));
    assert_eq!(third.loaded_bytes, cell * 3);
    assert_eq!(s.models().len(), 1);

    // Coming back to a cached cell needs no load.
    let before = loads.load(Ordering::SeqCst);
    let back = s.update(&r, (5, 0), u64::MAX);
    assert_eq!((back.requested, back.ready, back.cached), (0, 1, 2));
    assert_eq!(loads.load(Ordering::SeqCst), before);

    // A fourth cell goes over the budget: the farthest cached one is
    // freed, never one that is drawn.
    let fourth = s.settle(&r, (12, 0));
    assert_eq!((fourth.ready, fourth.cached), (1, 2));
    assert_eq!(fourth.loaded_bytes, cell * 3);
    let again = s.update(&r, (0, 0), u64::MAX);
    assert_eq!(again.requested, 1, "(0, 0) was the one freed");

    // Without a budget, cached cells are freed at once.
    s.set_memory_budget(0);
    let none = s.settle(&r, (0, 0));
    assert_eq!((none.ready, none.cached, none.loaded_bytes), (1, 0, cell));
}

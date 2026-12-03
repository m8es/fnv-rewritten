//! Render real meshes from the owner's archives offscreen. Run with
//! `FNV_DATA="<FNV>/Data" FNV_RENDER_OUT=<dir> cargo test -p fnv-render --release -- --ignored`.

use fnv_render::{png, Gpu, Lighting, OrbitCamera, Renderer};

#[test]
#[ignore = "needs FNV_DATA pointing at the game's Data folder"]
fn renders_real_meshes_with_textures() {
    let Some(dir) = std::env::var_os("FNV_DATA").map(std::path::PathBuf::from) else {
        eprintln!("FNV_DATA not set; skipping");
        return;
    };
    let Ok(gpu) = Gpu::headless() else {
        eprintln!("no adapter; skipping");
        return;
    };
    let r = Renderer::new(gpu, fnv_render::renderer::COLOR_FORMAT);
    let archives: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .filter(|e| {
            e.path()
                .extension()
                .is_some_and(|x| x.eq_ignore_ascii_case("bsa"))
        })
        .filter_map(|e| fnv_bsa::Archive::open(e.path()).ok())
        .collect();
    let read = |path: &str| {
        archives
            .iter()
            .find_map(|a| a.read_path(path).ok().flatten())
    };
    let meshes: Vec<String> = archives
        .iter()
        .flat_map(|a| a.entries().iter().map(|e| e.path.clone()))
        .filter(|p| p.ends_with(".nif") && p.contains("weapons"))
        .take(4)
        .collect();
    let (mut rendered, mut textured) = (0, 0);
    for path in &meshes {
        let nif = fnv_nif::Nif::parse(&read(path).unwrap()).unwrap();
        let batches = fnv_nif::flatten(&nif);
        let mut found = 0;
        let model = r.load_model(&batches, &mut |tex| {
            let p = tex.to_ascii_lowercase();
            let p = if p.starts_with("textures\\") {
                p
            } else {
                format!("textures\\{p}")
            };
            let bytes = read(&p);
            found += bytes.is_some() as usize;
            bytes
        });
        let cam = OrbitCamera::framing(model.bounds_min, model.bounds_max);
        let img = r.render_to_rgba(&model, &cam, 256, 192, &Lighting::default());
        let bg = img[..4].to_vec();
        let covered = img.chunks(4).filter(|p| *p != bg.as_slice()).count();
        eprintln!(
            "{path}: {} batches, {found} textures found, {covered} px covered",
            batches.len()
        );
        assert!(covered > 500, "{path} rendered almost nothing");
        rendered += 1;
        textured += (found > 0) as usize;
        if let Some(out) = std::env::var_os("FNV_RENDER_OUT") {
            let name = path
                .rsplit('\\')
                .next()
                .unwrap_or("mesh")
                .replace(".nif", ".png");
            std::fs::write(
                std::path::Path::new(&out).join(name),
                png::encode_rgba(256, 192, &img),
            )
            .unwrap();
        }
    }
    assert!(rendered > 0);
    assert!(textured > 0, "no mesh found its diffuse texture");
}

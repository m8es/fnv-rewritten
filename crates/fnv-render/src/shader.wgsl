// Static mesh shading: one directional light plus ambient, diffuse texture,
// tangent-space normal map with its alpha as the specular mask (Blinn-Phong
// highlight for materials with the specular shader flag), vertex colours,
// alpha test. Faithful-look basics; the full lighting model
// (docs/rendering.md) replaces this.
//
// This file is the shading every path shares. It follows `frame.wgsl` and
// is itself followed by one "material source" file, which says where a
// draw's material and textures come from and declares the instance
// inputs: `material_classic.wgsl` (one bind group per draw) today.
// The material source provides:
//   struct Instance            per-instance vertex inputs (c0..c3 = matrix)
//   fn instance_material(inst) -> u32
//   fn material_of(id) -> Material
//   fn sample_diffuse(id, uv) / fn sample_normal(id, uv) -> vec4<f32>

struct Material {
    // x: alpha-test threshold (0 = off), y: use vertex colours, z: unlit,
    // w: additive (fog fades it out instead of tinting it)
    params: vec4<f32>,
    // Unlit effects' view-angle fade: cos start angle, cos stop angle,
    // opacity at start, opacity at stop (1, 0, 1, 1 = off).
    falloff: vec4<f32>,
    // rgb: colour scale (unlit effects' emissive), a: material alpha
    tint: vec4<f32>,
    // xy: texture coordinate offset (scrolling cloud layers), z: 1 = no fog,
    // w: 1 = sky dome (vertex colour holds horizon/lower/upper weights)
    uv: vec4<f32>,
    // rgb: 1 = highlight on (the specular shader flag), 0 = off;
    // a: glossiness exponent
    specular: vec4<f32>,
};

struct VsIn {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) color: vec4<f32>,
    // Surface directions of increasing U and V; zero when the mesh has none.
    @location(8) along_u: vec3<f32>,
    @location(9) along_v: vec3<f32>,
};

struct VsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) normal: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) color: vec4<f32>,
    @location(3) world: vec3<f32>,
    @location(4) along_u: vec3<f32>,
    @location(5) along_v: vec3<f32>,
    @location(6) @interpolate(flat) material: u32,
    // Where the point is on screen now and where it was the frame before.
    @location(7) clip_now: vec4<f32>,
    @location(8) clip_before: vec4<f32>,
};

struct FsOut {
    @location(0) color: vec4<f32>,
    // How far the surface moved on screen since the frame before, in
    // screen widths and heights (x to the right, y down); see resolve.rs.
    @location(1) motion: vec2<f32>,
    // The surface's normal in the world, packed from -1..1 into 0..1.
    @location(2) normal: vec4<f32>,
    // The surface's own colour before any light.
    @location(3) albedo: vec4<f32>,
};

@vertex
fn vs_main(v: VsIn, inst: Instance) -> VsOut {
    var o: VsOut;
    let model = mat4x4<f32>(inst.c0, inst.c1, inst.c2, inst.c3);
    let world = model * vec4<f32>(v.position, 1.0);
    o.clip = frame.view_proj * world;
    o.clip_now = o.clip;
    // Static geometry: the same place in the world the frame before.
    o.clip_before = frame.prev_view_proj * world;
    o.world = world.xyz;
    // Scales are uniform, so the model matrix rotates normals correctly.
    o.normal = (model * vec4<f32>(v.normal, 0.0)).xyz;
    o.along_u = (model * vec4<f32>(v.along_u, 0.0)).xyz;
    o.along_v = (model * vec4<f32>(v.along_v, 0.0)).xyz;
    o.material = instance_material(inst);
    o.uv = v.uv + material_of(o.material).uv.xy;
    o.color = v.color;
    return o;
}

@fragment
fn fs_main(i: VsOut) -> FsOut {
    let material = material_of(i.material);
    // Both textures are sampled before any branching, as sampling needs.
    let tex = sample_diffuse(i.material, i.uv);
    let nm = sample_normal(i.material, i.uv);
    var base = tex;
    if (material.params.y > 0.5) {
        base = base * i.color;
    }
    if (material.uv.w > 0.5) {
        let w = i.color.rgb;
        let sky = w.r * frame.horizon.rgb + w.g * frame.sky_lower.rgb + w.b * frame.sky_upper.rgb;
        base = vec4<f32>(sky, i.color.a);
    }
    base = base * material.tint;
    let to_eye = normalize(frame.camera_pos.xyz - i.world);
    // Meshes without normals count as facing the viewer.
    var facing = 1.0;
    if (dot(i.normal, i.normal) > 1e-8) {
        facing = abs(dot(normalize(i.normal), to_eye));
    }
    let fo = material.falloff;
    let ft = clamp((facing - fo.y) / max(fo.x - fo.y, 1e-4), 0.0, 1.0);
    base.a = base.a * mix(fo.w, fo.z, ft);
    if (material.params.x > 0.0 && base.a < material.params.x) {
        discard;
    }
    var lit = base.rgb;
    // The normal light is worked out with; towards the eye for surfaces
    // that have none.
    var surface_normal = to_eye;
    if (dot(i.normal, i.normal) > 1e-8) {
        surface_normal = normalize(i.normal);
    }
    if (material.params.z < 0.5) {
        var n = normalize(i.normal);
        // DirectX-style maps: red along +U, green along +V.
        if (dot(i.along_u, i.along_u) > 1e-8 && dot(i.along_v, i.along_v) > 1e-8) {
            let t = nm.xyz * 2.0 - 1.0;
            n = normalize(t.x * normalize(i.along_u) + t.y * normalize(i.along_v) + t.z * n);
        }
        surface_normal = n;
        let to_light = -frame.light_dir.xyz;
        let diffuse = max(dot(n, to_light), 0.0);
        lit = base.rgb * (frame.ambient.rgb + frame.light_color.rgb * diffuse);
        // Placed lights: full at the light, fading with the square of the
        // distance to nothing at its radius (see lights.rs). Only the
        // lights of this pixel's screen tile are worked out.
        let words = tile_lights(i.clip.xy);
        for (var half = 0u; half < 2u; half = half + 1u) {
            var bits = words.x;
            if (half == 1u) {
                bits = words.y;
            }
            while (bits != 0u) {
                let bit = countTrailingZeros(bits);
                bits = bits & (bits - 1u);
                let light = point_lights.lights[half * 32u + bit];
                let to_it = light.position_radius.xyz - i.world;
                let reach = light.position_radius.w;
                let fade = clamp(1.0 - dot(to_it, to_it) / (reach * reach), 0.0, 1.0);
                let facing_it = max(dot(n, normalize(to_it)), 0.0);
                lit = lit + base.rgb * light.color.rgb * (facing_it * fade);
            }
        }
        // The sun's highlight as the game's shaders draw it: Blinn-Phong
        // with the material's glossiness, masked by the normal map's
        // alpha, in the light's colour (the material's specular colour is
        // not used), faded out where the surface turns from the light
        // (scaled by N.L + 0.5 once N.L is at most 0.2), and clamped to 1.
        if (dot(material.specular.rgb, material.specular.rgb) > 0.0) {
            let n_dot_l = dot(n, to_light);
            let h = normalize(to_light + to_eye);
            let n_dot_h = clamp(dot(n, h), 0.0, 1.0);
            var highlight = select(0.0, pow(n_dot_h, material.specular.a), n_dot_h > 0.0) * nm.a;
            if (n_dot_l <= 0.2) {
                highlight = highlight * clamp(n_dot_l + 0.5, 0.0, 1.0);
            }
            lit = lit + min(material.specular.rgb * frame.light_color.rgb * highlight, vec3<f32>(1.0));
        }
    }
    if (frame.fog_color.a > 0.5 && material.uv.z < 0.5) {
        let d = distance(i.world, frame.camera_pos.xyz);
        let straight = clamp((d - frame.fog_params.x) / max(frame.fog_params.y - frame.fog_params.x, 1.0), 0.0, 1.0);
        // The game's curve; pow is not defined at 0 on every GPU.
        let f = select(0.0, pow(straight, frame.fog_params.z), straight > 0.0);
        let fog_target = select(frame.fog_color.rgb, vec3<f32>(0.0), material.params.w > 0.5);
        lit = mix(lit, fog_target, f);
    }
    // Jitter is not movement: take it out of both positions.
    let now = i.clip_now.xy / i.clip_now.w - frame.jitter.xy;
    let before = i.clip_before.xy / i.clip_before.w - frame.jitter.zw;
    var o: FsOut;
    o.color = vec4<f32>(lit, base.a);
    o.motion = (now - before) * vec2<f32>(0.5, -0.5);
    o.normal = vec4<f32>(surface_normal * 0.5 + 0.5, 1.0);
    o.albedo = vec4<f32>(base.rgb, 1.0);
    return o;
}

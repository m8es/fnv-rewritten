// Static mesh shading: one directional light plus ambient, diffuse texture,
// vertex colours, alpha test. Faithful-look basics; the full lighting model
// (docs/rendering.md) replaces this.

struct Material {
    // x: alpha-test threshold (0 = off), y: use vertex colours, z: unlit,
    // w: additive (fog fades it out instead of tinting it)
    params: vec4<f32>,
    // Unlit effects' view-angle fade: cos start angle, cos stop angle,
    // opacity at start, opacity at stop (1, 0, 1, 1 = off).
    falloff: vec4<f32>,
    // rgb: colour scale (unlit effects' emissive), a: material alpha
    tint: vec4<f32>,
    // xy: texture coordinate offset (scrolling cloud layers), z: 1 = no fog
    uv: vec4<f32>,
};

@group(1) @binding(0) var diffuse_tex: texture_2d<f32>;
@group(1) @binding(1) var diffuse_sampler: sampler;
@group(1) @binding(2) var<uniform> material: Material;

struct VsIn {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) color: vec4<f32>,
};

struct Instance {
    @location(4) c0: vec4<f32>,
    @location(5) c1: vec4<f32>,
    @location(6) c2: vec4<f32>,
    @location(7) c3: vec4<f32>,
};

struct VsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) normal: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) color: vec4<f32>,
    @location(3) world: vec3<f32>,
};

@vertex
fn vs_main(v: VsIn, inst: Instance) -> VsOut {
    var o: VsOut;
    let model = mat4x4<f32>(inst.c0, inst.c1, inst.c2, inst.c3);
    let world = model * vec4<f32>(v.position, 1.0);
    o.clip = frame.view_proj * world;
    o.world = world.xyz;
    // Scales are uniform, so the model matrix rotates normals correctly.
    o.normal = (model * vec4<f32>(v.normal, 0.0)).xyz;
    o.uv = v.uv + material.uv.xy;
    o.color = v.color;
    return o;
}

@fragment
fn fs_main(i: VsOut) -> @location(0) vec4<f32> {
    let tex = textureSample(diffuse_tex, diffuse_sampler, i.uv);
    var base = tex;
    if (material.params.y > 0.5) {
        base = base * i.color;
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
    if (material.params.z < 0.5) {
        let n = normalize(i.normal);
        let diffuse = max(dot(n, -frame.light_dir.xyz), 0.0);
        lit = base.rgb * (frame.ambient.rgb + frame.light_color.rgb * diffuse);
    }
    if (frame.fog_color.a > 0.5 && material.uv.z < 0.5) {
        let d = distance(i.world, frame.camera_pos.xyz);
        let f = clamp((d - frame.fog_params.x) / max(frame.fog_params.y - frame.fog_params.x, 1.0), 0.0, 1.0);
        let fog_target = select(frame.fog_color.rgb, vec3<f32>(0.0), material.params.w > 0.5);
        lit = mix(lit, fog_target, f);
    }
    return vec4<f32>(lit, base.a);
}

// Static mesh shading: one directional light plus ambient, diffuse texture,
// vertex colours, alpha test. Faithful-look basics; the full lighting model
// (docs/rendering.md) replaces this.

struct Frame {
    view_proj: mat4x4<f32>,
    // xyz: direction the light travels, w unused
    light_dir: vec4<f32>,
    light_color: vec4<f32>,
    ambient: vec4<f32>,
    // rgb: fog colour, a: 1 when fog is on
    fog_color: vec4<f32>,
    // x: fog start distance, y: full-fog distance
    fog_params: vec4<f32>,
    camera_pos: vec4<f32>,
};

struct Material {
    // x: alpha-test threshold (0 = off), y: use vertex colours, z: unlit
    params: vec4<f32>,
};

@group(0) @binding(0) var<uniform> frame: Frame;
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
    o.uv = v.uv;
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
    if (material.params.x > 0.0 && base.a < material.params.x) {
        discard;
    }
    if (material.params.z > 0.5) {
        return base;
    }
    let n = normalize(i.normal);
    let diffuse = max(dot(n, -frame.light_dir.xyz), 0.0);
    var lit = base.rgb * (frame.ambient.rgb + frame.light_color.rgb * diffuse);
    if (frame.fog_color.a > 0.5) {
        let d = distance(i.world, frame.camera_pos.xyz);
        let f = clamp((d - frame.fog_params.x) / max(frame.fog_params.y - frame.fog_params.x, 1.0), 0.0, 1.0);
        lit = mix(lit, frame.fog_color.rgb, f);
    }
    return vec4<f32>(lit, base.a);
}

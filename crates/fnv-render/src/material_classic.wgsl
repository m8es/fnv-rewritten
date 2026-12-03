// Material source: one bind group per draw. Every draw binds its own
// diffuse texture, normal map and material values, so the material ID is
// not needed. Works on every backend.

@group(1) @binding(0) var diffuse_tex: texture_2d<f32>;
@group(1) @binding(1) var diffuse_sampler: sampler;
@group(1) @binding(2) var<uniform> material: Material;
@group(1) @binding(3) var normal_tex: texture_2d<f32>;

struct Instance {
    @location(4) c0: vec4<f32>,
    @location(5) c1: vec4<f32>,
    @location(6) c2: vec4<f32>,
    @location(7) c3: vec4<f32>,
};

fn instance_material(inst: Instance) -> u32 {
    return 0u;
}

fn material_of(id: u32) -> Material {
    return material;
}

fn sample_diffuse(id: u32, uv: vec2<f32>) -> vec4<f32> {
    return textureSample(diffuse_tex, diffuse_sampler, uv);
}

fn sample_normal(id: u32, uv: vec2<f32>) -> vec4<f32> {
    return textureSample(normal_tex, diffuse_sampler, uv);
}

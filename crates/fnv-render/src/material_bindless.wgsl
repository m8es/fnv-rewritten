// Material source: every texture of the scene in one array, bound once
// per frame, and every material of a model in one storage buffer, bound
// once per model. Each instance
// carries the ID of its batch's material, so batches that differ only by
// material or texture need no bind group change between them and can be
// submitted together. Needs texture binding arrays indexed per pixel.

struct MaterialEntry {
    values: Material,
    // x: diffuse texture index, y: normal map index
    textures: vec4<u32>,
};

@group(1) @binding(0) var textures: binding_array<texture_2d<f32>>;
@group(1) @binding(1) var texture_sampler: sampler;
@group(2) @binding(0) var<storage, read> materials: array<MaterialEntry>;

struct Instance {
    @location(4) c0: vec4<f32>,
    @location(5) c1: vec4<f32>,
    @location(6) c2: vec4<f32>,
    @location(7) c3: vec4<f32>,
    @location(10) material: u32,
};

fn instance_material(inst: Instance) -> u32 {
    return inst.material;
}

fn material_of(id: u32) -> Material {
    return materials[id].values;
}

fn sample_diffuse(id: u32, uv: vec2<f32>) -> vec4<f32> {
    return textureSample(textures[materials[id].textures.x], texture_sampler, uv);
}

fn sample_normal(id: u32, uv: vec2<f32>) -> vec4<f32> {
    return textureSample(textures[materials[id].textures.y], texture_sampler, uv);
}

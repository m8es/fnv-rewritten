// Resolve: the scene, drawn in linear light with headroom above white,
// is written to the picture's own format. For now colours pass through
// unchanged and values above white clip. The game's own image-space
// settings (`IMGS`: its HDR eye adaptation, bloom, tint and contrast)
// and optional tone curves are applied here once they are read.

@group(0) @binding(0) var scene: texture_2d<f32>;

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    // One triangle that covers the whole target.
    let x = f32(i32(index & 1u) * 4 - 1);
    let y = f32(i32(index >> 1u) * 4 - 1);
    return vec4<f32>(x, y, 0.0, 1.0);
}

@fragment
fn fs_main(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    let colour = textureLoad(scene, vec2<i32>(at.xy), 0);
    return vec4<f32>(colour.rgb, 1.0);
}

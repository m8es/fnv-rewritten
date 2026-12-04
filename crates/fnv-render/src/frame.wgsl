// Per-frame uniforms shared by every pipeline (prepended to each shader).

struct Frame {
    view_proj: mat4x4<f32>,
    // Clip space back to world space, for sky rays.
    inv_view_proj: mat4x4<f32>,
    // The view-projection of the frame before, for motion vectors (this
    // frame's when there is no frame before).
    prev_view_proj: mat4x4<f32>,
    // xyz: direction the light travels, w unused
    light_dir: vec4<f32>,
    light_color: vec4<f32>,
    ambient: vec4<f32>,
    // rgb: fog colour, a: 1 when fog is on
    fog_color: vec4<f32>,
    // x: fog start distance, y: full-fog distance, z: exponent of the curve between
    fog_params: vec4<f32>,
    camera_pos: vec4<f32>,
    sky_upper: vec4<f32>,
    sky_lower: vec4<f32>,
    // rgb: horizon colour, a: 1 when the sky is drawn
    horizon: vec4<f32>,
    sun_color: vec4<f32>,
    // xyz: unit vector towards the sun
    to_sun: vec4<f32>,
    // Sub-pixel offset of the projection in clip units: xy this frame,
    // zw the frame before (zero while nothing jitters the camera).
    jitter: vec4<f32>,
};

@group(0) @binding(0) var<uniform> frame: Frame;

// The point lights nearest the camera this frame.
struct PointLight {
    // xyz: where it is, w: how far it reaches
    position_radius: vec4<f32>,
    // rgb: linear colour (brightness included)
    color: vec4<f32>,
};

struct PointLights {
    // x: how many of the lights are in use; y, z: screen tiles across, down
    count: vec4<u32>,
    // xy: the picture's size in pixels
    screen: vec4<f32>,
    lights: array<PointLight, 64>,
    // For each screen tile, a bit per light whose reach can touch it:
    // two tiles per entry (low word, high word, low word, high word).
    tiles: array<vec4<u32>, 72>,
};

// The lights that can touch the pixel at `pixel` (frame coordinates):
// the low and high words of its tile's mask.
fn tile_lights(pixel: vec2<f32>) -> vec2<u32> {
    let grid = vec2<f32>(f32(point_lights.count.y), f32(point_lights.count.z));
    let at = clamp(pixel / point_lights.screen.xy * grid, vec2<f32>(0.0), grid - vec2<f32>(1.0));
    let tile = u32(at.y) * point_lights.count.y + u32(at.x);
    let entry = point_lights.tiles[tile / 2u];
    if (tile % 2u == 0u) {
        return entry.xy;
    }
    return entry.zw;
}

@group(0) @binding(1) var<uniform> point_lights: PointLights;

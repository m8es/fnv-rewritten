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
    // x: fog start distance, y: full-fog distance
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
    // x: how many of the lights are in use
    count: vec4<u32>,
    lights: array<PointLight, 64>,
};

@group(0) @binding(1) var<uniform> point_lights: PointLights;

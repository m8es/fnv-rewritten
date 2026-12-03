// Full-screen sky passes: a triangle behind everything, shaded per pixel by
// its view ray. `fs_sky` is a stand-in gradient (horizon -> sky lower ->
// sky upper) for when the game's dome mesh is not loaded; `fs_sun` adds the
// sun disc and glow over the dome.

struct SkyOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) ndc: vec2<f32>,
};

@vertex
fn vs_sky(@builtin(vertex_index) i: u32) -> SkyOut {
    // (-1,-1), (3,-1), (-1,3): covers the screen.
    let p = vec2<f32>(f32((i << 1u) & 2u) * 2.0 - 1.0, f32(i & 2u) * 2.0 - 1.0);
    var o: SkyOut;
    o.clip = vec4<f32>(p, 1.0, 1.0);
    o.ndc = p;
    return o;
}

fn unproject(ndc: vec2<f32>, z: f32) -> vec3<f32> {
    let w = frame.inv_view_proj * vec4<f32>(ndc, z, 1.0);
    return w.xyz / w.w;
}

fn view_ray(ndc: vec2<f32>) -> vec3<f32> {
    return normalize(unproject(ndc, 0.5) - unproject(ndc, 0.0));
}

// The sun disc (about 2 degrees, soft rim) and a wide glow around it.
fn sun(dir: vec3<f32>) -> vec3<f32> {
    let s = dot(dir, frame.to_sun.xyz);
    let disc = smoothstep(0.99935, 0.99965, s);
    let glow = pow(max(s, 0.0), 64.0) * 0.35;
    return frame.sun_color.rgb * (disc + glow) * step(-0.02, dir.z);
}

// Gradient sky with the sun, for when no sky dome mesh is set.
@fragment
fn fs_sky(i: SkyOut) -> @location(0) vec4<f32> {
    let dir = view_ray(i.ndc);
    var c = mix(frame.horizon.rgb, frame.sky_lower.rgb, smoothstep(0.0, 0.2, dir.z));
    c = mix(c, frame.sky_upper.rgb, smoothstep(0.2, 0.7, dir.z));
    return vec4<f32>(c + sun(dir), 1.0);
}

// The sun alone, added over a sky dome.
@fragment
fn fs_sun(i: SkyOut) -> @location(0) vec4<f32> {
    return vec4<f32>(sun(view_ray(i.ndc)), 0.0);
}

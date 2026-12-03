// Sky dome: a full-screen triangle behind everything. Each pixel's view
// ray is shaded by elevation (horizon -> sky lower -> sky upper, as the
// game's sky mesh colours run), plus the sun disc and its glow.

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

@fragment
fn fs_sky(i: SkyOut) -> @location(0) vec4<f32> {
    let dir = normalize(unproject(i.ndc, 0.5) - unproject(i.ndc, 0.0));
    let e = dir.z;
    var c = mix(frame.horizon.rgb, frame.sky_lower.rgb, smoothstep(0.0, 0.2, e));
    c = mix(c, frame.sky_upper.rgb, smoothstep(0.2, 0.7, e));
    let s = dot(dir, frame.to_sun.xyz);
    // Disc of about 2 degrees with a soft rim, then a wide glow.
    let disc = smoothstep(0.99935, 0.99965, s);
    let glow = pow(max(s, 0.0), 64.0) * 0.35;
    c = c + frame.sun_color.rgb * (disc + glow) * step(-0.02, e);
    return vec4<f32>(c, 1.0);
}

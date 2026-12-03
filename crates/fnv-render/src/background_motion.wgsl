// Motion for the background: where nothing solid was drawn, what is seen
// is infinitely far away (the sky), and it moves on screen only as the
// camera turns. Drawn last in the scene pass, over the pixels still at
// the far depth, writing the motion target only.

struct Out {
    @builtin(position) clip: vec4<f32>,
    @location(0) ndc: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> Out {
    // One triangle that covers the whole target, at the far depth.
    let x = f32(i32(index & 1u) * 4 - 1);
    let y = f32(i32(index >> 1u) * 4 - 1);
    var o: Out;
    o.clip = vec4<f32>(x, y, 1.0, 1.0);
    o.ndc = vec2<f32>(x, y);
    return o;
}

struct Extras {
    @location(1) motion: vec2<f32>,
};

@fragment
fn fs_main(i: Out) -> Extras {
    // The direction this pixel looks in, from two points on its ray.
    let near = frame.inv_view_proj * vec4<f32>(i.ndc, 0.0, 1.0);
    let far = frame.inv_view_proj * vec4<f32>(i.ndc, 1.0, 1.0);
    let direction = far.xyz / far.w - near.xyz / near.w;
    // Where a point infinitely far that way was the frame before. Jitter
    // is not movement: it is taken out of both positions.
    let before = frame.prev_view_proj * vec4<f32>(direction, 0.0);
    var o: Extras;
    o.motion = vec2<f32>(0.0);
    if (before.w > 0.0) {
        let now = i.ndc - frame.jitter.xy;
        let then = before.xy / before.w - frame.jitter.zw;
        o.motion = (now - then) * vec2<f32>(0.5, -0.5);
    }
    return o;
}

// Doorways that show another space. The opening's quad is drawn twice
// after the scene: first where it is visible (depth test against the
// scene), marking the stencil with the doorway's number; then, where the
// stencil holds that number, writing the far depth so the far side's
// geometry can be drawn there whatever stood in front of it (the painted
// doorway of a solid wall).

struct Out {
    @builtin(position) clip: vec4<f32>,
};

@vertex
fn vs_main(@location(0) position: vec3<f32>) -> Out {
    var o: Out;
    o.clip = frame.view_proj * vec4<f32>(position, 1.0);
    return o;
}

@fragment
fn fs_mark(i: Out) {
}

struct Punched {
    @builtin(frag_depth) depth: f32,
};

@fragment
fn fs_punch(i: Out) -> Punched {
    var o: Punched;
    o.depth = 1.0;
    return o;
}

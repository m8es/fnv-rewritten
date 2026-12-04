// Skinning: each vertex of a skinned batch, posed by its bones, written
// over the batch's vertices in the model's vertex buffer (the 72-byte
// layout of mesh.rs: position, normal, UV, colour, along U, along V).
// A vertex moves by the weighted sum of its (up to four) bones' palette
// matrices; one no bone moves stays as it is.

struct Params {
    // Where the batch's first vertex is in `posed`, in floats.
    first: u32,
    count: u32,
    _pad0: u32,
    _pad1: u32,
};

@group(0) @binding(0) var<storage, read> rest: array<f32>;
// Five words a vertex: four bone indices (one byte each), four weights.
@group(0) @binding(1) var<storage, read> stream: array<u32>;
@group(0) @binding(2) var<storage, read> palette: array<mat4x4<f32>>;
@group(0) @binding(3) var<uniform> params: Params;
@group(0) @binding(4) var<storage, read_write> posed: array<f32>;

fn read3(at: u32) -> vec3<f32> {
    return vec3<f32>(rest[at], rest[at + 1u], rest[at + 2u]);
}

fn write3(at: u32, v: vec3<f32>) {
    posed[at] = v.x;
    posed[at + 1u] = v.y;
    posed[at + 2u] = v.z;
}

fn direction(m: mat4x4<f32>, d: vec3<f32>) -> vec3<f32> {
    let moved = (m * vec4<f32>(d, 0.0)).xyz;
    let len = length(moved);
    return select(vec3<f32>(0.0), moved / len, len > 0.0);
}

@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let v = id.x;
    if (v >= params.count) {
        return;
    }
    let r = v * 18u;
    let s = v * 5u;
    let packed = stream[s];
    var m = mat4x4<f32>(vec4<f32>(0.0), vec4<f32>(0.0), vec4<f32>(0.0), vec4<f32>(0.0));
    var total = 0.0;
    for (var k = 0u; k < 4u; k = k + 1u) {
        let w = bitcast<f32>(stream[s + 1u + k]);
        if (w > 0.0) {
            let bone = (packed >> (8u * k)) & 255u;
            m = m + palette[bone] * w;
            total = total + w;
        }
    }
    if (total <= 0.0) {
        m = mat4x4<f32>(
            vec4<f32>(1.0, 0.0, 0.0, 0.0),
            vec4<f32>(0.0, 1.0, 0.0, 0.0),
            vec4<f32>(0.0, 0.0, 1.0, 0.0),
            vec4<f32>(0.0, 0.0, 0.0, 1.0),
        );
    }
    let o = params.first + r;
    write3(o, (m * vec4<f32>(read3(r), 1.0)).xyz);
    write3(o + 3u, direction(m, read3(r + 3u)));
    // UV and colour as they are.
    for (var i = 6u; i < 12u; i = i + 1u) {
        posed[o + i] = rest[r + i];
    }
    write3(o + 12u, direction(m, read3(r + 12u)));
    write3(o + 15u, direction(m, read3(r + 15u)));
}

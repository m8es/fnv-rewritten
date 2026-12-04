// On-screen text: each glyph is a quad of one 6 by 8 cell of the font
// strip, drawn at a whole-number scale; texels that are off are discarded.

struct Screen {
    size: vec2<f32>,
    scale: f32,
    pad: f32,
};

@group(0) @binding(0) var<uniform> screen: Screen;
@group(0) @binding(1) var font: texture_2d<f32>;

struct Glyph {
    @location(0) at: vec2<f32>,
    @location(1) code: u32,
    @location(2) colour: vec4<f32>,
};

struct Out {
    @builtin(position) position: vec4<f32>,
    @location(0) cell: vec2<f32>,
    @location(1) @interpolate(flat) code: u32,
    @location(2) colour: vec4<f32>,
};

const CELL: vec2<f32> = vec2<f32>(6.0, 8.0);

@vertex
fn vs_main(@builtin(vertex_index) index: u32, glyph: Glyph) -> Out {
    // Four corners as a triangle strip.
    let corner = vec2<f32>(f32(index & 1u), f32(index >> 1u));
    let pixel = glyph.at + corner * CELL * screen.scale;
    let ndc = pixel / screen.size * 2.0 - 1.0;
    var out: Out;
    out.position = vec4<f32>(ndc.x, -ndc.y, 0.0, 1.0);
    out.cell = corner * CELL;
    out.code = glyph.code;
    out.colour = glyph.colour;
    return out;
}

@fragment
fn fs_main(input: Out) -> @location(0) vec4<f32> {
    let texel = vec2<i32>(
        i32(input.code) * 6 + min(i32(input.cell.x), 5),
        min(i32(input.cell.y), 7),
    );
    if textureLoad(font, texel, 0).r < 0.5 {
        discard;
    }
    return input.colour;
}

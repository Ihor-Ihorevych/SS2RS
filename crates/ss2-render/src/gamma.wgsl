// The display gamma ramp (RFC 0013 amendment 37, T04-107): one full-screen triangle that reads the finished picture
// (world, bloom and interface) and writes it through the ramp, in the values the frame stores.

struct Params {
    // x: 1 / gamma, y: brightness, z: contrast, w: the number of levels.
    ramp: vec4<f32>,
    // rgb: the colour biases; w: 1 when the frame is written through an sRGB view (the pass then writes the linear
    // value of what it means to store).
    bias: vec4<f32>,
    // The colour correction of the linear picture, a row each (T10-010b); w of the first: 1 when there is one.
    correction: array<vec4<f32>, 3>,
};

@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(1) var<uniform> p: Params;

@vertex
fn vs_main(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let xy = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(xy * 2.0 - 1.0, 0.0, 1.0);
}

fn to_linear(c: vec3<f32>) -> vec3<f32> {
    let low = c / 12.92;
    let high = pow((c + 0.055) / 1.055, vec3<f32>(2.4));
    return select(high, low, c <= vec3<f32>(0.04045));
}

fn to_stored(c: vec3<f32>) -> vec3<f32> {
    let low = c * 12.92;
    let high = 1.055 * pow(c, vec3<f32>(1.0 / 2.4)) - 0.055;
    return select(high, low, c <= vec3<f32>(0.0031308));
}

@fragment
fn fs_ramp(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    let texel = textureLoad(src, vec2<i32>(at.xy), 0);
    var x = clamp(texel.rgb, vec3<f32>(0.0), vec3<f32>(1.0));
    if (p.correction[0].w > 0.5) {
        let l = to_linear(x);
        let moved = vec3<f32>(
            dot(p.correction[0].rgb, l),
            dot(p.correction[1].rgb, l),
            dot(p.correction[2].rgb, l),
        );
        x = to_stored(clamp(moved, vec3<f32>(0.0), vec3<f32>(1.0)));
    }
    if (p.ramp.x != 1.0) {
        x = pow(x, vec3<f32>(p.ramp.x));
    }
    // Contrast about the middle, then brightness, as one level of the ramp.
    let v = (x - 0.5) * p.ramp.z + 0.5 + p.ramp.y;
    // The ramp has `levels` steps: the value is rounded to one of them (scaled so that 1 is the top step).
    let levels = p.ramp.w;
    let q = round(v * (levels * 65535.0 / 65536.0));
    var out = clamp(q * (65536.0 / (levels * 65535.0)) * p.bias.rgb, vec3<f32>(0.0), vec3<f32>(1.0));
    if (p.bias.w > 0.5) {
        out = to_linear(out);
    }
    return vec4<f32>(out, texel.a);
}

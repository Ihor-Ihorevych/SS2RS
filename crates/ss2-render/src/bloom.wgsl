// The bloom chain (RFC 0013 amendments 6 and 18, `docs/re/environment.md` "Bloom"): a full-screen triangle per pass, in
// the values the frame stores.

struct Params {
    // The source texture's texel size in UV.
    texel: vec2<f32>,
    // The blur pass's tap spacing in UV (the taps sit at 0, +-1.5, +-3.5 and +-5.5 times it).
    spacing: vec2<f32>,
    // The blur weights of the centre and the three tap pairs, times the intensity.
    weights: vec4<f32>,
    // x: the high-pass amount in 0..=1.
    k: vec4<f32>,
    // rgb: what the add pass multiplies the blurred image by.
    tint: vec4<f32>,
};

@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(1) var src_sampler: sampler;
@group(0) @binding(2) var<uniform> p: Params;

struct VertexOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) i: u32) -> VertexOut {
    let xy = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    var out: VertexOut;
    out.clip = vec4<f32>(xy * 2.0 - 1.0, 0.0, 1.0);
    out.uv = vec2<f32>(xy.x, 1.0 - xy.y);
    return out;
}

// A quarter-size step: the 4x4 texels around `uv`, averaged from four bilinear taps.
@fragment
fn fs_down(f: VertexOut) -> @location(0) vec4<f32> {
    let t = p.texel;
    let c = (textureSample(src, src_sampler, f.uv + t * vec2<f32>(-1.0, -1.0)).rgb
        + textureSample(src, src_sampler, f.uv + t * vec2<f32>(1.0, -1.0)).rgb
        + textureSample(src, src_sampler, f.uv + t * vec2<f32>(-1.0, 1.0)).rgb
        + textureSample(src, src_sampler, f.uv + t * vec2<f32>(1.0, 1.0)).rgb) * 0.25;
    return vec4<f32>(c, 1.0);
}

// The contrast pass: the texel times a curve of its weighted brightness x, 2x^2 - x^3 blended towards x^8 by k.
@fragment
fn fs_high(f: VertexOut) -> @location(0) vec4<f32> {
    let c = textureSample(src, src_sampler, f.uv).rgb;
    let x = dot(c, vec3<f32>(0.35, 0.5, 0.25));
    let x2 = x * x;
    let soft = 2.0 * x2 - x2 * x;
    let x4 = x2 * x2;
    let hard = x4 * x4;
    let y = clamp(soft + (hard - soft) * p.k.x, 0.0, 1.0);
    return vec4<f32>(clamp(c * y, vec3<f32>(0.0), vec3<f32>(1.0)), 1.0);
}

// One axis of the blur: the centre and three tap pairs, weighted; the original's 8-bit canvases cap it at 1.
@fragment
fn fs_blur(f: VertexOut) -> @location(0) vec4<f32> {
    let d = p.spacing;
    var c = textureSample(src, src_sampler, f.uv).rgb * p.weights.x;
    c += (textureSample(src, src_sampler, f.uv + d * 1.5).rgb
        + textureSample(src, src_sampler, f.uv - d * 1.5).rgb) * p.weights.y;
    c += (textureSample(src, src_sampler, f.uv + d * 3.5).rgb
        + textureSample(src, src_sampler, f.uv - d * 3.5).rgb) * p.weights.z;
    c += (textureSample(src, src_sampler, f.uv + d * 5.5).rgb
        + textureSample(src, src_sampler, f.uv - d * 5.5).rgb) * p.weights.w;
    return vec4<f32>(clamp(c, vec3<f32>(0.0), vec3<f32>(1.0)), 1.0);
}

// Added onto the frame (the pipeline blends One + One on colour only).
@fragment
fn fs_add(f: VertexOut) -> @location(0) vec4<f32> {
    let c = textureSample(src, src_sampler, f.uv).rgb;
    return vec4<f32>(c * p.tint.rgb, 0.0);
}

// A plain copy of the frame.
@fragment
fn fs_copy(f: VertexOut) -> @location(0) vec4<f32> {
    return textureSample(src, src_sampler, f.uv);
}

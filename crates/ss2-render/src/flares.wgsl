// The flare pass (roadmap T04-089, `flares.rs`): additive screen-space quads for lens flares and lamp glows, and the
// screen glare of looking into one. No depth attachment: how much of a flare's source is hidden is worked out in the
// vertex stage from the world's depth buffer (reverse-Z: a sample is visible where the world's depth is no greater
// than the source's).

struct Screen {
    // Target size in pixels.
    size: vec2<f32>,
    // 1 when the target (and so the sampled texture) is sRGB.
    srgb: f32,
    pad: f32,
}

@group(0) @binding(0) var<uniform> screen: Screen;
@group(0) @binding(1) var world_depth: texture_depth_2d;
// Compares: 1 where the given depth is no less than the texture's.
@group(0) @binding(2) var depth_probe: sampler_comparison;
@group(1) @binding(0) var flare_texture: texture_2d<f32>;
@group(1) @binding(1) var flare_sampler: sampler;

const FADE_SIZE: u32 = 1u;
const FADE_INTENSITY: u32 = 2u;
// Not a part's flag: this instance is the screen glare.
const GLARE: u32 = 256u;
// Samples per side of the square tested for occlusion.
const PROBES: i32 = 8;

struct Instance {
    // The source in normalised device coordinates, its depth, the tested square's half-width in pixels.
    @location(0) source: vec4<f32>,
    // Offset along source-to-centre, half-width in pixels before fading, aspect.
    @location(1) shape: vec3<f32>,
    @location(2) flags: u32,
    // Cosine and sine of the turn, strength before occlusion.
    @location(3) turn: vec3<f32>,
    @location(4) colour: vec3<f32>,
}

struct VertexOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) colour: vec4<f32>,
}

// Whether nothing of the world is in front of depth `z` at pixel `p`. Asked through a comparison, as OpenGL cannot read a
// depth texture's value; of a multisampled one sample 0 is read instead (`flares::wgsl`).
fn is_seen(p: vec2<f32>, z: f32) -> bool {
    let uv = (floor(p) + 0.5) / vec2<f32>(textureDimensions(world_depth));
    return textureSampleCompareLevel(world_depth, depth_probe, uv, z) > 0.5;
}

fn visibility(source: vec4<f32>) -> f32 {
    let centre = vec2<f32>(source.x * 0.5 + 0.5, 0.5 - source.y * 0.5) * screen.size;
    var seen = 0;
    for (var y = 0; y < PROBES; y++) {
        for (var x = 0; x < PROBES; x++) {
            let at = (vec2<f32>(f32(x), f32(y)) + 0.5) / f32(PROBES) * 2.0 - 1.0;
            let p = centre + at * source.w;
            if all(p >= vec2<f32>(0.0)) && all(p < screen.size) {
                if is_seen(p, source.z) {
                    seen++;
                }
            }
        }
    }
    let fraction = f32(seen) / f32(PROBES * PROBES);
    // The original forgives the square's edge: a source a little short of fully visible counts as whole.
    let diameter = source.w * 2.0;
    let whole = clamp(1.0 - ceil(diameter) * 1.1 / (diameter * diameter), 0.5, 1.0);
    return min(fraction, whole) / whole;
}

@vertex
fn vs_main(@builtin(vertex_index) index: u32, i: Instance) -> VertexOut {
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(-1.0, 1.0), vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, -1.0),
        vec2<f32>(-1.0, 1.0), vec2<f32>(1.0, -1.0), vec2<f32>(1.0, 1.0),
    );
    let corner = corners[index];
    var out: VertexOut;
    // Behind the near plane: nothing is rasterised.
    out.clip = vec4<f32>(0.0, 0.0, -1.0, 1.0);
    out.uv = vec2<f32>(corner.x * 0.5 + 0.5, 0.5 - corner.y * 0.5);
    let seen = visibility(i.source);
    if seen <= 0.0 {
        return out;
    }
    let f = i.turn.z * seen;
    if (i.flags & GLARE) != 0u {
        out.colour = vec4<f32>(i.colour, f);
        out.clip = vec4<f32>(corner, 0.0, 1.0);
        return out;
    }
    var intensity = 1.0;
    if (i.flags & FADE_INTENSITY) != 0u {
        if f < 0.01 {
            return out;
        }
        intensity = f;
    }
    var width = i.shape.y;
    if (i.flags & FADE_SIZE) != 0u {
        width *= f;
    }
    let size = vec2<f32>(width, width / i.shape.z);
    let colour = i.colour * intensity;
    if any(size < vec2<f32>(2.0)) || max(colour.r, max(colour.g, colour.b)) * 255.0 <= 1.0 {
        return out;
    }
    // Never smaller than the source.
    let half_size = max(size, vec2<f32>(i.source.w));
    let right = vec2<f32>(i.turn.x, i.turn.y);
    let up = vec2<f32>(-i.turn.y, i.turn.x);
    let offset = right * corner.x * half_size.x + up * corner.y * half_size.y;
    out.clip = vec4<f32>(i.source.xy * i.shape.x + offset * 2.0 / screen.size, 0.0, 1.0);
    out.colour = vec4<f32>(colour, 1.0);
    return out;
}

fn srgb_to_linear(c: vec3<f32>) -> vec3<f32> {
    let low = c / 12.92;
    let high = pow((c + 0.055) / 1.055, vec3<f32>(2.4));
    return select(high, low, c <= vec3<f32>(0.04045));
}

fn linear_to_srgb(c: vec3<f32>) -> vec3<f32> {
    let low = c * 12.92;
    let high = 1.055 * pow(c, vec3<f32>(1.0 / 2.4)) - 0.055;
    return select(high, low, c <= vec3<f32>(0.0031308));
}

// Texture times colour, worked out on the sRGB-encoded values as the original's frame was.
@fragment
fn fs_flare(v: VertexOut) -> @location(0) vec4<f32> {
    var texel = textureSample(flare_texture, flare_sampler, v.uv).rgb;
    let srgb = screen.srgb > 0.5;
    if srgb {
        texel = linear_to_srgb(texel);
    }
    var rgb = min(texel * v.colour.rgb, vec3<f32>(1.0));
    if srgb {
        rgb = srgb_to_linear(rgb);
    }
    return vec4<f32>(rgb, 1.0);
}

@fragment
fn fs_glare(v: VertexOut) -> @location(0) vec4<f32> {
    var rgb = v.colour.rgb;
    if screen.srgb > 0.5 {
        rgb = srgb_to_linear(rgb);
    }
    return vec4<f32>(rgb, v.colour.a);
}

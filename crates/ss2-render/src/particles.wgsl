// The particle pass (roadmap T04-013, `ss2_render::particles`): CPU-expanded quads, textured, tinted by the vertex
// colour, blended by the pipeline's own blend state, depth-tested against the world and never written to depth.
//
// The colour is the original's: texture times vertex colour, **doubled** ("overbright", the billboard and shade
// pixel programs of the engine's `GPU-Programs.asm` both multiply by two) and clamped to 1; the alpha is texture alpha
// times vertex alpha. The doubling works on the sRGB-encoded values as the original's did, also on an sRGB target.

struct Camera {
    view_projection: mat4x4<f32>,
    // x: 1 when the target (and so the sampled texture) is sRGB: the colour is worked out on sRGB-encoded values and
    // made linear at the end.
    params: vec4<f32>,
}

@group(0) @binding(0) var<uniform> camera: Camera;
@group(1) @binding(0) var particle_texture: texture_2d<f32>;
@group(1) @binding(1) var particle_sampler: sampler;

struct VertexIn {
    @location(0) position: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) color: vec4<f32>,
}

struct VertexOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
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

fn shade(v: VertexOut) -> vec4<f32> {
    let t = textureSample(particle_texture, particle_sampler, v.uv);
    let srgb = camera.params.x > 0.5;
    var texel = t.rgb;
    if srgb {
        texel = linear_to_srgb(texel);
    }
    var rgb = min(texel * v.color.rgb * 2.0, vec3<f32>(1.0));
    if srgb {
        rgb = srgb_to_linear(rgb);
    }
    return vec4<f32>(rgb, t.a * v.color.a);
}

@vertex
fn vs_main(v: VertexIn) -> VertexOut {
    var out: VertexOut;
    out.clip = camera.view_projection * vec4<f32>(v.position, 1.0);
    out.uv = v.uv;
    out.color = v.color;
    return out;
}

@fragment
fn fs_main(v: VertexOut) -> @location(0) vec4<f32> {
    return shade(v);
}

// The unblended mode (blend type 500): drawn like an alpha-tested surface.
@fragment
fn fs_cutout(v: VertexOut) -> @location(0) vec4<f32> {
    let c = shade(v);
    if c.a < 0.5 {
        discard;
    }
    return vec4<f32>(c.rgb, 1.0);
}

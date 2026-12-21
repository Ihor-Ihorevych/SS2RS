// The particle pass (roadmap T04-013, `ss2_render::particles`): CPU-expanded quads, textured, tinted by the vertex
// colour, blended by the pipeline's own blend state, depth-tested against the world and never written to depth.
//
// The colour is the original's: texture times vertex colour, **doubled** ("overbright", the billboard and shade
// pixel programs of the engine's `GPU-Programs.asm` both multiply by two) and clamped to 1; the alpha is texture alpha
// times vertex alpha. The doubling works on the sRGB-encoded values as the original's did, also on an sRGB target.
//
// Fog (T04-015) is the world's linear fog in view depth, applied the way the particle's blend can take it: an opaque
// (cut-out) quad takes the fog colour; a blended one that reads its alpha fades its alpha by the squared share of
// itself that is left (the engine's translucent fog factor); one that adds or multiplies fades towards the value that
// leaves the frame as it is (the engine swaps the fog colour for that value).

struct Camera {
    view_projection: mat4x4<f32>,
    // x: 1 when the target (and so the sampled texture) is sRGB: the colour is worked out on sRGB-encoded values and
    // made linear at the end.
    params: vec4<f32>,
    // The world camera's numbers (`world.wgsl`): the view direction, the eye, the fog colour and strength, near and far.
    forward: vec4<f32>,
    eye: vec4<f32>,
    fog_colour: vec4<f32>,
    fog_range: vec4<f32>,
}

// What fog does to this pipeline's blend: the colour it fades towards (0, 0.5 or 1); -1: the alpha fades instead.
override FOG_TOWARDS: f32 = -1.0;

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
    // The distance along the view direction.
    @location(2) depth: f32,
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
    out.depth = dot(v.position - camera.eye.xyz, camera.forward.xyz);
    return out;
}

fn fog_amount(depth: f32) -> f32 {
    let span = max(camera.fog_range.y - camera.fog_range.x, 1e-4);
    return camera.fog_colour.a * clamp((depth - camera.fog_range.x) / span, 0.0, 1.0);
}

@fragment
fn fs_main(v: VertexOut) -> @location(0) vec4<f32> {
    let c = shade(v);
    let amount = fog_amount(v.depth);
    if FOG_TOWARDS < 0.0 {
        let left = 1.0 - amount;
        return vec4<f32>(c.rgb, c.a * left * left);
    }
    return vec4<f32>(mix(c.rgb, vec3<f32>(FOG_TOWARDS), amount), c.a);
}

// The unblended mode (blend type 500): drawn like an alpha-tested surface.
@fragment
fn fs_cutout(v: VertexOut) -> @location(0) vec4<f32> {
    let c = shade(v);
    if c.a < 0.5 {
        discard;
    }
    return vec4<f32>(mix(c.rgb, camera.fog_colour.rgb, fog_amount(v.depth)), 1.0);
}

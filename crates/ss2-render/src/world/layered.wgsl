// Layered ground (RFC 0013 amendment 15, T04-065): up to five tiled layers laid over each other through a blend mask,
// darkened by up to two shade textures, the placement's lightmap standing in for the second. The game's terrain programs work in the
// stored (sRGB-encoded) values and have no light of their own; so does this shader, then it makes the colour linear.

struct Camera {
    view_proj: mat4x4<f32>,
    light_dir: vec4<f32>,
    eye: vec4<f32>,
    fog_colour: vec4<f32>,
    fog_range: vec4<f32>,
};

struct Layered {
    // Each layer's stored colour (RGB doubled by the game).
    colour: array<vec4<f32>, 5>,
    // Each layer's tiling: uv * xy + zw.
    uv: array<vec4<f32>, 5>,
    shade_uv: array<vec4<f32>, 2>,
    mask_uv: vec4<f32>,
    // 1 where layers 2, 3, 4 and 5 are present.
    present: vec4<f32>,
    // x: the number of shade textures; y: 1 = lightmapped; z: 1 = an sRGB target (textures come in linear).
    params: vec4<f32>,
    // The cosine and sine of the second layer's turn (xy) and of the third's (zw).
    turns: vec4<f32>,
};

@group(0) @binding(0) var<uniform> camera: Camera;
@group(1) @binding(0) var tiled: sampler;
@group(1) @binding(1) var clamped: sampler;
@group(1) @binding(2) var mask_texture: texture_2d<f32>;
@group(1) @binding(3) var layer_1: texture_2d<f32>;
@group(1) @binding(4) var layer_2: texture_2d<f32>;
@group(1) @binding(5) var layer_3: texture_2d<f32>;
@group(1) @binding(6) var layer_4: texture_2d<f32>;
@group(1) @binding(7) var layer_5: texture_2d<f32>;
@group(1) @binding(8) var shade_1: texture_2d<f32>;
@group(1) @binding(9) var shade_2: texture_2d<f32>;
@group(1) @binding(10) var lightmap_texture: texture_2d<f32>;
@group(1) @binding(11) var<uniform> look: Layered;

struct VertexIn {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) model_0: vec4<f32>,
    @location(4) model_1: vec4<f32>,
    @location(5) model_2: vec4<f32>,
    @location(6) model_3: vec4<f32>,
    @location(7) lightmap_uv: vec2<f32>,
    @location(8) mask_uv: vec2<f32>,
};

struct VertexOut {
    // As the world shader's: a pass over the ground (T04-133) lands on exactly its depth.
    @builtin(position) @invariant clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) lightmap_uv: vec2<f32>,
    @location(2) mask_uv: vec2<f32>,
    @location(3) world: vec3<f32>,
};

@vertex
fn vs_layered(v: VertexIn) -> VertexOut {
    let model = mat4x4<f32>(v.model_0, v.model_1, v.model_2, v.model_3);
    var out: VertexOut;
    let world = model * vec4<f32>(v.position, 1.0);
    out.clip = camera.view_proj * world;
    out.world = world.xyz;
    out.uv = v.uv;
    out.lightmap_uv = v.lightmap_uv;
    out.mask_uv = v.mask_uv;
    return out;
}

// A sampled colour as the game stored it (the inverse of the sampler's sRGB decoding on an sRGB target).
fn stored(c: vec3<f32>) -> vec3<f32> {
    if look.params.z > 0.5 {
        return pow(max(c, vec3<f32>(0.0)), vec3<f32>(1.0 / 2.2));
    }
    return c;
}

fn tile(uv: vec2<f32>, t: vec4<f32>) -> vec2<f32> {
    return uv * t.xy + t.zw;
}

// Coordinates turned about the middle of the texture, `t` the cosine and sine; the game turns, then tiles.
fn turned(uv: vec2<f32>, t: vec2<f32>) -> vec2<f32> {
    let p = uv - vec2<f32>(0.5);
    return vec2<f32>(p.x * t.x - p.y * t.y, p.x * t.y + p.y * t.x) + vec2<f32>(0.5);
}

// One layer in stored values: its texel times twice its colour, and its alpha times the colour's.
fn layer(texel: vec4<f32>, i: u32) -> vec4<f32> {
    let c = look.colour[i];
    return vec4<f32>(stored(texel.rgb) * 2.0 * c.rgb, texel.a * c.a);
}

@fragment
fn fs_layered(f: VertexOut) -> @location(0) vec4<f32> {
    // What the ground does not have is not sampled: the numbers asked are the same for the whole draw.
    let m = textureSample(mask_texture, clamped, tile(f.mask_uv, look.mask_uv));
    let mask = vec4<f32>(stored(m.rgb), m.a);
    // Each layer over the ones below, by its alpha times its channel of the mask: alpha, blue, green, red.
    var c = layer(textureSample(layer_1, tiled, tile(f.uv, look.uv[0])), 0u).rgb;
    if look.present.x > 0.5 {
        let l = layer(textureSample(layer_2, tiled, tile(turned(f.uv, look.turns.xy), look.uv[1])), 1u);
        c = mix(c, l.rgb, clamp(mask.a * l.a, 0.0, 1.0));
    }
    if look.present.y > 0.5 {
        let l = layer(textureSample(layer_3, tiled, tile(turned(f.uv, look.turns.zw), look.uv[2])), 2u);
        c = mix(c, l.rgb, clamp(mask.b * l.a, 0.0, 1.0));
    }
    if look.present.z > 0.5 {
        let l = layer(textureSample(layer_4, tiled, tile(f.uv, look.uv[3])), 3u);
        c = mix(c, l.rgb, clamp(mask.g * l.a, 0.0, 1.0));
    }
    if look.present.w > 0.5 {
        let l = layer(textureSample(layer_5, tiled, tile(f.uv, look.uv[4])), 4u);
        c = mix(c, l.rgb, clamp(mask.r * l.a, 0.0, 1.0));
    }
    // The shades, the lightmap taking the second one's place (the game bakes it into that slot): one doubles; two
    // are multiplied, doubled and capped at 1, then doubled.
    let lit = look.params.y > 0.5;
    var first = vec3<f32>(1.0);
    if look.params.x > 0.5 {
        first = stored(textureSample(shade_1, tiled, tile(f.uv, look.shade_uv[0])).rgb);
    }
    var second = vec3<f32>(1.0);
    if lit {
        second = stored(textureSample(lightmap_texture, clamped, f.lightmap_uv).rgb);
    } else if look.params.x > 1.5 {
        second = stored(textureSample(shade_2, tiled, tile(f.uv, look.shade_uv[1])).rgb);
    }
    let count = min(look.params.x + select(0.0, 1.0, lit && look.params.x < 1.5), 2.0);
    if count > 1.5 {
        c = c * 2.0 * min(2.0 * first * second, vec3<f32>(1.0));
    } else if count > 0.5 {
        c = c * 2.0 * select(first, second, look.params.x < 0.5);
    }
    var colour = c;
    if look.params.z > 0.5 {
        colour = pow(max(c, vec3<f32>(0.0)), vec3<f32>(2.2));
    }
    let d = dot(f.world - camera.eye.xyz, camera.light_dir.xyz);
    let span = max(camera.fog_range.y - camera.fog_range.x, 1e-4);
    let fog = camera.fog_colour.a * clamp((d - camera.fog_range.x) / span, 0.0, 1.0);
    return vec4<f32>(mix(colour, camera.fog_colour.rgb, fog), 1.0);
}

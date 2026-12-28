// The 3D world pass (RFC 0013): textured static and skinned meshes, one matrix per instance, reverse-Z depth. A model without a lightmap is lit by the level's own
// lights, folded per model into nine spherical-harmonic coefficients per channel (RFC 0013 amendment 19), or, when the
// level's lights are not given, by a light that comes from the camera (a "headlight").

struct Camera {
    view_proj: mat4x4<f32>,
    // xyz: the direction the light travels towards the scene, unit.
    light_dir: vec4<f32>,
    // xyz: the eye in world space.
    eye: vec4<f32>,
    // rgb: linear fog colour; a: strength (0: no fog).
    fog_colour: vec4<f32>,
    // x: near, y: far (RFC 0013 amendment 4: linear in view depth); z: 1 = the sky takes the flat fog colour;
    // w: 1 = lit by the level's lights (each draw's coefficients), 0 = by the headlight.
    fog_range: vec4<f32>,
};

struct Material {
    tint: vec4<f32>,
    // x: alpha cutoff (texels below it are not drawn; 0 keeps all; negative: screen-door, a share of the pixels equal
    // to the alpha is drawn); y: 1 = unlit (the sky), 0 = lit;
    // z: 1 = lightmapped (full bright: base x lightmap, no light term), 0 = not; w: 1 = a shade look (below),
    // 2 and more = a blend-layers one, 2 plus its flags (`blend_layers`).
    params: vec4<f32>,
    // The rest is a shade material's look (RFC 0013 amendment 17): its stored colour (RGB doubled).
    colour: vec4<f32>,
    // x: 1 = full bright; y: the number of shade textures; z: 1 = an sRGB target (textures come in linear);
    // w: what fog fades a blended surface towards (-1: the fog colour, as an opaque one).
    look: vec4<f32>,
    // The base texture's mapping: u' = dot(base_u.xyz, (u, v, 1)), v' likewise with base_v; base_u.w: 1 = blended
    // (the alpha is written for the blend unit); base_v.w: which shade textures (bits 0 to 2) and whether the add
    // texture (bit 3) are read with the mesh's second coordinates (RFC 0013 amendment 29); bit 8: one-sided.
    base_u: vec4<f32>,
    base_v: vec4<f32>,
    // Each shade texture's tiling: uv * xy + zw.
    shade_uv: array<vec4<f32>, 3>,
    // rgb: the add texture's colour; w: 1 = there is one.
    add_colour: vec4<f32>,
    add_uv: vec4<f32>,
};

@group(0) @binding(0) var<uniform> camera: Camera;
@group(1) @binding(0) var base_texture: texture_2d<f32>;
@group(1) @binding(1) var base_sampler: sampler;
@group(1) @binding(2) var<uniform> material: Material;
@group(1) @binding(3) var lightmap_texture: texture_2d<f32>;
@group(1) @binding(4) var lightmap_sampler: sampler;
@group(1) @binding(5) var shade_1: texture_2d<f32>;
@group(1) @binding(6) var shade_2: texture_2d<f32>;
@group(1) @binding(7) var shade_3: texture_2d<f32>;
@group(1) @binding(8) var add_texture: texture_2d<f32>;
@group(1) @binding(9) var wrap_1: sampler;
@group(1) @binding(10) var wrap_2: sampler;
@group(1) @binding(11) var wrap_3: sampler;
@group(1) @binding(12) var wrap_add: sampler;

// The skin matrices of one skinned instance (palette x inverse bind, computed on upload; T04-006). Only `vs_skinned`
// reads it; the static pipeline's layout has no group 2.
struct Palette {
    bones: array<mat4x4<f32>, 256>,
};
@group(2) @binding(0) var<uniform> palette: Palette;

// One draw's level-light coefficients (RFC 0013 amendment 19): red 0 to 8, green 0 to 8, blue 0 to 8, one unused.
struct Lighting {
    c: array<vec4<f32>, 7>,
};
@group(2) @binding(1) var<uniform> skinned_lighting: Lighting;

// The light the coefficients give a unit normal, per channel, in stored values: the original's vertex program.
fn level_light(s: array<vec4<f32>, 7>, n: vec3<f32>) -> vec3<f32> {
    let b0 = vec4<f32>(1.0, n.x, n.y, n.z);
    let b1 = vec4<f32>(n.x * n.z, n.z * n.y, n.y * n.x, 3.0 * n.z * n.z - 1.0);
    let b8 = n.x * n.x - n.y * n.y;
    let r = dot(s[0], b0) + dot(s[1], b1) + s[2].x * b8;
    let g = dot(vec4<f32>(s[2].yzw, s[3].x), b0) + dot(vec4<f32>(s[3].yzw, s[4].x), b1) + s[4].y * b8;
    let b = dot(vec4<f32>(s[4].zw, s[5].xy), b0) + dot(vec4<f32>(s[5].zw, s[6].xy), b1) + s[6].z * b8;
    return vec3<f32>(r, g, b);
}

// A unit normal, or straight up for a degenerate one.
fn unit(n: vec3<f32>) -> vec3<f32> {
    let l = length(n);
    return select(vec3<f32>(0.0, 1.0, 0.0), n / l, l > 1e-8);
}

struct VertexIn {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) model_0: vec4<f32>,
    @location(4) model_1: vec4<f32>,
    @location(5) model_2: vec4<f32>,
    @location(6) model_3: vec4<f32>,
    @location(7) lightmap_uv: vec2<f32>,
    // The instance's level-light coefficients.
    @location(8) sh_0: vec4<f32>,
    @location(9) sh_1: vec4<f32>,
    @location(10) sh_2: vec4<f32>,
    @location(11) sh_3: vec4<f32>,
    @location(12) sh_4: vec4<f32>,
    @location(13) sh_5: vec4<f32>,
    @location(14) sh_6: vec4<f32>,
    // The mesh's second coordinates in `xy` and its third ones in `zw` (a shade texture's own UV map, RFC 0013
    // amendments 29 and 35); zeros for a mesh without them, never read then.
    @location(15) second_uv: vec4<f32>,
};

struct VertexOut {
    @builtin(position) @invariant clip: vec4<f32>,
    @location(0) normal: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) lightmap_uv: vec2<f32>,
    @location(3) world: vec3<f32>,
    // The level's light at the vertex, in stored values (unclamped).
    @location(4) level: vec3<f32>,
    @location(5) second_uv: vec2<f32>,
    @location(6) third_uv: vec2<f32>,
    // Below 0 for a mirrored placement.
    @location(7) @interpolate(flat) turned: f32,
    // How much of the placement is faded away at its cull distance: 0 whole, 1 gone (T04-024c).
    @location(8) @interpolate(flat) faded: f32,
};
// Whether this side of a one-sided surface is hidden: the game draws the front (counter-clockwise) side alone, and a
// mirrored placement (`turned`: the sign of its matrix' determinant) turns its triangles round (T04-141).
fn hidden(front: bool, turned: f32) -> bool {
    return front == (turned < 0.0);
}

fn placed(v: VertexIn) -> VertexOut {
    let model = mat4x4<f32>(v.model_0, v.model_1, v.model_2, v.model_3);
    var out: VertexOut;
    let world = model * vec4<f32>(v.position, 1.0);
    out.clip = camera.view_proj * world;
    out.world = world.xyz;
    out.normal = (model * vec4<f32>(v.normal, 0.0)).xyz;
    out.uv = v.uv;
    out.lightmap_uv = v.lightmap_uv;
    out.second_uv = v.second_uv.xy;
    out.third_uv = v.second_uv.zw;
    out.turned = determinant(mat3x3<f32>(model[0].xyz, model[1].xyz, model[2].xyz));
    let sh = array<vec4<f32>, 7>(v.sh_0, v.sh_1, v.sh_2, v.sh_3, v.sh_4, v.sh_5, v.sh_6);
    out.level = level_light(sh, unit(out.normal));
    // The coefficients' unused float.
    out.faded = v.sh_6.w;
    return out;
}

@vertex
fn vs_main(v: VertexIn) -> VertexOut {
    return placed(v);
}

// The sky: at the far plane (reversed depth), so that it shows only where nothing else wrote depth.
@vertex
fn vs_sky(v: VertexIn) -> VertexOut {
    var out = placed(v);
    out.clip.z = 0.0;
    return out;
}

struct SkinnedIn {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) model_0: vec4<f32>,
    @location(4) model_1: vec4<f32>,
    @location(5) model_2: vec4<f32>,
    @location(6) model_3: vec4<f32>,
    @location(8) joints: vec4<u32>,
    @location(9) weights: vec4<f32>,
    @location(10) lightmap_uv: vec2<f32>,
    // As `VertexIn::second_uv`.
    @location(11) second_uv: vec4<f32>,
};

// Linear blend skinning: the bind-pose vertex moved by its four skin matrices, weighted by the normalised weights; all
// zero weights leave it at its bind position. Then the same as `vs_main`, lightmap UVs included (RFC 0013 amendment
// 10, T04-047).
@vertex
fn vs_skinned(v: SkinnedIn) -> VertexOut {
    let total = v.weights.x + v.weights.y + v.weights.z + v.weights.w;
    var skin = mat4x4<f32>(
        vec4<f32>(1.0, 0.0, 0.0, 0.0),
        vec4<f32>(0.0, 1.0, 0.0, 0.0),
        vec4<f32>(0.0, 0.0, 1.0, 0.0),
        vec4<f32>(0.0, 0.0, 0.0, 1.0),
    );
    if total > 0.0 {
        let w = v.weights / total;
        let j = min(v.joints, vec4<u32>(255u));
        skin = palette.bones[j.x] * w.x + palette.bones[j.y] * w.y + palette.bones[j.z] * w.z
            + palette.bones[j.w] * w.w;
    }
    let model = mat4x4<f32>(v.model_0, v.model_1, v.model_2, v.model_3);
    var out: VertexOut;
    let world = model * (skin * vec4<f32>(v.position, 1.0));
    out.clip = camera.view_proj * world;
    out.world = world.xyz;
    out.normal = (model * (skin * vec4<f32>(v.normal, 0.0))).xyz;
    out.uv = v.uv;
    out.lightmap_uv = v.lightmap_uv;
    out.second_uv = v.second_uv.xy;
    out.third_uv = v.second_uv.zw;
    out.turned = determinant(mat3x3<f32>(model[0].xyz, model[1].xyz, model[2].xyz));
    out.level = level_light(skinned_lighting.c, unit(out.normal));
    out.faded = skinned_lighting.c[6].w;
    return out;
}

// A sampled colour as the game stored it (the inverse of the sampler's sRGB decoding on an sRGB target).
fn stored(c: vec3<f32>) -> vec3<f32> {
    if material.look.z > 0.5 {
        return pow(max(c, vec3<f32>(0.0)), vec3<f32>(1.0 / 2.2));
    }
    return c;
}

fn tile(uv: vec2<f32>, t: vec4<f32>) -> vec2<f32> {
    return uv * t.xy + t.zw;
}

// The coordinates shade layer `bit` (0 to 2, the add texture 3) is read with: the mesh's own, its second ones or its
// third ones (the bits four higher).
fn layer_uv(f: VertexOut, bit: u32) -> vec2<f32> {
    let flags = u32(material.base_v.w + 0.5) >> bit;
    let own = select(f.uv, f.second_uv, (flags & 1u) == 1u);
    return select(own, f.third_uv, ((flags >> 4u) & 1u) == 1u);
}

// The game's blend-layers programs (`docs/re/mtr.md`, "Blend layers"; RFC 0013 amendment 42): the base texel and up to
// three more textures combined into one texel, in sampled values. The flags: bits 0 to 2 the first three textures are
// masks, bits 3 to 5 those masks shade too.
fn blend_layers(f: VertexOut, base: vec4<f32>, flags: u32) -> vec4<f32> {
    let t2 = textureSample(shade_1, wrap_1, tile(layer_uv(f, 0u), material.shade_uv[0]));
    let t3 = textureSample(shade_2, wrap_2, tile(layer_uv(f, 1u), material.shade_uv[1]));
    let t4 = textureSample(shade_3, wrap_3, tile(layer_uv(f, 2u), material.shade_uv[2]));
    let count = material.look.y;
    let s1 = stored(base.rgb);
    let s2 = stored(t2.rgb);
    let s3 = stored(t3.rgb);
    let s4 = stored(t4.rgb);
    var colour = s1;
    var alpha = base.a;
    if (flags & 1u) != 0u {
        // The second texture seen through the first one's alpha.
        colour = s2;
        alpha = base.a * t2.a;
        if (flags & 4u) != 0u {
            colour = mix(s2, s4, clamp(t3.a * t4.a, 0.0, 1.0));
        } else {
            if count > 1.5 {
                colour = colour * 2.0 * s3;
            }
            if count > 2.5 {
                colour = colour * 2.0 * s4;
            }
        }
        if (flags & 8u) != 0u {
            colour = colour * 2.0 * s1;
        }
        if (flags & 32u) != 0u {
            colour = colour * 2.0 * s3;
        }
    } else {
        // The third texture laid over the first one where the second one's alpha says.
        colour = mix(s1, s3, clamp(t2.a * t3.a, 0.0, 1.0));
        if (flags & 16u) != 0u {
            colour = colour * 2.0 * s2;
        }
        if count > 2.5 {
            colour = colour * 2.0 * s4;
        }
    }
    if material.look.z > 0.5 {
        colour = pow(colour, vec3<f32>(2.2));
    }
    return vec4<f32>(colour, alpha);
}

// Set by the pipelines that draw into a multisampled target with alpha-to-coverage on (the opaque ones): an
// alpha-tested material then writes its edge as coverage instead of discarding texels below the cutoff.
override A2C: bool = false;

// Set by the pipelines made for the plain opaque materials, nearly all of what a level draws (`world/pipelines.rs`,
// T04-155): a shade look without blend layers or screen-door, drawn whole (no placement of the draw fades out), whose
// hidden side the pipeline itself leaves out. What a pipeline knows beforehand costs its pixels nothing, and one that
// never discards lets the depth buffer reject a hidden pixel before it is shaded. The picture is the same.
override PLAIN: bool = false;
// With `PLAIN`: the material's texels are cut out at its cutoff.
override CUT_OUT: bool = false;

// The threshold of the pixel at `p` in a 4x4 ordered dither, for see-through surfaces without sorting:
//    0  8  2 10
//   12  4 14  6
//    3 11  1  9
//   15  7 13  5   (plus one half, of 16)
// The bits of the pixel's place give it without a table, which some chips keep in slow memory.
fn dither(p: vec2<f32>) -> f32 {
    let at = vec2<u32>(p);
    let x = at.x ^ at.y;
    let rank = ((x & 1u) << 3u) | ((at.y & 1u) << 2u) | (x & 2u) | ((at.y >> 1u) & 1u);
    return (f32(rank) + 0.5) / 16.0;
}

@fragment
fn fs_main(f: VertexOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    // Whether the pixel is left out. It is dropped after the last texture is read: next to a dropped pixel OpenGL does not
    // say how fast the coordinates run, so a neighbour that is drawn could read the wrong size of its textures, and a
    // placement that fades out leaves out every other pixel. A plain cut-out drops its own at once, which spares a chip
    // the rest of the work for the gaps between leaves (up to 3 ms of a frame on built-in graphics).
    var gone = !PLAIN && ((u32(material.base_v.w + 0.5) >> 8u) & 1u) == 1u && hidden(front, f.turned);
    // The branches below ask the material's numbers, the same for the whole draw, so what a material does not use is
    // neither sampled nor worked out.
    let shaded = PLAIN || material.params.w > 0.5;
    let layered = !PLAIN && material.params.w > 1.5;
    let flags = u32(max(material.params.w - 1.5, 0.0));
    var uv = f.uv;
    if layered && (flags & 64u) != 0u {
        uv = f.second_uv;
    }
    if layered && (flags & 128u) != 0u {
        uv = f.third_uv;
    }
    if shaded {
        let p = vec3<f32>(uv, 1.0);
        uv = vec2<f32>(dot(material.base_u.xyz, p), dot(material.base_v.xyz, p));
    }
    var texel = textureSample(base_texture, base_sampler, uv) * material.tint;
    if layered {
        texel = blend_layers(f, texel, flags);
    }
    if shaded {
        texel.a = texel.a * material.colour.a;
    }
    // Alpha-to-coverage: the coverage is the alpha sharpened to about one pixel around the cutoff, so a leaf's or a
    // blade's edge takes a share of the samples instead of all or none.
    let coverage_test = A2C && material.params.x > 0.0;
    var coverage = 1.0;
    if A2C {
        let edge = fwidth(texel.a);
        coverage = clamp((texel.a - material.params.x) / max(edge, 1e-4) + 0.5, 0.0, 1.0);
    }
    if !coverage_test && (CUT_OUT || !PLAIN) {
        var cutoff = material.params.x;
        if !PLAIN && cutoff < 0.0 {
            cutoff = dither(f.clip.xy);
        }
        gone = gone || texel.a < cutoff;
        if PLAIN && gone {
            discard;
        }
    }
    // A placement fading out at its cull distance is drawn as a share of its pixels equal to what is left of it.
    if !PLAIN && f.faded > 0.0 {
        gone = gone || 1.0 - f.faded < dither(f.clip.xy);
    }
    let unlit = !PLAIN && material.params.y > 0.5;
    let lightmapped = material.params.z > 0.5;
    // Lit by the level's lights rather than the headlight (RFC 0013 amendment 19).
    let level = camera.fog_range.w > 0.5 && !unlit && !lightmapped;
    // The game draws a lightmap as one more shade texture, so it is doubled in stored values: its neutral grey
    // (127) is full light (RFC 0013 amendment 18).
    var baked = vec3<f32>(1.0);
    if lightmapped {
        baked = 2.0 * stored(textureSample(lightmap_texture, lightmap_sampler, f.lightmap_uv).rgb);
    }
    var headlight = 1.0;
    if !unlit && !level && !lightmapped {
        headlight = 0.55 + 0.45 * abs(dot(normalize(f.normal), -camera.light_dir.xyz));
    }
    var colour = texel.rgb * headlight;
    if shaded {
        // The game's shade program in stored values: twice the colour, twice each shade, the add texture on top,
        // the light unless full bright, capped at 1 (RFC 0013 amendment 17). Lit by the level's lights, the
        // colour times the light is capped at 1 per vertex and then doubled once more (amendment 19).
        let full_bright = material.look.x > 0.5;
        var c = stored(texel.rgb);
        if level && !full_bright {
            c = c * 4.0 * clamp(f.level * material.colour.rgb, vec3<f32>(0.0), vec3<f32>(1.0));
        } else {
            c = c * 2.0 * material.colour.rgb;
        }
        let count = select(material.look.y, 0.0, layered);
        if count > 0.5 {
            c = c * 2.0 * stored(textureSample(shade_1, wrap_1, tile(layer_uv(f, 0u), material.shade_uv[0])).rgb);
        }
        if count > 1.5 {
            c = c * 2.0 * stored(textureSample(shade_2, wrap_2, tile(layer_uv(f, 1u), material.shade_uv[1])).rgb);
        }
        if count > 2.5 {
            c = c * 2.0 * stored(textureSample(shade_3, wrap_3, tile(layer_uv(f, 2u), material.shade_uv[2])).rgb);
        }
        // A lightmap is drawn even on a full-bright surface (the game bakes it into a shade slot).
        if lightmapped {
            c = c * baked;
        } else if !full_bright && !level {
            c = c * stored(vec3<f32>(headlight));
        }
        if material.add_colour.w > 0.5 {
            let added = stored(textureSample(add_texture, wrap_add, tile(layer_uv(f, 3u), material.add_uv)).rgb);
            c = c + material.add_colour.rgb * added;
        }
        colour = min(c, vec3<f32>(1.0));
        if material.look.z > 0.5 {
            colour = pow(colour, vec3<f32>(2.2));
        }
    } else if level || lightmapped {
        var light = baked;
        if level {
            // As a shade material of the neutral colour (one half) would be lit, above.
            light = 4.0 * clamp(f.level * 0.5, vec3<f32>(0.0), vec3<f32>(1.0));
        }
        colour = min(stored(texel.rgb) * light, vec3<f32>(1.0));
        if material.look.z > 0.5 {
            colour = pow(colour, vec3<f32>(2.2));
        }
    }
    if !PLAIN && gone {
        discard;
    }
    // Linear fog in view depth (along the camera's forward axis, which `light_dir` holds).
    let d = dot(f.world - camera.eye.xyz, camera.light_dir.xyz);
    let span = max(camera.fog_range.y - camera.fog_range.x, 1e-4);
    let fog = camera.fog_colour.a * clamp((d - camera.fog_range.x) / span, 0.0, 1.0);
    // The sky (unlit) is not fogged by depth: with the option it takes the whole fog colour while a haze is active
    // (the original's simple shader writes a constant full fog, T01-429), otherwise none.
    let amount = select(fog, camera.fog_colour.a * camera.fog_range.z, unlit);
    // A blended shade surface fades towards what leaves the frame unchanged and keeps its alpha.
    if !PLAIN && shaded && material.look.w >= 0.0 {
        return vec4<f32>(mix(colour, vec3<f32>(material.look.w), amount), texel.a);
    }
    if !PLAIN && shaded && material.base_u.w > 0.5 && !coverage_test {
        // A see-through surface fades out by the squared share the fog leaves of it, as in the game (T04-140).
        return vec4<f32>(colour, texel.a * (1.0 - amount) * (1.0 - amount));
    }
    let alpha = select(1.0, coverage, coverage_test);
    return vec4<f32>(mix(colour, camera.fog_colour.rgb, amount), alpha);
}

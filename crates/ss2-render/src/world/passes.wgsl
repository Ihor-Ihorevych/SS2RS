// The configs of a material drawn as their own passes (RFC 0013 amendments 26 and 40, T04-071, T04-134): the game's
// specular, cube-map reflection and normal-mapped lighting programs, over what the material's first config drew. The vertex stages are the world shader's
// (`world.wgsl`), position for position, so a pass lands on exactly the depth its first config wrote.

struct Camera {
    view_proj: mat4x4<f32>,
    light_dir: vec4<f32>,
    eye: vec4<f32>,
    fog_colour: vec4<f32>,
    fog_range: vec4<f32>,
};

struct Pass {
    // x: 0 = specular, 1 = reflection, 2 = normal-mapped; y: 1 = an sRGB target (textures come in linear); z: what fog fades the pass
    // towards (-1: the fog colour); w: the alpha cutoff (0 keeps all).
    kind: vec4<f32>,
    // The stored colour; a: the opacity.
    colour: vec4<f32>,
    // Specular and normal-mapped: rgb the highlight's colour, w its exponent. Reflection: x, y the opacity's angle terms, z the bump's
    // power, w the shade map's strength.
    a: vec4<f32>,
    // Specular: x the gloss, y 1 = full bright, z 1 = a diffuse map, w 1 = a detail map. Reflection: x 1 = a bump map,
    // y 1 = a shade map, z 1 = full bright, w 1 = a cube map. Normal-mapped: x the bump strength, z 1 = a diffuse map,
    // w 1 = a normal map (read through the shade texture's binding).
    b: vec4<f32>,
    // Specular: x 1 = a shade map; y 1 = blended (the alpha is written for the blend unit); z 1 = one-sided;
    // w 1 = the shade map is the draw's lightmap, on its own coordinates.
    c: vec4<f32>,
    // The diffuse map's mapping: u' = dot(base_u.xyz, (u, v, 1)), v' likewise.
    base_u: vec4<f32>,
    base_v: vec4<f32>,
    // The detail (specular), bump (reflection) or normal (normal-mapped) map's tiling: uv * xy + zw.
    detail_uv: vec4<f32>,
    // The shade map's tiling.
    shade_uv: vec4<f32>,
    // Reflection's and the normal-mapped program's height map (the parallax variant; read through the detail texture's binding): x the factor on its
    // channels, y what is added, z 1 = present. Every program's w: which maps are on the mesh's second coordinates, 1 =
    // the detail (bump, normal) map, 2 = the shade map, 3 = both (RFC 0013 amendment 62).
    height: vec4<f32>,
};

@group(0) @binding(0) var<uniform> camera: Camera;
@group(1) @binding(0) var<uniform> params: Pass;
@group(1) @binding(1) var base_texture: texture_2d<f32>;
@group(1) @binding(2) var base_sampler: sampler;
@group(1) @binding(3) var detail_texture: texture_2d<f32>;
@group(1) @binding(4) var shade_texture: texture_2d<f32>;
@group(1) @binding(5) var detail_sampler: sampler;
@group(1) @binding(6) var cube_texture: texture_cube<f32>;
@group(1) @binding(7) var cube_sampler: sampler;
@group(1) @binding(8) var shade_sampler: sampler;

struct Palette {
    bones: array<mat4x4<f32>, 256>,
};
@group(2) @binding(0) var<uniform> palette: Palette;

// A skinned draw's lighting: the level-light coefficients (as `world.wgsl`), then the average light's direction and
// colour, then the rotation from the draw's space to the world (the view model's is the camera's).
struct Lighting {
    c: array<vec4<f32>, 7>,
    towards: vec4<f32>,
    colour: vec4<f32>,
    to_world: array<vec4<f32>, 3>,
};
@group(2) @binding(1) var<uniform> skinned_lighting: Lighting;

fn level_light(s: array<vec4<f32>, 7>, n: vec3<f32>) -> vec3<f32> {
    let b0 = vec4<f32>(1.0, n.x, n.y, n.z);
    let b1 = vec4<f32>(n.x * n.z, n.z * n.y, n.y * n.x, 3.0 * n.z * n.z - 1.0);
    let b8 = n.x * n.x - n.y * n.y;
    let r = dot(s[0], b0) + dot(s[1], b1) + s[2].x * b8;
    let g = dot(vec4<f32>(s[2].yzw, s[3].x), b0) + dot(vec4<f32>(s[3].yzw, s[4].x), b1) + s[4].y * b8;
    let b = dot(vec4<f32>(s[4].zw, s[5].xy), b0) + dot(vec4<f32>(s[5].zw, s[6].xy), b1) + s[6].z * b8;
    return vec3<f32>(r, g, b);
}

fn unit(n: vec3<f32>) -> vec3<f32> {
    let l = length(n);
    return select(vec3<f32>(0.0, 1.0, 0.0), n / l, l > 1e-8);
}

struct VertexIn {
    // The position and the normal's x; the rest of the normal and the texture coordinates.
    @location(0) position_nx: vec4<f32>,
    @location(1) nyz_uv: vec4<f32>,
    @location(2) tangent: vec4<f32>,
    @location(3) model_0: vec4<f32>,
    @location(4) model_1: vec4<f32>,
    @location(5) model_2: vec4<f32>,
    @location(6) model_3: vec4<f32>,
    @location(7) sh_0: vec4<f32>,
    @location(8) sh_1: vec4<f32>,
    @location(9) sh_2: vec4<f32>,
    @location(10) sh_3: vec4<f32>,
    @location(11) sh_4: vec4<f32>,
    @location(12) sh_5: vec4<f32>,
    @location(13) sh_6: vec4<f32>,
    // The instance's average light: its direction, and its colour.
    @location(14) towards: vec4<f32>,
    @location(15) light: vec4<f32>,
};

struct VertexOut {
    @builtin(position) @invariant clip: vec4<f32>,
    @location(0) normal: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) world: vec3<f32>,
    // The level's light at the vertex, in stored values (unclamped).
    @location(3) level: vec3<f32>,
    @location(4) @interpolate(flat) towards: vec3<f32>,
    @location(5) @interpolate(flat) light: vec3<f32>,
    // The rotation from the draw's space to the world, by rows.
    @location(6) @interpolate(flat) to_world_0: vec3<f32>,
    @location(7) @interpolate(flat) to_world_1: vec3<f32>,
    @location(8) @interpolate(flat) to_world_2: vec3<f32>,
    // The mesh's tangent in the world and the bitangent's sign; w = 0: the mesh has none. Read by `mesh_tangent` only.
    @location(9) tangent: vec4<f32>,
    // Below 0 for a mirrored placement.
    @location(10) @interpolate(flat) turned: f32,
    // The lightmap's coordinates, then the mesh's second ones, where the pass reads them.
    @location(11) other_uv: vec4<f32>,
    // As `world.wgsl`'s: how much of the placement is faded away at its cull distance.
    @location(12) @interpolate(flat) faded: f32,
};

// Whether this side of a one-sided surface is hidden: the game draws the front (counter-clockwise) side alone, and a
// mirrored placement (`turned`: the sign of its matrix' determinant) turns its triangles round (T04-141).
fn hidden(front: bool, turned: f32) -> bool {
    return front == (turned < 0.0);
}

// The coordinates the detail (bump, normal) map is tiled over: the mesh's own or its second ones.
fn detail_set(f: VertexOut) -> vec2<f32> {
    return select(f.uv, f.other_uv.zw, abs(params.height.w - 2.0) > 0.5 && params.height.w > 0.5);
}

// The shade map's coordinates: its tiling of the mesh's own or second ones, or the lightmap's.
fn shade_uv(f: VertexOut) -> vec2<f32> {
    let own = select(f.uv, f.other_uv.zw, params.height.w > 1.5);
    return select(tile(own, params.shade_uv), f.other_uv.xy, params.c.w > 0.5);
}

// The mesh's tangent; none for a pass that reads the second coordinates, which come in its place.
fn mesh_tangent(f: VertexOut) -> vec4<f32> {
    return select(f.tangent, vec4<f32>(0.0), params.height.w > 0.5);
}

fn placed(v: VertexIn) -> VertexOut {
    let model = mat4x4<f32>(v.model_0, v.model_1, v.model_2, v.model_3);
    var out: VertexOut;
    let world = model * vec4<f32>(v.position_nx.xyz, 1.0);
    out.clip = camera.view_proj * world;
    out.world = world.xyz;
    out.normal = (model * vec4<f32>(v.position_nx.w, v.nyz_uv.xy, 0.0)).xyz;
    out.uv = v.nyz_uv.zw;
    out.turned = determinant(mat3x3<f32>(model[0].xyz, model[1].xyz, model[2].xyz));
    let sh = array<vec4<f32>, 7>(v.sh_0, v.sh_1, v.sh_2, v.sh_3, v.sh_4, v.sh_5, v.sh_6);
    out.level = level_light(sh, unit(out.normal));
    out.towards = v.towards.xyz;
    out.light = v.light.rgb;
    out.to_world_0 = vec3<f32>(1.0, 0.0, 0.0);
    out.to_world_1 = vec3<f32>(0.0, 1.0, 0.0);
    out.to_world_2 = vec3<f32>(0.0, 0.0, 1.0);
    out.tangent = vec4<f32>((model * vec4<f32>(v.tangent.xyz, 0.0)).xyz, v.tangent.w);
    // For a pass that reads the second coordinates: they come in the tangent's place, the lightmap's after them.
    out.other_uv = v.tangent.zwxy;
    out.faded = v.sh_6.w;
    return out;
}

@vertex
fn vs_main(v: VertexIn) -> VertexOut {
    return placed(v);
}

// A lightmapped pass: the lightmap's coordinates come in the tangent's place.
@vertex
fn vs_lightmapped(v: VertexIn) -> VertexOut {
    var plain = v;
    plain.tangent = vec4<f32>(0.0);
    var out = placed(plain);
    out.other_uv = vec4<f32>(v.tangent.xy, 0.0, 0.0);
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
    @location(10) tangent: vec4<f32>,
    @location(11) lightmap_uv: vec2<f32>,
    // The second coordinates, then the third (not read).
    @location(12) wide_uv: vec4<f32>,
};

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
    out.turned = determinant(mat3x3<f32>(model[0].xyz, model[1].xyz, model[2].xyz));
    out.level = level_light(skinned_lighting.c, unit(out.normal));
    out.towards = skinned_lighting.towards.xyz;
    out.light = skinned_lighting.colour.rgb;
    out.to_world_0 = skinned_lighting.to_world[0].xyz;
    out.to_world_1 = skinned_lighting.to_world[1].xyz;
    out.to_world_2 = skinned_lighting.to_world[2].xyz;
    out.tangent = vec4<f32>((model * (skin * vec4<f32>(v.tangent.xyz, 0.0))).xyz, v.tangent.w);
    out.other_uv = vec4<f32>(v.lightmap_uv, v.wide_uv.xy);
    out.faded = skinned_lighting.c[6].w;
    return out;
}

// A sampled colour as the game stored it (the inverse of the sampler's sRGB decoding on an sRGB target).
fn stored(c: vec3<f32>) -> vec3<f32> {
    if params.kind.y > 0.5 {
        return pow(max(c, vec3<f32>(0.0)), vec3<f32>(1.0 / 2.2));
    }
    return c;
}

fn tile(uv: vec2<f32>, t: vec4<f32>) -> vec2<f32> {
    return uv * t.xy + t.zw;
}

// The game's stand-in for a missing texture: mid grey (128), opaque.
const GREY: vec4<f32> = vec4<f32>(0.502, 0.502, 0.502, 1.0);

// A texel of `t` in stored values, or the grey stand-in when `present` is 0.
fn texel(t: texture_2d<f32>, s: sampler, uv: vec2<f32>, present: f32) -> vec4<f32> {
    if present > 0.5 {
        let x = textureSample(t, s, uv);
        return vec4<f32>(stored(x.rgb), x.a);
    }
    return GREY;
}

// The game's specular program (`docs/re/mtr.md`, "Specular"): the diffuse map lit by the light around the model (or a
// constant half light when full bright) times the detail map, plus a highlight of the average light, all times the
// shade map, in stored values with the neutral greys of the detail and shade maps as one.
fn specular(f: VertexOut) -> vec4<f32> {
    let p = vec3<f32>(f.uv, 1.0);
    let uv = vec2<f32>(dot(params.base_u.xyz, p), dot(params.base_v.xyz, p));
    let diffuse = texel(base_texture, base_sampler, uv, params.b.z);
    let detail = texel(detail_texture, detail_sampler, tile(detail_set(f), params.detail_uv), params.b.w);
    let shade = texel(shade_texture, shade_sampler, shade_uv(f), params.c.x);
    let lit = camera.fog_range.w > 0.5 && params.b.y < 0.5;
    let light = select(vec3<f32>(0.5), f.level, lit) * params.colour.rgb;
    let n = unit(f.normal);
    let towards_eye = unit(camera.eye.xyz - f.world);
    let h = unit(unit(f.towards) + towards_eye);
    let highlight = pow(clamp(dot(n, h), 0.0, 1.0), params.a.w) * detail.a;
    let gloss = params.b.x * 0.5;
    let darkened = diffuse.rgb * gloss + (0.5 - gloss);
    let c = (f.light * params.a.rgb * highlight * darkened + diffuse.rgb * light * detail.rgb) * shade.rgb * 16.0;
    return vec4<f32>(c, diffuse.a * params.colour.a);
}

// The frame the mesh's coordinates run along: the tangent along increasing u and the bitangent along increasing v, in
// the world, scaled alike. It comes from the screen-space derivatives of the position and the coordinates; where the
// mesh has tangents (`mesh_tangent.w` is not 0) their smooth direction replaces the derivatives'
// (flat per triangle) when it agrees with them, the bitangent on the side the coordinates run (the stream's sign
// convention is the exporter's, so the derivatives pick it).
fn uv_frame(world: vec3<f32>, uv: vec2<f32>, n: vec3<f32>, mesh_tangent: vec4<f32>) -> array<vec3<f32>, 2> {
    let dp1 = dpdx(world);
    let dp2 = dpdy(world);
    let duv1 = dpdx(uv);
    let duv2 = dpdy(uv);
    let dp2perp = cross(dp2, n);
    let dp1perp = cross(n, dp1);
    let tangent = dp2perp * duv1.x + dp1perp * duv2.x;
    let bitangent = dp2perp * duv1.y + dp1perp * duv2.y;
    // Divided by the determinant but for its size: `dpdy` runs down the screen, so it is negative where the surface
    // faces the eye, and without its sign the frame would point backwards.
    let sign = select(-1.0, 1.0, dot(dp1, dp2perp) >= 0.0);
    let scale = sign * inverseSqrt(max(max(dot(tangent, tangent), dot(bitangent, bitangent)), 1e-20));
    var frame = array<vec3<f32>, 2>(tangent * scale, bitangent * scale);
    if abs(mesh_tangent.w) > 0.5 {
        let t = mesh_tangent.xyz - n * dot(n, mesh_tangent.xyz);
        if dot(t, t) > 1e-12 {
            let smooth_t = normalize(t);
            if dot(smooth_t, unit(frame[0])) > 0.7 {
                let side = select(-1.0, 1.0, dot(cross(n, smooth_t), frame[1]) >= 0.0);
                frame = array<vec3<f32>, 2>(
                    smooth_t * length(frame[0]),
                    cross(n, smooth_t) * side * length(frame[1]),
                );
            }
        }
    }
    return frame;
}

// The game's reflection program (`docs/re/mtr.md`, "Reflection"): the cube map in the direction the eye sees mirrored
// in the (bump-mapped) surface, times the light and the colour, fading in or out with the viewing angle. With a height
// map (the parallax variant) the bump and shade maps are read where the eye's direction in the surface's frame moves
// their coordinates (offset mapping).
fn reflection(f: VertexOut) -> vec4<f32> {
    let n = unit(f.normal);
    let towards_eye = unit(camera.eye.xyz - f.world);
    let lit = camera.fog_range.w > 0.5 && params.b.z < 0.5;
    let tint = clamp(select(vec3<f32>(0.5), f.level, lit) * params.colour.rgb, vec3<f32>(0.0), vec3<f32>(1.0));
    let facing = max(dot(n, towards_eye), 0.0);
    let opacity = clamp(params.colour.a * (facing * facing * params.a.x + params.a.y), 0.0, 1.0);
    let bump_uv = tile(detail_set(f), params.detail_uv);
    var offset = vec2<f32>(0.0);
    var normal = n;
    var gloss = 1.0;
    if params.b.x > 0.5 {
        let frame = uv_frame(f.world, detail_set(f), n, mesh_tangent(f));
        if params.height.z > 0.5 {
            let height = stored(textureSample(detail_texture, detail_sampler, bump_uv).rgb).xy;
            let along = vec2<f32>(dot(towards_eye, unit(frame[0])), dot(towards_eye, unit(frame[1])));
            offset = (height * params.height.x + params.height.y) * along;
        }
        // The bump map's normal, its sideways part scaled by the power, in the frame the mesh's coordinates run along. A
        // normal map holds directions: its stored values, not the sampler's decoded colours.
        let bump = textureSample(base_texture, base_sampler, bump_uv + offset);
        var t = stored(bump.rgb) * 2.0 - 1.0;
        t = vec3<f32>(t.xy * params.a.z, t.z);
        normal = unit(frame[0] * t.x + frame[1] * t.y + n * t.z);
        gloss = bump.a;
    }
    let mirrored = 2.0 * normal * dot(normal, towards_eye) - towards_eye * dot(normal, normal);
    let turned = vec3<f32>(dot(f.to_world_0, mirrored), dot(f.to_world_1, mirrored), dot(f.to_world_2, mirrored));
    // A draw not lit yet has no turn: it is in the world.
    let world = select(mirrored, turned, dot(f.to_world_0, f.to_world_0) > 0.5);
    // The game's space against the cube map's (Direct3D's) faces: Z turns round.
    var cube = vec3<f32>(1.0);
    if params.b.w > 0.5 {
        cube = stored(textureSample(cube_texture, cube_sampler, vec3<f32>(world.x, world.y, -world.z)).rgb);
    }
    var c = cube * tint * 4.0;
    if params.b.y > 0.5 {
        let shade = stored(textureSample(shade_texture, shade_sampler, shade_uv(f) + offset).rgb);
        c = cube * tint * mix(vec3<f32>(0.5), shade, params.a.w) * 8.0;
    }
    return vec4<f32>(c, gloss * opacity);
}

// What a white light from `towards` adds to the level's light at the unit normal `n`: the irradiance the level's light
// is made of, which is 1 facing the light.
fn distant(n: vec3<f32>, towards: vec3<f32>) -> f32 {
    let d = dot(n, towards);
    return 0.23529 + 0.47059 * d + 0.29412 * (1.5 * d * d - 0.5);
}

// The game's normal-mapped lighting program (`docs/re/mtr.md`, "Normal-mapped"): the diffuse map lit by the light
// around the model, of which the average light's part shines on the bumped normal and the rest on the smooth one, plus
// that light's highlight times the gloss in the normal map's alpha. With a height map both maps are read where the
// eye's direction moves their coordinates.
fn normal_mapped(f: VertexOut) -> vec4<f32> {
    let n = unit(f.normal);
    let towards_eye = unit(camera.eye.xyz - f.world);
    let normal_uv = tile(detail_set(f), params.detail_uv);
    let p = vec3<f32>(f.uv, 1.0);
    let base_uv = vec2<f32>(dot(params.base_u.xyz, p), dot(params.base_v.xyz, p));
    let parallax = params.height.z > 0.5;
    let mapped = params.b.w > 0.5;
    var frame = array<vec3<f32>, 2>(vec3<f32>(0.0), vec3<f32>(0.0));
    if parallax || mapped {
        frame = uv_frame(f.world, detail_set(f), n, mesh_tangent(f));
    }
    var offset = vec2<f32>(0.0);
    if parallax {
        let height = stored(textureSample(detail_texture, detail_sampler, normal_uv).rgb).xy;
        let along = vec2<f32>(dot(towards_eye, unit(frame[0])), dot(towards_eye, unit(frame[1])));
        offset = (height * params.height.x + params.height.y) * along;
    }
    let diffuse = texel(base_texture, base_sampler, base_uv + offset, params.b.z);
    var normal = n;
    var gloss = 1.0;
    if mapped {
        let sampled = textureSample(shade_texture, shade_sampler, normal_uv + offset);
        var t = stored(sampled.rgb) * 2.0 - 1.0;
        t = vec3<f32>(t.xy * params.b.x, t.z);
        normal = unit(frame[0] * t.x + frame[1] * t.y + n * t.z);
        gloss = sampled.a;
    }
    // Not lit yet: a constant half light.
    let lit = camera.fog_range.w > 0.5;
    let towards = unit(f.towards);
    let rest = select(vec3<f32>(0.5), f.level - f.light * distant(n, towards), lit);
    let average = select(vec3<f32>(0.0), f.light, lit);
    let light = (average * clamp(dot(normal, towards), 0.0, 1.0) + rest) * params.colour.rgb;
    let h = unit(towards + towards_eye);
    let highlight = pow(clamp(dot(normal, h), 0.0, 1.0), params.a.w) * gloss;
    let c = (diffuse.rgb * light + average * params.a.rgb * highlight) * 4.0;
    return vec4<f32>(max(c, vec3<f32>(0.0)), diffuse.a * params.colour.a);
}

// The threshold of the pixel at `p` in a 4x4 ordered dither, as `world.wgsl`'s.
fn dither(p: vec2<f32>) -> f32 {
    let at = vec2<u32>(p);
    let x = at.x ^ at.y;
    let rank = ((x & 1u) << 3u) | ((at.y & 1u) << 2u) | (x & 2u) | ((at.y >> 1u) & 1u);
    return (f32(rank) + 0.5) / 16.0;
}

@fragment
fn fs_main(f: VertexOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    if params.c.z > 0.5 && hidden(front, f.turned) {
        discard;
    }
    // A fading placement leaves out the same pixels as its first config (`world.wgsl`, the ordered dither).
    var gone = false;
    if f.faded > 0.0 {
        gone = 1.0 - f.faded < dither(f.clip.xy);
    }
    var out: vec4<f32>;
    if params.kind.x < 0.5 {
        out = specular(f);
    } else if params.kind.x > 1.5 {
        out = normal_mapped(f);
    } else {
        out = reflection(f);
    }
    // Discarded here, after every texture is sampled (uniform control flow).
    if gone || out.a < params.kind.w {
        discard;
    }
    var colour = min(out.rgb, vec3<f32>(1.0));
    if params.kind.y > 0.5 {
        colour = pow(colour, vec3<f32>(2.2));
    }
    // Linear fog in view depth, as the world shader's.
    let d = dot(f.world - camera.eye.xyz, camera.light_dir.xyz);
    let span = max(camera.fog_range.y - camera.fog_range.x, 1e-4);
    let amount = camera.fog_colour.a * clamp((d - camera.fog_range.x) / span, 0.0, 1.0);
    if params.kind.z >= 0.0 {
        return vec4<f32>(mix(colour, vec3<f32>(params.kind.z), amount), out.a);
    }
    if params.c.y > 0.5 {
        // A see-through surface fades out by the squared share the fog leaves of it, as in the game (T04-140).
        return vec4<f32>(colour, out.a * (1.0 - amount) * (1.0 - amount));
    }
    return vec4<f32>(mix(colour, camera.fog_colour.rgb, amount), 1.0);
}

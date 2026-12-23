// Water (RFC 0013 amendments 16 and 23, T04-066, T04-076): the game's water programs. Up to four waves lift the
// surface along its normal in the mesh's own space and tilt the normal; the tilt moves the tiled bump map and the
// reflection image, which is projected from the screen and rippled by the bump map (read twice, the second time
// swapped and stretched, and mixed); the result is tinted by the colour and the shade mask, more opaque at grazing
// angles. The game's programs work in the stored (sRGB-encoded) values; so does this shader, then it makes the colour
// linear.

struct Camera {
    view_proj: mat4x4<f32>,
    light_dir: vec4<f32>,
    eye: vec4<f32>,
    fog_colour: vec4<f32>,
    fog_range: vec4<f32>,
};

struct Water {
    // The stored colour; a: the translucency.
    colour: vec4<f32>,
    // The bump map's mapping: (a, b, c) and (d, e, f) take (u, v) to (a u + b v + c, d u + e v + f).
    bump_u: vec4<f32>,
    bump_v: vec4<f32>,
    // The mask's tiling: uv * xy + zw.
    mask_uv: vec4<f32>,
    // x: the fresnel factor, y: its bias; z: the ripple strength; w: 1 = an sRGB target.
    params: vec4<f32>,
    // x: 1 = a mask texture (mid grey without one); y: the weight of the plain bump sample against the scattered one; z: the distance at which the waves have faded out;
    // w: 1 = an opaque surface.
    light: vec4<f32>,
    // The four waves' heights (times the strength), frequencies (one over the length), and each wave's direction
    // (cos, 0, sin) with minus its offset.
    heights: vec4<f32>,
    frequency: vec4<f32>,
    wave0: vec4<f32>,
    wave1: vec4<f32>,
    wave2: vec4<f32>,
    wave3: vec4<f32>,
    // The four directions' sum, which the waves' summed slope tilts the normal along; w: 1 = one-sided.
    directions: vec4<f32>,
};

@group(0) @binding(0) var<uniform> camera: Camera;
@group(1) @binding(0) var tiled: sampler;
@group(1) @binding(1) var clamped: sampler;
@group(1) @binding(2) var reflection: texture_2d<f32>;
@group(1) @binding(3) var bump: texture_2d<f32>;
@group(1) @binding(4) var mask: texture_2d<f32>;
@group(1) @binding(5) var<uniform> water: Water;

const PI: f32 = 3.1415927;

struct VertexIn {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) model_0: vec4<f32>,
    @location(4) model_1: vec4<f32>,
    @location(5) model_2: vec4<f32>,
    @location(6) model_3: vec4<f32>,
    @location(8) mask_uv: vec2<f32>,
    // The level's light around the instance (as `world.wgsl`).
    @location(9) sh_0: vec4<f32>,
    @location(10) sh_1: vec4<f32>,
    @location(11) sh_2: vec4<f32>,
    @location(12) sh_3: vec4<f32>,
    @location(13) sh_4: vec4<f32>,
    @location(14) sh_5: vec4<f32>,
    @location(15) sh_6: vec4<f32>,
};

fn level_light(s: array<vec4<f32>, 7>, n: vec3<f32>) -> vec3<f32> {
    let b0 = vec4<f32>(1.0, n.x, n.y, n.z);
    let b1 = vec4<f32>(n.x * n.z, n.z * n.y, n.y * n.x, 3.0 * n.z * n.z - 1.0);
    let b8 = n.x * n.x - n.y * n.y;
    let r = dot(s[0], b0) + dot(s[1], b1) + s[2].x * b8;
    let g = dot(vec4<f32>(s[2].yzw, s[3].x), b0) + dot(vec4<f32>(s[3].yzw, s[4].x), b1) + s[4].y * b8;
    let b = dot(vec4<f32>(s[4].zw, s[5].xy), b0) + dot(vec4<f32>(s[5].zw, s[6].xy), b1) + s[6].z * b8;
    return vec3<f32>(r, g, b);
}

struct VertexOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) normal: vec3<f32>,
    @location(1) bump_uv: vec2<f32>,
    @location(2) mask_uv: vec2<f32>,
    @location(3) world: vec3<f32>,
    @location(4) screen: vec4<f32>,
    @location(5) light: vec3<f32>,
    // Below 0 for a mirrored placement.
    @location(6) @interpolate(flat) turned: f32,
};
// Whether this side of a one-sided surface is hidden: the game draws the front (counter-clockwise) side alone, and a
// mirrored placement (`turned`: the sign of its matrix' determinant) turns its triangles round (T04-141).
fn hidden(front: bool, turned: f32) -> bool {
    return front == (turned < 0.0);
}

@vertex
fn vs_water(v: VertexIn) -> VertexOut {
    let model = mat4x4<f32>(v.model_0, v.model_1, v.model_2, v.model_3);
    // The waves fade out with the distance from the eye.
    let rest = (model * vec4<f32>(v.position, 1.0)).xyz;
    let flat = clamp(1.0 - distance(camera.eye.xyz, rest) / water.light.z, 0.0, 1.0);
    let amplitude = water.heights * flat;
    // Each wave's place in its cycle, from -pi to pi.
    let p = vec4<f32>(v.position, 1.0);
    let cycle = vec4<f32>(dot(p, water.wave0), dot(p, water.wave1), dot(p, water.wave2), dot(p, water.wave3))
        * water.frequency;
    let angle = (fract(cycle + 0.5) * 2.0 - 1.0) * PI;
    let lift = dot(sin(angle), amplitude);
    let slope = dot(cos(angle), amplitude);
    let position = v.position + v.normal * lift;
    let n = normalize(vec3<f32>(
        v.normal.x - slope * water.directions.x,
        v.normal.y,
        v.normal.z - slope * water.directions.z,
    ));
    var out: VertexOut;
    let world = model * vec4<f32>(position, 1.0);
    out.clip = camera.view_proj * world;
    out.turned = determinant(mat3x3<f32>(model[0].xyz, model[1].xyz, model[2].xyz));
    // The reflection is laid on the screen, moved against the tilt of the normal.
    out.screen = vec4<f32>(out.clip.xy - n.xz * 0.75, out.clip.zw);
    out.world = world.xyz;
    out.normal = (model * vec4<f32>(n, 0.0)).xyz;
    let sh = array<vec4<f32>, 7>(v.sh_0, v.sh_1, v.sh_2, v.sh_3, v.sh_4, v.sh_5, v.sh_6);
    out.light = clamp(level_light(sh, normalize(out.normal)), vec3<f32>(0.0), vec3<f32>(1.0));
    let uv = vec3<f32>(v.uv, 1.0);
    out.bump_uv = vec2<f32>(dot(water.bump_u.xyz, uv), dot(water.bump_v.xyz, uv)) - n.xz * 0.01;
    out.mask_uv = v.mask_uv;
    return out;
}

fn stored(c: vec3<f32>) -> vec3<f32> {
    if water.params.w > 0.5 {
        return pow(max(c, vec3<f32>(0.0)), vec3<f32>(1.0 / 2.2));
    }
    return c;
}

@fragment
fn fs_water(f: VertexOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    if water.directions.w > 0.5 && hidden(front, f.turned) {
        discard;
    }
    // The bump map's stored values as a -1..1 offset (its texels are directions, not colours), its plain sample mixed
    // with one at the coordinates swapped and stretched.
    let plain = stored(textureSample(bump, tiled, f.bump_uv).rgb).xy;
    let scattered = stored(textureSample(bump, tiled, f.bump_uv.yx * 0.75).rgb).xy;
    let b = mix(scattered, plain, water.light.y);
    let offset = (b * 2.0 - 1.0) * water.params.z;
    // The reflection image is laid on the screen, rippled by the bump map.
    let ndc = f.screen.xy / f.screen.w;
    let screen = vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
    let r = stored(textureSample(reflection, clamped, screen + offset).rgb);
    let m = textureSample(mask, clamped, f.mask_uv * water.mask_uv.xy + water.mask_uv.zw);
    // Fresnel: more opaque the more the eye grazes the surface.
    let n = normalize(f.normal);
    let to_eye = normalize(camera.eye.xyz - f.world);
    let fresnel = clamp(abs(dot(n, to_eye)) * water.params.x + water.params.y, 0.0, 1.0);
    let alpha = clamp(fresnel * water.colour.a * m.a, 0.0, 1.0);
    // The game's programs scale colour times reflection by 8.
    let shade = select(vec3<f32>(0.502), stored(m.rgb), water.light.x > 0.5);
    var c = 8.0 * shade * water.colour.rgb * f.light * r;
    if water.params.w > 0.5 {
        c = pow(max(c, vec3<f32>(0.0)), vec3<f32>(2.2));
    }
    let d = dot(f.world - camera.eye.xyz, camera.light_dir.xyz);
    let span = max(camera.fog_range.y - camera.fog_range.x, 1e-4);
    let fog = camera.fog_colour.a * clamp((d - camera.fog_range.x) / span, 0.0, 1.0);
    if water.light.w > 0.5 {
        return vec4<f32>(mix(c, camera.fog_colour.rgb, fog), 1.0);
    }
    // A see-through surface fades out by the squared share the fog leaves of it, as in the game (T04-140).
    return vec4<f32>(c, alpha * (1.0 - fog) * (1.0 - fog));
}

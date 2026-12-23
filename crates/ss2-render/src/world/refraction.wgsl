// Refraction (RFC 0013 amendment 25, T04-078): the game's refraction programs. The picture already drawn behind the
// surface is read where the surface's normal (seen from the eye) and a tiled bump map bend it, and multiplied by the
// surface's colour and shade mask. Seen straight on, the colour tints it; at a grazing angle the colour fades to mid
// grey, which leaves the picture as it is. The game's programs work in the stored (sRGB-encoded) values; so does
// this shader, then it makes the colour linear.

struct Camera {
    view_proj: mat4x4<f32>,
    light_dir: vec4<f32>,
    eye: vec4<f32>,
    fog_colour: vec4<f32>,
    fog_range: vec4<f32>,
};

struct Refraction {
    // The stored colour; a: the opacity.
    colour: vec4<f32>,
    // The bump map's mapping: (a, b, c) and (d, e, f) take (u, v) to (a u + b v + c, d u + e v + f).
    bump_u: vec4<f32>,
    bump_v: vec4<f32>,
    // The mask's tiling: uv * xy + zw.
    mask_uv: vec4<f32>,
    // x: the distortion (how far the normal moves the picture), y: the ripple (how far the bump map does; 0: none),
    // z: the least the angle term may be (0, or -1 for a surface bent alike from both sides), w: 1 = an sRGB target.
    params: vec4<f32>,
    // x: 1 = a shade mask (without one the original reads mid grey); y: 1 = one-sided.
    flags: vec4<f32>,
};

// What changes every frame: the eye's right and up, along which the normal moves the picture; right.w: 1 = the
// picture behind was copied (without it, mid grey stands in, which leaves the colour as it is).
struct View {
    right: vec4<f32>,
    up: vec4<f32>,
};

@group(0) @binding(0) var<uniform> camera: Camera;
@group(1) @binding(0) var tiled: sampler;
@group(1) @binding(1) var bump: texture_2d<f32>;
@group(1) @binding(2) var mask: texture_2d<f32>;
@group(1) @binding(3) var<uniform> refraction: Refraction;
@group(2) @binding(0) var clamped: sampler;
@group(2) @binding(1) var behind: texture_2d<f32>;
@group(2) @binding(2) var<uniform> view: View;

struct VertexIn {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) model_0: vec4<f32>,
    @location(4) model_1: vec4<f32>,
    @location(5) model_2: vec4<f32>,
    @location(6) model_3: vec4<f32>,
    // x: the strength for the placement's size on the screen.
    @location(7) screen: vec4<f32>,
    @location(8) mask_uv: vec2<f32>,
    // xy: crop origin, zw: crop span, in viewport UV units.
    @location(9) crop: vec4<f32>,
};

// A skinned surface (T04-080): the same, with the four bones each vertex follows.
struct SkinnedIn {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) model_0: vec4<f32>,
    @location(4) model_1: vec4<f32>,
    @location(5) model_2: vec4<f32>,
    @location(6) model_3: vec4<f32>,
    @location(7) screen: vec4<f32>,
    @location(8) mask_uv: vec2<f32>,
    @location(9) crop: vec4<f32>,
    @location(10) joints: vec4<u32>,
    @location(11) weights: vec4<f32>,
};

struct Palette {
    bones: array<mat4x4<f32>, 256>,
};
@group(3) @binding(0) var<uniform> palette: Palette;

struct VertexOut {
    @builtin(position) clip: vec4<f32>,
    // The colour, already faded to grey by the angle, and the opacity.
    @location(0) colour: vec4<f32>,
    @location(1) bump_uv: vec2<f32>,
    @location(2) mask_uv: vec2<f32>,
    // The picture's place in the crop (projective: x, y, w) and, in z, the ripple times w.
    @location(3) behind: vec4<f32>,
    // Below 0 for a mirrored placement.
    @location(4) @interpolate(flat) turned: f32,
};
// Whether this side of a one-sided surface is hidden: the game draws the front (counter-clockwise) side alone, and a
// mirrored placement (`turned`: the sign of its matrix' determinant) turns its triangles round (T04-141).
fn hidden(front: bool, turned: f32) -> bool {
    return front == (turned < 0.0);
}

@vertex
fn vs_refraction(v: VertexIn) -> VertexOut {
    return surface(v, mat4x4<f32>(v.model_0, v.model_1, v.model_2, v.model_3));
}

// Linear blend skinning, as the world pass's `vs_skinned`.
@vertex
fn vs_skinned(v: SkinnedIn) -> VertexOut {
    let total = v.weights.x + v.weights.y + v.weights.z + v.weights.w;
    var model = mat4x4<f32>(v.model_0, v.model_1, v.model_2, v.model_3);
    if total > 0.0 {
        let w = v.weights / total;
        let j = min(v.joints, vec4<u32>(255u));
        model = model * (palette.bones[j.x] * w.x + palette.bones[j.y] * w.y + palette.bones[j.z] * w.z
            + palette.bones[j.w] * w.w);
    }
    let still = VertexIn(v.position, v.normal, v.uv, v.model_0, v.model_1, v.model_2, v.model_3, v.screen,
        v.mask_uv, v.crop);
    return surface(still, model);
}

// A vertex of a surface placed by `model`.
fn surface(v: VertexIn, model: mat4x4<f32>) -> VertexOut {
    let world = model * vec4<f32>(v.position, 1.0);
    let n = normalize((model * vec4<f32>(v.normal, 0.0)).xyz);
    let to_eye = normalize(camera.eye.xyz - world.xyz);
    let s = v.screen.x;
    let facing = max(dot(n, to_eye), refraction.params.z);
    let f2 = facing * facing;
    var out: VertexOut;
    out.clip = camera.view_proj * world;
    out.turned = determinant(mat3x3<f32>(model[0].xyz, model[1].xyz, model[2].xyz));
    out.colour = vec4<f32>(0.5 + (refraction.colour.rgb - 0.5) * f2, refraction.colour.a * s);
    // The normal as the eye sees it moves the picture, in clip units.
    let moved = out.clip.xy - vec2<f32>(dot(n, view.right.xyz), dot(n, view.up.xyz)) * facing * s * refraction.params.x;
    let w = out.clip.w;
    let viewport = moved * vec2<f32>(0.5, -0.5) + 0.5 * w;
    let crop = (viewport - v.crop.xy * w) / v.crop.zw;
    out.behind = vec4<f32>(crop, f2 * s * refraction.params.y * w, w);
    let uv = vec3<f32>(v.uv, 1.0);
    out.bump_uv = vec2<f32>(dot(refraction.bump_u.xyz, uv), dot(refraction.bump_v.xyz, uv));
    out.mask_uv = v.mask_uv * refraction.mask_uv.xy + refraction.mask_uv.zw;
    return out;
}

fn stored(c: vec3<f32>) -> vec3<f32> {
    if refraction.params.w > 0.5 {
        return pow(max(c, vec3<f32>(0.0)), vec3<f32>(1.0 / 2.2));
    }
    return c;
}

@fragment
fn fs_refraction(f: VertexOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    // The far side of a glass wall reads the unbent picture, and drew over the near side's bent one (T04-141).
    if f.colour.a <= 0.0 || (refraction.flags.y > 0.5 && hidden(front, f.turned)) {
        discard;
    }
    var m = vec4<f32>(0.5, 0.5, 0.5, 1.0);
    if refraction.flags.x > 0.5 {
        let t = textureSample(mask, tiled, f.mask_uv);
        m = vec4<f32>(stored(t.rgb), t.a);
    }
    let mask_rgb = m.rgb;
    // The bump map's stored values as a -1..1 offset (its texels are directions, not colours), weakened by the mask.
    let b = stored(textureSample(bump, tiled, f.bump_uv).rgb).xy * 2.0 - 1.0;
    let ripple = f.behind.z / f.behind.w * m.a;
    let at = f.behind.xy / f.behind.w + b * ripple;
    var r = vec3<f32>(0.5);
    if view.right.w > 0.5 {
        r = textureSampleLevel(behind, clamped, at, 0.0).rgb;
    }
    var c = f.colour.rgb * mask_rgb * r * 4.0;
    if refraction.params.w > 0.5 {
        c = pow(max(c, vec3<f32>(0.0)), vec3<f32>(2.2));
    }
    return vec4<f32>(c, clamp(f.colour.a * m.a, 0.0, 1.0));
}

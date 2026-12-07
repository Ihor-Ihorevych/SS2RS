// The 3D world pass (RFC 0013): textured static and skinned meshes, one matrix per instance, reverse-Z depth and a light that
// comes from the camera (a "headlight"), two-sided because the winding of the game's meshes is not yet verified.

struct Camera {
    view_proj: mat4x4<f32>,
    // xyz: the direction the light travels towards the scene, unit.
    light_dir: vec4<f32>,
    // xyz: the eye in world space.
    eye: vec4<f32>,
    // rgb: linear fog colour; a: strength (0: no fog).
    fog_colour: vec4<f32>,
    // x: near, y: far (RFC 0013 amendment 4: linear in view depth); z: 1 = the sky takes the flat fog colour.
    fog_range: vec4<f32>,
};

struct Material {
    tint: vec4<f32>,
    // x: alpha cutoff (texels below it are not drawn; 0 keeps all; negative: screen-door, a share of the pixels equal
    // to the alpha is drawn); y: 1 = unlit (the sky), 0 = lit;
    // z: 1 = lightmapped (full bright: base x lightmap, no light term), 0 = not.
    params: vec4<f32>,
};

@group(0) @binding(0) var<uniform> camera: Camera;
@group(1) @binding(0) var base_texture: texture_2d<f32>;
@group(1) @binding(1) var base_sampler: sampler;
@group(1) @binding(2) var<uniform> material: Material;
@group(1) @binding(3) var lightmap_texture: texture_2d<f32>;
@group(1) @binding(4) var lightmap_sampler: sampler;

// The skin matrices of one skinned instance (palette x inverse bind, computed on upload; T04-006). Only `vs_skinned`
// reads it; the static pipeline's layout has no group 2.
struct Palette {
    bones: array<mat4x4<f32>, 256>,
};
@group(2) @binding(0) var<uniform> palette: Palette;

struct VertexIn {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) model_0: vec4<f32>,
    @location(4) model_1: vec4<f32>,
    @location(5) model_2: vec4<f32>,
    @location(6) model_3: vec4<f32>,
    @location(7) lightmap_uv: vec2<f32>,
};

struct VertexOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) normal: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) lightmap_uv: vec2<f32>,
    @location(3) world: vec3<f32>,
};

@vertex
fn vs_main(v: VertexIn) -> VertexOut {
    let model = mat4x4<f32>(v.model_0, v.model_1, v.model_2, v.model_3);
    var out: VertexOut;
    let world = model * vec4<f32>(v.position, 1.0);
    out.clip = camera.view_proj * world;
    out.world = world.xyz;
    out.normal = (model * vec4<f32>(v.normal, 0.0)).xyz;
    out.uv = v.uv;
    out.lightmap_uv = v.lightmap_uv;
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
    return out;
}

@fragment
fn fs_main(f: VertexOut) -> @location(0) vec4<f32> {
    let texel = textureSample(base_texture, base_sampler, f.uv) * material.tint;
    // The 4x4 ordered-dither thresholds, for see-through surfaces without sorting.
    var thresholds = array<f32, 16>(
        0.0, 8.0, 2.0, 10.0, 12.0, 4.0, 14.0, 6.0, 3.0, 11.0, 1.0, 9.0, 15.0, 7.0, 13.0, 5.0,
    );
    let cell = vec2<u32>(f.clip.xy) % vec2<u32>(4u);
    let dithered = (thresholds[cell.y * 4u + cell.x] + 0.5) / 16.0;
    if texel.a < select(material.params.x, dithered, material.params.x < 0.0) {
        discard;
    }
    let n = normalize(f.normal);
    let lit = 0.55 + 0.45 * abs(dot(n, -camera.light_dir.xyz));
    let shade = select(lit, 1.0, material.params.y > 0.5);
    // Sampled for every fragment (uniform control flow); used only when the material is lightmapped.
    let baked = textureSample(lightmap_texture, lightmap_sampler, f.lightmap_uv).rgb;
    let light = select(vec3<f32>(shade), baked, material.params.z > 0.5);
    // Linear fog in view depth (along the camera's forward axis, which `light_dir` holds).
    let d = dot(f.world - camera.eye.xyz, camera.light_dir.xyz);
    let span = max(camera.fog_range.y - camera.fog_range.x, 1e-4);
    let fog = camera.fog_colour.a * clamp((d - camera.fog_range.x) / span, 0.0, 1.0);
    // The sky (unlit) is not fogged by depth: with the option it takes the whole fog colour while a haze is active
    // (the original's simple shader writes a constant full fog, T01-429), otherwise none.
    let amount = select(fog, camera.fog_colour.a * camera.fog_range.z, material.params.y > 0.5);
    return vec4<f32>(mix(texel.rgb * light, camera.fog_colour.rgb, amount), 1.0);
}

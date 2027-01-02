// Ground crumbs (RFC 0013 amendment 14, T04-064): many small alpha-tested copies of a few meshes, each with its own
// matrix and colour, lit by the field's directional light, fading out towards the field's draw distance. Shares the
// world pass's camera (group 0) and material (group 1) layouts.

struct Camera {
    view_proj: mat4x4<f32>,
    light_dir: vec4<f32>,
    // a: the view-distance option, a factor on the draw distance and the fade length.
    eye: vec4<f32>,
    fog_colour: vec4<f32>,
    fog_range: vec4<f32>,
};

struct Material {
    tint: vec4<f32>,
    // x: alpha cutoff (0 keeps all); y: 1 = full bright (not lit, whatever the field's light).
    params: vec4<f32>,
};

struct Field {
    // rgb: the light's colour as stored (sRGB-encoded); a: 1 = lit by it, 0 = the crumb's colour alone.
    light_colour: vec4<f32>,
    // rgb: the ambient colour as stored; a: 1 = make the light term linear (an sRGB target), 0 = keep it (with or
    // without a light).
    ambient: vec4<f32>,
    // xyz: the unit direction the light travels in.
    light_dir: vec4<f32>,
    // x: the draw distance; y: the fade length.
    range: vec4<f32>,
};

@group(0) @binding(0) var<uniform> camera: Camera;
@group(1) @binding(0) var base_texture: texture_2d<f32>;
@group(1) @binding(1) var base_sampler: sampler;
@group(1) @binding(2) var<uniform> material: Material;
@group(2) @binding(0) var<uniform> field: Field;

struct CrumbIn {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) model_0: vec4<f32>,
    @location(4) model_1: vec4<f32>,
    @location(5) model_2: vec4<f32>,
    @location(6) model_3: vec4<f32>,
    @location(7) colour: vec4<f32>,
};

struct CrumbOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) normal: vec3<f32>,
    @location(1) uv: vec2<f32>,
    // From the eye to the point.
    @location(2) from_eye: vec3<f32>,
    @location(3) colour: vec3<f32>,
    // The same for every crumb of the field in a view: x the draw distance, y one over the fade length.
    @location(4) @interpolate(flat) reach: vec2<f32>,
    // The point's place in the fog's range: 0 where it begins, 1 where it is full (not clamped: linear in the point).
    @location(5) fog: f32,
};

// The original scales the draw distance and the fade length by the view's 1 / tan(horizontal fov / 2), which is the
// length of the view-projection matrix's first row (1 for an orthographic view, whose last row has no direction).
fn view_scale() -> f32 {
    let m = camera.view_proj;
    if length(vec3<f32>(m[0].w, m[1].w, m[2].w)) < 0.5 {
        return 1.0;
    }
    return length(vec3<f32>(m[0].x, m[1].x, m[2].x));
}

@vertex
fn vs_crumb(v: CrumbIn) -> CrumbOut {
    let model = mat4x4<f32>(v.model_0, v.model_1, v.model_2, v.model_3);
    var out: CrumbOut;
    let world = model * vec4<f32>(v.position, 1.0);
    let scale = view_scale() * camera.eye.w;
    // A crumb whose origin is past the draw distance is not drawn at all: every vertex lands on one point outside the
    // clip volume.
    if distance(v.model_3.xyz, camera.eye.xyz) > field.range.x * scale {
        out.clip = vec4<f32>(0.0, 0.0, -1.0, 1.0);
    } else {
        out.clip = camera.view_proj * world;
    }
    out.from_eye = world.xyz - camera.eye.xyz;
    out.reach = vec2<f32>(field.range.x * scale, 1.0 / max(field.range.y * scale, 1e-4));
    out.fog = (dot(out.from_eye, camera.light_dir.xyz) - camera.fog_range.x)
        / max(camera.fog_range.y - camera.fog_range.x, 1e-4);
    out.normal = (model * vec4<f32>(v.normal, 0.0)).xyz;
    out.uv = v.uv;
    out.colour = v.colour.rgb;
    return out;
}

// Set by the pipeline of a multisampled target: the blade's edge is written as coverage (alpha-to-coverage) instead of
// being cut at the material's alpha reference.
override A2C: bool = false;

// Set by the pipeline of the crumbs that are not lit (a field without a light, a full-bright material), as all grass is:
// the light is not worked out for them. Grass covers a meadow several times over, so its pixels do as little as they can
// (T04-155).
override UNLIT: bool = false;

@fragment
fn fs_crumb(f: CrumbOut) -> @location(0) vec4<f32> {
    let texel = textureSample(base_texture, base_sampler, f.uv) * material.tint;
    // Fading out: over the last `fade` metres the cutoff rises from the material's to above 1, so the crumb thins
    // out instead of popping.
    let fade = clamp((f.reach.x - length(f.from_eye)) * f.reach.y, 0.0, 1.0);
    let cutoff = mix(1.001, material.params.x, fade);
    if !A2C && texel.a < cutoff {
        discard;
    }
    // The game's shade programs double their constant colour (the crumb's colour) when full bright, which its grass
    // materials are; lit (the pebbles), they multiply it by the light and by 4. The light reaches them as second-order spherical harmonics, whose response
    // to one directional light is a softened cosine that never goes negative. Both are worked in the stored
    // (sRGB-encoded) values, then made linear.
    var light = vec3<f32>(2.0);
    if !UNLIT && field.light_colour.a > 0.5 && material.params.y < 0.5 {
        let c = dot(normalize(f.normal), -field.light_dir.xyz);
        let sun = max(0.25 + 0.5 * c + 0.15625 * (3.0 * c * c - 1.0), 0.0);
        light = 4.0 * (field.ambient.rgb + field.light_colour.rgb * sun);
    }
    if field.ambient.a > 0.5 {
        light = pow(max(light, vec3<f32>(0.0)), vec3<f32>(2.2));
    }
    let lit = texel.rgb * f.colour * light;
    let fog = camera.fog_colour.a * clamp(f.fog, 0.0, 1.0);
    // The alpha sharpened to about one pixel around the cutoff is the coverage; a crumb faded out past 1 is none.
    var coverage = 1.0;
    if A2C {
        let edge = fwidth(texel.a);
        coverage = select(clamp((texel.a - cutoff) / max(edge, 1e-4) + 0.5, 0.0, 1.0), 0.0, cutoff > 1.0);
    }
    return vec4<f32>(mix(lit, camera.fog_colour.rgb, fog), coverage);
}

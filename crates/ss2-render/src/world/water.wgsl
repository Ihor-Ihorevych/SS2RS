// Water (RFC 0013 amendment 16, T04-066): a see-through surface showing its reflection image, projected from the
// screen and rippled by a tiled bump map, tinted by its colour and its shade mask, more opaque at grazing angles. The
// game's water programs work in the stored (sRGB-encoded) values; so does this shader, then it makes the colour
// linear. The waves that move the game's water and the time that scrolls its bump map are not drawn.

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
    // The bump map's tiling: uv * xy + zw.
    bump_uv: vec4<f32>,
    // The mask's tiling.
    mask_uv: vec4<f32>,
    // x: the fresnel factor, y: its bias; z: the ripple strength; w: 1 = an sRGB target.
    params: vec4<f32>,
    // x: the light the colour is multiplied by (the game's light probe, not modelled: a constant).
    light: vec4<f32>,
};

@group(0) @binding(0) var<uniform> camera: Camera;
@group(1) @binding(0) var tiled: sampler;
@group(1) @binding(1) var clamped: sampler;
@group(1) @binding(2) var reflection: texture_2d<f32>;
@group(1) @binding(3) var bump: texture_2d<f32>;
@group(1) @binding(4) var mask: texture_2d<f32>;
@group(1) @binding(5) var<uniform> water: Water;

struct VertexIn {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) model_0: vec4<f32>,
    @location(4) model_1: vec4<f32>,
    @location(5) model_2: vec4<f32>,
    @location(6) model_3: vec4<f32>,
    @location(8) mask_uv: vec2<f32>,
};

struct VertexOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) normal: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) mask_uv: vec2<f32>,
    @location(3) world: vec3<f32>,
    @location(4) screen: vec4<f32>,
};

@vertex
fn vs_water(v: VertexIn) -> VertexOut {
    let model = mat4x4<f32>(v.model_0, v.model_1, v.model_2, v.model_3);
    var out: VertexOut;
    let world = model * vec4<f32>(v.position, 1.0);
    out.clip = camera.view_proj * world;
    out.screen = out.clip;
    out.world = world.xyz;
    out.normal = (model * vec4<f32>(v.normal, 0.0)).xyz;
    out.uv = v.uv;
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
fn fs_water(f: VertexOut) -> @location(0) vec4<f32> {
    // The bump map's stored values as a -1..1 offset (its texels are directions, not colours).
    let b = stored(textureSample(bump, tiled, f.uv * water.bump_uv.xy + water.bump_uv.zw).rgb);
    let offset = (b.xy * 2.0 - 1.0) * water.params.z;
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
    var c = 8.0 * stored(m.rgb) * water.colour.rgb * water.light.x * r;
    if water.params.w > 0.5 {
        c = pow(max(c, vec3<f32>(0.0)), vec3<f32>(2.2));
    }
    let d = dot(f.world - camera.eye.xyz, camera.light_dir.xyz);
    let span = max(camera.fog_range.y - camera.fog_range.x, 1e-4);
    let fog = camera.fog_colour.a * clamp((d - camera.fog_range.x) / span, 0.0, 1.0);
    return vec4<f32>(mix(c, camera.fog_colour.rgb, fog), alpha);
}

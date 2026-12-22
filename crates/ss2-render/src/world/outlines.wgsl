// The outline of a skinned draw in white (roadmap T04-011, `ss2_render::world::outlines`): the vertex skinned as
// `world.wgsl` does it, seen from the light.

@group(0) @binding(0) var<uniform> view_proj: mat4x4<f32>;

struct Palette {
    bones: array<mat4x4<f32>, 256>,
};
@group(1) @binding(0) var<uniform> palette: Palette;

struct VertexIn {
    @location(0) position: vec3<f32>,
    @location(3) model_0: vec4<f32>,
    @location(4) model_1: vec4<f32>,
    @location(5) model_2: vec4<f32>,
    @location(6) model_3: vec4<f32>,
    @location(8) joints: vec4<u32>,
    @location(9) weights: vec4<f32>,
};

@vertex
fn vs_outline(v: VertexIn) -> @builtin(position) vec4<f32> {
    let total = v.weights.x + v.weights.y + v.weights.z + v.weights.w;
    var at = vec4<f32>(v.position, 1.0);
    if total > 0.0 {
        let w = v.weights / total;
        let j = min(v.joints, vec4<u32>(255u));
        at = palette.bones[j.x] * at * w.x + palette.bones[j.y] * at * w.y + palette.bones[j.z] * at * w.z
            + palette.bones[j.w] * at * w.w;
    }
    let model = mat4x4<f32>(v.model_0, v.model_1, v.model_2, v.model_3);
    return view_proj * (model * at);
}

@fragment
fn fs_outline() -> @location(0) vec4<f32> {
    return vec4<f32>(1.0);
}

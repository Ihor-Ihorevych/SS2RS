// The debug-line pass (roadmap T04-018b): a plain line list, one view-projection matrix, vertex colour only.
// Two pipelines share this shader (`ss2_render::debug_lines`): one depth-tests against the world's depth
// buffer from this frame, the other always draws on top; which one a line uses is picked on the CPU by
// `DebugLine::depth_test` before the draw, not by anything in this shader.

struct Camera {
    view_proj: mat4x4<f32>,
};

@group(0) @binding(0)
var<uniform> camera: Camera;

struct VertexInput {
    @location(0) position: vec3<f32>,
    @location(1) color: vec4<f32>,
};

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) color: vec4<f32>,
};

@vertex
fn vs_main(in: VertexInput) -> VertexOutput {
    var out: VertexOutput;
    out.clip_position = camera.view_proj * vec4<f32>(in.position, 1.0);
    out.color = in.color;
    return out;
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    return in.color;
}

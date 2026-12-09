// Stretch the crop staged at the origin into the whole scratch texture.
@group(0) @binding(0) var linear: sampler;
@group(0) @binding(1) var source: texture_2d<f32>;

struct VertexOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) @interpolate(flat) span: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) index: u32, @location(0) crop: vec4<f32>) -> VertexOut {
    let uv = array(vec2<f32>(0.0, 0.0), vec2<f32>(2.0, 0.0), vec2<f32>(0.0, 2.0))[index];
    return VertexOut(vec4<f32>(uv * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0), 0.0, 1.0), uv, crop.zw);
}

@fragment
fn fs_main(f: VertexOut) -> @location(0) vec4<f32> {
    // Clamp to the centers of the first and last copied texels so linear stretch cannot pull in stale pixels.
    let half_texel = 0.5 / vec2<f32>(textureDimensions(source));
    let at = clamp(f.uv * f.span, half_texel, f.span - half_texel);
    return textureSampleLevel(source, linear, at, 0.0);
}

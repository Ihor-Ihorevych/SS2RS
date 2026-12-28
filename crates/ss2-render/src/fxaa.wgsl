// FXAA (T04-029b): one full-screen triangle that reads the finished picture of the world (the view model and the bloom
// included, the interface not yet drawn) and smooths its edges. It looks for a contrast edge from the brightness of the
// pixel and its neighbours, walks along the edge to both ends to see how far the pixel is from the middle of the
// edge, and moves the sample toward the lighter side by that much; pixels with little contrast are written as they
// are. The picture is read in the values the frame stores (no gamma conversion), as the brightness the eye sees.

struct Params {
    // xy: the size of one pixel in uv units; z: how much sub-pixel aliasing to remove (0 to 1); w: the least contrast
    // an edge needs, as a share of the local maximum.
    a: vec4<f32>,
    // x: edges darker than this are skipped; y: 1 when the frame is written through an sRGB view (the pass then writes
    // the linear value of what it means to store).
    b: vec4<f32>,
};

@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(1) var smp: sampler;
@group(0) @binding(2) var<uniform> p: Params;

@vertex
fn vs_main(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let xy = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(xy * 2.0 - 1.0, 0.0, 1.0);
}

fn to_linear(c: vec3<f32>) -> vec3<f32> {
    let low = c / 12.92;
    let high = pow((c + 0.055) / 1.055, vec3<f32>(2.4));
    return select(high, low, c <= vec3<f32>(0.04045));
}

fn fetch(uv: vec2<f32>) -> vec4<f32> {
    return textureSampleLevel(src, smp, uv, 0.0);
}

fn luma(c: vec4<f32>) -> f32 {
    return dot(c.rgb, vec3<f32>(0.299, 0.587, 0.114));
}

fn write(c: vec4<f32>) -> vec4<f32> {
    var rgb = clamp(c.rgb, vec3<f32>(0.0), vec3<f32>(1.0));
    if (p.b.y > 0.5) {
        rgb = to_linear(rgb);
    }
    return vec4<f32>(rgb, c.a);
}

@fragment
fn fs_fxaa(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    let t = p.a.xy;
    let uv = at.xy * t;
    let cm = fetch(uv);
    let lm = luma(cm);
    let ln = luma(fetch(uv + vec2<f32>(0.0, -t.y)));
    let ls = luma(fetch(uv + vec2<f32>(0.0, t.y)));
    let lw = luma(fetch(uv + vec2<f32>(-t.x, 0.0)));
    let le = luma(fetch(uv + vec2<f32>(t.x, 0.0)));
    let l_max = max(lm, max(max(ln, ls), max(lw, le)));
    let l_min = min(lm, min(min(ln, ls), min(lw, le)));
    let range = l_max - l_min;
    // Little contrast, or a dark corner: nothing to smooth.
    if (range < max(p.b.x, l_max * p.a.w)) {
        return write(cm);
    }
    let lnw = luma(fetch(uv + vec2<f32>(-t.x, -t.y)));
    let lne = luma(fetch(uv + vec2<f32>(t.x, -t.y)));
    let lsw = luma(fetch(uv + vec2<f32>(-t.x, t.y)));
    let lse = luma(fetch(uv + vec2<f32>(t.x, t.y)));

    // How much the pixel differs from the average of its four neighbours: a lone bright or dark pixel is blended.
    let l_low = (ln + ls + lw + le) * 0.25;
    let blend_low = min(p.a.z, max(0.0, abs(l_low - lm) / range - 0.25) * 1.3333);

    // Whether the edge runs along the rows (the brightness changes from one row to the next) or along the columns.
    let along_rows = abs(lnw - 2.0 * lw + lsw) + 2.0 * abs(ln - 2.0 * lm + ls) + abs(lne - 2.0 * le + lse);
    let along_cols = abs(lnw - 2.0 * ln + lne) + 2.0 * abs(lw - 2.0 * lm + le) + abs(lsw - 2.0 * ls + lse);
    let horizontal = along_rows >= along_cols;

    // The two sides of the edge: which one differs more from this pixel is where the edge lies.
    let l_minus = select(lw, ln, horizontal);
    let l_plus = select(le, ls, horizontal);
    let g_minus = abs(l_minus - lm);
    let g_plus = abs(l_plus - lm);
    let minus_steeper = g_minus >= g_plus;
    let gradient = 0.25 * max(g_minus, g_plus);
    let l_side = select(l_plus, l_minus, minus_steeper);
    let l_edge = 0.5 * (l_side + lm);
    let pixel = select(t.x, t.y, horizontal);
    let step_across = select(pixel, -pixel, minus_steeper);
    let across = select(vec2<f32>(step_across, 0.0), vec2<f32>(0.0, step_across), horizontal);
    let along = select(vec2<f32>(0.0, t.y), vec2<f32>(t.x, 0.0), horizontal);

    // Walk both ways along the edge, on the line between this pixel and its neighbour across it, until the brightness
    // there stops matching the edge (or a limit): the steps get longer as the walk goes on.
    let start = uv + across * 0.5;
    var pos_n = start - along;
    var pos_p = start + along;
    var end_n = luma(fetch(pos_n)) - l_edge;
    var end_p = luma(fetch(pos_p)) - l_edge;
    var done_n = abs(end_n) >= gradient;
    var done_p = abs(end_p) >= gradient;
    // Both ends are read at every step, the one already found where it lies: pixels are worked out many at a time, and
    // a branch for each end made the group wait for the pixels that took it, which cost more than the reads it saved.
    for (var i = 0; i < 12; i = i + 1) {
        if (done_n && done_p) {
            break;
        }
        let k = select(select(1.0, 2.0, i >= 4), 4.0, i >= 8);
        pos_n = pos_n - along * select(k, 0.0, done_n);
        pos_p = pos_p + along * select(k, 0.0, done_p);
        end_n = luma(fetch(pos_n)) - l_edge;
        end_p = luma(fetch(pos_p)) - l_edge;
        done_n = abs(end_n) >= gradient;
        done_p = abs(end_p) >= gradient;
    }
    let dist_n = select(uv.y - pos_n.y, uv.x - pos_n.x, horizontal);
    let dist_p = select(pos_p.y - uv.y, pos_p.x - uv.x, horizontal);
    let n_nearer = dist_n < dist_p;
    let dist = min(dist_n, dist_p);
    let span = dist_n + dist_p;
    // The nearer end only counts when the brightness there differs from the edge on the side this pixel is not on.
    let centre_darker = lm - l_edge < 0.0;
    let end_nearer = select(end_p, end_n, n_nearer);
    let good = (end_nearer < 0.0) != centre_darker;
    let offset_edge = select(0.0, 0.5 - dist / span, good);
    let offset = max(offset_edge, blend_low);
    return write(fetch(uv + across * offset));
}

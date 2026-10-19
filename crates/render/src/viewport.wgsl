// Viewport background: a fullscreen triangle with a vertical gradient.
// Model geometry passes will be drawn on top of this.

struct VertexOut {
    @builtin(position) position: vec4<f32>,
    @location(0) v: f32,
};

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> VertexOut {
    // Three vertices that cover the whole clip-space square.
    let uv = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    var out: VertexOut;
    out.position = vec4<f32>(uv * 2.0 - 1.0, 0.0, 1.0);
    out.v = uv.y;
    return out;
}

@fragment
fn fs_main(in: VertexOut) -> @location(0) vec4<f32> {
    let bottom = vec3<f32>(0.62, 0.66, 0.72);
    let top = vec3<f32>(0.93, 0.94, 0.96);
    return vec4<f32>(mix(bottom, top, clamp(in.v, 0.0, 1.0)), 1.0);
}

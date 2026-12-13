// Clone 360 viewport uber-shader.
//
// One module, one set of bindings, several entry points:
//   background  - vertical gradient behind everything
//   mesh        - shaded bodies (opaque, transparent and face-highlight pipelines)
//   line        - screen-space anti-aliased thick lines (edges, curves, highlights, ViewCube)
//   grid        - adaptive ground grid on the sketch plane
//   cube        - ViewCube faces
//   composite   - MSAA resolve output + silhouette outlines, written to the caller's target
//
// Everything is in view space (camera at the origin looking down -Z) so f32 precision is
// independent of where the model sits in the world. Depth is reverse-Z (near = 1, far = 0).

struct Frame {
    proj: mat4x4<f32>,
    inv_proj: mat4x4<f32>,
    // x, y: target size in pixels; z: pixels per logical point; w: 1 if orthographic.
    viewport: vec4<f32>,
    // View-space directions towards each light (xyz) and their intensity (w).
    key_light: vec4<f32>,
    fill_light: vec4<f32>,
    rim_light: vec4<f32>,
    // Sky (xyz) and ground (xyz) ambient colours; w unused.
    sky: vec4<f32>,
    ground: vec4<f32>,
    bg_top: vec4<f32>,
    bg_bottom: vec4<f32>,
    // Grid: view-space pattern origin (xyz) and visibility (w).
    grid_origin: vec4<f32>,
    // View-space unit axes of the grid plane; w = minor spacing (u) / major multiple (v).
    grid_u: vec4<f32>,
    grid_v: vec4<f32>,
    // View-space plane normal (xyz) and fade radius (w).
    grid_normal: vec4<f32>,
    // Minor line colour (rgb) and fade of the minor level (a).
    grid_minor: vec4<f32>,
    grid_major: vec4<f32>,
    // Silhouette colour (rgb) and strength (a).
    silhouette: vec4<f32>,
    // x: perspective near plane, y/z: orthographic near/far, w: line depth bias.
    depth: vec4<f32>,
    // Section plane in view space: normal (xyz, zero when off) and offset (w). Points
    // with dot(normal, p) + w > 0 are cut away.
    section: vec4<f32>,
    // Colour of the cut faces (rgb).
    section_cap: vec4<f32>,
};

// Per-draw data for line draws (bound with a dynamic offset).
struct Body {
    model_view: mat4x4<f32>,
    color: vec4<f32>,
    // x: width in logical points, y: extra depth bias, z: 1 = ignore depth (overlay),
    // w: 1 = model_view already maps to clip space (ViewCube).
    params: vec4<f32>,
    // xy: size in pixels of the viewport this draw renders into; z: 1 = cut by the
    // section plane.
    draw_size: vec4<f32>,
};

@group(0) @binding(0) var<uniform> frame: Frame;
@group(1) @binding(0) var<uniform> body: Body;

// Instance flags. Selection and hover tints of whole bodies are baked into the instance
// colour on the CPU; the flags are kept for future effects.
const FLAG_HIGHLIGHT: u32 = 4u;
const FLAG_MIRRORED: u32 = 8u;
const FLAG_UNCUT: u32 = 16u;

fn is_ortho() -> bool {
    return frame.viewport.w > 0.5;
}

fn section_on() -> bool {
    return dot(frame.section.xyz, frame.section.xyz) > 0.25;
}

fn cut_away(view_pos: vec3<f32>) -> bool {
    // A little slack keeps faces lying on the plane whole instead of speckled.
    let slack = 1e-3 + 1e-4 * length(view_pos);
    return section_on() && dot(frame.section.xyz, view_pos) + frame.section.w > slack;
}

// Whether the eye sits in the cut-away half. Only then can the line of sight to a kept
// fragment have passed through removed material; otherwise a back face in view is the
// inside of an open surface, not a cut.
fn eye_in_cut() -> bool {
    if is_ortho() {
        // The eye is at +Z infinity in view space.
        return frame.section.z > 0.0;
    }
    return frame.section.w > 0.0;
}

// ---------------------------------------------------------------------------------------
// Fullscreen helpers

struct FullscreenOut {
    @builtin(position) position: vec4<f32>,
    @location(0) ndc: vec2<f32>,
};

@vertex
fn vs_fullscreen(@builtin(vertex_index) index: u32) -> FullscreenOut {
    let uv = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    var out: FullscreenOut;
    out.ndc = uv * 2.0 - 1.0;
    out.position = vec4<f32>(out.ndc, 0.0, 1.0);
    return out;
}

@fragment
fn fs_background(in: FullscreenOut) -> @location(0) vec4<f32> {
    let t = clamp(in.ndc.y * 0.5 + 0.5, 0.0, 1.0);
    return vec4<f32>(mix(frame.bg_bottom.rgb, frame.bg_top.rgb, t), 1.0);
}

// ---------------------------------------------------------------------------------------
// Bodies

struct MeshIn {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec4<f32>,
    // Per-instance: model-view matrix columns, normal matrix columns, colour, flags.
    @location(2) mv0: vec4<f32>,
    @location(3) mv1: vec4<f32>,
    @location(4) mv2: vec4<f32>,
    @location(5) mv3: vec4<f32>,
    @location(6) nm0: vec4<f32>,
    @location(7) nm1: vec4<f32>,
    @location(8) nm2: vec4<f32>,
    @location(9) color: vec4<f32>,
    @location(10) flags: vec4<u32>,
};

struct MeshOut {
    @builtin(position) @invariant position: vec4<f32>,
    @location(0) view_pos: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) color: vec4<f32>,
    @location(3) @interpolate(flat) flags: u32,
};

@vertex
fn vs_mesh(in: MeshIn) -> MeshOut {
    let model_view = mat4x4<f32>(in.mv0, in.mv1, in.mv2, in.mv3);
    let normal_matrix = mat3x3<f32>(in.nm0.xyz, in.nm1.xyz, in.nm2.xyz);
    let view_pos = model_view * vec4<f32>(in.position, 1.0);
    var out: MeshOut;
    out.position = frame.proj * view_pos;
    out.view_pos = view_pos.xyz;
    out.normal = normal_matrix * in.normal.xyz;
    out.color = in.color;
    out.flags = in.flags.x;
    return out;
}

fn shade(base: vec3<f32>, n_in: vec3<f32>, view_pos: vec3<f32>, front: bool) -> vec3<f32> {
    var n = normalize(n_in);
    if !front {
        n = -n;
    }
    var v = vec3<f32>(0.0, 0.0, 1.0);
    if !is_ortho() {
        v = normalize(-view_pos);
    }
    // Three-light rig: key from the upper left, fill from the right, rim from behind.
    let key = max(dot(n, frame.key_light.xyz), 0.0) * frame.key_light.w;
    let fill = max(dot(n, frame.fill_light.xyz), 0.0) * frame.fill_light.w;
    let rim = max(dot(n, frame.rim_light.xyz), 0.0) * frame.rim_light.w;
    // Hemispherical ambient keyed to view-space up so the look stays stable when orbiting.
    let ambient = mix(frame.ground.rgb, frame.sky.rgb, n.y * 0.5 + 0.5);
    let h = normalize(frame.key_light.xyz + v);
    let spec = pow(max(dot(n, h), 0.0), 48.0) * 0.12 * frame.key_light.w;
    return base * (ambient + vec3<f32>(key + fill + rim)) + vec3<f32>(spec);
}

@fragment
fn fs_mesh(in: MeshOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    let cut = (in.flags & FLAG_UNCUT) == 0u;
    if cut && cut_away(in.view_pos) {
        discard;
    }
    if (in.flags & FLAG_HIGHLIGHT) != 0u {
        // Face highlight overlay: a translucent tint over the shaded face.
        return in.color;
    }
    // Mirrored instances flip the winding, so the rasteriser's notion of front is inverted.
    let outward = front != ((in.flags & FLAG_MIRRORED) != 0u);
    if cut && section_on() && eye_in_cut() && !outward && in.color.a > 0.999 {
        // The inside of a cut solid: draw it as the section's cap, lit as if it faced
        // the viewer, so the cut reads as one flat colour whatever lies behind it.
        var towards_eye = vec3<f32>(0.0, 0.0, 1.0);
        if !is_ortho() {
            towards_eye = normalize(-in.view_pos);
        }
        let cap = shade(frame.section_cap.rgb, towards_eye, in.view_pos, true);
        return vec4<f32>(cap, 1.0);
    }
    let lit = shade(in.color.rgb, in.normal, in.view_pos, outward);
    return vec4<f32>(lit, in.color.a);
}

// ---------------------------------------------------------------------------------------
// Lines: every segment is an instance drawn as a screen-aligned quad of six vertices.

struct LineIn {
    @location(0) a: vec3<f32>,
    @location(1) b: vec3<f32>,
};

struct LineOut {
    @builtin(position) position: vec4<f32>,
    // Signed distance from the centre line in pixels, and the half width.
    @location(0) across: f32,
    @location(1) @interpolate(flat) half_width: f32,
    @location(2) view_pos: vec3<f32>,
};

fn clip_to_near(p: vec3<f32>, q: vec3<f32>) -> vec3<f32> {
    // Move p towards q until it is in front of the perspective near plane.
    let near = -frame.depth.x * 1.0001;
    if is_ortho() || p.z <= near {
        return p;
    }
    let t = (near - p.z) / (q.z - p.z);
    return mix(p, q, t);
}

@vertex
fn vs_line(in: LineIn, @builtin(vertex_index) vertex: u32) -> LineOut {
    let a = (body.model_view * vec4<f32>(in.a, 1.0)).xyz;
    let b = (body.model_view * vec4<f32>(in.b, 1.0)).xyz;
    var out: LineOut;
    let direct = body.params.w > 0.5;
    let near = -frame.depth.x;
    if !direct && !is_ortho() && a.z > near && b.z > near {
        // Entirely behind the camera: emit a degenerate triangle.
        out.position = vec4<f32>(0.0, 0.0, -1.0, 1.0);
        return out;
    }
    var ca = vec4<f32>(a.xy, 0.5, 1.0);
    var cb = vec4<f32>(b.xy, 0.5, 1.0);
    if !direct {
        ca = frame.proj * vec4<f32>(clip_to_near(a, b), 1.0);
        cb = frame.proj * vec4<f32>(clip_to_near(b, a), 1.0);
    }
    let size = body.draw_size.xy;
    let sa = ca.xy / ca.w * size * 0.5;
    let sb = cb.xy / cb.w * size * 0.5;
    var dir = sb - sa;
    let len = length(dir);
    if len < 1e-4 {
        dir = vec2<f32>(1.0, 0.0);
    } else {
        dir = dir / len;
    }
    let normal = vec2<f32>(-dir.y, dir.x);
    let half_width = 0.5 * body.params.x * frame.viewport.z;
    // One extra pixel each side for anti-aliasing; extend the ends by the half width so
    // consecutive segments of a polyline overlap without gaps.
    let extent = half_width + 1.0;
    // Vertex order of the two triangles: (0, 1, 2), (2, 1, 3) over corners
    // 0 = a-left, 1 = a-right, 2 = b-left, 3 = b-right.
    var corners = array<u32, 6>(0u, 1u, 2u, 2u, 1u, 3u);
    let corner = corners[vertex];
    let at_b = corner >= 2u;
    let side = select(-1.0, 1.0, (corner & 1u) == 0u);
    var clip = select(ca, cb, at_b);
    let along = select(-1.0, 1.0, at_b) * half_width;
    let offset_px = normal * side * extent + dir * along;
    clip = vec4<f32>(clip.xy + offset_px / (size * 0.5) * clip.w, clip.zw);
    // Pull lines slightly towards the viewer so edges win over their own faces.
    let bias = frame.depth.w + body.params.y;
    if is_ortho() {
        clip.z = clip.z + bias * clip.w;
    } else {
        clip.z = clip.z * (1.0 + bias);
    }
    clip.z = min(clip.z, clip.w);
    if body.params.z > 0.5 {
        clip.z = clip.w;
    }
    out.position = clip;
    out.across = side * extent;
    out.half_width = half_width;
    // The cut is tested along the drawn segment, which may have been clipped at the near
    // plane.
    out.view_pos = select(a, b, at_b);
    if !direct {
        out.view_pos = select(clip_to_near(a, b), clip_to_near(b, a), at_b);
    }
    return out;
}

@fragment
fn fs_line(in: LineOut) -> @location(0) vec4<f32> {
    if body.draw_size.z > 0.5 && cut_away(in.view_pos) {
        discard;
    }
    let coverage = clamp(in.half_width + 0.5 - abs(in.across), 0.0, 1.0);
    if coverage <= 0.0 {
        discard;
    }
    return vec4<f32>(body.color.rgb, body.color.a * coverage);
}

// ---------------------------------------------------------------------------------------
// Ground grid: ray-cast every pixel against the grid plane.

struct GridOut {
    @location(0) color: vec4<f32>,
    @builtin(frag_depth) depth: f32,
};

fn grid_lines(coord: vec2<f32>, spacing: f32, width: f32) -> f32 {
    let c = coord / spacing;
    let d = fwidth(c);
    let g = abs(fract(c - 0.5) - 0.5) / max(d, vec2<f32>(1e-6));
    return 1.0 - min(min(g.x, g.y) / width, 1.0);
}

@fragment
fn fs_grid(in: FullscreenOut) -> GridOut {
    // View-space ray through this pixel.
    let p_near = frame.inv_proj * vec4<f32>(in.ndc, 1.0, 1.0);
    let p_mid = frame.inv_proj * vec4<f32>(in.ndc, 0.5, 1.0);
    var origin = p_near.xyz / p_near.w;
    var dir = normalize(p_mid.xyz / p_mid.w - origin);
    if !is_ortho() {
        origin = vec3<f32>(0.0);
    }
    let n = frame.grid_normal.xyz;
    let denom = dot(dir, n);
    let t = dot(frame.grid_origin.xyz - origin, n) / denom;
    if abs(denom) < 1e-6 || t <= 0.0 {
        discard;
    }
    let hit = origin + dir * t;
    let rel = hit - frame.grid_origin.xyz;
    let coord = vec2<f32>(dot(rel, frame.grid_u.xyz), dot(rel, frame.grid_v.xyz));
    let minor_spacing = frame.grid_u.w;
    let major_spacing = minor_spacing * frame.grid_v.w;
    let minor = grid_lines(coord, minor_spacing, 1.0) * frame.grid_minor.a;
    let major = grid_lines(coord, major_spacing, 1.0);
    // Fade out with distance from the view centre and at grazing angles (against moire).
    let centre_hit = frame.grid_origin.xyz;
    let fade_radius = frame.grid_normal.w;
    let dist = length(hit - centre_hit);
    let fade = (1.0 - smoothstep(0.35 * fade_radius, fade_radius, dist))
        * smoothstep(0.02, 0.25, abs(denom));
    let alpha_minor = minor * 0.22;
    let alpha_major = major * 0.45;
    let alpha = max(alpha_minor, alpha_major) * fade * frame.grid_origin.w;
    if alpha <= 0.002 {
        discard;
    }
    let color = select(frame.grid_minor.rgb, frame.grid_major.rgb, alpha_major >= alpha_minor);
    let clip = frame.proj * vec4<f32>(hit, 1.0);
    var out: GridOut;
    out.color = vec4<f32>(color, alpha);
    out.depth = clamp(clip.z / clip.w, 0.0, 1.0);
    return out;
}

// ---------------------------------------------------------------------------------------
// ViewCube faces. The cube has its own projection, so positions arrive in clip space.

struct CubeIn {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) color: vec4<f32>,
};

struct CubeOut {
    @builtin(position) position: vec4<f32>,
    @location(0) normal: vec3<f32>,
    @location(1) color: vec4<f32>,
};

@vertex
fn vs_cube(in: CubeIn) -> CubeOut {
    var out: CubeOut;
    let p = body.model_view * vec4<f32>(in.position, 1.0);
    out.position = vec4<f32>(p.xy, 0.5, 1.0);
    out.normal = (body.model_view * vec4<f32>(in.normal, 0.0)).xyz;
    out.color = in.color;
    return out;
}

@fragment
fn fs_cube(in: CubeOut) -> @location(0) vec4<f32> {
    let n = normalize(in.normal);
    let light = 0.62 + 0.38 * max(dot(n, normalize(vec3<f32>(-0.3, 0.5, 1.0))), 0.0);
    return vec4<f32>(in.color.rgb * light, in.color.a);
}

// ---------------------------------------------------------------------------------------
// Composite: copy the resolved image to the output and draw silhouettes where the depth
// buffer jumps.

@group(0) @binding(1) var resolved: texture_2d<f32>;
@group(0) @binding(2) var depth_ms: texture_depth_multisampled_2d;

// Set when the output format is not sRGB, so the shader must encode itself.
override ENCODE_SRGB: bool = false;

fn linear_depth(d: f32) -> f32 {
    if d <= 0.0 {
        return 1e30;
    }
    if is_ortho() {
        // Reverse-Z orthographic: d = 1 at near, 0 at far.
        return mix(frame.depth.z, frame.depth.y, d);
    }
    // Reverse-Z infinite perspective: d = near / distance.
    return frame.depth.x / d;
}

fn depth_at(p: vec2<i32>) -> f32 {
    let size = vec2<i32>(textureDimensions(depth_ms));
    let q = clamp(p, vec2<i32>(0), size - 1);
    return linear_depth(textureLoad(depth_ms, q, 0));
}

fn encode_srgb(c: vec3<f32>) -> vec3<f32> {
    let lo = c * 12.92;
    let hi = 1.055 * pow(c, vec3<f32>(1.0 / 2.4)) - 0.055;
    return select(hi, lo, c <= vec3<f32>(0.0031308));
}

fn resolved_pixel(ndc: vec2<f32>) -> vec2<i32> {
    let size = vec2<f32>(textureDimensions(resolved));
    let uv = vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
    return vec2<i32>(clamp(uv * size, vec2<f32>(0.0), size - 1.0));
}

fn output(color: vec3<f32>) -> vec4<f32> {
    if ENCODE_SRGB {
        return vec4<f32>(encode_srgb(color), 1.0);
    }
    return vec4<f32>(color, 1.0);
}

// Composite without silhouettes, for backends that cannot read depth textures (OpenGL).
@fragment
fn fs_composite_flat(in: FullscreenOut) -> @location(0) vec4<f32> {
    return output(textureLoad(resolved, resolved_pixel(in.ndc), 0).rgb);
}

@fragment
fn fs_composite(in: FullscreenOut) -> @location(0) vec4<f32> {
    let p = resolved_pixel(in.ndc);
    var color = textureLoad(resolved, p, 0).rgb;
    if frame.silhouette.a > 0.0 {
        let d = depth_at(p);
        // Depth jump that counts as a silhouette: relative in perspective, a fraction of
        // the depth range in orthographic.
        var threshold = d * 0.04;
        if is_ortho() {
            threshold = (frame.depth.z - frame.depth.y) * 0.005;
        }
        var edge = 0.0;
        let offsets = array<vec2<i32>, 4>(
            vec2<i32>(1, 0), vec2<i32>(-1, 0), vec2<i32>(0, 1), vec2<i32>(0, -1));
        for (var i = 0u; i < 4u; i = i + 1u) {
            let dn = depth_at(p + offsets[i]);
            // Only the nearer side of a jump draws the line, keeping it one pixel wide.
            if dn - d > threshold {
                edge = 1.0;
            }
        }
        if d >= 1e29 {
            edge = 0.0;
        }
        color = mix(color, frame.silhouette.rgb, edge * frame.silhouette.a);
    }
    return output(color);
}

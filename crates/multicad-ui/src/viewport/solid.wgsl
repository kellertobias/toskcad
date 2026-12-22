struct Camera {
    focus: vec4<f32>, right: vec4<f32>, up: vec4<f32>, forward: vec4<f32>,
    viewport: vec4<f32>, clip: vec4<f32>, section: vec4<f32>,
}
@group(0) @binding(0) var<uniform> camera: Camera;
@group(1) @binding(0) var contours: texture_2d<f32>;
fn contour_color(index: u32) -> vec4<f32> {
    let width = textureDimensions(contours).x;
    return textureLoad(contours, vec2<i32>(i32(index % width), i32(index / width)), 0);
}
struct Vertex {
    @location(0) position: vec3<f32>, @location(1) face: u32,
    @location(2) row0: vec4<f32>, @location(3) row1: vec4<f32>, @location(4) row2: vec4<f32>,
    @location(7) material: vec4<f32>,
    @location(5) color: vec4<f32>, @location(6) selection: vec4<u32>,
}
struct Fragment {
    @builtin(position) position: vec4<f32>, @location(0) world: vec3<f32>,
    @location(1) color: vec4<f32>,
    @location(2) @interpolate(flat) emphasis: u32,
    @location(3) stock_mm: vec3<f32>, @location(4) @interpolate(flat) stock_code: u32,
}
// egui shares a depth attachment across panes. Clear just this viewport
// to the farthest reversed depth without touching its background color.
@vertex fn depth_reset_vertex(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let p = array<vec2<f32>, 3>(vec2(-1.0, -1.0), vec2(3.0, -1.0), vec2(-1.0, 3.0));
    return vec4(p[i], 0.0, 1.0);
}
@fragment fn depth_reset_fragment() -> @location(0) vec4<f32> {
    return vec4(0.0);
}
fn project(world: vec3<f32>, bias_edge: bool) -> vec4<f32> {
    let relative = world - camera.focus.xyz;
    let x = dot(relative, camera.right.xyz) * camera.viewport.z * 2.0 / camera.viewport.x;
    let y = dot(relative, camera.up.xyz) * camera.viewport.z * 2.0 / camera.viewport.y;
    let z = camera.viewport.w - dot(relative, camera.forward.xyz);
    // Give a coincident edge a small camera-space allowance. A fixed offset
    // after projection can pull edges through distant surfaces in perspective.
    let edge = bias_edge && z > camera.clip.x;
    let test_z = select(z, max(camera.clip.x, z - 0.05), edge);
    if camera.clip.z > 0.5 {
        // After division by w this is near / test_z. Depth32Float retains
        // relative precision even when the eye is inside a very large model.
        let w = z / camera.viewport.w;
        var depth = camera.clip.x / camera.viewport.w;
        if edge { depth *= z / test_z; }
        return vec4(x, y, depth, w);
    }
    let depth = (camera.clip.y - test_z) / (camera.clip.y - camera.clip.x);
    return vec4(x, y, depth, 1.0);
}
fn solid_vertex(v: Vertex, stock: vec4<f32>) -> Fragment {
    let local = vec4(v.position, 1.0);
    let world = vec3(dot(v.row0, local), dot(v.row1, local), dot(v.row2, local));
    var out: Fragment;
    out.position = project(world, v.face >= 0x10000000u);
    out.world = world;
    out.color = select(v.color, v.material, v.material.a >= 0.0);
    out.emphasis = 0u;
    out.stock_mm = stock.xyz;
    out.stock_code = u32(stock.w);
    // CAD-409: an instance alpha below one marks a faded context body.
    if v.color.a < 0.99 {out.color = vec4(mix(out.color.rgb, vec3(0.86,0.88,0.9), 0.62), 1.0);out.emphasis=4u;}
    if v.selection.y == 1u || v.selection.x == v.face {out.color = vec4(0.95,0.65,0.18,1.0);out.emphasis=1u;}
    if v.selection.z == v.face {out.color=vec4(0.2,0.6,0.95,1.0);out.emphasis=2u;}
    if v.selection.y == 2u {out.color = v.color; out.emphasis = 5u;}
    // View-only cap and hatch colors remain readable on selected bodies.
    if v.face >= 100000u && v.face < 0x10000000u {out.color=v.material; out.emphasis=0u;}
    if v.selection.w == 1u && v.selection.x != v.face {out.emphasis=3u;}
    if v.selection.y == 3u {out.color = v.color; out.emphasis = 6u;}
    if v.selection.y == 4u {
        // Interpolate the span coordinate across faces, including large flat
        // panels triangulated with vertices only at the four corners.
        let t = (world[u32(v.color.z)] - v.color.x) / (v.color.y - v.color.x);
        out.emphasis = 7u;
        out.stock_mm = vec3(t, f32(v.selection.z - 1u), 0.0);
        out.stock_code = v.selection.x;
    }
    return out;
}
@vertex fn vertex(v: Vertex) -> Fragment {
    return solid_vertex(v, vec4(0.0));
}
@vertex fn stock_vertex(v: Vertex, @location(8) stock: vec4<f32>) -> Fragment {
    return solid_vertex(v, stock);
}
struct AxisFragment {
    @builtin(position) position: vec4<f32>,
    @location(0) color: vec3<f32>,
}
@vertex fn axis_vertex(@location(0) position: vec3<f32>, @location(1) color: vec3<f32>) -> AxisFragment {
    return AxisFragment(project(position, false), color);
}
@fragment fn axis_fragment(v: AxisFragment) -> @location(0) vec4<f32> {
    return vec4(v.color, 1.0);
}
@fragment fn line_fragment(v:Fragment)->@location(0) vec4<f32> {
    if dot(camera.section.xyz, v.world) < camera.section.w { discard; }
    if v.emphasis==3u { discard; }
    if v.emphasis==1u {return vec4(0.95,0.65,0.18,1.0);}
    if v.emphasis==2u {return vec4(0.2,0.6,0.95,1.0); }
    if v.emphasis==5u {return v.color;}
    if camera.clip.w>0.5 {return vec4(0.53,0.66,0.79,1.0);}
    if v.emphasis==4u {return vec4(0.55,0.6,0.66,1.0);}
    return vec4(0.07,0.1,0.15,1.0);
}
@fragment fn highlight_fragment(v: Fragment) -> @location(0) vec4<f32> {
    if dot(camera.section.xyz, v.world) < camera.section.w { discard; }
    if v.emphasis != 1u && v.emphasis != 2u { discard; }
    return v.color;
}
@fragment fn fragment(v: Fragment) -> @location(0) vec4<f32> {
    let normal = normalize(cross(dpdx(v.world),dpdy(v.world)));
    let stock_dx = dpdx(v.stock_mm);
    let stock_dy = dpdy(v.stock_mm);
    if dot(camera.section.xyz, v.world) < camera.section.w { discard; }
    if v.emphasis==3u { discard; }
    if v.emphasis==6u {return v.color;}
    if v.emphasis==7u {
        let x = clamp(v.stock_mm.x, 0.0, 1.0) * round(v.stock_mm.y);
        // Interpolate the scalar first. Even a very narrow manual range
        // must clip at its actual positions between adjacent samples.
        let a = contour_color(v.stock_code + 5u + u32(floor(x))).x;
        let b = contour_color(v.stock_code + 5u + u32(ceil(x))).x;
        let t = clamp(mix(a, b, fract(x)), 0.0, 1.0) * 4.0;
        return mix(contour_color(v.stock_code + u32(floor(t))),
                   contour_color(v.stock_code + u32(ceil(t))), fract(t));
    }
    var light = 0.28 + 0.72 * abs(dot(normal,normalize(vec3(0.4,0.6,1.0))));
    var color = v.color.rgb;
    if v.emphasis == 0u && (v.stock_code & 7u) != 0u {
        let stock_normal = abs(normalize(cross(stock_dx, stock_dy)));
        let footprint = max(length(stock_dx), length(stock_dy));
        color = stock_color(v.stock_code, v.stock_mm, stock_normal, footprint, color);
        if osb_cut_edge(v.stock_code, stock_normal) {
            // Pale cut strands scatter more light than the pressed face.
            light = max(light, 0.72);
        }
    }
    return vec4(color * light,1.0);
}

struct ReferenceVertex {
    @builtin(position) position: vec4<f32>,
    @location(0) uv_opacity: vec3<f32>,
}
@group(1) @binding(1) var reference_image: texture_2d<f32>;
@group(1) @binding(2) var reference_sampler: sampler;

@vertex fn reference_vs(@location(0) world: vec3<f32>, @location(1) uv_opacity: vec3<f32>) -> ReferenceVertex {
    return ReferenceVertex(project(world, false), uv_opacity);
}
@fragment fn reference_fs(in: ReferenceVertex) -> @location(0) vec4<f32> {
    let c = textureSample(reference_image, reference_sampler, in.uv_opacity.xy);
    return vec4(c.rgb, c.a * in.uv_opacity.z);
}

@group(0) @binding(0) var scene: texture_2d<f32>;
@group(0) @binding(1) var linear_sampler: sampler;
struct Vertex {
    @builtin(position) position: vec4f,
    @location(0) uv: vec2f,
}
@vertex fn vertex(@builtin(vertex_index) i: u32) -> Vertex {
    let uv = vec2f(f32((i << 1u) & 2u), f32(i & 2u));
    return Vertex(vec4f(uv * vec2f(2., -2.) + vec2f(-1., 1.), 0., 1.), uv);
}
@fragment fn fragment(in: Vertex) -> @location(0) vec4f {
    // Five-tap binomial filter on both axes with bilinear paired samples.
    let d = vec2f(1.2) / vec2f(textureDimensions(scene));
    let offset = array<f32,3>(-1., 0., 1.);
    let weights = array<f32,3>(5./16., 6./16., 5./16.);
    var sum = vec3f(0.);
    for (var y = 0; y < 3; y++) {
        for (var x = 0; x < 3; x++) {
            let at = in.uv + d * vec2f(offset[x], offset[y]);
            sum += weights[x] * weights[y] * textureSampleLevel(scene, linear_sampler, at, 0.).rgb;
        }
    }
    return vec4f(sum, 0.94);
}

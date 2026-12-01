@group(0) @binding(0) var wallpaper: texture_2d<f32>;
@group(0) @binding(1) var linear_sampler: sampler;
@group(0) @binding(2) var<uniform> uv_transform: vec4<f32>;

struct Vertex {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> Vertex {
    // The oversized triangle covers the viewport. UV (0, 0) is the top left.
    let uv = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    var vertex: Vertex;
    vertex.position = vec4<f32>(uv * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0), 0.0, 1.0);
    let center = vec2<f32>(0.5);
    vertex.uv = (uv - center) * uv_transform.xy + uv_transform.zw;
    return vertex;
}

@fragment
fn fs_main(vertex: Vertex) -> @location(0) vec4<f32> {
    let pixel = textureSample(wallpaper, linear_sampler, vertex.uv);
    // Transparent source pixels reveal a black desktop backing.
    return vec4<f32>(pixel.rgb * pixel.a, 1.0);
}

struct Screen {
    size: vec2f,
    // Physical pixels per logical pixel.
    density: f32,
    srgb: f32,
}

@group(0) @binding(0) var<uniform> screen: Screen;
@group(0) @binding(1) var atlas: texture_2d<f32>;
@group(0) @binding(2) var atlas_sampler: sampler;

struct Varying {
    @builtin(position) position: vec4f,
    @location(0) uv: vec2f,
    @location(1) color: vec4f,
    @location(2) edge: vec2f,
}

@vertex
fn vertex(
    @location(0) position: vec2f,
    @location(1) uv: vec2f,
    @location(2) color: vec4f,
    @location(3) edge: vec2f,
) -> Varying {
    let rgb = select(color.rgb, pow(color.rgb, vec3f(2.2)), screen.srgb > 0.0);
    var out: Varying;
    out.position = vec4f(position / screen.size * vec2f(2.0, -2.0) + vec2f(-1.0, 1.0), 0.0, 1.0);
    out.uv = uv;
    out.color = vec4f(rgb * color.a, color.a);
    out.edge = edge * screen.density;
    return out;
}

@fragment
fn fragment(in: Varying) -> @location(0) vec4f {
    let distance = (textureSample(atlas, atlas_sampler, in.uv).r - 0.5) * in.edge.x + in.edge.y;
    return in.color * clamp(distance + 0.5, 0.0, 1.0);
}

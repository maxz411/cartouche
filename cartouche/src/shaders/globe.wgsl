// The body of the globe: the ground colour wherever the view meets the sphere, under the tiles.
struct Globe {
    // Clip space to world pixels around the middle of the view.
    inverse: mat4x4f,
    color: vec4f,
    // The globe's radius in pixels; whether the target stores colours as sRGB.
    params: vec4f,
}

@group(0) @binding(0) var<uniform> globe: Globe;

struct Varying {
    @builtin(position) position: vec4f,
    @location(0) clip: vec2f,
}

@vertex
fn vertex(@builtin(vertex_index) index: u32) -> Varying {
    let corner = vec2f(f32(index & 1u), f32(index >> 1u)) * 4.0 - 1.0;
    var out: Varying;
    out.position = vec4f(corner, 1.0, 1.0);
    out.clip = corner;
    return out;
}

@fragment
fn fragment(in: Varying) -> @location(0) vec4f {
    let near = globe.inverse * vec4f(in.clip, 0.0, 1.0);
    let far = globe.inverse * vec4f(in.clip, 1.0, 1.0);
    let start = near.xyz / near.w;
    let direction = normalize(far.xyz / far.w - start);
    let radius = globe.params.x;
    let middle = vec3f(0.0, 0.0, -radius) - start;
    // How far the ray passes inside the sphere's edge, which near the edge is about how many
    // pixels inside it shows.
    let inside = radius - length(middle - direction * dot(middle, direction));
    let alpha = clamp(inside + 0.5, 0.0, 1.0);
    let rgb = select(globe.color.rgb, pow(globe.color.rgb, vec3f(2.2)), globe.params.y > 0.0);
    return vec4f(rgb, 1.0) * alpha;
}

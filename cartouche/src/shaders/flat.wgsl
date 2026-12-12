struct Tile {
    // Tile pixels to clip space on the flat map.
    matrix: mat4x4f,
    // World pixels around the middle of the view to clip space, for the globe.
    round: mat4x4f,
    // The part of the tile to draw: left, top, right, bottom in tile pixels.
    clip: vec4f,
    // Camera zoom minus tile zoom; tile pixels per screen pixel; tile pixels per metre; whether
    // the target stores colours as sRGB.
    params: vec4f,
    // The tile's corner in mercator coordinates, x from the middle of the view; mercator units
    // per tile pixel; how flat the map is, from 0 for a globe to 1.
    place: vec4f,
    // Sine and cosine of the latitude in the middle of the view; the globe's radius in pixels.
    globe: vec4f,
    // The camera, in world pixels around the middle of the view.
    eye: vec4f,
}

@group(0) @binding(0) var<uniform> tile: Tile;

struct Varying {
    @builtin(position) position: vec4f,
    @location(0) local: vec2f,
    @location(1) color: vec4f,
    // Negative round the back of the globe.
    @location(2) facing: f32,
}

const PI = 3.14159265358979;

fn encode(color: vec4f) -> vec4f {
    let rgb = select(color.rgb, pow(color.rgb, vec3f(2.2)), tile.params.w > 0.0);
    return vec4f(rgb * color.a, color.a);
}

// Sine and cosine of the latitude of a point in tile pixels.
fn latitude(local: vec2f) -> vec2f {
    let e = exp(PI * (1.0 - 2.0 * (tile.place.y + local.y * tile.place.z)));
    return vec2f(e * e - 1.0, 2.0 * e) / (e * e + 1.0);
}

// A point in tile pixels, `up` pixels above the ground, to clip space. Sets `facing`.
fn place(local: vec2f, up: f32, out: ptr<function, Varying>) {
    let flat = tile.matrix * vec4f(local, up, 1.0);
    (*out).local = local;
    (*out).facing = 1.0;
    (*out).position = flat;
    if tile.place.w < 1.0 {
        let lat = latitude(local);
        let lon = (tile.place.x + local.x * tile.place.z) * 2.0 * PI;
        let n = vec3f(lat.y * sin(lon), lat.x, lat.y * cos(lon));
        // Turn the globe so that the middle of the view faces the camera.
        let normal = vec3f(
            n.x,
            n.y * tile.globe.y - n.z * tile.globe.x,
            n.y * tile.globe.x + n.z * tile.globe.y,
        );
        let scale = 1.0 / (tile.params.y * tile.globe.y) * lat.y;
        let position = normal * (tile.globe.z + up * scale) - vec3f(0.0, 0.0, tile.globe.z);
        (*out).facing = dot(normal, tile.eye.xyz - position);
        (*out).position = mix(tile.round * vec4f(position, 1.0), flat, tile.place.w);
    }
}

@vertex
fn vertex(
    @location(0) position: vec2f,
    @location(1) normal: vec2f,
    @location(2) width: vec2f,
    @location(3) color: vec4f,
) -> Varying {
    var local = position;
    var tint = color;
    if width.x > 0.0 {
        let pixels = width.x * pow(width.y / width.x, tile.params.x);
        // A line thinner than a pixel is drawn a pixel wide and fainter.
        tint.a *= min(pixels, 1.0);
        // Mercator stretches the map towards the poles; on the globe a line keeps its width.
        let stretch = mix(tile.globe.y / latitude(position).y, 1.0, tile.place.w);
        local += normal * max(pixels, 1.0) * 0.5 * tile.params.y * stretch;
    }
    var out: Varying;
    place(local, 0.0, &out);
    out.color = encode(tint);
    return out;
}

@fragment
fn fragment(in: Varying) -> @location(0) vec4f {
    // On the globe neighbouring tiles bend a little differently, so each runs a hair past its edge.
    let spare = select(0.0, 0.75 * tile.params.y, tile.place.w < 1.0);
    if any(in.local < tile.clip.xy - spare) || any(in.local >= tile.clip.zw + spare) || in.facing < 0.0 {
        discard;
    }
    return in.color;
}

@vertex
fn solid_vertex(
    @location(0) position: vec3f,
    @location(1) normal: vec3f,
    @location(2) color: vec4f,
) -> Varying {
    let light = normalize(vec3f(-0.45, -0.6, 0.7));
    let lit = 0.82 + 0.18 * clamp(dot(normal, light) / light.z, 0.0, 1.0);
    var out: Varying;
    place(position.xy, position.z * tile.params.z, &out);
    out.color = encode(vec4f(color.rgb * lit, color.a));
    return out;
}

//! Web-mercator tiles and coordinates.

/// The side of a tile in pixels when the camera's zoom equals the tile's.
pub const TILE: f32 = 512.0;

/// A tile of the web-mercator pyramid. `x` runs past `0..2^z` for the copies of the world drawn
/// beside the first.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct TileId {
    pub z: u8,
    pub x: i32,
    pub y: i32,
}

impl TileId {
    /// The same tile in the first copy of the world, which is the one a source serves.
    pub fn wrapped(self) -> TileId {
        TileId {
            x: self.x.rem_euclid(1 << self.z),
            ..self
        }
    }

    pub fn parent(self) -> Option<TileId> {
        (self.z > 0).then(|| TileId {
            z: self.z - 1,
            x: self.x >> 1,
            y: self.y >> 1,
        })
    }

    pub fn children(self) -> [TileId; 4] {
        [(0, 0), (1, 0), (0, 1), (1, 1)].map(|(dx, dy)| TileId {
            z: self.z + 1,
            x: self.x * 2 + dx,
            y: self.y * 2 + dy,
        })
    }
}

/// Longitude and latitude in degrees to mercator coordinates, where the world is the unit square
/// with north at `y = 0`.
pub fn mercator(lon: f64, lat: f64) -> [f64; 2] {
    let lat = lat.clamp(-85.051129, 85.051129).to_radians();
    [
        lon / 360.0 + 0.5,
        0.5 - (lat.tan() + 1.0 / lat.cos()).ln() / std::f64::consts::TAU,
    ]
}

/// Mercator coordinates to longitude and latitude in degrees.
pub fn lon_lat(mercator: [f64; 2]) -> [f64; 2] {
    let y = std::f64::consts::PI * (1.0 - 2.0 * mercator[1]);
    [(mercator[0] - 0.5) * 360.0, y.sinh().atan().to_degrees()]
}

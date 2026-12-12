//! Tools for drawing by hand: lines that waver and areas shaded with strokes. Both carry on across
//! tile edges without a seam.

use crate::geo::{TILE, TileId};
use crate::style::Point;

pub struct Sketch {
    tile: TileId,
    seed: u32,
}

fn hash(x: i64, y: i64, seed: u32) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x9E37_79B1)
        ^ (y as u32).wrapping_mul(0x85EB_CA77)
        ^ seed.wrapping_mul(0xC2B2_AE3D);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2C1B_3C6D);
    h ^= h >> 12;
    h = h.wrapping_mul(0x297A_2D39);
    h ^= h >> 15;
    h as f32 / u32::MAX as f32 * 2.0 - 1.0
}

impl Sketch {
    /// Lines drawn with different seeds waver differently; draw one twice for a pencil gone over.
    pub fn new(tile: TileId, seed: u32) -> Sketch {
        Sketch { tile, seed }
    }

    /// Smooth noise in `-1..1` over the whole map, in cells `512 / cells` pixels wide.
    fn noise(&self, p: Point, cells: f32, seed: u32) -> f32 {
        let (x, y) = (p[0] / TILE * cells, p[1] / TILE * cells);
        let (ix, iy) = (x.floor(), y.floor());
        let (fx, fy) = (x - ix, y - iy);
        let (sx, sy) = (fx * fx * (3.0 - 2.0 * fx), fy * fy * (3.0 - 2.0 * fy));
        let corner = |dx: i64, dy: i64| {
            hash(
                i64::from(self.tile.x) * cells as i64 + ix as i64 + dx,
                i64::from(self.tile.y) * cells as i64 + iy as i64 + dy,
                seed,
            )
        };
        let top = corner(0, 0) + (corner(1, 0) - corner(0, 0)) * sx;
        let bottom = corner(0, 1) + (corner(1, 1) - corner(0, 1)) * sx;
        top + (bottom - top) * sy
    }

    /// The line pushed about by up to `amplitude` pixels, in waves about `wavelength` pixels long.
    /// Long straight runs get points added so that they waver too.
    pub fn wobble(&self, line: &[Point], amplitude: f32, wavelength: f32) -> Vec<Point> {
        let cells = (TILE / wavelength.max(1.0)).round().max(1.0);
        let step = TILE / cells / 3.0;
        let seed = self.seed.wrapping_mul(2);
        let shift = |p: Point| {
            [
                p[0] + amplitude * self.noise(p, cells, seed),
                p[1] + amplitude * self.noise(p, cells, seed + 1),
            ]
        };
        let mut out = Vec::with_capacity(line.len());
        for pair in line.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            let pieces = ((b[0] - a[0]).hypot(b[1] - a[1]) / step).ceil().max(1.0);
            for i in 0..pieces as usize {
                let t = i as f32 / pieces;
                out.push(shift([a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]));
            }
        }
        out.extend(line.last().map(|&p| shift(p)));
        out
    }

    /// As `wobble`, for a ring: the result ends where it starts.
    pub fn wobble_ring(&self, ring: &[Point], amplitude: f32, wavelength: f32) -> Vec<Point> {
        let mut closed = ring.to_vec();
        closed.extend(ring.first());
        self.wobble(&closed, amplitude, wavelength)
    }

    /// Diagonal strokes filling the area inside `rings`, about `spacing` pixels apart, leaning one
    /// way or the other.
    pub fn hatch(&self, rings: &[Vec<Point>], spacing: f32, rising: bool) -> Vec<Vec<Point>> {
        // A spacing that divides the tile lines the strokes up with the next tile's.
        let spacing = TILE / (TILE / spacing.max(1.0)).round().max(1.0);
        let turn = |p: Point| {
            if rising {
                [p[0] - p[1], p[0] + p[1]]
            } else {
                [p[0] + p[1], p[0] - p[1]]
            }
        };
        // Where each stroke crosses the outline: the stroke's number and how far along it.
        let mut crossings: Vec<(i32, f32)> = Vec::new();
        for ring in rings.iter().filter(|ring| ring.len() >= 3) {
            for (i, &a) in ring.iter().enumerate() {
                let (a, b) = (turn(a), turn(ring[(i + 1) % ring.len()]));
                let (low, high) = (a[0].min(b[0]), a[0].max(b[0]));
                for n in (low / spacing).ceil() as i32..=(high / spacing).floor() as i32 {
                    let c = n as f32 * spacing;
                    if (a[0] < c) != (b[0] < c) {
                        crossings.push((n, a[1] + (b[1] - a[1]) * (c - a[0]) / (b[0] - a[0])));
                    }
                }
            }
        }
        crossings.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
        let back = |u: f32, v: f32| {
            if rising {
                [(u + v) / 2.0, (v - u) / 2.0]
            } else {
                [(u + v) / 2.0, (u - v) / 2.0]
            }
        };
        crossings
            .chunk_by(|a, b| a.0 == b.0)
            .flat_map(|stroke| stroke.as_chunks::<2>().0)
            .map(|pair| {
                let u = pair[0].0 as f32 * spacing;
                vec![back(u, pair[0].1), back(u, pair[1].1)]
            })
            .collect()
    }
}

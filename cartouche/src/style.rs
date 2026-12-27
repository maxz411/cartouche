//! What a style is told about the map and what it can ask to be drawn.

use crate::geo::TileId;
use crate::mvt::{Layer, RawFeature};
use crate::pen::Pen;

/// A position in tile pixels: `0..512` across the tile, one screen pixel each when the camera's
/// zoom equals the tile's. Geometry runs a little past the tile's edges.
pub type Point = [f32; 2];

/// A colour as red, green, blue and alpha bytes, alpha not multiplied in.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Color(pub [u8; 4]);

impl Color {
    pub const TRANSPARENT: Color = Color([0; 4]);

    /// An opaque colour from `0xRRGGBB`.
    pub const fn hex(rgb: u32) -> Color {
        Color([(rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8, 255])
    }

    /// The same colour with its alpha multiplied by `alpha`.
    pub fn alpha(self, alpha: f32) -> Color {
        let [r, g, b, a] = self.0;
        Color([
            r,
            g,
            b,
            (f32::from(a) * alpha.clamp(0.0, 1.0)).round() as u8,
        ])
    }

    /// Reads `#rgb`, `#rrggbb` or `#rrggbbaa`.
    pub fn parse(text: &str) -> Option<Color> {
        let digits = text.strip_prefix('#')?;
        let value = u32::from_str_radix(digits, 16).ok()?;
        match digits.len() {
            3 => {
                let wide = |shift: u32| ((value >> shift) & 0xf) * 0x11;
                Some(Color::hex(wide(8) << 16 | wide(4) << 8 | wide(0)))
            }
            6 => Some(Color::hex(value)),
            8 => Some(Color::hex(value >> 8).alpha((value & 0xff) as f32 / 255.0)),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Point,
    Line,
    Polygon,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Value {
    Text(String),
    Number(f64),
    Bool(bool),
}

/// One thing in a tile: a road, a lake, a town's name.
pub struct Feature<'a> {
    /// The source layer it comes from, such as `water` or `transportation`.
    pub layer: &'a str,
    pub kind: Kind,
    /// Points in one part; otherwise one part per line or polygon ring. Holes wind the other way
    /// from the rings they cut.
    pub geometry: &'a [Vec<Point>],
    pub tile: TileId,
    pub(crate) tags: Tags<'a>,
}

#[derive(Clone, Copy)]
pub(crate) enum Tags<'a> {
    /// Indices into the keys and values of the tile's layer.
    Source(&'a Layer, &'a RawFeature),
    Own(&'a [(String, Value)]),
}

impl<'a> Feature<'a> {
    /// The zoom of the tile, which is the zoom the feature is styled for. The camera shows it from
    /// this zoom until the next, and further where the source has no deeper tiles.
    pub fn zoom(&self) -> f32 {
        f32::from(self.tile.z)
    }

    /// Whether it is one of the host's own, from `Map::set_layer`, rather than the source's.
    pub fn is_own(&self) -> bool {
        matches!(self.tags, Tags::Own(_))
    }

    pub fn tags(&self) -> impl Iterator<Item = (&'a str, &'a Value)> {
        let (source, own) = match self.tags {
            Tags::Source(layer, raw) => (Some((layer, raw)), None),
            Tags::Own(tags) => (None, Some(tags)),
        };
        let source = source.into_iter().flat_map(|(layer, raw)| {
            raw.tags.iter().filter_map(move |&[key, value]| {
                Some((
                    layer.keys.get(key as usize)?.as_str(),
                    layer.values.get(value as usize)?,
                ))
            })
        });
        let own = own
            .into_iter()
            .flatten()
            .map(|(key, value)| (key.as_str(), value));
        source.chain(own)
    }

    pub fn get(&self, key: &str) -> Option<&'a Value> {
        self.tags().find(|(k, _)| *k == key).map(|(_, value)| value)
    }

    /// A text tag, or `""` without one.
    pub fn text(&self, key: &str) -> &'a str {
        match self.get(key) {
            Some(Value::Text(text)) => text,
            _ => "",
        }
    }

    pub fn number(&self, key: &str) -> Option<f64> {
        match self.get(key) {
            Some(Value::Number(number)) => Some(*number),
            _ => None,
        }
    }
}

/// How a line is drawn.
#[derive(Clone, Copy, Debug)]
pub struct Stroke {
    pub color: Color,
    /// Width in screen pixels at the tile's zoom and at the next. Between and beyond them the
    /// width follows the same exponential curve, so it never jumps.
    pub width: [f32; 2],
    /// Round joins and ends, rather than mitred joins and flat ends.
    pub round: bool,
}

impl Stroke {
    /// A stroke whose width at each zoom is `width(zoom)`.
    pub fn new(color: Color, zoom: f32, width: impl Fn(f32) -> f32) -> Stroke {
        Stroke {
            color,
            width: [width(zoom), width(zoom + 1.0)],
            round: true,
        }
    }
}

/// A piece of text on the map. Labels never overlap: those with a lower `rank` are placed first.
#[derive(Clone, Copy, Debug)]
pub struct Label<'a> {
    pub text: &'a str,
    /// Height of the type in screen pixels.
    pub size: f32,
    pub color: Color,
    /// An outline that keeps the text legible over the map; transparent for none.
    pub halo: Color,
    pub halo_width: f32,
    pub rank: u32,
    /// Extra space between letters, in ems.
    pub spacing: f32,
    /// The longest a line may run before it wraps at a space, in ems; zero never wraps.
    pub wrap: f32,
    /// The label is hidden while the camera's zoom is under this.
    pub min_zoom: f32,
    /// How far the text sits from its point, in screen pixels right and down.
    pub offset: [f32; 2],
}

impl<'a> Label<'a> {
    pub fn new(text: &'a str, size: f32, color: Color) -> Label<'a> {
        Label {
            text,
            size,
            color,
            halo: Color::TRANSPARENT,
            halo_width: 1.5,
            rank: 0,
            spacing: 0.0,
            wrap: 9.0,
            min_zoom: 0.0,
            offset: [0.0; 2],
        }
    }
}

/// Decides how the map looks. `draw` is called once for every feature of every tile and draws it
/// with the pen however it likes: as it came, moved, redrawn as something else, or not at all.
pub trait Style: Send + Sync {
    /// The colour of the ground, behind everything.
    fn background(&self) -> Color;

    /// Request Mapzen elevation tiles for metric contours at zooms 8 through 14.
    fn contours(&self) -> bool {
        false
    }

    /// The colour around the globe.
    fn space(&self) -> Color {
        self.background()
    }

    fn draw(&self, feature: &Feature, pen: &mut Pen);
}

/// A value that grows from stop to stop along `(zoom, value)` pairs, exponentially in between so
/// that it scales with the map, and holds the first and last values outside them.
pub fn ramp(zoom: f32, stops: &[(f32, f32)]) -> f32 {
    let Some(&(first_zoom, first)) = stops.first() else {
        return 0.0;
    };
    if zoom <= first_zoom {
        return first;
    }
    for pair in stops.windows(2) {
        let ((z0, v0), (z1, v1)) = (pair[0], pair[1]);
        if zoom <= z1 {
            let t = (zoom - z0) / (z1 - z0);
            return if v0 > 0.0 && v1 > 0.0 {
                v0 * (v1 / v0).powf(t)
            } else {
                v0 + (v1 - v0) * t
            };
        }
    }
    stops[stops.len() - 1].1
}

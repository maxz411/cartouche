//! Styles to start from. Each is plain code over the OpenMapTiles schema; copy one to make your
//! own.

mod classic;
mod pencil;
mod topo;
pub use topo::Topo;

pub use classic::{Classic, Palette};
pub use pencil::Pencil;

use crate::pen::Pen;
use crate::style::{Color, Feature, Kind, Label, Stroke, Style};

/// The layers of the OpenMapTiles schema. A feature of any other layer is the host's own.
pub const SCHEMA: [&str; 16] = [
    "water",
    "waterway",
    "landcover",
    "landuse",
    "mountain_peak",
    "park",
    "boundary",
    "aeroway",
    "transportation",
    "building",
    "water_name",
    "transportation_name",
    "place",
    "housenumber",
    "poi",
    "aerodrome_label",
];

/// A feature's name in Latin script where it has one, which the built-in font can set.
pub fn name<'a>(feature: &Feature<'a>) -> &'a str {
    ["name:latin", "name_en", "name"]
        .into_iter()
        .map(|key| feature.text(key))
        .find(|name| !name.is_empty())
        .unwrap_or("")
}

/// A road's place among roads, from service lanes up to motorways, and its width in pixels at
/// zoom 14. `None` for what is not a road.
pub fn road(class: &str) -> Option<(i32, f32)> {
    Some(match class {
        "motorway" => (6, 6.0),
        "trunk" => (5, 5.5),
        "primary" => (4, 5.0),
        "secondary" => (3, 4.0),
        "tertiary" => (2, 3.2),
        "minor" | "busway" => (1, 2.0),
        "service" | "raceway" => (0, 1.0),
        _ => return None,
    })
}

/// How a road's width at zoom 14 grows and shrinks with zoom: slowly while roads are drawn wider
/// than they are, then with the map.
pub fn road_width(at_14: f32, zoom: f32) -> f32 {
    let base: f32 = if zoom < 14.0 { 1.5 } else { 1.85 };
    at_14 * base.powf(zoom - 14.0)
}

/// Draws a feature of one of the host's own layers plainly: a point as a dot with its name under
/// it, a line as a line, an area as a tint with an edge.
pub fn landmark(feature: &Feature, pen: &mut Pen, ink: Color, paper: Color) {
    let zoom = feature.zoom();
    let pixels = |width: f32| move |_: f32| width;
    match feature.kind {
        Kind::Point => {
            for &at in feature.geometry.iter().flatten() {
                pen.dot(9000, at, paper, 13.0);
                pen.dot(9001, at, ink, 9.0);
                let label = Label {
                    halo: paper,
                    halo_width: 2.0,
                    offset: [0.0, 16.0],
                    ..Label::new(feature.text("name"), 12.0, ink)
                };
                pen.label(at, label);
            }
        }
        Kind::Line => pen.stroke(9000, feature.geometry, Stroke::new(ink, zoom, pixels(3.0))),
        Kind::Polygon => {
            pen.fill(9000, feature.geometry, ink.alpha(0.15));
            pen.outline(9000, feature.geometry, Stroke::new(ink, zoom, pixels(2.0)));
        }
    }
}

/// A style that draws the map as `base` does and the host's own layers with `own`: the way to
/// give pins and other data of yours their own look without writing the whole map.
pub struct Extend<S, F> {
    pub base: S,
    pub own: F,
}

impl<S: Style, F: Fn(&Feature, &mut Pen) + Send + Sync> Style for Extend<S, F> {
    fn background(&self) -> Color {
        self.base.background()
    }

    fn contours(&self) -> bool {
        self.base.contours()
    }

    fn space(&self) -> Color {
        self.base.space()
    }

    fn draw(&self, feature: &Feature, pen: &mut Pen) {
        if SCHEMA.contains(&feature.layer) {
            self.base.draw(feature, pen);
        } else {
            (self.own)(feature, pen);
        }
    }
}

impl<S: Style + ?Sized> Style for std::sync::Arc<S> {
    fn background(&self) -> Color {
        (**self).background()
    }

    fn contours(&self) -> bool {
        (**self).contours()
    }

    fn space(&self) -> Color {
        (**self).space()
    }

    fn draw(&self, feature: &Feature, pen: &mut Pen) {
        (**self).draw(feature, pen);
    }
}

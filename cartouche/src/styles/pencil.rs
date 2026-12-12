use super::{landmark, name, road, road_width};
use crate::pen::Pen;
use crate::sketch::Sketch;
use crate::style::{Color, Feature, Kind, Label, Point, Stroke, Style};

/// A map drawn in pencil on paper: every line wavers, water and woods are shaded with strokes.
pub struct Pencil {
    pub paper: Color,
    pub graphite: Color,
    pub water: Color,
    pub green: Color,
}

impl Default for Pencil {
    fn default() -> Pencil {
        Pencil {
            paper: Color::hex(0xf6f2e9),
            graphite: Color::hex(0x3f3d3a),
            water: Color::hex(0x6f8fa6),
            green: Color::hex(0x8d9f7c),
        }
    }
}

impl Pencil {
    /// Lines redrawn by an unsteady hand. Each seed is another pass of the pencil.
    fn waver(f: &Feature, seed: u32, closed: bool) -> Vec<Vec<Point>> {
        let sketch = Sketch::new(f.tile, seed);
        f.geometry
            .iter()
            .map(|line| {
                if closed {
                    sketch.wobble_ring(line, 1.5, 24.0)
                } else {
                    sketch.wobble(line, 1.5, 24.0)
                }
            })
            .collect()
    }

    /// Shades an area with wavering diagonal strokes.
    fn shade(f: &Feature, pen: &mut Pen, order: i32, spacing: f32, rising: bool, color: Color) {
        let sketch = Sketch::new(f.tile, 7);
        let strokes: Vec<Vec<Point>> = sketch
            .hatch(f.geometry, spacing, rising)
            .iter()
            .map(|stroke| sketch.wobble(stroke, 0.8, 30.0))
            .collect();
        pen.stroke(order, &strokes, Stroke::new(color, f.zoom(), |_| 0.7));
    }

    fn text<'a>(&self, text: &'a str, size: f32, rank: u32) -> Label<'a> {
        Label {
            halo: self.paper.alpha(0.9),
            halo_width: 2.0,
            rank,
            ..Label::new(text, size, self.graphite)
        }
    }
}

impl Style for Pencil {
    fn background(&self) -> Color {
        self.paper
    }

    fn space(&self) -> Color {
        Color::hex(0xe9e3d6)
    }

    fn draw(&self, f: &Feature, pen: &mut Pen) {
        let zoom = f.zoom();
        let Some(first) = f.geometry.first().and_then(|part| part.first()) else {
            return;
        };
        let thin = |color: Color, width: f32| Stroke::new(color, zoom, |_| width);
        match (f.layer, f.kind) {
            ("landcover", Kind::Polygon) if f.text("class") == "wood" => {
                Self::shade(f, pen, 0, 16.0, true, self.green.alpha(0.7));
            }
            ("park", Kind::Polygon) => {
                Self::shade(f, pen, 1, 16.0, true, self.green.alpha(0.7));
                pen.stroke(1, &Self::waver(f, 1, true), thin(self.green, 0.8));
            }
            ("water", Kind::Polygon) => {
                pen.fill(2, f.geometry, self.paper);
                Self::shade(f, pen, 3, 8.0, false, self.water.alpha(0.75));
                pen.stroke(3, &Self::waver(f, 1, true), thin(self.water, 1.0));
            }
            ("waterway", Kind::Line) if f.text("brunnel") != "tunnel" => {
                pen.stroke(3, &Self::waver(f, 1, false), thin(self.water, 1.0));
            }
            ("boundary", Kind::Line) if f.number("admin_level").unwrap_or(10.0) <= 4.0 => {
                pen.stroke(
                    4,
                    &Self::waver(f, 1, false),
                    thin(self.graphite.alpha(0.35), 1.0),
                );
            }
            ("building", Kind::Polygon) if zoom >= 14.0 => {
                pen.fill(5, f.geometry, self.graphite.alpha(0.08));
                pen.stroke(
                    6,
                    &Self::waver(f, 1, true),
                    thin(self.graphite.alpha(0.8), 0.7),
                );
            }
            ("transportation", Kind::Line) if f.text("brunnel") != "tunnel" => {
                let class = f.text("class");
                if let Some((rank, at_14)) = road(class) {
                    let width = |zoom: f32| road_width(at_14, zoom);
                    let lines = Self::waver(f, 1, false);
                    if width(zoom) < 2.0 {
                        pen.stroke(10, &lines, thin(self.graphite.alpha(0.7), 0.8));
                        return;
                    }
                    // A road is a band of paper between two pencil lines, gone over twice.
                    let edge = Stroke::new(self.graphite, zoom, |z| width(z) + 1.6);
                    pen.stroke(20 + rank, &lines, edge);
                    let again = Stroke::new(self.graphite.alpha(0.35), zoom, |z| width(z) + 1.6);
                    pen.stroke(20 + rank, &Self::waver(f, 2, false), again);
                    pen.stroke(30 + rank, &lines, Stroke::new(self.paper, zoom, width));
                } else if matches!(class, "rail" | "transit") {
                    pen.stroke(
                        40,
                        &Self::waver(f, 1, false),
                        thin(self.graphite.alpha(0.6), 1.2),
                    );
                } else if matches!(class, "path" | "track") {
                    pen.stroke(
                        9,
                        &Self::waver(f, 1, false),
                        thin(self.graphite.alpha(0.4), 0.7),
                    );
                }
            }
            ("transportation_name", Kind::Line) => {
                let Some((rank, _)) = road(f.text("class")) else {
                    return;
                };
                let label = Label {
                    min_zoom: if rank >= 3 { 11.0 } else { 14.5 },
                    ..self.text(name(f), 10.5, 1000 - rank as u32)
                };
                f.geometry
                    .iter()
                    .for_each(|line| pen.label_along(line, label));
            }
            ("water_name", Kind::Point) => {
                let label = Label {
                    color: self.water,
                    spacing: 0.08,
                    ..self.text(name(f), 12.0, 250)
                };
                pen.label(*first, label);
            }
            ("place", Kind::Point) => {
                let order = f.number("rank").unwrap_or(20.0) as u32;
                let (size, rank, min_zoom) = match f.text("class") {
                    "continent" => return,
                    "country" => (15.0, order, 0.0),
                    "city" => (16.0, 100 + order, 0.0),
                    "state" | "province" => (12.0, 200 + order, 4.0),
                    "town" | "village" => (12.5, 300 + order, 0.0),
                    _ => (11.0, 600 + order, 12.0),
                };
                let label = Label {
                    min_zoom,
                    ..self.text(name(f), size, rank)
                };
                pen.label(*first, label);
            }
            (layer, _) if !super::SCHEMA.contains(&layer) => {
                landmark(f, pen, self.graphite, self.paper)
            }
            _ => {}
        }
    }
}

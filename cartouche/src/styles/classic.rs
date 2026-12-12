use super::{landmark, name, road, road_width};
use crate::pen::Pen;
use crate::style::{Color, Feature, Kind, Label, Stroke, Style};

/// The colours of a [`Classic`] map.
#[derive(Clone, Copy, Debug)]
pub struct Palette {
    pub background: Color,
    pub water: Color,
    pub park: Color,
    pub wood: Color,
    pub grass: Color,
    pub sand: Color,
    pub ice: Color,
    pub built: Color,
    pub pitch: Color,
    pub building: Color,
    pub road: Color,
    pub road_edge: Color,
    pub highway: Color,
    pub highway_edge: Color,
    pub tunnel: Color,
    pub path: Color,
    pub rail: Color,
    pub boundary: Color,
    pub text: Color,
    pub quiet_text: Color,
    pub water_text: Color,
    pub halo: Color,
    /// Around the globe.
    pub space: Color,
    /// The host's own layers.
    pub landmark: Color,
}

/// A clean street map with buildings that stand up when the map is tilted.
pub struct Classic {
    pub palette: Palette,
}

impl Classic {
    pub fn day() -> Classic {
        Classic {
            palette: Palette {
                background: Color::hex(0xf4f2ed),
                water: Color::hex(0xaed4ec),
                park: Color::hex(0xd3e9c9),
                wood: Color::hex(0xcbe3c1),
                grass: Color::hex(0xdfeed5),
                sand: Color::hex(0xf1ead2),
                ice: Color::hex(0xf5f9fb),
                built: Color::hex(0xedeae3),
                pitch: Color::hex(0xc3dfb6),
                building: Color::hex(0xe2ddd4),
                road: Color::hex(0xffffff),
                road_edge: Color::hex(0xd8d3c9),
                highway: Color::hex(0xfbdc8f),
                highway_edge: Color::hex(0xe5b55a),
                tunnel: Color::hex(0xeceae4),
                path: Color::hex(0xcfc8ba),
                rail: Color::hex(0xbdb8b0),
                boundary: Color::hex(0xb3a9bd),
                text: Color::hex(0x33343a),
                quiet_text: Color::hex(0x7b7870),
                water_text: Color::hex(0x4f87ab),
                halo: Color::hex(0xffffff).alpha(0.9),
                space: Color::hex(0xdfe5ec),
                landmark: Color::hex(0xd9483b),
            },
        }
    }

    pub fn night() -> Classic {
        Classic {
            palette: Palette {
                background: Color::hex(0x1a1c23),
                water: Color::hex(0x10273a),
                park: Color::hex(0x1c2a24),
                wood: Color::hex(0x1a2721),
                grass: Color::hex(0x1e2924),
                sand: Color::hex(0x24252a),
                ice: Color::hex(0x272b34),
                built: Color::hex(0x1e2028),
                pitch: Color::hex(0x203128),
                building: Color::hex(0x2b2e3a),
                road: Color::hex(0x464b5b),
                road_edge: Color::hex(0x13141a),
                highway: Color::hex(0x7d6a43),
                highway_edge: Color::hex(0x362e20),
                tunnel: Color::hex(0x262932),
                path: Color::hex(0x343741),
                rail: Color::hex(0x32353f),
                boundary: Color::hex(0x51516a),
                text: Color::hex(0xcdd0da),
                quiet_text: Color::hex(0x8b8e9a),
                water_text: Color::hex(0x5d8fb5),
                halo: Color::hex(0x14151a).alpha(0.9),
                space: Color::hex(0x08090c),
                landmark: Color::hex(0xff8a70),
            },
        }
    }
}

impl Classic {
    fn road(&self, f: &Feature, pen: &mut Pen) {
        let p = &self.palette;
        let (class, zoom) = (f.text("class"), f.zoom());
        // Tunnels sit under everything on the ground and bridges over it.
        let (level, tunnel) = match f.text("brunnel") {
            "tunnel" => (100, true),
            "bridge" => (300, false),
            _ => (200, false),
        };
        if let Some((rank, at_14)) = road(class) {
            let narrow = if f.text("ramp").is_empty() { 1.0 } else { 0.6 };
            let width = |zoom: f32| road_width(at_14 * narrow, zoom);
            let highway = rank >= 5;
            let fill = match (tunnel, highway) {
                (true, _) => p.tunnel,
                (false, true) => p.highway,
                (false, false) => p.road,
            };
            if width(zoom) >= 2.0 {
                let edge = if highway && !tunnel {
                    p.highway_edge
                } else {
                    p.road_edge
                };
                pen.stroke(
                    level + rank,
                    f.geometry,
                    Stroke::new(edge, zoom, |z| width(z) + 1.8),
                );
            }
            pen.stroke(
                level + 10 + rank,
                f.geometry,
                Stroke::new(fill, zoom, width),
            );
        } else if matches!(class, "rail" | "transit") && !tunnel {
            let width = |zoom: f32| road_width(1.2, zoom).min(3.0);
            pen.stroke(level + 30, f.geometry, Stroke::new(p.rail, zoom, width));
        } else if matches!(class, "path" | "track") && !tunnel {
            let width = |zoom: f32| road_width(0.9, zoom).min(4.0);
            pen.stroke(level - 1, f.geometry, Stroke::new(p.path, zoom, width));
        }
    }

    fn text<'a>(&self, text: &'a str, size: f32, color: Color, rank: u32) -> Label<'a> {
        Label {
            halo: self.palette.halo,
            rank,
            ..Label::new(text, size, color)
        }
    }

    fn place(&self, f: &Feature, pen: &mut Pen) {
        let p = &self.palette;
        let order = f.number("rank").unwrap_or(20.0) as u32;
        let (size, color, rank, min_zoom) = match f.text("class") {
            "continent" => return,
            "country" => (15.0, p.text, order, 0.0),
            "state" | "province" => (12.0, p.quiet_text, 200 + order, 4.0),
            "city" => (
                (15.5 - order as f32 * 0.35).max(12.0),
                p.text,
                100 + order,
                0.0,
            ),
            "town" => (13.0, p.text, 300 + order, 0.0),
            "village" => (12.0, p.text, 400 + order, 0.0),
            "suburb" | "quarter" => (12.0, p.quiet_text, 500 + order, 11.0),
            _ => (11.0, p.quiet_text, 600 + order, 13.0),
        };
        let label = Label {
            min_zoom,
            ..self.text(name(f), size, color, rank)
        };
        pen.label(f.geometry[0][0], label);
    }
}

impl Style for Classic {
    fn background(&self) -> Color {
        self.palette.background
    }

    fn space(&self) -> Color {
        self.palette.space
    }

    fn draw(&self, f: &Feature, pen: &mut Pen) {
        let p = &self.palette;
        let zoom = f.zoom();
        let Some(first) = f.geometry.first().and_then(|part| part.first()) else {
            return;
        };
        match (f.layer, f.kind) {
            ("landcover", Kind::Polygon) => {
                let color = match f.text("class") {
                    "wood" => p.wood,
                    "grass" | "farmland" | "wetland" => p.grass,
                    "sand" => p.sand,
                    "ice" => p.ice,
                    _ => return,
                };
                pen.fill(0, f.geometry, color);
            }
            ("landuse", Kind::Polygon) => {
                let color = match f.text("class") {
                    "residential" | "suburb" | "neighbourhood" | "commercial" | "retail"
                    | "industrial" | "railway" | "hospital" | "school" | "university"
                    | "college" => p.built,
                    "cemetery" => p.grass,
                    "pitch" | "playground" | "stadium" | "track" => p.pitch,
                    _ => return,
                };
                pen.fill(1, f.geometry, color);
            }
            ("park", Kind::Polygon) => pen.fill(2, f.geometry, p.park),
            ("water", Kind::Polygon) => pen.fill(3, f.geometry, p.water),
            ("waterway", Kind::Line) if f.text("brunnel") != "tunnel" => {
                let at_14 = if f.text("class") == "river" { 3.0 } else { 1.2 };
                let width = |zoom: f32| road_width(at_14, zoom);
                pen.stroke(4, f.geometry, Stroke::new(p.water, zoom, width));
            }
            ("aeroway", Kind::Polygon) => pen.fill(5, f.geometry, p.built),
            ("aeroway", Kind::Line) => {
                let at_14 = if f.text("class") == "runway" {
                    10.0
                } else {
                    3.0
                };
                let width = |zoom: f32| road_width(at_14, zoom);
                let stroke = Stroke {
                    round: false,
                    ..Stroke::new(p.road, zoom, width)
                };
                pen.stroke(6, f.geometry, stroke);
            }
            ("boundary", Kind::Line) if f.number("maritime") != Some(1.0) => {
                let level = f.number("admin_level").unwrap_or(10.0);
                if level <= 4.0 {
                    let (color, width) = if level <= 2.0 {
                        (p.boundary, 1.4)
                    } else {
                        (p.boundary.alpha(0.4), 0.8)
                    };
                    pen.stroke(7, f.geometry, Stroke::new(color, zoom, |_| width));
                }
            }
            ("building", Kind::Polygon) => {
                if zoom >= 14.0 {
                    let height = f.number("render_height").unwrap_or(6.0) as f32;
                    let base = f.number("render_min_height").unwrap_or(0.0) as f32;
                    pen.extrude(f.geometry, base, height, p.building);
                } else {
                    pen.fill(8, f.geometry, p.building);
                }
            }
            ("transportation", Kind::Line) => self.road(f, pen),
            ("transportation_name", Kind::Line) => {
                let Some((rank, _)) = road(f.text("class")) else {
                    return;
                };
                let label = Label {
                    spacing: 0.02,
                    min_zoom: if rank >= 3 { 11.0 } else { 14.5 },
                    ..self.text(name(f), 10.5, p.quiet_text, 1000 - rank as u32)
                };
                for line in f.geometry {
                    pen.label_along(line, label);
                }
            }
            ("water_name", _) => {
                let size = if f.text("class") == "ocean" {
                    14.0
                } else {
                    11.5
                };
                let label = Label {
                    spacing: 0.08,
                    ..self.text(name(f), size, p.water_text, 250)
                };
                match f.kind {
                    Kind::Line => f
                        .geometry
                        .iter()
                        .for_each(|line| pen.label_along(line, label)),
                    _ => pen.label(*first, label),
                }
            }
            ("place", Kind::Point) => self.place(f, pen),
            ("poi", Kind::Point) => {
                let order = f.number("rank").unwrap_or(30.0);
                let label = Label {
                    min_zoom: (15.0 + order / 10.0).min(18.0) as f32,
                    ..self.text(name(f), 10.5, p.quiet_text, 2000 + order as u32)
                };
                pen.label(*first, label);
            }
            // Anything else is the host's own.
            (layer, _) if !super::SCHEMA.contains(&layer) => {
                landmark(f, pen, p.landmark, p.background)
            }
            _ => {}
        }
    }
}

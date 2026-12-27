use super::{Classic, Palette, name};
use crate::{Color, Feature, Kind, Label, Pen, Stroke, Style};

/// A topographic sheet with metric contours and spot elevations.
pub struct Topo(Classic);

impl Default for Topo {
    fn default() -> Self {
        Self(Classic {
            palette: Palette {
                background: Color::hex(0xfffaea),
                wood: Color::hex(0xbad7a6),
                grass: Color::hex(0xe5edc9),
                park: Color::hex(0x98c987).alpha(0.32),
                built: Color::hex(0xece3d5).alpha(0.65),
                building: Color::hex(0x948a80),
                water: Color::hex(0x89cce5),
                water_text: Color::hex(0x146b92),
                highway: Color::hex(0xf7b260),
                highway_edge: Color::hex(0xb65a37),
                road_edge: Color::hex(0xab9580),
                text: Color::hex(0x302c25),
                quiet_text: Color::hex(0x645b50),
                ..Classic::day().palette
            },
        })
    }
}

impl Style for Topo {
    fn background(&self) -> Color {
        self.0.background()
    }

    fn space(&self) -> Color {
        self.0.space()
    }

    fn contours(&self) -> bool {
        true
    }

    fn draw(&self, f: &Feature, pen: &mut Pen) {
        let p = &self.0.palette;
        match (f.layer, f.kind) {
            _ if f.is_own() => self.0.draw(f, pen),
            ("mountain_peak", Kind::Point) => {
                let Some(&[x, y]) = f.geometry.iter().flatten().next() else {
                    return;
                };
                let title = match f.number("ele") {
                    Some(height) => format!("{} {height:.0} m", name(f)),
                    None => name(f).to_owned(),
                };
                pen.fill(
                    500,
                    &[vec![[x, y - 4.0], [x + 4.0, y + 3.0], [x - 4.0, y + 3.0]]],
                    p.text,
                );
                pen.label(
                    [x, y],
                    Label {
                        offset: [0.0, 15.0],
                        halo: p.background,
                        rank: 210,
                        ..Label::new(title.trim(), 11.5, p.text)
                    },
                );
            }
            ("building", Kind::Polygon) => pen.fill(8, f.geometry, p.building),
            ("transportation", Kind::Line) if matches!(f.text("class"), "path" | "track") => {
                if f.text("brunnel") != "tunnel" {
                    pen.stroke(
                        190,
                        f.geometry,
                        Stroke::new(Color::hex(0xa14e36), f.zoom(), |z| {
                            (0.9 + (z - 12.0) * 0.25).clamp(0.7, 2.0)
                        }),
                    );
                }
            }
            _ => self.0.draw(f, pen),
        }
    }
}

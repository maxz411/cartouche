//! Chooses which labels show each frame, keeps them from overlapping, and fades them in and out.

use crate::camera::Camera;
use crate::geo::{TILE, TileId};
use crate::pen::{Anchor, LabelSpec};
use crate::style::{Color, Point};
use crate::text::{Glyphs, Shaped, distance_scale};
use bytemuck::{Pod, Zeroable};
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(crate) struct TextVertex {
    position: [f32; 2],
    uv: [f32; 2],
    color: [u8; 4],
    /// Screen pixels of distance per unit of atlas value.
    scale: f32,
    /// How far outside the letter's edge the colour reaches, in pixels.
    grow: f32,
}

/// A label of a loaded tile, set in type.
pub(crate) struct TileLabel {
    spec: LabelSpec,
    shaped: Shaped,
    text: u64,
    /// The point that decides which tile shows the label: a line's is halfway along it.
    anchor: Point,
}

fn halfway(line: &[Point]) -> Point {
    let length = |s: &[Point]| (s[1][0] - s[0][0]).hypot(s[1][1] - s[0][1]);
    let mut left = line.windows(2).map(length).sum::<f32>() / 2.0;
    for segment in line.windows(2) {
        let piece = length(segment);
        if left <= piece && piece > 0.0 {
            let (a, b, t) = (segment[0], segment[1], left / piece);
            return [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t];
        }
        left -= piece;
    }
    line[0]
}

impl TileLabel {
    pub fn new(spec: LabelSpec, glyphs: &Glyphs) -> TileLabel {
        let wrap = match spec.anchor {
            Anchor::Point(_) => spec.wrap,
            Anchor::Line(_) => 0.0,
        };
        let mut hasher = DefaultHasher::new();
        spec.text.hash(&mut hasher);
        TileLabel {
            anchor: match &spec.anchor {
                Anchor::Point(p) => *p,
                Anchor::Line(line) => halfway(line),
            },
            shaped: glyphs.shape(&spec.text, spec.spacing, wrap),
            text: hasher.finish(),
            spec,
        }
    }
}

/// The labels of one tile as it is drawn this frame: only those anchored inside `clip` show.
pub(crate) struct LabelSet<'a> {
    pub tile: TileId,
    pub clip: [f32; 4],
    pub labels: &'a [TileLabel],
}

struct Fade {
    /// Where the label sits, in mercator coordinates.
    at: [f64; 2],
    opacity: f32,
    seen: bool,
}

#[derive(Default)]
pub(crate) struct Labeler {
    fades: HashMap<u64, Vec<Fade>>,
    pub vertices: Vec<TextVertex>,
}

/// A letter's origin on screen and the angle it is turned by.
type Placed = ([f32; 2], f32);

const FADE_IN: f32 = 0.2;
const FADE_OUT: f32 = 0.12;

/// A point of a tile in mercator coordinates.
fn mercator(tile: TileId, p: Point) -> [f64; 2] {
    let count = f64::from(1u32 << tile.z);
    [
        (f64::from(tile.x) + f64::from(p[0] / TILE)) / count,
        (f64::from(tile.y) + f64::from(p[1] / TILE)) / count,
    ]
}

fn inside(p: Point, clip: [f32; 4]) -> bool {
    p[0] >= clip[0] && p[1] >= clip[1] && p[0] < clip[2] && p[1] < clip[3]
}

fn overlap(a: &[f32; 4], b: &[f32; 4]) -> bool {
    a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3]
}

/// Lays text along a line on screen: where each letter goes, or `None` if the line is too short
/// or bends too sharply to read.
fn along(line: &[[f32; 2]], shaped: &Shaped, size: f32) -> Option<Vec<Placed>> {
    let lengths: Vec<f32> = line
        .windows(2)
        .map(|s| (s[1][0] - s[0][0]).hypot(s[1][1] - s[0][1]))
        .collect();
    let total: f32 = lengths.iter().sum();
    let width = shaped.size[0] * size;
    if total < width + 2.0 * size {
        return None;
    }
    // Read left to right: follow the line backwards when it runs right to left.
    let reversed = line[line.len() - 1][0] < line[0][0];
    let at = |distance: f32| {
        let mut left = if reversed { total - distance } else { distance };
        for (segment, &length) in line.windows(2).zip(&lengths) {
            if left <= length && length > 0.0 {
                let t = left / length;
                let (a, b) = (segment[0], segment[1]);
                let angle = (b[1] - a[1]).atan2(b[0] - a[0]);
                return (
                    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t],
                    if reversed {
                        angle + std::f32::consts::PI
                    } else {
                        angle
                    },
                );
            }
            left -= length;
        }
        (line[line.len() - 1], 0.0)
    };
    let start = (total - width) / 2.0;
    let mut placed = Vec::with_capacity(shaped.glyphs.len());
    let mut previous: Option<f32> = None;
    for glyph in &shaped.glyphs {
        let x = (glyph.origin[0] + shaped.size[0] / 2.0) * size;
        let (middle, angle) = at(start + x + glyph.advance * size / 2.0);
        if let Some(previous) = previous {
            let turn = (angle - previous + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU)
                - std::f32::consts::PI;
            if turn.abs() > 0.4 {
                return None;
            }
        }
        previous = Some(angle);
        // Step back from the letter's middle to its origin, and down to the baseline.
        let (sin, cos) = angle.sin_cos();
        let (back, down) = (-glyph.advance * size / 2.0, 0.36 * size);
        placed.push((
            [
                middle[0] + back * cos - down * sin,
                middle[1] + back * sin + down * cos,
            ],
            angle,
        ));
    }
    Some(placed)
}

impl Labeler {
    /// Rebuilds `vertices` for this frame. `fixed` is text pinned to the bottom right corner.
    /// Returns whether a label is still fading.
    pub fn place(
        &mut self,
        camera: &Camera,
        sets: &[LabelSet],
        fixed: Option<(&Shaped, f32, Color, Color)>,
        glyphs: &mut Glyphs,
        seconds: f32,
    ) -> bool {
        self.vertices.clear();
        let [width, height] = camera.size.map(|v| v as f32);
        let mut boxes: Vec<[f32; 4]> = Vec::new();
        let mut written: HashMap<u64, Vec<[f32; 2]>> = HashMap::new();

        if let Some((shaped, size, color, halo)) = fixed {
            let middle = [
                width - shaped.size[0] * size / 2.0 - 8.0,
                height - shaped.size[1] * size / 2.0 - 4.0,
            ];
            let placed: Vec<Placed> = shaped
                .glyphs
                .iter()
                .map(|g| {
                    (
                        [
                            middle[0] + g.origin[0] * size,
                            middle[1] + g.origin[1] * size,
                        ],
                        0.0,
                    )
                })
                .collect();
            boxes.push([
                middle[0] - shaped.size[0] * size / 2.0 - 4.0,
                middle[1] - shaped.size[1] * size / 2.0 - 4.0,
                width,
                height,
            ]);
            self.write(shaped, &placed, size, color, halo, 1.5, 1.0, glyphs);
        }

        let projector = camera.projector();
        let project = |tile: TileId, p: Point| {
            projector
                .project(mercator(tile, p))
                .map(|s| s.map(|v| v as f32))
        };
        let mut candidates: Vec<(&TileLabel, TileId)> = Vec::new();
        for set in sets {
            for label in set.labels {
                if inside(label.anchor, set.clip) && camera.zoom >= f64::from(label.spec.min_zoom) {
                    candidates.push((label, set.tile));
                }
            }
        }
        candidates.sort_by_key(|(label, ..)| label.spec.rank);

        for fade in self.fades.values_mut().flatten() {
            fade.seen = false;
        }
        let world = camera.world_size();
        let mut fading = false;
        for (label, tile) in candidates {
            let (spec, shaped) = (&label.spec, &label.shaped);
            let size = spec.size;
            // Where each letter goes, the boxes the label covers, and its middle.
            let (placed, covers, middle, anchor): (Vec<Placed>, Vec<[f32; 4]>, [f32; 2], Point) =
                match &spec.anchor {
                    Anchor::Point(p) => {
                        let Some(at) = project(tile, *p) else {
                            continue;
                        };
                        let middle = [at[0] + spec.offset[0], at[1] + spec.offset[1]];
                        let half = [
                            shaped.size[0] * size / 2.0 + 3.0,
                            shaped.size[1] * size / 2.0 + 2.0,
                        ];
                        let placed = shaped
                            .glyphs
                            .iter()
                            .map(|g| {
                                (
                                    [
                                        middle[0] + g.origin[0] * size,
                                        middle[1] + g.origin[1] * size,
                                    ],
                                    0.0,
                                )
                            })
                            .collect();
                        let cover = [
                            middle[0] - half[0],
                            middle[1] - half[1],
                            middle[0] + half[0],
                            middle[1] + half[1],
                        ];
                        (placed, vec![cover], middle, *p)
                    }
                    Anchor::Line(line) => {
                        let Some(screen) = line
                            .iter()
                            .map(|p| project(tile, *p))
                            .collect::<Option<Vec<_>>>()
                        else {
                            continue;
                        };
                        let Some(placed) = along(&screen, shaped, size) else {
                            continue;
                        };
                        let half = size * 0.7;
                        let covers = placed
                            .iter()
                            .zip(&shaped.glyphs)
                            .map(|((origin, angle), glyph)| {
                                let (sin, cos) = angle.sin_cos();
                                let (along, up) = (glyph.advance * size / 2.0, -0.36 * size);
                                let x = origin[0] + along * cos - up * sin;
                                let y = origin[1] + along * sin + up * cos;
                                [x - half, y - half, x + half, y + half]
                            })
                            .collect();
                        let middle = placed[placed.len() / 2].0;
                        (placed, covers, middle, label.anchor)
                    }
                };
            if middle[0] < -100.0
                || middle[1] < -100.0
                || middle[0] > width + 100.0
                || middle[1] > height + 100.0
            {
                continue;
            }
            // The same name is not written twice close by, as it would be where tiles meet and
            // along a road cut into pieces.
            let apart = match spec.anchor {
                Anchor::Point(_) => 120.0,
                Anchor::Line(_) => 350.0,
            };
            let twins = written.entry(label.text).or_default();
            let repeated = twins
                .iter()
                .any(|t| (t[0] - middle[0]).hypot(t[1] - middle[1]) < apart);
            let shown = !repeated
                && !covers
                    .iter()
                    .any(|cover| boxes.iter().any(|taken| overlap(cover, taken)));
            if shown {
                twins.push(middle);
                boxes.extend(&covers);
            }

            let at = mercator(tile, anchor);
            let fades = self.fades.entry(label.text).or_default();
            let near = fades
                .iter()
                .position(|f| !f.seen && ((f.at[0] - at[0]).hypot(f.at[1] - at[1]) * world) < 40.0);
            let fade = match near {
                Some(index) => &mut fades[index],
                None if shown => {
                    fades.push(Fade {
                        at,
                        opacity: 0.0,
                        seen: false,
                    });
                    fades.last_mut().unwrap()
                }
                None => continue,
            };
            fade.seen = true;
            fade.at = at;
            let target = if shown { 1.0 } else { 0.0 };
            let step = if shown {
                seconds / FADE_IN
            } else {
                -seconds / FADE_OUT
            };
            fade.opacity = (fade.opacity + step).clamp(0.0, 1.0);
            fading |= fade.opacity != target;
            let opacity = fade.opacity;
            if opacity > 0.0 {
                self.write(
                    shaped,
                    &placed,
                    size,
                    spec.color,
                    spec.halo,
                    spec.halo_width,
                    opacity,
                    glyphs,
                );
            }
        }
        self.fades.retain(|_, fades| {
            fades.retain(|fade| fade.seen && (fade.opacity > 0.0));
            !fades.is_empty()
        });
        fading
    }

    /// Adds a label's letters: all of its halo first, then the letters over it.
    #[allow(clippy::too_many_arguments)]
    fn write(
        &mut self,
        shaped: &Shaped,
        placed: &[Placed],
        size: f32,
        color: Color,
        halo: Color,
        halo_width: f32,
        opacity: f32,
        glyphs: &mut Glyphs,
    ) {
        let passes = [(halo, halo_width), (color, 0.0)];
        for (color, grow) in passes.into_iter().filter(|(color, _)| color.0[3] > 0) {
            let color = color.alpha(opacity).0;
            for (shaped, (origin, angle)) in shaped.glyphs.iter().zip(placed) {
                let Some(glyph) = glyphs.glyph(shaped.character) else {
                    continue;
                };
                let (sin, cos) = angle.sin_cos();
                let [l, t, r, b] = glyph.quad.map(|v| v * size);
                let [u0, v0, u1, v1] = glyph.uv;
                let corner = |x: f32, y: f32, u: f32, v: f32| TextVertex {
                    position: [origin[0] + x * cos - y * sin, origin[1] + x * sin + y * cos],
                    uv: [u, v],
                    color,
                    scale: distance_scale(size),
                    grow,
                };
                let quad = [
                    corner(l, t, u0, v0),
                    corner(r, t, u1, v0),
                    corner(r, b, u1, v1),
                    corner(l, b, u0, v1),
                ];
                self.vertices.extend([0, 1, 2, 0, 2, 3].map(|i| quad[i]));
            }
        }
    }
}

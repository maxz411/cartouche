//! Turns what a style draws into triangles.

use crate::geo::TileId;
use crate::style::{Color, Label, Point, Stroke};
use bytemuck::{Pod, Zeroable};
use lyon_tessellation::math::point;
use lyon_tessellation::path::Path;
use lyon_tessellation::{
    BuffersBuilder, FillOptions, FillRule, FillTessellator, FillVertex, LineCap, LineJoin,
    StrokeOptions, StrokeTessellator, StrokeVertex, VertexBuffers,
};
use std::collections::BTreeMap;

/// A corner of something flat. Strokes carry the direction to widen in, so their width can follow
/// the camera's zoom without drawing the tile again.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(crate) struct Vertex {
    position: Point,
    normal: Point,
    width: [f32; 2],
    color: [u8; 4],
}

/// A corner of something with height, which is in metres.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(crate) struct SolidVertex {
    position: [f32; 3],
    normal: [f32; 3],
    color: [u8; 4],
}

pub(crate) enum Anchor {
    Point(Point),
    Line(Vec<Point>),
}

pub(crate) struct LabelSpec {
    pub anchor: Anchor,
    pub text: String,
    pub size: f32,
    pub color: Color,
    pub halo: Color,
    pub halo_width: f32,
    pub rank: u32,
    pub spacing: f32,
    pub wrap: f32,
    pub min_zoom: f32,
    pub offset: [f32; 2],
}

/// A tile as drawn by a style, ready for the GPU.
#[derive(Default)]
pub(crate) struct Built {
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u32>,
    pub solid_vertices: Vec<SolidVertex>,
    pub solid_indices: Vec<u32>,
    pub labels: Vec<LabelSpec>,
}

/// What a style draws a tile with.
///
/// Flat shapes take an `order`: lower orders are drawn first, under the higher ones, and shapes of
/// one order stack as they were drawn. Shapes with height and labels sit above everything flat.
pub struct Pen {
    tile: TileId,
    flat: BTreeMap<i32, VertexBuffers<Vertex, u32>>,
    solid: VertexBuffers<SolidVertex, u32>,
    labels: Vec<LabelSpec>,
    fills: FillTessellator,
    strokes: StrokeTessellator,
}

/// A path through `lines`. With `longest`, no piece of it is longer than that.
fn path(lines: &[Vec<Point>], closed: bool, longest: Option<f32>) -> Path {
    let mut builder = Path::builder();
    for line in lines {
        let least = if closed { 3 } else { 2 };
        let finite = line.iter().all(|p| p[0].is_finite() && p[1].is_finite());
        if line.len() < least || !finite {
            continue;
        }
        builder.begin(point(line[0][0], line[0][1]));
        let mut from = line[0];
        let ends = closed.then_some(&line[0]);
        for to in line[1..].iter().chain(ends) {
            let length = (to[0] - from[0]).hypot(to[1] - from[1]);
            let pieces = longest.map_or(1.0, |longest| (length / longest).ceil().max(1.0));
            for i in 1..pieces as usize {
                let t = i as f32 / pieces;
                builder.line_to(point(
                    from[0] + (to[0] - from[0]) * t,
                    from[1] + (to[1] - from[1]) * t,
                ));
            }
            if !closed || !std::ptr::eq(to, &line[0]) {
                builder.line_to(point(to[0], to[1]));
            }
            from = *to;
        }
        builder.end(closed);
    }
    builder.build()
}

/// Cuts the triangles from `first` on until none has a side longer than `longest`. Sides are
/// always halved, so neighbours cut the side they share at the same points.
fn refine(buffers: &mut VertexBuffers<Vertex, u32>, first: usize, longest: f32) {
    let mut pending: Vec<[u32; 3]> = buffers.indices[first..].as_chunks().0.to_vec();
    buffers.indices.truncate(first);
    while let Some(triangle) = pending.pop() {
        let corner = |i: usize| buffers.vertices[triangle[i] as usize].position;
        let side = |i: usize| {
            let (a, b) = (corner(i), corner((i + 1) % 3));
            (a[0] - b[0]).hypot(a[1] - b[1])
        };
        let widest = (0..3).max_by(|&a, &b| side(a).total_cmp(&side(b))).unwrap();
        if side(widest) <= longest {
            buffers.indices.extend(triangle);
            continue;
        }
        let [a, b, c] = [widest, (widest + 1) % 3, (widest + 2) % 3].map(|i| triangle[i]);
        let (from, to) = (corner(widest), corner((widest + 1) % 3));
        let middle = buffers.vertices.len() as u32;
        buffers.vertices.push(Vertex {
            position: [(from[0] + to[0]) / 2.0, (from[1] + to[1]) / 2.0],
            ..buffers.vertices[a as usize]
        });
        pending.push([a, middle, c]);
        pending.push([middle, b, c]);
    }
}

impl Pen {
    pub(crate) fn new(tile: TileId) -> Pen {
        Pen {
            tile,
            flat: BTreeMap::new(),
            solid: VertexBuffers::new(),
            labels: Vec::new(),
            fills: FillTessellator::new(),
            strokes: StrokeTessellator::new(),
        }
    }

    /// The tile being drawn.
    pub fn tile(&self) -> TileId {
        self.tile
    }

    /// The longest a straight piece may be, in tile pixels, to bend round the globe: a few
    /// degrees. Tiles deep enough to look flat have no limit.
    fn longest(&self) -> Option<f32> {
        (self.tile.z < 7).then(|| 6.0 * f32::from(1u16 << self.tile.z))
    }

    /// Fills the area inside `rings`.
    pub fn fill(&mut self, order: i32, rings: &[Vec<Point>], color: Color) {
        let longest = self.longest();
        let buffers = self.flat.entry(order).or_insert_with(VertexBuffers::new);
        let first = buffers.indices.len();
        let options = FillOptions::tolerance(0.1).with_fill_rule(FillRule::NonZero);
        let _ = self.fills.tessellate_path(
            &path(rings, true, None),
            &options,
            &mut BuffersBuilder::new(buffers, |v: FillVertex| Vertex {
                position: v.position().to_array(),
                normal: [0.0; 2],
                width: [0.0; 2],
                color: color.0,
            }),
        );
        if let Some(longest) = longest {
            refine(buffers, first, longest);
        }
    }

    /// Draws along `lines`.
    pub fn stroke(&mut self, order: i32, lines: &[Vec<Point>], stroke: Stroke) {
        self.line(order, lines, stroke, false);
    }

    /// Draws around `rings`, joining each one's end to its start.
    pub fn outline(&mut self, order: i32, rings: &[Vec<Point>], stroke: Stroke) {
        self.line(order, rings, stroke, true);
    }

    fn line(&mut self, order: i32, lines: &[Vec<Point>], stroke: Stroke, closed: bool) {
        if stroke.width[0] <= 0.0 || stroke.width[1] <= 0.0 {
            return;
        }
        let longest = self.longest();
        let buffers = self.flat.entry(order).or_insert_with(VertexBuffers::new);
        // A width of two puts each corner one unit from the line, so the offsets scale by half
        // the width on the GPU.
        let options = StrokeOptions::tolerance(0.02)
            .with_line_width(2.0)
            .with_miter_limit(2.0)
            .with_line_join(if stroke.round {
                LineJoin::Round
            } else {
                LineJoin::Miter
            })
            .with_line_cap(if stroke.round {
                LineCap::Round
            } else {
                LineCap::Butt
            });
        let _ = self.strokes.tessellate_path(
            &path(lines, closed, longest),
            &options,
            &mut BuffersBuilder::new(buffers, |v: StrokeVertex| Vertex {
                position: v.position_on_path().to_array(),
                normal: v.normal().to_array(),
                width: stroke.width,
                color: stroke.color.0,
            }),
        );
    }

    /// A round dot `diameter` screen pixels across at every zoom.
    pub fn dot(&mut self, order: i32, at: Point, color: Color, diameter: f32) {
        // A line too short to see, with round ends.
        let line = [vec![at, [at[0] + 0.001, at[1]]]];
        let stroke = Stroke {
            color,
            width: [diameter; 2],
            round: true,
        };
        self.line(order, &line, stroke, false);
    }

    /// Raises the area inside `rings` from `base` to `height` metres above the ground, as a block
    /// with walls.
    pub fn extrude(&mut self, rings: &[Vec<Point>], base: f32, height: f32, color: Color) {
        let options = FillOptions::tolerance(0.1).with_fill_rule(FillRule::NonZero);
        let _ = self.fills.tessellate_path(
            &path(rings, true, None),
            &options,
            &mut BuffersBuilder::new(&mut self.solid, |v: FillVertex| SolidVertex {
                position: [v.position().x, v.position().y, height],
                normal: [0.0, 0.0, 1.0],
                color: color.0,
            }),
        );
        for ring in rings.iter().filter(|ring| ring.len() >= 3) {
            for (i, a) in ring.iter().enumerate() {
                let b = ring[(i + 1) % ring.len()];
                let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
                let length = dx.hypot(dy);
                if length == 0.0 {
                    continue;
                }
                let normal = [dy / length, -dx / length, 0.0];
                let first = self.solid.vertices.len() as u32;
                for (p, z) in [(*a, base), (b, base), (b, height), (*a, height)] {
                    self.solid.vertices.push(SolidVertex {
                        position: [p[0], p[1], z],
                        normal,
                        color: color.0,
                    });
                }
                self.solid
                    .indices
                    .extend([0, 1, 2, 0, 2, 3].map(|i| first + i));
            }
        }
    }

    /// Writes a label centred on a point.
    pub fn label(&mut self, at: Point, label: Label) {
        self.push_label(Anchor::Point(at), label);
    }

    /// Writes a label that follows a line, where the line is long and straight enough for it.
    pub fn label_along(&mut self, line: &[Point], label: Label) {
        if line.len() >= 2 {
            self.push_label(Anchor::Line(line.to_vec()), label);
        }
    }

    fn push_label(&mut self, anchor: Anchor, label: Label) {
        if label.text.trim().is_empty() {
            return;
        }
        self.labels.push(LabelSpec {
            anchor,
            text: label.text.to_owned(),
            size: label.size,
            color: label.color,
            halo: label.halo,
            halo_width: label.halo_width,
            rank: label.rank,
            spacing: label.spacing,
            wrap: label.wrap,
            min_zoom: label.min_zoom,
            offset: label.offset,
        });
    }

    pub(crate) fn finish(self) -> Built {
        let mut built = Built {
            solid_vertices: self.solid.vertices,
            solid_indices: self.solid.indices,
            labels: self.labels,
            ..Built::default()
        };
        for buffers in self.flat.into_values() {
            let first = built.vertices.len() as u32;
            built.vertices.extend(buffers.vertices);
            built
                .indices
                .extend(buffers.indices.iter().map(|i| first + i));
        }
        built
    }
}

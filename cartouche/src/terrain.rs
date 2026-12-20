//! Metric contours from Mapzen Terrarium tiles.
use crate::{Color, Label, Pen, Stroke, TILE, TileId};
use contour::ContourBuilder;
use std::sync::Arc;

pub const URL: &str = "https://s3.amazonaws.com/elevation-tiles-prod/terrarium/{z}/{x}/{y}.png";

/// Include the first sample of each neighbour so adjacent sheets trace identical edges.
pub fn samples(id: TileId) -> [TileId; 4] {
    [(0, 0), (1, 0), (0, 1), (1, 1)].map(|(dx, dy)| {
        TileId {
            x: id.x + dx,
            y: (id.y + dy).min((1 << id.z) - 1),
            ..id
        }
        .wrapped()
    })
}

const N: usize = 128;

pub fn decode(bytes: &[u8]) -> Option<Vec<f32>> {
    let mut reader = png::Decoder::new(std::io::Cursor::new(bytes))
        .read_info()
        .ok()?;
    let info = reader.info();
    if info.size() != (256, 256)
        || info.color_type != png::ColorType::Rgb
        || info.bit_depth != png::BitDepth::Eight
    {
        return None;
    }
    let mut data = vec![0; 256 * 256 * 3];
    reader.next_frame(&mut data).ok()?;
    // Average 2x2 blocks before tracing to suppress small bumps in the elevation model.
    let height = |i: usize| {
        let [r, g, b] = [data[i], data[i + 1], data[i + 2]];
        f32::from(r) * 256.0 + f32::from(g) - 32768.0 + f32::from(b) / 256.0
    };
    Some(
        (0..N * N)
            .map(|i| {
                let j = (i / N * 256 + i % N) * 6;
                (height(j) + height(j + 3) + height(j + 768) + height(j + 771)) * 0.25
            })
            .collect(),
    )
}

pub fn draw(pen: &mut Pen, tiles: &[Arc<Vec<f32>>]) {
    let id = pen.tile();
    let interval = match id.z {
        8 => 500,
        9 => 250,
        10 => 100,
        11 => 50,
        12 => 25,
        13 => 20,
        _ => 10,
    };
    let mut grid = Vec::with_capacity((N + 1) * (N + 1));
    for y in 0..=N {
        for x in 0..=N {
            let row = if id.y + 1 == 1 << id.z {
                y.min(N - 1)
            } else {
                y
            };
            grid.push(tiles[row / N * 2 + x / N][row % N * N + x % N]);
        }
    }
    let min = grid
        .iter()
        .copied()
        .fold(f32::INFINITY, f32::min)
        .max(-500.0);
    let max = grid
        .iter()
        .copied()
        .fold(f32::NEG_INFINITY, f32::max)
        .min(9000.0);
    let levels: Vec<_> = ((min / interval as f32).ceil() as i32
        ..=(max / interval as f32).floor() as i32)
        .filter(|i| *i != 0)
        .map(|i| (i * interval) as f32)
        .collect();
    let step = TILE / N as f32;
    let builder = ContourBuilder::new(N + 1, N + 1, true)
        .x_step(step)
        .y_step(step)
        .x_origin(-step / 2.0)
        .y_origin(-step / 2.0);
    let Ok(lines) = builder.lines(&grid, &levels) else {
        return;
    };
    for line in lines {
        let level = line.threshold() as i32;
        let index = level % (5 * interval) == 0;
        let ink = Color::hex(0x95613c);
        let stroke = Stroke::new(
            ink.alpha(if index { 0.8 } else { 0.49 }),
            id.z.into(),
            |_| if index { 1.1 } else { 0.65 },
        );
        for ring in line.geometry() {
            // Marching squares closes rings outside the grid. Drop those artificial edges.
            for part in ring
                .0
                .split(|p| !(0.0..=TILE).contains(&p.x) || !(0.0..=TILE).contains(&p.y))
            {
                if part.len() < 2 {
                    continue;
                }
                let path: Vec<_> = part.iter().map(|p| [p.x, p.y]).collect();
                if index && path.len() >= 25 {
                    pen.label_along(
                        &path,
                        Label {
                            halo: Color::hex(0xfffaea).alpha(0.9),
                            rank: 1500,
                            ..Label::new(&level.to_string(), 10.0, ink)
                        },
                    );
                }
                pen.stroke(2, &[path], stroke);
            }
        }
    }
}

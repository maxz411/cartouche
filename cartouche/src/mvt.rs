//! Reads Mapbox Vector Tiles.

use crate::geo::TILE;
use crate::style::{Kind, Point, Value};

pub(crate) struct Tile {
    pub layers: Vec<Layer>,
}

pub(crate) struct Layer {
    pub name: String,
    pub keys: Vec<String>,
    pub values: Vec<Value>,
    pub features: Vec<RawFeature>,
}

pub(crate) struct RawFeature {
    pub kind: Kind,
    /// Pairs of indices into the layer's keys and values.
    pub tags: Vec<[u32; 2]>,
    pub geometry: Vec<Vec<Point>>,
}

enum Field<'a> {
    Number(u64),
    Bytes(&'a [u8]),
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn varint(&mut self) -> Option<u64> {
        let mut value = 0u64;
        for shift in (0..64).step_by(7) {
            let (&byte, rest) = self.0.split_first()?;
            self.0 = rest;
            value |= u64::from(byte & 0x7f) << shift;
            if byte & 0x80 == 0 {
                return Some(value);
            }
        }
        None
    }

    fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let (head, rest) = self.0.split_at_checked(count)?;
        self.0 = rest;
        Some(head)
    }

    /// The next field's number and value. Fixed-width numbers come back as their bits.
    fn field(&mut self) -> Option<(u64, Field<'a>)> {
        let key = self.varint()?;
        let field = match key & 7 {
            0 => Field::Number(self.varint()?),
            1 => Field::Number(u64::from_le_bytes(self.take(8)?.try_into().ok()?)),
            2 => {
                let length = self.varint()? as usize;
                Field::Bytes(self.take(length)?)
            }
            5 => Field::Number(u64::from(u32::from_le_bytes(
                self.take(4)?.try_into().ok()?,
            ))),
            _ => return None,
        };
        Some((key >> 3, field))
    }
}

fn zigzag(value: u64) -> i32 {
    ((value >> 1) as i32) ^ -((value & 1) as i32)
}

pub(crate) fn decode(bytes: &[u8]) -> Tile {
    let mut layers = Vec::new();
    let mut reader = Reader(bytes);
    while let Some((number, field)) = reader.field() {
        if let (3, Field::Bytes(bytes)) = (number, field) {
            layers.push(layer(bytes));
        }
    }
    Tile { layers }
}

fn layer(bytes: &[u8]) -> Layer {
    let mut layer = Layer {
        name: String::new(),
        keys: Vec::new(),
        values: Vec::new(),
        features: Vec::new(),
    };
    let mut extent = 4096.0;
    let mut features = Vec::new();
    let mut reader = Reader(bytes);
    while let Some((number, field)) = reader.field() {
        match (number, field) {
            (1, Field::Bytes(b)) => layer.name = String::from_utf8_lossy(b).into_owned(),
            (2, Field::Bytes(b)) => features.push(b),
            (3, Field::Bytes(b)) => layer.keys.push(String::from_utf8_lossy(b).into_owned()),
            (4, Field::Bytes(b)) => layer.values.push(value(b)),
            (5, Field::Number(n)) => extent = n as f32,
            _ => {}
        }
    }
    let scale = TILE / extent;
    layer.features = features
        .into_iter()
        .filter_map(|b| feature(b, scale))
        .collect();
    layer
}

fn value(bytes: &[u8]) -> Value {
    let mut reader = Reader(bytes);
    let mut value = Value::Bool(false);
    while let Some((number, field)) = reader.field() {
        value = match (number, field) {
            (1, Field::Bytes(b)) => Value::Text(String::from_utf8_lossy(b).into_owned()),
            (2, Field::Number(n)) => Value::Number(f64::from(f32::from_bits(n as u32))),
            (3, Field::Number(n)) => Value::Number(f64::from_bits(n)),
            (4, Field::Number(n)) => Value::Number(n as i64 as f64),
            (5, Field::Number(n)) => Value::Number(n as f64),
            (6, Field::Number(n)) => Value::Number(((n >> 1) as i64 ^ -((n & 1) as i64)) as f64),
            (7, Field::Number(n)) => Value::Bool(n != 0),
            _ => continue,
        };
    }
    value
}

fn feature(bytes: &[u8], scale: f32) -> Option<RawFeature> {
    let mut kind = None;
    let mut tags = Vec::new();
    let mut commands = Reader(&[]);
    let mut reader = Reader(bytes);
    while let Some((number, field)) = reader.field() {
        match (number, field) {
            (2, Field::Bytes(b)) => {
                let mut packed = Reader(b);
                while let (Some(key), Some(value)) = (packed.varint(), packed.varint()) {
                    tags.push([key as u32, value as u32]);
                }
            }
            (3, Field::Number(1)) => kind = Some(Kind::Point),
            (3, Field::Number(2)) => kind = Some(Kind::Line),
            (3, Field::Number(3)) => kind = Some(Kind::Polygon),
            (4, Field::Bytes(b)) => commands = Reader(b),
            _ => {}
        }
    }
    let kind = kind?;
    // Points are one part; every line and ring is its own.
    let mut geometry: Vec<Vec<Point>> = Vec::new();
    let (mut x, mut y) = (0i32, 0i32);
    while let Some(command) = commands.varint() {
        let (id, count) = (command & 7, command >> 3);
        if id != 1 && id != 2 {
            continue;
        }
        for _ in 0..count {
            x += zigzag(commands.varint()?);
            y += zigzag(commands.varint()?);
            if id == 1 && (kind != Kind::Point || geometry.is_empty()) {
                geometry.push(Vec::new());
            }
            geometry
                .last_mut()?
                .push([x as f32 * scale, y as f32 * scale]);
        }
    }
    Some(RawFeature {
        kind,
        tags,
        geometry,
    })
}

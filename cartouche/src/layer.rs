//! Data of your own on the map, drawn by the style like everything else.

use crate::geo::{TILE, TileId, mercator};
use crate::style::{Kind, Point, Value};

/// A point, line or area of your own, in longitude and latitude, with whatever tags the style
/// should see.
#[derive(Clone, Debug)]
pub struct Shape {
    pub kind: Kind,
    /// Points in one part; otherwise one part per line or polygon ring, each position a longitude
    /// and latitude in degrees.
    pub geometry: Vec<Vec<[f64; 2]>>,
    pub tags: Vec<(String, Value)>,
}

impl Shape {
    /// A named place.
    pub fn point(longitude: f64, latitude: f64, name: &str) -> Shape {
        Shape {
            kind: Kind::Point,
            geometry: vec![vec![[longitude, latitude]]],
            tags: vec![("name".to_owned(), Value::Text(name.to_owned()))],
        }
    }

    /// Reads GeoJSON: a geometry, a feature or a feature collection. Properties become tags.
    pub fn geojson(text: &str) -> Result<Vec<Shape>, String> {
        let json: serde_json::Value =
            serde_json::from_str(text).map_err(|error| error.to_string())?;
        let mut shapes = Vec::new();
        read(&json, &[], &mut shapes)?;
        Ok(shapes)
    }
}

fn read(
    json: &serde_json::Value,
    tags: &[(String, Value)],
    shapes: &mut Vec<Shape>,
) -> Result<(), String> {
    let list = |key: &str| {
        json.get(key)
            .and_then(|v| v.as_array())
            .map(Vec::as_slice)
            .unwrap_or(&[])
    };
    let position = |v: &serde_json::Value| -> Option<[f64; 2]> {
        Some([v.get(0)?.as_f64()?, v.get(1)?.as_f64()?])
    };
    let line = |v: &serde_json::Value| -> Vec<[f64; 2]> {
        v.as_array()
            .into_iter()
            .flatten()
            .filter_map(position)
            .collect()
    };
    let lines = |v: &serde_json::Value| -> Vec<Vec<[f64; 2]>> {
        v.as_array().into_iter().flatten().map(line).collect()
    };
    let coordinates = &json["coordinates"];
    let mut push = |kind: Kind, geometry: Vec<Vec<[f64; 2]>>| {
        shapes.push(Shape {
            kind,
            geometry,
            tags: tags.to_vec(),
        });
    };
    match json["type"].as_str().unwrap_or("") {
        "FeatureCollection" => list("features")
            .iter()
            .try_for_each(|feature| read(feature, tags, shapes))?,
        "GeometryCollection" => list("geometries")
            .iter()
            .try_for_each(|geometry| read(geometry, tags, shapes))?,
        "Feature" => {
            let tags: Vec<(String, Value)> = json["properties"]
                .as_object()
                .into_iter()
                .flatten()
                .filter_map(|(key, value)| {
                    let value = match value {
                        serde_json::Value::String(text) => Value::Text(text.clone()),
                        serde_json::Value::Number(number) => Value::Number(number.as_f64()?),
                        serde_json::Value::Bool(flag) => Value::Bool(*flag),
                        _ => return None,
                    };
                    Some((key.clone(), value))
                })
                .collect();
            read(&json["geometry"], &tags, shapes)?;
        }
        "Point" => push(
            Kind::Point,
            vec![position(coordinates).into_iter().collect()],
        ),
        "MultiPoint" => push(Kind::Point, vec![line(coordinates)]),
        "LineString" => push(Kind::Line, vec![line(coordinates)]),
        "MultiLineString" => push(Kind::Line, lines(coordinates)),
        "Polygon" => push(Kind::Polygon, lines(coordinates)),
        "MultiPolygon" => push(
            Kind::Polygon,
            coordinates
                .as_array()
                .into_iter()
                .flatten()
                .flat_map(lines)
                .collect(),
        ),
        other => return Err(format!("\"{other}\" is not a kind of GeoJSON.")),
    }
    Ok(())
}

/// A shape ready to be handed to the style tile by tile.
pub(crate) struct Own {
    pub kind: Kind,
    pub tags: Vec<(String, Value)>,
    mercator: Vec<Vec<[f64; 2]>>,
    /// Left, top, right and bottom in mercator coordinates.
    bounds: [f64; 4],
}

impl Own {
    pub fn new(shape: Shape) -> Own {
        let mercator: Vec<Vec<[f64; 2]>> = shape
            .geometry
            .iter()
            .map(|part| part.iter().map(|p| mercator(p[0], p[1])).collect())
            .collect();
        let points = || mercator.iter().flatten();
        let edge = |axis: usize, start: f64, pick: fn(f64, f64) -> f64| {
            points().map(|p| p[axis]).fold(start, pick)
        };
        Own {
            kind: shape.kind,
            tags: shape.tags,
            bounds: [
                edge(0, f64::MAX, f64::min),
                edge(1, f64::MAX, f64::min),
                edge(0, f64::MIN, f64::max),
                edge(1, f64::MIN, f64::max),
            ],
            mercator,
        }
    }

    /// The shape in a tile's pixels, if any of it comes near the tile. The whole shape is given:
    /// what falls outside the tile is not drawn, and the neighbouring tiles draw their parts.
    pub fn within(&self, tile: TileId) -> Option<Vec<Vec<Point>>> {
        let count = f64::from(1u32 << tile.z);
        let (left, top) = (f64::from(tile.x) / count, f64::from(tile.y) / count);
        let (side, margin) = (1.0 / count, 0.125 / count);
        let [x0, y0, x1, y1] = self.bounds;
        let near = x1 >= left - margin
            && x0 <= left + side + margin
            && y1 >= top - margin
            && y0 <= top + side + margin;
        near.then(|| {
            let pixels = f64::from(TILE) * count;
            self.mercator
                .iter()
                .map(|part| {
                    part.iter()
                        .map(|p| {
                            [
                                ((p[0] - left) * pixels) as f32,
                                ((p[1] - top) * pixels) as f32,
                            ]
                        })
                        .collect()
                })
                .collect()
        })
    }
}

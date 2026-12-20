//! A small map renderer for OpenStreetMap vector tiles, drawn with wgpu and styled in code.
//!
//! A [`Map`] fetches tiles from a [`Source`], hands every feature in them to a [`Style`], and
//! draws what the style drew with its [`Pen`]. The style is ordinary code: it decides what a road
//! or a lake looks like, and may change the shapes themselves on the way, as [`Sketch`] does to
//! draw by hand.

mod camera;
mod geo;
mod labels;
mod layer;
mod map;
mod mvt;
mod pen;
mod render;
mod sketch;
mod source;
mod style;
pub mod styles;
mod terrain;
mod text;

pub use camera::{Camera, MAX_PITCH, MAX_ZOOM};
pub use geo::{TILE, TileId, lon_lat, mercator};
pub use layer::Shape;
pub use map::{Map, Options};
pub use pen::Pen;
pub use sketch::Sketch;
pub use source::{Source, Wake};
pub use style::{Color, Feature, Kind, Label, Point, Stroke, Style, Value, ramp};

//! The map on a canvas, for browsers and Electron. `cartouche.js` beside this crate wires it to
//! the pointer; styles may be written in JavaScript.
#![cfg(target_arch = "wasm32")]

use cartouche::styles::{Classic, Pencil, SCHEMA, Topo};
use cartouche::{
    Camera, Color, Kind, Label, Map, Options, Pen, Point, Shape, Sketch, Source, Stroke, Value,
};
use js_sys::{Array, Float32Array, Function, Reflect};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use wasm_bindgen::prelude::*;

fn fail(message: impl std::fmt::Display) -> JsError {
    JsError::new(&message.to_string())
}

/// There is one thread here, so what JavaScript hands over can go wherever a `Send` is asked for.
struct Local<T>(T);
unsafe impl<T> Send for Local<T> {}
unsafe impl<T> Sync for Local<T> {}

fn property(object: &JsValue, key: &str) -> JsValue {
    Reflect::get(object, &key.into()).unwrap_or(JsValue::UNDEFINED)
}

/// A colour from `0xRRGGBB` or `"#rrggbb"`, `"#rrggbbaa"`.
fn color(value: &JsValue) -> Result<Color, JsError> {
    if let Some(number) = value.as_f64() {
        return Ok(Color::hex(number as u32));
    }
    value
        .as_string()
        .and_then(|text| Color::parse(&text))
        .ok_or_else(|| fail("A colour is a number like 0xff8800 or a string like \"#ff8800\"."))
}

fn to_js(lines: &[Vec<Point>]) -> Array {
    lines
        .iter()
        .map(|line| JsValue::from(Float32Array::from(line.as_flattened())))
        .collect()
}

fn from_js(lines: &Array) -> Vec<Vec<Point>> {
    lines
        .iter()
        .map(|line| {
            let flat = Float32Array::from(line).to_vec();
            flat.as_chunks::<2>().0.to_vec()
        })
        .collect()
}

/// The feature and pen of the `draw` call in progress.
struct Scope {
    feature: Cell<*const cartouche::Feature<'static>>,
    pen: Cell<*mut Pen>,
}

impl Scope {
    fn feature(&self) -> Result<&cartouche::Feature<'_>, JsError> {
        // SAFETY: set for the length of a `draw` call from a live reference, and cleared after.
        unsafe { self.feature.get().as_ref() }
            .ok_or_else(|| fail("A feature is only there during draw()."))
    }

    #[allow(clippy::mut_from_ref)]
    fn pen(&self) -> Result<&mut Pen, JsError> {
        // SAFETY: as above; JavaScript runs one call at a time, so nothing else holds the pen.
        unsafe { self.pen.get().as_mut() }
            .ok_or_else(|| fail("The pen is only there during draw()."))
    }

    /// The geometry a call names, or else the feature's own.
    fn geometry(&self, given: Option<Array>) -> Result<Vec<Vec<Point>>, JsError> {
        Ok(match given {
            Some(lines) => from_js(&lines),
            None => self.feature()?.geometry.to_vec(),
        })
    }
}

/// What a JavaScript style is told about the feature it is drawing.
#[wasm_bindgen(js_name = Feature)]
pub struct JsFeature(Rc<Scope>);

#[wasm_bindgen(js_class = Feature)]
impl JsFeature {
    #[wasm_bindgen(getter)]
    pub fn layer(&self) -> Result<String, JsError> {
        Ok(self.0.feature()?.layer.to_owned())
    }

    /// `"point"`, `"line"` or `"polygon"`.
    #[wasm_bindgen(getter)]
    pub fn kind(&self) -> Result<String, JsError> {
        Ok(match self.0.feature()?.kind {
            Kind::Point => "point",
            Kind::Line => "line",
            Kind::Polygon => "polygon",
        }
        .to_owned())
    }

    #[wasm_bindgen(getter)]
    pub fn zoom(&self) -> Result<f32, JsError> {
        Ok(self.0.feature()?.zoom())
    }

    /// A tag's value, or `undefined` without one.
    pub fn get(&self, key: &str) -> Result<JsValue, JsError> {
        Ok(match self.0.feature()?.get(key) {
            Some(Value::Text(text)) => text.into(),
            Some(Value::Number(number)) => (*number).into(),
            Some(Value::Bool(flag)) => (*flag).into(),
            None => JsValue::UNDEFINED,
        })
    }

    /// The feature's parts, each a `Float32Array` of x and y in tile pixels.
    pub fn geometry(&self) -> Result<Array, JsError> {
        Ok(to_js(self.0.feature()?.geometry))
    }
}

/// What a JavaScript style draws with. Calls that take geometry draw the feature's own without it.
#[wasm_bindgen(js_name = Pen)]
pub struct JsPen(Rc<Scope>);

#[wasm_bindgen(js_class = Pen)]
impl JsPen {
    pub fn fill(
        &self,
        order: i32,
        color: &JsValue,
        geometry: Option<Array>,
    ) -> Result<(), JsError> {
        let (geometry, color) = (self.0.geometry(geometry)?, self::color(color)?);
        self.0.pen()?.fill(order, &geometry, color);
        Ok(())
    }

    /// Draws along lines, `width` pixels wide at the feature's zoom and `next_width` at the next.
    pub fn stroke(
        &self,
        order: i32,
        color: &JsValue,
        width: f32,
        next_width: f32,
        geometry: Option<Array>,
    ) -> Result<(), JsError> {
        let stroke = Stroke {
            color: self::color(color)?,
            width: [width, next_width],
            round: true,
        };
        let geometry = self.0.geometry(geometry)?;
        self.0.pen()?.stroke(order, &geometry, stroke);
        Ok(())
    }

    /// As `stroke`, around rings.
    pub fn outline(
        &self,
        order: i32,
        color: &JsValue,
        width: f32,
        next_width: f32,
        geometry: Option<Array>,
    ) -> Result<(), JsError> {
        let stroke = Stroke {
            color: self::color(color)?,
            width: [width, next_width],
            round: true,
        };
        let geometry = self.0.geometry(geometry)?;
        self.0.pen()?.outline(order, &geometry, stroke);
        Ok(())
    }

    /// Round dots `diameter` pixels across at every zoom, one at each point of the geometry.
    pub fn dot(
        &self,
        order: i32,
        color: &JsValue,
        diameter: f32,
        geometry: Option<Array>,
    ) -> Result<(), JsError> {
        let color = self::color(color)?;
        let geometry = self.0.geometry(geometry)?;
        let pen = self.0.pen()?;
        for at in geometry.iter().flatten() {
            pen.dot(order, *at, color, diameter);
        }
        Ok(())
    }

    /// Raises an area from `base` to `height` metres.
    pub fn extrude(
        &self,
        base: f32,
        height: f32,
        color: &JsValue,
        geometry: Option<Array>,
    ) -> Result<(), JsError> {
        let (geometry, color) = (self.0.geometry(geometry)?, self::color(color)?);
        self.0.pen()?.extrude(&geometry, base, height, color);
        Ok(())
    }

    /// Writes `text` at the first point of the geometry, or along its lines with `along: true`.
    /// `options` may set `size`, `color`, `halo`, `haloWidth`, `rank`, `spacing`, `wrap`,
    /// `minZoom`, `offsetX`, `offsetY` and `along`.
    pub fn label(
        &self,
        text: &str,
        options: &JsValue,
        geometry: Option<Array>,
    ) -> Result<(), JsError> {
        let number = |key: &str, default: f32| {
            property(options, key)
                .as_f64()
                .map_or(default, |v| v as f32)
        };
        let tint = |key: &str, default: Color| {
            let value = property(options, key);
            if value.is_undefined() {
                Ok(default)
            } else {
                color(&value)
            }
        };
        let base = Label::new(
            text,
            number("size", 12.0),
            tint("color", Color::hex(0x333333))?,
        );
        let label = Label {
            halo: tint("halo", base.halo)?,
            halo_width: number("haloWidth", base.halo_width),
            rank: number("rank", 0.0) as u32,
            spacing: number("spacing", base.spacing),
            wrap: number("wrap", base.wrap),
            min_zoom: number("minZoom", base.min_zoom),
            offset: [number("offsetX", 0.0), number("offsetY", 0.0)],
            ..base
        };
        let geometry = self.0.geometry(geometry)?;
        let along = property(options, "along").is_truthy();
        let pen = self.0.pen()?;
        if along {
            geometry
                .iter()
                .for_each(|line| pen.label_along(line, label));
        } else if let Some(at) = geometry.first().and_then(|part| part.first()) {
            pen.label(*at, label);
        }
        Ok(())
    }

    /// The geometry redrawn by an unsteady hand: pushed about by up to `amplitude` pixels in waves
    /// about `wavelength` long. Another `seed` wavers another way; `closed` joins ends to starts.
    pub fn wobble(
        &self,
        amplitude: f32,
        wavelength: f32,
        seed: u32,
        closed: bool,
        geometry: Option<Array>,
    ) -> Result<Array, JsError> {
        let sketch = Sketch::new(self.0.feature()?.tile, seed);
        let lines: Vec<Vec<Point>> = self
            .0
            .geometry(geometry)?
            .iter()
            .map(|line| {
                if closed {
                    sketch.wobble_ring(line, amplitude, wavelength)
                } else {
                    sketch.wobble(line, amplitude, wavelength)
                }
            })
            .collect();
        Ok(to_js(&lines))
    }

    /// Diagonal strokes shading the area, about `spacing` pixels apart.
    pub fn hatch(
        &self,
        spacing: f32,
        rising: bool,
        geometry: Option<Array>,
    ) -> Result<Array, JsError> {
        let sketch = Sketch::new(self.0.feature()?.tile, 0);
        Ok(to_js(&sketch.hatch(
            &self.0.geometry(geometry)?,
            spacing,
            rising,
        )))
    }
}

/// A style written in JavaScript: `{ background, draw(feature, pen) }`, which draws everything,
/// or `{ extends, draw(feature, pen) }`, which draws the host's own layers over another style.
struct JsStyle {
    base: Option<Arc<dyn cartouche::Style>>,
    background: Color,
    space: Color,
    draw: Function,
    /// Whether an exception from `draw` has been reported.
    failed: Cell<bool>,
    scope: Rc<Scope>,
    feature: JsValue,
    pen: JsValue,
}

impl cartouche::Style for Local<JsStyle> {
    fn background(&self) -> Color {
        self.0.background
    }

    fn contours(&self) -> bool {
        self.0.base.as_ref().is_some_and(|base| base.contours())
    }

    fn space(&self) -> Color {
        self.0.space
    }

    fn draw(&self, feature: &cartouche::Feature, pen: &mut Pen) {
        let style = &self.0;
        if let Some(base) = style
            .base
            .as_ref()
            .filter(|_| SCHEMA.contains(&feature.layer))
        {
            return base.draw(feature, pen);
        }
        style.scope.feature.set(std::ptr::from_ref(feature).cast());
        style.scope.pen.set(pen);
        let drawn = style.draw.call2(&JsValue::NULL, &style.feature, &style.pen);
        style.scope.feature.set(std::ptr::null());
        style.scope.pen.set(std::ptr::null_mut());
        if let Err(error) = drawn
            && !style.failed.replace(true)
        {
            web_sys::console::error_1(&error);
        }
    }
}

fn style(value: &JsValue) -> Result<Arc<dyn cartouche::Style>, JsError> {
    if value.is_undefined() {
        return Ok(Arc::new(Classic::day()));
    }
    if let Some(name) = value.as_string() {
        return Ok(match name.as_str() {
            "day" => Arc::new(Classic::day()),
            "night" => Arc::new(Classic::night()),
            "pencil" => Arc::new(Pencil::default()),
            "topo" => Arc::new(Topo::default()),
            _ => {
                return Err(fail(
                    "The built-in styles are \"day\", \"night\", \"pencil\" and \"topo\".",
                ));
            }
        });
    }
    let draw: Function = property(value, "draw")
        .dyn_into()
        .map_err(|_| fail("A style is a built-in style's name, { background, draw(feature, pen) } or { extends, draw(feature, pen) }."))?;
    let extends = property(value, "extends");
    let base = if extends.is_undefined() {
        None
    } else {
        Some(style(&extends)?)
    };
    let tint = |key: &str, of: fn(&dyn cartouche::Style) -> Color| {
        let given = property(value, key);
        match &base {
            Some(base) if given.is_undefined() => Ok(of(&**base)),
            _ => color(&given),
        }
    };
    let background = tint("background", |base| base.background())?;
    let space = if property(value, "space").is_undefined() && base.is_none() {
        background
    } else {
        tint("space", |base| base.space())?
    };
    let scope = Rc::new(Scope {
        feature: Cell::new(std::ptr::null()),
        pen: Cell::new(std::ptr::null_mut()),
    });
    Ok(Arc::new(Local(JsStyle {
        base,
        background,
        space,
        draw,
        failed: Cell::new(false),
        feature: JsFeature(scope.clone()).into(),
        pen: JsPen(scope.clone()).into(),
        scope,
    })))
}

#[wasm_bindgen]
pub struct Cartouche {
    instance: wgpu::Instance,
    canvas: web_sys::HtmlCanvasElement,
    surface: wgpu::Surface<'static>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    map: Map,
}

#[wasm_bindgen]
impl Cartouche {
    /// A map on `canvas`. `options` may set `style`, `center` as `[longitude, latitude]`, `zoom`,
    /// `globe`, `source` as `{ url, maxZoom, attribution }` and `font` as a `Uint8Array`. `wake`
    /// is called when there is something new to draw.
    pub async fn create(
        canvas: web_sys::HtmlCanvasElement,
        options: JsValue,
        wake: Function,
    ) -> Result<Cartouche, JsError> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::BROWSER_WEBGPU,
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let (width, height) = (canvas.width().max(1), canvas.height().max(1));
        let surface = instance
            .create_surface(wgpu::SurfaceTarget::Canvas(canvas.clone()))
            .map_err(fail)?;
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                compatible_surface: Some(&surface),
                ..Default::default()
            })
            .await
            .map_err(|_| fail("WebGPU is not available here."))?;
        let (device, queue) = adapter
            .request_device(&Default::default())
            .await
            .map_err(fail)?;
        let mut config = surface
            .get_default_config(&adapter, width, height)
            .ok_or_else(|| fail("This canvas cannot show WebGPU."))?;
        let formats = surface.get_capabilities(&adapter).formats;
        if let Some(format) = formats.into_iter().find(|format| !format.is_srgb()) {
            config.format = format;
        }
        surface.configure(&device, &config);

        let given = property(&options, "source");
        let source = if given.is_undefined() || given.is_null() {
            Source::openfreemap()
        } else {
            Source {
                url: property(&given, "url")
                    .as_string()
                    .ok_or_else(|| fail("A source needs a url string."))?,
                max_zoom: property(&given, "maxZoom")
                    .as_f64()
                    .map_or(14, |zoom| zoom as u8),
                attribution: property(&given, "attribution")
                    .as_string()
                    .unwrap_or_default(),
            }
        };
        let center = property(&options, "center");
        let coordinate = |index: u32, default: f64| {
            Reflect::get_u32(&center, index)
                .ok()
                .and_then(|v| v.as_f64())
                .unwrap_or(default)
        };
        let font = property(&options, "font");
        let map = Map::new(
            device.clone(),
            queue.clone(),
            config.format,
            Options {
                source,
                style: style(&property(&options, "style"))?,
                center: [coordinate(0, 0.0), coordinate(1, 0.0)],
                zoom: property(&options, "zoom").as_f64().unwrap_or(1.0),
                globe: property(&options, "globe").is_truthy(),
                font: (!font.is_undefined()).then(|| js_sys::Uint8Array::new(&font).to_vec()),
                wake: Arc::new(move || {
                    let _ = wake.call0(&JsValue::NULL);
                }),
            },
        )
        .map_err(fail)?;
        Ok(Cartouche {
            instance,
            canvas,
            surface,
            device,
            queue,
            config,
            map,
        })
    }

    /// Sets the canvas's size in physical pixels and how many of them make a CSS pixel.
    pub fn resize(&mut self, width: u32, height: u32, density: f64) {
        self.config.width = width.max(1);
        self.config.height = height.max(1);
        self.surface.configure(&self.device, &self.config);
        self.map
            .resize(self.config.width, self.config.height, density);
    }

    pub fn pan(&mut self, from_x: f64, from_y: f64, to_x: f64, to_y: f64) {
        self.map.pan([from_x, from_y], [to_x, to_y]);
    }

    pub fn release(&mut self) {
        self.map.release();
    }

    pub fn zoom(&mut self, levels: f64, x: f64, y: f64) {
        self.map.zoom(levels, [x, y]);
    }

    #[wasm_bindgen(js_name = zoomNow)]
    pub fn zoom_now(&mut self, levels: f64, x: f64, y: f64) {
        self.map.zoom_now(levels, [x, y]);
    }

    pub fn rotate(&mut self, bearing: f64, pitch: f64) {
        self.map.rotate(bearing, pitch);
    }

    #[wasm_bindgen(js_name = setStyle)]
    pub fn set_style(&mut self, value: JsValue) -> Result<(), JsError> {
        self.map.set_style(style(&value)?);
        Ok(())
    }

    #[wasm_bindgen(js_name = setGlobe)]
    pub fn set_globe(&mut self, globe: bool) {
        self.map.set_globe(globe);
    }

    /// Puts GeoJSON of the host's own on the map as the layer `name`, for the style to draw.
    #[wasm_bindgen(js_name = setLayer)]
    pub fn set_layer(&mut self, name: &str, geojson: &str) -> Result<(), JsError> {
        self.map
            .set_layer(name, Shape::geojson(geojson).map_err(fail)?);
        Ok(())
    }

    /// The canvas point a longitude and latitude shows at, or `undefined` when it is out of sight.
    pub fn project(&self, longitude: f64, latitude: f64) -> Option<Vec<f64>> {
        self.map.project(longitude, latitude).map(Vec::from)
    }

    /// The longitude and latitude under a canvas point.
    pub fn unproject(&self, x: f64, y: f64) -> Vec<f64> {
        self.map.unproject([x, y]).to_vec()
    }

    /// Longitude, latitude, zoom, bearing and pitch, the angles in degrees.
    pub fn camera(&self) -> Vec<f64> {
        let camera = self.map.camera();
        let [longitude, latitude] = cartouche::lon_lat(camera.center);
        vec![
            longitude,
            latitude,
            camera.zoom,
            camera.bearing.to_degrees(),
            camera.pitch.to_degrees(),
        ]
    }

    #[wasm_bindgen(js_name = setCamera)]
    pub fn set_camera(
        &mut self,
        longitude: f64,
        latitude: f64,
        zoom: f64,
        bearing: f64,
        pitch: f64,
    ) {
        self.map.set_camera(Camera {
            center: cartouche::mercator(longitude, latitude),
            zoom,
            bearing: bearing.to_radians(),
            pitch: pitch.to_radians(),
            ..*self.map.camera()
        });
    }

    /// Moves the map on and draws it. Returns whether to draw again on the next frame.
    pub fn frame(&mut self) -> bool {
        let again = self.map.update();
        match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(frame)
            | wgpu::CurrentSurfaceTexture::Suboptimal(frame) => {
                self.map
                    .render(&frame.texture.create_view(&Default::default()));
                self.queue.present(frame);
                again
            }
            wgpu::CurrentSurfaceTexture::Outdated => {
                self.surface.configure(&self.device, &self.config);
                true
            }
            wgpu::CurrentSurfaceTexture::Lost => {
                let target = wgpu::SurfaceTarget::Canvas(self.canvas.clone());
                let Ok(surface) = self.instance.create_surface(target) else {
                    return false;
                };
                self.surface = surface;
                self.surface.configure(&self.device, &self.config);
                true
            }
            // Hidden or not ready: the next thing to happen draws.
            _ => false,
        }
    }
}
